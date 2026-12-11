//! The engine that draws into plain buffers with the software span renderers, and its factory.
//! Engine state, 240 bytes in total:
//! i32 reference count.
//! Target buffer, locked with 0x8040 (write) while attached.
//! Width and height, copied from the surface description.
//! Clip rectangle.
//! Blt source buffer.
//! i32 blt offset x and y in source pixels; scaled when stretched.
//! i32 blt scale x and y (16.16 fixed point).
//! i32 inverse blt scale x and y (16.16).
//! u8 flags: stretched, alpha blend, modulate, antialiasing.
//! Gradient info (48 bytes).
//! u8 gradient set flag and u8 target locked flag.
//! Surface description of the target.
//! u32 bytes per pixel.
//! Tile rectangle (set by blt tiling) and u8 tiling flag.
//! i32 width and height of the area the blt source covers.
//! Span renderer.
//! u32 colors[4] (ARGB) and u32 native colors[4].

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::Object;
use framework::math::Rect;

use crate::buffer::BufferInterface;
use crate::color_type::ct;
use crate::draw::interfaces::{DrawContextEngine, DrawContextEngineFactory, draw_result, op};
use crate::draw::soft_render::{BltInfo, GradientInfo, SpanRenderer, SurfaceMem};
use crate::draw::span_list::SpanList;
use crate::draw::x86::{cvttss2si, floor_to_int};
use crate::surface::BufferSurfaceDesc;
use framework::cast::*;

/// The lock the engine holds on its target between init and shutdown (write lock, `0x8040`).
const TARGET_LOCK: u32 = 0x8040;
/// The lock `DrawPreclippedSpanList` takes on the blt source.
const SOURCE_LOCK: u32 = 0x800;

/// `d_100a27fa0`: `cBltInfo::srcFormat` of color types 2..=9 (type 3 is
/// refused before the table is read).
const BLT_SOURCE_FORMAT: [u32; 8] = [6, 0, 2, 3, 1, 0, 5, 4];

/// `(int)floor((double)v + 0.5)`, the rounding of `SetBltSource` and
/// `SetGradientTransform` (`roundsd $9` after adding 0.5).
fn round_half_up(v: f32) -> i32 {
    floor_to_int(f64::from(v))
}

/// The inlined ceilf of `SetBltSource`: `v - 0.5` rounded up with the
/// 1.5·2^23 trick, in single precision, as the SSE code does it.
fn magic_ceil(v: f32) -> i32 {
    let m = v + -0.5f32;
    let t = (0.5f32 + m) + 12582912.0f32;
    let bits = t.to_bits().cast_signed();
    let up = bits.wrapping_sub(1262485504);
    let down = bits.wrapping_sub(1262485505);
    if down.to_f32_lossy() == m { down } else { up }
}

/// The plain-data part of [`DrawContextRenderToBuffer`].
struct RenderToBufferState {
    /// 0x18: width and height, kept like the original (not read again).
    size: (u32, u32),
    /// 0x20
    clip: Rect,
    /// 0x38
    blt_offset: (i32, i32),
    /// 0x40
    blt_scale: (i32, i32),
    /// 0x48
    blt_inv_scale: (i32, i32),
    /// 0x50
    stretched: bool,
    /// 0x51
    alpha_blend: bool,
    /// 0x52
    modulate: bool,
    /// 0x53
    antialiasing: bool,
    /// 0x54
    gradient: GradientInfo,
    /// 0x84
    gradient_set: bool,
    /// 0x85
    locked: bool,
    /// 0xa8
    bytes_per_pixel: u32,
    /// 0xac
    tile: Rect,
    /// 0xbc
    tiling: bool,
    /// 0xc0
    blt_size: (i32, i32),
    /// 0xc8
    renderer: Option<SpanRenderer>,
    /// 0xd0
    colors: [u32; 4],
    /// 0xe0
    native_colors: [u32; 4],
}

const _: () = {
    const fn ss<T: Send + Sync>() {}
    ss::<RenderToBufferState>()
};

