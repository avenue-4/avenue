//! Draw context for 3D hardware. Rects are drawn directly as quads and triangles; everything else is tessellated by the shared context.
//! Blt sources are drawn as textured quads or triangles, using the texture fragments the backend reports.
//! Hardware-specific operations come from the [`HardwareBackend`] trait. The shared state is [`HardwareState`], whose methods take the backend as `hw`.
//! State kept: the target buffer with its width and height; a clip rect, clipped to the target; the blt source buffer with a position and scale (floats); flags for stretched, blt modulate, alpha blend, alpha blend mode 2, antialiasing, state dirty and transform dirty; a tile rect with a tiling flag; a gradient with per-channel base values (8.24 fixed point), per-channel x and y deltas (16.16 fixed point) and a gradient-on flag; the vertex list, the texture list and the fragment list; and four vertex colors in 0xAABBGGRR order.

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;

use crate::buffer::BufferInterface;
use crate::draw::context::DrawContext;
use crate::draw::interfaces::{draw_result, op};
use crate::draw::x86::{cvttsd2si, cvttss2si};
use framework::cast::*;

/// Vertex with position, diffuse color and one texture coordinate, 24 bytes in total.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// 0xAABBGGRR (bytes R, G, B, A in memory).
    pub color: u32,
    pub u: f32,
    pub v: f32,
}

/// One texture of a blt source, and how many fragments in the fragment list it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageTexture {
    pub texture: u32,
    pub fragment_count: u32,
    pub size: (u32, u32),
}

/// A piece of the image (`image`, in source pixels) and where it sits in its texture (`tile`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageFragment {
    pub image: Rect,
    pub tile: Rect,
}

/// The pure virtuals DrawContextRenderToHardware leaves to the
/// hardware-specific subclass (vtable slots 25..34).
pub trait HardwareBackend {
    fn hw_init(&self) -> bool;
    fn hw_shutdown(&self);
    fn hw_update_state(&self);
    fn hw_set_viewport(&self, rect: &Rect);
    fn hw_set_transform(&self, matrix: &[f32; 16]);
    fn hw_set_image(&self, image: Option<&Rc<dyn BufferInterface>>) -> bool;
    fn hw_get_image_fragments(&self, textures: &mut Vec<ImageTexture>, fragments: &mut Vec<ImageFragment>);
    fn hw_set_texture(&self, texture: u32, filtered: bool, wrap: bool);
    fn hw_draw_triangle_list(&self, vertices: &[Vertex]);
    fn hw_draw_quad_list(&self, vertices: &[Vertex]);
}

/// `UpdateTransform()::nullOrthoMat`: what an empty clip rect gets.
const NULL_ORTHO: [f32; 16] = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.0];

/// The inlined ceilf of `SetBltSource`: `v + 0.5` rounded to an integer by
/// adding 1.5 × 2^23, then one less when that is exactly `v`.
fn ceil_magic(v: f32) -> i32 {
    let t = (v + 0.5) + 12582912.0f32;
    let bits = t.to_bits().cast_signed();
    let n = bits.wrapping_sub(0x4b40_0000);
    let below = bits.wrapping_add(0xb4bf_ffffu32.cast_signed());
    if below.to_f32_lossy() == v { below } else { n }
}

/// (anonymous `namespace)::cRectFloat32::Intersect`: `a` clipped to `r`;
/// true when something is left.
fn intersect_f(a: [f32; 4], r: &Rect) -> ([f32; 4], bool) {
    let mut o = a;
    if r.left.to_f32_lossy() > o[0] {
        o[0] = r.left.to_f32_lossy();
    }
    if r.top.to_f32_lossy() > o[1] {
        o[1] = r.top.to_f32_lossy();
    }
    if o[2] > r.right.to_f32_lossy() {
        o[2] = r.right.to_f32_lossy();
    }
    if o[3] > r.bottom.to_f32_lossy() {
        o[3] = r.bottom.to_f32_lossy();
    }
    (o, o[2] > o[0] && o[3] > o[1])
}

