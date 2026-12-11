//! Path view that draws the network's path overlays. The COM face (`PathViewObject`, `network_layout_view.rs`) calls `update` and `draw_path` through its `LayoutDrawContext`.

use av_iface::prelude::ctx;
use std::collections::VecDeque;
use std::rc::Rc;

use av_iface::TextureBindingRef;
use av_iface::types::{Matrix3, Transform, Vector3};
use av_scene3d::packed_render_state::PackedRenderStateBits;
use framework::cast::*;

/// One vertex of a format-10 draw primitive (24 bytes: position, colour, u, v), as the arrowhead drawing fills it on the stack.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct PathVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: u32,
    pub u: f32,
    pub v: f32,
}

/// The `DrawContext` calls of PathView, implemented by the av_scene3d `DrawContext` below
/// (and by small doubles in the tests).
pub trait PathDrawContext {
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[PathVertex]);
    /// The current depth offset of the draw context, read inline by Update.
    fn depth_offset(&self) -> i32;
    fn set_depth_offset(&mut self, offset: i32);
    fn reset_model_view_transform(&mut self);
    fn set_model_transform(&mut self, t: &Transform);
    fn set_render_state(&mut self, state: &PackedRenderStateBits);
    fn set_texture(&mut self, texture: i32, stage: i32);
    fn set_tex_wrap_modes(&mut self, s: i32, t: i32, stage: i32);
}

/// The av_scene3d `DrawContext` (whose methods take `&self`) as a [`PathDrawContext`].
pub struct DrawContextRef<'a>(pub &'a av_scene3d::draw_context::DrawContext);

impl PathDrawContext for DrawContextRef<'_> {
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[PathVertex]) {
        assert!(count as usize <= verts.len());
        // SAFETY: `count` repr(C) vertices of format 10 (0x18 bytes each) that live past the draw.
        unsafe { self.0.draw_prims_buffer(prim, format, count, verts.as_ptr().cast::<u8>()) }
    }
    fn depth_offset(&self) -> i32 {
        self.0.depth_offset.get()
    }
    fn set_depth_offset(&mut self, offset: i32) {
        av_scene3d::draw_context::DrawContext::set_depth_offset(self.0, offset);
    }
    fn reset_model_view_transform(&mut self) {
        av_scene3d::draw_context::DrawContext::reset_model_view_transform(self.0);
    }
    fn set_model_transform(&mut self, t: &Transform) {
        av_scene3d::draw_context::DrawContext::set_model_transform(self.0, t);
    }
    fn set_render_state(&mut self, state: &PackedRenderStateBits) {
        av_scene3d::draw_context::DrawContext::set_render_state(self.0, state);
    }
    fn set_texture(&mut self, texture: i32, stage: i32) {
        av_scene3d::draw_context::DrawContext::set_texture(self.0, texture, stage);
    }
    fn set_tex_wrap_modes(&mut self, s: i32, t: i32, stage: i32) {
        av_scene3d::draw_context::DrawContext::set_tex_wrap_modes(self.0, s, t, stage);
    }
}

/// The driver texture id is the first id of the path's texture binding.
fn binding_texture_id(b: &TextureBindingRef) -> i32 {
    b.texture(0).cast_signed()
}

/// One path's record (80 bytes), held as the value of a list node at offset 0x10.
#[derive(Debug, Default)]
pub struct PathInfo {
    /// A color value.
    pub color: u32,
    /// Bit 0 set means an arrowhead (see `DrawPath`).
    pub flags: u32,
    /// A float set by `NewPath` that gives the path's place in the list.
    pub order: f32,
    /// A double-ended queue of 3D vectors.
    pub vertices: VecDeque<Vector3>,
    /// Texture binding, set by `set_path_texture`; released when the path is dropped.
    pub binding: Option<Rc<TextureBindingRef>>,
    /// Set by `SetPathTexture`. Unlike the original game, `NewPath` leaves it uninitialized; here it
    /// starts at 0.
    pub texture_scale: f32,
}

/// PathView (sizeof 0x50).
#[derive(Debug)]
pub struct PathView {
    pub initialized: bool,
    pub thickness: f32,
    /// A list of `PathInfo` entries.
    pub paths: Vec<PathInfo>,
    /// Which path is selected; None means the end of the list.
    pub current: Option<usize>,
    pub render_state: [PackedRenderStateBits; 2],
}

impl Default for PathView {
    fn default() -> Self {
        Self::new()
    }
}

