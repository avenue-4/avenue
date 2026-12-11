//! The layout view of the networks: a map colored per cell (zones, transport lots and the networks, colored by network type), plus the ferry routes drawn as paths.
//! The renderer handle is an `Rc<dyn Render3DInterface>` rather than the `dyn Any` used by av_iface.
//! The Update logic is in [`NetworkLayoutView::update_with`], over the trait [`LayoutDrawContext`]. The `DrawContext` of av_scene3d implements it; the tests pass a log.
//! The path view's data lives in `path_view.rs`. Its COM-facing object is [`PathViewObject`], which receives the Add/RemoveViewObject calls.
//! Ferry routes are added by [`add_ferry_routes`], which writes to a [`FerryPathSink`].

use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_automata::compressed_route_reader::{CompressedRouteReader, UncompressedData};
use ::av_scene3d::packed_render_state::PackedRenderStateBits;
use av_iface::types::{DrawContext, Vector3};
use av_iface::*;

use crate::network_placement_utils::NetworkORFilter;
use crate::path_view::{PathDrawContext, PathInfo, PathVertex, PathView};
use framework::cast::*;

/// Occupant type requested from `GetOccupantsByStandardCityCells` (-948781160).
const TYPE_NETWORK_OCCUPANT: u32 = 0xc772bf98;
/// Object.
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_IGZ_UNKNOWN: u32 = 1;

/// Default colors: 14 `u32` values, 56 bytes.
pub const K_DEFAULT_COLORS: [u32; 14] = [
    0x40c8c8c8, 0xff232323, 0xff969696, 0xff969696, 0xff969696, 0xff780094, 0xff780094, 0xffaf1e1e, 0xffaf1e1e,
    0xff30305f, 0xff30305f, 0xff507d50, 0xff30305f, 0x1affffc8,
];
/// Maps each map index to its network type, used when rebuilding the map.
const MAP_INDEX_TO_NETWORK_TYPE: [u32; 9] = [3, 1, 10, 0, 6, 9, 8, 12, 2];
/// The map index the extra networks of the `transport_map_extra_networks` rule take, after the nine of
/// [`MAP_INDEX_TO_NETWORK_TYPE`] (the indices between them are the zone and lot colours).
const DIRT_ROAD_MAP_INDEX: u32 = 14;
/// The network type of the Dirt Road, the extra network the tests use.
#[cfg(test)]
const DIRT_ROAD_NETWORK_TYPE: u32 = 11;
/// The property of the colour table exemplar that holds the Dirt Road colour (ARGB).
const DIRT_ROAD_COLOR_PROPERTY: u32 = 0xab9e_c144;
/// The colour table indices of the Road (map index 3) and the Highway (map index 8).
const COLOR_INDEX_ROAD: usize = 3;
const COLOR_INDEX_HIGHWAY: usize = 8;

/// The colour the regional transport map draws Dirt Roads in: the exemplar's own colour when it has one, else the
/// Highway colour, else the Road colour; 0 (not drawn) when both of those are hidden. A colour is hidden when its
/// alpha is 0.
fn dirt_road_map_color(property: Option<u32>, colors: &[u32; 14]) -> u32 {
    if let Some(color) = property {
        return color;
    }
    if colors[COLOR_INDEX_HIGHWAY] >> 24 != 0 {
        return colors[COLOR_INDEX_HIGHWAY];
    }
    if colors[COLOR_INDEX_ROAD] >> 24 != 0 { colors[COLOR_INDEX_ROAD] } else { 0 }
}

/// The network types (a mask) the map draws besides its own nine: the published `transport_map_extra_networks`
/// rule's (none by default).
fn extra_map_networks() -> u32 {
    framework::extension::rules::with_current(|r| r.transport_map_extra_networks)
}

/// The (map index, network type) pairs of the extra networks of `mask` in the extra colour `color`: none when the
/// colour is hidden (alpha 0); each network type the map does not draw already, in type order, at
/// [`DIRT_ROAD_MAP_INDEX`].
fn extra_map_types(mask: u32, color: u32) -> Vec<(u32, u32)> {
    if color >> 24 == 0 {
        return Vec::new();
    }
    (0..K_FLAG_FOR_NETWORK_TYPE.len().trunc::<u32>())
        .filter(|&nt| mask >> nt & 1 != 0 && !MAP_INDEX_TO_NETWORK_TYPE.contains(&nt))
        .map(|nt| (DIRT_ROAD_MAP_INDEX, nt))
        .collect()
}

/// Reads the Dirt Road colour property of the colour table exemplar.
fn dirt_road_color_property() -> Option<u32> {
    let rm = ::av_res::exemplar_cache::sp_rm_slots()?;
    let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x690f_693f, instance_id: 0x0b9e_c13d };
    let res = rm.get_resource(&key, IID_ISC_RES_EXEMPLAR)?;
    let ex = res.role::<dyn ResExemplarInterface>()?;
    let holder = ex.as_isc_property_holder()?;
    let p = holder.get_property(DIRT_ROAD_COLOR_PROPERTY)?;
    p.get_property_value().uint32_values().first().copied()
}

