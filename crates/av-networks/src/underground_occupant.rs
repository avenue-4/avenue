//! The underground network piece (pipe or subway). It holds its trench, four walls, highlight, piece, model matrix, cell and terrain heights, and its own fields follow the base network occupant's fields.
//! As in `network_occupant_with_pre_built_model.rs`, the struct keeps only its own fields. The base network occupant, occupant and 3D model instance state, and the virtual calls made on `this`, go through [`UndergroundOccupantHost`], which the full pipe and subway objects implement.

use framework::object::RoleLookup as _;

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_scene3d::packed_render_state::PackedRenderStateBits;
use av_iface::*;

use crate::network_model::VfV3fC4ubT2f;
use crate::network_occupant::{self as no, DrawAttributes, NetworkDrawContext, NetworkOccupant, NetworkVertex};
use crate::thread_state::THREAD_STATE;
use crate::underground_connection_occupant::UndergroundOccupantVirtuals;
use crate::underground_network_tool::{IID_UNDERGROUND_OCCUPANT, UndergroundNetworkTool};
use framework::cast::*;

/// The interface lookup: for the network-occupant interface, returns `this`.
pub const IID_NETWORK_OCCUPANT_A821EF94: u32 = 0xa821_ef94;
/// Interface ID that the demolition filter by networks checks.
pub const IID_UNDERGROUND_A9764C8C: u32 = 0xa976_4c8c;
/// `GetZipperPieceType`: only the network whose type field is -904513713 has a zipper piece.
pub const IID_ZIPPER_NETWORK: u32 = 0xca16_374f;
/// Key of the trench and wall textures (`0x891b0e1a7ab50e44`), set up in `Init`.
pub const UNDERGROUND_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const UNDERGROUND_TEXTURE_GROUP: u32 = 0x891b_0e1a;
/// `ChangeZoomLevel`: the texture group taken from the texture-resource-id-to-info map.
pub const ZOOM_TEXTURE_GROUP: u32 = 0x1abe_787d;
/// `PostOccupantMessage`: the occupant messages passed on, and what each one becomes.
pub const MSG_OCCUPANT_99EF1142: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_99EF1143: u32 = <msg::OccupantRemoved as MessageId>::ID;
pub const MSG_UNDERGROUND_8B87A974: u32 = 0x8b87_a974;
pub const MSG_UNDERGROUND_8B87A975: u32 = 0x8b87_a975;
/// Piece type field that `ComputeModelYPosition` and `GetHookupData` handle.
pub const PIECE_200: i32 = 0x200;
pub const PIECE_300: i32 = 0x300;
pub const PIECE_800: i32 = 0x800;
pub const PIECE_A00: i32 = 0xa00;
pub const PIECE_1400: i32 = 0x1400;
pub const PIECE_4B00: i32 = 0x4b00;
pub const PIECE_14E00: i32 = 0x14e00;
/// `CreateUndergroundModel`: the ready-made model {0x5ad0e817, 0xbadb57f1, …} is requested as a 3D resource model (`0x9ad0e7e3`) from the resource manager.
pub const UNDERGROUND_MODEL_TYPE: u32 = 0x5ad0_e817;
pub const UNDERGROUND_MODEL_GROUP: u32 = 0xbadb_57f1;
pub const IID_UNDERGROUND_RES_MODEL: u32 = 0x9ad0_e7e3;

/// Cell offset (dx, dz) of the neighbouring cell across each edge.
pub const EDGE_TO_CELL_OFFSET: [[i32; 2]; 4] = [[-1, 0], [0, -1], [1, 0], [0, 1]];
/// Texture U and V coordinate tables.
pub const K_TEXTURE_U: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
pub const K_TEXTURE_V: [f32; 4] = [0.0, 1.0, 1.0, 0.0];
const IDENTITY4: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

thread_local! {
    /// Packed render state for the trench.
    pub static TRENCH_PACKED_RENDER_STATE: Cell<PackedRenderStateBits> = Cell::new(PackedRenderStateBits::default());
    /// Packed render state for the highlight.
    pub static HIGHLIGHT_PACKED_RENDER_STATE: Cell<PackedRenderStateBits> = Cell::new(PackedRenderStateBits::default());
}

/// Custom geometry info table (0x21c bytes). The pipe and subway each have their own. Fields are named after their layout offsets.
/// Each table pointer becomes a `Vec` whose length is its matching count field; a null pointer becomes the empty `Vec`. Some unused fields are not carried over.
#[derive(Clone, Debug, Default)]
pub struct CustomGeometryInfo {
    /// The straight piece's vertices. The subway's zipper pieces are in `zipper_piece_verts_b` and
    /// `zipper_piece_verts_a` (null in the pipe).
    pub straight_piece_verts: Vec<VfV3fC4ubT2f>,
    pub zipper_piece_verts_b: Vec<VfV3fC4ubT2f>,
    pub zipper_piece_verts_a: Vec<VfV3fC4ubT2f>,
    pub straight_piece_edge0_vert_indices: Vec<i32>,
    pub straight_piece_edge1_vert_indices: Vec<i32>,
    pub straight_piece_edge_distance_percentages: Vec<f32>,
    pub straight_cap_top_verts: Vec<VfV3fC4ubT2f>,
    pub straight_cap_end_verts: Vec<VfV3fC4ubT2f>,
    pub diagonal_piece_edge1_vert_indices: Vec<i32>,
    pub diagonal_cap_top_verts: Vec<VfV3fC4ubT2f>,
    pub diagonal_cap_end_verts: Vec<VfV3fC4ubT2f>,
    pub diagonal_cap_edge0_vert_indices: Vec<i32>,
    /// The piece textures (20-byte records, the ID in the first u32), in the original's order:
    /// `tex[(off - 0xf0) / 0x14]`.
    pub tex: [u32; 15],
    /// The section's vertices (`VfV3fC4ubT2f`, 0x18 bytes: Init reads x and z).
    pub section_verts: Vec<VfV3fC4ubT2f>,
    /// The indices into `section_verts` of the start and end of each segment.
    pub segment_start_indices: Vec<i32>,
    pub segment_end_indices: Vec<i32>,
    /// Init writes [0] = 1 and [1 + i].
    pub start_fractions: Vec<f32>,
    /// Init writes [4] = 1 (fixed offset 0x10) and [n - 2 - i].
    pub end_fractions: Vec<f32>,
    /// The number of segments.
    pub segment_count: i32,
    /// The walls' texture (see `wall_texture`); the trench's texture (see `trench_texture`).
    pub wall_texture_id: u32,
    pub trench_texture_id: u32,
}

impl CustomGeometryInfo {
    /// The texture ID of the record at `off`. The valid offsets are the wall texture ID
    /// (`wall_texture_id`), the trench texture ID (`trench_texture_id`), and the piece records,
    /// which are 0x14 apart.
    pub fn tex_at(&self, off: usize) -> u32 {
        match off {
            0xc8 => self.wall_texture_id,
            0xdc => self.trench_texture_id,
            _ => self.tex[(off - 0xf0) / 0x14],
        }
    }
}

/// The pointer in `geometry`. The object is of the subclass, which returns it from
/// `get_custom_geometry_info`.
pub type CustomGeometryRef = Rc<RefCell<CustomGeometryInfo>>;

/// What the bodies here read from the base and the full object: fields of
/// `NetworkOccupant`, the occupant subobject, the model instance subobject,
/// non-virtual calls to the base, and the virtual methods called on the object itself.
/// The full object implements them; the tests use a fake.
pub trait UndergroundOccupantHost {
    /// The object's own fields (from `wall_texture` on).
    fn underground(&self) -> &UndergroundOccupant;
    /// The base `NetworkOccupant` (its vertices, piece, rotation and box).
    fn network(&self) -> &NetworkOccupant;
    /// The same object as the hooks of its NetworkOccupant base.
    fn network_hooks(&self) -> &dyn crate::network_occupant::NetworkOccupantVirtuals;
    /// The draw attributes (`DrawAttributes`, 20 bytes) of the model instance subobject: Write and
    /// Read use the first two bytes (word 0) and the float in word 4.
    fn draw_attributes(&self) -> DrawAttributes;
    fn set_draw_attributes(&self, a: DrawAttributes);
    /// Whether the occupant is initialised (const).
    fn is_initialized(&self) -> bool;
    /// Returns the occupant's flags (const).
    fn occupant_flags(&self) -> u32;
    /// Posts an occupant message with a type and a data word. Called directly, not through virtual dispatch.
    fn occupant_post_message(&self, msg_type: u32, data_word: u32);
    /// `this + vtbl[-3]`: o ModelInstanceInterface (base virtual) do objeto.
    fn as_model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>>;
    fn add_ref(&self) -> u32;
    /// Constructs the base network occupant.
    fn network_construct(&self);
    /// Initialises the base network occupant. Called directly, not through virtual dispatch.
    fn network_init(&self) -> bool;
    /// Base initialisation from a set of vertex positions. Called directly, not through virtual dispatch.
    fn network_init_verts(&self, verts: &[[f32; 3]; 4]) -> bool;
    /// Shuts down the base network occupant. Called directly, not through virtual dispatch.
    fn network_shutdown(&self) -> bool;
    /// Writes the base network occupant to a stream. Called directly, not through virtual dispatch.
    fn network_write(&self, s: &dyn OStream) -> bool;
    fn network_read(&self, s: &dyn IStream) -> bool;
    fn has_network_flag(&self, f: u32) -> bool;
    /// Model instance offset, overridden by the pipe and subway occupants.
    fn get_model_instance_offset(&self) -> u32;
    /// `this + 8` (o subobjeto Occupant) como o dono do modelo (ModelInstanceInterface slot 4).
    fn occupant_unknown(&self) -> Rc<dyn Object>;
    fn get_rotation(&self) -> i32;
    fn get_flip(&self) -> bool;
    /// Network flag. Not overridden here, so the base value is used.
    fn get_network_flag(&self) -> u32;
    /// In the full object, the override is [`UndergroundOccupant::set_network_flag`].
    fn set_network_flag(&self, f: u32);
    /// In the full object, the override is [`UndergroundOccupant::clear_network_flag`].
    fn clear_network_flag(&self, f: u32);
    /// Writes the occupant's position into the output array.
    fn get_position(&self, out: &mut [f32; 3]);
    fn compute_bounding_box(&self, mn: &mut [f32; 3], mx: &mut [f32; 3]);
    fn get_gziid(&self) -> u32;
    fn create_underground_model(&self, rotation: i32, flip: bool, b: bool);
    fn get_hookup_data(&self, y: &mut f32, is_flagged: &mut bool, edge: i32);
    fn get_zipper_candidate_count(&self, other: &dyn UndergroundOccupantHost, edge: i32, depth: i32) -> i32;
    /// Pure virtual method: the subclass's `CustomGeometryInfo`.
    fn get_custom_geometry_info(&self) -> Option<CustomGeometryRef>;
    /// Pure virtual: returns the network type of the subclass (pipe or subway).
    fn get_network_type(&self) -> u32;
    /// Returns the draw color as a three-component vector, by value.
    fn get_draw_color(&self) -> [f32; 3];
    fn get_current_texture_bindings(
        &self,
        a: &mut Option<Rc<TextureBindingRef>>,
        b: &mut Option<Rc<TextureBindingRef>>,
    );
    /// Finds the underground occupant at the given cell for the given interface. The result is seen as the `dyn UndergroundOccupantVirtuals` trait object, because the interface query yields that type. Only the full object reaches its host, so use [`find_underground_host`] for that. The drop replaces the release.
    fn find_underground_occupant(&self, x: i32, z: i32, iid: u32) -> Option<Rc<dyn UndergroundOccupantHost>>;
    /// Returns whether an underground connection occupant is found. The found object is already released. See [`find_underground_connection`].
    fn find_underground_connection_occupant(&self, x: i32, z: i32, kind: u32) -> bool;
    /// O UndergroundOccupant* achado, como host (o objeto completo conhece as subclasses).
    fn underground_host_of(&self, n: &Rc<dyn UndergroundOccupantVirtuals>) -> Option<Rc<dyn UndergroundOccupantHost>>;
}

