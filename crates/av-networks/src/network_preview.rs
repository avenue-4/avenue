//! NetworkPreview: port of the original game module (sheet R4-O0-06).
use av_iface::prelude::ctx;
use std::collections::BTreeMap;
use std::rc::Rc;

use ::av_scene3d::packed_render_state::PackedRenderStateBits;
use av_iface::*;
use framework::cast::*;

/// The x offset of each cell corner.
pub const K_X_OFFSET: [i32; 4] = [0, 0, 1, 1];
/// The z offset of each cell corner.
pub const K_Z_OFFSET: [i32; 4] = [0, 1, 1, 0];
/// Corner order, indexed by whether the triangulation is flipped.
pub const VERTEX_MAP: [[i32; 4]; 2] = [[0, 1, 2, 3], [1, 2, 3, 0]];
/// The two triangles of a quad.
pub const N_INDICES: [u16; 6] = [0, 1, 2, 0, 2, 3];

/// One vertex of a preview cell (24 bytes, the vertex format 10 of `DrawCells`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct PreviewVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: u32,
    pub u: f32,
    pub v: f32,
}

/// The quad: the corner index of each vertex and the height added to every vertex. The untextured cell is the same.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct BaseCell {
    pub vertices: [PreviewVertex; 4],
    pub corners: [u8; 4],
    pub height_offset: f32,
}

/// The cell together with its texture binding.
#[derive(Clone)]
pub struct TexturedCell {
    pub cell: BaseCell,
    pub binding: Option<Rc<TextureBindingRef>>,
}

/// `NetworkPreview` (sizeof 0x80).
pub struct NetworkPreview {
    /// The occupant filter that Init creates.
    pub filter: Option<Rc<dyn OccupantFilterInterface>>,
    /// Untextured cells, keyed by `x + (z << 16)`. Cells with equal keys keep
    /// the insertion order (libc++ inserts after the equal range).
    pub untextured: BTreeMap<u32, Vec<BaseCell>>,
    /// Textured cells.
    pub textured: BTreeMap<u32, Vec<TexturedCell>>,
    /// Untextured render states (pass 0, pass 1) and textured render states.
    pub render_states: [PackedRenderStateBits; 4],
    /// The combiner, 8 bytes.
    pub combiner: [u8; 8],
    pub combiner_extra_word: i32,
    pub initialized: bool,
}

/// Key of a cell in both maps: `x + (z << 16)` (u32 arithmetic).
fn cell_key(p: GridPoint<i32>) -> u32 {
    (p.x.cast_unsigned()).wrapping_add((p.y.cast_unsigned()) << 16)
}

/// The float the packed render state takes on init is -1.0, so the field is masked out.
pub const PACK_F_BITS: u32 = 0xbf80_0000;

/// `SL::spRenderer` as Render3DInterface (the convention of `network_layout_view.rs`: the slot is `dyn Any`
/// in av_iface and holds an `Rc<dyn Render3DInterface>`).
fn sl_renderer() -> Option<Rc<dyn Render3DInterface>> {
    let any = ctx().try_renderer()?;
    Some(any.clone())
}

fn terrain() -> Rc<dyn TerrainInterface> {
    ctx().terrain()
}

impl NetworkPreview {
    /// Starts with empty maps, zeroed render states, the combiner 0x0103000101030001, and the two trailing fields zeroed.
    pub fn new() -> Self {
        Self {
            filter: None,
            untextured: BTreeMap::new(),
            textured: BTreeMap::new(),
            render_states: [PackedRenderStateBits::default(); 4],
            combiner: 0x0103_0001_0103_0001u64.to_le_bytes(),
            combiner_extra_word: 0,
            initialized: false,
        }
    }

    // Destroys both maps and releases the filter.

    /// Releases the filter when initialized.
    pub fn shutdown(&mut self) {
        if !self.initialized {
            return;
        }
        if self.filter.is_some() {
            self.filter = None;
        }
        self.initialized = false;
    }