/// Bit flag for each network type.
const K_FLAG_FOR_NETWORK_TYPE: [u32; 13] = [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096];
/// Neighbour table for the first pass of the map rebuild: {source, int, destination, int}; 0 = the cell itself, 1 = the neighbour at x-1.
const PROP: [[u8; 4]; 14] = [
    [0, 0, 1, 0],
    [0, 0, 1, 1],
    [0, 0, 1, 2],
    [0, 0, 1, 3],
    [0, 1, 0, 0],
    [0, 1, 1, 1],
    [0, 1, 1, 2],
    [0, 3, 0, 0],
    [0, 3, 1, 2],
    [0, 3, 1, 3],
    [0, 2, 0, 1],
    [0, 2, 0, 3],
    [0, 2, 0, 0],
    [0, 2, 1, 2],
];
/// Neighbour table for the second pass of the map rebuild; the neighbour is at z-1.
const PROP_0: [[u8; 4]; 14] = [
    [0, 1, 1, 0],
    [0, 1, 1, 1],
    [0, 1, 1, 2],
    [0, 1, 1, 3],
    [0, 0, 0, 1],
    [0, 0, 1, 0],
    [0, 0, 1, 3],
    [0, 2, 0, 1],
    [0, 2, 1, 2],
    [0, 2, 1, 3],
    [0, 3, 0, 0],
    [0, 3, 0, 1],
    [0, 3, 0, 2],
    [0, 3, 1, 3],
];
/// Index triples used when rebuilding the map: 4 rows of 3 `u16` values.
const INDICES: [[usize; 3]; 4] = [[3, 4, 0], [0, 4, 1], [1, 4, 2], [2, 4, 3]];

/// `sVF_V3F_C4UB` (16 B): position and RGBA color in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct VertexV3FC4UB {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: u32,
}

/// Color ARGB -> bytes RGBA do vértice: `bswap32(c << 8 | c >> 24)` (`RebuildMap`).
fn argb_to_c4ub(c: u32) -> u32 {
    c.rotate_left(8).swap_bytes()
}

/// The identity Transform that Update builds on the stack: flags 0, identity 3x3 matrix, translation 0, scale 1.0 (0x3f800000).
pub const IDENTITY_TRANSFORM: [u32; 14] =
    [0, 0x3f800000, 0, 0, 0, 0x3f800000, 0, 0, 0, 0x3f800000, 0, 0, 0, 0x3f800000];

/// The calls that Update makes to the draw context (outside the round).
/// The port of the draw context implements this.
pub trait LayoutDrawContext {
    /// The current depth offset of the draw context, read directly.
    fn depth_offset(&self) -> i32;
    /// `DrawContext::SetDepthOffset(int)`.
    fn set_depth_offset(&mut self, v: i32);
    /// `DrawContext::ResetModelViewTransform()`.
    fn reset_model_view_transform(&mut self);
    /// `DrawContext::SetModelTransform(Transform` const&): a imagem de 56 B do transform.
    fn set_model_transform(&mut self, t: &[u32; 14]);
    /// `DrawContext::ResetTransparency()`.
    fn reset_transparency(&mut self);
    /// `DrawContext::SetRenderState(PackedRenderStateBits` const&).
    fn set_render_state(&mut self, rs: &PackedRenderStateBits);
    /// `DrawContext::SetVertexBuffer(eGDVertexFormat`, unsigned, void const*).
    fn set_vertex_buffer(&mut self, format: u32, count: u32, verts: &[VertexV3FC4UB]);
    /// `DrawContext::DrawPrims(eGDPrimType`, unsigned, unsigned).
    fn draw_prims(&mut self, prim: u32, first: u32, count: u32);
    /// Binds a texture to a texture stage, as used when drawing paths.
    fn set_texture(&mut self, texture: i32, stage: i32);
    /// `DrawContext::SetTexWrapModes(eGDTextureParam`, eGDTextureParam, int) (`DrawPath`).
    fn set_tex_wrap_modes(&mut self, s: i32, t: i32, stage: i32);
    /// `DrawContext::DrawPrims(eGDPrimType`, eGDVertexFormat, unsigned, void const*) with the
    /// PathView vertices (`DrawPath` and `DrawArrowhead`).
    fn draw_path_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[PathVertex]);
}

impl LayoutDrawContext for ::av_scene3d::draw_context::DrawContext {
    /// The current depth offset, read directly.
    fn depth_offset(&self) -> i32 {
        self.depth_offset.get()
    }
    /// Sets the depth offset.
    fn set_depth_offset(&mut self, v: i32) {
        ::av_scene3d::draw_context::DrawContext::set_depth_offset(self, v);
    }
    /// Resets the model-view transform.
    fn reset_model_view_transform(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    /// Sets the model transform from a 56-byte image: a 3x3 matrix at bytes 4..40 and 16 further bytes at 40..56.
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
    /// Resets the transparency state.
    fn reset_transparency(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_transparency(self);
    }
    /// Sets the packed render state.
    fn set_render_state(&mut self, rs: &PackedRenderStateBits) {
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, rs);
    }
    /// Sets the vertex buffer: format, count and vertex data.
    fn set_vertex_buffer(&mut self, format: u32, count: u32, verts: &[VertexV3FC4UB]) {
        // SAFETY: Update draws (DrawPrims) with the same vector still borrowed.
        unsafe {
            ::av_scene3d::draw_context::DrawContext::set_vertex_buffer(
                self,
                format,
                count,
                verts.as_ptr().cast::<u8>(),
            );
        }
    }
    /// Draws primitives of the given type.
    fn draw_prims(&mut self, prim: u32, first: u32, count: u32) {
        ::av_scene3d::draw_context::DrawContext::draw_prims(self, prim, first.cast_signed(), count.cast_signed());
    }
    /// Binds a texture to a texture stage.
    fn set_texture(&mut self, texture: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, texture, stage);
    }
    /// Sets the texture wrap modes for the S and T coordinates on a stage.
    fn set_tex_wrap_modes(&mut self, s: i32, t: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_wrap_modes(self, s, t, stage);
    }
    /// Draws primitives of the given type from `count` path vertices in the given format.
    fn draw_path_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[PathVertex]) {
        // SAFETY: `verts` holds `count` vertices of format 10 (0x18 bytes) for the whole call.
        unsafe {
            ::av_scene3d::draw_context::DrawContext::draw_prims_buffer(
                self,
                prim,
                format,
                count,
                verts.as_ptr().cast::<u8>(),
            );
        }
    }
}

