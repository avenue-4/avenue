use ::av_lib::load_save_help::{LoadError, read_bounded_count, read_u32_checked};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_scene3d::packed_render_state::PackedRenderStateBits;
use av_iface::TextureBindingRef;
use framework::libcxx::UnorderedMap;

/// Highlight colour: red is 1.0, and green and blue are exact f32 bit patterns.
pub const CLR_HIGHLIGHT: [f32; 3] = [1.0, f32::from_bits(0x3f70_a3d7), f32::from_bits(0x3f0c_cccd)];
/// Block size of the fixed-size allocator used for network occupants.
pub const NETWORK_OCCUPANT_ALLOCATOR_SIZE: u32 = 0x1d0;

thread_local! {
    /// Shared packed render state, zeroed at startup.
    pub static PACKED_RENDER_STATE: Cell<PackedRenderStateBits> = Cell::new(PackedRenderStateBits::default());
    /// Shared no-blend packed render state, zeroed at startup.
    pub static PACKED_RENDER_STATE_NO_BLEND: Cell<PackedRenderStateBits> = Cell::new(PackedRenderStateBits::default());
    /// Shared highlight packed render state, zeroed at startup.
    pub static PACKED_RENDER_STATE_HIGHLIGHT: Cell<PackedRenderStateBits> = Cell::new(PackedRenderStateBits::default());
    /// Cache from texture resource id to its texture binding, starting empty with a max load factor of 1.0.
    /// An entry holds no binding when the factory found none; the lookup inserts the entry before fetching.
    /// Dropped at shutdown.
    pub static TEX_RES_ID_TO_INFO_MAP: RefCell<UnorderedMap<u32, Option<Rc<TextureBindingRef>>>> = RefCell::new(UnorderedMap::new());
}

/// Initialises the module statics: the header constants, the three packed render states zeroed, the texture map and piece set created, and the highlight colour and allocator block size set.
/// Each collection has a destructor that runs at exit.
pub fn global_init() {
    PACKED_RENDER_STATE.with(|s| s.set(PackedRenderStateBits::default()));
    PACKED_RENDER_STATE_NO_BLEND.with(|s| s.set(PackedRenderStateBits::default()));
    PACKED_RENDER_STATE_HIGHLIGHT.with(|s| s.set(PackedRenderStateBits::default()));
    TEX_RES_ID_TO_INFO_MAP.with(|_| ());
    THREAD_STATE.with(|_| ());
}

// ---------------------------------------------------------------------------------------------
// NetworkOccupant (R7-O0-21a). Layout (tools/sc4skel.py NetworkOccupant): the primary
// subobject (a network occupant interface) comes first, followed by the occupant subobject
// (`occupant`), the property holder subobject (`props`), the model instance subobject
// (`model_instance`), the transform, four vertices, a piece id, an under texture, a rotation and
// flip value, a variation, the edge connection store, a list of add-on parts, a bounding box,
// network flags, a path info pointer, path connections (one entry per path type), a path id
// override, and the cost of demolition.
//
// Unlike the original game, the occupant, property holder and model instance bases are not ported
// as structs here. Their subobjects are reached through `occupant`, `props` and `model_instance`,
// which are set by whoever builds the object. Virtual calls on `this` go through
// `NetworkOccupantVirtuals`: the methods that make them take the most derived object as `this`
// (there is no stored back-pointer; the base's own bodies are the defaults, [`BaseVirtuals`] for a
// plain network occupant).

use std::rc::Weak;

use crate::thread_state::THREAD_STATE;
use av_iface::*;
use framework::cast::*;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};

/// Per-vertex texture U coordinates for a quad: 0, 0, 1, 1.
pub const K_TEXTURE_U: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
/// Per-vertex texture V coordinates for a quad: 0, 1, 1, 0.
pub const K_TEXTURE_V: [f32; 4] = [0.0, 1.0, 1.0, 0.0];
/// Bit flag for each network type: `1 << type` for the 13 types.
pub const K_FLAG_FOR_NETWORK_TYPE: [u32; 13] = [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048, 4096];
/// Property ids of the occupant's own properties (immediates in the bodies below).
pub const PROP_CONNECTION_NODE_EDGE_TYPES: u32 = 0x4835c6a7;
pub const PROP_PASSAGE_CEILING: u32 = 0x4835c6a8;
pub const PROP_CONNECTION_PATH_ID_OVERRIDE: u32 = 0x4835c6a9;
pub const PROP_ONE_WAY_DIRECTIONS: u32 = 0x4835c6aa;
pub const PROP_COMPLEX_PIECE_ORIGIN: u32 = 0x4835c6ab;
pub const PROP_RETROFIT: u32 = 0x4835c6ac;
/// Property id that is always reported as present, answered without asking the property holder.
pub const PROP_ALWAYS_PRESENT: u32 = 0x88696402;
/// Occupant message posted by SetVariation/SetUnderTexture/SetTranslucency.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_OCCUPANT_CHANGED: u32 = (-1712385723i32) as u32;
/// Message id posted when the lit state is set.
pub const MSG_LIT_CHANGED: u32 = <av_iface::msg::OccupantLitChanged as av_iface::msg::MessageId>::ID;
/// Data 3 of the SetVariation/SetUnderTexture message (the occupant type, `-948781160`).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const NETWORK_OCCUPANT_TYPE: u32 = (-948781160i32) as u32;
/// Fallback sort value used when no part is found.
pub const SORT_VALUE_NO_PART: u32 = 0xa821ef94;
/// `0.003921569f` of `SetTranslucency` (1/255).
const ONE_OVER_255: f32 = 0.003921569;

thread_local! {
    /// Current zoom level shared by all network occupants.
    pub static CUR_ZOOM: Cell<i32> = const { Cell::new(0) };
    /// Whether the module has been initialised.
    pub static INITED: Cell<bool> = const { Cell::new(false) };
    /// Texture binding factory, held as a reference-counted pointer and released by dropping it.
    pub static TEXTURE_BINDING_FACTORY: RefCell<Option<Rc<dyn TextureBindingFactoryInterface>>> = const { RefCell::new(None) };
    /// Resource manager, held as a reference-counted pointer and released by dropping it.
    pub static RES_MAN: RefCell<Option<Rc<dyn persist::iface::PersistResourceManagerInterface>>> = const { RefCell::new(None) };
}

/// Largest add-on part count a save may announce.
const MAX_SAVED_ADD_ON_PARTS: u32 = 1 << 16;

/// One of the four quad vertices: position, colour bytes (the last one is the alpha
/// `SetTranslucency` writes) and texture coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct NetworkVertex {
    pub pos: [f32; 3],
    pub color: [u8; 4],
    pub uv: [f32; 2],
}

/// Add-on part record: a texture id followed by three vertices, 76 bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AddOnPart {
    pub texture_id: u32,
    pub verts: [NetworkVertex; 3],
}

/// The ModelInstanceBasic draw attributes `GetDrawAttributes` returns by value (20 B).
pub type DrawAttributes = [u32; 5];

/// Virtual slots of NetworkOccupant that its own bodies call through the vtable. A derived
/// class overrides what it overrides in the original; the defaults are the base's bodies.
pub trait NetworkOccupantVirtuals {
    fn has_network_flag(&self, b: &NetworkOccupant, f: u32) -> bool {
        b.has_network_flag(f)
    }
    fn has_any_network_flag(&self, b: &NetworkOccupant, f: u32) -> bool {
        b.has_any_network_flag(f)
    }
    fn set_network_flag(&self, b: &NetworkOccupant, f: u32) {
        b.set_network_flag(self, f);
    }
    fn clear_network_flag(&self, b: &NetworkOccupant, f: u32) {
        b.clear_network_flag(self, f);
    }
    fn get_network_flag(&self, b: &NetworkOccupant) -> u32 {
        b.get_network_flag()
    }
    fn is_of_type(&self, b: &NetworkOccupant, t: u32) -> bool {
        b.is_of_type(self, t)
    }
    fn get_edge_types_flag(&self, b: &NetworkOccupant, t: u32) -> u32 {
        b.get_edge_types_flag(t)
    }
    fn mark_lighting_update_needed(&self, b: &NetworkOccupant) {
        b.mark_lighting_update_needed(self);
    }
    fn as_occupant(&self, b: &NetworkOccupant) -> Option<Rc<dyn OccupantInterface>> {
        b.as_occupant()
    }
    fn get_path_info(&self, b: &NetworkOccupant) -> Option<Rc<dyn PathInfoInterface>> {
        b.get_path_info(self)
    }
    fn release_path_info(&self, b: &NetworkOccupant) {
        b.release_path_info();
    }
    fn set_translucency(&self, b: &NetworkOccupant, on: bool, alpha: u8) {
        b.set_translucency(on, alpha);
    }
    fn can_be_lit(&self, b: &NetworkOccupant) -> bool {
        b.can_be_lit()
    }
    fn get_complex_piece_origin(&self, b: &NetworkOccupant, x: &mut i32, z: &mut i32) -> bool {
        b.get_complex_piece_origin(x, z)
    }
    fn init_occupant(&self, b: &NetworkOccupant) -> bool {
        b.init_occupant(self)
    }
    fn get_position_mut(&self, b: &NetworkOccupant, out: &mut [f32; 3]) {
        b.get_position_mut(self, out);
    }
    fn piece_id(&self, b: &NetworkOccupant) -> i32 {
        b.piece_id()
    }
    fn get_position(&self, b: &NetworkOccupant, out: &mut [f32; 3]) {
        b.get_position(out);
    }
    fn get_bounding_box(&self, b: &NetworkOccupant, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        b.get_bounding_box(mn, mx);
    }
    fn compute_bounding_box(&self, b: &NetworkOccupant, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        b.compute_bounding_box(self, mn, mx);
    }
    /// Returns the highlight value from the base occupant; this type does not override it.
    fn get_highlight(&self, b: &NetworkOccupant) -> i32 {
        b.occ().get_highlight()
    }
    fn get_edge_store<'a>(&self, b: &'a NetworkOccupant) -> &'a RefCell<EdgeConnectionStore> {
        b.get_edge_store()
    }
    fn get_one_way_directions(&self, b: &NetworkOccupant) -> i32 {
        b.get_one_way_directions()
    }
    fn draw_one_way_arrow(
        &self,
        b: &NetworkOccupant,
        ctx: &mut dyn NetworkDrawContext,
        highlight: bool,
        rs: &PackedRenderStateBits,
        dirs: u8,
    ) {
        b.draw_one_way_arrow(self, ctx, highlight, rs, dirs);
    }
    fn get_texture(&self, b: &NetworkOccupant, id: u32, fallback: u32) -> Option<Rc<TextureBindingRef>> {
        b.get_texture(id, fallback)
    }
    /// ChangeZoomLevel(the draw context): the base reads the context's zoom.
    fn change_zoom_level(&self, _b: &NetworkOccupant, ctx: &mut dyn NetworkDrawContext) {
        change_zoom_level(ctx.zoom());
    }
    /// `this` as the network occupant interface (the primary subobject), the argument `GetPathInfo`
    /// passes to the path info. The base struct has no COM identity of its own: the derived class
    /// answers with its `Rc`.
    fn as_network_occupant(&self, _b: &NetworkOccupant) -> Option<Rc<dyn NetworkOccupantInterface>> {
        None
    }
    fn check_for_retrofit(&self, b: &NetworkOccupant) -> bool {
        b.check_for_retrofit()
    }
    fn set_retrofit_flag(&self, b: &NetworkOccupant, on: bool) {
        b.set_retrofit_flag(on);
    }
    fn set_complex_piece_origin(&self, b: &NetworkOccupant, x: i32, z: i32) {
        b.set_complex_piece_origin(x, z);
    }
    /// Reports whether the base occupant is initialised; this type does not override it.
    fn is_initialized(&self, b: &NetworkOccupant) -> bool {
        b.occ().is_initialized()
    }
    /// Runs the base occupant's initialisation, using the occupant interface as the receiver (the concrete base stored in `occupant_base`).
    fn occupant_base_init(&self, b: &NetworkOccupant) -> bool {
        b.occupant_base().init(&*b.occ())
    }
    /// Writes the base occupant state to the stream without virtual dispatch.
    fn occupant_base_write(&self, b: &NetworkOccupant, s: &dyn OStream) -> bool {
        b.occupant_base().write(&*b.occ(), s)
    }
    /// Reads the base occupant state from the stream without virtual dispatch.
    fn occupant_base_read(&self, b: &NetworkOccupant, s: &dyn IStream) -> bool {
        b.occupant_base().read(s)
    }
    /// Updates lighting from the lighting manager. The base dereferences the manager (a null one
    /// crashes the original).
    fn update_lighting(&self, b: &NetworkOccupant, lm: Option<Rc<dyn LightingManagerInterface>>) {
        b.update_lighting(self, &*lm.expect("cISC4LightingManager (SC4DrawContext+0x68)"));
    }
}