    /// Per vertex, the terrain altitude at its corner (raised by the water depth, `(|w| + w) * 0.5`, when the water surface shows), or 0 when `flat`; then the caller's height for that corner if higher; plus the cell's height offset.
    pub fn set_vertex_heights(cell: &mut BaseCell, pos: &GridPoint<i32>, heights: Option<&[f32; 4]>, flat: bool) {
        let t = terrain();
        let water_shown = t.get_water_surface_display_state();
        for i in 0..4 {
            let mut water_depth: f32;
            let m = cell.corners[i] as usize;
            let (x0, z0) = (pos.x, pos.y);
            cell.vertices[i].y = 0.0;
            let mut base_height: f32;
            if flat {
                base_height = 0.0;
            } else {
                let x = x0.wrapping_add(K_X_OFFSET[m]);
                let z = z0.wrapping_add(K_Z_OFFSET[m]);
                base_height = terrain_altitude(&*t, x, z);
                cell.vertices[i].y = base_height;
                // The original zeroes its v8 when the water is hidden; nothing reads that zero.
                if water_shown {
                    water_depth = terrain_water_depth(&*t, x, z);
                    let abs_depth = water_depth.abs();
                    let depth_sum = abs_depth + water_depth;
                    let half_depth = depth_sum * 0.5;
                    base_height = half_depth + cell.vertices[i].y;
                    cell.vertices[i].y = base_height;
                }
            }
            if let Some(h) = heights {
                water_depth = h[m];
                if water_depth > base_height {
                    cell.vertices[i].y = water_depth;
                    base_height = water_depth;
                }
            }
            cell.vertices[i].y = base_height + cell.height_offset;
        }
    }

    /// Places the four corners in the terrain's triangulation order, 16 m per cell, with colour `bswap(rotl(color, 8))` and texture coordinates taken from the corner (bit 0 of `uv_mode` swaps u/v, bit 1 mirrors both, `flip_u` mirrors x), then sets the heights via [`set_vertex_heights`].
    #[allow(clippy::too_many_arguments)]
    pub fn set_vertex_positions(
        cell: &mut BaseCell,
        pos: &GridPoint<i32>,
        color: u32,
        heights: Option<&[f32; 4]>,
        uv_mode: i32,
        flip_u: bool,
        height_offset: f32,
        flat: bool,
    ) {
        let flipped = terrain().is_triangulation_flipped(pos.x.cast_unsigned(), pos.y.cast_unsigned());
        let mirror = (uv_mode >> 1) & 1;
        let a7 = i32::from(flip_u);
        for (i, &corner) in VERTEX_MAP[usize::from(flipped)].iter().enumerate() {
            let c = corner.wrap::<usize>();
            let world_x = K_X_OFFSET[c].wrapping_add(pos.x);
            let z_off = K_Z_OFFSET[c];
            let world_z = pos.y.wrapping_add(z_off);
            let x_flipped = K_X_OFFSET[c] ^ a7;
            let x_inv = x_flipped ^ 1;
            let swap_uv = uv_mode & 1;
            let u_src = if swap_uv != 0 { z_off } else { x_flipped };
            let v_src = if swap_uv == 0 { z_off } else { x_inv };
            cell.corners[i] = corner.trunc::<u8>();
            let vx = &mut cell.vertices[i];
            vx.x = world_x.wrapping_shl(4).to_f32_lossy();
            vx.z = world_z.wrapping_shl(4).to_f32_lossy();
            vx.color = (color.rotate_left(8)).swap_bytes();
            vx.u = (u_src ^ mirror).to_f32_lossy();
            vx.v = (v_src ^ mirror).to_f32_lossy();
        }
        cell.height_offset = height_offset;
        Self::set_vertex_heights(cell, pos, heights, flat);
    }

    /// Appends a cell with uv mode 0 and no mirroring under its key.
    pub fn add_untextured_selection(
        &mut self,
        pos: &GridPoint<i32>,
        color: u32,
        heights: Option<&[f32; 4]>,
        height_offset: f32,
        flat: bool,
    ) {
        let mut cell = BaseCell::default();
        Self::set_vertex_positions(&mut cell, pos, color, heights, 0, false, height_offset, flat);
        self.untextured.entry(cell_key(*pos)).or_default().push(cell);
    }