/// The same calls on a shared `&DrawContext`, since its methods take `&self`.
impl LayoutDrawContext for &::av_scene3d::draw_context::DrawContext {
    /// The current depth offset, read directly.
    fn depth_offset(&self) -> i32 {
        self.depth_offset.get()
    }
    /// Sets the depth offset.
    fn set_depth_offset(&mut self, v: i32) {
        ::av_scene3d::draw_context::DrawContext::set_depth_offset(self, v);
    }
    /// Resets the model-view transform.
    fn reset_model_view_transform(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    /// Sets the model transform from a 56-byte image: a 3x3 matrix at bytes 4..40 and 16 further bytes at 40..56.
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
    /// Resets the transparency state.
    fn reset_transparency(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_transparency(self);
    }
    /// Sets the packed render state.
    fn set_render_state(&mut self, rs: &PackedRenderStateBits) {
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, rs);
    }
    /// Sets the vertex buffer: format, count and vertex data.
    fn set_vertex_buffer(&mut self, format: u32, count: u32, verts: &[VertexV3FC4UB]) {
        // SAFETY: Update draws (DrawPrims) with the same vector still borrowed.
        unsafe {
            ::av_scene3d::draw_context::DrawContext::set_vertex_buffer(
                self,
                format,
                count,
                verts.as_ptr().cast::<u8>(),
            );
        }
    }
    /// Draws primitives of the given type.
    fn draw_prims(&mut self, prim: u32, first: u32, count: u32) {
        ::av_scene3d::draw_context::DrawContext::draw_prims(self, prim, first.cast_signed(), count.cast_signed());
    }
    /// Binds a texture to a texture stage.
    fn set_texture(&mut self, texture: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, texture, stage);
    }
    /// Sets the texture wrap modes for the S and T coordinates on a stage.
    fn set_tex_wrap_modes(&mut self, s: i32, t: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_wrap_modes(self, s, t, stage);
    }
    /// Draws primitives of the given type from `count` path vertices in the given format.
    fn draw_path_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[PathVertex]) {
        // SAFETY: `verts` holds `count` vertices of format 10 (0x18 bytes) for the whole call.
        unsafe {
            ::av_scene3d::draw_context::DrawContext::draw_prims_buffer(
                self,
                prim,
                format,
                count,
                verts.as_ptr().cast::<u8>(),
            );
        }
    }
}

/// The path view as a COM object. The data stays in [`PathView`]; this type provides the view-object interface, because Add/RemoveViewObject need the same object.
pub struct PathViewObject {
    pub ref_count: Cell<u32>,
    pub view: RefCell<PathView>,
}

impl PathViewObject {
    /// Creates a new path view.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { ref_count: Cell::new(0), view: RefCell::new(PathView::new()) })
    }

    /// Draws the view: returns true without drawing if there are no paths. Otherwise saves the depth offset, sets it to 15, resets the model-view transform, sets the identity model transform, draws each path in order, restores the depth offset and returns true.
    pub fn update_with(&self, ctx: &mut dyn LayoutDrawContext) -> bool {
        let view = self.view.borrow();
        if view.paths.is_empty() {
            return true;
        }
        let depth = ctx.depth_offset();
        ctx.set_depth_offset(15);
        ctx.reset_model_view_transform();
        ctx.set_model_transform(&IDENTITY_TRANSFORM);
        for path in &view.paths {
            draw_path(&view, ctx, path);
        }
        ctx.set_depth_offset(depth);
        true
    }
}

/// The [`LayoutDrawContext`] as the [`PathDrawContext`] PathView draws on (the same
/// `DrawContext` in the original).
struct PathCtx<'a>(&'a mut dyn LayoutDrawContext);

impl PathDrawContext for PathCtx<'_> {
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[PathVertex]) {
        self.0.draw_path_prims(prim, format, count, verts);
    }
    fn depth_offset(&self) -> i32 {
        self.0.depth_offset()
    }
    fn set_depth_offset(&mut self, offset: i32) {
        self.0.set_depth_offset(offset);
    }
    fn reset_model_view_transform(&mut self) {
        self.0.reset_model_view_transform();
    }
    /// The 56-byte image of the transform: bytes 0 and 1 hold the generation and flags, with
    /// padding bytes 2 to 4 set to zero;
    /// the rotation is stored at bytes 4 onward and at bytes 40 to 56.
    fn set_model_transform(&mut self, t: &av_iface::types::Transform) {
        let mut w = [0u32; 14];
        w[0] = u32::from(t.generation) | (u32::from(t.flags)) << 8;
        for (r, row) in t.rot.rows.iter().enumerate() {
            w[1 + r * 3] = row.x.to_bits();
            w[2 + r * 3] = row.y.to_bits();
            w[3 + r * 3] = row.z.to_bits();
        }
        for (i, f) in t.trans_scale.iter().enumerate() {
            w[10 + i] = f.to_bits();
        }
        self.0.set_model_transform(&w);
    }
    fn set_render_state(&mut self, state: &PackedRenderStateBits) {
        self.0.set_render_state(state);
    }
    fn set_texture(&mut self, texture: i32, stage: i32) {
        self.0.set_texture(texture, stage);
    }
    fn set_tex_wrap_modes(&mut self, s: i32, t: i32, stage: i32) {
        self.0.set_tex_wrap_modes(s, t, stage);
    }
}

/// Draws one path through [`PathView::draw_path`], using the [`LayoutDrawContext`].
fn draw_path(view: &PathView, ctx: &mut dyn LayoutDrawContext, path: &PathInfo) {
    view.draw_path(&mut PathCtx(ctx), path);
}

impl Object for PathViewObject {
    // Besides the base unknown interface, this answers the view-object interface, because callers draw through it.
    framework::interfaces! { PathViewObject {
        dyn ViewObject3DInterface,
        dyn Object,
    } }
}