/// Finds the underground occupant and views the result as a host.
pub fn find_underground_host(
    this: &dyn UndergroundOccupantHost,
    x: i32,
    z: i32,
    iid: u32,
) -> Option<Rc<dyn UndergroundOccupantHost>> {
    UndergroundNetworkTool::find_underground_occupant(x, z, iid).and_then(|n| this.underground_host_of(&n))
}

/// Checks for an underground connection occupant. The found object is released right away.
pub fn find_underground_connection(x: i32, z: i32, kind: u32) -> bool {
    UndergroundNetworkTool::find_underground_connection_occupant(x, z, kind).is_some()
}

/// The `DrawContext` that Draw uses, beyond what [`NetworkDrawContext`] already has.
pub trait UndergroundDrawContext: NetworkDrawContext {
    /// The pass (0: trench and walls; 1: piece and model).
    fn pass(&self) -> i32;
    /// Draws primitives from vertices in position, colour and texture-coordinate format (three floats for position, four bytes for colour, two floats for texture coordinates).
    fn draw_prims_v3f(&mut self, prim: u32, format: u32, count: u32, verts: &[VfV3fC4ubT2f]);
    /// Sets the shade vector.
    fn set_shade(&mut self, c: &[f32; 3]);
    /// Sets the model transform matrix.
    fn set_model_transform(&mut self, m: &[f32; 16]);
    /// Sets the render state from a material and draw attributes, using the material pointer taken from the mesh's material at index i.
    fn set_render_state_material(&mut self, mat: *mut Material, attrs: &[u32; 5]);
    /// Turns cull-face on or off.
    fn enable_cull_face_flag(&mut self, on: bool);
    /// Renders the mesh, passing it as a pointer obtained from the mesh-and-material's `Mesh(i)` accessor.
    fn render_mesh(&mut self, mesh: *mut ModelMesh);
}

/// `UndergroundOccupant`: the fields from `wall_texture` on (size 0x358).
pub struct UndergroundOccupant {
    /// The texture of the walls.
    pub wall_texture: RefCell<Option<Rc<TextureBindingRef>>>,
    /// Plain-data state, see [`UndergroundOccupantState`].
    pub(crate) st: RefCell<UndergroundOccupantState>,
    /// The four walls, each a list of `VfV3fC4ubT2f`.
    pub walls: RefCell<[Vec<VfV3fC4ubT2f>; 4]>,
    /// The texture of the trench.
    pub trench_texture: RefCell<Option<Rc<TextureBindingRef>>>,
    /// The trench's vertices.
    pub trench: RefCell<Vec<VfV3fC4ubT2f>>,
    /// The vertices of the highlight.
    pub highlight: RefCell<Vec<VfV3fC4ubT2f>>,
    /// Six texture bindings. Shutdown releases them; Init clears them without releasing them.
    pub textures: RefCell<[Option<Rc<TextureBindingRef>>; 6]>,
    /// The piece, which has two textures.
    pub piece: RefCell<Vec<VfV3fC4ubT2f>>,
    pub piece2: RefCell<Vec<VfV3fC4ubT2f>>,
    /// The model, a 3D model instance.
    pub model: RefCell<Option<Rc<dyn ModelInstanceInterface>>>,
    /// The custom geometry info.
    pub geometry: RefCell<Option<CustomGeometryRef>>,
}

/// Plain-data state of [`UndergroundOccupant`], kept behind one `RefCell` (`Send + Sync`, no handles).
#[derive(Clone, Debug)]
pub(crate) struct UndergroundOccupantState {
    /// How many of the walls in `walls` Draw draws.
    pub(crate) wall_count: u32,
    /// The transform, a 4x4 matrix stored row by row.
    pub(crate) transform: [f32; 16],
    /// The cell.
    pub(crate) cell_x: i32,
    pub(crate) cell_z: i32,
    /// Three boolean flags, each written as a bool.
    pub(crate) quad_flip_328: bool,
    pub(crate) tri_a_329: bool,
    pub(crate) tri_b_32a: bool,
    /// The terrain heights at the four corners.
    pub(crate) terrain_heights: [f32; 4],
    /// The height of the model.
    pub(crate) model_y: f32,
    /// A flag that Draw clears. A flag that makes the model get rebuilt on the next Draw.
    pub(crate) dirty_340: bool,
    pub(crate) needs_rebuild: bool,
    pub(crate) model_built_342: bool,
    /// The network's IID, set during Init.
    pub(crate) gziid: u32,
    pub(crate) value_348: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<UndergroundOccupantState>();
};

impl UndergroundOccupant {
    #[inline]
    pub(crate) fn wall_count_get(&self) -> u32 {
        self.st.borrow().wall_count
    }
    #[inline]
    pub(crate) fn wall_count_set(&self, v: u32) {
        self.st.borrow_mut().wall_count = v;
    }
    #[inline]
    pub(crate) fn transform_get(&self) -> [f32; 16] {
        self.st.borrow().transform
    }
    #[inline]
    pub(crate) fn transform_set(&self, v: [f32; 16]) {
        self.st.borrow_mut().transform = v;
    }
    #[inline]
    pub(crate) fn cell_x_get(&self) -> i32 {
        self.st.borrow().cell_x
    }
    #[inline]
    pub(crate) fn cell_x_set(&self, v: i32) {
        self.st.borrow_mut().cell_x = v;
    }
    #[inline]
    pub(crate) fn cell_z_get(&self) -> i32 {
        self.st.borrow().cell_z
    }
    #[inline]
    pub(crate) fn cell_z_set(&self, v: i32) {
        self.st.borrow_mut().cell_z = v;
    }
    #[inline]
    pub(crate) fn quad_flip_328_get(&self) -> bool {
        self.st.borrow().quad_flip_328
    }
    #[inline]
    pub(crate) fn quad_flip_328_set(&self, v: bool) {
        self.st.borrow_mut().quad_flip_328 = v;
    }
    #[inline]
    pub(crate) fn tri_a_329_get(&self) -> bool {
        self.st.borrow().tri_a_329
    }
    #[inline]
    pub(crate) fn tri_a_329_set(&self, v: bool) {
        self.st.borrow_mut().tri_a_329 = v;
    }
    #[inline]
    pub(crate) fn tri_b_32a_get(&self) -> bool {
        self.st.borrow().tri_b_32a
    }
    #[inline]
    pub(crate) fn tri_b_32a_set(&self, v: bool) {
        self.st.borrow_mut().tri_b_32a = v;
    }
    #[inline]
    pub(crate) fn terrain_heights_get(&self) -> [f32; 4] {
        self.st.borrow().terrain_heights
    }
    #[inline]
    pub(crate) fn terrain_heights_set(&self, v: [f32; 4]) {
        self.st.borrow_mut().terrain_heights = v;
    }
    #[inline]
    pub(crate) fn model_y_get(&self) -> f32 {
        self.st.borrow().model_y
    }
    #[inline]
    pub(crate) fn model_y_set(&self, v: f32) {
        self.st.borrow_mut().model_y = v;
    }
    #[inline]
    pub(crate) fn dirty_340_get(&self) -> bool {
        self.st.borrow().dirty_340
    }
    #[inline]
    pub(crate) fn dirty_340_set(&self, v: bool) {
        self.st.borrow_mut().dirty_340 = v;
    }
    #[inline]
    pub(crate) fn needs_rebuild_get(&self) -> bool {
        self.st.borrow().needs_rebuild
    }
    #[inline]
    pub(crate) fn needs_rebuild_set(&self, v: bool) {
        self.st.borrow_mut().needs_rebuild = v;
    }
    #[inline]
    pub(crate) fn model_built_342_get(&self) -> bool {
        self.st.borrow().model_built_342
    }
    #[inline]
    pub(crate) fn model_built_342_set(&self, v: bool) {
        self.st.borrow_mut().model_built_342 = v;
    }
    #[inline]
    pub(crate) fn gziid_get(&self) -> u32 {
        self.st.borrow().gziid
    }
    #[inline]
    pub(crate) fn gziid_set(&self, v: u32) {
        self.st.borrow_mut().gziid = v;
    }
    #[inline]
    pub(crate) fn value_348_get(&self) -> u32 {
        self.st.borrow().value_348
    }
    #[inline]
    pub(crate) fn value_348_set(&self, v: u32) {
        self.st.borrow_mut().value_348 = v;
    }
}

impl Default for UndergroundOccupant {
    fn default() -> Self {
        Self::new()
    }
}

/// Drop releases the owned buffers and back walls in a fixed order, then runs the base occupant's cleanup. The order is not observable, since the vectors are simply freed.
impl Drop for UndergroundOccupant {
    fn drop(&mut self) {
        self.piece2.get_mut().clear();
        self.piece.get_mut().clear();
        self.highlight.get_mut().clear();
        self.trench.get_mut().clear();
        for w in self.walls.get_mut().iter_mut().rev() {
            w.clear();
        }
    }
}

/// `**binding`: a primeira textura do driver de um TextureBindingRef (o do av_scene3d).
fn binding_texture(b: &TextureBindingRef) -> u32 {
    b.texture(0)
}

/// Calls `GetDrawContext()` on the renderer through its tenth vtable entry; the return value is not read. The renderer is held as an `Rc<dyn Render3DInterface>`.
fn renderer_slot_10(r: &dyn av_iface::Render3DInterface) {
    let _ = r.get_draw_context();
}

/// `minss`: `a < b ? a : b` (the second operand when there is NaN).
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

/// Writes the bool as a single `u8` byte.
fn write_bool(s: &dyn OStream, b: bool) {
    s.set_uint8(u8::from(b));
}

/// operator>>(IStream&, bool&): `GetUint8`, != 0.
fn read_bool(s: &dyn IStream) -> bool {
    let mut b = 0u8;
    s.get_uint8(&mut b);
    b != 0
}

/// Reads the 4x4 matrix as 16 consecutive `f32` values, one at a time.
pub fn read_matrix4(s: &dyn IStream, m: &mut [f32; 16]) {
    for v in m.iter_mut() {
        s.get_float32(v);
    }
}

/// Writes the 4x4 matrix as 16 consecutive `f32` values, one at a time.
pub fn write_matrix4(s: &dyn OStream, m: &[f32; 16]) {
    for &v in m {
        s.set_float32(v);
    }
}

/// Same body as [`crate::underground_connection_occupant::write_to_stream`].
pub fn write_to_stream(os: &dyn OStream, v: &[VfV3fC4ubT2f]) {
    crate::underground_connection_occupant::write_to_stream(os, v);
}

/// Same body as [`crate::underground_connection_occupant::read_from_stream`].
pub fn read_from_stream(is: &dyn IStream, v: &mut Vec<VfV3fC4ubT2f>) {
    crate::underground_connection_occupant::read_from_stream(is, v);
}

/// Does nothing without a renderer. Otherwise it calls the renderer's draw-context accessor and sets up the three packed render states: trench, piece and highlight.
pub fn setup_packed_render_state() {
    let Some(r) = ctx().try_renderer() else { return };
    renderer_slot_10(&*r);
    let mut s = PackedRenderStateBits::default();
    s.pack_render_state(true, true, true, false, false, 1, false, 3, -1, -1, -1, -1.0, 1, -1);
    TRENCH_PACKED_RENDER_STATE.with(|c| c.set(s));
    let mut s = PackedRenderStateBits::default();
    s.pack_render_state(true, true, true, false, true, 1, false, 3, 4, 5, -1, -1.0, 1, -1);
    THREAD_STATE.with(|tls| tls.underground_occupant_m_piece_packed_render_state.set(s));
    let mut s = PackedRenderStateBits::default();
    s.pack_render_state(true, true, true, false, true, 0, false, 3, 4, 5, -1, -1.0, 1, -1);
    HIGHLIGHT_PACKED_RENDER_STATE.with(|c| c.set(s));
}