    /// Appends the cell, then the texture binding for `key` from the texture binding factory; without one the cell goes in untextured, with its vertices computed again.
    #[allow(clippy::too_many_arguments)]
    pub fn add_textured_selection(
        &mut self,
        pos: &GridPoint<i32>,
        color: u32,
        heights: Option<&[f32; 4]>,
        key: &PersistResourceKey,
        uv_mode: i32,
        flip_u: bool,
        height_offset: f32,
        flat: bool,
    ) {
        let mut cell = BaseCell::default();
        Self::set_vertex_positions(&mut cell, pos, color, heights, uv_mode, flip_u, height_offset, flat);
        let factory = ctx().texture_binding_factory();
        match factory.get_binding_by_key(key) {
            None => self.add_untextured_selection(pos, color, heights, height_offset, flat),
            binding @ Some(_) => {
                self.textured.entry(cell_key(*pos)).or_default().push(TexturedCell { cell, binding });
            }
        }
    }

    /// Removes every cell with that key, from both maps.
    pub fn erase(&mut self, pos: &GridPoint<i32>) {
        self.untextured.remove(&cell_key(*pos));
        self.textured.remove(&cell_key(*pos));
    }

    pub fn clear(&mut self) {
        self.untextured.clear();
        self.textured.clear();
    }

    /// Reapplies `set_vertex_heights` to every cell with that key, untextured cells first.
    pub fn adjust_cell_heights(&mut self, pos: &GridPoint<i32>, heights: Option<&[f32; 4]>, flat: bool) {
        let k = cell_key(*pos);
        if let Some(v) = self.untextured.get_mut(&k) {
            for c in v.iter_mut() {
                Self::set_vertex_heights(c, pos, heights, flat);
            }
        }
        if let Some(v) = self.textured.get_mut(&k) {
            for c in v.iter_mut() {
                Self::set_vertex_heights(&mut c.cell, pos, heights, flat);
            }
        }
    }

    /// Runs once. With a renderer present: fetches the draw context (result unused) and packs the
    /// four render states with depth write off when render property 33 is set.
    /// Sets the combiner bytes (u16 2, 3, u16 1, 3) and stores an occupant filter with mask 0x1f4f,
    /// adding a reference.
    pub fn init(&mut self) -> bool {
        if self.initialized {
            return true;
        }
        if let Some(r) = sl_renderer() {
            // The draw context is fetched but its result is unused.
            let _ = r.get_draw_context();
            let props = ctx().render_properties();
            let b4 = !props.bool_value(33);
            let f = f32::from_bits(PACK_F_BITS);
            for (slot, i5, a7) in [(0usize, 0, 3), (2, 1, 3), (1, 0, 4), (3, 1, 4)] {
                self.render_states[slot]
                    .pack_render_state(true, true, true, false, b4, i5, true, a7, 4, 5, -1, f, 1, -1);
            }
            self.combiner[0..2].copy_from_slice(&2u16.to_le_bytes());
            self.combiner[2] = 3;
            self.combiner[4..6].copy_from_slice(&1u16.to_le_bytes());
            self.combiner[6] = 3;
            let filter = ::av_lib::occupant_filter::NetworkOccupantFilter::default();
            filter.flags.set(0x1f4f);
            let filter: Rc<dyn OccupantFilterInterface> = Rc::new(filter);
            self.filter = Some(filter);
        }
        self.initialized = true;
        true
    }