impl ViewObject3DInterface for PathViewObject {
    /// Updates by delegating to [`PathViewObject::update_with`], using the `DrawContext` as a [`LayoutDrawContext`].
    fn update(&self, draw_context: &DrawContext) -> bool {
        let mut d: &::av_scene3d::draw_context::DrawContext = draw_context;
        self.update_with(&mut d)
    }
    /// Pick ignores its arguments and returns 0.
    fn pick(&self, _a0: &Vector3, _a1: &Vector3, _a2: Option<&DrawContext>, _a3: Option<&mut [f32; 3]>) -> bool {
        false
    }
}

/// The path view as an `ViewObject3DInterface`, for Add/RemoveViewObject: the object itself.
fn path_view_object(pv: &Rc<PathViewObject>) -> Rc<dyn ViewObject3DInterface> {
    pv.clone()
}

/// `SL::spRenderer` as Render3DInterface (convention in the module doc).
fn sl_renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// Implements the view-object and unknown interfaces with a reference count.
/// Dropping the view frees only the vertex vector; the Rust `Drop` does the same.
pub struct NetworkLayoutView {
    /// Reference count.
    pub ref_count: Cell<u32>,
    /// The list of vertices.
    pub vertices: RefCell<Vec<VertexV3FC4UB>>,
    pub initialized: Cell<bool>,
    pub render_state: RefCell<PackedRenderStateBits>,
    /// Core colors by map index (0 to 8), followed by the zone and lot colors at indices 9 to 13.
    pub colors: RefCell<[u32; 14]>,
}