/// The `DrawContext` members Draw uses. The context implements this; each method is the
/// `DrawContext` function at the address in its doc.
pub trait NetworkDrawContext {
    /// The zoom (compared with sCurZoom).
    fn zoom(&self) -> i32;
    /// The lighting manager.
    fn lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>>;
    /// Applies the given packed render state to the draw context.
    fn set_render_state(&mut self, rs: &PackedRenderStateBits);
    /// Resets the model-view transform.
    fn reset_model_view_transform(&mut self);
    /// Resets the shading state.
    fn reset_shade(&mut self);
    /// Sets the self-lit shade to the given colour.
    fn set_self_lit_shade(&mut self, c: &[f32; 3]);
    /// Sets the S and T texture wrap modes for the given stage.
    fn set_tex_wrap_modes(&mut self, s: u32, t: u32, stage: i32);
    /// Sets minification and magnification filtering for the given stage.
    fn set_tex_filtering(&mut self, min: u32, mag: u32, stage: i32);
    /// Sets the vertex buffer format and vertex data; the buffer is kept for the indexed draws that follow.
    fn set_vertex_buffer(&mut self, format: u32, count: u32, verts: &[NetworkVertex]);
    /// Binds a texture to the given stage.
    fn set_texture(&mut self, tex: u32, stage: i32);
    /// Draws indexed primitives using the given index list.
    fn draw_prims_indexed(&mut self, prim: u32, count: i32, idx: &[u16]);
    /// Draws primitives directly from the vertex data, without indices.
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[NetworkVertex]);
}

/// The two TerrainInterface slots Draw reads through `SL::spTerrain` (the global is reloaded before
/// each call, as `SlTerrain` does).
pub trait DrawWaterQuery {
    fn water_surface_display_state(&self) -> bool;
    fn water_level(&self, x: f32, z: f32) -> f32;
}

/// `SL::spTerrain` (a null one crashes the original); a neighbouring tile's terrain while its occupants are placed.
pub struct SlTerrain;
impl SlTerrain {
    fn terrain() -> Rc<dyn av_iface::TerrainInterface> {
        ::av_lib::placement_scene::terrain().expect("SL::spTerrain (a null one crashes the original)")
    }
}
impl DrawWaterQuery for SlTerrain {
    fn water_surface_display_state(&self) -> bool {
        Self::terrain().get_water_surface_display_state()
    }
    fn water_level(&self, x: f32, z: f32) -> f32 {
        Self::terrain().get_water_level_xz(x, z)
    }
}

/// Indices that split a quad into two triangles.
pub const TRIANGLE_INDICES: [u16; 6] = [0, 1, 2, 0, 2, 3];
/// Alternate two-triangle split of a quad, used when the quad is flipped.
pub const FLIPPED_TRIANGLE_INDICES: [u16; 6] = [0, 1, 3, 3, 1, 2];
/// `GetTexture`'s resource key: `movabsq $0x1abe787d7ab50e44` = type 0x7ab50e44, group 0x1abe787d.
pub const NETWORK_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const NETWORK_TEXTURE_GROUP: u32 = 0x1abe_787d;

/// Draw uses the blended render state for these edge configurations (the OR of the edge store), and the no-blend state for all others.
/// Compared as signed values.
fn edge_config_blends(f: i32) -> bool {
    matches!(
        f,
        1 | 3
            | 0x100
            | 0x300
            | 0x301
            | 0x1_0000
            | 0x3_0000
            | 0x3_0100
            | 0x100_0000
            | 0x100_0003
            | 0x300_0000
            | 0x301_0000
    )
}

/// `**binding`: the first driver texture of a TextureBindingRef (av_scene3d's).
fn binding_texture(b: &TextureBindingRef) -> u32 {
    b.texture(0)
}

/// `GetTexture`'s key: `id + sCurZoom` when the low nibble of `id` is 0 (`testb $0xf; cmovel`).
fn zoomed_texture_id(id: u32) -> u32 {
    let z = if id.trailing_zeros() >= 4 { CUR_ZOOM.with(std::cell::Cell::get).cast_unsigned() } else { 0 };
    z.wrapping_add(id)
}

/// The cached binding of `key` (null when the node holds none or there is no node).
fn cached_texture(key: u32) -> Option<Rc<TextureBindingRef>> {
    TEX_RES_ID_TO_INFO_MAP.with(|m| m.borrow().get(&key).cloned().flatten())
}

/// `GetTexture`'s miss path: `sTexResIdToInfoMap[key]` (operator[] inserts a null binding), then
/// `spTextureBindingFactory->GetBinding(` with a resource key made from 0x7ab50e44, 0x1abe787d and
/// `key`, `&node->second)`; returns the factory's bool. A null factory crashes the original.
fn load_texture(key: u32) -> bool {
    TEX_RES_ID_TO_INFO_MAP.with(|m| {
        m.borrow_mut().get_or_insert_with(key, || None);
    });
    let factory =
        TEXTURE_BINDING_FACTORY.with(|f| f.borrow().clone()).expect("cSC4NetworkOccupant::spTextureBindingFactory");
    let rk = PersistResourceKey { type_id: NETWORK_TEXTURE_TYPE, group_id: NETWORK_TEXTURE_GROUP, instance_id: key };
    let out: Option<Rc<TextureBindingRef>> = factory.get_binding_by_key(&rk);
    let ok = out.is_some();
    TEX_RES_ID_TO_INFO_MAP.with(|m| {
        if let Some(v) = m.borrow_mut().get_mut(&key) {
            *v = out;
        }
    });
    ok
}

/// The plain NetworkOccupant vtable (the hooks of an object no class derives from).
pub struct BaseVirtuals;
impl NetworkOccupantVirtuals for BaseVirtuals {}

/// Plain-data part of a network occupant: the under texture, the variation and the demolition cost. It holds no handles, so it is `Send + Sync`.
/// The other members stay separate public fields because the sibling occupant modules read them through `network()`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkOccupantState {
    /// The texture drawn under the piece.
    pub under_texture: u32,
    /// The variation index (the high bits of the texture key).
    pub variation: u8,
    /// The cost of demolishing the piece.
    pub cost_of_demolition: i64,
}

/// NetworkOccupant.
#[derive(Default)]
pub struct NetworkOccupant {
    /// The occupant subobject.
    pub occupant: RefCell<Option<Weak<dyn OccupantInterface>>>,
    /// The property holder subobject.
    pub props: RefCell<Option<Rc<dyn PropertyHolderInterface>>>,
    /// The model instance subobject.
    pub model_instance: RefCell<Option<Weak<dyn ModelInstanceInterface>>>,
    /// The concrete `Occupant` base of the `occupant` subobject (from av_lib), for the
    /// non-virtual calls
    /// Init/Write/Read make to it (installed by whoever builds the object, with `occupant`).
    pub occupant_base: RefCell<Option<Rc<::av_lib::occupant::Occupant>>>,
    pub transform: RefCell<Transform>,
    pub vertices: RefCell<[NetworkVertex; 4]>,
    pub piece_id: Cell<i32>,
    pub rotation_and_flip: Cell<u8>,
    pub edge_store: RefCell<EdgeConnectionStore>,
    pub add_on_parts: RefCell<Vec<AddOnPart>>,
    /// The minimum (x, y, z) and maximum (x, y, z) corners of the bounding box.
    pub bbox: Cell<[f32; 6]>,
    pub network_flag: Cell<u32>,
    pub path_info: RefCell<Option<Rc<dyn PathInfoInterface>>>,
    /// One byte per (path type, side): `[type * 4 + side]`.
    pub path_connections: Cell<[u8; 32]>,
    pub path_id_override: Cell<u32>,
    /// X offset that `GetPathInfo` passes to `OffsetAndScissor` (zeroed by the constructor).
    pub path_offset_x: Cell<f32>,
    /// Z offset that `GetPathInfo` passes to `OffsetAndScissor` (zeroed by the constructor).
    pub path_offset_z: Cell<f32>,
    /// The plain-data part (see [`NetworkOccupantState`]).
    pub st: RefCell<NetworkOccupantState>,
}

/// The path info and add-on parts are released explicitly first, then the edge store and subobject handles are freed with the other fields; their free order is not observable.
impl Drop for NetworkOccupant {
    fn drop(&mut self) {
        let p = self.path_info.get_mut().take();
        drop(p);
        self.add_on_parts.get_mut().clear();
    }
}

/// The 13 piece ids that initialisation adds to the avenue intersection set.
pub const K_AVENUE_INTERSECTIONS: [u32; 13] = [
    0x0400_3500,
    0x0400_3600,
    0x0400_5200,
    0x0400_5300,
    0x0400_5400,
    0x0400_6900,
    0x0400_7100,
    0x0400_7400,
    0x0400_7500,
    0x0400_8500,
    0x0400_9000,
    0x0400_9300,
    0x0400_9400,
];

/// `K_ARROW_ORIENTATION`: for each set-edge mask (the fold of the one-way edge configuration), gives the texture rotation for a positive and for a negative sum of the one-way directions. 0xff marks masks rejected by the early test.
pub const K_ARROW_ORIENTATION: [[u8; 2]; 16] = [
    [0xff, 0xff],
    [0xff, 0xff],
    [0xff, 0xff],
    [0x83, 0x02],
    [0xff, 0xff],
    [0x01, 0x03],
    [0x03, 0x82],
    [0xff, 0xff],
    [0xff, 0xff],
    [0x01, 0x80],
    [0x02, 0x00],
    [0xff, 0xff],
    [0x81, 0x00],
    [0xff, 0xff],
    [0xff, 0xff],
    [0xff, 0xff],
];

/// `GetPathInfo`'s resource key (`movabsq $0x69668828296678f7`): type 0x296678f7, group 0x69668828;
/// with a path id override the group is 0xa966883f.
pub const PATH_INFO_TYPE: u32 = 0x2966_78f7;
pub const PATH_INFO_GROUP: u32 = 0x6966_8828;
pub const PATH_INFO_OVERRIDE_GROUP: u32 = 0xa966_883f;

/// Reads a persist reference from a stream that exposes the segment-stream input interface. A stream without that interface yields None. The queried interface is released at the end.
pub fn read_persist_ref_stream(is: &dyn IStream, iid: u32) -> Option<framework::DynObj> {
    let seg = is.as_db_segment_i_stream()?;
    read_persist_ref(&*seg, iid)
}

/// Writes a persist reference to a stream that exposes the segment-stream output interface. Without that interface nothing is written and the result is false.
pub fn write_persist_ref_stream(os: &dyn OStream, res: Option<&Rc<dyn PersistResourceInterface>>) -> bool {
    match os.as_db_segment_o_stream() {
        Some(seg) => write_persist_ref(&*seg, res),
        None => false,
    }
}

/// The shutdown callback that `StaticInit` registers with `SL::spSC4`. It calls `static_shutdown`.
fn static_shutdown_cb(_data: *mut std::ffi::c_void) -> bool {
    static_shutdown()
}

/// Initializes the shared static state once. The resource manager is taken from the shared service locator (with a reference added), and the texture binding factory is obtained from the system services (with a reference held). Also registers the shutdown callback with the system, builds the three packed render states, and builds `sAvenueIntersectionPieceIds` from the avenue intersection table. Always returns true.
/// The factory comes from the shared texture-binding-factory slot, which holds the same service. A missing factory or app panics here.
pub fn static_init() -> bool {
    if INITED.with(std::cell::Cell::get) {
        return true;
    }
    INITED.with(|c| c.set(true));
    RES_MAN.with(|r| *r.borrow_mut() = ctx().try_rm());
    let f = ctx().texture_binding_factory();
    TEXTURE_BINDING_FACTORY.with(|s| *s.borrow_mut() = Some(f));
    ctx().sc4().register_shutdown_callback_function(Some(static_shutdown_cb), std::ptr::null_mut());
    pack_static_render_states();
    THREAD_STATE.with(|tls| {
        let s = &tls.s_avenue_intersection_piece_ids;
        let mut s = s.borrow_mut();
        s.clear();
        for id in K_AVENUE_INTERSECTIONS {
            s.insert(id);
        }
    });
    true
}

/// The fourteen arguments of `pack_render_state`.
type PackedRenderArgs = (bool, bool, bool, bool, bool, i32, bool, i32, i32, i32, i32, f32, i32, i32);

/// Builds the three packed render states used by static init. The states use the constants 0.1 and -1.0.
pub fn pack_static_render_states() {
    let pack = |key: &'static std::thread::LocalKey<Cell<PackedRenderStateBits>>, args: PackedRenderArgs| {
        key.with(|s| {
            let mut p = s.get();
            let (b0, b1, b2, b3, b4, i5, b6, a7, a8, a9, a10, f, a12, a13) = args;
            p.pack_render_state(b0, b1, b2, b3, b4, i5, b6, a7, a8, a9, a10, f, a12, a13);
            s.set(p);
        });
    };
    pack(&PACKED_RENDER_STATE, (true, true, true, true, true, 1, true, 3, 4, 5, 4, 0.1, 1, -1));
    pack(&PACKED_RENDER_STATE_NO_BLEND, (true, true, true, false, false, 1, true, 3, -1, -1, -1, -1.0, 1, -1));
    pack(&PACKED_RENDER_STATE_HIGHLIGHT, (true, true, true, true, true, 1, true, 2, 1, 1, 4, 0.1, 1, -1));
}

/// Folds an edge configuration whose bytes are each 0..3: bit k of the result is set when byte k is non-zero.
pub fn arrow_edge_mask(cfg: u32) -> u32 {
    (((cfg & 0x0303_0303).wrapping_add(0x0303_0303)) & 0x0404_0404).wrapping_mul(0x0102_0408) >> 26
}

/// `SL::spMS2`.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Posts a message to the message service with `message_post(&msg, false)`.
/// A null message service crashes the original game.
fn post(msg: Rc<StandardMessage>) {
    let msg: MessageRef = msg;
    sl_ms2().expect("SL::spMS2").message_post(&msg, false);
}