    /// Draws in two passes: pass 0 resets transparency, pass 1 sets transparency to 0.2.
    /// Each pass draws the untextured state and every untextured cell as 4 vertices in format 10, drawn indexed with `N_INDICES` (6 indices). Then it sets the textured state, texture wrap modes (2, 2, 0) and the tex combiner, and for each textured cell binds its first texture and draws the same way.
    /// Transparency is reset at the end.
    pub fn draw_cells(&self, ctx: &mut dyn PreviewDrawContext) {
        for pass in 0..2usize {
            if pass == 0 {
                ctx.reset_transparency();
            } else {
                ctx.set_transparency(0.2);
            }
            ctx.set_render_state(&self.render_states[pass]);
            for c in self.untextured.values().flatten() {
                ctx.set_vertex_buffer(10, 4, &c.vertices);
                ctx.draw_prims_indexed(0, 6, &N_INDICES);
            }
            ctx.set_render_state(&self.render_states[2 + pass]);
            ctx.set_tex_wrap_modes(2, 2, 0);
            // The combiner is 12 bytes: the 8 combiner bytes followed by the extra word.
            let mut comb = [0u8; 12];
            comb[..8].copy_from_slice(&self.combiner);
            comb[8..].copy_from_slice(&self.combiner_extra_word.to_le_bytes());
            ctx.set_tex_combiner(&comb, 0);
            for c in self.textured.values().flatten() {
                // The binding's first driver texture.
                let b = c.binding.as_ref().expect("textured cell without binding");
                let tex = b.texture(0);
                ctx.set_texture(tex, 0);
                ctx.set_vertex_buffer(10, 4, &c.cell.vertices);
                ctx.draw_prims_indexed(0, 6, &N_INDICES);
            }
        }
        ctx.reset_transparency();
    }

    /// Sets a depth offset of 4 around `draw_cells`, resets the model-view transform and sets an identity model transform; restores the previous depth offset afterwards.
    pub fn update(&self, ctx: &mut dyn PreviewDrawContext) -> bool {
        let old = ctx.depth_offset();
        ctx.set_depth_offset(4);
        ctx.reset_model_view_transform();
        ctx.set_model_transform(&crate::network_layout_view::IDENTITY_TRANSFORM);
        self.draw_cells(ctx);
        ctx.set_depth_offset(old);
        true
    }
}

/// The `DrawContext` calls Update and `DrawCells` make; `DrawContext` implements this (as
/// `LayoutDrawContext` in `network_layout_view.rs`).
pub trait PreviewDrawContext {
    /// The current depth offset, read directly.
    fn depth_offset(&self) -> i32;
    /// `DrawContext::SetDepthOffset(int)`.
    fn set_depth_offset(&mut self, v: i32);
    /// `DrawContext::ResetModelViewTransform()`.
    fn reset_model_view_transform(&mut self);
    /// `DrawContext::SetModelTransform(Transform` const&): the 56-byte image of the transform.
    fn set_model_transform(&mut self, t: &[u32; 14]);
    /// `DrawContext::ResetTransparency()`.
    fn reset_transparency(&mut self);
    /// `DrawContext::SetTransparency(float)`.
    fn set_transparency(&mut self, a: f32);
    /// `DrawContext::SetRenderState(PackedRenderStateBits` const&).
    fn set_render_state(&mut self, rs: &PackedRenderStateBits);
    /// `DrawContext::SetVertexBuffer(eGDVertexFormat`, unsigned, void const*).
    fn set_vertex_buffer(&mut self, format: u32, count: u32, verts: &[PreviewVertex; 4]);
    /// `DrawContext::DrawPrimsIndexed(eGDPrimType`, int, unsigned short const*).
    fn draw_prims_indexed(&mut self, prim: u32, count: i32, indices: &[u16; 6]);
    /// `DrawContext::SetTexWrapModes(eGDTextureParam`, eGDTextureParam, int).
    fn set_tex_wrap_modes(&mut self, s: u32, t: u32, stage: i32);
    /// Sets the 12 bytes of the combiner, followed by the stage.
    fn set_tex_combiner(&mut self, c: &[u8; 12], stage: i32);
    /// `DrawContext::SetTexture(unsigned`, int).
    fn set_texture(&mut self, tex: u32, stage: i32);
}