impl NetworkLayoutView {
    /// Creates a new view with an empty vertex list, a zeroed render state (25 bytes cleared), and
    /// the default colors.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            ref_count: Cell::new(0),
            vertices: RefCell::new(Vec::new()),
            initialized: Cell::new(false),
            render_state: RefCell::new(PackedRenderStateBits { state: 0, mask: 0 }),
            colors: RefCell::new(K_DEFAULT_COLORS),
        })
    }

    /// Initialises the layout view.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        if let Some(r) = sl_renderer() {
            let _ = r.get_draw_context();
            // Reads boolean render property 33. Each entry of the render-property vector is 0x40 bytes, and its value sits at offset 0x38.
            let rp = ctx().render_properties();
            let b = rp.bool_value(33);
            // Packs the render state with fixed values: the flag is set when `b == 0`, the float argument is -1.0 (bit pattern 0xbf800000), and the remaining arguments are constants.
            self.render_state.borrow_mut().pack_render_state(
                true,
                true,
                true,
                false,
                !b,
                0,
                true,
                3,
                4,
                5,
                -1,
                f32::from_bits(0xbf80_0000),
                1,
                -1,
            );
        }
        // Looks up the colour palette exemplar through the resource manager by its type, group and instance IDs, then reads up to 14 colours from its property and copies them.
        // The holder is not null-checked here.
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (the original does not test)");
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x690f_693f, instance_id: 0x0b9e_c13d };
        if let Some(res) = rm.get_resource(&key, IID_ISC_RES_EXEMPLAR) {
            let ex = res.role::<dyn ResExemplarInterface>().expect("GetResource pelo IID de cISCResExemplar");
            let holder = ex.as_isc_property_holder().expect("cISCPropertyHolder null (the original crashes)");
            if let Some(p) = holder.get_property(0xab9e_c143) {
                let var = p.get_property_value();
                let data = var.uint32_values();
                // `v10 < 15 ? v10 : 14` signed (cmpl/cmovl): a count >= 2^31 would be negative and the original's memmove
                // would copy garbage; here it stays without a copy.
                let n = (var.get_count().cast_signed()).clamp(0, 14).wrap::<usize>();
                let src = &data[..n.min(data.len())];
                if !src.is_empty() {
                    self.colors.borrow_mut()[..src.len()].copy_from_slice(src);
                }
            }
        }
        self.initialized.set(true);
        true
    }

    /// Per-frame update, working through the draw-context trait.
    pub fn update_with(&self, ctx: &mut dyn LayoutDrawContext) -> bool {
        let depth = ctx.depth_offset();
        ctx.set_depth_offset(4);
        ctx.reset_model_view_transform();
        ctx.set_model_transform(&IDENTITY_TRANSFORM);
        ctx.reset_transparency();
        ctx.set_render_state(&self.render_state.borrow());
        let verts = self.vertices.borrow();
        let mut at = 0usize;
        let mut left = verts.len().trunc::<u32>();
        while left != 0 {
            let n = left.min(384);
            ctx.set_vertex_buffer(1, n, &verts[at..at + n as usize]);
            ctx.draw_prims(0, 0, n);
            at += n as usize;
            left -= n;
        }
        ctx.set_depth_offset(depth);
        true
    }

    /// Rebuilds the layout map.
    pub fn rebuild_map(&self) {
        let om = ctx().occupant_manager();
        let filter: Rc<dyn OccupantFilterInterface> = NetworkORFilter::with_flags(0x1f4f);
        let mut occupants: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_standard_city_cells(&mut occupants, None, None, TYPE_NETWORK_OCCUPANT, 0xffff_ffff);
        let city = ctx().city();
        let cx = city.cell_count_x().cast_unsigned();
        let cz = city.cell_count_z().cast_unsigned();
        // One slot per cell edge: 256x256 cells x 4 edges for vanilla cities, larger for giant cities.
        let dims = LayoutGridDims::new(cx, cz);
        let mut grid = vec![0i32; dims.len()];
        // The `transport_map_extra_networks` rule adds networks to the map, drawn in the extra colour when it is visible.
        let mut dirt_road_color = 0u32;
        let mut map_types: Vec<(u32, u32)> =
            MAP_INDEX_TO_NETWORK_TYPE.iter().enumerate().map(|(mi, &nt)| (mi.trunc::<u32>(), nt)).collect();
        let extra = extra_map_networks();
        if extra != 0 {
            dirt_road_color = dirt_road_map_color(dirt_road_color_property(), &self.colors.borrow());
            map_types.extend(extra_map_types(extra, dirt_road_color));
        }

        for occ in &occupants {
            let no = occ.as_network_occupant().expect("RebuildMap: network occupant without cISC4NetworkOccupant");
            if !no.has_any_network_flag(0x1f4f) {
                continue;
            }
            let (mut x, mut z) = (0u32, 0u32);
            no.get_occupied_cell(&mut x, &mut z);
            if x >= cx || z >= cz {
                continue;
            }
            let cell = dims.cell(x, z);
            let mut flags = no.get_network_flag() & 0x1f4f;
            if flags == 9 {
                let e = no.get_edge_types_flag(NetworkManager_eNetworkType(0)).cast_unsigned();
                let t = ((e & 0x0707_0707).wrapping_add(0x0707_0707)) & 0x0808_0808;
                if t.wrapping_add(0x0fff_ffff) & t == 0 {
                    let e = no.get_edge_types_flag(NetworkManager_eNetworkType(3)).cast_unsigned();
                    let t = ((e & 0x0707_0707).wrapping_add(0x0707_0707)) & 0x0808_0808;
                    flags = if t.wrapping_add(0x0fff_ffff) & t < 1 { 8 } else { 9 };
                }
            }
            for &(mi, nt) in &map_types {
                if K_FLAG_FOR_NETWORK_TYPE[nt as usize] & flags == 0 {
                    continue;
                }
                let edges = no.get_edge_types_flag(NetworkManager_eNetworkType(nt)).cast_unsigned();
                let val = dims.pack(mi, x, z);
                if edges == 0 {
                    if !no.has_network_flag(0x10_0000) {
                        grid[cell..cell + 4].fill(val);
                    }
                    continue;
                }
                let isolated = !(edges << 1) & edges;
                let isolated_hi = isolated & 0x0200_0200;
                let isolated_lo = isolated & 0x0002_0002;
                if edges & 0x0404_0404 == 0
                    && isolated_hi != 0x0200_0200
                    && isolated_lo != 0x0002_0002
                    && (edges & 0x00ff_00ff != 0 || isolated_hi == 0)
                    && (edges & 0xff00_ff00 != 0 || isolated_lo == 0)
                {
                    for i in 0..4 {
                        if (edges >> (8 * i)) & 0xff != 0 {
                            grid[cell + i] = val;
                        }
                    }
                } else {
                    grid[cell..cell + 4].fill(val);
                }
            }
        }

        // Propagates the wide networks (indexes 5, 8, 9: 800 >> v & 1, 64-bit shr) to the neighbor at x-1 and then at z-1.
        // At the edge the neighbor is a stack zero buffer (l72/l88) that persists between the cells, as in the original.
        let mut zero_x = [0i32; 4];
        let mut zero_z = [0i32; 4];
        for pass in 0..2 {
            let table = if pass == 0 { &PROP } else { &PROP_0 };
            for x in 0..cx {
                for z in 0..cz {
                    let cur = dims.cell(x, z);
                    let edge = if pass == 0 { x == 0 } else { z == 0 };
                    let nb = if edge {
                        None
                    } else if pass == 0 {
                        Some(cur - dims.west_step())
                    } else {
                        Some(cur - 4)
                    };
                    let zb = if pass == 0 { &mut zero_x } else { &mut zero_z };
                    for p in table {
                        let src = if p[0] == 0 {
                            grid[cur + p[1] as usize]
                        } else {
                            nb.map_or(zb[p[1] as usize], |b| grid[b + p[1] as usize])
                        };
                        let dst = if p[2] == 0 {
                            grid[cur + p[3] as usize]
                        } else {
                            nb.map_or(zb[p[3] as usize], |b| grid[b + p[3] as usize])
                        };
                        let s8 = src.trunc::<u8>();
                        if s8 > dst.trunc::<u8>() && (800u64 >> (s8 & 63)) & 1 != 0 {
                            if p[2] == 0 {
                                grid[cur + p[3] as usize] = src;
                            } else {
                                match nb {
                                    Some(b) => grid[b + p[3] as usize] = src,
                                    None => zb[p[3] as usize] = src,
                                }
                            }
                        }
                    }
                }
            }
        }

        let terrain = ctx().terrain();
        let zm = ctx().zone_manager();
        let lm = ctx().lot_manager();
        let zone_grid = zm.get_zone_grid().expect("RebuildMap: GetZoneGrid");
        let zones = zone_grid.get_grid_data();
        let colors = *self.colors.borrow();
        let map_color = |idx: usize| if idx == DIRT_ROAD_MAP_INDEX as usize { dirt_road_color } else { colors[idx] };
        let mut out = self.vertices.borrow_mut();
        out.clear();
        // Height of a vertex: the water depth at the vertex is read first, then the altitude at the vertex;
        // the result is (|w| + w) * 0.5 + alt, in the original's order.
        let ht = |i: u32, j: u32| -> f32 {
            let w = terrain.get_water_depth_at_vertex(i.cast_signed(), j.cast_signed());
            let a = terrain.get_altitude_at_vertex(i.cast_signed(), j.cast_signed());
            (w.abs() + w) * 0.5 + a
        };
        let corners = |v: &mut [VertexV3FC4UB; 5], x: u32, z: u32| {
            v[0].x = (x << 4).to_f32_lossy();
            v[0].z = (z << 4).to_f32_lossy();
            v[0].y = ht(x, z);
            v[1].x = v[0].x + 16.0;
            v[1].z = v[0].z;
            v[1].y = ht(x + 1, z);
            v[2].x = v[1].x;
            v[2].z = v[1].z + 16.0;
            v[2].y = ht(x + 1, z + 1);
            v[3].x = v[0].x;
            v[3].z = v[2].z;
            v[3].y = ht(x, z + 1);
        };
        for x in 0..cx {
            for z in 0..cz {
                let base = dims.cell(x, z);
                let mut v = [VertexV3FC4UB::default(); 5];
                if grid[base..base + 4].iter().all(|&c| c == 0) {
                    // The zone byte is read as signed, and the comparison against 11 is signed.
                    let zone = i32::from(zones[x as usize][z as usize].get());
                    let color_idx = if zone <= 11 {
                        if zone == 0 {
                            continue;
                        }
                        if zone == 11 { 9 } else { 13 }
                    } else if zone == 12 {
                        // No lot or no building: the default color; group 0x1509: the default
                        // color; otherwise do not draw.
                        match lm.get_lot(x.cast_signed(), z.cast_signed(), false).and_then(|l| l.get_building()) {
                            None => 10,
                            Some(b) => {
                                if b.as_occupant().is_occupant_group(0x1509) {
                                    10
                                } else {
                                    continue;
                                }
                            }
                        }
                    } else if zone == 15 {
                        match lm.get_lot(x.cast_signed(), z.cast_signed(), false).and_then(|l| l.get_building()) {
                            None => 13,
                            Some(b) => {
                                let o = b.as_occupant();
                                if o.is_occupant_group(0x1006) {
                                    11
                                } else if o.is_occupant_group(0x1300) {
                                    12
                                } else {
                                    13
                                }
                            }
                        }
                    } else {
                        13
                    };
                    let color = colors[color_idx];
                    if color == 0 {
                        continue;
                    }
                    corners(&mut v, x, z);
                    let c = argb_to_c4ub(color);
                    for vv in v.iter_mut().take(4) {
                        vv.color = c;
                    }
                    for i in [0usize, 2, 1, 0, 3, 2] {
                        out.push(v[i]);
                    }
                } else {
                    corners(&mut v, x, z);
                    v[4].x = v[0].x + 8.0;
                    v[4].z = v[0].z + 8.0;
                    let flipped = terrain.is_triangulation_flipped(x, z);
                    let (a, b) = if flipped { (1, 3) } else { (0, 2) };
                    v[4].y = (v[a].y + v[b].y) * 0.5;
                    for (e, tri) in INDICES.iter().enumerate() {
                        let cv = grid[base + e].cast_unsigned();
                        let (idx, cell_x, cell_z) = dims.unpack(cv);
                        if idx == 0 {
                            continue;
                        }
                        let mut occ: Option<Rc<dyn OccupantInterface>> = None;
                        // Unpacks cell coordinates from a packed value: x from bits 8-15, z from bit 16 upward.
                        let found = om.get_first_occupant_by_standard_city_cell_filter(
                            &mut occ,
                            cell_x.cast_signed(),
                            cell_z.cast_signed(),
                            Some(&filter),
                        );
                        if !found {
                            continue;
                        }
                        let o = occ.expect("GetFirstOccupantByStandardCityCell: true without occupant");
                        let no = o.as_network_occupant().expect("RebuildMap: occupant without cISC4NetworkOccupant");
                        let c = argb_to_c4ub(map_color((idx - 1) as usize));
                        for &vi in tri {
                            v[vi].color = c;
                            out.push(v[vi]);
                            let last = out.last_mut().unwrap();
                            let alt = no.get_altitude(last.x, last.z);
                            last.y = if alt > last.y { alt } else { last.y };
                        }
                    }
                }
            }
        }
        drop(out);
    }
}

