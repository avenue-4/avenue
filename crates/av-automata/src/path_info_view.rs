use av_iface::prelude::ctx;
use std::cell::Cell;
use std::rc::Rc;

use ::av_scene3d::packed_render_state::PackedRenderStateBits;
use av_iface::*;

use crate::view_input_control_automata_debug::ViewObject3D;
use framework::cast::*;

/// A vertex of eGDVertexFormat 1 as Update builds them (16 bytes: x, y, z and the color bytes at
/// +12..+15, the last one the alpha).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PathInfoVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: [u8; 4],
}

/// The vertex array of Update (`l456[25]` on the stack, 0x1c0 below the frame).
pub type PathInfoVertices = [PathInfoVertex; 25];

/// The `DrawContext` calls of `PathInfoView::Update` (the av_scene3d context in the game, a
/// recorder in the tests).
pub trait PathInfoDrawContext {
    fn reset_model_view_transform(&mut self);
    fn set_render_state(&mut self, state: &PackedRenderStateBits);
    /// Draws the first `count` vertices as primitives of the given type and format.
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &PathInfoVertices);
}

/// The game's `DrawContext`.
struct S3dPathInfoDraw<'a>(&'a ::av_scene3d::draw_context::DrawContext);

impl PathInfoDrawContext for S3dPathInfoDraw<'_> {
    fn reset_model_view_transform(&mut self) {
        self.0.reset_model_view_transform();
    }
    fn set_render_state(&mut self, state: &PackedRenderStateBits) {
        self.0.set_render_state(state);
    }
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &PathInfoVertices) {
        // SAFETY: `verts` holds 25 vertices of format 1 (16 bytes each) and `count` <= 25; the
        // driver reads them during the call.
        unsafe { self.0.draw_prims_buffer(prim, format, count, verts.as_ptr().cast::<u8>()) }
    }
}

/// `eGDPrimType` 5 and `eGDVertexFormat` 1 of every `DrawPrims` of Update.
const PRIM_TYPE: u32 = 5;
const VERTEX_FORMAT: u32 = 1;