/// Clears the path list (each path frees its deque) and runs the base class cleanup. Does not call `shutdown` and leaves the render states untouched.
impl Drop for PathView {
    fn drop(&mut self) {
        self.paths.clear();
    }
}

impl PathView {
    /// Starts with thickness 2.0, an empty list, current pointing at end, and zeroed render states.
    pub fn new() -> Self {
        let rs = || PackedRenderStateBits { state: 0, mask: 0 };
        Self { initialized: false, thickness: 2.0, paths: Vec::new(), current: None, render_state: [rs(), rs()] }
    }

    /// Runs once. With a renderer present, fetches its draw context (result unused), then packs two render states; depth writing is on unless boolean render property 33 is set. The two states differ only in one flag (0, then 1) and share the same float constant.
    pub fn init(&mut self) -> bool {
        if self.initialized {
            return true;
        }
        if let Some(any) = ctx().try_renderer() {
            let r = any.clone();
            let _ = r.get_draw_context();
            let props = ctx().render_properties();
            let b4 = !props.bool_value(33);
            let f = f32::from_bits(crate::network_preview::PACK_F_BITS);
            for (slot, i5) in [(0usize, 0), (1, 1)] {
                self.render_state[slot]
                    .pack_render_state(true, false, false, false, b4, i5, true, -1, 4, 5, -1, f, 1, -1);
            }
        }
        self.initialized = true;
        true
    }

    pub fn shutdown(&mut self) {
        if self.initialized {
            self.initialized = false;
        }
    }

    /// Does nothing before `init` and returns true. Otherwise saves the current depth offset, sets it to 15, resets the model-view transform, sets an identity model transform (zero offset, identity rotation, position 0, scale 1.0), draws every path in list order, then restores the saved depth offset. Always returns true.
    pub fn update(&self, ctx: &mut dyn PathDrawContext) -> bool {
        if !self.initialized {
            return true;
        }
        let old = ctx.depth_offset();
        ctx.set_depth_offset(15);
        ctx.reset_model_view_transform();
        let row = |x, y, z| Vector3 { x, y, z };
        let t = Transform {
            generation: 0,
            flags: 0,
            rot: Matrix3 { rows: [row(1.0, 0.0, 0.0), row(0.0, 1.0, 0.0), row(0.0, 0.0, 1.0)] },
            trans_scale: [0.0, 0.0, 0.0, 1.0],
        };
        ctx.set_model_transform(&t);
        for p in &self.paths {
            self.draw_path(ctx, p);
        }
        ctx.set_depth_offset(old);
        true
    }