impl Object for NetworkLayoutView {
    // The base view object only answers the generic unknown interface; this type also answers the 3D view-object interface, since callers draw through it.
    framework::interfaces! { NetworkLayoutView {
        dyn ViewObject3DInterface,
        dyn Object,
    } }
}

impl ViewObject3DInterface for NetworkLayoutView {
    /// Forwards to [`Self::update_with`], passing the draw context through its [`LayoutDrawContext`] view of the shared reference.
    fn update(&self, draw_context_ref: &DrawContext) -> bool {
        let mut d: &::av_scene3d::draw_context::DrawContext = draw_context_ref;
        self.update_with(&mut d)
    }
    fn pick(&self, _a0: &Vector3, _a1: &Vector3, _a2: Option<&DrawContext>, _a3: Option<&mut [f32; 3]>) -> bool {
        // Picking is not supported: the arguments are ignored and nothing is hit.
        false
    }
}

/// Smooths a transport route in two passes. Each pass keeps the first point, emits one point per window of 4 points (stepping by 2), keeps the last point, then swaps the buffers.
/// The float constants are used in the order 3.0, 0.5, 6.0 to keep results exact.
pub fn smooth_route(points: &mut Vec<Vector3>) {
    let mut out: Vec<Vector3> = Vec::new();
    for _ in 0..2 {
        out.clear();
        out.push(points[0]);
        let n = points.len();
        let mut k = 3;
        while k < n {
            let (p0, p1, p2, p3) = (points[k - 3], points[k - 2], points[k - 1], points[k]);
            let cubic_x = (p3.x - p0.x) - (p2.x - p1.x) * 3.0;
            let cubic_y = (p3.y - p0.y) - (p2.y - p1.y) * 3.0;
            let cubic_z = (p3.z - p0.z) - (p2.z - p1.z) * 3.0;
            let quad_x = (p2.x + p0.x) * 3.0 - p1.x * 6.0;
            let quad_y = (p0.y + p2.y) * 3.0 - p1.y * 6.0;
            let quad_z = (p0.z + p2.z) * 3.0 - p1.z * 6.0;
            let mid_x = cubic_x * 0.5 + quad_x;
            let mid_y = cubic_y * 0.5 + quad_y;
            let mid_z = cubic_z * 0.5 + quad_z;
            let tan_x = (p1.x - p0.x) * 3.0 + mid_x * 0.5;
            let tan_y = (p1.y - p0.y) * 3.0 + mid_y * 0.5;
            let tan_z = (p1.z - p0.z) * 3.0 + mid_z * 0.5;
            out.push(Vector3 { x: tan_x * 0.5 + p0.x, y: tan_y * 0.5 + p0.y, z: tan_z * 0.5 + p0.z });
            k += 2;
        }
        out.push(points[n - 1]);
        std::mem::swap(points, &mut out);
    }
}