/// Runs only once; later calls return false. Sets up the packed render state and, if the base has not started, runs the base static init.
pub fn static_init() -> bool {
    if THREAD_STATE.with(|tls| Cell::get(&tls.sb_pieces_inited)) {
        return false;
    }
    THREAD_STATE.with(|tls| tls.sb_pieces_inited.set(true));
    setup_packed_render_state();
    if no::INITED.with(Cell::get) {
        return true;
    }
    no::static_init()
}

/// Stores the piece depth, the use-depth flag and the piece intersection height.
pub fn set_tuning_params(depth: f32, use_depth: bool, intersection_height: f32) {
    THREAD_STATE.with(|tls| tls.k_piece_depth.set(depth));
    THREAD_STATE.with(|tls| tls.k_use_piece_depth.set(use_depth));
    THREAD_STATE.with(|tls| tls.k_piece_intersection_height.set(intersection_height));
}

/// Sets the shared current zoom from the zoom field of the context. Then, in the order of the base's texture-resource map, releases each binding and asks the factory for a new one with {0x7ab50e44, 0x1abe787d, ID + zoom}.
pub fn change_zoom_level(ctx: &dyn NetworkDrawContext) {
    let zoom = ctx.zoom();
    no::CUR_ZOOM.with(|z| z.set(zoom));
    no::TEX_RES_ID_TO_INFO_MAP.with(|m| {
        for (&id, binding) in m.borrow_mut().iter_mut() {
            if binding.is_some() {
                drop(binding.take());
            }
            let key = PersistResourceKey {
                type_id: UNDERGROUND_TEXTURE_TYPE,
                group_id: ZOOM_TEXTURE_GROUP,
                instance_id: id.wrapping_add(zoom.cast_unsigned()),
            };
            let f = no::TEXTURE_BINDING_FACTORY.with(|f| f.borrow().clone());
            *binding = f.expect("cSC4NetworkOccupant::spTextureBindingFactory").get_binding_by_key(&key);
        }
    });
}

impl UndergroundOccupant {
    /// Own fields start zeroed (331 bytes: empty vectors and null bindings), with the transform matrix set to identity. Trailing fields that the constructor never sets are zero here as well.
    pub fn new() -> Self {
        Self {
            wall_texture: RefCell::new(None),
            st: RefCell::new(UndergroundOccupantState {
                wall_count: 0,
                transform: IDENTITY4,
                cell_x: 0,
                cell_z: 0,
                quad_flip_328: false,
                tri_a_329: false,
                tri_b_32a: false,
                terrain_heights: [0.0; 4],
                model_y: 0.0,
                dirty_340: false,
                needs_rebuild: false,
                model_built_342: false,
                gziid: 0,
                value_348: 0,
            }),

            walls: RefCell::new(Default::default()),
            trench_texture: RefCell::new(None),
            trench: RefCell::new(Vec::new()),
            highlight: RefCell::new(Vec::new()),
            textures: RefCell::new(Default::default()),
            piece: RefCell::new(Vec::new()),
            piece2: RefCell::new(Vec::new()),
            model: RefCell::new(None),
            geometry: RefCell::new(None),
        }
    }

    /// Runs the base occupant constructor, zeroes the 20-byte draw attributes, and sets the own fields as [`Self::new`] does.
    pub fn construct(&self, this: &dyn UndergroundOccupantHost) {
        this.network_construct();
        this.set_draw_attributes([0; 5]);
        self.wall_texture.replace(None);
        self.wall_count_set(0);
        for w in self.walls.borrow_mut().iter_mut() {
            w.clear();
        }
        self.trench_texture.replace(None);
        self.trench.borrow_mut().clear();
        self.highlight.borrow_mut().clear();
        *self.textures.borrow_mut() = Default::default();
        self.piece.borrow_mut().clear();
        self.piece2.borrow_mut().clear();
        self.transform_set(IDENTITY4);
        self.cell_x_set(0);
        self.cell_z_set(0);
        self.model.replace(None);
        self.quad_flip_328_set(false);
        self.tri_a_329_set(false);
        self.tri_b_32a_set(false);
        self.dirty_340_set(false);
        self.needs_rebuild_set(false);
        self.model_built_342_set(false);
        self.gziid_set(0);
        self.value_348_set(0);
    }

    /// Intentionally empty.
    pub fn add_model(&self, _exemplar: Option<&Rc<dyn ResExemplarInterface>>, _offset: &[f32; 3], _rot: u8) {}

    /// Placed when bit 1 of the flags is set and either a model or a custom geometry info is present.
    pub fn is_placed(&self, this: &dyn UndergroundOccupantHost) -> bool {
        if this.occupant_flags() & 1 == 0 {
            return false;
        }
        if self.model.borrow().is_some() {
            return true;
        }
        self.geometry.borrow().is_some()
    }

    /// Runs static init if needed. If already started, returns true. Otherwise runs the base init and stores the host's geometry lookup in the custom geometry field.
    pub fn init(&self, this: &dyn UndergroundOccupantHost) -> bool {
        if !THREAD_STATE.with(|tls| Cell::get(&tls.sb_pieces_inited)) {
            static_init();
        }
        if this.is_initialized() {
            return true;
        }
        this.network_init();
        let g = this.get_custom_geometry_info();
        *self.geometry.borrow_mut() = g;
        true
    }

    /// Computes the distance between consecutive points as the square root of dz*dz + dx*dx. Each fraction is d[i+1] / (d[n-1-i] + d[i+1]).
    pub fn init_with_geometry(
        &self,
        this: &dyn UndergroundOccupantHost,
        verts: &[[f32; 3]; 4],
        gziid: u32,
        info: Option<CustomGeometryRef>,
    ) -> bool {
        if !THREAD_STATE.with(|tls| Cell::get(&tls.sb_pieces_inited)) {
            static_init();
        }
        if this.is_initialized() {
            return true;
        }
        self.gziid_set(gziid);
        *self.geometry.borrow_mut() = info;
        self.terrain_heights_set([verts[0][1], verts[1][1], verts[2][1], verts[3][1]]);
        this.network_init_verts(verts);
        {
            let mut v = this.network().vertices.borrow_mut();
            for (i, vi) in v.iter_mut().enumerate() {
                vi.uv = [K_TEXTURE_U[i], K_TEXTURE_V[i]];
            }
        }
        let mut p = [0f32; 3];
        this.get_position(&mut p);
        let (mut cx, mut cz) = (self.cell_x_get(), self.cell_z_get());
        ctx().city().position_to_cell(p[0], p[2], &mut cx, &mut cz);
        self.cell_x_set(cx);
        self.cell_z_set(cz);
        self.transform_set(IDENTITY4);
        self.quad_flip_328_set(false);
        self.tri_a_329_set(false);
        self.tri_b_32a_set(false);
        let g = this.get_custom_geometry_info();
        *self.geometry.borrow_mut() = g.clone();
        let g = g.expect("tCustomGeometryInfo (slot 121; null brings the original down)");
        // Gets bindings from the texture binding factory for the trench and the walls.
        let factory = ctx().texture_binding_factory();
        let (t_trench, t_wall) = {
            let g = g.borrow();
            (g.trench_texture_id, g.wall_texture_id)
        };
        let key = |id: u32| PersistResourceKey {
            type_id: UNDERGROUND_TEXTURE_TYPE,
            group_id: UNDERGROUND_TEXTURE_GROUP,
            instance_id: id,
        };
        *self.trench_texture.borrow_mut() = factory.get_binding_by_key(&key(t_trench));
        *self.wall_texture.borrow_mut() = factory.get_binding_by_key(&key(t_wall));
        // Resets all six texture bindings to empty without an explicit release; dropping the old
        // values does that here.
        *self.textures.borrow_mut() = Default::default();
        for w in self.walls.borrow_mut().iter_mut() {
            w.clear();
        }
        self.wall_count_set(0);
        self.trench.borrow_mut().clear();
        self.highlight.borrow_mut().clear();
        self.piece.borrow_mut().clear();
        self.piece2.borrow_mut().clear();
        self.dirty_340_set(false);
        self.needs_rebuild_set(false);
        self.compute_own_bounding_box(this);
        let mut g = g.borrow_mut();
        let n = g.segment_count;
        let mut d = vec![0f32; n.max(0).wrap::<usize>()];
        for (i, di) in d.iter_mut().enumerate() {
            let a = g.section_verts[g.segment_start_indices[i].wrap::<usize>()];
            let b = g.section_verts[g.segment_end_indices[i].wrap::<usize>()];
            let dx = a.x - b.x;
            let dz = a.z - b.z;
            *di = (dx * dx + dz * dz).sqrt();
        }
        g.start_fractions[0] = 1.0;
        g.end_fractions[4] = 1.0;
        if n >= 2 {
            let n = n.wrap::<usize>();
            for i in 0..n - 1 {
                let r = d[i + 1] / (d[n - 1 - i] + d[i + 1]);
                g.start_fractions[1 + i] = r;
                g.end_fractions[n - 2 - i] = r;
            }
        }
        true
    }

    /// `this->ComputeBoundingBox(this + 0x170, this + 0x17c)` (slot 99): a caixa na base.
    fn compute_own_bounding_box(&self, this: &dyn UndergroundOccupantHost) {
        let b = this.network().bbox.get();
        let mut mn = [b[0], b[1], b[2]];
        let mut mx = [b[3], b[4], b[5]];
        this.compute_bounding_box(&mut mn, &mut mx);
        this.network().bbox.set([mn[0], mn[1], mn[2], mx[0], mx[1], mx[2]]);
    }

    /// Releases the bindings, empties the vectors, releases the model, and finishes by running the base shutdown.
    pub fn shutdown(&self, this: &dyn UndergroundOccupantHost) -> bool {
        drop(self.trench_texture.borrow_mut().take());
        drop(self.wall_texture.borrow_mut().take());
        for t in self.textures.borrow_mut().iter_mut() {
            drop(t.take());
        }
        for w in self.walls.borrow_mut().iter_mut() {
            w.clear();
        }
        self.trench.borrow_mut().clear();
        self.highlight.borrow_mut().clear();
        self.piece.borrow_mut().clear();
        self.piece2.borrow_mut().clear();
        drop(self.model.borrow_mut().take());
        this.network_shutdown()
    }

    /// Writes version 3 as a `u16`, then the base occupant's data. If that succeeds, writes the flag bytes, several small fields, the six vectors, the matrix, the cell, the three bools, the heights and the trailing fields. Returns whether the stream has no error.
    pub fn write(&self, this: &dyn UndergroundOccupantHost, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        if this.network_write(s) {
            let a = this.draw_attributes();
            s.set_uint8(a[0].trunc::<u8>());
            s.set_uint8((a[0] >> 8).trunc::<u8>());
            s.set_float32(f32::from_bits(a[4]));
            s.set_uint32(self.wall_count_get());
            for w in self.walls.borrow().iter() {
                write_to_stream(s, w);
            }
            write_to_stream(s, &self.trench.borrow());
            write_to_stream(s, &self.highlight.borrow());
            write_matrix4(s, &self.transform_get());
            s.set_sint32(self.cell_x_get());
            s.set_sint32(self.cell_z_get());
            write_bool(s, self.quad_flip_328_get());
            write_bool(s, self.tri_a_329_get());
            write_bool(s, self.tri_b_32a_get());
            for h in self.terrain_heights_get() {
                s.set_float32(h);
            }
            s.set_float32(self.model_y_get());
            s.set_uint32(self.gziid_get());
            s.set_uint32(self.value_348_get());
        }
        !s.get_error()
    }