/// The av_scene3d `DrawContext` (Render3D hands it shared, methods on `&self`).
impl PreviewDrawContext for ::av_scene3d::draw_context::DrawContext {
    /// Read directly.
    fn depth_offset(&self) -> i32 {
        self.depth_offset.get()
    }
    fn set_depth_offset(&mut self, v: i32) {
        ::av_scene3d::draw_context::DrawContext::set_depth_offset(self, v);
    }
    fn reset_model_view_transform(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    /// Sets the model transform from its 56-byte image.
    fn set_model_transform(&mut self, t: &[u32; 14]) {
        let f = |i: usize| f32::from_bits(t[i]);
        let row = |i: usize| Vector3 { x: f(i), y: f(i + 1), z: f(i + 2) };
        let xf = av_iface::types::Transform {
            generation: t[0].trunc::<u8>(),
            flags: (t[0] >> 8).trunc::<u8>(),
            rot: av_iface::types::Matrix3 { rows: [row(1), row(4), row(7)] },
            trans_scale: [f(10), f(11), f(12), f(13)],
        };
        ::av_scene3d::draw_context::DrawContext::set_model_transform(self, &xf);
    }
    fn reset_transparency(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_transparency(self);
    }
    /// `DrawContext::SetTransparency(float)`.
    fn set_transparency(&mut self, a: f32) {
        ::av_scene3d::draw_context::DrawContext::set_transparency(self, a);
    }
    fn set_render_state(&mut self, rs: &PackedRenderStateBits) {
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, rs);
    }
    fn set_vertex_buffer(&mut self, format: u32, count: u32, verts: &[PreviewVertex; 4]) {
        // SAFETY: DrawCells draws (DrawPrimsIndexed) while the cell is still borrowed.
        unsafe {
            ::av_scene3d::draw_context::DrawContext::set_vertex_buffer(
                self,
                format,
                count,
                verts.as_ptr().cast::<u8>(),
            );
        }
    }
    /// `DrawContext::DrawPrimsIndexed(eGDPrimType`, int, unsigned short const*).
    fn draw_prims_indexed(&mut self, prim: u32, count: i32, indices: &[u16; 6]) {
        ::av_scene3d::draw_context::DrawContext::draw_prims_indexed(self, prim, count, indices);
    }
    /// `DrawContext::SetTexWrapModes(eGDTextureParam`, eGDTextureParam, int).
    fn set_tex_wrap_modes(&mut self, s: u32, t: u32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_wrap_modes(self, s.cast_signed(), t.cast_signed(), stage);
    }
    fn set_tex_combiner(&mut self, c: &[u8; 12], stage: i32) {
        let comb = graphic::simgl::driver::GDCombiner { bytes: *c };
        ::av_scene3d::draw_context::DrawContext::set_tex_combiner(self, &comb, stage);
    }
    /// `DrawContext::SetTexture(unsigned`, int).
    fn set_texture(&mut self, tex: u32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, tex.cast_signed(), stage);
    }
}

/// The view-object face of the network preview, the object the network tool registers with the renderer.
/// The data lives in `Rc<RefCell<NetworkPreview>>`; this face shares it, and [`preview_view_object`] returns the same face while it lives, so adding and removing the view object see one object.
pub struct NetworkPreviewViewObject {
    pub preview: Rc<std::cell::RefCell<NetworkPreview>>,
}