/// The path-drawing calls used when building ferry routes: set thickness, start a new path, set the path texture, and add a vertex.
/// The real path view implements them; the test implementation records them in a log.
pub trait FerryPathSink {
    fn set_thickness(&mut self, t: f32);
    fn new_path(&mut self, color: u32, width: f32, flags: u32);
    fn set_path_texture(&mut self, id: u32, scale: f32);
    fn add_path_vertex(&mut self, v: &Vector3);
}

impl FerryPathSink for PathView {
    fn set_thickness(&mut self, t: f32) {
        PathView::set_thickness(self, t);
    }
    fn new_path(&mut self, color: u32, width: f32, flags: u32) {
        PathView::new_path(self, color, width, flags);
    }
    fn set_path_texture(&mut self, id: u32, scale: f32) {
        PathView::set_path_texture(self, id, scale);
    }
    fn add_path_vertex(&mut self, v: &Vector3) {
        PathView::add_path_vertex(self, v);
    }
}

/// For each ferry route: sets thickness to 18.0, starts a new path with id 0xffffffff, width 2.0 and flag 0, and sets the path texture to 0xabe9eb36 with value 0.25.
/// Each compressed route point has its cell shifted left by 4. Its height is the larger of the interpolated water level plus 256 and the terrain altitude.
/// The route is smoothed twice, then one vertex is added per point.
pub fn add_ferry_routes(sink: &mut dyn FerryPathSink, routes: &[Vec<u8>], terrain: &dyn TerrainInterface) {
    let mut points: Vec<Vector3> = Vec::new();
    for route in routes {
        sink.set_thickness(18.0);
        sink.new_path(0xffff_ffff, 2.0, 0);
        sink.set_path_texture(0xabe9eb36, 0.25);
        let mut reader = CompressedRouteReader::default();
        reader.set_data(route);
        points.clear();
        let mut ud = UncompressedData::default();
        while reader.get_next(&mut ud) {
            let x = ((i32::from(ud.x)) << 4).to_f32_lossy();
            let z = ((i32::from(ud.z)) << 4).to_f32_lossy();
            let a = terrain.get_altitude(x, z);
            let w = terrain.get_lerped_water_level(x, z);
            points.push(Vector3 { x, y: if w > a { w } else { a }, z });
        }
        // Note: unlike the original game, an empty route is handled here and does not read outside
        // the vector.
        smooth_route(&mut points);
        for pt in &points {
            sink.add_path_vertex(pt);
        }
    }
}

/// Holds the custom-view interface, a reference count, and shared references to the map view and the routes view.
/// Dropping releases the routes view first, then the map view, which the `Rc` drops handle.
pub struct NetworkLayoutCustomView {
    /// Kept as a real count because it is observable: a test harness reads it back through add-ref and release calls.
    pub ref_count: Cell<u32>,
    pub layout: RefCell<Option<Rc<NetworkLayoutView>>>,
    pub path: RefCell<Option<Rc<PathViewObject>>>,
}

impl NetworkLayoutCustomView {
    pub fn new() -> Rc<Self> {
        let rc = Rc::new(Self { ref_count: Cell::new(0), layout: RefCell::new(None), path: RefCell::new(None) });
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn CustomView>));
        rc
    }
}

impl Object for NetworkLayoutCustomView {
    // Lists the interfaces this custom view answers to.
    framework::interfaces! { NetworkLayoutCustomView {
        dyn Object,
        dyn CustomView,
    } }
}

impl CustomView for NetworkLayoutCustomView {
    /// Initialises the custom view; returns whether it succeeded.
    fn init_custom_view(&self) -> bool {
        let renderer = sl_renderer();
        if self.layout.borrow().is_none() {
            let lv = NetworkLayoutView::new();
            *self.layout.borrow_mut() = Some(lv.clone());
            lv.init();
            lv.rebuild_map();
            let r = renderer.as_ref().expect("SL::spRenderer");
            r.add_view_object(Some(&(lv as Rc<dyn ViewObject3DInterface>)), 5, 1000);
        }
        if self.path.borrow().is_some() {
            return true;
        }
        let terrain = ctx().terrain();
        let traffic = ctx().traffic_sim();
        let pv = PathViewObject::new();
        *self.path.borrow_mut() = Some(pv.clone());
        pv.view.borrow_mut().init();
        let mut routes: Vec<Vec<u8>> = Vec::new();
        traffic.get_all_ferry_routes(&mut routes);
        add_ferry_routes(&mut *pv.view.borrow_mut(), &routes, &*terrain);
        let r = renderer.as_ref().expect("SL::spRenderer");
        r.add_view_object(Some(&path_view_object(&pv)), 5, 1000);
        true
    }

    /// Shuts down the custom view; returns whether it succeeded.
    fn shutdown_custom_view(&self) -> bool {
        let renderer = sl_renderer();
        let path = self.path.borrow().clone();
        if let Some(pv) = path {
            let r = renderer.as_ref().expect("SL::spRenderer");
            r.remove_view_object(Some(&path_view_object(&pv)));
            pv.view.borrow_mut().shutdown();
            *self.path.borrow_mut() = None;
        }
        let layout = self.layout.borrow().clone();
        let Some(lv) = layout else { return true };
        let r = renderer.as_ref().expect("SL::spRenderer");
        r.remove_view_object(Some(&(lv.clone() as Rc<dyn ViewObject3DInterface>)));
        if lv.initialized.get() {
            lv.initialized.set(false);
        }
        *self.layout.borrow_mut() = None;
        true
    }