    /// Draws one path as a triangle strip (primitive 1, format 10) of 2 * n vertices, only when n >= 2. Walks the vertices with (prev2, prev, cur), all starting at 0. At the second, if flag bit 0 is set, draws the arrowhead from prev to cur first, which moves prev to the arrow's base. Its pair is prev +/- the x/z perpendicular of prev->cur times the thickness. From the third on, the pair comes from the miter joint of prev2, prev, cur. Each pair gets u = dot(vertex, dir) + base and v = 0 or 1, where dir = (cur - prev) * scale / |cur - prev|, scale = `texture_scale` / (2 * thickness), base = acc - dot(prev, dir), and acc += |cur - prev| * scale. After the walk, if flag bit 1 is set, draws the arrowhead from cur to prev, moving cur back; the last pair is cur -/+ the perpendicular of cur->prev, using the last dir and base. With a binding: sets the textured render state before drawing, sets the texture (its first id, stage 0) and wrap modes (3, 3, stage 0), then restores the base render state. Float operations keep a fixed order so results match exactly.
    pub fn draw_path(&self, ctx: &mut dyn PathDrawContext, p: &PathInfo) {
        let n = (p.vertices.len().trunc::<u32>()).wrapping_mul(2);
        if n < 4 {
            return;
        }
        let mut out: Vec<PathVertex> = Vec::with_capacity(n as usize);
        let thickness = self.thickness;
        ctx.set_render_state(&self.render_state[0]);
        let zero = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let (mut prev2, mut prev, mut cur) = (zero, zero, zero);
        let (mut l64, mut l104) = (zero, zero);
        let scale = p.texture_scale / (thickness + thickness);
        let col = p.color.rotate_left(8).swap_bytes();
        let (mut dx, mut dy, mut dz, mut base) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut acc = 0.0f32;
        let push = |out: &mut Vec<PathVertex>, a: &Vector3, b: &Vector3, dx: f32, dy: f32, dz: f32, base: f32| {
            out.push(PathVertex {
                x: a.x,
                y: a.y,
                z: a.z,
                color: col,
                u: a.x * dx + a.y * dy + a.z * dz + base,
                v: 0.0,
            });
            out.push(PathVertex {
                x: b.x,
                y: b.y,
                z: b.z,
                color: col,
                u: b.x * dx + b.y * dy + b.z * dz + base,
                v: 1.0,
            });
        };
        let count = p.vertices.len();
        for (i, v) in p.vertices.iter().enumerate() {
            cur = *v;
            if i != 0 {
                if i == 1 {
                    if p.flags & 1 != 0 {
                        self.draw_arrowhead(ctx, &mut prev, &cur, p.color);
                    }
                    let ex = cur.x - prev.x;
                    let ez = cur.z - prev.z;
                    let inv = 1.0f32 / (ex * ex + (ez * ez + 0.0f32)).sqrt();
                    let pz = ez * inv * thickness;
                    let py = inv * 0.0f32 * thickness;
                    let px = ex * inv * thickness;
                    l64 = Vector3 { x: prev.x + pz, y: prev.y + py, z: prev.z - px };
                    l104 = Vector3 { x: prev.x - pz, y: prev.y - py, z: px + prev.z };
                } else {
                    self.calc_miter_joint(&prev2, &prev, &cur, &mut l64, &mut l104);
                }
                let sx = cur.x - prev.x;
                let sy = cur.y - prev.y;
                let sz = cur.z - prev.z;
                let len = (sz * sz + (sy * sy + sx * sx)).sqrt();
                let k = scale / len;
                dx = sx * k;
                dy = sy * k;
                dz = k * sz;
                base = acc - (prev.z * dz + (prev.y * dy + prev.x * dx));
                push(&mut out, &l64, &l104, dx, dy, dz, base);
                acc += len * scale;
            }
            if i + 1 == count {
                break;
            }
            prev2 = prev;
            prev = cur;
        }
        if p.flags & 2 != 0 {
            self.draw_arrowhead(ctx, &mut cur, &prev, p.color);
        }
        let ex = prev.x - cur.x;
        let ez = prev.z - cur.z;
        let inv = 1.0f32 / (ex * ex + (ez * ez + 0.0f32)).sqrt();
        let pz = ez * inv * thickness;
        let py = 0.0f32 * inv * thickness;
        let px = inv * ex * thickness;
        let b = Vector3 { x: cur.x + pz, y: cur.y + py, z: cur.z - px };
        let a = Vector3 { x: cur.x - pz, y: cur.y - py, z: px + cur.z };
        push(&mut out, &a, &b, dx, dy, dz, base);
        if let Some(bind) = &p.binding {
            ctx.set_render_state(&self.render_state[1]);
            ctx.set_texture(binding_texture_id(bind), 0);
            ctx.set_tex_wrap_modes(3, 3, 0);
        }
        ctx.draw_prims(1, 10, n, &out);
        if p.binding.is_some() {
            ctx.set_render_state(&self.render_state[0]);
        }
    }

    /// Sets the path thickness.
    pub fn set_thickness(&mut self, t: f32) {
        self.thickness = t;
    }

    /// Removes all paths and makes the current path point at end.
    pub fn clear_paths(&mut self) {
        self.paths.clear();
        self.current = None;
    }

    /// Inserts a new path before the first existing path whose order is >= `order`, keeping paths sorted by order, and makes it the current path.
    pub fn new_path(&mut self, color: u32, order: f32, flags: u32) {
        let at = self.paths.iter().position(|p| p.order >= order).unwrap_or(self.paths.len());
        self.paths.insert(at, PathInfo { color, flags, order, ..Default::default() });
        self.current = Some(at);
    }

    /// Sets the texture on the current path: clears and releases any old binding, looks up a binding for the texture id through the binding factory (result ignored), and sets the scale. If there is no current path, nothing is done and the list's end sentinel is never written.
    pub fn set_path_texture(&mut self, id: u32, scale: f32) {
        let Some(i) = self.current else { return };
        let factory = ctx().texture_binding_factory();
        let path = &mut self.paths[i];
        path.binding = None;
        path.binding = factory.get_binding_by_id(id);
        path.texture_scale = scale;
    }

    /// Skips the vertex if its squared x/z distance to the last vertex is below 1e-5 (computed in double precision).
    pub fn add_path_vertex(&mut self, v: &Vector3) {
        let Some(i) = self.current else { return };
        let path = &mut self.paths[i];
        if let Some(last) = path.vertices.back() {
            let dz = last.z - v.z;
            let dx = last.x - v.x;
            if (f64::from(dz * dz + (0.0f32 + dx * dx))) < 1e-5 {
                return;
            }
        }
        path.vertices.push_back(*v);
    }