thread_local! {
    /// Function-level static holding the bad-edge colour value, shared across calls to `update`.
    static BAD_EDGE_COL: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// Returns the current bad-edge colour value.
pub fn bad_edge_col() -> u8 {
    BAD_EDGE_COL.with(std::cell::Cell::get)
}
/// Sets the bad-edge colour value.
pub fn set_bad_edge_col(v: u8) {
    BAD_EDGE_COL.with(|c| c.set(v));
}

/// Colour of a path that stays within its cell. The path type is `t = key >> 24` and `d = (t + 15) & 0xf`. For `d` in {0, 1, 5, 6} (bit mask 0x63), the colour bytes come from the packed constants `0xffff0000000080`, `0xff` and `0xffffffffffff80` shifted right by `8 * d`. Otherwise the colour is (0xff, 0x80, 0x80), or (0xff, 0xff, 0) when `t & 0xf == 4`.
pub fn path_color(key: u32) -> [u8; 3] {
    let t = (key >> 24) as u8;
    let d = t.wrapping_add(15) & 0xf;
    if d < 7 && (0x63u32 >> d) & 1 != 0 {
        let sh = (t.wrapping_add(15) << 3) & 0x78;
        let c0 = (0x00ff_ff00_0000_0080u64 >> sh).trunc::<u8>();
        let c1 = (0xffu64 >> sh).trunc::<u8>();
        let c2 = (0x00ff_ffff_ffff_ff80u64 >> sh).trunc::<u8>();
        return [c0, c1, c2];
    }
    if (key >> 24) & 0xf == 4 { [0xff, 0xff, 0] } else { [0xff, 0x80, 0x80] }
}

/// `PathInfoView` (sizeof 0x28): a ViewObject3D.
pub struct PathInfoView {
    /// The base 3D view object this view is built on, which carries its own reference count.
    pub base: ViewObject3D,
    /// Set once Init has run.
    pub initialized: Cell<bool>,
    /// Set through `set_should_ignore_depth_buffer`.
    pub ignore_depth_buffer: Cell<bool>,
    pub render_state: Cell<PackedRenderStateBits>,
    /// The network filter used by update; -1 means all networks.
    pub network_filter: Cell<u32>,
}

impl PathInfoView {
    /// Starts with `initialized` and `ignore_depth_buffer` cleared, render state 0, and
    /// `network_filter` set to -1.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            base: ViewObject3D::default(),
            initialized: Cell::new(false),
            ignore_depth_buffer: Cell::new(false),
            render_state: Cell::new(PackedRenderStateBits::default()),
            network_filter: Cell::new(0xFFFF_FFFF),
        })
    }

    /// Sets `ignore_depth_buffer`, which controls whether the depth buffer is ignored.
    pub fn set_should_ignore_depth_buffer(&self, b: bool) {
        self.ignore_depth_buffer.set(b);
    }

    /// Packs the render state with the arguments (1, 0, depth, 0, 1, 0, 0, depth ? 3 : -1, 4, 5, 4, 0.0, 1, -1), where `depth` is `!ignore_depth_buffer`.
    pub fn pack_state(&self) {
        let depth = !self.ignore_depth_buffer.get();
        let mut s = self.render_state.get();
        s.pack_render_state(true, false, depth, false, true, 0, false, if depth { 3 } else { -1 }, 4, 5, 4, 0.0, 1, -1);
        self.render_state.set(s);
    }

    /// Runs once. If a renderer exists, fetches its draw context (result unused) and calls `pack_state`.
    /// Then sets `initialized` to 1, with or without a renderer. Returns true.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        if let Some(r) = ctx().try_renderer() {
            let r = &r;
            let _ = r.get_draw_context();
            self.pack_state();
        }
        self.initialized.set(true);
        true
    }

    /// The debug view of every path of the networks in the traffic map's visible cell rect. `badEdgeCol`
    /// steps by 5 (0 after 255). Without a traffic network: true. Else it resets the model view transform,
    /// sets the render state, and for each cell of the visible cell rect (x then z, both ends included), each
    /// tile info in the cell, the occupant's path info (none: next tile) and each path of its path map (in the
    /// map's order) whose key byte 2 is `network_filter` (or `network_filter` is -1):
    /// - key >= `0x1000_0000` (a point): a red cross of two 4-unit lines (alpha 0xff) at the first
    ///   point, each end at the path's height (use elevation) or the occupant's altitude there, plus 0.5;
    /// - else a line strip of at most 25 points (alpha 200) in [`path_color`] (or (0xff, bad, bad) for
    ///   flag 2 of the path), heights as above plus 0.5; an arrowhead of 3 at the last point along the last
    ///   segment of length >= 0.001 (searched backwards); and with 2 points or more, a red 6-unit bar across
    ///   the start (key byte 1 = 0xff) or else across the end (key byte 0 = 0xff), at the points' own height.
    ///   True.
    ///
    /// Unlike the original game, the vertex array is zeroed at the start (the original's stack keeps
    /// whatever was there: the alpha of the arrowhead and bars is the one left by the strip). Unlike the
    /// original game, an empty path skips the arrowhead and the cross, and a one-point path skips the
    /// arrowhead (the original reads before or at the vector's begin), and the backward search stops at the
    /// first point (the original's last candidate is the 12 bytes before the vector).
    pub fn update_with(&self, ctx: &mut dyn PathInfoDrawContext) -> bool {
        let b = bad_edge_col();
        set_bad_edge_col(if b == 0xff { 0 } else { b.wrapping_add(5) });
        let Some(city) = av_iface::prelude::ctx().try_city() else { return true };
        let Some(net) = city.get_traffic_network() else { return true };
        ctx.reset_model_view_transform();
        ctx.set_render_state(&self.render_state.get());
        let rect = net.get_visible_cell_rect();
        let mut v: PathInfoVertices = [PathInfoVertex::default(); 25];
        let mut x = rect.x1;
        if x > rect.x2 {
            return true;
        }
        loop {
            let mut z = rect.y1;
            if z <= rect.y2 {
                loop {
                    let mut tile = net.get_tile_info_at_cell(x, z);
                    while let Some(t) = tile {
                        let occ = t.network_occupant().expect("TileInfo +0x0 (the original does not test it)");
                        if let Some(pi) = occ.get_path_info() {
                            let map = pi.get_path_map();
                            for (&key, path) in &map {
                                let f20 = self.network_filter.get();
                                if f20 != 0xFFFF_FFFF && (key >> 16) & 0xff != f20 {
                                    continue;
                                }
                                self.draw_path(ctx, &mut v, &*occ, &*pi, key, path);
                            }
                        }
                        tile = t.next();
                    }
                    let more = z < rect.y2;
                    z += 1;
                    if !more {
                        break;
                    }
                }
            }
            let more = x < rect.x2;
            x += 1;
            if !more {
                break;
            }
        }
        true
    }

    /// The height of a vertex (Update): the point's own when the path info `UseElevation` (slot 16,
    /// asked each time), else the occupant's GetAltitude(x, z); plus 0.5.
    fn vertex_height(occ: &dyn NetworkOccupantInterface, pi: &dyn PathInfoInterface, own: f32, x: f32, z: f32) -> f32 {
        let y = if pi.use_elevation() { own } else { occ.get_altitude(x, z) };
        y + 0.5
    }

    /// Draws one path of the update.
    fn draw_path(
        &self,
        ctx: &mut dyn PathInfoDrawContext,
        v: &mut PathInfoVertices,
        occ: &dyn NetworkOccupantInterface,
        pi: &dyn PathInfoInterface,
        key: u32,
        path: &PathInfoPath,
    ) {
        let pts = &path.points;
        if key >= 0x1000_0000 {
            // Draws the cross marking a point path.
            for w in v.iter_mut().take(2) {
                w.color = [0xff, 0, 0, 0xff];
            }
            let Some(p) = pts.first() else { return };
            v[0].x = p.x + -2.0;
            v[0].z = p.z;
            v[0].y = Self::vertex_height(occ, pi, p.y, v[0].x, v[0].z);
            v[1].x = p.x + 2.0;
            v[1].z = p.z;
            v[1].y = Self::vertex_height(occ, pi, p.y, v[1].x, v[1].z);
            ctx.draw_prims(PRIM_TYPE, VERTEX_FORMAT, 2, v);
            v[0].x = p.x;
            v[0].z = p.z + -2.0;
            v[0].y = Self::vertex_height(occ, pi, p.y, v[0].x, v[0].z);
            v[1].x = p.x;
            v[1].z = p.z + 2.0;
            v[1].y = Self::vertex_height(occ, pi, p.y, v[1].x, v[1].z);
            ctx.draw_prims(PRIM_TYPE, VERTEX_FORMAT, 2, v);
            return;
        }
        let [c0, c1, c2] = if path.flags & 2 == 0 {
            path_color(key)
        } else {
            let b = bad_edge_col();
            [0xff, b, b]
        };
        // Builds the line strip for a path.
        let mut n = 0usize;
        for p in pts {
            let w = &mut v[n];
            w.color = [c0, c1, c2, 200];
            w.x = p.x;
            w.z = p.z;
            w.y = Self::vertex_height(occ, pi, p.y, p.x, p.z);
            let last = n > 23;
            n += 1;
            if last {
                break;
            }
        }
        ctx.draw_prims(PRIM_TYPE, VERTEX_FORMAT, n.trunc::<u32>(), v);
        if pts.is_empty() {
            return;
        }
        // Draws the arrowhead at the end of the strip.
        let last = pts[pts.len() - 1];
        let seg = |q: &Vector3| {
            let (dx, dy, dz) = (q.x - last.x, q.y - last.y, q.z - last.z);
            (dx, dy, dz, ((dx * dx) + (dy * dy) + (dz * dz)).sqrt())
        };
        let mut k = pts.len().wrapping_sub(2);
        let (mut dx, mut dy, mut dz, mut len) = if pts.len() >= 2 { seg(&pts[k]) } else { (0.0, 0.0, 0.0, 0.0) };
        while 0.001f32 > len && k > 0 && pts.len() >= 2 {
            k -= 1;
            (dx, dy, dz, len) = seg(&pts[k]);
        }
        if !(len < 0.001f32) {
            let inv = 1.0f32 / len;
            let a = (dx * inv) * 0.707_106_77f32;
            let dy0 = (dy * inv) * 0.0f32;
            let bz = (dz * inv) * 0.707_106_77f32;
            let s = a + dy0;
            let t = bz + s;
            let u = (dy0 - a) + bz;
            let y = last.y + 0.5;
            v[0].x = (t * 3.0) + last.x;
            v[0].y = y;
            v[0].z = (u * 3.0) + last.z;
            v[1].x = last.x;
            v[1].y = y;
            v[1].z = last.z;
            v[2].x = ((s - bz) * 3.0) + last.x;
            v[2].y = y;
            v[2].z = (t * 3.0) + last.z;
            for w in v.iter_mut().take(3) {
                w.color[0] = c0;
                w.color[1] = c1;
                w.color[2] = c2;
            }
            ctx.draw_prims(PRIM_TYPE, VERTEX_FORMAT, 3, v);
        }
        // Draws the start/end bar.
        let n = pts.len();
        if n < 2 {
            return;
        }
        let (p, d) = if key & 0xff00 == 0xff00 {
            (pts[0], (pts[1].x - pts[0].x, pts[1].y - pts[0].y, pts[1].z - pts[0].z))
        } else if key & 0xff == 0xff {
            let (a, b) = (pts[n - 1], pts[n - 2]);
            (a, (a.x - b.x, a.y - b.y, a.z - b.z))
        } else {
            return;
        };
        let len = ((d.0 * d.0) + (d.1 * d.1) + (d.2 * d.2)).sqrt();
        let inv = 1.0f32 / len;
        let ox = (inv * d.2) * 3.0f32;
        let oz = (d.0 * inv) * -3.0f32;
        v[0].x = p.x + ox;
        v[0].y = p.y;
        v[0].z = p.z + oz;
        v[1].x = p.x - ox;
        v[1].y = p.y;
        v[1].z = p.z - oz;
        for w in v.iter_mut().take(2) {
            w.color[0] = 0xff;
            w.color[1] = 0;
            w.color[2] = 0;
        }
        ctx.draw_prims(PRIM_TYPE, VERTEX_FORMAT, 2, v);
    }

    pub fn shutdown(&self) {
        if self.initialized.get() {
            self.initialized.set(false);
        }
    }
}

// Destructor only runs the base class destructor.

impl Object for PathInfoView {
    // Queries delegate to the base unknown object, which answers only the `Object` interface.
    framework::interfaces! { PathInfoView {
        dyn Object,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => self.base.release(),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

impl ViewObject3DInterface for PathInfoView {
    /// Runs [`PathInfoView::update_with`] over the draw context the renderer passes in.
    fn update(&self, draw_context: &DrawContext) -> bool {
        let dc: &::av_iface::DrawContext = draw_context;
        self.update_with(&mut S3dPathInfoDraw(dc))
    }
    fn pick(
        &self,
        ray_start: &Vector3,
        ray_end: &Vector3,
        draw_ctx: Option<&DrawContext>,
        out_hit: Option<&mut [f32; 3]>,
    ) -> bool {
        self.base.pick(ray_start, ray_end, draw_ctx, out_hit)
    }
}

#[cfg(test)]
mod tests_update;