    /// Inverse of [`Self::write`]. A version other than 3 returns false. On success the model is marked for rebuild on the next Draw. Returns whether the stream has no error. When a read fails, the version and cell are 0 here, rather than left uninitialised.
    pub fn read(&self, this: &dyn UndergroundOccupantHost, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 3 {
            return false;
        }
        if this.network_read(s) {
            let mut a = this.draw_attributes();
            let (mut b0, mut b1) = (a[0].trunc::<u8>(), (a[0] >> 8).trunc::<u8>());
            s.get_uint8(&mut b0);
            s.get_uint8(&mut b1);
            a[0] = (a[0] & 0xffff_0000) | u32::from(b0) | (u32::from(b1)) << 8;
            let mut f = f32::from_bits(a[4]);
            s.get_float32(&mut f);
            a[4] = f.to_bits();
            this.set_draw_attributes(a);
            let mut n = self.wall_count_get();
            s.get_uint32(&mut n);
            self.wall_count_set(n);
            for w in self.walls.borrow_mut().iter_mut() {
                read_from_stream(s, w);
            }
            read_from_stream(s, &mut self.trench.borrow_mut());
            read_from_stream(s, &mut self.highlight.borrow_mut());
            let mut m = self.transform_get();
            read_matrix4(s, &mut m);
            self.transform_set(m);
            let mut v = 0i32;
            s.get_sint32(&mut v);
            self.cell_x_set(v);
            let mut v = 0i32;
            s.get_sint32(&mut v);
            self.cell_z_set(v);
            self.quad_flip_328_set(read_bool(s));
            self.tri_a_329_set(read_bool(s));
            self.tri_b_32a_set(read_bool(s));
            let mut h = self.terrain_heights_get();
            for x in &mut h {
                s.get_float32(x);
            }
            self.terrain_heights_set(h);
            let mut y = self.model_y_get();
            s.get_float32(&mut y);
            self.model_y_set(y);
            let mut v = self.gziid_get();
            s.get_uint32(&mut v);
            self.gziid_set(v);
            let mut v = self.value_348_get();
            s.get_uint32(&mut v);
            self.value_348_set(v);
            self.needs_rebuild_set(true);
            self.model_built_342_set(false);
        }
        !s.get_error()
    }

    /// The rebuild reads the rotation and flip and creates the underground model. The first pass tests the network flag 0x200000 and fetches the current texture bindings and the draw colour.
    pub fn draw(
        &self,
        this: &dyn UndergroundOccupantHost,
        ctx: &mut dyn UndergroundDrawContext,
        highlight: bool,
    ) -> i32 {
        if self.needs_rebuild_get() {
            let city = av_iface::prelude::ctx().city();
            if city.cell_is_in_bounds(self.cell_x_get(), self.cell_z_get()) {
                let r = this.get_rotation();
                let f = this.get_flip();
                this.create_underground_model(r, f, false);
                self.needs_rebuild_set(false);
            }
        }
        if highlight {
            let h = self.highlight.borrow();
            if h.is_empty() {
                return 1;
            }
            ctx.reset_model_view_transform();
            ctx.set_render_state(&HIGHLIGHT_PACKED_RENDER_STATE.with(Cell::get));
            ctx.draw_prims_v3f(1, 10, h.len().trunc::<u32>(), &h);
            return 1;
        }
        if ctx.pass() == 0 {
            let tt = self.trench_texture.borrow().clone();
            if let Some(t) = tt {
                let tr = self.trench.borrow();
                if !tr.is_empty() {
                    let tex = binding_texture(&t);
                    ctx.reset_model_view_transform();
                    ctx.set_render_state(&TRENCH_PACKED_RENDER_STATE.with(Cell::get));
                    ctx.set_texture(tex, 0);
                    ctx.set_tex_wrap_modes(2, 2, 0);
                    ctx.set_tex_filtering(1, 7, 0);
                    ctx.draw_prims_v3f(6, 10, tr.len().trunc::<u32>(), &tr);
                }
            }
            let wt = self.wall_texture.borrow().clone();
            let Some(wt) = wt else { return 2 };
            if self.wall_count_get() == 0 {
                return 2;
            }
            let tex = binding_texture(&wt);
            ctx.reset_model_view_transform();
            ctx.set_render_state(&TRENCH_PACKED_RENDER_STATE.with(Cell::get));
            ctx.set_texture(tex, 0);
            ctx.set_tex_wrap_modes(2, 2, 0);
            ctx.set_tex_filtering(1, 7, 0);
            let walls = self.walls.borrow();
            for w in walls.iter().take(self.wall_count_get() as usize) {
                if !w.is_empty() {
                    ctx.draw_prims_v3f(6, 10, w.len().trunc::<u32>(), w);
                }
            }
            return 2;
        }
        if !this.has_network_flag(0x20_0000) && ctx.pass() == 1 {
            let (mut b1, mut b2) = (None, None);
            this.get_current_texture_bindings(&mut b1, &mut b2);
            let c = this.get_draw_color();
            ctx.set_shade(&c);
            if let Some(b1) = &b1 {
                let p = self.piece.borrow();
                if !p.is_empty() {
                    let tex = binding_texture(b1);
                    ctx.reset_model_view_transform();
                    ctx.set_render_state(
                        &THREAD_STATE.with(|tls| Cell::get(&tls.underground_occupant_m_piece_packed_render_state)),
                    );
                    ctx.set_texture(tex, 0);
                    ctx.set_tex_wrap_modes(2, 2, 0);
                    ctx.set_tex_filtering(1, 7, 0);
                    ctx.draw_prims_v3f(1, 10, p.len().trunc::<u32>(), &p);
                    let p2 = self.piece2.borrow();
                    if !p2.is_empty()
                        && let Some(b2) = &b2
                    {
                        ctx.set_texture(binding_texture(b2), 0);
                        ctx.draw_prims_v3f(1, 10, p2.len().trunc::<u32>(), &p2);
                    }
                }
            }
            if self.model.borrow().is_some() {
                ctx.set_model_transform(&self.transform_get());
                let model = self.model.borrow().clone().expect("+0x320");
                // Gets the model's draw attributes.
                let attrs = model.get_draw_attributes();
                // COM_Interface<ModelInstanceInterface, MeshAndMaterialInterface> (0x26a68448).
                if let Some(mm) = model.as_mesh_and_material() {
                    let n = mm.mesh_count();
                    let mut i = 0;
                    while i < n {
                        // Gets material i and mesh i from the model.
                        let mat = mm.material_mut(i.cast_unsigned());
                        let mesh = mm.mesh_mut(i.cast_unsigned());
                        {
                            // SAFETY: an interior pointer of the live mesh-and-material (`mm`).
                            let m = unsafe { &mut *mat };
                            // Sets flag bit 0x10 and stores 0x504 in a 16-bit field at byte offset 9.
                            m.flags |= 0x10;
                            m.b9 = 0x04;
                            m.ba = 0x05;
                        }
                        ctx.set_render_state_material(mat, &attrs);
                        if (this.network().rotation_and_flip.get().cast_signed()) < 0 {
                            ctx.enable_cull_face_flag(false);
                        }
                        ctx.render_mesh(mesh);
                        i += 1;
                    }
                }
            }
            ctx.reset_shade();
        }
        self.dirty_340_set(false);
        1
    }

    /// Both bounds start at the position, queried twice. For each corner, the minimum of x, y and z over the vertices is taken, and the maximum of x, of the terrain height (y) and of z. The comparison is `>`, so the old value stays on NaN.
    fn bounding_box(&self, this: &dyn UndergroundOccupantHost, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        this.get_position(mn);
        this.get_position(mx);
        let v = this.network().vertices.borrow();
        let h = self.terrain_heights_get();
        for (i, vi) in v.iter().enumerate() {
            let p = vi.pos;
            if mn[0] > p[0] {
                mn[0] = p[0];
            }
            if mn[1] > p[1] {
                mn[1] = p[1];
            }
            if mn[2] > p[2] {
                mn[2] = p[2];
            }
            if p[0] > mx[0] {
                mx[0] = p[0];
            }
            if h[i] > mx[1] {
                mx[1] = h[i];
            }
            if p[2] > mx[2] {
                mx[2] = p[2];
            }
        }
    }

    pub fn get_bounding_box(&self, this: &dyn UndergroundOccupantHost, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        self.bounding_box(this, mn, mx);
    }

    /// Same computation as [`Self::get_bounding_box`].
    pub fn compute_bounding_box(&self, this: &dyn UndergroundOccupantHost, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        self.bounding_box(this, mn, mx);
    }

    /// Returns a single instance: the object itself, with a reference added. The return value is the add-ref result as a bool.
    pub fn get_model_instances(
        &self,
        this: &dyn UndergroundOccupantHost,
        _a: i32,
        _b: i32,
        out: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        _max: i32,
        n: &mut i32,
    ) -> bool {
        *n = 1;
        out[0] = this.as_model_instance();
        this.add_ref().trunc::<u8>() != 0
    }

    /// The rotation is selected from one of two lookup tables, depending on whether the piece is flipped.
    pub fn compute_model_y_position(&self, this: &dyn UndergroundOccupantHost) {
        let mut pos = [0f32; 3];
        this.get_position(&mut pos);
        let net = this.network();
        let k_h = THREAD_STATE.with(|tls| Cell::get(&tls.k_piece_intersection_height));
        let k_d = THREAD_STATE.with(|tls| Cell::get(&tls.k_piece_depth));
        let use_depth = THREAD_STATE.with(|tls| Cell::get(&tls.k_use_piece_depth));
        let v = net.vertices.borrow();
        let h = self.terrain_heights_get();
        let y = match net.piece_id.get() {
            PIECE_300 | PIECE_4B00 => {
                if use_depth {
                    pos[1] - k_d
                } else {
                    let mut s = 0.0f32;
                    for vi in v.iter() {
                        s += vi.pos[1];
                    }
                    self.model_y_set(s);
                    s * 0.25 + k_h
                }
            }
            PIECE_200 | PIECE_800 | PIECE_A00 | PIECE_1400 => {
                let (a, b, m) = match net.rotation_and_flip.get() {
                    0 | 0x81 => (1, 3, 2),
                    1 | 0x80 => (0, 2, 1),
                    2 | 0x83 => (1, 3, 0),
                    3 | 0x82 => (0, 2, 3),
                    _ => (0, 0, 0),
                };
                if use_depth {
                    minss((h[a] + h[b]) * 0.5, h[m]) - k_d
                } else {
                    minss((v[a].pos[1] + v[b].pos[1]) * 0.5, v[m].pos[1]) + k_h
                }
            }
            _ => v[0].pos[1] + k_h,
        };
        self.model_y_set(y);
    }

    /// Stores the four terrain heights, recomputes the bounding box of the base, and updates the model's Y position.
    pub fn set_terrain_heights(&self, this: &dyn UndergroundOccupantHost, h: &[f32; 4]) {
        self.terrain_heights_set(*h);
        self.compute_own_bounding_box(this);
        self.compute_model_y_position(this);
    }

    pub fn get_terrain_heights(&self, out: &mut [f32; 4]) {
        *out = self.terrain_heights_get();
    }

    /// If the network flags 0x6000000 are set, the sort value is the piece; otherwise it is 0x4a10afc2. Returns the result of the flag test.
    pub fn get_sort_value(&self, this: &dyn UndergroundOccupantHost, out: &mut u32) -> bool {
        let r = this.has_network_flag(0x600_0000);
        *out = if r { this.network().piece_id.get().cast_unsigned() } else { IID_UNDERGROUND_OCCUPANT };
        r
    }