/// Creates an empty variant backed by [`::av_lib::property::VariantCom`].
fn new_rz_variant() -> Rc<dyn VariantInterface> {
    ::av_lib::property::VariantCom::new().into_rc()
}
/// Creates a variant holding a `u32`.
fn new_rz_variant_u32(v: u32) -> Rc<dyn VariantInterface> {
    ::av_lib::property::VariantCom::from_uint32(v).into_rc()
}
/// Creates a variant holding a `u8`.
fn new_rz_variant_u8(v: u8) -> Rc<dyn VariantInterface> {
    ::av_lib::property::VariantCom::from_uint8(v).into_rc()
}
/// Creates a variant holding an f32. The variant type has no float constructor, so a fresh empty variant is created and its value set with `SetValFloat32`, which tags it as float (type 10) and stores the value in its low four bytes.
fn new_rz_variant_f32(v: f32) -> Rc<dyn VariantInterface> {
    let var = ::av_lib::property::VariantCom::new();
    var.set_val_float32(v);
    var.into_rc()
}

/// Reads a persist reference from a segment input stream. Reads the type, group and instance as three u32 values. On a stream error returns None without looking anything up. Otherwise fetches the resource with that key from the resource manager. With no resource manager the result is None.
pub fn read_persist_ref(is: &dyn DBSegmentIStreamInterface, iid: u32) -> Option<framework::DynObj> {
    let (mut t, mut g, mut i) = (0u32, 0u32, 0u32);
    is.get_uint32(&mut t);
    is.get_uint32(&mut g);
    is.get_uint32(&mut i);
    if is.get_error() {
        return None;
    }
    let key = PersistResourceKey { type_id: t, group_id: g, instance_id: i };
    ::av_res::exemplar_cache::sp_rm_slots()?.get_resource(&key, iid)
}

/// Writes a persist reference to a segment output stream. If the value is absent or not a persist resource, writes three zeros and returns false. Otherwise writes the type, group and instance, and returns true only if no stream error occurred.
pub fn write_persist_ref(os: &dyn DBSegmentOStreamInterface, res: Option<&Rc<dyn PersistResourceInterface>>) -> bool {
    match res {
        None => {
            os.set_uint32(0);
            os.set_uint32(0);
            os.set_uint32(0);
            false
        }
        Some(r) => {
            os.set_uint32(r.get_type());
            os.set_uint32(r.get_group());
            os.set_uint32(r.get_instance());
            !os.get_error()
        }
    }
}

/// Shuts down the shared static state: releases every cached texture binding, clears the cache, then releases the binding factory and the resource manager. Always returns true.
pub fn static_shutdown() -> bool {
    if !INITED.with(std::cell::Cell::get) {
        return true;
    }
    INITED.with(|c| c.set(false));
    release_texture_cache();
    TEXTURE_BINDING_FACTORY.with(|f| f.borrow_mut().take());
    RES_MAN.with(|f| f.borrow_mut().take());
    true
}

/// The loop `StaticShutdown` and `ChangeZoomLevel` share: Release each binding in the libc++ order,
/// then `clear()`.
fn release_texture_cache() {
    let vals: Vec<Option<Rc<TextureBindingRef>>> = TEX_RES_ID_TO_INFO_MAP.with(|m| {
        let mut m = m.borrow_mut();
        let v = m.iter().map(|(_, b)| b.clone()).collect();
        m.clear();
        v
    });
    for b in vals {
        drop(b);
    }
}

/// Changes the zoom level: stores the zoom from the draw context, then releases and clears the texture cache. The caller passes the context's zoom value.
pub fn change_zoom_level(zoom: i32) {
    CUR_ZOOM.with(|z| z.set(zoom));
    release_texture_cache();
}

/// `a > b` keeping `a` when the compare is false (NaN), as the `ucomiss` + branch of the bodies.
fn min_into(a: &mut f32, v: f32) {
    if *a > v {
        *a = v;
    }
}
fn max_into(a: &mut f32, v: f32) {
    if v > *a {
        *a = v;
    }
}

/// One quad vertex as Write/Read stream it: x, y, z, u, v (float32), then the colour bytes.
fn write_vertex(s: &dyn OStream, v: &NetworkVertex) {
    s.set_float32(v.pos[0]);
    s.set_float32(v.pos[1]);
    s.set_float32(v.pos[2]);
    s.set_float32(v.uv[0]);
    s.set_float32(v.uv[1]);
    for c in v.color {
        s.set_uint8(c);
    }
}
fn read_vertex(s: &dyn IStream, v: &mut NetworkVertex) {
    s.get_float32(&mut v.pos[0]);
    s.get_float32(&mut v.pos[1]);
    s.get_float32(&mut v.pos[2]);
    s.get_float32(&mut v.uv[0]);
    s.get_float32(&mut v.uv[1]);
    for c in &mut v.color {
        s.get_uint8(c);
    }
}

/// Converts the network flags of a version 5 (or older) save to the current layout: bits 0..4 stay, 5/6 move to 18/19, 9..12 move to 23..26, and each remaining old bit adds its new one (with `+`: 0x2000 -> 64, 0x4000 -> 32, 0x8000 -> 0x400000, `0x1_0000` -> `0x1000_0000`, 0x40000 -> 0x20000000, 0x80000 -> 0x40000000, `0x10_0000` -> 128, 0x200000 -> 256, 0x400000 -> `0x1_0000`, 0x800000 -> 0x20000, `0x100_0000` -> `0x10_0000`, 0x4000000 flips bit 31, 0x20000000 -> 0x200000). Without bit 7, bits 25..27 become just 27.
pub fn convert_network_flags_v5(flags: u32) -> u32 {
    let low = flags & 0x1f;
    let shl13 = flags << 13;
    let mapped_lo = (shl13 & 0x40000) | low | (shl13 & 0x80000);
    let shl14 = flags << 14;
    let mapped = (shl14 & 0x80_0000) | mapped_lo | (shl14 & 0x100_0000) | (shl14 & 0x200_0000) | (shl14 & 0x400_0000);
    let hi = (flags >> 8).trunc::<u8>();
    let add = |cond: bool, v: u32, k: u32| if cond { v.wrapping_add(k) } else { v };
    let acc1 = add(hi & 0x20 != 0, mapped, 64);
    let acc2 = add(hi & 0x40 != 0, acc1, 32);
    let acc3 = add((flags.trunc::<i16>()) < 0, acc2, 0x40_0000);
    let acc4 = add(flags & 0x1_0000 != 0, acc3, 0x1000_0000);
    let acc5 = add(flags & 0x4_0000 != 0, acc4, 0x2000_0000);
    let acc6 = add(flags & 0x8_0000 != 0, acc5, 0x4000_0000);
    let acc7 = add(flags & 0x10_0000 != 0, acc6, 128);
    let acc8 = add(flags & 0x20_0000 != 0, acc7, 256);
    let acc9 = add(flags & 0x40_0000 != 0, acc8, 0x1_0000);
    let acc10 = add(flags & 0x80_0000 != 0, acc9, 0x2_0000);
    let acc11 = add(flags & 0x100_0000 != 0, acc10, 0x10_0000);
    let acc12 = if flags & 0x400_0000 != 0 { acc11 ^ 0x8000_0000 } else { acc11 };
    let acc13 = add(flags & 0x2000_0000 != 0, acc12, 0x20_0000);
    let result = (acc13 & 0xf1ff_ffff) | 0x800_0000;
    if (flags.trunc::<i8>()) < 0 { acc13 } else { result }
}

/// Floor of `v` using the 12582912.0 rounding trick: `(v - 0.5) + 12582912.0` rounds to the nearest integer below, and that integer plus one is used when it equals `v` exactly.
fn magic_floor(v: f32) -> i32 {
    let t = (v + -0.5f32) + 12582912.0f32;
    let bits = t.to_bits().cast_signed();
    let lo = bits.wrapping_sub(0x4b40_0000);
    let hi = bits.wrapping_add(0xb4c0_0001u32.cast_signed());
    if hi.to_f32_lossy() == v { hi } else { lo }
}

/// Computes the complex piece origin of a version 6 or older save: the cell of `((v0 + v2) * 0.5 + offset) * 0.0625` on x and on z, computed in f32.
pub fn old_complex_piece_origin(v: &[NetworkVertex; 4], ox: f32, oz: f32) -> (i32, i32) {
    let x = ((v[0].pos[0] + v[2].pos[0]) * 0.5f32 + ox) * 0.0625f32;
    let z = ((v[0].pos[2] + v[2].pos[2]) * 0.5f32 + oz) * 0.0625f32;
    (magic_floor(x), magic_floor(z))
}

/// The 'edges in use' folds used by the active-edge queries.
fn active_edges(v: u32) -> i32 {
    ((((v & 0x0707_0707).wrapping_add(0x0707_0707)) & 0x0808_0808).wrapping_mul(0x0102_0408) >> 27).cast_signed()
}
fn active_edges_no_group(v: u32) -> i32 {
    ((((v & 0x0303_0303).wrapping_add(0x0303_0303)) & 0x0404_0404).wrapping_mul(0x0102_0408) >> 26).cast_signed()
}

impl NetworkOccupant {
    /// Allocation is handled by the `Rc` itself rather than a dedicated block allocator.
    pub fn new_rc() -> Rc<Self> {
        Rc::new(Self::default())
    }

    fn occ(&self) -> Rc<dyn OccupantInterface> {
        self.occupant.borrow().as_ref().and_then(std::rc::Weak::upgrade).expect("cSC4Occupant subobject")
    }
    fn occupant_base(&self) -> Rc<::av_lib::occupant::Occupant> {
        self.occupant_base.borrow().clone().expect("cSC4Occupant base (+0x8)")
    }
    fn holder(&self) -> Rc<dyn PropertyHolderInterface> {
        self.props.borrow().clone().expect("cSCExemplarPropertyHolder subobject")
    }
    fn model(&self) -> Rc<dyn ModelInstanceInterface> {
        self.model_instance
            .borrow()
            .as_ref()
            .and_then(std::rc::Weak::upgrade)
            .expect("cS3DModelInstanceBasic subobject")
    }
    fn bbox_min_max(&self) -> ([f32; 3], [f32; 3]) {
        let b = self.bbox.get();
        ([b[0], b[1], b[2]], [b[3], b[4], b[5]])
    }