/// cvttps2dq of four floats.
fn trunc4(v: [f32; 4]) -> Rect {
    Rect::new(cvttss2si(v[0]), cvttss2si(v[1]), cvttss2si(v[2]), cvttss2si(v[3]))
}

/// Plain-data scalar part of the hardware state.
#[derive(Clone, Copy, Debug, Default)]
pub struct HardwareScalars {
    /// 0x18, 0x1c
    pub width: i32,
    pub height: i32,
    /// 0x20
    pub clip: Rect,
    /// 0x38
    pub blt_pos: (f32, f32),
    /// 0x40
    pub blt_scale: (f32, f32),
    /// 0x48: the scale differs from 1 (textures are filtered).
    pub stretched: bool,
    /// HD UI (not in the original): the blt source is stretched by the HD
    /// scale only and its textures are sampled nearest.
    pub blt_nearest: bool,
    /// 0x49
    pub blt_modulate: bool,
    /// 0x4a: alpha blend mode > 0.
    pub alpha_blend: bool,
    /// 0x4b: alpha blend mode > 1.
    pub alpha_blend_full: bool,
    /// 0x4c
    pub antialiasing: bool,
    /// 0x4d: `HWUpdateState` is due before the next draw.
    pub state_dirty: bool,
    /// 0x4e: `UpdateTransform` is due before the next draw.
    pub transform_dirty: bool,
    /// 0x50
    pub tile: Rect,
    /// 0x60
    pub tiling: bool,
    /// 0x64: base, dx, dy per channel (R, G, B, A).
    pub gradient: [[i32; 4]; 3],
    /// 0x94
    pub gradient_on: bool,
    /// What the first slot of the vertex vector last held: `DrawTriangles`
    /// reads it even when the vector is empty.
    pub stale_first: Option<Vertex>,
    /// 0xe0
    pub colors: [u32; 4],
}

const _: fn() = || {
    fn s<T: Send + Sync>() {}
    s::<HardwareScalars>()
};

/// The state of DrawContextRenderToHardware.
pub struct HardwareState {
    /// 0x10
    pub target: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Plain-data scalar state.
    pub st: RefCell<HardwareScalars>,
    /// 0x30
    pub blt_source: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// 0x98
    pub vertices: RefCell<Vec<Vertex>>,
}

impl Default for HardwareState {
    fn default() -> Self {
        Self::new()
    }
}

impl HardwareState {
    pub fn new() -> Self {
        HardwareState {
            target: RefCell::new(None),
            st: RefCell::new(HardwareScalars::default()),
            blt_source: RefCell::new(None),
            vertices: RefCell::new(Vec::new()),
        }
    }

    /// Init: keeps the target and its size, then `HWInit`.
    pub fn init(&self, hw: &dyn HardwareBackend, target: &Rc<dyn BufferInterface>) -> bool {
        *self.target.borrow_mut() = Some(target.clone());
        self.st.borrow_mut().width = target.width().cast_signed();
        self.st.borrow_mut().height = target.height().cast_signed();
        if hw.hw_init() {
            self.st.borrow_mut().state_dirty = true;
            return true;
        }
        *self.target.borrow_mut() = None;
        false
    }

    /// `GetCanvasArea`: the target's buffer area.
    pub fn get_canvas_area(&self, area: &mut Rect) {
        if let Some(t) = self.target.borrow().as_ref() {
            *area = t.get_buffer_area();
        }
    }

    /// `SetClipRect`: clipped to the target; the transform follows the clip.
    pub fn set_clip_rect(&self, clip: &Rect) {
        self.st.borrow_mut().clip = *clip;
        let area = self.target.borrow().as_ref().map_or_default(|t| t.get_buffer_area());
        self.st.borrow_mut().clip = DrawContext::intersect(clip, &area);
        self.st.borrow_mut().transform_dirty = true;
    }