    /// Forwards the message to the base occupant. For messages 0x99ef1142 and 0x99ef1143, the same message is also posted with type 0x8b87a974 or 0x8b87a975 respectively. The inline body is the base's post with this type.
    pub fn post_occupant_message(&self, this: &dyn UndergroundOccupantHost, msg_type: u32, data_word: u32) {
        this.occupant_post_message(msg_type, data_word);
        if msg_type | 1 != MSG_OCCUPANT_99EF1143 {
            return;
        }
        let t = if msg_type == MSG_OCCUPANT_99EF1142 { MSG_UNDERGROUND_8B87A974 } else { MSG_UNDERGROUND_8B87A975 };
        this.occupant_post_message(t, data_word);
    }

    /// Adds a quad of four vertices: top to bottom at corner `a`, then bottom to top at `b`. The v coordinate of the two middle vertices uses corner `a` for both, which is kept as is. Colour is 0xff in the first three bytes; the fourth is the vertex's own.
    pub fn add_wall_quad(&self, this: &dyn UndergroundOccupantHost, a: u32, b: u32, out: &mut Vec<VfV3fC4ubT2f>) {
        let v = this.network().vertices.borrow();
        let h = self.terrain_heights_get();
        let (a, b) = (a as usize, b as usize);
        let (va, vb) = (v[a], v[b]);
        let mk = |s: &NetworkVertex, y: f32, u: f32, vv: f32| VfV3fC4ubT2f {
            x: s.pos[0],
            y,
            z: s.pos[2],
            color: [0xff, 0xff, 0xff, s.color[3]],
            u,
            v: vv,
        };
        out.push(mk(&va, h[a], 0.0, 0.0));
        out.push(mk(&va, va.pos[1], 0.0, (h[a] - va.pos[1]) * 0.0625));
        out.push(mk(&vb, vb.pos[1], 1.0, (h[a] - va.pos[1]) * 0.0625));
        out.push(mk(&vb, h[b], 1.0, 0.0));
    }

    /// Sets y to the stored hookup height. For pieces 0x300 and 0x4b00, y is the average of the heights of the edge's two corners plus the piece intersection height, and the flag is false. For pieces 0x200, 0x800, 0xa00, 0x1400 and 0x14e00 the flag is true; all others leave it false. `edge` is expected in 0..4 and is not checked.
    pub fn get_hookup_data(&self, this: &dyn UndergroundOccupantHost, y: &mut f32, is_flagged: &mut bool, edge: i32) {
        const CORNERS: [[usize; 2]; 4] = [[0, 1], [0, 3], [3, 2], [1, 2]];
        *y = self.model_y_get();
        *is_flagged = match this.network().piece_id.get() {
            PIECE_300 | PIECE_4B00 => {
                let [a, b] = CORNERS[edge.wrap::<usize>()];
                let v = this.network().vertices.borrow();
                *y = (v[a].pos[1] + v[b].pos[1]) * 0.5
                    + THREAD_STATE.with(|tls| Cell::get(&tls.k_piece_intersection_height));
                false
            }
            PIECE_200 | PIECE_800 | PIECE_A00 | PIECE_1400 | PIECE_14E00 => true,
            _ => false,
        };
    }

    /// Builds `out` from `verts`, generating u and v and transforming by the matrix. Vertices listed in `list1` and `list2` drop down to the neighbour across `edge1` and `edge2`, using its hookup data on the opposite edge, and are scaled by `scale[j]` when the neighbour asked. Evaluation order: min and max over (y, z), then absolute value, and the matrix product is left-associated.
    #[allow(clippy::too_many_arguments)]
    pub fn make_custom_underground_piece(
        &self,
        this: &dyn UndergroundOccupantHost,
        flip_u: bool,
        flip_v: bool,
        out: &mut Vec<VfV3fC4ubT2f>,
        verts: &[VfV3fC4ubT2f],
        list1: &[i32],
        edge1: i32,
        list2: &[i32],
        edge2: i32,
        scale: Option<&[f32]>,
    ) {
        out.clear();
        let o1 = EDGE_TO_CELL_OFFSET[edge1.wrap::<usize>()];
        let n1 = this.find_underground_occupant(o1[0] + self.cell_x_get(), o1[1] + self.cell_z_get(), self.gziid_get());
        let o2 = EDGE_TO_CELL_OFFSET[edge2.wrap::<usize>()];
        let n2 = this.find_underground_occupant(o2[0] + self.cell_x_get(), o2[1] + self.cell_z_get(), self.gziid_get());
        let mut hook = [false, false];
        let mut d1 = 0.0f32;
        let mut d2 = 0.0f32;
        if let Some(n) = &n1 {
            let mut y = 0.0f32;
            n.get_hookup_data(&mut y, &mut hook[0], (edge1 + 2) % 4);
            d1 = self.model_y_get() - y;
        }
        if let Some(n) = &n2 {
            let mut y = 0.0f32;
            n.get_hookup_data(&mut y, &mut hook[1], (edge2 + 2) % 4);
            d2 = self.model_y_get() - y;
        }
        let (mut mny, mut mnz, mut mxy, mut mxz) = (0f32, 0f32, 0f32, 0f32);
        for p in verts {
            mny = if p.y < mny { p.y } else { mny };
            mnz = if p.z < mnz { p.z } else { mnz };
            mxy = if p.y > mxy { p.y } else { mxy };
            mxz = if p.z > mxz { p.z } else { mxz };
        }
        let dy = (mxy - mny).abs();
        let dz = (mxz - mnz).abs();
        let m = self.transform_get();
        for (i, s) in verts.iter().enumerate() {
            let (x, y, z) = (s.x, s.y, s.z);
            let mut u = (x + 8.0) * 0.0625;
            if flip_u {
                u = 1.0 - u;
            }
            let mut v = if dy > dz { (y - mny) / dy } else { (z + 8.0) * 0.0625 };
            if flip_v {
                v = 1.0 - v;
            }
            let nx = m[0] * x + m[1] * y + m[2] * z + m[3];
            let mut ny = m[4] * x + m[5] * y + m[6] * z + m[7];
            let nz = m[8] * x + m[9] * y + m[10] * z + m[11];
            // `(unsigned)list[j] == i`: entradas negativas nunca casam.
            let hit = list1
                .iter()
                .position(|&l| l.cast_unsigned() as usize == i)
                .map(|j| (j, 0))
                .or_else(|| list2.iter().position(|&l| l.cast_unsigned() as usize == i).map(|j| (j, 1)));
            if let Some((j, k)) = hit {
                let mut d = if k == 0 { d1 } else { d2 };
                if let Some(sc) = scale
                    && hook[k]
                {
                    d *= sc[j];
                }
                ny -= d;
            }
            out.push(VfV3fC4ubT2f { x: nx, y: ny, z: nz, color: [0xff; 4], u, v });
        }
        drop(n1);
        drop(n2);
    }

    /// Stores the piece id and the rotation byte, then recomputes the model Y position.
    pub fn set_quad_draw(&self, this: &dyn UndergroundOccupantHost, piece_id: u32, rotation_and_flip: u8) {
        this.network().piece_id.set(piece_id.cast_signed());
        this.network().rotation_and_flip.set(rotation_and_flip);
        self.compute_model_y_position(this);
    }

    /// Counts how many 0x4b00 pieces lie in a row from `other` in direction `edge`, up to `depth` steps. A connection in the cell makes the count 0.
    pub fn get_zipper_candidate_count(
        &self,
        this: &dyn UndergroundOccupantHost,
        other: &dyn UndergroundOccupantHost,
        edge: i32,
        depth: i32,
    ) -> i32 {
        if other.network().piece_id.get() != PIECE_4B00 {
            return 0;
        }
        let ou = other.underground();
        let kind = this.get_gziid();
        if this.find_underground_connection_occupant(ou.cell_x_get(), ou.cell_z_get(), kind) {
            return 0;
        }
        if depth == 0 {
            return 1;
        }
        let o = EDGE_TO_CELL_OFFSET[edge.wrap::<usize>()];
        let Some(n) = this.find_underground_occupant(ou.cell_x_get() + o[0], ou.cell_z_get() + o[1], self.gziid_get())
        else {
            return 1;
        };
        let r = this.get_zipper_candidate_count(&*n, edge, depth - 1) + 1;
        drop(n);
        r
    }

    /// Applies only to network 0xca16374f with piece 0x4b00 and no connection in the cell. The two edges are (rotation + 3) & 3 and (rotation + 1) & 3, swapped when flip is set in rotations 1 and 3.
    pub fn get_zipper_piece_type(&self, this: &dyn UndergroundOccupantHost, out: &mut bool) -> i32 {
        if self.gziid_get() != IID_ZIPPER_NETWORK || this.network().piece_id.get() != PIECE_4B00 {
            return 0;
        }
        let (cx, cz) = (self.cell_x_get(), self.cell_z_get());
        let kind = this.get_gziid();
        if this.find_underground_connection_occupant(cx, cz, kind) {
            return 0;
        }
        let rot = this.get_rotation().trunc::<u8>();
        let flip = this.get_flip();
        let mut e1 = rot.wrapping_add(3) & 3;
        let mut e2 = rot.wrapping_add(1) & 3;
        if flip {
            let alt = if rot == 1 || rot == 3 { e2 } else { e1 };
            if rot | 2 == 3 {
                e2 = e1;
                e1 = alt;
            } else {
                e1 = alt;
            }
        }
        let o1 = EDGE_TO_CELL_OFFSET[e1 as usize];
        let n1 = this.find_underground_occupant(cx + o1[0], cz + o1[1], self.gziid_get());
        let o2 = EDGE_TO_CELL_OFFSET[e2 as usize];
        let n2 = this.find_underground_occupant(o2[0] + cx, o2[1] + cz, self.gziid_get());
        let c1 = match n1 {
            None => 0,
            Some(n) => {
                let c = this.get_zipper_candidate_count(&*n, i32::from(e1), 4);
                drop(n);
                c
            }
        };
        let Some(n2) = n2 else { return 0 };
        let c2 = this.get_zipper_candidate_count(&*n2, i32::from(e2), 4);
        drop(n2);
        if c1 >= 2 && c2 > 1 {
            return 2;
        }
        if c1 == 1 && c2 >= 3 {
            *out = true;
            return 1;
        }
        if c1 >= 3 && c2 == 1 {
            *out = false;
            return 1;
        }
        0
    }
}