    /// Intentionally empty: there is nothing to refresh.
    fn refresh_custom_view(&self) {}
}

/// Geometry of the flat per-edge grid `rebuild_map` fills: four edge slots per cell, cells laid out x-major.
///
/// Vanilla cities (up to 256 cells a side) keep the classic 256-wide stride and the classic packed value
/// (`map index + 1 | x << 8 | z << 16`); larger cities widen both so no cell wraps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LayoutGridDims {
    /// Slots between two consecutive x columns, in cells.
    stride: u32,
    /// Number of x columns allocated.
    columns: u32,
    /// Whether packed values use the wide 12-bit x / 12-bit z layout.
    wide: bool,
}

impl LayoutGridDims {
    pub(crate) fn new(cells_x: u32, cells_z: u32) -> Self {
        Self { stride: cells_z.max(256), columns: cells_x.max(256), wide: cells_x > 256 || cells_z > 256 }
    }

    /// Total number of `i32` slots.
    pub(crate) fn len(&self) -> usize {
        self.columns as usize * self.stride as usize * 4
    }

    /// Index of the first edge slot of cell `(x, z)`.
    pub(crate) fn cell(&self, x: u32, z: u32) -> usize {
        (x as usize * self.stride as usize + z as usize) * 4
    }

    /// Distance in slots between a cell and its neighbour at `x - 1`.
    pub(crate) fn west_step(&self) -> usize {
        self.stride as usize * 4
    }

    /// Packs the map index and the owning cell into one slot value (`map index + 1` in the low byte).
    pub(crate) fn pack(&self, map_index: u32, x: u32, z: u32) -> i32 {
        if self.wide {
            map_index.wrapping_add(1).wrapping_add(x << 8).wrapping_add(z << 20).cast_signed()
        } else {
            map_index.wrapping_add((z << 16).wrapping_add(x << 8)).wrapping_add(1).cast_signed()
        }
    }

    /// Inverse of [`Self::pack`]: `(map index + 1, x, z)`.
    pub(crate) fn unpack(&self, value: u32) -> (u32, u32, u32) {
        if self.wide {
            (value & 0xff, (value >> 8) & 0xfff, value >> 20)
        } else {
            (value & 0xff, (value >> 8) & 0xff, value >> 16)
        }
    }
}

#[cfg(test)]
mod tests_giant_grid;

#[cfg(test)]
mod tests_draw_path;

#[cfg(test)]
mod tests_extra_networks_rule {
    use super::*;

    /// Behaviour: with the original rules the map draws no extra network; the published
    /// `transport_map_extra_networks` rule adds its networks. A hidden colour, or a network the map draws already,
    /// adds nothing.
    /// Why: the rule's default (none) is the original game's map.
    #[test]
    fn the_extra_networks_rule_adds_networks() {
        use framework::extension::rules::RuleSet;
        let visible = 0xff12_3456;
        {
            let _lock = crate::extension_hooks::test_lock::hold();
            assert_eq!(extra_map_networks(), 0);
        }
        let _lock = crate::extension_hooks::test_lock::publish(RuleSet {
            transport_map_extra_networks: (1 << DIRT_ROAD_NETWORK_TYPE) | (1 << 0) | (1 << 7),
            ..RuleSet::default()
        });
        let extra = extra_map_networks();
        assert_eq!(extra, (1 << DIRT_ROAD_NETWORK_TYPE) | 1 | (1 << 7));
        assert_eq!(
            extra_map_types(extra, visible),
            [(DIRT_ROAD_MAP_INDEX, 7), (DIRT_ROAD_MAP_INDEX, DIRT_ROAD_NETWORK_TYPE)],
            "Road (0) is on the map already"
        );
        assert!(extra_map_types(extra, 0x00ff_ffff).is_empty(), "a hidden colour draws nothing");
    }

    /// The colour table with the Road and the Highway colours given (the other entries are not read).
    fn table(road: u32, highway: u32) -> [u32; 14] {
        let mut t = K_DEFAULT_COLORS;
        t[COLOR_INDEX_ROAD] = road;
        t[COLOR_INDEX_HIGHWAY] = highway;
        t
    }

    /// Behaviour: the Dirt Road is drawn in the exemplar's own colour; without one in the Highway colour; when the
    /// Highway is hidden (alpha 0) in the Road colour; when both are hidden not at all.
    /// Why: nam-dll `DirtRoadRegionalTransportMap.cpp` `GetDirtRoadColor`, for `NetworkLayoutView::RebuildMap`, which
    /// draws a colour only when its alpha is not 0.
    #[test]
    fn dirt_road_colour_falls_back_to_highway_then_road() {
        let (road, highway) = (0xff11_2233, 0x8044_5566);
        assert_eq!(dirt_road_map_color(Some(0xff00_ff00), &table(road, highway)), 0xff00_ff00);
        assert_eq!(dirt_road_map_color(None, &table(road, highway)), highway);
        assert_eq!(dirt_road_map_color(None, &table(road, 0x0044_5566)), road);
        assert_eq!(dirt_road_map_color(None, &table(0x0011_2233, 0x0044_5566)), 0);
    }

    /// Behaviour: the Dirt Road's map index follows the nine of the original, past the five zone and lot colours,
    /// and maps to network type 11, which the map's network mask already holds.
    /// Why: `NetworkLayoutView::RebuildMap` walks 9 map indices; nam-dll lengthens the walk to 15 with the Dirt
    /// Road at 14 and a colour slot after the 14 of the table.
    #[test]
    fn dirt_road_follows_the_original_nine_map_indices() {
        assert_eq!(MAP_INDEX_TO_NETWORK_TYPE.len(), 9);
        assert_eq!(DIRT_ROAD_MAP_INDEX, 14);
        assert_ne!(K_FLAG_FOR_NETWORK_TYPE[DIRT_ROAD_NETWORK_TYPE as usize] & 0x1f4f, 0);
    }
}