    /// Initializes an occupant on a zeroed block from `new_rc`. The transform gets counter 0, the identity rotation, zero translation and scale 1.0. Network flags are set to 0x6000000. Every other member is zeroed: piece id, under texture, rotation and variation, edge store, add-ons, vertices, box, path info and connections, override, the two trailing fields, and cost.
    /// The base occupant subobject (type tag 0xc772bf98) and the model instance are not built here. Whoever installs `occupant` or `model_instance` builds them.
    pub fn construct(&self) {
        {
            let mut t = self.transform.borrow_mut();
            t.generation = 0;
            t.rot.rows = [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)];
            t.trans_scale = [0.0, 0.0, 0.0, 1.0];
        }
        self.edge_store.replace(EdgeConnectionStore::default());
        self.piece_id.set(0);
        self.st.borrow_mut().under_texture = 0;
        self.rotation_and_flip.set(0);
        self.st.borrow_mut().variation = 0;
        self.add_on_parts.borrow_mut().clear();
        self.network_flag.set(0x600_0000);
        self.path_info.replace(None);
        self.path_id_override.set(0);
        self.st.borrow_mut().cost_of_demolition = 0;
        *self.vertices.borrow_mut() = [NetworkVertex::default(); 4];
        self.bbox.set([0.0; 6]);
        self.path_connections.set([0; 32]);
        self.path_offset_x.set(0.0);
        self.path_offset_z.set(0.0);
    }

    /// Shuts down the embedded occupant base.
    pub fn shutdown(&self) -> bool {
        self.occ().shutdown()
    }

    /// Adds a reference via the embedded occupant base.
    pub fn add_ref(&self) -> u32 {
        framework::refcount::add_ref(self.occ().as_ref())
    }

    /// Releases a reference via the embedded occupant base.
    pub fn release(&self) -> u32 {
        framework::refcount::release(self.occ().as_ref())
    }

    /// Sets or clears highlight `h` by delegating to the embedded occupant base.
    pub fn set_highlight(&self, h: i32, on: bool) {
        self.occ().set_highlight(h, on);
    }

    /// Sets up a quad-draw piece. Unless the 0x200000 flag is set, both triangles are enabled (flags 0x2000000 and 0x4000000). The cached path info is then released and flag 0x2000 is cleared. The piece id and rotation/flip are stored, the texture coordinates are set, and all four vertex alphas are set to 255.
    pub fn set_quad_draw(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), piece_id: u32, rotation_and_flip: u8) {
        if !this.has_network_flag(self, 0x20_0000) {
            this.set_network_flag(self, 0x200_0000);
            this.set_network_flag(self, 0x400_0000);
        }
        this.release_path_info(self);
        this.clear_network_flag(self, 0x2000);
        self.piece_id.set(piece_id.cast_signed());
        self.rotation_and_flip.set(rotation_and_flip);
        self.set_texture_coordinates(rotation_and_flip);
        let mut v = self.vertices.borrow_mut();
        for vert in v.iter_mut() {
            vert.color[3] = 0xff;
        }
    }

    /// Returns the path info, using the cached copy if present. Otherwise loads the PathInfoInterface resource from the resource manager, keyed by (0x296678f7, 0x69668828, piece id). With a path id override, the group is 0xa966883f and the instance is the override, mapped through the network manager's `MapPath`. With an override, a path info without elevation is replaced by a clone with elevation use enabled.
    /// The loaded copy is then transformed and cached. With an override it is also offset and scissored to the x and z bounds of vertices 0 and 2, and the position is queried with its result unused. If that offset fails, None is returned. Wrong-way paths are then removed. Finally the path edges are verified, the 32 connection bytes are cleared, and the network connection bitmap is initialized.
    /// The resource manager is the shared one from the static resource slots, and `this` is reached as a network occupant through `NetworkOccupantVirtuals::as_network_occupant`.
    pub fn get_path_info(&self, this: &(impl NetworkOccupantVirtuals + ?Sized)) -> Option<Rc<dyn PathInfoInterface>> {
        if let Some(p) = self.path_info.borrow().clone() {
            return Some(p);
        }
        let piece = this.piece_id(self).cast_unsigned();
        let ov = self.path_id_override.get();
        let mut key = PersistResourceKey { type_id: PATH_INFO_TYPE, group_id: PATH_INFO_GROUP, instance_id: piece };
        let inst = if ov == 0 {
            piece
        } else {
            key.group_id = PATH_INFO_OVERRIDE_GROUP;
            ov
        };
        key.instance_id = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager()").map_path(inst);
        let me = this.as_network_occupant(self);
        let res = ::av_res::exemplar_cache::sp_rm_slots()
            .expect("cSC4NetworkOccupant::spResMan")
            .get_resource(&key, IID_PATH_INFO)
            .and_then(|b| b.role::<dyn PathInfoInterface>());
        if let Some(mut found) = res {
            if ov != 0
                && !found.use_elevation()
                && let Some(c) = found.clone_path_info()
            {
                c.set_use_elevation_flag(true);
                found = c;
            }
            let copy = found.create_transformed_copy(me.as_ref());
            drop(found);
            if let Some(copy) = copy {
                *self.path_info.borrow_mut() = Some(copy.clone());
                if ov != 0 {
                    let v = *self.vertices.borrow();
                    let rect = GridRect { x1: v[0].pos[0], y1: v[0].pos[2], x2: v[2].pos[0], y2: v[2].pos[2] };
                    let mut pos = [0.0f32; 3];
                    this.get_position_mut(self, &mut pos);
                    let cut = copy.offset_and_scissor(self.path_offset_x.get(), 0.0, self.path_offset_z.get(), &rect);
                    *self.path_info.borrow_mut() = cut;
                    drop(copy);
                    if self.path_info.borrow().is_none() {
                        return None;
                    }
                }
                let p = self.path_info.borrow().clone().expect("path info");
                p.remove_wrong_way_paths(me.as_ref());
            }
        }
        let p = self.path_info.borrow().clone()?;
        p.verify_path_edges(me.as_ref());
        self.path_connections.set([0; 32]);
        p.initialize_network_connection_bitmap(me.as_ref());
        Some(p)
    }

    /// Initializes the occupant: runs `StaticInit` while it has not yet run. An occupant that is already initialized re-announces the flags `0x1000_0000` and 0x800000 it has: the bit is cleared and `set_network_flag` sets it back, and the result is true. Otherwise it clears flag 0x2000, sets the model properties to 0x1a, runs the retrofit check (which adds `this` to the network manager's retrofit list), and returns the result of the base occupant init.
    /// The model instance is a separate object here, reached through `SetProperties`.
    pub fn init_occupant(&self, this: &(impl NetworkOccupantVirtuals + ?Sized)) -> bool {
        if !INITED.with(std::cell::Cell::get) {
            static_init();
        }
        if this.is_initialized(self) {
            let f = self.network_flag.get();
            if f & 0x1000_0000 != 0 {
                self.network_flag.set(f & 0xefff_ffff);
                this.set_network_flag(self, 0x1000_0000);
            }
            let f = self.network_flag.get();
            if f & 0x80_0000 != 0 {
                self.network_flag.set(f & 0xff7f_ffff);
                this.set_network_flag(self, 0x80_0000);
            }
            return true;
        }
        this.clear_network_flag(self, 0x2000);
        self.model().set_properties(0x1a);
        if this.check_for_retrofit(self) {
            let me = this.as_network_occupant(self);
            ::av_lib::sl_accessor::network_manager()
                .expect("SL::NetworkManager() (null call in the original)")
                .add_to_retrofit_list(me.as_ref());
        }
        this.occupant_base_init(self)
    }

    /// Writes the occupant in version 8 format, starting with a uint16 version. If the base occupant write succeeds, writes the transform, the four vertices (x, y, z, u, v as f32, then four colour bytes), the piece id (u32), variation (u8), under texture (u32), rotation/flip (u8), the edge store, the add-on count and parts (texture id, three vertices), the box as (min.x, max.x, min.y, max.y, min.z, max.z), the flags, the path id override, the path info as a persist reference, and the demolition cost (i64). Returns whether there is no stream error.
    pub fn write(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), s: &dyn OStream) -> bool {
        s.set_uint16(8);
        if this.occupant_base_write(self, s) {
            ::av_lib::load_save_help::write_s3d_transform(s, &self.transform.borrow());
            for v in self.vertices.borrow().iter() {
                write_vertex(s, v);
            }
            s.set_uint32(self.piece_id.get().cast_unsigned());
            s.set_uint8(self.st.borrow().variation);
            s.set_uint32(self.st.borrow().under_texture);
            s.set_uint8(self.rotation_and_flip.get());
            self.edge_store.borrow().write(s);
            {
                let parts = self.add_on_parts.borrow();
                s.set_uint32(parts.len().trunc::<u32>());
                for p in parts.iter() {
                    s.set_uint32(p.texture_id);
                    for v in &p.verts {
                        write_vertex(s, v);
                    }
                }
            }
            let b = self.bbox.get();
            for i in 0..3 {
                s.set_float32(b[i]);
                s.set_float32(b[3 + i]);
            }
            s.set_uint32(self.network_flag.get());
            s.set_uint32(self.path_id_override.get());
            let res: Option<Rc<dyn PersistResourceInterface>> = self
                .path_info
                .borrow()
                .as_ref()
                .and_then(::av_automata::path_info::PathInfo::concrete)
                .map(|p| p as Rc<dyn PersistResourceInterface>);
            write_persist_ref_stream(s, res.as_ref());
            s.set_sint64(self.st.borrow().cost_of_demolition);
        }
        !s.get_error()
    }

    /// Reads the occupant. Versions below 4 return false at once. Otherwise reads the base occupant, and on success reads the layout written by the write method. Transforms from versions up to 4 use the legacy transform load. Each add-on vertex alpha is forced to 255 after its read, and the add-on list is resized to the stored count.
    /// Flags from version 5 or older are converted with `convert_network_flags_v5` and masked with 0xffff1fff. With a path id override, versions 6 or older read two more floats as the complex piece origin via `old_complex_piece_origin`, and versions 7 or older set the retrofit flag. Then the path info and the cost are read.
    /// Last, when vertex 0 is not opaque or draw attribute bit 2 is set, that bit is cleared, the four vertex alphas are set to 255, the attribute is set to alpha/255, and the draw attributes are stored. Returns whether there is no stream error.
    /// The path info is replaced only when the reference resolves. The lookup stores it without releasing the previous one.
    pub fn read(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), s: &dyn IStream) -> bool {
        match self.read_checked(this, s) {
            Ok(_) => !s.get_error(),
            Err(_) => false,
        }
    }

    /// Typed form of `read`. Versions below 4 are [`LoadError::UnsupportedVersion`], a part count past the limit is [`LoadError::CountExceedsLimit`] and a word the stream cannot supply is [`LoadError::StreamError`]. `Ok(true)` means the whole record was read; `Ok(false)` means the base occupant rejected its part, so the rest was left unread and the caller judges by the stream's error flag.
    pub fn read_checked(
        &self,
        this: &(impl NetworkOccupantVirtuals + ?Sized),
        s: &dyn IStream,
    ) -> Result<bool, LoadError> {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver < 4 {
            return Err(LoadError::UnsupportedVersion { expected: 8, got: u32::from(ver) });
        }
        if this.occupant_base_read(self, s) {
            if ver <= 4 {
                ::av_lib::load_save_help::transform_legacy_load(s, &mut self.transform.borrow_mut());
            } else {
                ::av_lib::load_save_help::read_s3d_transform(s, &mut self.transform.borrow_mut());
            }
            for v in self.vertices.borrow_mut().iter_mut() {
                read_vertex(s, v);
            }
            self.piece_id.set(read_u32_checked(s)?.cast_signed());
            let mut b = self.st.borrow().variation;
            s.get_uint8(&mut b);
            self.st.borrow_mut().variation = b;
            let under_texture = read_u32_checked(s)?;
            self.st.borrow_mut().under_texture = under_texture;
            let mut b = self.rotation_and_flip.get();
            s.get_uint8(&mut b);
            self.rotation_and_flip.set(b);
            self.edge_store.borrow_mut().read(s);
            // A part count beyond any real occupant is a corrupt save: stop before allocating it.
            let n = read_bounded_count(s, MAX_SAVED_ADD_ON_PARTS)?;
            {
                let mut parts = self.add_on_parts.borrow_mut();
                parts.resize(n as usize, AddOnPart::default());
                for p in parts.iter_mut() {
                    s.get_uint32(&mut p.texture_id);
                    for v in &mut p.verts {
                        read_vertex(s, v);
                        v.color[3] = 0xff;
                    }
                }
            }
            let mut bb = self.bbox.get();
            for i in 0..3 {
                s.get_float32(&mut bb[i]);
                s.get_float32(&mut bb[3 + i]);
            }
            self.bbox.set(bb);
            let mut f = read_u32_checked(s)?;
            if ver <= 5 {
                f = convert_network_flags_v5(f);
            }
            self.network_flag.set(f & 0xffff_1fff);
            let o = read_u32_checked(s)?;
            self.path_id_override.set(o);
            if o != 0 {
                if ver <= 6 {
                    let (mut ox, mut oz) = (0.0f32, 0.0f32);
                    s.get_float32(&mut ox);
                    s.get_float32(&mut oz);
                    let v = *self.vertices.borrow();
                    let (x, z) = old_complex_piece_origin(&v, ox, oz);
                    this.set_complex_piece_origin(self, x, z);
                }
                if ver <= 7 {
                    this.set_retrofit_flag(self, true);
                }
            }
            if let Some(r) = read_persist_ref_stream(s, IID_PATH_INFO)
                && let Some(p) = r.role::<dyn PathInfoInterface>()
            {
                *self.path_info.borrow_mut() = Some(p);
            }
            let mut c = self.st.borrow().cost_of_demolition;
            s.get_sint64(&mut c);
            self.st.borrow_mut().cost_of_demolition = c;
            let model = self.model();
            let mut attrs: DrawAttributes = model.get_draw_attributes();
            if self.vertices.borrow()[0].color[3] != 0xff || attrs[0] & 2 != 0 {
                attrs[0] &= !2;
                for v in self.vertices.borrow_mut().iter_mut() {
                    v.color[3] = 0xff;
                }
                let a = f32::from(self.vertices.borrow()[0].color[3]) * ONE_OVER_255;
                attrs[4] = a.to_bits();
                model.set_draw_attributes(&mut attrs);
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// Returns true when all bits in `f` are set in the network flags.
    pub fn has_network_flag(&self, f: u32) -> bool {
        self.network_flag.get() & f == f
    }

    /// Returns true when any bit in `f` is set in the network flags.
    pub fn has_any_network_flag(&self, f: u32) -> bool {
        self.network_flag.get() & f != 0
    }

    /// Returns the network flags.
    pub fn get_network_flag(&self) -> u32 {
        self.network_flag.get()
    }

    /// Returns the embedded occupant base as a shared occupant interface.
    pub fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.occupant.borrow().as_ref().and_then(std::rc::Weak::upgrade)
    }

    /// Always false: this occupant cannot be lit.
    pub fn can_be_lit(&self) -> bool {
        false
    }

    /// Returns the class id for this occupant type: 0xc9c05c6e.
    pub fn get_gzclsid(&self) -> u32 {
        0xc9c0_5c6e
    }

    /// Replaces the edge store with a copy of `src`.
    pub fn set_edge_store(&self, src: &EdgeConnectionStore) {
        self.edge_store.borrow_mut().assign(src);
    }

    /// Returns a reference to the edge store.
    pub fn get_edge_store(&self) -> &RefCell<EdgeConnectionStore> {
        &self.edge_store
    }

    /// Sets the demolition cost.
    pub fn set_cost_of_demolition(&self, v: i64) {
        self.st.borrow_mut().cost_of_demolition = v;
    }

    pub fn get_cost_of_demolition(&self) -> i64 {
        self.st.borrow().cost_of_demolition
    }

    pub fn set_rotation_and_flip(&self, v: u8) {
        self.rotation_and_flip.set(v);
    }

    /// Returns the rotation-and-flip byte, zero-extended.
    pub fn get_rotation_and_flip(&self) -> i32 {
        i32::from(self.rotation_and_flip.get())
    }

    pub fn piece_id(&self) -> i32 {
        self.piece_id.get()
    }

    /// Always returns false.
    pub fn is_managed_globally(&self) -> bool {
        false
    }

    /// Intentionally does nothing.
    pub fn transform_node(&self, _v: &mut Vector3) {}

    /// Returns `rotationAndFlip & 0x7f`, the rotation without the flip bit.
    pub fn get_rotation(&self) -> i32 {
        i32::from(self.rotation_and_flip.get() & 0x7f)
    }

    /// Returns the flip flag, bit 7 of the rotation-and-flip byte.
    pub fn get_flip(&self) -> bool {
        self.rotation_and_flip.get() >> 7 != 0
    }

    /// True when bit 30 of the flags is set (a support pylon is present).
    pub fn is_support_pylon_present(&self) -> bool {
        ((self.network_flag.get() >> 24) as u8 & 0x40) >> 6 != 0
    }

    /// True when bit 0 of the occupant's flags is set, meaning it is placed.
    pub fn is_placed(&self) -> bool {
        self.occ().get_flags() & 1 != 0
    }

    /// Whether network flag `0x1000_0000` is set, checked through the vtable.
    pub fn is_usable(&self, this: &(impl NetworkOccupantVirtuals + ?Sized)) -> bool {
        this.has_network_flag(self, 0x1000_0000)
    }

    /// Checks the immovable network flag (`0x400000`) through the `NetworkOccupantVirtuals` trait.
    pub fn is_immovable(&self, this: &(impl NetworkOccupantVirtuals + ?Sized)) -> bool {
        this.has_network_flag(self, 0x40_0000)
    }

    /// Sets the network flag `f` when `on` is true, otherwise clears it, through the virtual
    /// methods `set_network_flag` and `clear_network_flag`.
    fn set_or_clear_flag(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), on: bool, f: u32) {
        if on { this.set_network_flag(self, f) } else { this.clear_network_flag(self, f) }
    }

    /// Sets or clears network flag `0x1000_0000`.
    pub fn set_usable(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), on: bool) {
        self.set_or_clear_flag(this, on, 0x1000_0000);
    }

    /// Sets or clears the immovable network flag (`0x400000`).
    pub fn set_immovable(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), on: bool) {
        self.set_or_clear_flag(this, on, 0x40_0000);
    }

    /// True when the intersection flag (`0x40`) is set and the piece id is one of the avenue intersection piece ids.
    pub fn is_intersection(&self, this: &(impl NetworkOccupantVirtuals + ?Sized)) -> bool {
        if !this.has_network_flag(self, 0x40) {
            return false;
        }
        let id = this.piece_id(self).cast_unsigned();
        THREAD_STATE.with(|tls| tls.s_avenue_intersection_piece_ids.borrow().contains(&id))
    }

    /// Writes the position by delegating to the const position getter through the trait.
    pub fn get_position_mut(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), out: &mut [f32; 3]) {
        this.get_position(self, out);
    }

    /// Reads the complex piece origin from property `0x4835c6ab`: x is the low 16 bits and z the high 16 bits of its u32 value.
    /// Returns false if the property is absent.
    pub fn get_complex_piece_origin(&self, x: &mut i32, z: &mut i32) -> bool {
        let Some(v) = self.prop_value(PROP_COMPLEX_PIECE_ORIGIN) else { return false };
        let w = v.as_uint32_2();
        *x = (w & 0xffff).cast_signed();
        *z = (w >> 16).cast_signed();
        true
    }

    /// Stores `(z << 16) + x` as an unsigned variant under property `0x4835c6ab`, updating it if present and adding it otherwise.
    pub fn set_complex_piece_origin(&self, x: i32, z: i32) {
        let v = (z.wrapping_shl(16)).wrapping_add(x).cast_unsigned();
        if let Some(p) = self.holder().get_property(PROP_COMPLEX_PIECE_ORIGIN) {
            let var = new_rz_variant_u32(v);
            p.set_property_value(&*var);
            return;
        }
        let var = new_rz_variant_u32(v);
        self.holder().add_property_variant(PROP_COMPLEX_PIECE_ORIGIN, Some(&var), false);
    }

    /// Updates property `0x4835c6aa` with the direction byte if it exists.
    /// If it is absent, nothing is done for 0; otherwise the property is added with the byte.
    pub fn set_one_way_directions(&self, d: u8) {
        if let Some(p) = self.holder().get_property(PROP_ONE_WAY_DIRECTIONS) {
            let var = new_rz_variant_u8(d);
            p.set_property_value(&*var);
            return;
        }
        if d == 0 {
            return;
        }
        let var = new_rz_variant_u8(d);
        self.holder().add_property_variant(PROP_ONE_WAY_DIRECTIONS, Some(&var), false);
    }

    // ---------------------------------------------------------------------------------------

    /// Runs the trait's `init`, sets the four vertex positions, then recomputes the bounding box.
    pub fn init(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), verts: &[[f32; 3]; 4]) -> bool {
        if !this.init_occupant(self) {
            return false;
        }
        {
            let mut v = self.vertices.borrow_mut();
            for i in 0..4 {
                v[i].pos = verts[i];
            }
        }
        self.recompute_bbox(this);
        true
    }

    /// Computes the bounding box from its stored min and max corners through
    /// `compute_bounding_box`.
    fn recompute_bbox(&self, this: &(impl NetworkOccupantVirtuals + ?Sized)) {
        let (mut mn, mut mx) = self.bbox_min_max();
        this.compute_bounding_box(self, &mut mn, &mut mx);
        self.bbox.set([mn[0], mn[1], mn[2], mx[0], mx[1], mx[2]]);
    }

    /// Setting `0x1000_0000` on an occupant whose base occupant flags have bit 0 posts message 0x89d3e9f3 with data 1 (carrying `this` as the network occupant interface, not sent immediately). Setting 0x4000 turns on translucency with value 128.
    pub fn set_network_flag(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), f: u32) {
        if f & 0x1000_0000 != 0 && (self.network_flag.get() >> 24) & 0x10 == 0 && self.occ().get_flags() & 1 != 0 {
            self.post_network_occupant_changed(this, true);
        }
        if (f >> 8) & 0x40 != 0 {
            this.set_translucency(self, true, 128);
        }
        self.network_flag.set(self.network_flag.get() | f);
    }

    /// Clearing a set `0x1000_0000` posts message 0x89d3e9f3 with data 0 (carrying `this` as the network occupant interface). Clearing 0x4000 turns translucency off with value 255.
    pub fn clear_network_flag(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), f: u32) {
        if f & 0x1000_0000 != 0 && (self.network_flag.get() >> 24) & 0x10 != 0 {
            self.post_network_occupant_changed(this, false);
        }
        if (f >> 8) & 0x40 != 0 {
            this.set_translucency(self, false, 255);
        }
        self.network_flag.set(self.network_flag.get() & !f);
    }

    /// Builds a standard message of type `0x89d3e9f3` carrying this occupant's network-occupant face and the new flag state as data, then posts it without waiting.
    /// The message service is assumed to be present; a null one is not guarded against.
    fn post_network_occupant_changed(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), flag_set: bool) {
        use av_iface::msg::{self, MessageServer2Ext};
        let occupant = this.as_network_occupant(self);
        av_iface::services::ctx().ms2().post(&msg::NetworkOccupantChanged { occupant, flag_set }, false);
    }

    /// The variant of property `id`, looked up through `get_property` and then
    /// `get_property_value_mut`.
    fn prop_value(&self, id: u32) -> Option<Rc<dyn VariantInterface>> {
        self.holder().get_property(id).map(|p| p.get_property_value_mut())
    }

    /// Reads the two u32 values stored in property `0x4835c6a7`.
    pub fn get_connection_node_edge_types(&self, a: &mut u32, b: &mut u32) -> bool {
        let Some(v) = self.prop_value(PROP_CONNECTION_NODE_EDGE_TYPES) else { return false };
        let p = v.uint32_values();
        // A short array reads as 0.
        *a = p.first().copied().unwrap_or_default();
        *b = p.get(1).copied().unwrap_or_default();
        true
    }

    /// Adds a new property `0x4835c6a7` holding a two-element u32 variant with both values.
    pub fn set_connection_node_edge_types(&self, a: u32, b: u32) {
        let pair = [a, b];
        let v = new_rz_variant();
        v.set_uint32_values(&pair);
        self.holder().add_property_variant(PROP_CONNECTION_NODE_EDGE_TYPES, Some(&v), false);
    }

    /// Returns the u32 value of property `0x4835c6a9`, or 0 if it is absent.
    pub fn get_connection_path_id_override(&self) -> i32 {
        match self.prop_value(PROP_CONNECTION_PATH_ID_OVERRIDE) {
            Some(v) => v.as_uint32_2().cast_signed(),
            None => 0,
        }
    }

    /// Stores the override id: 0 removes property `0x4835c6a9`, any other value adds it as a variant.
    /// Then records the id, releases cached path info, and clears network flag `0x2000`.
    pub fn set_connection_path_id_override(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), id: u32) {
        if id == 0 {
            self.holder().remove_property(PROP_CONNECTION_PATH_ID_OVERRIDE, false);
        } else {
            let v = new_rz_variant_u32(id);
            self.holder().add_property_variant(PROP_CONNECTION_PATH_ID_OVERRIDE, Some(&v), false);
        }
        self.path_id_override.set(id);
        this.release_path_info(self);
        this.clear_network_flag(self, 0x2000);
    }

    /// Returns whether property `0x4835c6ac` is present (the retrofit marker).
    pub fn check_for_retrofit(&self) -> bool {
        self.holder().get_property(PROP_RETROFIT).is_some()
    }

    /// Adds or removes property `0x4835c6ac`: true adds it with an empty variant, false removes it.
    pub fn set_retrofit_flag(&self, on: bool) {
        if !on {
            self.holder().remove_property(PROP_RETROFIT, false);
            return;
        }
        let v = new_rz_variant();
        self.holder().add_property_variant(PROP_RETROFIT, Some(&v), false);
    }

    /// Appends an add-on part built from the three indexed vertices, coloured `0xffffffff` (white).
    /// Then recomputes the bounding box and marks lighting as needed.
    pub fn add_part(
        &self,
        this: &(impl NetworkOccupantVirtuals + ?Sized),
        pos: &[[f32; 3]],
        uv: &[[f32; 2]],
        idx: &[u32; 3],
        texture_id: u32,
    ) {
        let mut part = AddOnPart { texture_id, ..Default::default() };
        for (k, &ik) in idx.iter().enumerate() {
            let i = ik as usize;
            part.verts[k] = NetworkVertex { pos: pos[i], color: [0xff; 4], uv: uv[i] };
        }
        self.add_on_parts.borrow_mut().push(part);
        self.recompute_bbox(this);
        this.mark_lighting_update_needed(self);
    }

    /// Returns the cached binding for `zoomed(id)`, loading it on a miss.
    /// If `fallback` differs from `id`, is nonzero, and the first lookup yielded nothing (null binding or factory returned false), returns the binding for `zoomed(fallback)` instead, loaded on a miss.
    /// This also applies when the factory wrote a binding for `id` but returned false.
    pub fn get_texture(&self, id: u32, fallback: u32) -> Option<Rc<TextureBindingRef>> {
        let k1 = zoomed_texture_id(id);
        let found = TEX_RES_ID_TO_INFO_MAP.with(|m| m.borrow().get(&k1).map(std::option::Option::is_some));
        let ok = match found {
            Some(has) => has,
            None => load_texture(k1),
        };
        if fallback == id || fallback == 0 || ok {
            return cached_texture(k1);
        }
        let k2 = zoomed_texture_id(fallback);
        let has_node = TEX_RES_ID_TO_INFO_MAP.with(|m| m.borrow().contains(&k2));
        if !has_node {
            load_texture(k2);
        }
        cached_texture(k2)
    }

    /// Starts min and max at the occupant position, then expands them over the four vertices and every add-on part vertex.
    pub fn compute_bounding_box(
        &self,
        this: &(impl NetworkOccupantVirtuals + ?Sized),
        mn: &mut [f32; 3],
        mx: &mut [f32; 3],
    ) {
        this.get_position_mut(self, mn);
        *mx = *mn;
        let fold = |p: &[f32; 3], mn: &mut [f32; 3], mx: &mut [f32; 3]| {
            min_into(&mut mn[0], p[0]);
            min_into(&mut mn[1], p[1]);
            min_into(&mut mn[2], p[2]);
            max_into(&mut mx[0], p[0]);
            max_into(&mut mx[1], p[1]);
            max_into(&mut mx[2], p[2]);
        };
        for v in self.vertices.borrow().iter() {
            fold(&v.pos, mn, mx);
        }
        for part in self.add_on_parts.borrow().iter() {
            for v in &part.verts {
                fold(&v.pos, mn, mx);
            }
        }
    }

    /// Checks that the occupant is of the given network type, then whether its edge types include a connection on the given edge.
    pub fn connects_to_neighbor(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), edge: i32, t: u32) -> bool {
        if !this.is_of_type(self, t) {
            return false;
        }
        TileNeighborhoodCompact::has_connection_on_edge_of(this.get_edge_types_flag(self, t), edge)
    }

    /// Draws the occupant, using the terrain service.
    pub fn draw(
        &self,
        this: &(impl NetworkOccupantVirtuals + ?Sized),
        ctx: &mut dyn NetworkDrawContext,
        highlight: bool,
    ) -> bool {
        self.draw_with(this, ctx, highlight, &SlTerrain)
    }

    /// Draws the occupant; always returns true. Zoom change and lighting update come first. The render state is the packed render state, unless flag 0x80000 (or 0x40000000 with an opaque first vertex) picks it from the OR of the edge configurations. The quad is drawn with the under texture, then the piece texture (two triangles chosen by flags 0x2000000/0x4000000, flipped by `0x100_0000`), once more highlighted, then the one-way arrow. Finally each add-on part not under the displayed water is drawn.
    pub fn draw_with(
        &self,
        this: &(impl NetworkOccupantVirtuals + ?Sized),
        ctx: &mut dyn NetworkDrawContext,
        highlight: bool,
        terrain: &dyn DrawWaterQuery,
    ) -> bool {
        if CUR_ZOOM.with(std::cell::Cell::get) != ctx.zoom() {
            this.change_zoom_level(self, ctx);
        }
        if !this.has_network_flag(self, 0x8000) {
            this.update_lighting(self, ctx.lighting_manager());
        }
        let by_edges = this.has_network_flag(self, 0x8_0000)
            || (this.has_network_flag(self, 0x4000_0000) && self.vertices.borrow()[0].color[3] == 0xff);
        let blend = if by_edges {
            let store = this.get_edge_store(self).borrow();
            let mut f = store.primary_config;
            for i in 0..store.count as usize {
                f |= store.extra.as_ref().expect("cSC4EdgeConnectionStore entries")[i].config;
            }
            edge_config_blends(f.cast_signed())
        } else {
            true
        };
        let state = if blend {
            PACKED_RENDER_STATE.with(std::cell::Cell::get)
        } else {
            PACKED_RENDER_STATE_NO_BLEND.with(std::cell::Cell::get)
        };
        let hl_state = PACKED_RENDER_STATE_HIGHLIGHT.with(std::cell::Cell::get);
        ctx.set_render_state(&state);
        ctx.reset_model_view_transform();
        if highlight {
            if this.get_highlight(self) == 0 {
                return true;
            }
            ctx.set_self_lit_shade(&CLR_HIGHLIGHT);
        } else {
            ctx.reset_shade();
        }
        if this.has_any_network_flag(self, 0x600_0000) {
            let under = match self.st.borrow().under_texture {
                0 => None,
                u => this.get_texture(self, u, 0),
            };
            let pid = self.piece_id.get().cast_unsigned();
            let main = this.get_texture(self, ((u32::from(self.st.borrow().variation)) << 4).wrapping_add(pid), pid);
            if main.is_some() {
                ctx.set_tex_wrap_modes(2, 2, 0);
                ctx.set_tex_filtering(1, 1, 0);
                let verts = *self.vertices.borrow();
                ctx.set_vertex_buffer(10, 4, &verts);
                for b in [under, main].iter().flatten() {
                    ctx.set_texture(binding_texture(b), 0);
                    let idx = if this.has_network_flag(self, 0x100_0000) {
                        &FLIPPED_TRIANGLE_INDICES
                    } else {
                        &TRIANGLE_INDICES
                    };
                    let tris = |ctx: &mut dyn NetworkDrawContext| {
                        if this.has_network_flag(self, 0x200_0000) {
                            ctx.draw_prims_indexed(0, 3, &idx[0..3]);
                        }
                        if this.has_network_flag(self, 0x400_0000) {
                            ctx.draw_prims_indexed(0, 3, &idx[3..6]);
                        }
                    };
                    tris(ctx);
                    if highlight {
                        ctx.set_render_state(&hl_state);
                        ctx.set_tex_wrap_modes(2, 2, 0);
                        ctx.set_tex_filtering(1, 1, 0);
                        tris(ctx);
                        ctx.set_render_state(&state);
                    }
                }
                let dirs = this.get_one_way_directions(self).trunc::<u8>();
                if dirs != 0 {
                    this.draw_one_way_arrow(self, ctx, highlight, &state, dirs);
                }
            }
        }
        let parts = self.add_on_parts.borrow().clone();
        if !parts.is_empty() {
            ctx.set_tex_wrap_modes(3, 3, 0);
            ctx.set_tex_filtering(1, 1, 0);
            let water = terrain.water_surface_display_state();
            for part in &parts {
                let under_water = part.verts[0].pos;
                if water && terrain.water_level(under_water[0], under_water[2]) > under_water[1] {
                    continue;
                }
                let Some(b) = this.get_texture(self, part.texture_id, 0) else { continue };
                ctx.set_texture(binding_texture(&b), 0);
                ctx.draw_prims(0, 10, 3, &part.verts);
                if highlight {
                    ctx.set_render_state(&hl_state);
                    ctx.set_tex_wrap_modes(3, 3, 0);
                    ctx.set_tex_filtering(1, 1, 0);
                    ctx.draw_prims(0, 10, 3, &part.verts);
                    ctx.set_render_state(&state);
                }
            }
        }
        if highlight {
            ctx.reset_shade();
        }
        true
    }

    /// Draws the one-way arrow. The type-10 edge config must have every byte in 0..3, a set-edge mask `m` outside 0xe997, and be one of 0x301, 0x20002, 0x30100, `0x100_0003`, 0x3010000, 0x2000200 (signed compares). Masks in 0x1248 swap bits 2<->3 and 4<->5 of the directions and use texture 0xbe35ec0, otherwise 0xbe35eb0. The rotation is `kArrowOrientation[m][0]`, or `[m][1]` when the directions have more 2s than 1s (2-bit fields). If the texture lookup returns null, nothing is drawn. Otherwise it uses the packed render state, binds the texture, sets the texture coordinates to the rotation, and draws the triangles by flags 0x2000000/0x4000000 (flipped by `0x100_0000`). It then draws once more highlighted (restoring the render state afterwards), restores the render state, and finally resets the texture coordinates.
    pub fn draw_one_way_arrow(
        &self,
        this: &(impl NetworkOccupantVirtuals + ?Sized),
        ctx: &mut dyn NetworkDrawContext,
        highlight: bool,
        rs: &PackedRenderStateBits,
        dirs: u8,
    ) {
        let cfg = this.get_edge_types_flag(self, 10);
        if cfg & 0xfcfc_fcfc != 0 {
            return;
        }
        let m = arrow_edge_mask(cfg);
        if (0xe997u64 >> (m & 63)) & 1 != 0 {
            return;
        }
        let c = cfg.cast_signed();
        let ok = if c <= 0x100_0002 {
            matches!(c, 0x301 | 0x2_0002 | 0x3_0100)
        } else {
            matches!(c, 0x100_0003 | 0x301_0000 | 0x200_0200)
        };
        if !ok {
            return;
        }
        let mut d = dirs;
        let tex = if (0x1248u32 >> (m & 31)) & 1 != 0 {
            d = (d & 0xc3) | ((d << 1) & 0x28) | ((d >> 1) & 0x14);
            0x0be3_5ec0
        } else {
            0x0be3_5eb0
        };
        let mut rot = K_ARROW_ORIENTATION[m as usize][0];
        let mut sum: i32 = 0;
        let mut sh = 0;
        while sh != 8 {
            match (u32::from(d) >> sh) & 3 {
                1 => sum += 1,
                2 => sum -= 1,
                _ => {}
            }
            sh += 2;
        }
        if sum < 0 {
            rot = K_ARROW_ORIENTATION[m as usize][1];
        }
        let Some(b) = this.get_texture(self, tex, 0) else { return };
        ctx.set_render_state(&PACKED_RENDER_STATE.with(std::cell::Cell::get));
        ctx.set_texture(binding_texture(&b), 0);
        self.set_texture_coordinates(rot);
        let idx = if this.has_network_flag(self, 0x100_0000) { &FLIPPED_TRIANGLE_INDICES } else { &TRIANGLE_INDICES };
        let tris = |ctx: &mut dyn NetworkDrawContext| {
            if this.has_network_flag(self, 0x200_0000) {
                ctx.draw_prims_indexed(0, 3, &idx[0..3]);
            }
            if this.has_network_flag(self, 0x400_0000) {
                ctx.draw_prims_indexed(0, 3, &idx[3..6]);
            }
        };
        tris(ctx);
        if highlight {
            ctx.set_render_state(&PACKED_RENDER_STATE_HIGHLIGHT.with(std::cell::Cell::get));
            ctx.set_tex_wrap_modes(2, 2, 0);
            ctx.set_tex_filtering(1, 1, 0);
            tris(ctx);
            ctx.set_render_state(rs);
        }
        ctx.set_render_state(rs);
        self.set_texture_coordinates(self.rotation_and_flip.get());
    }

    /// Vertex i gets (kTextureU, kTextureV) at index `(r + i) & 3`.
    /// With bit 7 (flip) set, u (even r) or v (odd r) is swapped between vertices 0 and 3 and between 1 and 2.
    pub fn set_texture_coordinates(&self, r: u8) {
        let mut v = self.vertices.borrow_mut();
        for i in 0..4 {
            let k = (r.wrapping_add(i.trunc::<u8>()) & 3) as usize;
            v[i].uv = [K_TEXTURE_U[k], K_TEXTURE_V[k]];
        }
        if (r.cast_signed()) >= 0 {
            return;
        }
        let c = (r & 1) as usize;
        let t = v[0].uv[c];
        v[0].uv[c] = v[3].uv[c];
        v[3].uv[c] = t;
        let t = v[1].uv[c];
        v[1].uv[c] = v[2].uv[c];
        v[2].uv[c] = t;
    }

    /// The primary config OR every extra entry's (GetActiveEdges/GetGroupedEdges).
    fn all_edge_configs(&self) -> u32 {
        let s = self.edge_store.borrow();
        let mut v = s.primary_config;
        for i in 0..s.count as usize {
            v |= s.extra.as_ref().expect("edge store block")[i].config;
        }
        v
    }
    /// The config of type `t` (the inline lookup of `GetEdgeTypesFlag` and its siblings): byte loop
    /// counter against the count.
    fn edge_config_of(&self, t: u32) -> u32 {
        let s = self.edge_store.borrow();
        if u32::from(s.primary_type) == t {
            return s.primary_config;
        }
        let mut i: u8 = 0;
        while i < s.count {
            let e = s.extra.as_ref().expect("edge store block")[i as usize];
            if u32::from(e.network_type) == t {
                return e.config;
            }
            i = i.wrapping_add(1);
        }
        0
    }

    pub fn get_active_edges(&self) -> i32 {
        active_edges(self.all_edge_configs())
    }
    pub fn get_active_edges_for_type(&self, t: u32) -> i32 {
        active_edges(self.edge_config_of(t))
    }
    pub fn get_active_edges_for_type_no_group(&self, t: u32) -> i32 {
        active_edges_no_group(self.edge_config_of(t))
    }
    pub fn get_grouped_edges(&self) -> i32 {
        ((self.all_edge_configs() & 0x0404_0404).wrapping_mul(0x0102_0408) >> 26).cast_signed()
    }
    pub fn get_edge_types_flag(&self, t: u32) -> u32 {
        self.edge_config_of(t)
    }

    /// Sets the edge-type configuration for the given network type in the edge connection store
    /// `edge_store`.
    pub fn set_edge_types_flag(&self, t: u32, config: u32) {
        self.edge_store.borrow_mut().set_edge_type_config(NetworkManager_eNetworkType(t), config);
    }

    /// Writes `value` into byte `edge` of the config for type `t`. The shift count is taken mod 32, as 32-bit shifts are.
    pub fn set_edge_type(&self, t: u32, edge: i32, value: u8) {
        let cur = self.edge_config_of(t & 0xff);
        let sh = (u32::from(edge.trunc::<u8>())) * 8;
        let cfg = (!(255u32.wrapping_shl(sh)) & cur) | (u32::from(value)).wrapping_shl(sh);
        self.set_edge_types_flag(t, cfg);
    }

    /// Copies out the stored min and max corners of the bounding box.
    pub fn get_bounding_box(&self, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        let (a, b) = self.bbox_min_max();
        *mn = a;
        *mx = b;
    }

    /// Reports this occupant as the single model instance. Its position is written into the transform's translation and transform flag bit 0 is set. The instance counter is incremented, and this occupant is added as the one instance with its reference count raised. Returns 0.
    pub fn get_model_instances(
        &self,
        this: &(impl NetworkOccupantVirtuals + ?Sized),
        _a0: i32,
        _a1: i32,
        out: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        _a3: i32,
        n: &mut i32,
    ) -> bool {
        let mut p = [0f32; 3];
        this.get_position_mut(self, &mut p);
        *n = 0;
        {
            let mut t = self.transform.borrow_mut();
            t.trans_scale[0] = p[0];
            t.trans_scale[1] = p[1];
            t.trans_scale[2] = p[2];
            t.flags |= 1;
            t.generation = t.generation.wrapping_add(1);
        }
        out[(*n).wrap::<usize>()] = Some(self.model());
        *n += 1;
        false
    }

    /// Returns the occupied grid cell from vertex 0's x and z divided by 16, rounded to the nearest integer with the magic-number float trick.
    pub fn get_occupied_cell(&self, x: &mut u32, z: &mut u32) {
        let v = self.vertices.borrow()[0].pos;
        *x = (v[0] * 0.0625f32 + 12582912.0f32).to_bits().wrapping_sub(1262485504);
        *z = (0.0625f32 * v[2] + 12582912.0f32).to_bits().wrapping_sub(1262485504);
    }

    /// Position is the mean of the four vertices' x and z. Y is the highest vertex height, scanning from negative float max.
    pub fn get_position(&self, out: &mut [f32; 3]) {
        let v = self.vertices.borrow();
        let (mut sx, mut sz, mut y) = (0f32, 0f32, -f32::MAX);
        for i in 0..4 {
            sx += v[i].pos[0];
            sz += v[i].pos[2];
            if v[i].pos[1] > y {
                y = v[i].pos[1];
            }
        }
        *out = [sx * 0.25, y, sz * 0.25];
    }

    /// Returns the sort value: the piece id when any network flag 0x6000000 is set, else the first add-on part's texture, else the fallback 0xa821ef94.
    pub fn get_sort_value(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), out: &mut u32) -> u32 {
        let v = if this.has_any_network_flag(self, 0x0600_0000) {
            self.piece_id.get().cast_unsigned()
        } else {
            match self.add_on_parts.borrow().first() {
                Some(p) => p.texture_id,
                None => SORT_VALUE_NO_PART,
            }
        };
        *out = v;
        v
    }

    /// Copies the transform into the output.
    pub fn get_transform(&self, out: &mut Transform) {
        out.assign(&self.transform.borrow());
    }
    /// Stores the given transform as this occupant's transform.
    pub fn set_transform(&self, t: &Transform) {
        self.transform.borrow_mut().assign(t);
    }

    /// Returns the height (y) of vertex `i`.
    pub fn get_vertex_height(&self, i: i32) -> f32 {
        self.vertices.borrow()[i.wrap::<usize>()].pos[1]
    }
    /// Writes all four vertex heights into `out`.
    pub fn get_vertex_heights(&self, out: &mut [f32; 4]) {
        let v = self.vertices.borrow();
        for i in 0..4 {
            out[i] = v[i].pos[1];
        }
    }
    /// Sets the four vertex heights from the given array.
    pub fn set_vertex_heights(&self, h: &[f32; 4]) {
        let mut v = self.vertices.borrow_mut();
        for i in 0..4 {
            v[i].pos[1] = h[i];
        }
    }

    /// Returns the world-space bounding box by delegating to the virtual bounding-box getter.
    pub fn get_world_bounds(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), b: &mut BoundingBox) {
        let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
        this.get_bounding_box(self, &mut mn, &mut mx);
        b.min = Vector3 { x: mn[0], y: mn[1], z: mn[2] };
        b.max = Vector3 { x: mx[0], y: mx[1], z: mx[2] };
    }

    /// Returns the bounds in model space. The world box is mapped back through the inverse of the transform: transpose and -R^T t when rotation flag 4 is set, and 1/scale on the translation when flag 2 is set. The shared bounding-box transform helper does the mapping.
    pub fn get_bounds(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), b: &mut BoundingBox) {
        self.get_world_bounds_via_slot(this, b);
        let src = self.transform.borrow();
        let r = &src.rot.rows;
        let m = [r[0].x, r[0].y, r[0].z, r[1].x, r[1].y, r[1].z, r[2].x, r[2].y, r[2].z];
        let flags = src.flags;
        let scale = src.trans_scale[3];
        let (mut tx, mut ty, mut tz) = (-src.trans_scale[0], -src.trans_scale[1], -src.trans_scale[2]);
        let mut inv = Transform { rot: src.rot, ..Default::default() };
        if flags & 4 != 0 {
            inv.rot.rows[0] = Vector3 { x: m[0], y: m[3], z: m[6] };
            inv.rot.rows[1] = Vector3 { x: m[1], y: m[4], z: m[7] };
            inv.rot.rows[2] = Vector3 { x: m[2], y: m[5], z: m[8] };
            let nx = m[6] * tz + (m[0] * tx + m[3] * ty);
            let ny = m[7] * tz + (m[4] * ty + m[1] * tx);
            let nz = m[8] * tz + (m[5] * ty + m[2] * tx);
            tx = nx;
            ty = ny;
            tz = nz;
        }
        let mut s = scale;
        if flags & 2 != 0 {
            s = 1.0f32 / scale;
            tx *= s;
            ty *= s;
            tz *= s;
        }
        inv.generation = 1;
        inv.flags = flags;
        inv.trans_scale = [tx, ty, tz, s];
        drop(src);
        ctx().view_utility_statics().transform_bounding_box(&inv, b);
    }
    fn get_world_bounds_via_slot(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), b: &mut BoundingBox) {
        self.get_world_bounds(this, b);
    }

    /// Always reports true for property `0x88696402`. Otherwise defers to the exemplar property holder.
    pub fn has_property(&self, id: u32) -> bool {
        id == PROP_ALWAYS_PRESENT || self.holder().has_property(id)
    }

    /// True when the network flag for the given type is set.
    pub fn is_of_type(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), t: u32) -> bool {
        this.has_network_flag(self, K_FLAG_FOR_NETWORK_TYPE[t as usize])
    }

    /// Clears network flag `0x8000` so lighting is marked as needing an update.
    pub fn mark_lighting_update_needed(&self, this: &(impl NetworkOccupantVirtuals + ?Sized)) {
        this.clear_network_flag(self, 0x8000);
    }

    /// Ray-tests the ray (origin, direction) against the bounding box with max y raised by 0.1. A hit nearer than the current distance replaces it. The pick context is not ported, so its three fields are passed as arguments.
    pub fn pick(&self, origin: &[f32; 3], dir: &[f32; 3], dist: &mut f32) -> bool {
        let (mn, mut mx) = self.bbox_min_max();
        mx[1] += 0.1f32;
        let mut hit = [0f32; 3];
        if !::av_lib::geometry_utilities::GeometryUtilities::ray_intersects_bounding_box(
            origin,
            dir,
            &mn,
            &mx,
            Some(&mut hit),
        ) {
            return false;
        }
        let d = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line(origin, &hit);
        if !(*dist >= d) {
            return false;
        }
        *dist = d;
        true
    }

    /// Returns false: this occupant has no view-dependent model.
    pub fn has_view_dependent_model(&self) -> bool {
        false
    }
    /// Intentionally empty: setting the position is a no-op.
    pub fn set_position(&self, _p: &[f32; 3]) {}
    /// Stores the path ID override in `path_id_override`.
    pub fn set_path_id_override(&self, id: u32) {
        self.path_id_override.set(id);
    }
    /// Returns the path ID override stored in `path_id_override`.
    pub fn get_path_id_override(&self) -> i32 {
        self.path_id_override.get().cast_signed()
    }
    /// Returns the variation value stored in `variation`.
    pub fn get_variation(&self) -> i32 {
        i32::from(self.st.borrow().variation)
    }

    /// Releases the path info object and clears its reference in `path_info`.
    pub fn release_path_info(&self) {
        let p = self.path_info.borrow_mut().take();
        drop(p);
    }

    /// Checks whether a path connection exists. If network flag 0x2000 is not set, the path info is built first. With side and to both 255, checks bits 0..3 of the type's four bytes. With side 255, returns the sides that have bit `to` set. With to 255, checks bits 0..3 of the side's byte. Otherwise tests the single bit.
    pub fn path_connection_exists(
        &self,
        this: &(impl NetworkOccupantVirtuals + ?Sized),
        t: u32,
        side: u8,
        to: u8,
    ) -> i32 {
        if (this.get_network_flag(self) >> 8) & 0x20 == 0 {
            this.get_path_info(self);
        }
        let pc = self.path_connections.get();
        let row = t as usize * 4;
        let bits4 = |b: u8| -> u8 { (0..4).map(|k| (b >> k) & 1).fold(0u8, u8::wrapping_add) };
        let n: u8 = if to & side == 255 {
            (0..4).fold(0u8, |a, i| a.wrapping_add(bits4(pc[row + i])))
        } else if side == 255 {
            (0..4).fold(0u8, |a, i| {
                let zero = (u32::from(pc[row + i]) & 1u32.wrapping_shl(u32::from(to))) < 1;
                a.wrapping_sub(255).wrapping_sub(u8::from(zero))
            })
        } else if to != 255 {
            ((u32::from(pc[row + side as usize])).wrapping_shr(u32::from(to)) & 1) as u8
        } else {
            bits4(pc[row + side as usize])
        };
        i32::from(n)
    }

    /// Adds a path connection. Unless side is 255, sets bit `to` for (type, side) and for (0, side). Then sets network flag 0x2000.
    pub fn add_path_connection(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), t: u32, side: u8, to: u8) {
        if side != 255 {
            let bit = (1u32.wrapping_shl(u32::from(to))).trunc::<u8>();
            let mut pc = self.path_connections.get();
            pc[t as usize * 4 + side as usize] |= bit;
            pc[side as usize] |= bit;
            self.path_connections.set(pc);
        }
        this.set_network_flag(self, 0x2000);
    }

    /// Returns the height on the quad's triangle at (x, z), offset from vertex 0. The triangle is chosen by whether dz >= dx; NaN takes the y3 branch. The heights are interpolated with weights a and b, scaled by 1/16 and offset from y0.
    pub fn get_altitude(&self, x: f32, z: f32) -> f32 {
        let v = self.vertices.borrow();
        let dx = x - v[0].pos[0];
        let dz = z - v[0].pos[2];
        let y0 = v[0].pos[1];
        let y2 = v[2].pos[1];
        let (yk, a, b) = if dz >= dx { (v[1].pos[1], dz, dx) } else { (v[3].pos[1], dx, dz) };
        let t0 = (y2 - yk) * b;
        let t1 = (yk - y0) * a;
        (t0 + t1) * 0.0625f32 + y0
    }

    /// Returns the unnormalised normal of the triangle under (x, z). The x component is y0 - y3 or y1 - y2, the y component is 16, and the z component is y3 - y2 or y0 - y1.
    pub fn get_normal(&self, x: f32, z: f32) -> Vector3 {
        let v = self.vertices.borrow();
        let (y0, y1, y2, y3) = (v[0].pos[1], v[1].pos[1], v[2].pos[1], v[3].pos[1]);
        let dx = x - v[0].pos[0];
        let dz = z - v[0].pos[2];
        let a = y1 - y2;
        let nx = if dx < dz { y0 - y3 } else { a };
        let nz = if dz > dx { y0 - y1 } else { y3 - y2 };
        Vector3 { x: nx, y: 16.0, z: nz }
    }

    /// Updates lighting. Terrain lighting from the lighting manager sets the colour of each quad vertex. Each add-on part takes the colour of its normalised triangle normal on its three vertices. Then sets network flag `0x8000`.
    pub fn update_lighting(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), lm: &dyn LightingManagerInterface) {
        for i in 0..4 {
            let p = self.vertices.borrow()[i].pos;
            let [mut r, mut g, mut b, _] = self.vertices.borrow()[i].color;
            lm.get_terrain_lighting(&Vector3 { x: p[0], y: p[1], z: p[2] }, &mut r, &mut g, &mut b);
            let mut v = self.vertices.borrow_mut();
            v[i].color[0] = r;
            v[i].color[1] = g;
            v[i].color[2] = b;
        }
        let count = self.add_on_parts.borrow().len();
        for i in 0..count {
            let tri: [[f32; 3]; 3] = {
                let parts = self.add_on_parts.borrow();
                [parts[i].verts[0].pos, parts[i].verts[1].pos, parts[i].verts[2].pos]
            };
            let mut n = [0f32; 3];
            ::av_lib::geometry_utilities::GeometryUtilities::get_normal_to_triangle(&tri[0], &tri[1], &tri[2], &mut n);
            let (x, y, z) = (n[0], n[1], n[2]);
            let s = x * x + y * y;
            let s = z * z + s;
            let inv = 1.0f32 / s.sqrt();
            let nn = Vector3 { x: x * inv, y: y * inv, z: inv * z };
            let (mut r, mut g, mut b) = (0u8, 0u8, 0u8);
            lm.get_color_vector_normal_rgb(
                &Vector3 { x: tri[0][0], y: tri[0][1], z: tri[0][2] },
                &nn,
                &mut r,
                &mut g,
                &mut b,
            );
            let mut parts = self.add_on_parts.borrow_mut();
            for k in 0..3 {
                parts[i].verts[k].color[0] = r;
                parts[i].verts[k].color[1] = g;
                parts[i].verts[k].color[2] = b;
            }
        }
        this.set_network_flag(self, 0x8000);
    }

    /// Sets draw attribute bit 2 on or off. Sets the alpha of the four vertices (255 when off) and stores
    /// alpha/255 in the attribute. Then posts occupant message `0x99eebe45`.
    pub fn set_translucency(&self, on: bool, alpha: u8) {
        let model = self.model();
        let mut attrs: DrawAttributes = model.get_draw_attributes();
        let b0 = attrs[0].trunc::<u8>();
        let nb = if on { b0 | 2 } else { b0 & 0xfd };
        let a = if on { alpha } else { 255 };
        attrs[0] = (attrs[0] & !0xff) | u32::from(nb);
        {
            let mut v = self.vertices.borrow_mut();
            for i in 0..4 {
                v[i].color[3] = a;
            }
        }
        let f = f32::from(self.vertices.borrow()[0].color[3]) * ONE_OVER_255;
        attrs[4] = f.to_bits();
        model.set_draw_attributes(&mut attrs);
        self.occ().post_occupant_message(MSG_OCCUPANT_CHANGED, 0);
    }

    /// The SetVariation/SetUnderTexture message: type 0x99eebe45, `Object` and data 1 = the
    /// Occupant subobject (its address as data), data 2 = 1, data 3 = 0xc772bf98.
    fn post_occupant_changed(&self) {
        let occ = self.occ();
        let msg = StandardMessage::new();
        msg.set_type(MSG_OCCUPANT_CHANGED);
        let addr = Rc::as_ptr(&occ).cast::<()>() as usize as u64;
        msg.set_unknown(Some(av_iface::occupant_handle(occ)));
        msg.set_data(1, addr);
        msg.set_data(2, 1);
        msg.set_data(3, u64::from(NETWORK_OCCUPANT_TYPE));
        post(msg);
    }

    /// Sets `variation` and posts the occupant message when it changes.
    pub fn set_variation(&self, v: u8) {
        if self.st.borrow().variation == v {
            return;
        }
        self.st.borrow_mut().variation = v;
        self.post_occupant_changed();
    }

    /// Sets `under_texture` and posts the occupant message when it changes.
    pub fn set_under_texture(&self, t: u32) {
        if self.st.borrow().under_texture == t {
            return;
        }
        self.st.borrow_mut().under_texture = t;
        self.post_occupant_changed();
    }

    /// True when network flag bit 29 (lit) is set.
    pub fn is_lit(&self) -> bool {
        (self.network_flag.get() >> 29) & 1 != 0
    }

    /// When lighting is allowed (`CanBeLit`) and the bit changes, toggles bit 29 and posts message `0x09d8dfb6` with the occupant as the sender.
    pub fn set_lit(&self, this: &(impl NetworkOccupantVirtuals + ?Sized), on: bool) {
        if !this.can_be_lit(self) || ((((self.network_flag.get() & 0x2000_0000) >> 29) as u8) ^ u8::from(on)) != 1 {
            return;
        }
        self.network_flag.set(self.network_flag.get() ^ 0x2000_0000);
        use av_iface::msg::{self, MessageServer2Ext};
        let occupant = this.as_occupant(self);
        sl_ms2().expect("SL::spMS2").post(&msg::OccupantLitChanged { occupant }, false);
    }

    /// True when both occupants report the same complex piece origin.
    pub fn is_part_of_the_same_structure(
        &self,
        this: &(impl NetworkOccupantVirtuals + ?Sized),
        other: &dyn NetworkOccupantInterface,
    ) -> bool {
        let (mut x1, mut z1, mut x2, mut z2) = (0i32, 0i32, 0i32, 0i32);
        this.get_complex_piece_origin(self, &mut x1, &mut z1);
        other.get_complex_piece_origin(&mut x2, &mut z2);
        x1 == x2 && z1 == z2
    }

    /// Reads the float value of property `0x4835c6a8` into `out`.
    pub fn get_passage_ceiling(&self, out: &mut f32) -> bool {
        let Some(v) = self.prop_value(PROP_PASSAGE_CEILING) else { return false };
        *out = v.as_float32_2();
        true
    }

    /// Stores the passage-ceiling float as property `0x4835c6a8`.
    pub fn set_passage_ceiling(&self, f: f32) {
        let v = new_rz_variant_f32(f);
        self.holder().add_property_variant(PROP_PASSAGE_CEILING, Some(&v), false);
    }

    /// Returns the one-way directions byte from property `0x4835c6aa`, or 0 when absent.
    pub fn get_one_way_directions(&self) -> i32 {
        match self.prop_value(PROP_ONE_WAY_DIRECTIONS) {
            Some(v) => i32::from(v.as_uint8_2()),
            None => 0,
        }
    }
}