impl RenderToBufferState {
    fn new() -> Self {
        Self {
            size: (0, 0),
            clip: Rect::default(),
            blt_offset: (0, 0),
            blt_scale: (0, 0),
            blt_inv_scale: (0, 0),
            stretched: false,
            alpha_blend: false,
            modulate: false,
            antialiasing: false,
            gradient: GradientInfo::default(),
            gradient_set: false,
            locked: false,
            bytes_per_pixel: 0,
            tile: Rect::default(),
            tiling: false,
            blt_size: (0, 0),
            renderer: None,
            colors: [0; 4],
            native_colors: [0; 4],
        }
    }
}

impl DrawContextRenderToBuffer {
    /// Reads plain state; the borrow ends when `f` returns.
    fn rd<R>(&self, f: impl FnOnce(&RenderToBufferState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state; `f` must not call back into `self`.
    fn upd<R>(&self, f: impl FnOnce(&mut RenderToBufferState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }
}

/// DrawContextRenderToBuffer.
pub struct DrawContextRenderToBuffer {
    /// Plain-data fields; reached only through short `rd`/`upd` closures.
    st: RefCell<RenderToBufferState>,
    /// 0x10
    target: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// 0x30
    blt_source: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// 0x88
    desc: Cell<BufferSurfaceDesc>,
}

impl DrawContextRenderToBuffer {
    pub fn new() -> Rc<DrawContextRenderToBuffer> {
        Rc::new(DrawContextRenderToBuffer {
            target: RefCell::new(None),
            st: RefCell::new(RenderToBufferState::new()),
            blt_source: RefCell::new(None),
            desc: Cell::new(BufferSurfaceDesc::default()),
        })
    }

    fn target(&self) -> Option<Rc<dyn BufferInterface>> {
        self.target.borrow().clone()
    }

    /// The cached surface description, with the target's UI layer flag as it is now (port-only:
    /// the front end can make the screen the layer after its context attached).
    fn current_desc(&self) -> BufferSurfaceDesc {
        let mut d = self.desc.get();
        d.layer = self.target.borrow().as_ref().is_some_and(|t| t.is_alpha_layer());
        d
    }

    /// The span renderer of a color type (Init's switch): 4 (X1R5G5B5) is
    /// drawn as 1555, type 3 and unknown types have none.
    fn renderer_for(color_type: u32) -> Option<SpanRenderer> {
        match color_type {
            ct::BYTE8 => Some(SpanRenderer::R8),
            ct::RGB555 | ct::ARGB1555 => Some(SpanRenderer::R1555),
            ct::RGB565 => Some(SpanRenderer::R565),
            ct::ARGB4444 => Some(SpanRenderer::R4444),
            ct::XRGB8888 | ct::ARGB8888 => Some(SpanRenderer::R8888),
            _ => None,
        }
    }

    /// FillAntialiasedPolygon(const float*, int): the polygon is rasterized
    /// at 8× resolution in both axes (SpanList on the points scaled by
    /// 8); every target row collects the coverage of its 8 sub-rows per
    /// pixel (0..64) and is blended into the target with color 0, pixel by
    /// pixel through GetPixel/SetPixel, when the next row starts.
    fn fill_antialiased_polygon(&self, points: &[f32], count: i32) {
        if count < 3 {
            return;
        }
        let Some(target) = self.target() else { return };
        let n = count.wrap::<usize>();
        let mut pts = vec![0.0f32; n * 2];
        let (mut xmin, mut ymin) = (points[0] * 8.0, points[1] * 8.0);
        let (mut xmax, mut ymax) = (xmin, ymin);
        pts[0] = xmin;
        pts[1] = points[1] * 8.0;
        for i in 1..n {
            let x = points[i * 2] * 8.0;
            let y = points[i * 2 + 1] * 8.0;
            pts[i * 2] = x;
            pts[i * 2 + 1] = y;
            if xmin > x {
                xmin = x;
            } else if x > xmax {
                xmax = x;
            }
            if ymin > y {
                ymin = y;
            } else if y > ymax {
                ymax = y;
            }
        }
        let mut list = SpanList::new();
        list.set_polygon_simple(&pts, count);
        let _ = target.width();
        let height = target.height().cast_signed();
        let ceil_half = |v: f32| cvttss2si((v + -0.5f32).ceil());
        let clip = self.rd(|s| s.clip);
        let x0 = (ceil_half(xmin) >> 3).max(clip.left);
        let x1 = ((ceil_half(xmax) + 7) >> 3).min(clip.right);
        let y0 = (ceil_half(ymin) >> 3).max(clip.top);
        let y1 = ((ceil_half(ymax) + 7) >> 3).min(clip.bottom);
        // (The original compares with cmovl/cmovg: the max/min above.)
        if x1 - x0 <= 0 || y1 <= y0 {
            return;
        }
        let w = (x1 - x0).wrap::<usize>();
        let mut coverage = vec![0u8; w];
        let (sy0, sy1, sx0, sx1) = (y0 << 3, y1 << 3, x0 << 3, x1 << 3);
        let colors = self.rd(|s| s.colors);
        let native = self.rd(|s| s.native_colors)[0];
        let (red, green, blue) = (colors[0] >> 16 & 0xff, colors[0] >> 8 & 0xff, colors[0] & 0xff);
        let mut row = -1i32;
        let layer = target.is_alpha_layer() && target.get_bytes_per_pixel() == 4;
        let mut it = list.spans.iter().peekable();
        loop {
            // The sentinel row -1 after the last span flushes the last row.
            let span = it.next();
            let sy = span.map_or(-1, |s| s.y);
            let r = sy >> 3;
            if r != row {
                if row >= 0 && row < height {
                    for (i, c) in coverage.iter_mut().enumerate() {
                        let a = (u32::from(*c) * 255) >> 6;
                        if a != 0 {
                            let x = (x0 + i.trunc::<i32>()).cast_unsigned();
                            if a == 255 {
                                target.set_pixel(x, row.cast_unsigned(), native);
                            } else {
                                let px = target.get_pixel(x, row.cast_unsigned());
                                let (r0, g0, b0) = target
                                    .convert_native_value_to_rgb(px)
                                    .map_or((0, 0, 0), |(r, g, b)| (u32::from(r), u32::from(g), u32::from(b)));
                                let mix = |to: u32, from: u32| {
                                    (to.wrapping_sub(from).wrapping_mul(a).wrapping_add(0x80) >> 8)
                                        .wrapping_add(from)
                                        .trunc::<u8>()
                                };
                                let v = target.convert_rgb_value_to_native(mix(red, r0), mix(green, g0), mix(blue, b0));
                                // This exists only in Avenue, not in the original UI layer: the
                                // coverage goes into the alpha byte.
                                let v = if layer {
                                    v & 0x00ff_ffff | crate::surface::layer_over_alpha(px >> 24, a) << 24
                                } else {
                                    v
                                };
                                target.set_pixel(x, row.cast_unsigned(), v);
                            }
                        }
                        *c = 0;
                    }
                }
                row = r;
            }
            let Some(s) = span else { break };
            if sy < sy0 || sy >= sy1 {
                continue;
            }
            let a = i32::from(s.x0).max(sx0);
            let b = i32::from(s.x1).min(sx1);
            if b <= a {
                continue;
            }
            let (c0, c1) = (a >> 3, b >> 3);
            if c0 == c1 {
                let k = (c0 - x0).wrap::<usize>();
                coverage[k] = coverage[k].wrapping_add((b - a).trunc::<u8>());
                continue;
            }
            let k = (c0 - x0).wrap::<usize>();
            coverage[k] = coverage[k].wrapping_add((8 - (a & 7)).trunc::<u8>());
            for c in c0 + 1..c1 {
                let k = (c - x0).wrap::<usize>();
                coverage[k] = coverage[k].wrapping_add(8);
            }
            if b & 7 != 0 {
                let k = (c1 - x0).wrap::<usize>();
                coverage[k] = coverage[k].wrapping_add((b - c1 * 8).trunc::<u8>());
            }
        }
    }
}

impl Object for DrawContextRenderToBuffer {
    // Exposes the base unknown interface and the draw context engine interface.
    framework::interfaces! { DrawContextRenderToBuffer {
        dyn Object,
        dyn DrawContextEngine,
    } }
}

impl DrawContextEngine for DrawContextRenderToBuffer {
    /// Init: locks the target for writing (until Shutdown or Suspend),
    /// picks the span renderer for its color type and caches its surface.
    /// Types without a renderer (3, unknown) fail and drop the target.
    fn init(&self, target: &Rc<dyn BufferInterface>) -> bool {
        self.shutdown();
        *self.target.borrow_mut() = Some(target.clone());
        if !target.lock(TARGET_LOCK) {
            *self.target.borrow_mut() = None;
            return false;
        }
        let Some(renderer) = Self::renderer_for(target.get_color_type().color_type) else {
            *self.target.borrow_mut() = None;
            return false;
        };
        self.upd(|s| s.renderer = Some(renderer));
        let width = target.width();
        let height = target.height();
        let desc = BufferSurfaceDesc {
            bits: target.get_color_surface_bits(),
            stride: target.get_color_surface_stride().cast_unsigned().wrap::<isize>(),
            width,
            height,
            color_type: target.get_color_type().color_type,
            bytes_per_pixel: target.get_bytes_per_pixel(),
            layer: target.is_alpha_layer(),
        };
        self.desc.set(desc);
        let new_val = (width, height);
        self.upd(|s| s.size = new_val);
        self.upd(|s| s.bytes_per_pixel = target.get_bytes_per_pixel());
        self.upd(|s| s.tiling = false);
        self.upd(|s| s.locked = true);
        true
    }

    /// Shutdown: frees the renderer and unlocks (if still locked) and drops
    /// the target. The lock flag itself is left as is.
    fn shutdown(&self) {
        self.upd(|s| s.renderer = None);
        let Some(target) = self.target() else { return };
        if self.rd(|s| s.locked) {
            target.unlock(TARGET_LOCK);
        }
        *self.target.borrow_mut() = None;
    }

    /// `GetCanvasArea`: the target's buffer area. Without a target the
    /// original calls through the null pointer and faults; here `area`
    /// is left as it is.
    fn get_canvas_area(&self, area: &mut Rect) {
        if let Some(t) = self.target() {
            *area = t.get_buffer_area();
        }
    }

    fn set_clip_rect(&self, clip: &Rect) {
        let new_val = *clip;
        self.upd(|s| s.clip = new_val);
    }

    /// Sets ARGB colors and their native values, one entry after the other: entry `k` writes its ARGB color to `colors[k]` and its native value (converted by the target) to `native[k]`.
    /// Indices past 3 are not checked: an ARGB color with k >= 4 lands on native slot k - 4 (and is drawn as is) while its native value falls past the end of the block. A native value with k < 0 lands on ARGB color k + 4 while its ARGB color falls over the fields before the table.
    /// Writes that land inside the block are kept; the others are dropped rather than corrupting memory.
    /// The context always sends (0, 4).
    /// A negative count does nothing. Colors are read only up to the length of the caller's array, even if `count` is larger.
    /// Without a target (before init, after shutdown, or after a failed init) the ARGB colors are kept and the native values are left alone.
    fn set_color_table(&self, start: i32, count: i32, colors: &[u32]) {
        let (argb, native) = (self.rd(|s| s.colors), self.rd(|s| s.native_colors));
        let mut block = [argb[0], argb[1], argb[2], argb[3], native[0], native[1], native[2], native[3]];
        let target = self.target();
        let n = if count > 0 { (count.wrap::<usize>()).min(colors.len()) } else { 0 };
        for (i, &c) in colors[..n].iter().enumerate() {
            let k = i64::from(start) + i.wrap::<i64>();
            if (0..8).contains(&k) {
                block[k.wrap::<usize>()] = c;
            }
            if let Some(t) = &target {
                let v = t.convert_rgb_value_to_native((c >> 16).trunc::<u8>(), (c >> 8).trunc::<u8>(), c.trunc::<u8>());
                if (-4..4).contains(&k) {
                    block[(k + 4).wrap::<usize>()] = v;
                }
            }
        }
        let new_val = [block[0], block[1], block[2], block[3]];
        self.upd(|s| s.colors = new_val);
        let new_val = [block[4], block[5], block[6], block[7]];
        self.upd(|s| s.native_colors = new_val);
    }

    /// `SetAlphaBlend`: any mode above 0 blends.
    fn set_alpha_blend(&self, mode: i32) {
        let new_val = mode > 0;
        self.upd(|s| s.alpha_blend = new_val);
    }

    fn set_blt_modulate(&self, on: bool) {
        self.upd(|s| s.modulate = on);
    }

    fn set_antialiasing(&self, on: bool) {
        self.upd(|s| s.antialiasing = on);
    }

    fn set_line_thickness(&self, _thickness: f32) {}

    /// `SetGradientTransform`: rows are the color at the origin and its x and
    /// y derivatives; channels are stored as 16.16 of 0..255
    /// (`* 16711680.0f`), with the origin moved to (x, y) and 0x8000 added
    /// for rounding.
    fn set_gradient_transform(&self, matrix: Option<&[[f32; 4]; 3]>, x: f32, y: f32) {
        let Some(m) = matrix else {
            self.upd(|s| s.gradient_set = false);
            return;
        };
        let k = 16711680.0f32;
        let mut g = GradientInfo::default();
        #[allow(
            clippy::needless_range_loop,
            reason = "the channel index addresses several matrix rows and output arrays at once"
        )]
        for c in 0..4 {
            let dx = round_half_up(m[1][c] * k);
            let dy = round_half_up(m[2][c] * k);
            let base = round_half_up(m[0][c] * k).wrapping_add(0x8000);
            g.dx[c] = dx;
            g.dy[c] = dy;
            g.base[c] = cvttss2si(base.to_f32_lossy() - (dy.to_f32_lossy() * y + dx.to_f32_lossy() * x));
        }
        self.upd(|s| s.gradient = g);
        self.upd(|s| s.gradient_set = true);
    }

    /// `SetBltSource`: `x`, `y` place the source's top-left corner on the
    /// target and `scale_x`, `scale_y` stretch it; `out` receives the
    /// covered area. Unstretched sources are offset by whole pixels;
    /// stretched ones keep 16.16 inverse scales and their area is rounded
    /// up from the pixel centers.
    fn set_blt_source(
        &self,
        source: Option<&Rc<dyn BufferInterface>>,
        x: f32,
        y: f32,
        scale_x: f32,
        scale_y: f32,
        out: &mut Rect,
    ) -> bool {
        let Some(source) = source else {
            *self.blt_source.borrow_mut() = None;
            return false;
        };
        *self.blt_source.borrow_mut() = Some(source.clone());
        let area = source.get_buffer_area();
        let sx = round_half_up(scale_x * 65536.0);
        let sy = round_half_up(scale_y * 65536.0);
        let new_val = (sx, sy);
        self.upd(|s| s.blt_scale = new_val);
        let ix = round_half_up(65536.0 / scale_x);
        let iy = round_half_up(65536.0 / scale_y);
        let new_val = (ix, iy);
        self.upd(|s| s.blt_inv_scale = new_val);
        let r = if sx == 0x1_0000 && sy == 0x1_0000 {
            let (ox, oy) = (round_half_up(x), round_half_up(y));
            let new_val = (ox, oy);
            self.upd(|s| s.blt_offset = new_val);
            self.upd(|s| s.stretched = false);
            Rect::new(
                area.left.wrapping_add(ox),
                area.top.wrapping_add(oy),
                area.right.wrapping_add(ox),
                area.bottom.wrapping_add(oy),
            )
        } else {
            let new_val = (round_half_up(ix.to_f32_lossy() * x), round_half_up(iy.to_f32_lossy() * y));
            self.upd(|s| s.blt_offset = new_val);
            self.upd(|s| s.stretched = true);
            let xr = area.right.wrapping_sub(area.left).to_f32_lossy() * scale_x + x;
            let yb = area.bottom.wrapping_sub(area.top).to_f32_lossy() * scale_y + y;
            Rect::new(magic_ceil(x), magic_ceil(y), magic_ceil(xr), magic_ceil(yb))
        };
        *out = r;
        let new_val = (r.right.wrapping_sub(r.left), r.bottom.wrapping_sub(r.top));
        self.upd(|s| s.blt_size = new_val);
        true
    }

    fn clear_blt_tiling(&self) {
        self.upd(|s| s.tiling = false);
    }

    fn set_blt_tiling(&self, tile: &Rect) {
        self.upd(|s| s.tiling = true);
        let new_val = *tile;
        self.upd(|s| s.tile = new_val);
    }

    fn flush(&self) {}

    /// Suspend: lets go of the target lock. The flag outlives the target
    /// (Shutdown and a failed Init keep it), and with the flag set and no
    /// target the original unlocks through the null pointer and faults;
    /// here only the flag is cleared. Resume likewise locks through the
    /// null pointer when the flag is clear; here it only sets the flag
    /// (the original sets it whatever Lock answers).
    fn suspend(&self) {
        if !self.rd(|s| s.locked) {
            return;
        }
        if let Some(t) = self.target() {
            t.unlock(TARGET_LOCK);
        }
        self.upd(|s| s.locked = false);
    }

    /// Resume: takes the target lock again (see Suspend for a missing
    /// target).
    fn resume(&self) {
        if self.rd(|s| s.locked) {
            return;
        }
        if let Some(t) = self.target() {
            t.lock(TARGET_LOCK);
        }
        self.upd(|s| s.locked = true);
    }

    /// `LockTarget`: the cached surface description.
    fn lock_target(&self, desc: &mut BufferSurfaceDesc, _write: bool) -> bool {
        *desc = self.current_desc();
        true
    }

    fn unlock_target(&self) {}

    /// Draw: everything is rasterized into spans, except that with
    /// antialiasing triangles, quads and polygons are filled here with
    /// coverage and other primitives are tessellated.
    fn draw(&self, op: u32, points: &[f32], count: i32) -> i32 {
        if !self.rd(|s| s.antialiasing) {
            return draw_result::RASTERIZE;
        }
        match op {
            op::FILL_POLYGON => {
                self.fill_antialiased_polygon(points, count);
                draw_result::HANDLED
            }
            op::FILL_QUAD | op::FILL_TRI => {
                let k = if op == op::FILL_QUAD { 4 } else { 3 };
                if count < k {
                    return draw_result::HANDLED;
                }
                let mut n = count + k;
                let mut at = 0usize;
                loop {
                    self.fill_antialiased_polygon(&points[at..], k);
                    at += k.wrap::<usize>() * 2;
                    n -= k;
                    if n < 2 * k {
                        break;
                    }
                }
                draw_result::HANDLED
            }
            _ => draw_result::TESSELATE,
        }
    }

    /// `DrawPreclippedSpanList`: solid, gradient or alpha spans in color 0,
    /// or the blt source (plain, stretched or tiled; blended with color 0's
    /// alpha and/or modulated by color 0) through the span renderer.
    ///
    /// The spans go to the renderer unchecked, as in the original, which
    /// writes them wherever they point; the renderer only draws what lies
    /// inside the target's surface (`soft_render`, the memory-safety
    /// exception). That surface is the target's current one: the cached
    /// description dangles if the target was shut down or re-initialized
    /// since Init, and then nothing is drawn. The original's do/while loops
    /// run 2^32 times for a count of 0 (and on for a negative one) and fault;
    /// here those draw nothing, and a count past the end of `spans` stops at
    /// the end (the original reads on past the list).
    fn draw_preclipped_span_list(&self, spans: &[u32], count: i32) {
        let Some(renderer) = self.rd(|s| s.renderer) else { return };
        let Some(target) = self.target() else { return };
        if count <= 0 {
            return;
        }
        let n = (count.cast_unsigned()).min((spans.len() / 2).trunc::<u32>());
        let desc = self.current_desc();
        let mem = SurfaceMem::new(
            target.get_color_surface_bits(),
            target.get_color_surface_stride().cast_unsigned().wrap::<isize>(),
            target.height(),
        );
        let source = self.blt_source.borrow().clone();
        let Some(src) = source else {
            let colors = self.rd(|s| s.colors);
            let native = self.rd(|s| s.native_colors);
            #[allow(
                clippy::multiple_unsafe_ops_per_block,
                reason = "one renderer call chosen by the gradient/alpha state"
            )]
            // SAFETY: `mem` describes the locked target surface (bits, stride, height), and `spans` holds at least
            // `n` pairs (n was clamped to it above).
            unsafe {
                if self.rd(|s| s.gradient_set) {
                    let g = self.rd(|s| s.gradient);
                    if self.rd(|s| s.alpha_blend) {
                        renderer.render_alpha_gradient(spans, n, &desc, mem, &g);
                    } else {
                        renderer.render_gradient(spans, n, &desc, mem, &g);
                    }
                } else if self.rd(|s| s.alpha_blend) {
                    renderer.render_alpha(spans, n, &desc, mem, native[0], colors[0]);
                } else {
                    renderer.render_solid(spans, n, &desc, mem, native[0]);
                }
            }
            return;
        };
        if !src.lock(SOURCE_LOCK) {
            return;
        }
        let color_type = src.get_color_type().color_type;
        let mut sd = BufferSurfaceDesc {
            bits: src.get_color_surface_bits(),
            stride: src.get_color_surface_stride().cast_unsigned().wrap::<isize>(),
            width: src.width(),
            height: src.height(),
            color_type,
            bytes_per_pixel: src.get_bytes_per_pixel(),
            layer: src.is_alpha_layer(),
        };
        // What the blitters may read: the whole source, also when `sd`
        // below becomes a tile of it or an offset pointer.
        let src_mem = SurfaceMem::of(&sd);
        let idx = color_type.wrapping_sub(2);
        if idx < 8 && (0xfd >> idx) & 1 != 0 {
            let mut info = BltInfo { src_format: BLT_SOURCE_FORMAT[idx as usize], ..BltInfo::default() };
            if let Some(key) = src.get_transparent_color() {
                info.has_key = true;
                info.key = key;
                match info.src_format {
                    0 => info.key &= 0xfff,
                    1 | 2 => info.key &= 0x7fff,
                    3 => info.key &= 0xffff,
                    4 | 5 => info.key &= 0xff_ffff,
                    _ => info.has_key = false,
                }
            }
            info.color = self.rd(|s| s.colors)[0];
            let modulate = self.rd(|s| s.modulate);
            let mut mode = if self.rd(|s| s.alpha_blend) {
                if modulate { 3 } else { 1 }
            } else if modulate {
                2
            } else {
                0
            };
            let (ox, oy) = self.rd(|s| s.blt_offset);
            let bpp = sd.bytes_per_pixel;
            let mut draw = true;
            if self.rd(|s| s.tiling) {
                // The tile becomes the source surface; the phase is the
                // offset brought into [0, size) with unsigned arithmetic.
                let t = self.rd(|s| s.tile);
                let w = t.right.wrapping_sub(t.left).cast_unsigned();
                let h = t.bottom.wrapping_sub(t.top).cast_unsigned();
                sd.width = w;
                sd.height = h;
                sd.bits = sd
                    .bits
                    .wrapping_offset(sd.stride.wrapping_mul(t.top as isize))
                    .wrapping_add(bpp.wrapping_mul(t.left.cast_unsigned()) as usize);
                if w == 0 || h == 0 {
                    // An empty tile would divide by its width and height, so nothing is drawn. The context only tiles with non-empty source rectangles.
                    draw = false;
                } else {
                    info.start_x =
                        (((0x7fff_ffff % w) ^ 0x7fff_ffff).wrapping_sub(ox.cast_unsigned()) % w).cast_signed();
                    info.start_y =
                        (((0x7fff_ffff % h) ^ 0x7fff_ffff).wrapping_sub(oy.cast_unsigned()) % h).cast_signed();
                }
                mode |= 8;
            } else if self.rd(|s| s.stretched) {
                let (ix, iy) = self.rd(|s| s.blt_inv_scale);
                info.start_x = (ix >> 1).wrapping_sub(ox);
                info.start_y = (iy >> 1).wrapping_sub(oy);
                info.step_x = ix;
                info.step_y = iy;
                mode |= 4;
            } else {
                // Plain: the source pointer moves so that target (x, y)
                // reads source (x - offset x, y - offset y).
                sd.bits = sd
                    .bits
                    .wrapping_offset((-(ox as isize)).wrapping_mul(bpp.wrap::<isize>()))
                    .wrapping_offset((-(oy as isize)).wrapping_mul(sd.stride));
            }
            if draw {
                // SAFETY: `mem` and `sd` describe the locked target and source surfaces (`SurfaceMem::new` from their
                // bits, stride and height), and `spans` holds at least `n` pairs (n was clamped to it).
                unsafe { renderer.render_blt(spans, n, &desc, mem, &sd, src_mem, &info, mode) };
            }
        }
        src.unlock(SOURCE_LOCK);
    }
}