/// Per rotation, the pair of triangles that disappears. Only the first four entries are meaningful ([1, 0, 0, 1]). Indexing uses the rotation byte unchecked, and rotation is masked to 7 bits, so rotations from 4 upward read the trailing data that follows this table. The 256 words below reproduce those bytes, so every possible rotation byte yields the same value as before. Only 0 and 1 have an effect.
pub const N_WHICH_TRI_TABLE: [u32; 256] = [
    0x1, 0x0, 0x0, 0x1, 0x53633332, 0x6e553443, 0x67726564, 0x6e756f72, 0x63634f64, 0x6e617075, 0x74, 0x0, 0x1f, 0x1f,
    0x1f, 0x1f, 0xa, 0xa, 0xa, 0xa, 0xffff00, 0x10101, 0xfefefeff, 0x20100ff, 0x2020202, 0xfeff0001, 0xfe, 0x0,
    0xffff0000, 0x10100ff, 0xfeff0001, 0xfefefefe, 0x20100ff, 0x2020202, 0x1, 0x0, 0xe0d0c0b, 0x3020a0f, 0x1091004,
    0x18110500, 0x12060708, 0x14151617, 0x13, 0x0, 0x1020300, 0x2030001, 0x3000102, 0x10203, 0x53633731, 0x69543443,
    0x7645656c, 0x61756c61, 0x726f74, 0x0, 0x100_0302, 0x100_0302, 0x3000000, 0x30000, 0x300, 0x3, 0x60c0903, 0x0, 0x0,
    0x0, 0xffffffff, 0x0, 0x1, 0x0, 0x0, 0xffffffff, 0x0, 0x1, 0x0, 0x0, 0x1, 0x1, 0x0, 0x1, 0x1, 0x0, 0x1, 0x1, 0x0,
    0x1, 0x0, 0x1, 0x0, 0x0, 0x0, 0x0, 0x1, 0x0, 0x1, 0x0, 0x1, 0x1, 0x1, 0x0, 0x1, 0x0, 0x1, 0x1, 0x1, 0x1, 0x0, 0x1,
    0x0, 0x1, 0x0, 0x0, 0x0, 0x0, 0x0, 0x0, 0xffffffff, 0xffffffff, 0x0, 0xffffffff, 0xffffffff, 0x0, 0x1, 0x2, 0x4,
    0x8, 0x10, 0x20, 0x40, 0x80, 0x100, 0x200, 0x400, 0x800, 0x1000, 0x0, 0x0, 0x0, 0x1, 0x2, 0x4, 0x8, 0x10, 0x20,
    0x40, 0x80, 0x100, 0x200, 0x400, 0x800, 0x1000, 0x0, 0x0, 0x0, 0xffffffff, 0x0, 0x1, 0x0, 0x0, 0xffffffff, 0x0,
    0x1, 0x3, 0x5, 0x6, 0x2, 0x1, 0x0, 0x4, 0x1, 0x7, 0x7, 0x3, 0x0, 0x5, 0x47c35000, 0x40b9999a, 0x0, 0x0, 0x3fd00000,
    0x0, 0x0, 0x0, 0x0, 0x1, 0x1, 0x0, 0x1, 0x1, 0x0, 0x53633633, 0x654e3443, 0x726f7774, 0x63634f6b, 0x6e617075,
    0x74695774, 0x65725068, 0x6c697542, 0x646f4d74, 0x6c65, 0x0, 0x0, 0x53633133, 0x65563443, 0x78657472, 0x6f437448,
    0x7274736e, 0x746e6961, 0x69746153, 0x65696673, 0x72, 0x40e00000, 0x3e000000, 0x0, 0x0, 0x0, 0x3f000000, 0x0,
    0x47ae147b, 0xbf847ae1, 0xa3b3eaa1, 0x3ff160ea, 0x0, 0x3f800000, 0x0, 0x0, 0x3f800000, 0x0, 0x3f800000, 0x3f800000,
    0x0, 0x1, 0x2, 0x0, 0x2, 0x3, 0x0, 0x2, 0x1, 0x0, 0x3, 0x2, 0x0, 0x0, 0x0, 0x3f800000, 0x3f800000, 0x3f800000,
    0x3f800000, 0x0, 0x1, 0x0, 0x3, 0x2, 0x1, 0x2, 0x4, 0x8,
];
/// For pieces 0x800, 0xa00, 0xc00, 0x1400 and 0x1e00, the value (piece - 0x200) rotated left by 23 (up to 14) is checked against the mask 0x4238. When the bit is set, the triangle table is used.
const TRI_PIECE_MASK: u32 = 0x4238;
/// Piece 0x200 (diagonal tip) takes its three quad flags per rotation from lookup tables, separately for unflipped and flipped pieces. The four table entries are (1,0,1), (1,1,0), (0,1,0) and (0,0,1).
const QUAD_200_UNFLIPPED: [[bool; 3]; 4] =
    [[false, true, false], [true, true, false], [false, false, true], [true, false, true]];
const QUAD_200_FLIPPED: [[bool; 3]; 4] =
    [[true, false, true], [false, false, true], [true, true, false], [false, true, false]];
/// The network bits that `SetQuadFlipAndTriHide` turns on for quad flip and turns off for the two
/// triangle flags.
pub const NETWORK_FLAG_QUAD_FLIP: u32 = 0x100_0000;
pub const NETWORK_FLAG_TRI_A: u32 = 0x200_0000;
pub const NETWORK_FLAG_TRI_B: u32 = 0x400_0000;
/// Changing either of these bits in `set_network_flag` or `clear_network_flag` marks the occupant as changed. `get_current_texture_bindings` picks its textures by these bits.
pub const NETWORK_FLAG_TEXTURE_20000: u32 = 0x2_0000;
pub const NETWORK_FLAG_TEXTURE_10000: u32 = 0x1_0000;

/// Fills the 4x4 matrix row by row, as the matrix type's multiplication operator expects.
fn matrix4(m: &[f32; 16]) -> av_iface::types::Matrix4 {
    let mut r = [[0f32; 4]; 4];
    for (k, v) in m.iter().enumerate() {
        r[k / 4][k % 4] = *v;
    }
    av_iface::types::Matrix4 { m: r }
}

fn flat4(m: &av_iface::types::Matrix4) -> [f32; 16] {
    let mut r = [0f32; 16];
    for (k, v) in r.iter_mut().enumerate() {
        *v = m.m[k / 4][k % 4];
    }
    r
}

impl UndergroundOccupant {
    /// Updates the quad flip and triangle-hide flags from the piece type, picking one of three paths from `(piece - 0x200) rol 23`.
    /// Values 0..14 whose bit is set in 0x4238 read the which-tri table by rotation (rotation 0 or 2), and the flip state inverts the three bytes. Value 0 (piece 0x200) uses the jump tables keyed by a per-piece byte. If that byte is outside 0..3 and 0x80..0x83, nothing is written and the rotation value is reread. All other pieces write (0, 1, 1).
    /// The three results are then applied to the host's flags. The first sets `0x100_0000`, the second clears 0x2000000 and the third clears 0x4000000. A zero value does the opposite.
    pub fn set_quad_flip_and_tri_hide(&self, this: &dyn UndergroundOccupantHost) {
        let net = this.network();
        let k = (net.piece_id.get().cast_unsigned()).wrapping_sub(0x200).rotate_left(23);
        let quad = if k <= 14 && (TRI_PIECE_MASK >> k) & 1 != 0 {
            let r = this.get_rotation().trunc::<u8>();
            let flip = this.get_flip();
            let tri = N_WHICH_TRI_TABLE[r as usize];
            let mut q = (r | 2) == 2;
            self.quad_flip_328_set(q);
            match tri {
                0 => {
                    self.tri_a_329_set(true);
                    self.tri_b_32a_set(false);
                }
                1 => {
                    self.tri_a_329_set(false);
                    self.tri_b_32a_set(true);
                }
                _ => {}
            }
            if flip {
                q = !q;
                self.quad_flip_328_set(q);
                self.tri_a_329_set(!self.tri_a_329_get());
                self.tri_b_32a_set(!self.tri_b_32a_get());
            }
            q
        } else if k == 0 {
            let rf = net.rotation_and_flip.get();
            let e = if rf.wrapping_add(0x80) <= 3 {
                Some(QUAD_200_FLIPPED[rf.wrapping_add(0x80) as usize])
            } else if rf <= 3 {
                Some(QUAD_200_UNFLIPPED[rf as usize])
            } else {
                None
            };
            match e {
                Some([a, b, c]) => {
                    self.quad_flip_328_set(a);
                    self.tri_a_329_set(b);
                    self.tri_b_32a_set(c);
                    a
                }
                None => self.quad_flip_328_get(),
            }
        } else {
            // Writes the flags as (0, 1, 1): the first is cleared, the second and third are set.
            self.quad_flip_328_set(false);
            self.tri_a_329_set(true);
            self.tri_b_32a_set(true);
            false
        };
        if quad {
            this.set_network_flag(NETWORK_FLAG_QUAD_FLIP);
        } else {
            this.clear_network_flag(NETWORK_FLAG_QUAD_FLIP);
        }
        if self.tri_a_329_get() {
            this.clear_network_flag(NETWORK_FLAG_TRI_A);
        } else {
            this.set_network_flag(NETWORK_FLAG_TRI_A);
        }
        if self.tri_b_32a_get() {
            this.clear_network_flag(NETWORK_FLAG_TRI_B);
        } else {
            this.set_network_flag(NETWORK_FLAG_TRI_B);
        }
    }

    /// Only when bit 31 of the network flags is set, finds the neighbour across the given edge (the cell plus the edge offset, within this occupant's network). Returns whether that neighbour lacks bit 31. The found occupant is released afterwards.
    pub fn is_imaginary_connection(&self, this: &dyn UndergroundOccupantHost, edge: i32) -> bool {
        if (this.get_network_flag().cast_signed()) >= 0 {
            return false;
        }
        let o = EDGE_TO_CELL_OFFSET[edge.wrap::<usize>()];
        let x = self.cell_x_get().wrapping_add(o[0]);
        let z = self.cell_z_get().wrapping_add(o[1]);
        let Some(n) = this.find_underground_occupant(x, z, self.gziid_get()) else {
            return false;
        };
        let r = (n.get_network_flag().cast_signed()) >= 0;
        drop(n);
        r
    }