    /// Computes the miter join offset for three consecutive points, using f32 arithmetic in a fixed order.
    pub fn calc_miter_joint(
        &self,
        a: &Vector3,
        b: &Vector3,
        c: &Vector3,
        left_offset: &mut Vector3,
        right_offset: &mut Vector3,
    ) {
        let b_x = b.x;
        let b_z = b.z;
        let dz_ab = b_z - a.z;
        let len_sq_ab = dz_ab * dz_ab + 0.0f32;
        let dx_ab = b_x - a.x;
        let dz_bc = c.z - b_z;
        let len_ab = (dx_ab * dx_ab + len_sq_ab).sqrt();
        let dx_bc = c.x - b_x;
        let len_bc = (dz_bc * dz_bc + 0.0f32 + dx_bc * dx_bc).sqrt();
        let inv_len_ab = 1.0f32 / len_ab;
        let inv_len_bc = 1.0f32 / len_bc;
        let nx_ab = dz_ab * inv_len_ab;
        let mut nz_bc = dz_bc * inv_len_bc;
        let nx_ab_raw = dx_ab * inv_len_ab;
        let ny_ab = inv_len_ab * 0.0f32;
        let mut ny_bc = 0.0f32 * inv_len_bc;
        let mut nx_bc = -(dx_bc * inv_len_bc);
        let avg_y = (ny_ab + ny_bc) * 0.5f32;
        let avg_x = (nx_ab + nz_bc) * 0.5f32;
        let avg_z = (nx_bc - nx_ab_raw) * 0.5f32;
        let len_sq_avg = avg_x * avg_x + avg_y * avg_y + avg_z * avg_z;
        if (f64::from(len_sq_avg)) >= 0.0001 {
            let scale = self.thickness / len_sq_avg;
            nz_bc = avg_x * scale;
            ny_bc = avg_y * scale;
            nx_bc = scale * avg_z;
        }
        *left_offset = Vector3::new(b_x + nz_bc, b.y + ny_bc, b_z + nx_bc);
        *right_offset = Vector3::new(b.x - nz_bc, b.y - ny_bc, b.z - nx_bc);
    }

    /// Draws an arrowhead as one triangle (3 vertices, primitive 0, format 10) and moves `a` to the arrow's base. Returns false when the segment is too short.
    pub fn draw_arrowhead(&self, ctx: &mut dyn PathDrawContext, a: &mut Vector3, b: &Vector3, color: u32) -> bool {
        let start_x = a.x;
        let dx = b.x - start_x;
        let dy = b.y - a.y;
        let dz = b.z - a.z;
        let dx_sq = dx * dx;
        let dz_sq = dz * dz;
        let seg_len = (dx_sq + dy * dy + dz_sq).sqrt();
        let half_width = self.thickness;
        let max_back = 4.5f32 * half_width;
        let avail = seg_len - half_width;
        let back = if avail < max_back { avail } else { max_back };
        if half_width > back {
            return false;
        }
        let inv_len = 1.0f32 / seg_len;
        let base_x = (dx * back) * inv_len + start_x;
        let base_y = (dy * back) * inv_len + a.y;
        let start_z = a.z;
        let base_z = inv_len * (back * dz) + start_z;
        let inv_norm = 1.0f32 / (dx_sq + (dz_sq + 0.0f32)).sqrt();
        let perp_x = (dz * inv_norm) * half_width;
        let perp_y = (inv_norm * 0.0f32) * half_width;
        let perp_z = (dx * inv_norm) * half_width;
        let perp_x2 = perp_x + perp_x;
        let perp_y2 = perp_y + perp_y;
        let perp_z2 = perp_z * -2.0f32;
        let col = color.rotate_left(8).swap_bytes();
        let vert = |x: f32, y: f32, z: f32| PathVertex {
            x,
            y,
            z,
            color: col,
            u: x * 0.0f32 + y * 0.0f32 + z * 0.0f32 + 0.0f32,
            v: 0.0,
        };
        let verts = [
            vert(start_x, a.y, start_z),
            vert(base_x - perp_x2, base_y - perp_y2, base_z - perp_z2),
            vert(perp_x2 + base_x, perp_y2 + base_y, perp_z2 + base_z),
        ];
        ctx.draw_prims(0, 10, 3, &verts);
        *a = Vector3::new(base_x, base_y, base_z);
        true
    }
}

#[cfg(test)]
mod draw_path_tests;