/// Factory that creates a render-to-buffer engine for any buffer target.
pub struct DrawContextRenderToBufferFactory {}

impl DrawContextRenderToBufferFactory {
    pub fn new() -> Rc<DrawContextRenderToBufferFactory> {
        Rc::new(DrawContextRenderToBufferFactory {})
    }
}

impl Object for DrawContextRenderToBufferFactory {
    // Exposes the draw context engine factory and base unknown interfaces.
    framework::interfaces! { DrawContextRenderToBufferFactory {
        dyn DrawContextEngineFactory,
        dyn Object,
    } }
}

impl DrawContextEngineFactory for DrawContextRenderToBufferFactory {
    /// `CreateEngine`: QI(BufferInterface) succeeds for every buffer.
    fn create_engine(&self, _target: &Rc<dyn BufferInterface>) -> Option<Rc<dyn DrawContextEngine>> {
        let e: Rc<dyn DrawContextEngine> = DrawContextRenderToBuffer::new();
        Some(e)
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_and_sync() {
        fn ss<T: Send + Sync>() {}
        ss::<RenderToBufferState>();
    }

    #[test]
    fn default_state_is_zeroed() {
        let s = RenderToBufferState::new();
        assert_eq!((s.size, s.blt_offset, s.blt_scale, s.bytes_per_pixel), ((0, 0), (0, 0), (0, 0), 0));
        assert!(!s.stretched && !s.alpha_blend && !s.modulate && !s.antialiasing && !s.locked && !s.tiling);
        assert_eq!(s.colors, [0; 4]);
    }

    #[test]
    fn setters_round_trip_without_borrow_panics() {
        let ctx = DrawContextRenderToBuffer::new();
        ctx.set_alpha_blend(2);
        ctx.set_blt_modulate(true);
        ctx.set_antialiasing(true);
        assert_eq!(ctx.rd(|s| (s.alpha_blend, s.modulate, s.antialiasing)), (true, true, true));
        ctx.set_alpha_blend(0);
        assert!(!ctx.rd(|s| s.alpha_blend));
    }
}