thread_local! {
    static PREVIEW_FACES: std::cell::RefCell<Vec<(*const std::cell::RefCell<NetworkPreview>, std::rc::Weak<NetworkPreviewViewObject>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The ViewObject3DInterface face of the preview (the same object while any holder keeps it).
pub fn preview_view_object(preview: &Rc<std::cell::RefCell<NetworkPreview>>) -> Rc<dyn ViewObject3DInterface> {
    let key = Rc::as_ptr(preview);
    PREVIEW_FACES.with(|f| {
        let mut f = f.borrow_mut();
        f.retain(|(_, w)| w.strong_count() > 0);
        if let Some((_, w)) = f.iter().find(|(k, _)| *k == key)
            && let Some(o) = w.upgrade()
        {
            return o as Rc<dyn ViewObject3DInterface>;
        }
        let o = Rc::new(NetworkPreviewViewObject { preview: preview.clone() });
        f.push((key, Rc::downgrade(&o)));
        o as Rc<dyn ViewObject3DInterface>
    })
}

impl Object for NetworkPreviewViewObject {
    // Exposes the view-object and unknown interfaces, both resolving to this object. Reference counting uses the default behaviour.
    framework::interfaces! { NetworkPreviewViewObject {
        dyn ViewObject3DInterface,
        dyn Object,
    } }
}

impl ViewObject3DInterface for NetworkPreviewViewObject {
    /// Updates the preview through the context's [`PreviewDrawContext`] view.
    fn update(&self, draw_context: &DrawContext) -> bool {
        let p = self.preview.borrow();
        // The shared context: its methods take `&self`; the trait wants `&mut`, so go through a
        // local wrapper of the reference (no aliasing &mut is created).
        let mut shared = SharedCtx(draw_context);
        p.update(&mut shared)
    }
    /// Ignores its arguments and returns 0.
    fn pick(&self, _a0: &Vector3, _a1: &Vector3, _a2: Option<&DrawContext>, _a3: Option<&mut [f32; 3]>) -> bool {
        false
    }
}

/// A shared `&DrawContext` as a `PreviewDrawContext` (same calls on the shared context).
struct SharedCtx<'a>(&'a ::av_scene3d::draw_context::DrawContext);

impl PreviewDrawContext for SharedCtx<'_> {
    fn depth_offset(&self) -> i32 {
        self.0.depth_offset.get()
    }
    fn set_depth_offset(&mut self, v: i32) {
        self.0.set_depth_offset(v);
    }
    fn reset_model_view_transform(&mut self) {
        self.0.reset_model_view_transform();
    }
    fn set_model_transform(&mut self, t: &[u32; 14]) {
        let f = |i: usize| f32::from_bits(t[i]);
        let row = |i: usize| Vector3 { x: f(i), y: f(i + 1), z: f(i + 2) };
        let xf = av_iface::types::Transform {
            generation: t[0].trunc::<u8>(),
            flags: (t[0] >> 8).trunc::<u8>(),
            rot: av_iface::types::Matrix3 { rows: [row(1), row(4), row(7)] },
            trans_scale: [f(10), f(11), f(12), f(13)],
        };
        self.0.set_model_transform(&xf);
    }
    fn reset_transparency(&mut self) {
        self.0.reset_transparency();
    }
    fn set_transparency(&mut self, a: f32) {
        self.0.set_transparency(a);
    }
    fn set_render_state(&mut self, rs: &PackedRenderStateBits) {
        self.0.set_render_state(rs);
    }
    fn set_vertex_buffer(&mut self, format: u32, count: u32, verts: &[PreviewVertex; 4]) {
        // SAFETY: DrawCells draws while the cell is still borrowed.
        unsafe { self.0.set_vertex_buffer(format, count, verts.as_ptr().cast::<u8>()) }
    }
    fn draw_prims_indexed(&mut self, prim: u32, count: i32, indices: &[u16; 6]) {
        self.0.draw_prims_indexed(prim, count, indices);
    }
    fn set_tex_wrap_modes(&mut self, s: u32, t: u32, stage: i32) {
        self.0.set_tex_wrap_modes(s.cast_signed(), t.cast_signed(), stage);
    }
    fn set_tex_combiner(&mut self, c: &[u8; 12], stage: i32) {
        self.0.set_tex_combiner(&graphic::simgl::driver::GDCombiner { bytes: *c }, stage);
    }
    fn set_texture(&mut self, tex: u32, stage: i32) {
        self.0.set_texture(tex.cast_signed(), stage);
    }
}

impl Default for NetworkPreview {
    fn default() -> Self {
        Self::new()
    }
}

/// Reads the terrain altitude at a vertex, delegating to the terrain map's `get_altitude_at_vertex`.
fn terrain_altitude(t: &dyn TerrainInterface, x: i32, z: i32) -> f32 {
    t.get_altitude_at_vertex(x, z)
}

/// Reads the water depth at a vertex, delegating to the terrain map's `get_water_depth_at_vertex`.
fn terrain_water_depth(t: &dyn TerrainInterface, x: i32, z: i32) -> f32 {
    t.get_water_depth_at_vertex(x, z)
}

#[cfg(test)]
mod tests;