    /// Builds the transformation matrix from the rotation. The angle is the Y rotation for the rotation byte. If the base transform was already set (flag nonzero), it is reset to identity and its counter is incremented. It is then rotated about Y in f32 with sine and cosine, in this order, using the old values: a0 = c*a0 - s*a8, ac = c*ac - s*b4, b8 = c*b8 - s*c0, a8 = a8*c + a0*s, b4 = b4*c + ac*s, c0 = c*c0 + s*b8. The flag is then set to 4 and the counter incremented.
    /// The matrix is the identity times this rotation, a true multiplication, so -0.0 becomes +0.0. With flip, the product is premultiplied by diag(-1,1,1,1). The translation is the position (x, z), the occupant's height and 1. The same position is stored in the base position fields, the position flag is OR-ed with 1, and the counter is incremented. The first three floats of the product (or of the mirrored product) become the local matrix buffer.
    pub fn create_transformation_matrix(&self, this: &dyn UndergroundOccupantHost) {
        let _ = this.get_rotation();
        let flip = this.get_flip();
        let rot = i32::from(this.get_rotation().trunc::<u8>());
        let angle = ctx().view_utility_statics().get_object_y_rotation_angle(rot);
        let net = this.network();
        let m = {
            let mut t = net.transform.borrow_mut();
            if t.flags != 0 {
                t.rot.rows[0] = Vector3 { x: 1.0, y: 0.0, z: 0.0 };
                t.rot.rows[1] = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
                t.rot.rows[2] = Vector3 { x: 0.0, y: 0.0, z: 1.0 };
                t.trans_scale = [0.0, 0.0, 0.0, 1.0];
                t.flags = 0;
                t.generation = t.generation.wrapping_add(1);
            }
            let r = t.rot.rows;
            let (a0, a4, a8) = (r[0].x, r[0].y, r[0].z);
            let (ac, b0, b4) = (r[1].x, r[1].y, r[1].z);
            let (b8, bc, c0) = (r[2].x, r[2].y, r[2].z);
            let (c4, c8) = (t.trans_scale[0], t.trans_scale[1]);
            let (s, c) = framework::x86_libm::sincosf(angle);
            let na0 = c * a0 - s * a8;
            let nac = c * ac - s * b4;
            let nb8 = c * b8 - s * c0;
            let na8 = a8 * c + a0 * s;
            let nb4 = b4 * c + ac * s;
            let nc0 = c * c0 + s * b8;
            t.rot.rows[0].x = na0;
            t.rot.rows[1].x = nac;
            t.rot.rows[2].x = nb8;
            t.rot.rows[0].z = na8;
            t.rot.rows[1].z = nb4;
            t.rot.rows[2].z = nc0;
            t.flags = 4;
            t.generation = t.generation.wrapping_add(1);
            av_iface::types::Matrix4 {
                m: [[na0, a4, na8, c4], [nac, b0, nb4, c8], [nb8, bc, nc0, t.trans_scale[2]], [0.0, 0.0, 0.0, 1.0]],
            }
        };
        self.transform_set(IDENTITY4);
        let mut x = crate::operator::mul(&matrix4(&IDENTITY4), &m);
        let mut pos = [x.m[0][0], x.m[0][1], x.m[0][2]];
        self.transform_set(flat4(&x));
        if flip {
            let mirror = av_iface::types::Matrix4 {
                m: [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            };
            x = crate::operator::mul(&mirror, &matrix4(&self.transform_get()));
            pos = [-1.0, 0.0, 0.0];
            self.transform_set(flat4(&x));
        }
        this.get_position(&mut pos);
        let y = self.model_y_get();
        let mut f = self.transform_get();
        f[3] = pos[0];
        f[7] = y;
        f[11] = pos[2];
        f[15] = 1.0;
        self.transform_set(f);
        let mut t = net.transform.borrow_mut();
        t.trans_scale[0] = pos[0];
        t.trans_scale[1] = y;
        t.trans_scale[2] = pos[2];
        t.flags |= 1;
        t.generation = t.generation.wrapping_add(1);
    }

    /// Copies the y coordinate of each of the four base vertices into `out`, as raw bits.
    pub fn get_vertex_heights(&self, this: &dyn UndergroundOccupantHost, out: &mut [f32; 4]) {
        let v = this.network().vertices.borrow();
        for (o, v) in out.iter_mut().zip(v.iter()) {
            *o = v.pos[1];
        }
    }

    /// Sets the y coordinate of each of the four base vertices from `h`, as raw bits. Then recomputes the model Y position, rebuilds the walls and floor with notify set to true. No subclass overrides the wall or floor rebuilds.
    pub fn set_vertex_heights(&self, this: &dyn UndergroundOccupantHost, h: &[f32; 4]) {
        {
            let mut v = this.network().vertices.borrow_mut();
            for (v, h) in v.iter_mut().zip(h.iter()) {
                v.pos[1] = *h;
            }
        }
        self.compute_model_y_position(this);
        self.create_walls(this, true);
        self.create_floor(this, true);
    }

    /// Sets the network flag through the base network occupant, reading the flags before and after. If the bits 0x30000 changed, marks the occupant as changed.
    pub fn set_network_flag(&self, this: &dyn UndergroundOccupantHost, f: u32) {
        let old = this.get_network_flag();
        this.network().set_network_flag(this.network_hooks(), f);
        if (old ^ this.get_network_flag()) & (NETWORK_FLAG_TEXTURE_20000 | NETWORK_FLAG_TEXTURE_10000) != 0 {
            self.dirty_340_set(true);
        }
    }

    /// Clears the network flag, exactly as the base network occupant does.
    pub fn clear_network_flag(&self, this: &dyn UndergroundOccupantHost, f: u32) {
        let old = this.get_network_flag();
        this.network().clear_network_flag(this.network_hooks(), f);
        if (old ^ this.get_network_flag()) & (NETWORK_FLAG_TEXTURE_20000 | NETWORK_FLAG_TEXTURE_10000) != 0 {
            self.dirty_340_set(true);
        }
    }

    /// Forwards to the base network occupant's reference-count increment.
    pub fn add_ref(&self, this: &dyn UndergroundOccupantHost) -> u32 {
        this.network().add_ref()
    }

    /// Forwards to the base network occupant's release.
    pub fn release(&self, this: &dyn UndergroundOccupantHost) -> u32 {
        this.network().release()
    }

    /// The draw colour is always white, (1, 1, 1).
    pub fn get_draw_color(&self) -> [f32; 3] {
        [1.0, 1.0, 1.0]
    }

    /// Chooses the texture bindings from the network flags. If 0x20000 is set, the first pair is used. Otherwise, if `0x1_0000` is set, the second pair is used. Otherwise the third pair is used. Returns clones of the bindings.
    pub fn get_current_texture_bindings(
        &self,
        this: &dyn UndergroundOccupantHost,
        a: &mut Option<Rc<TextureBindingRef>>,
        b: &mut Option<Rc<TextureBindingRef>>,
    ) {
        let i = if this.get_network_flag() & NETWORK_FLAG_TEXTURE_20000 != 0 {
            4
        } else if this.get_network_flag() & NETWORK_FLAG_TEXTURE_10000 != 0 {
            2
        } else {
            0
        };
        let t = self.textures.borrow();
        *a = t[i].clone();
        *b = t[i + 1].clone();
    }

    /// Always false: the occupant has no view-dependent model.
    pub fn has_view_dependent_model(&self) -> bool {
        false
    }

    /// Returns the IID stored for this occupant.
    pub fn get_gziid(&self) -> u32 {
        self.gziid_get()
    }

    /// Marks the model state as changed. If the cell lies outside the city, both state flags are cleared and nothing else happens. The city lookup is not null-checked. If already marked, nothing happens.
    /// Otherwise both flags are set, the bounding box is recomputed, and, if the occupant's flags have bit 1 set, the renderer changes this occupant's model with type 3.
    /// With propagate, for each edge 0..4 where this occupant connects to a neighbour of its network type, the underground occupant of the neighbouring cell (found with this occupant's IID) gets `model_state_changed(true)` and is released. No return value.
    pub fn model_state_changed(&self, this: &dyn UndergroundOccupantHost, propagate: bool) {
        let city = ctx().city();
        if !city.cell_is_in_bounds(self.cell_x_get(), self.cell_z_get()) {
            self.dirty_340_set(false);
            self.needs_rebuild_set(false);
            return;
        }
        if self.dirty_340_get() {
            return;
        }
        self.dirty_340_set(true);
        self.needs_rebuild_set(true);
        let net = this.network();
        let b = net.bbox.get();
        let (mut mn, mut mx) = ([b[0], b[1], b[2]], [b[3], b[4], b[5]]);
        this.compute_bounding_box(&mut mn, &mut mx);
        net.bbox.set([mn[0], mn[1], mn[2], mx[0], mx[1], mx[2]]);
        if this.occupant_flags() & 2 != 0 {
            let r = ctx().renderer();
            r.change_model(this.as_model_instance().as_ref(), 3);
        }
        if !propagate {
            return;
        }
        for edge in 0..4i32 {
            let t = this.get_network_type();
            if !net.connects_to_neighbor(this.network_hooks(), edge, t) {
                continue;
            }
            let o = EDGE_TO_CELL_OFFSET[edge.wrap::<usize>()];
            let x = self.cell_x_get().wrapping_add(o[0]);
            let z = self.cell_z_get().wrapping_add(o[1]);
            if let Some(n) = UndergroundNetworkTool::find_underground_occupant(x, z, self.gziid_get()) {
                n.model_state_changed(true);
                drop(n);
            }
        }
    }

    /// Builds the underground model for the given rotation, flip and notify flags. Reads the rotation, empties the piece lists, releases the six bindings and the model, and sets the rotation and flip packed as `flip << 7 | rotation`.
    /// Based on the piece id, requests the textures from the resource factory (0x7ab50e44, 0x1abe787d and a third id) and assembles the piece with the custom-piece builder. 0x200 is the diagonal tip, 0x300 the straight tip, 0x800, 0xa00, 0x1400 and 0x14e00 are diagonals (0x14e00 has its second half rotated between two steps), and 0x4b00 is straight with the zipper type from the zipper piece type.
    /// Without the texture or without a piece, the ready model {0x5ad0e817, 0xbadb57f1, model instance offset | piece} from the resource manager is used. Then the trench and wall textures are set, `model_state_changed(true)` is called if notify, and the flag is set to 1. Edge indices use truncating remainder, as `wrapping_rem`.
    pub fn create_underground_model(
        &self,
        this: &dyn UndergroundOccupantHost,
        rotation: i32,
        flip: bool,
        notify: bool,
    ) {
        let m4 = |x: i32| x.wrapping_rem(4);
        let cur_rot = this.get_rotation();
        self.piece.borrow_mut().clear();
        self.piece2.borrow_mut().clear();
        for t in self.textures.borrow_mut().iter_mut() {
            drop(t.take());
        }
        drop(self.model.replace(None));
        // SysServPtr<TextureBindingFactoryInterface, 0xfac0e219, 0x1ac0e11a>.
        let factory = ctx().try_texture_binding_factory();
        let flip_bits = (i32::from(flip)) << 7;
        this.network().set_rotation_and_flip((flip_bits | rotation).trunc::<u8>());
        let mut e_prev = m4(rotation.wrapping_add(3));
        let odd_flip = (rotation | 2) == 3 && flip;
        if odd_flip {
            e_prev = m4(e_prev.wrapping_add(2));
        }
        let existing = self.geometry.borrow().clone();
        let gref = match existing {
            Some(g) => g,
            None => {
                let g = this
                    .get_custom_geometry_info()
                    .expect("tCustomGeometryInfo +0x350 (null brings the original down)");
                *self.geometry.borrow_mut() = Some(g.clone());
                g
            }
        };
        let g = gref.borrow();
        let tex = |off: usize, slot: usize| {
            let key = PersistResourceKey {
                type_id: UNDERGROUND_TEXTURE_TYPE,
                group_id: ZOOM_TEXTURE_GROUP,
                instance_id: g.tex_at(off),
            };
            let f = factory.as_ref().expect("cIS3DTextureBindingFactory (null brings the original down)");
            self.textures.borrow_mut()[slot] = f.get_binding_by_key(&key);
        };
        let make = |second: bool,
                    flip_u: bool,
                    verts: &[VfV3fC4ubT2f],
                    l1: &[i32],
                    e1: i32,
                    l2: &[i32],
                    e2: i32,
                    scale: Option<&[f32]>| {
            let cell = if second { &self.piece2 } else { &self.piece };
            let mut out = std::mem::take(&mut *cell.borrow_mut());
            self.make_custom_underground_piece(this, flip_u, false, &mut out, verts, l1, e1, l2, e2, scale);
            *cell.borrow_mut() = out;
        };
        let piece = this.network().piece_id.get();
        match piece {
            PIECE_200 => {
                tex(0x1e0, 0);
                tex(0x1e0, 1);
                tex(0x1f4, 2);
                tex(0x208, 4);
                make(
                    false,
                    true,
                    &g.diagonal_cap_top_verts,
                    &g.diagonal_cap_edge0_vert_indices,
                    e_prev,
                    &[],
                    0,
                    Some(&g.end_fractions),
                );
                make(true, true, &g.diagonal_cap_end_verts, &[], 0, &[], 0, None);
            }
            PIECE_300 => {
                tex(0xf0, 0);
                tex(0xf0, 1);
                tex(0x104, 2);
                tex(0x118, 4);
                make(
                    false,
                    false,
                    &g.straight_cap_top_verts,
                    &g.straight_piece_edge0_vert_indices,
                    e_prev,
                    &[],
                    0,
                    Some(&g.straight_piece_edge_distance_percentages),
                );
                make(true, false, &g.straight_cap_end_verts, &[], 0, &[], 0, None);
            }
            PIECE_800 | PIECE_A00 | PIECE_1400 | PIECE_14E00 => {
                tex(0x1e0, 0);
                tex(0x1f4, 2);
                tex(0x208, 4);
                let a = m4(rotation.wrapping_add(2));
                let e2 = if (rotation | 2) == 2 && flip { m4(a.wrapping_add(2)) } else { a };
                make(
                    false,
                    false,
                    &g.section_verts,
                    &g.segment_start_indices,
                    e_prev,
                    &g.diagonal_piece_edge1_vert_indices,
                    e2,
                    Some(&g.start_fractions),
                );
                if piece == PIECE_14E00 {
                    this.network().set_rotation_and_flip((flip_bits | a).trunc::<u8>());
                    self.create_transformation_matrix(this);
                    let mut e1 = m4(a.wrapping_add(3));
                    let e2 = if (a | 2) == 3 && flip {
                        e1 = m4(e1.wrapping_add(2));
                        m4(a.wrapping_add(2))
                    } else if (a | 2) == 2 && flip {
                        m4(m4(a.wrapping_add(2)).wrapping_add(2))
                    } else {
                        m4(a.wrapping_add(2))
                    };
                    tex(0x1e0, 1);
                    tex(0x1f4, 3);
                    tex(0x208, 5);
                    make(
                        true,
                        false,
                        &g.section_verts,
                        &g.segment_start_indices,
                        e1,
                        &g.diagonal_piece_edge1_vert_indices,
                        e2,
                        Some(&g.start_fractions),
                    );
                    this.network().set_rotation_and_flip((flip_bits | m4(a.wrapping_add(2))).trunc::<u8>());
                    self.create_transformation_matrix(this);
                }
            }
            PIECE_4B00 => {
                let mut e_next = m4(rotation.wrapping_add(1));
                if odd_flip {
                    e_next = m4(e_next.wrapping_add(2));
                }
                let mut zb = false;
                let (verts, verts2, turn): (&[VfV3fC4ubT2f], &[VfV3fC4ubT2f], bool) =
                    match self.get_zipper_piece_type(this, &mut zb) {
                        2 => {
                            tex(0x12c, 0);
                            tex(0x140, 2);
                            tex(0x154, 4);
                            (&g.zipper_piece_verts_a, &[], false)
                        }
                        1 => {
                            // `cmpb $3/testb` over the byte of the GetRotation at the start.
                            let turn = zb && matches!(cur_rot.trunc::<u8>(), 0 | 3);
                            tex(0x1a4, 0);
                            tex(0x168, 1);
                            tex(0x1b8, 2);
                            tex(0x17c, 3);
                            tex(0x1cc, 4);
                            tex(0x190, 5);
                            (&g.zipper_piece_verts_a, &g.zipper_piece_verts_b, turn)
                        }
                        _ => {
                            tex(0xf0, 0);
                            tex(0x104, 2);
                            tex(0x118, 4);
                            (&g.straight_piece_verts, &[], false)
                        }
                    };
                for (off, slot) in [(0xf0, 0), (0x104, 2), (0x118, 4)] {
                    if self.textures.borrow()[slot].is_none() {
                        tex(off, slot);
                    }
                }
                let (e1, e2) = if turn {
                    let r = this.get_rotation();
                    let rf = this.network().get_rotation_and_flip();
                    this.network()
                        .set_rotation_and_flip(((r.trunc::<u8>()).wrapping_add(2) & 3) | (rf.trunc::<u8>() & 0x80));
                    self.create_transformation_matrix(this);
                    (e_next, e_prev)
                } else {
                    (e_prev, e_next)
                };
                make(
                    false,
                    false,
                    verts,
                    &g.straight_piece_edge0_vert_indices,
                    e1,
                    &g.straight_piece_edge1_vert_indices,
                    e2,
                    Some(&g.straight_piece_edge_distance_percentages),
                );
                if !verts2.is_empty() {
                    make(
                        true,
                        false,
                        verts2,
                        &g.straight_piece_edge0_vert_indices,
                        e1,
                        &g.straight_piece_edge1_vert_indices,
                        e2,
                        Some(&g.straight_piece_edge_distance_percentages),
                    );
                }
            }
            _ => {}
        }
        if self.textures.borrow()[0].is_none() || self.piece.borrow().is_empty() {
            let key = PersistResourceKey {
                type_id: UNDERGROUND_MODEL_TYPE,
                group_id: UNDERGROUND_MODEL_GROUP,
                instance_id: this.get_model_instance_offset() | piece.cast_unsigned(),
            };
            let rm = no::RES_MAN
                .with(|r| r.borrow().clone())
                .expect("cSC4NetworkOccupant::spResMan (null brings the original down)");
            let mut found = None;
            if rm.get_resource(&key, IID_UNDERGROUND_RES_MODEL, &mut found, 0, None) {
                let res = found
                    .and_then(|f| f.role::<dyn ResModelInterface>())
                    .expect("GetResource(0x9ad0e7e3) is no cIS3DResModel");
                let mut inst = None;
                res.get_model_instance(0, &mut inst);
                *self.model.borrow_mut() = inst.clone();
                if let Some(m) = inst {
                    m.set_owner(Some(&this.occupant_unknown()));
                }
                drop(res);
            }
        }
        drop(self.trench_texture.replace(None));
        drop(self.wall_texture.replace(None));
        let f = factory.as_ref().expect("cIS3DTextureBindingFactory (null brings the original down)");
        let key = |id: u32| PersistResourceKey {
            type_id: UNDERGROUND_TEXTURE_TYPE,
            group_id: UNDERGROUND_TEXTURE_GROUP,
            instance_id: id,
        };
        *self.trench_texture.borrow_mut() = f.get_binding_by_key(&key(g.trench_texture_id));
        *self.wall_texture.borrow_mut() = f.get_binding_by_key(&key(g.wall_texture_id));
        drop(g);
        if notify {
            self.model_state_changed(this, true);
        }
        self.model_built_342_set(true);
    }

    /// Rebuilds the walls for the notify flag. Empties the four wall slots, sets the quad flags, and resets a wall-state field to 0.
    /// If the cell has no connection occupant (found with this occupant's IID) and the two flags differ, the diagonal wall is added. With the first flag set, quad (1,3) is added and edges 0 and 1 are removed; with the second flag set, edges 2 and 3 are removed instead. Otherwise quad (0,2) is added, the edge given by the second flag is removed, and the edge 2 or 3 is removed depending on that flag.
    /// Each edge with no neighbour of the network type, or with an imaginary connection, gets its wall from the corner table. `model_state_changed(true)` is called if notify.
    pub fn create_walls(&self, this: &dyn UndergroundOccupantHost, notify: bool) {
        /// Corner vertex pairs for each of the four edges.
        const WALL_EDGE_CORNERS: [[u32; 2]; 4] = [[1, 0], [0, 3], [3, 2], [2, 1]];
        for w in self.walls.borrow_mut().iter_mut() {
            w.clear();
        }
        self.set_quad_flip_and_tri_hide(this);
        self.wall_count_set(0);
        let mut open = [true; 4];
        let add = |a: u32, b: u32| {
            let i = self.wall_count_get() as usize;
            let mut out = std::mem::take(&mut self.walls.borrow_mut()[i]);
            self.add_wall_quad(this, a, b, &mut out);
            self.walls.borrow_mut()[i] = out;
            self.wall_count_set(self.wall_count_get() + 1);
        };
        if !this.find_underground_connection_occupant(self.cell_x_get(), self.cell_z_get(), this.get_gziid()) {
            let b = self.tri_a_329_get();
            if b != self.tri_b_32a_get() {
                let (i0, i1, qa, qb) = if self.quad_flip_328_get() {
                    let d = usize::from(b);
                    (2 * d, 2 * d + 1, 1, 3)
                } else {
                    (usize::from(b), if b { 2 } else { 3 }, 0, 2)
                };
                open[i0] = false;
                open[i1] = false;
                add(qa, qb);
            }
        }
        for (edge, &[a, b]) in WALL_EDGE_CORNERS.iter().enumerate() {
            if !open[edge] {
                continue;
            }
            let t = this.get_network_type();
            if this.network().connects_to_neighbor(this.network_hooks(), edge.trunc::<i32>(), t)
                && !self.is_imaginary_connection(this, edge.trunc::<i32>())
            {
                continue;
            }
            add(a, b);
        }
        if notify {
            self.model_state_changed(this, true);
        }
    }

    /// Rebuilds the trench (floor) from the four base vertices. Each vertex's colour is 0xffffff in its RGB bytes, with the alpha byte taken from the vertex. `model_state_changed(true)` is called if notify.
    pub fn create_floor(&self, this: &dyn UndergroundOccupantHost, notify: bool) {
        {
            let v = this.network().vertices.borrow();
            let mut t = self.trench.borrow_mut();
            t.clear();
            for s in v.iter() {
                t.push(VfV3fC4ubT2f {
                    x: s.pos[0],
                    y: s.pos[1],
                    z: s.pos[2],
                    color: [0xff, 0xff, 0xff, s.color[3]],
                    u: s.uv[0],
                    v: s.uv[1],
                });
            }
        }
        if notify {
            self.model_state_changed(this, true);
        }
    }

    /// Rebuilds all geometry for the notify flag. Reads the rotation and flip, computes the Y model position, creates the transformation matrix, then the underground model for that rotation and flip, then the walls and floor with notify. No subclass overrides these steps.
    pub fn create_geometry(&self, this: &dyn UndergroundOccupantHost, notify: bool) {
        let rot = this.get_rotation();
        let flip = this.get_flip();
        self.compute_model_y_position(this);
        self.create_transformation_matrix(this);
        this.create_underground_model(i32::from(rot.trunc::<u8>()), flip, notify);
        self.create_walls(this, notify);
        self.create_floor(this, notify);
    }
}

#[cfg(test)]
mod tests_compute_model_and_hookup;

#[cfg(test)]
mod tests_flags_and_sort;

/// Moves the cell, the model matrix and every cached world-space vertex list by `(dx_cells, dz_cells)` cells. The
/// base network occupant that shares this object is shifted by its own implementation.
impl av_iface::world_translate::WorldTranslate for UndergroundOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        self.cell_x_set(self.cell_x_get().wrapping_add(dx_cells));
        self.cell_z_set(self.cell_z_get().wrapping_add(dz_cells));
        let mut m = self.transform_get();
        crate::network_occupant::shift_matrix4_xz(&mut m, dx, dz);
        self.transform_set(m);
        for w in self.walls.borrow_mut().iter_mut() {
            crate::network_occupant::shift_vertices_xz(w, dx, dz);
        }
        crate::network_occupant::shift_vertices_xz(&mut self.trench.borrow_mut(), dx, dz);
        crate::network_occupant::shift_vertices_xz(&mut self.highlight.borrow_mut(), dx, dz);
        crate::network_occupant::shift_vertices_xz(&mut self.piece.borrow_mut(), dx, dz);
        crate::network_occupant::shift_vertices_xz(&mut self.piece2.borrow_mut(), dx, dz);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn underground_body_shifts_cell_matrix_and_vertices() {
        let u = UndergroundOccupant::new();
        u.cell_x_set(10);
        u.cell_z_set(20);
        let mut m = IDENTITY4;
        m[3] = 168.0;
        m[7] = 4.0;
        m[11] = 328.0;
        u.transform_set(m);
        let v = VfV3fC4ubT2f { x: 160.0, y: 2.0, z: 320.0, color: [1, 2, 3, 4], u: 0.25, v: 0.5 };
        u.walls.borrow_mut()[2].push(v);
        u.trench.borrow_mut().push(v);
        u.highlight.borrow_mut().push(v);
        u.piece.borrow_mut().push(v);
        u.piece2.borrow_mut().push(v);

        u.translate_world(256, 256);

        assert_eq!((u.cell_x_get(), u.cell_z_get()), (266, 276));
        let m = u.transform_get();
        assert_eq!((m[3], m[7], m[11]), (168.0 + 4096.0, 4.0, 328.0 + 4096.0));
        let want = VfV3fC4ubT2f { x: 4256.0, z: 4416.0, ..v };
        assert_eq!(u.walls.borrow()[2][0], want);
        assert_eq!(u.trench.borrow()[0], want);
        assert_eq!(u.highlight.borrow()[0], want);
        assert_eq!(u.piece.borrow()[0], want);
        assert_eq!(u.piece2.borrow()[0], want);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<UndergroundOccupantState>();
    }

    #[test]
    fn new_occupant_has_clear_flags_and_identity_transform() {
        let u = UndergroundOccupant::new();
        assert!(!u.dirty_340_get() && !u.needs_rebuild_get() && !u.model_built_342_get());
        assert_eq!(u.transform_get(), IDENTITY4);
        assert_eq!(u.terrain_heights_get(), [0.0; 4]);
    }
}