    /// `SetColorTable`: 0xAARRGGBB becomes the vertex color 0xAABBGGRR
    /// (rotated left 8 bits, then byte-swapped). The original does not
    /// check the range (only 0..4 is used).
    pub fn set_color_table(&self, start: i32, count: i32, colors: &[u32]) {
        let mut table = self.st.borrow().colors;
        // The bound is the caller's `count`, not the slice length: an overlong count must still panic.
        #[allow(
            clippy::needless_range_loop,
            reason = "a count longer than the slice must panic only when the read is reached, which a sliced iterator would not do"
        )]
        for i in 0..count.max(0).wrap::<usize>() {
            let at = i64::from(start) + i.wrap::<i64>();
            if (0..4).contains(&at) {
                table[at.wrap::<usize>()] = colors[i].rotate_left(8).swap_bytes();
            }
        }
        self.st.borrow_mut().colors = table;
    }

    /// `SetBltSource`: the source goes to `HWSetImage`; `out` gets the area it
    /// covers, scaled (with the original's inlined ceil of `x * s - 0.5`)
    /// and moved by the truncated position.
    #[allow(clippy::too_many_arguments)]
    pub fn set_blt_source(
        &self,
        hw: &dyn HardwareBackend,
        source: Option<&Rc<dyn BufferInterface>>,
        x: f32,
        y: f32,
        scale_x: f32,
        scale_y: f32,
        out: &mut Rect,
    ) -> bool {
        self.st.borrow_mut().state_dirty = true;
        let ok = match source {
            Some(s) => {
                *self.blt_source.borrow_mut() = Some(s.clone());
                hw.hw_set_image(Some(s))
            }
            None => false,
        };
        let Some(source) = source.filter(|_| ok) else {
            hw.hw_set_image(None);
            *self.blt_source.borrow_mut() = None;
            return false;
        };
        self.st.borrow_mut().blt_pos = (x, y);
        self.st.borrow_mut().blt_scale = (scale_x, scale_y);
        let dev = (scale_y + -1.0).abs() + (scale_x + -1.0).abs();
        self.st.borrow_mut().stretched = dev > 1e-5f32;
        let area = source.get_buffer_area();
        if self.st.borrow().stretched {
            out.left = ceil_magic(area.left.to_f32_lossy() * scale_x + -0.5);
            out.top = ceil_magic(area.top.to_f32_lossy() * scale_y + -0.5);
            out.right = ceil_magic(area.right.to_f32_lossy() * scale_x + -0.5);
            out.bottom = ceil_magic(area.bottom.to_f32_lossy() * scale_y + -0.5);
        } else {
            *out = area;
        }
        let (ox, oy) = (cvttss2si(x), cvttss2si(y));
        out.left = out.left.wrapping_add(ox);
        out.right = out.right.wrapping_add(ox);
        out.top = out.top.wrapping_add(oy);
        out.bottom = out.bottom.wrapping_add(oy);
        true
    }

    /// Whether blt textures are filtered: when stretched (HD UI: unless
    /// the stretch is the HD scale's alone, `blt_nearest`).
    fn filtered(&self) -> bool {
        self.st.borrow().stretched && !self.st.borrow().blt_nearest
    }

    pub fn clear_blt_tiling(&self) {
        self.st.borrow_mut().tiling = false;
    }

    pub fn set_blt_tiling(&self, tile: &Rect) {
        self.st.borrow_mut().tiling = true;
        self.st.borrow_mut().tile = *tile;
    }

    /// `SetGradientTransform`: per channel, the x and y steps in 16.16
    /// (×16711680 = 255 × 65536) and the base in 8.24 with the rounding
    /// half (0x800000) added, moved so the gradient origin is at (x, y).
    pub fn set_gradient_transform(&self, matrix: Option<&[[f32; 4]; 3]>, x: f32, y: f32) {
        let Some(m) = matrix else {
            self.st.borrow_mut().gradient_on = false;
            return;
        };
        let mut g = self.st.borrow().gradient;
        for i in 0..4 {
            let dx = cvttsd2si((f64::from(m[1][i] * 16711680.0f32) + 0.5).floor());
            g[1][i] = dx;
            let dy = cvttsd2si((f64::from(m[2][i] * 16711680.0f32) + 0.5).floor());
            g[2][i] = dy;
            let moved = f64::from(dy.to_f32_lossy() * y + dx.to_f32_lossy() * x);
            let base = (f64::from(m[0][i]) * 16711680.0 - moved).to_f32_lossy();
            let b = cvttsd2si((f64::from(base) + 0.5).floor());
            g[0][i] = (b << 8).wrapping_add(0x80_0000);
        }
        self.st.borrow_mut().gradient = g;
        self.st.borrow_mut().gradient_on = true;
    }

    pub fn set_alpha_blend(&self, mode: i32) {
        self.st.borrow_mut().alpha_blend = mode > 0;
        self.st.borrow_mut().alpha_blend_full = mode > 1;
        self.st.borrow_mut().state_dirty = true;
    }

    pub fn set_blt_modulate(&self, on: bool) {
        self.st.borrow_mut().blt_modulate = on;
        self.st.borrow_mut().state_dirty = true;
    }

    pub fn set_antialiasing(&self, on: bool) {
        self.st.borrow_mut().antialiasing = on;
    }

    /// Suspend: everything is set again after a resume.
    pub fn suspend(&self) {
        self.st.borrow_mut().state_dirty = true;
        self.st.borrow_mut().transform_dirty = true;
    }

    /// Draw: rects and triangles are drawn, everything else goes back to
    /// the context for tessellation.
    pub fn draw(&self, hw: &dyn HardwareBackend, op: u32, points: &[f32], count: i32) -> i32 {
        if op != op::FILL_RECT && op != op::FILL_TRI {
            return draw_result::TESSELATE;
        }
        if self.st.borrow().state_dirty {
            hw.hw_update_state();
            self.st.borrow_mut().state_dirty = false;
        }
        if self.st.borrow().transform_dirty {
            self.update_transform(hw);
        }
        if op == op::FILL_TRI {
            self.draw_triangles(hw, points, count);
        } else {
            self.draw_rects(hw, points, count);
        }
        draw_result::HANDLED
    }

    /// `UpdateTransform`: viewport = clip rect, and an orthographic matrix
    /// mapping it to clip space (z fixed at 0.5).
    pub fn update_transform(&self, hw: &dyn HardwareBackend) {
        self.st.borrow_mut().transform_dirty = false;
        let c = self.st.borrow().clip;
        if c.right > c.left && c.bottom > c.top {
            hw.hw_set_viewport(&c);
            let c = self.st.borrow().clip;
            let sx = 2.0f32 / c.right.wrapping_sub(c.left).to_f32_lossy();
            let sy = -2.0f32 / c.bottom.wrapping_sub(c.top).to_f32_lossy();
            let mut m = [0.0f32; 16];
            m[0] = sx;
            m[5] = sy;
            m[12] = -1.0 - c.left.to_f32_lossy() * sx;
            m[13] = 1.0 - c.top.to_f32_lossy() * sy;
            m[14] = 0.5;
            m[15] = 1.0;
            hw.hw_set_transform(&m);
        } else {
            hw.hw_set_transform(&NULL_ORTHO);
        }
    }

    /// ComputeGradientColor(x, y) with x, y in 24.8: the top byte of each
    /// channel, packed as a vertex color.
    pub fn compute_gradient_color(&self, x: i32, y: i32) -> u32 {
        let g = self.st.borrow().gradient;
        let ch = |i: usize| {
            g[0][i].wrapping_add(g[1][i].wrapping_mul(x)).wrapping_add(g[2][i].wrapping_mul(y)).cast_unsigned()
        };
        (ch(0) >> 24) | ((ch(1) >> 16) & 0xff00) | ((ch(2) >> 8) & 0xff_0000) | (ch(3) & 0xff00_0000)
    }

    /// The fragment lists of `HWGetImageFragments` (cleared first).
    fn image_fragments(&self, hw: &dyn HardwareBackend) -> (Vec<ImageTexture>, Vec<ImageFragment>) {
        let (mut textures, mut fragments) = (Vec::new(), Vec::new());
        hw.hw_get_image_fragments(&mut textures, &mut fragments);
        (textures, fragments)
    }

    /// `DrawTriangles`: untextured triangles go straight to the backend.
    /// With a blt source, the triangles' bounding box (clipped) is mapped
    /// back to source pixels and `DrawTriangleBlt` draws them once per
    /// fragment, or once per tile repetition when tiling.
    fn draw_triangles(&self, hw: &dyn HardwareBackend, points: &[f32], count: i32) {
        let n = count.max(0).wrap::<usize>();
        let source = self.blt_source.borrow().clone();
        let color = if source.is_none() { self.st.borrow().colors[0] } else { 0xffff_ffff };
        {
            let mut v = self.vertices.borrow_mut();
            if let Some(first) = v.first() {
                self.st.borrow_mut().stale_first = Some(*first);
            }
            v.resize(n, Vertex::default());
            for (i, vert) in v.iter_mut().enumerate() {
                let (x, y) = (points[i * 2], points[i * 2 + 1]);
                let c = if self.st.borrow().gradient_on {
                    self.compute_gradient_color(
                        cvttsd2si((f64::from(x * 256.0f32) + 0.5).floor()),
                        cvttsd2si((f64::from(y * 256.0f32) + 0.5).floor()),
                    )
                } else {
                    color
                };
                *vert = Vertex { x, y, z: 0.5, color: c, u: 0.0, v: 0.0 };
            }
        }
        let Some(source) = source else {
            hw.hw_draw_triangle_list(&self.vertices.borrow());
            return;
        };
        // The original reads the source's area here without using it.
        let _ = source.get_buffer_area();
        let saved_clip = self.st.borrow().clip;
        let bbox = {
            let v = self.vertices.borrow();
            // With no vertices the original reads whatever the vector's
            // first slot last held (nothing at all before the first draw:
            // a null pointer there).
            let first = v.first().copied().or(self.st.borrow().stale_first);
            let (x0, y0) = first.map_or((0.0, 0.0), |p| (p.x, p.y));
            let (mut minx, mut miny, mut maxx, mut maxy) = (x0, y0, x0, y0);
            for p in v.iter().skip(1) {
                if minx > p.x {
                    minx = p.x;
                } else if p.x > maxx {
                    maxx = p.x;
                }
                if miny > p.y {
                    miny = p.y;
                } else if p.y > maxy {
                    maxy = p.y;
                }
            }
            trunc4([(minx + -0.5).ceil(), (miny + -0.5).ceil(), (maxx + -0.5).ceil(), (maxy + -0.5).ceil()])
        };
        let clip = self.st.borrow().clip;
        let r = if clip.left < bbox.right && clip.right > bbox.left && clip.top < bbox.bottom && clip.bottom > bbox.top
        {
            Rect::new(
                if clip.left < bbox.left { bbox.left } else { clip.left },
                if clip.top < bbox.top { bbox.top } else { clip.top },
                if clip.right > bbox.right { bbox.right } else { clip.right },
                if clip.bottom > bbox.bottom { bbox.bottom } else { clip.bottom },
            )
        } else {
            Rect::default()
        };
        let (bx, by) = self.st.borrow().blt_pos;
        let (sx, sy) = self.st.borrow().blt_scale;
        let s = trunc4([
            (r.left.to_f32_lossy() - bx) / sx,
            (r.top.to_f32_lossy() - by) / sy,
            (r.right.to_f32_lossy() - bx) / sx,
            (r.bottom.to_f32_lossy() - by) / sy,
        ]);
        if self.st.borrow().tiling {
            let tile = self.st.borrow().tile;
            let th = tile.bottom.wrapping_sub(tile.top).to_f32_lossy();
            let inv_th = 1.0f32 / th;
            let row0 = cvttss2si((s.top.to_f32_lossy() * inv_th).floor());
            let row1 = cvttss2si((s.bottom.to_f32_lossy() * inv_th).ceil());
            if row0 < row1 {
                let tw = tile.right.wrapping_sub(tile.left).to_f32_lossy();
                let step_x = sx * tw;
                let step_y = sy * th;
                let inv_tw = 1.0f32 / tw;
                let col0 = cvttss2si((s.left.to_f32_lossy() * inv_tw).floor());
                let col1 = cvttss2si((s.right.to_f32_lossy() * inv_tw).ceil());
                for row in row0..row1 {
                    if col0 >= col1 {
                        continue;
                    }
                    let ty = row.to_f32_lossy() * step_y;
                    for col in col0..col1 {
                        let (x, y) = self.st.borrow().blt_pos;
                        self.draw_triangle_blt(hw, col.to_f32_lossy() * step_x + x, y + ty, &tile);
                    }
                }
            }
        } else {
            self.draw_triangle_blt(hw, bx, by, &s);
        }
        self.set_clip_rect(&saved_clip);
    }

    /// `DrawTriangleBlt`: for each texture fragment overlapping `rect`
    /// (source pixels), sets texture coordinates on all vertices, clips to
    /// the fragment and draws the whole triangle list.
    fn draw_triangle_blt(&self, hw: &dyn HardwareBackend, x: f32, y: f32, rect: &Rect) {
        let nverts = self.vertices.borrow().len();
        let (textures, fragments) = self.image_fragments(hw);
        if textures.is_empty() {
            return;
        }
        let (ix, iy) = (cvttss2si(x), cvttss2si(y));
        let (sx, sy) = self.st.borrow().blt_scale;
        let mut frags = fragments.iter();
        for t in &textures {
            let w = t.size.0.cast_signed().to_f32_lossy();
            let h_scaled = t.size.1.cast_signed().to_f32_lossy() * sy;
            hw.hw_set_texture(t.texture, self.filtered(), false);
            if t.fragment_count == 0 {
                continue;
            }
            let inv_w = 1.0f32 / (sx * w);
            let inv_h = 1.0f32 / h_scaled;
            for _ in 0..t.fragment_count {
                let Some(f) = frags.next() else { break };
                let img = f.image;
                if !(rect.right > img.left && rect.left < img.right && rect.bottom > img.top && rect.top < img.bottom) {
                    continue;
                }
                if nverts.trunc::<i32>() > 0 {
                    for v in self.vertices.borrow_mut().iter_mut() {
                        v.u = (f.tile.left.to_f32_lossy() + ((v.x - x) - img.left.to_f32_lossy())) * inv_w;
                        v.v = (f.tile.top.to_f32_lossy() + ((v.y - y) - img.top.to_f32_lossy())) * inv_h;
                    }
                }
                let clip = Rect::new(
                    cvttss2si(sx * f.tile.left.to_f32_lossy()).wrapping_add(ix),
                    cvttss2si(sy * f.tile.top.to_f32_lossy()).wrapping_add(iy),
                    cvttss2si(sx * f.tile.right.to_f32_lossy()).wrapping_add(ix),
                    cvttss2si(sy * f.tile.bottom.to_f32_lossy()).wrapping_add(iy),
                );
                self.set_clip_rect(&clip);
                self.update_transform(hw);
                hw.hw_draw_triangle_list(&self.vertices.borrow());
            }
        }
    }

    /// `DrawRects`: each rect becomes a quad (left, top), (left, bottom),
    /// (right, bottom), (right, top). With a blt source the rects are
    /// mapped to source pixels and cut along the texture fragments (and
    /// along the tile repetitions when tiling), one quad list per texture.
    fn draw_rects(&self, hw: &dyn HardwareBackend, points: &[f32], count: i32) {
        let color = self.st.borrow().colors[0];
        let vert = |x: f32, y: f32, u: f32, v: f32| Vertex { x, y, z: 0.5, color, u, v };
        let n = count >> 1;
        let rects = |i: usize| [points[i * 4], points[i * 4 + 1], points[i * 4 + 2], points[i * 4 + 3]];
        if self.blt_source.borrow().is_none() {
            {
                let mut v = self.vertices.borrow_mut();
                if let Some(first) = v.first() {
                    self.st.borrow_mut().stale_first = Some(*first);
                }
                v.clear();
                for i in 0..n.max(0).wrap::<usize>() {
                    let [l, t, r, b] = rects(i);
                    v.extend_from_slice(&[
                        vert(l, t, 0.0, 0.0),
                        vert(l, b, 0.0, 0.0),
                        vert(r, b, 0.0, 0.0),
                        vert(r, t, 0.0, 0.0),
                    ]);
                }
            }
            hw.hw_draw_quad_list(&self.vertices.borrow());
            return;
        }
        let (bx, by) = self.st.borrow().blt_pos;
        let (sx, sy) = self.st.borrow().blt_scale;
        let (inv_sx, inv_sy) = (1.0f32 / sx, 1.0f32 / sy);
        let nrects = n.max(0).wrap::<usize>();
        let src: Vec<[f32; 4]> = (0..nrects)
            .map(|i| {
                let [l, t, r, b] = rects(i);
                [(l - bx) * inv_sx, (t - by) * inv_sy, (r - bx) * inv_sx, (b - by) * inv_sy]
            })
            .collect();
        let have_rects = nrects > 0;
        let (textures, fragments) = self.image_fragments(hw);
        let mut frags = fragments.iter();
        for t in &textures {
            hw.hw_set_texture(t.texture, self.filtered(), false);
            let tw = t.size.0.cast_signed().to_f32_lossy();
            let th = t.size.1.cast_signed().to_f32_lossy();
            {
                let mut v = self.vertices.borrow_mut();
                if let Some(first) = v.first() {
                    self.st.borrow_mut().stale_first = Some(*first);
                }
                v.clear();
            }
            if t.fragment_count != 0 {
                let inv_tw = 1.0f32 / tw;
                let inv_th = 1.0f32 / th;
                for _ in 0..t.fragment_count {
                    let Some(f) = frags.next() else { break };
                    let mut out = self.vertices.borrow_mut();
                    // Texture coordinates of a point (x, y) of the source
                    // inside this fragment.
                    let uv_u = |x: f32| (f.tile.left.to_f32_lossy() + (x - f.image.left.to_f32_lossy())) * inv_tw;
                    let uv_v = |y: f32| (f.tile.top.to_f32_lossy() + (y - f.image.top.to_f32_lossy())) * inv_th;
                    if self.st.borrow().tiling {
                        let tile = self.st.borrow().tile;
                        if f.image == tile {
                            // The tile is this whole fragment: one quad per
                            // rect with wrapping texture coordinates.
                            hw.hw_set_texture(t.texture, self.filtered(), true);
                            if !have_rects {
                                continue;
                            }
                            for (i, s) in src.iter().enumerate() {
                                let [l, tp, r, b] = rects(i);
                                let (u0, tex_u, u1, tex_v) =
                                    (s[0] * inv_tw, s[1] * inv_th, s[2] * inv_tw, s[3] * inv_th);
                                out.extend_from_slice(&[
                                    vert(l, tp, u0, tex_u),
                                    vert(l, b, u0, tex_v),
                                    vert(r, b, u1, tex_v),
                                    vert(r, tp, u1, tex_u),
                                ]);
                            }
                        } else if tile.right > f.image.left
                            && tile.left < f.image.right
                            && tile.bottom > f.image.top
                            && tile.top < f.image.bottom
                            && n > 0
                        {
                            self.tiled_quads(&mut out, f, &tile, &src, (bx, by), (sx, sy), &vert, &uv_u, &uv_v);
                        }
                    } else if have_rects {
                        for s in &src {
                            let (b, ok) = intersect_f(*s, &f.image);
                            if !ok {
                                continue;
                            }
                            let (x0, y0) = (b[0] * sx + bx, b[1] * sy + by);
                            let (u0, tex_u) = (uv_u(b[0]), uv_v(b[1]));
                            let (x1, y1) = (sx * b[2] + bx, sy * b[3] + by);
                            let (u1, tex_v) = (uv_u(b[2]), uv_v(b[3]));
                            out.extend_from_slice(&[
                                vert(x0, y0, u0, tex_u),
                                vert(x0, y1, u0, tex_v),
                                vert(x1, y1, u1, tex_v),
                                vert(x1, y0, u1, tex_u),
                            ]);
                        }
                    }
                }
            }
            hw.hw_draw_quad_list(&self.vertices.borrow());
        }
    }

    /// The tiled case of `DrawRects` for a fragment that is only part of the
    /// tile: every repetition of the tile under each rect, clipped to the
    /// tile and to the fragment.
    #[allow(clippy::too_many_arguments)]
    fn tiled_quads(
        &self,
        out: &mut Vec<Vertex>,
        f: &ImageFragment,
        tile: &Rect,
        src: &[[f32; 4]],
        (bx, by): (f32, f32),
        (sx, sy): (f32, f32),
        vert: &dyn Fn(f32, f32, f32, f32) -> Vertex,
        uv_u: &dyn Fn(f32) -> f32,
        uv_v: &dyn Fn(f32) -> f32,
    ) {
        for s in src {
            let tw = tile.right.wrapping_sub(tile.left);
            let th = tile.bottom.wrapping_sub(tile.top);
            let row0 = cvttss2si((s[1] / th.to_f32_lossy()).floor());
            let row1 = cvttss2si((s[3] / th.to_f32_lossy()).ceil());
            if row0 >= row1 {
                continue;
            }
            let col0 = cvttss2si((s[0] / tw.to_f32_lossy()).floor());
            let col1 = cvttss2si((s[2] / tw.to_f32_lossy()).ceil());
            for row in row0..row1 {
                if col0 >= col1 {
                    continue;
                }
                let rowf = row.to_f32_lossy();
                for col in col0..col1 {
                    let offx =
                        tile.left.wrapping_sub(tile.right.wrapping_sub(tile.left).wrapping_mul(col)).to_f32_lossy();
                    let offy =
                        tile.top.wrapping_sub(tile.bottom.wrapping_sub(tile.top).wrapping_mul(row)).to_f32_lossy();
                    let moved = [offx + s[0], offy + s[1], offx + s[2], offy + s[3]];
                    let (a, _) = intersect_f(moved, tile);
                    let (b, ok) = intersect_f(a, &f.image);
                    if !ok {
                        continue;
                    }
                    let (tlf, ttf) = (tile.left.to_f32_lossy(), tile.top.to_f32_lossy());
                    let col_x = col.to_f32_lossy() * (tile.right.wrapping_sub(tile.left).to_f32_lossy() * sx);
                    let row_y = (tile.bottom.wrapping_sub(tile.top).to_f32_lossy() * sy) * rowf;
                    let x0 = (b[0] - tlf) * sx + bx + col_x;
                    let y0 = (b[1] - ttf) * sy + by + row_y;
                    let x1 = (b[2] - tlf) * sx + bx + col_x;
                    let y1 = (b[3] - ttf) * sy + by + row_y;
                    let (u0, v_top, u1, v_bottom) = (uv_u(b[0]), uv_v(b[1]), uv_u(b[2]), uv_v(b[3]));
                    out.extend_from_slice(&[
                        vert(x0, y0, u0, v_top),
                        vert(x0, y1, u0, v_bottom),
                        vert(x1, y1, u1, v_bottom),
                        vert(x1, y0, u1, v_top),
                    ]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ceil_magic_is_ceil_for_small_values() {
        for v in [-3.5f32, -3.0, -0.5, -0.25, 0.0, 0.25, 0.5, 1.0, 1.5, 2.0, 2.3, 2.5, 3.0, 99.99, 1000.5] {
            assert_eq!(ceil_magic(v), v.ceil().trunc_sat::<i32>(), "{v}");
        }
    }

    #[test]
    fn vertex_color_is_abgr() {
        let s = HardwareState::new();
        s.set_color_table(0, 2, &[0x11223344, 0xff000000]);
        assert_eq!(s.st.borrow().colors[0], 0x11443322);
        assert_eq!(s.st.borrow().colors[1], 0xff000000);
    }
}