#[cfg(test)]
mod tests_occupant_positions_and_paths;

#[cfg(test)]
mod tests_flags_and_edges;

/// Moves the x and z of every vertex in the slice by `(dx, dz)` metres; heights, colours and texture
/// coordinates stay.
pub(crate) fn shift_vertices_xz(verts: &mut [crate::network_model::VfV3fC4ubT2f], dx: f32, dz: f32) {
    for v in verts {
        v.x += dx;
        v.z += dz;
    }
}

/// Moves the translation of a 4x4 matrix stored row by row (translation in elements 3, 7 and 11) by `(dx, dz)`
/// metres in x and z.
pub(crate) fn shift_matrix4_xz(m: &mut [f32; 16], dx: f32, dz: f32) {
    m[3] += dx;
    m[11] += dz;
}

/// Moves a transform's translation by `(dx, dz)` metres in x and z and marks the translation as set.
pub(crate) fn shift_transform_xz(t: &mut Transform, dx: f32, dz: f32) {
    t.trans_scale[0] += dx;
    t.trans_scale[2] += dz;
    t.flags |= 1;
    t.generation = t.generation.wrapping_add(1);
}

/// Moves the world-space data of the occupant body: the transform, the four quad vertices, the add-on part vertices
/// and the bounding box, all in x and z only. The path offsets are relative to the occupant and stay. The base
/// occupant, when this body holds one, resets its cached cell box; otherwise the owner of the base does.
impl av_iface::world_translate::WorldTranslate for NetworkOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        shift_transform_xz(&mut self.transform.borrow_mut(), dx, dz);
        for v in self.vertices.borrow_mut().iter_mut() {
            v.pos[0] += dx;
            v.pos[2] += dz;
        }
        for part in self.add_on_parts.borrow_mut().iter_mut() {
            for v in &mut part.verts {
                v.pos[0] += dx;
                v.pos[2] += dz;
            }
        }
        let mut b = self.bbox.get();
        b[0] += dx;
        b[2] += dz;
        b[3] += dx;
        b[5] += dz;
        self.bbox.set(b);
        if let Some(base) = self.occupant_base.borrow().as_ref() {
            base.translate_world(dx_cells, dz_cells);
        }
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn network_body_shifts_every_coordinate_by_4096_metres() {
        let n = NetworkOccupant::default();
        n.transform.borrow_mut().trans_scale = [48.0, 5.0, 64.0, 1.0];
        let mut verts = [NetworkVertex::default(); 4];
        for (i, v) in verts.iter_mut().enumerate() {
            v.pos = [16.0 * i as f32, 3.0, 8.0 + i as f32];
        }
        *n.vertices.borrow_mut() = verts;
        n.add_on_parts.borrow_mut().push(AddOnPart {
            texture_id: 7,
            verts: [NetworkVertex { pos: [1.0, 2.0, 3.0], ..Default::default() }; 3],
        });
        n.bbox.set([0.0, 1.0, 2.0, 16.0, 9.0, 18.0]);

        n.translate_world(256, 256);

        let t = n.transform.borrow();
        assert_eq!(t.trans_scale, [48.0 + 4096.0, 5.0, 64.0 + 4096.0, 1.0]);
        assert_eq!(t.flags & 1, 1);
        for (i, v) in n.vertices.borrow().iter().enumerate() {
            assert_eq!(v.pos, [16.0 * i as f32 + 4096.0, 3.0, 8.0 + i as f32 + 4096.0]);
        }
        let parts = n.add_on_parts.borrow();
        assert_eq!(parts[0].verts[2].pos, [4097.0, 2.0, 4099.0]);
        assert_eq!(parts[0].texture_id, 7);
        assert_eq!(n.bbox.get(), [4096.0, 1.0, 4098.0, 4112.0, 9.0, 4114.0]);
    }

    #[test]
    fn network_body_resets_the_manager_box_of_its_base() {
        let n = NetworkOccupant::default();
        let base = Rc::new(::av_lib::occupant::Occupant::new());
        base.set_occupant_manager_b_box(&[3, 4, 5, 6]);
        *n.occupant_base.borrow_mut() = Some(base.clone());
        n.translate_world(256, 256);
        let mut b = [0u8; 4];
        assert!(!base.get_occupant_manager_b_box(&mut b));
    }

    #[test]
    fn negative_shift_moves_back() {
        let n = NetworkOccupant::default();
        n.bbox.set([4096.0, 0.0, 4096.0, 4112.0, 0.0, 4112.0]);
        n.translate_world(-256, -256);
        assert_eq!(n.bbox.get(), [0.0, 0.0, 0.0, 16.0, 0.0, 16.0]);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;
    use crate::network_occupant_com::NetworkOccupantCom;
    use av_testkit::RamSegment;

    fn assert_send_sync<T: Send + Sync>() {}

    /// Runs a typed reader inside `Serializable::read` so the test sees its `Result`.
    struct ReadProbe {
        com: Rc<NetworkOccupantCom>,
        out: RefCell<Option<Result<bool, LoadError>>>,
    }
    impl Object for ReadProbe {}
    impl Serializable for ReadProbe {
        fn write(&self, _s: &dyn OStream) -> bool {
            false
        }
        fn read(&self, s: &dyn IStream) -> bool {
            *self.out.borrow_mut() = Some(self.com.net.read_checked(&*self.com, s));
            true
        }
        fn get_gzclsid(&self) -> u32 {
            0
        }
    }

    fn probe(seg: &RamSegment, bytes: Vec<u8>) -> Result<bool, LoadError> {
        seg.set_record(1, 2, 3, bytes);
        let p = ReadProbe { com: NetworkOccupantCom::new(), out: RefCell::new(None) };
        seg.read(&p, 1, 2, 3);
        p.out.take().expect("probe ran")
    }

    /// An occupant with every saved field set to a distinct value (opaque vertices: the reader forces alpha 255).
    fn filled() -> Rc<NetworkOccupantCom> {
        let c = NetworkOccupantCom::new();
        let n = &c.net;
        {
            let mut st = n.st.borrow_mut();
            st.under_texture = 0x1234;
            st.variation = 3;
            st.cost_of_demolition = -77;
        }
        n.piece_id.set(0x400);
        n.rotation_and_flip.set(2);
        n.bbox.set([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        n.network_flag.set(0x600_0000 | 0x10);
        n.path_id_override.set(0);
        for (i, v) in n.vertices.borrow_mut().iter_mut().enumerate() {
            v.pos = [i as f32, 1.0, 2.0];
            v.color = [1, 2, 3, 0xff];
            v.uv = [0.25, 0.5];
        }
        let part = |tex: u32| AddOnPart {
            texture_id: tex,
            verts: [NetworkVertex { pos: [1.0, 2.0, 3.0], color: [9, 8, 7, 0xff], uv: [0.5, 0.5] }; 3],
        };
        *n.add_on_parts.borrow_mut() = vec![part(0xabcd_1234), part(0xabcd_1235), part(0xabcd_1236)];
        c
    }

    #[test]
    fn network_occupant_state_is_send_sync() {
        assert_send_sync::<NetworkOccupantState>();
    }

    /// A constructed occupant has the zeroed state the original constructor leaves.
    #[test]
    fn constructed_state_is_zero() {
        let n = NetworkOccupant::new_rc();
        n.construct();
        assert_eq!(*n.st.borrow(), NetworkOccupantState::default());
    }

    /// Versions below 4 are `UnsupportedVersion`, and nothing else is read.
    #[test]
    fn read_checked_reports_old_versions() {
        let seg = RamSegment::new();
        for ver in [0u16, 3] {
            assert_eq!(
                probe(&seg, ver.to_le_bytes().to_vec()),
                Err(LoadError::UnsupportedVersion { expected: 8, got: u32::from(ver) })
            );
        }
    }

    /// A saved add-on count past the limit is `CountExceedsLimit`.
    #[test]
    fn corrupt_add_on_count_is_count_exceeds_limit() {
        let seg = RamSegment::new();
        let c = filled();
        assert!(seg.write(&*c, 1, 2, 3));
        let mut rec = seg.record(1, 2, 3).unwrap();
        let mut needle = 3u32.to_le_bytes().to_vec();
        needle.extend_from_slice(&0xabcd_1234u32.to_le_bytes());
        let at = rec.windows(8).position(|w| w == needle.as_slice()).expect("add-on count in record");
        rec[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        let got = probe(&seg, rec);
        assert!(matches!(got, Err(LoadError::CountExceedsLimit { count: u32::MAX, .. })), "{got:?}");
    }

    /// A record cut short never panics and the plain read is false.
    #[test]
    fn truncated_record_is_refused() {
        let seg = RamSegment::new();
        let c = filled();
        assert!(seg.write(&*c, 1, 2, 3));
        let full = seg.record(1, 2, 3).unwrap();
        for cut in [3, full.len() / 2, full.len() - 1] {
            seg.set_record(1, 2, 3, full[..cut].to_vec());
            assert!(!seg.read(&*NetworkOccupantCom::new(), 1, 2, 3), "cut {cut}");
        }
    }

    /// Save, load, save gives the same bytes, and every saved field lands in the loaded occupant.
    #[test]
    fn save_load_save_is_byte_identical() {
        let seg = RamSegment::new();
        let c = filled();
        assert!(seg.write(&*c, 1, 2, 3));
        let first = seg.record(1, 2, 3).unwrap();
        let b = NetworkOccupantCom::new();
        assert!(seg.read(&*b, 1, 2, 3));
        assert_eq!(*b.net.st.borrow(), *c.net.st.borrow());
        assert_eq!(b.net.piece_id.get(), 0x400);
        assert_eq!(b.net.rotation_and_flip.get(), 2);
        assert_eq!(b.net.bbox.get(), [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(b.net.add_on_parts.borrow().len(), 3);
        assert!(seg.write(&*b, 4, 5, 6));
        assert_eq!(seg.record(4, 5, 6).unwrap(), first);
    }
}
