//! Nothing runs at load time: each static starts at its initial value.
//! The texture-binding map starts empty with a max load factor of 1.0. The shared header constants belong to their owning modules.

use framework::object::RoleLookup as _;

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::Cell;

/// Watered-state tints: a reddish RGB triple (0.8, 0.23, 0.23), then white (1.0, 1.0, 1.0).
pub const WATERED_STATE_RGBS: [[f32; 3]; 2] = [[0.8, 0.23, 0.23], [1.0, 1.0, 1.0]];

thread_local! {
    /// Packed render state for the trench; starts at zero.
    pub static TRENCH_PACKED_RENDER_STATE: Cell<u64> = const { Cell::new(0) };
    /// Packed render state for the highlight; starts at zero.
    pub static HIGHLIGHT_PACKED_RENDER_STATE: Cell<u64> = const { Cell::new(0) };
}

// The connection of a building (subway station, pump) to the underground network: four corners, top heights, transform and position. The base occupant types are implemented elsewhere; calls on them go through the traits below.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use ::av_scene3d::packed_render_state::PackedRenderStateBits;
use av_iface::*;
use framework::libcxx::UnorderedMap;
use framework::message2::{MessageRef, MessageServer2Interface as MsgServer2, TargetRef};

use crate::network_model::VfV3fC4ubT2f;

/// The class ID returned by `GetCLSID`. The same value is the IID that interface lookup accepts and the `GetSortValue` value.
pub const CLSID_UNDERGROUND_CONNECTION_OCCUPANT: u32 = 0x8a13_9184;
/// Occupant type for buildings, as used by `FindBuildingOccupant`.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// Type and group ID of the underground textures. Each texture instance is keyed by its ID plus the zoom level.
pub const TEX_TYPE_UNDERGROUND: u32 = 0x7ab5_0e44;
pub const TEX_GROUP_UNDERGROUND: u32 = 0x1abe_787d;
/// `FindBuildingOccupant`: `GetOccupantsByStandardCityCells`(…, filtro nulo, 0xffffffff).
const ALL_OCCUPANT_FLAGS: u32 = 0xffff_ffff;

thread_local! {
    /// This exists only in Avenue: on while a giant city's first-open replay delivers posted network/lot messages
    /// ([`with_giant_replay_defer_underground_connections`]). Networks are placed before lots, so every connection's
    /// `Init` already linked the pipe/subway at its cell; connections then skip adopting a foreign placed piece.
    /// Their own placement message (which rebuilds the pipe walls) and piece removals are still handled.
    static PORT_GIANT_REPLAY_DEFER_UNDERGROUND_CONNECTIONS: Cell<bool> = const { Cell::new(false) };

    /// The last underground piece message decoded ([`piece_message`]), with a weak handle on the message: the handle
    /// keeps the message's allocation, so while it is held no other message can take its address.
    static LAST_PIECE_MESSAGE: RefCell<Option<(Weak<dyn framework::message2::Message2>, PieceMessage)>> = const { RefCell::new(None) };
}

/// What a connection needs from an underground piece message (`0x8b87a974` placed, `0x8b87a975` removed) to know
/// whether it concerns it: the sender's address, whether the sender came with the message, and the piece the sender
/// is (its address and cell) when it is an underground piece. Every connection in the city hears every such
/// message, so it is decoded once per message and shared ([`piece_message`]); a connection it cannot concern then
/// returns after comparing a few integers.
#[derive(Clone, Copy)]
struct PieceMessage {
    addr: u64,
    has_sender: bool,
    piece: Option<(*const (), i32, i32)>,
}

/// The decoded form of `msg` ([`PieceMessage`]), decoded on the first call for this message and then reused.
fn piece_message(msg: &MessageRef) -> PieceMessage {
    let same = |held: &Weak<dyn framework::message2::Message2>, d: &PieceMessage| {
        std::ptr::addr_eq(held.as_ptr(), Rc::as_ptr(msg)) && d.addr == msg.get_data(1)
    };
    if let Some(d) = LAST_PIECE_MESSAGE.with(|c| c.borrow().as_ref().and_then(|(m, d)| same(m, d).then_some(*d))) {
        return d;
    }
    let (addr, sender) = msg_void1(msg);
    let piece = sender.as_ref().and_then(|o| o.as_underground_occupant()).map(|u| {
        let (mut x, mut z) = (0i32, 0i32);
        u.get_cell(&mut x, &mut z);
        (Rc::as_ptr(&u).cast::<()>(), x, z)
    });
    let d = PieceMessage { addr, has_sender: sender.is_some(), piece };
    LAST_PIECE_MESSAGE.with(|c| *c.borrow_mut() = Some((Rc::downgrade(msg), d)));
    d
}

/// This exists only in Avenue: runs `f` with underground connections not adopting foreign placed pieces
/// (`0x8b87a974` from another occupant) in a live (non-deterministic) giant city replay.
pub fn with_giant_replay_defer_underground_connections<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            PORT_GIANT_REPLAY_DEFER_UNDERGROUND_CONNECTIONS.with(|on| on.set(self.0));
        }
    }
    let _restore = Restore(PORT_GIANT_REPLAY_DEFER_UNDERGROUND_CONNECTIONS.with(|on| on.replace(true)));
    f()
}

/// This exists only in Avenue: whether underground connections skip adopting foreign placed pieces during a live
/// giant replay.
pub fn giant_replay_defer_underground_connections() -> bool {
    !framework::clock::deterministic() && PORT_GIANT_REPLAY_DEFER_UNDERGROUND_CONNECTIONS.with(Cell::get)
}

#[cfg(test)]
thread_local! {
    /// The message occupants decoded so far (each `take_unknown` of a message's occupant).
    static MESSAGE_DECODES: Cell<u64> = const { Cell::new(0) };
}

use crate::thread_state::THREAD_STATE;
/// The slots of UndergroundOccupant called from here and from UndergroundNetworkTool: the
/// interface moved down to av_api (`UndergroundOccupant`), which the terrain view also calls.
pub use av_iface::UndergroundOccupant as UndergroundOccupantVirtuals;
use framework::cast::*;

/// Occupant-message ID that this connection forwards.
pub const MSG_OCCUPANT_99EF1142: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_99EF1143: u32 = <msg::OccupantRemoved as MessageId>::ID;
/// Sent to the 0x99ef1142 and 0x99ef1143 occupants. `DoMessage` handles them, and shutdown removes the notifications.
pub const MSG_UNDERGROUND_CONNECTION_8B87A974: u32 = 0x8b87_a974;
pub const MSG_UNDERGROUND_CONNECTION_8B87A975: u32 = 0x8b87_a975;
/// `DoMessage` handles the building leaving the connection.
pub const MSG_8B8B2CEE: u32 = 0x8b8b_2cee;
/// `DoMessage`: when the two data items differ in their field at offset 4, the geometry is rebuilt.
pub const MSG_A6B79602: u32 = <msg::ViewChanged as MessageId>::ID;
/// A second IID that interface lookup accepts, in addition to the class ID.
pub const IID_UNDERGROUND_CONNECTION_OCCUPANT_2: u32 = 0xa976_4c8c;
/// IID of the model-instance interface, as interface answers it.
pub const IID_IS3D_MODEL_INSTANCE: u32 = 0x26a6_8449;
/// Depth of the trench below the building, in units. Used when creating the piece model and handling messages.
pub const TRENCH_DEPTH: f32 = -15.0;
/// Order in which the highlight's four corners are emitted.
pub const HIGHLIGHT_CORNERS: [usize; 4] = [1, 0, 2, 3];
/// Vertex color of the highlight.
pub const HIGHLIGHT_COLOR: u32 = 0x64e8_877f;

/// The original's virtual calls on the complete object (the subclass: pipe, subway), which is installed with
/// [`UndergroundConnectionOccupant::set_this`].
pub trait UndergroundConnectionThis {
    /// O objeto completo como OccupantInterface (slots 4 Shutdown, 5 `IsInitialized`, 7 `GetType`,
    /// 8 `GetPosition`, 15 `PostOccupantMessage`).
    fn occupant(&self) -> Rc<dyn OccupantInterface>;
    /// The message target subobject of the notifications.
    fn message_target(&self) -> TargetRef;
    /// Looks up the underground occupant interface of an occupant, as `query_occupant_interface`
    /// does. Pure here.
    fn query_occupant_interface(&self, occ: &Rc<dyn OccupantInterface>) -> Option<Rc<dyn UndergroundOccupantVirtuals>>;
    /// Updates the network occupant (`update_network_occupant`). The body of this class, unless
    /// overridden.
    fn update_network_occupant(&self);
    /// The model-instance interface of the complete object, which the model-state-change handler passes to the renderer.
    fn model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>>;
}

/// `SL::spMS2`.
fn sl_ms2() -> Option<Rc<dyn MsgServer2>> {
    ctx().try_ms2()
}

/// The object's own address, stored with occupant messages when they are posted.
fn occ_addr(o: &dyn OccupantInterface) -> u64 {
    std::ptr::from_ref::<dyn OccupantInterface>(o).cast::<()>() as u64
}

/// The message's void1 value (`get_data`): the address and, as the port does not dereference addresses,
/// the occupant that the sender stored as the message's unknown pointer (the same object).
fn msg_void1(msg: &MessageRef) -> (u64, Option<Rc<dyn OccupantInterface>>) {
    #[cfg(test)]
    MESSAGE_DECODES.with(|n| n.set(n.get() + 1));
    let addr = msg.get_data(1);
    let occ = framework::message2::take_unknown::<dyn OccupantInterface>(&**msg);
    (addr, occ)
}

fn same_underground(a: &Rc<dyn UndergroundOccupantVirtuals>, b: &Rc<dyn UndergroundOccupantVirtuals>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// `f168 = ptr - 8` of Read: the port does not adjust pointers; it asks the read OccupantInterface for the
/// UndergroundOccupant (0x4a10afc2), like the pipe's `QueryOccupantInterface`.
fn underground_of(o: &Rc<dyn OccupantInterface>) -> Option<Rc<dyn UndergroundOccupantVirtuals>> {
    o.as_underground_occupant()
}

/// Writes the bool as one byte (`SetUint8`).
fn write_bool(s: &dyn OStream, b: bool) {
    s.set_uint8(u8::from(b));
}

/// operator>>(IStream&, bool&): `GetUint8`, != 0.
fn read_bool(s: &dyn IStream) -> bool {
    let mut b = 0u8;
    s.get_uint8(&mut b);
    b != 0
}

const IDENTITY4: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// `CreatePieceModel`'s model key (`movabsq $0xbadb57f15ad0e817`: type 0x5ad0e817, group 0xbadb57f1).
pub const PIECE_MODEL_TYPE: u32 = 0x5ad0_e817;
pub const PIECE_MODEL_GROUP: u32 = 0xbadb_57f1;
/// `CreatePieceModel`'s wall/floor texture group (`movabsq $0x891b0e1a7ab50e44`).
pub const WALL_TEX_GROUP: u32 = 0x891b_0e1a;

/// x86 `minss a, b` with the operands as `CreatePieceModel` loads them: `a < b ? a : b` (NaN gives b).
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}
/// x86 `maxss a, b`: `a > b ? a : b` (NaN gives b).
fn maxss(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}
/// A flat row-major 4x4 matrix as rows, and back.
fn rows(m: &[f32; 16]) -> [[f32; 4]; 4] {
    [[m[0], m[1], m[2], m[3]], [m[4], m[5], m[6], m[7]], [m[8], m[9], m[10], m[11]], [m[12], m[13], m[14], m[15]]]
}
fn flat(r: &[[f32; 4]; 4]) -> [f32; 16] {
    let mut m = [0f32; 16];
    for (i, row) in r.iter().enumerate() {
        m[i * 4..i * 4 + 4].copy_from_slice(row);
    }
    m
}

/// O `DrawContext` que [`UndergroundConnectionOccupant::draw`] usa, além do
/// [`crate::underground_occupant::UndergroundDrawContext`].
pub trait ConnectionDrawContext: crate::underground_occupant::UndergroundDrawContext {
    /// Sets the shade of the model instance, with a null color.
    fn set_model_shade(&mut self, inst: &Rc<dyn ModelInstanceInterface>);
}

/// `**binding`: a textura do TextureBindingRef (o primeiro campo).
fn binding_texture(b: &TextureBindingRef) -> u32 {
    b.texture(0)
}

/// The connection kind of the object that the interface query returns: pure in
/// `UndergroundConnectionOccupant` (the subclass says which network the connection is).
pub trait UndergroundConnectionKind {
    fn connection_kind(&self) -> u32;
}
// The face QI(0x8a139184) answers (the class ID used as an IID; 0xa9764c8c gives the same object).
framework::interface_id!(dyn UndergroundConnectionKind = CLSID_UNDERGROUND_CONNECTION_OCCUPANT);

thread_local! {
    /// Maps texture resource ID to its binding.
    pub static TEX_RES_ID_TO_INFO_MAP: RefCell<UnorderedMap<u32, Option<Rc<TextureBindingRef>>>> =
        RefCell::new(UnorderedMap::new());
    /// Current zoom level.
    pub static CUR_ZOOM: Cell<i32> = const { Cell::new(0) };
    /// Resource manager, held with an added reference. Released at static shutdown.
    pub static RES_MAN: RefCell<Option<Rc<dyn persist::iface::PersistResourceManagerInterface>>> = const { RefCell::new(None) };
    /// Factory that creates texture bindings.
    pub static TEXTURE_BINDING_FACTORY: RefCell<Option<Rc<dyn TextureBindingFactoryInterface>>> = const { RefCell::new(None) };
}

fn renderer_slot_10(r: &dyn av_iface::Render3DInterface) {
    let _ = r.get_draw_context();
}

fn packed(s: PackedRenderStateBits) -> u64 {
    u64::from(s.state) | (u64::from(s.mask)) << 32
}

/// Sets up the packed render states. Does nothing without a renderer; otherwise asks the renderer to build the trench, piece and highlight states.
pub fn setup_packed_render_state() {
    let Some(r) = ctx().try_renderer() else { return };
    renderer_slot_10(&*r);
    let mut s = PackedRenderStateBits::default();
    s.pack_render_state(true, true, true, false, false, 1, false, 3, -1, -1, -1, -1.0, 1, -1);
    TRENCH_PACKED_RENDER_STATE.with(|c| c.set(packed(s)));
    let mut s = PackedRenderStateBits::default();
    s.pack_render_state(true, true, true, false, true, 1, false, 3, 4, 5, -1, -1.0, 1, -1);
    THREAD_STATE.with(|tls| tls.underground_connection_occupant_m_piece_packed_render_state.set(packed(s)));
    let mut s = PackedRenderStateBits::default();
    s.pack_render_state(true, true, true, false, true, 0, false, 3, 4, 5, -1, -1.0, 1, -1);
    HIGHLIGHT_PACKED_RENDER_STATE.with(|c| c.set(packed(s)));
}

/// Releases the resource manager.
pub fn static_shutdown() -> bool {
    let old = RES_MAN.with(|s| s.borrow_mut().take());
    drop(old);
    true
}

/// [`static_shutdown`] in the form of the application's callback (the `void*` is ignored).
fn static_shutdown_cb(_p: *mut std::ffi::c_void) -> bool {
    static_shutdown()
}

/// Runs only once: takes the resource manager (with an added reference) and registers static shutdown with the engine's shutdown callbacks. Always returns true.
pub fn static_init() -> bool {
    if THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.sb_piece_connections_inited)) {
        return true;
    }
    THREAD_STATE.with(|tls| tls.sb_piece_connections_inited.set(true));
    let rm = ctx().try_rm();
    RES_MAN.with(|s| *s.borrow_mut() = rm);
    let app = ctx().sc4();
    app.register_shutdown_callback_function(Some(static_shutdown_cb), std::ptr::null_mut());
    true
}

/// Writes the vertex count as a u32, then for each vertex: x, y, z, u, v as f32, and the four color bytes.
pub fn write_to_stream(os: &dyn OStream, v: &[VfV3fC4ubT2f]) {
    let n = v.len().trunc::<u32>();
    os.set_uint32(n);
    for p in v {
        os.set_float32(p.x);
        os.set_float32(p.y);
        os.set_float32(p.z);
        os.set_float32(p.u);
        os.set_float32(p.v);
        for &c in &p.color {
            os.set_uint8(c);
        }
    }
}

/// The inverse of [`write_to_stream`], after resizing the vector to the count read. If the count cannot be read, zero is used.
pub fn read_from_stream(is: &dyn IStream, v: &mut Vec<VfV3fC4ubT2f>) {
    let mut n = 0u32;
    is.get_uint32(&mut n);
    // The count comes from the save: grow as vertices arrive and stop at the first failed read.
    v.clear();
    for _ in 0..n {
        if is.get_error() {
            break;
        }
        v.push(VfV3fC4ubT2f::default());
        let p = v.last_mut().unwrap();
        is.get_float32(&mut p.x);
        is.get_float32(&mut p.y);
        is.get_float32(&mut p.z);
        is.get_float32(&mut p.u);
        is.get_float32(&mut p.v);
        for c in &mut p.color {
            is.get_uint8(c);
        }
    }
}

/// Stores the zoom level. Then, in table order, releases each texture binding and requests a replacement from the binding factory (`GetBindingByKey`), keyed by {0x7ab50e44, 0x1abe787d, ID + zoom}.
pub fn change_zoom_level(zoom: i32) {
    CUR_ZOOM.with(|z| z.set(zoom));
    let factory = TEXTURE_BINDING_FACTORY.with(|f| f.borrow().clone());
    TEX_RES_ID_TO_INFO_MAP.with(|m| {
        for (&id, binding) in m.borrow_mut().iter_mut() {
            binding.take();
            let key = PersistResourceKey {
                type_id: TEX_TYPE_UNDERGROUND,
                group_id: TEX_GROUP_UNDERGROUND,
                instance_id: id.wrapping_add(zoom.cast_unsigned()),
            };
            *binding = factory.as_ref().expect("spTextureBindingFactory").get_binding_by_key(&key);
        }
    });
}

/// Custom geometry description: each subclass supplies its own static (pipe or subway), which `Init` stores. Holds the fields that geometry creation, piece-model creation and drawing read.
#[derive(Clone, Debug, Default)]
pub struct ConnectionGeometryInfo {
    /// Instances of the wall (`wall_texture`) and floor (`floor_texture`) textures (group
    /// 0x891b0e1a).
    pub wall_texture_instance: u32,
    pub floor_texture_instance: u32,
    /// Instance of the piece texture (`piece_texture`, group 0x1abe787d).
    pub piece_texture_instance: u32,
    /// Instances of the two piece models.
    pub piece_model_instance: u32,
    pub piece_model2_instance: u32,
    /// The piece's vertices, and how many (`vertices.len()`).
    pub vertices: Vec<VfV3fC4ubT2f>,
    /// Indexes into the vertices (the top ones get y = 0, the bottom ones the
    /// depth); how many of each.
    pub top_vertex_indices: Vec<i32>,
    pub bottom_vertex_indices: Vec<i32>,
    pub vertex_index_count: u32,
    /// Whether the piece faces the camera.
    pub faces_camera: bool,
    /// U by vertex pairs, and quads shaded one by one when drawn.
    pub shaded_by_quads: bool,
    /// Subtracted from the bottom vertices' depth.
    pub bottom_depth_offset: f32,
}

/// Texture U coordinates for the four corners.
pub const K_TEXTURE_U: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
pub const K_TEXTURE_V: [f32; 4] = [0.0, 1.0, 1.0, 0.0];
/// (x, y) neighbour offsets scanned during init: the four orthogonal neighbours, then the four diagonals.
pub const NEIGHBOUR_OFFSETS: [(i32, i32); 8] = [(-1, 0), (0, -1), (1, 0), (0, 1), (-1, -1), (1, -1), (1, 1), (-1, 1)];

/// A `VerticalPieceVerts` entry from its raw words (x, y, z bits, color bytes, u, v bits).
fn vtx(x: u32, y: u32, z: u32, color: [u8; 4], u: u32, v: u32) -> VfV3fC4ubT2f {
    VfV3fC4ubT2f {
        x: f32::from_bits(x),
        y: f32::from_bits(y),
        z: f32::from_bits(z),
        color,
        u: f32::from_bits(u),
        v: f32::from_bits(v),
    }
}

/// Geometry for the pipe connection: 12 vertices for the vertical piece, with 6 top and 6 bottom vertex indices.
pub fn pipe_custom_geometry_info() -> ConnectionGeometryInfo {
    ConnectionGeometryInfo {
        wall_texture_instance: 0x95a8d70,
        floor_texture_instance: 0xe95a8d8d,
        piece_texture_instance: 0xa08b06e,
        piece_model_instance: 0x6a089741,
        piece_model2_instance: 0x6a089740,
        vertices: vec![
            vtx(0xc0000000, 0x00000000, 0x00000000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0xc0000000, 0x00000000, 0x00000000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0xbfcf1aa0, 0x00000000, 0x3f96872b, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0xbfcf1aa0, 0x00000000, 0x3f96872b, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0xbf1e353f, 0x00000000, 0x3ff374bc, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0xbf1e353f, 0x00000000, 0x3ff374bc, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0x3f1e353f, 0x00000000, 0x3ff374bc, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0x3f1e353f, 0x00000000, 0x3ff374bc, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0x3fcf1aa0, 0x00000000, 0x3f96872b, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0x3fcf1aa0, 0x00000000, 0x3f96872b, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0x40000000, 0x00000000, 0x00000000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0x40000000, 0x00000000, 0x00000000, [0, 0, 0, 0], 0x00000000, 0x00000000),
        ],
        top_vertex_indices: vec![0, 2, 4, 6, 8, 10],
        bottom_vertex_indices: vec![1, 3, 5, 7, 9, 11],
        vertex_index_count: 6,
        faces_camera: true,
        shaded_by_quads: false,
        bottom_depth_offset: f32::from_bits(0x00000000),
    }
}

/// Geometry for the subway connection: 10 vertices for the vertical piece, with 5 top and 5 bottom vertex indices.
pub fn subway_custom_geometry_info() -> ConnectionGeometryInfo {
    ConnectionGeometryInfo {
        wall_texture_instance: 0x95a8d70,
        floor_texture_instance: 0xe95a8d8d,
        piece_texture_instance: 0x6a4e6066,
        piece_model_instance: 0xad80000,
        piece_model2_instance: 0x0,
        vertices: vec![
            vtx(0xc0f00000, 0x00000000, 0xc0f00000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0xc0f00000, 0x00000000, 0xc0f00000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0xc0f00000, 0x00000000, 0x40f00000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0xc0f00000, 0x00000000, 0x40f00000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0x40f00000, 0x00000000, 0x40f00000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0x40f00000, 0x00000000, 0x40f00000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0x40f00000, 0x00000000, 0xc0f00000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0x40f00000, 0x00000000, 0xc0f00000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0xc0f00000, 0x00000000, 0xc0f00000, [0, 0, 0, 0], 0x00000000, 0x00000000),
            vtx(0xc0f00000, 0x00000000, 0xc0f00000, [0, 0, 0, 0], 0x00000000, 0x00000000),
        ],
        top_vertex_indices: vec![0, 2, 4, 6, 8],
        bottom_vertex_indices: vec![1, 3, 5, 7, 9],
        vertex_index_count: 5,
        faces_camera: false,
        shaded_by_quads: true,
        bottom_depth_offset: f32::from_bits(0x40400000),
    }
}

/// The fields that the bodies here use of `UndergroundConnectionOccupant`.
/// Unlike the original game, the base `Occupant` is the `occ` field of av_lib; the message target
/// and the model instance belong to the complete subclass, installed with [`Self::set_this`]
/// (the original's virtual calls go through it).
pub struct UndergroundConnectionOccupant {
    /// A base `Occupant`: its count, holder, type and flags.
    pub occ: ::av_lib::occupant::Occupant,
    /// The complete object (the virtual calls of `this`).
    pub this: RefCell<Option<Weak<dyn UndergroundConnectionThis>>>,
    /// The wall's texture binding (when drawn, `**fa0` is the texture).
    pub wall_texture: RefCell<Option<Rc<TextureBindingRef>>>,
    /// The floor's texture binding.
    pub floor_texture: RefCell<Option<Rc<TextureBindingRef>>>,
    /// The highlight's list of `VfV3fC4ubT2f` vertices.
    pub highlight: RefCell<Vec<VfV3fC4ubT2f>>,
    /// The piece's texture binding.
    pub piece_texture: RefCell<Option<Rc<TextureBindingRef>>>,
    /// The piece's list of `VfV3fC4ubT2f` vertices.
    pub piece: RefCell<Vec<VfV3fC4ubT2f>>,
    /// Plain-data state, see [`UndergroundConnectionState`].
    pub(crate) st: RefCell<UndergroundConnectionState>,
    /// The piece's two model instances (with reference).
    pub model: RefCell<Option<Rc<dyn ModelInstanceInterface>>>,
    pub model2: RefCell<Option<Rc<dyn ModelInstanceInterface>>>,
    /// The four lists of `VfV3fC4ubT2f` vertices of the walls.
    pub walls: RefCell<[Vec<VfV3fC4ubT2f>; 4]>,
    /// The floor's list of `VfV3fC4ubT2f` vertices.
    pub floor: RefCell<Vec<VfV3fC4ubT2f>>,
    /// The connection's underground occupant.
    pub underground_occupant: RefCell<Option<Rc<dyn UndergroundOccupantVirtuals>>>,
    /// The building (with an added reference).
    pub building_occupant: RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// A 3D transform.
    pub transform: RefCell<Transform>,
    /// The custom geometry info that Init sets (other sheet); read without a null test.
    pub custom_geometry: RefCell<Option<Rc<ConnectionGeometryInfo>>>,
}

/// Plain-data state of [`UndergroundConnectionOccupant`], kept behind one `RefCell` (`Send + Sync`, no handles).
#[derive(Clone, Debug)]
pub(crate) struct UndergroundConnectionState {
    /// Two 4x4 matrices (identity in the constructor; drawing and piece model creation write the
    /// translation in column 3).
    pub(crate) model_matrix: [f32; 16],
    pub(crate) piece_matrix: [f32; 16],
    /// The connection's cell (x, z).
    pub(crate) cell_x: i32,
    pub(crate) cell_z: i32,
    /// The building's height (its y coordinate).
    pub(crate) building_height: f32,
    /// The bottom height (building - 15, or that of the underground occupant).
    pub(crate) base_height: f32,
    /// The index into the watered state colour table.
    pub(crate) watered_state: i32,
    /// The connection's ID (set at init; written and read).
    pub(crate) connection_id: u32,
    /// Set when the data is read.
    pub(crate) loaded: bool,
    /// The occupant type (the subclass's init writes it). The `occ` has its own; whoever calls `occ` after init
    /// (the base's init, another card) must copy this one.
    pub(crate) occupant_type: u32,
    /// How many walls were built.
    pub(crate) wall_count: u32,
    /// The top heights of the four corners.
    pub(crate) top_heights: [f32; 4],
    /// Whether the model has already changed state.
    pub(crate) model_state_changed: bool,
    /// The bounding box.
    pub(crate) bounding_box: [[f32; 3]; 2],
    /// The four corners, each a vertex of type `VfV3fC4ubT2f` (24 bytes each).
    pub(crate) corners: [VfV3fC4ubT2f; 4],
    /// Three floating-point coordinates.
    pub(crate) position: [f32; 3],
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<UndergroundConnectionState>();
};

impl UndergroundConnectionOccupant {
    #[inline]
    pub(crate) fn model_matrix_get(&self) -> [f32; 16] {
        self.st.borrow().model_matrix
    }
    #[inline]
    pub(crate) fn model_matrix_set(&self, v: [f32; 16]) {
        self.st.borrow_mut().model_matrix = v;
    }
    #[inline]
    pub(crate) fn piece_matrix_get(&self) -> [f32; 16] {
        self.st.borrow().piece_matrix
    }
    #[inline]
    pub(crate) fn piece_matrix_set(&self, v: [f32; 16]) {
        self.st.borrow_mut().piece_matrix = v;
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
    pub(crate) fn building_height_get(&self) -> f32 {
        self.st.borrow().building_height
    }
    #[inline]
    pub(crate) fn building_height_set(&self, v: f32) {
        self.st.borrow_mut().building_height = v;
    }
    #[inline]
    pub(crate) fn base_height_get(&self) -> f32 {
        self.st.borrow().base_height
    }
    #[inline]
    pub(crate) fn base_height_set(&self, v: f32) {
        self.st.borrow_mut().base_height = v;
    }
    #[inline]
    pub(crate) fn watered_state_get(&self) -> i32 {
        self.st.borrow().watered_state
    }
    #[inline]
    pub(crate) fn watered_state_set(&self, v: i32) {
        self.st.borrow_mut().watered_state = v;
    }
    #[inline]
    pub(crate) fn connection_id_get(&self) -> u32 {
        self.st.borrow().connection_id
    }
    #[inline]
    pub(crate) fn connection_id_set(&self, v: u32) {
        self.st.borrow_mut().connection_id = v;
    }
    #[inline]
    pub(crate) fn loaded_get(&self) -> bool {
        self.st.borrow().loaded
    }
    #[inline]
    pub(crate) fn loaded_set(&self, v: bool) {
        self.st.borrow_mut().loaded = v;
    }
    #[inline]
    pub(crate) fn occupant_type_set(&self, v: u32) {
        self.st.borrow_mut().occupant_type = v;
    }
    #[inline]
    pub(crate) fn wall_count_get(&self) -> u32 {
        self.st.borrow().wall_count
    }
    #[inline]
    pub(crate) fn wall_count_set(&self, v: u32) {
        self.st.borrow_mut().wall_count = v;
    }
    #[inline]
    pub(crate) fn top_heights_get(&self) -> [f32; 4] {
        self.st.borrow().top_heights
    }
    #[inline]
    pub(crate) fn top_heights_set(&self, v: [f32; 4]) {
        self.st.borrow_mut().top_heights = v;
    }
    #[inline]
    pub(crate) fn model_state_changed_get(&self) -> bool {
        self.st.borrow().model_state_changed
    }
    #[inline]
    pub(crate) fn model_state_changed_set(&self, v: bool) {
        self.st.borrow_mut().model_state_changed = v;
    }
    #[inline]
    pub(crate) fn bounding_box_get(&self) -> [[f32; 3]; 2] {
        self.st.borrow().bounding_box
    }
    #[inline]
    pub(crate) fn bounding_box_set(&self, v: [[f32; 3]; 2]) {
        self.st.borrow_mut().bounding_box = v;
    }
    #[inline]
    pub(crate) fn corners_get(&self) -> [VfV3fC4ubT2f; 4] {
        self.st.borrow().corners
    }
    #[inline]
    pub(crate) fn corners_set(&self, v: [VfV3fC4ubT2f; 4]) {
        self.st.borrow_mut().corners = v;
    }
    #[inline]
    pub(crate) fn position_get(&self) -> [f32; 3] {
        self.st.borrow().position
    }
    #[inline]
    pub(crate) fn position_set(&self, v: [f32; 3]) {
        self.st.borrow_mut().position = v;
    }
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3 { x: a[0], y: a[1], z: a[2] }
}
fn a3(v: &Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

impl Default for UndergroundConnectionOccupant {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for UndergroundConnectionOccupant {
    /// Dropping the object frees its vectors and four walls. Several shared pointers are not released here: shutdown handles them, and they simply fall away with the object.
    fn drop(&mut self) {}
}

impl UndergroundConnectionOccupant {
    /// Builds a connection with the base occupant and most fields zeroed. The two matrices are identity, the transform is identity (counter 0, scale 1), the vectors are empty, and the three global render states are zero.
    /// The corners, top heights, position and the two trailing fields are also zeroed explicitly rather than left uninitialised.
    pub fn new() -> Self {
        TRENCH_PACKED_RENDER_STATE.with(|c| c.set(0));
        THREAD_STATE.with(|tls| tls.underground_connection_occupant_m_piece_packed_render_state.set(0));
        HIGHLIGHT_PACKED_RENDER_STATE.with(|c| c.set(0));
        let mut t = Transform { generation: 0, ..Transform::default() };
        t.rot.rows = [
            Vector3 { x: 1.0, y: 0.0, z: 0.0 },
            Vector3 { x: 0.0, y: 1.0, z: 0.0 },
            Vector3 { x: 0.0, y: 0.0, z: 1.0 },
        ];
        t.trans_scale = [0.0, 0.0, 0.0, 1.0];
        Self {
            occ: ::av_lib::occupant::Occupant::new(),
            this: RefCell::new(None),
            wall_texture: RefCell::new(None),
            floor_texture: RefCell::new(None),
            highlight: RefCell::new(Vec::new()),
            piece_texture: RefCell::new(None),
            piece: RefCell::new(Vec::new()),
            st: RefCell::new(UndergroundConnectionState {
                model_matrix: IDENTITY4,
                piece_matrix: IDENTITY4,
                cell_x: 0,
                cell_z: 0,
                building_height: 0.0,
                base_height: 0.0,
                watered_state: 0,
                connection_id: 0,
                loaded: false,
                occupant_type: 0,
                wall_count: 0,
                top_heights: [0.0; 4],
                model_state_changed: false,
                bounding_box: [[0.0; 3]; 2],
                corners: [VfV3fC4ubT2f::default(); 4],
                position: [0.0; 3],
            }),

            model: RefCell::new(None),
            model2: RefCell::new(None),
            walls: RefCell::new(Default::default()),
            floor: RefCell::new(Vec::new()),
            underground_occupant: RefCell::new(None),
            building_occupant: RefCell::new(None),
            transform: RefCell::new(t),
            custom_geometry: RefCell::new(None),
        }
    }

    /// A subclasse completa se instala (as virtuais de `this` do original).
    pub fn set_this(&self, this: Weak<dyn UndergroundConnectionThis>) {
        *self.this.borrow_mut() = Some(this);
    }

    fn this(&self) -> Rc<dyn UndergroundConnectionThis> {
        self.this
            .borrow()
            .as_ref()
            .and_then(std::rc::Weak::upgrade)
            .expect("cSC4UndergroundConnectionOccupant: set_this (the complete object)")
    }

    /// Adds a reference, delegating to the base occupant's reference counting.
    pub fn add_ref(&self) -> u32 {
        self.occ.add_ref()
    }

    /// Releases a reference, delegating to the base occupant's release logic.
    pub fn release(&self) -> u32 {
        self.occ.release()
    }

    /// Tears down the connection: releases the floor, wall and piece bindings, empties the seven vectors, and releases the two models, the underground occupant and the building.
    /// If the object is initialized, removes its four spMS2 notifications. Then runs the base shutdown.
    pub fn shutdown(&self) -> bool {
        drop(self.floor_texture.borrow_mut().take());
        drop(self.wall_texture.borrow_mut().take());
        drop(self.piece_texture.borrow_mut().take());
        for w in self.walls.borrow_mut().iter_mut() {
            w.clear();
        }
        self.floor.borrow_mut().clear();
        self.highlight.borrow_mut().clear();
        self.piece.borrow_mut().clear();
        drop(self.model.borrow_mut().take());
        drop(self.model2.borrow_mut().take());
        drop(self.underground_occupant.borrow_mut().take());
        drop(self.building_occupant.borrow_mut().take());
        let this = self.this();
        let occ = this.occupant();
        if occ.is_initialized() {
            let ms2 = sl_ms2().expect("SL::spMS2 (null crashes the original)");
            let target = this.message_target();
            for t in
                [MSG_UNDERGROUND_CONNECTION_8B87A974, MSG_UNDERGROUND_CONNECTION_8B87A975, MSG_8B8B2CEE, MSG_A6B79602]
            {
                ms2.remove_notification(&target, t);
            }
        }
        self.occ.shutdown(&*occ)
    }

    /// Writes version 2 as a u16, then the base occupant's data. If that succeeds, writes the walls (a u32 count and the four vectors), floor, highlight and piece, the cell (two s32), the four heights, the f32, s32 and bool fields, the underground occupant and building, the ID, and the position (three f32).
    /// Returns `true` when the stream reports no error.
    pub fn write(&self, os: &dyn OStream) -> bool {
        os.set_uint16(2);
        let this = self.this();
        if self.occ.write(&*this.occupant(), os) {
            os.set_uint32(self.wall_count_get());
            for w in self.walls.borrow().iter() {
                write_to_stream(os, w);
            }
            write_to_stream(os, &self.floor.borrow());
            write_to_stream(os, &self.highlight.borrow());
            write_to_stream(os, &self.piece.borrow());
            os.set_sint32(self.cell_x_get());
            os.set_sint32(self.cell_z_get());
            for h in self.top_heights_get() {
                os.set_float32(h);
            }
            os.set_float32(self.building_height_get());
            os.set_sint32(self.watered_state_get());
            write_bool(os, self.model_state_changed_get());
            let u = self.underground_occupant.borrow().as_ref().map(|u| u.as_occupant());
            ::av_lib::load_save::write_serializable_rc(os, u.as_ref());
            let b = self.building_occupant.borrow().clone();
            ::av_lib::load_save::write_serializable_rc(os, b.as_ref());
            os.set_uint32(self.connection_id_get());
            for p in self.position_get() {
                os.set_float32(p);
            }
        }
        !os.get_error()
    }

    /// Reads version 2 or fails. Reads the base occupant and, if that succeeds, reads the same fields that Write writes. The s32 values go through a temporary initialized to 0.
    /// Reads the two occupants without adding references, so the previous occupants are dropped when they are swapped out. Marks the geometry as needing a rebuild and the object as loaded.
    /// Returns `true` when the stream reports no error.
    pub fn read(&self, is: &dyn IStream) -> bool {
        let mut ver = 0u16;
        is.get_uint16(&mut ver);
        if ver != 2 {
            return false;
        }
        if self.occ.read(is) {
            let mut n = self.wall_count_get();
            is.get_uint32(&mut n);
            self.wall_count_set(n);
            for w in self.walls.borrow_mut().iter_mut() {
                read_from_stream(is, w);
            }
            read_from_stream(is, &mut self.floor.borrow_mut());
            read_from_stream(is, &mut self.highlight.borrow_mut());
            read_from_stream(is, &mut self.piece.borrow_mut());
            let mut tmp = 0i32;
            is.get_sint32(&mut tmp);
            self.cell_x_set(tmp);
            is.get_sint32(&mut tmp);
            self.cell_z_set(tmp);
            let mut top = self.top_heights_get();
            for h in &mut top {
                is.get_float32(h);
            }
            self.top_heights_set(top);
            let mut f = self.building_height_get();
            is.get_float32(&mut f);
            self.building_height_set(f);
            is.get_sint32(&mut tmp);
            self.watered_state_set(tmp.clamp(0, 1));
            self.model_state_changed_set(read_bool(is));
            let u: Option<Rc<dyn OccupantInterface>> = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            *self.underground_occupant.borrow_mut() = u.as_ref().and_then(underground_of);
            let b: Option<Rc<dyn OccupantInterface>> = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            *self.building_occupant.borrow_mut() = b;
            let mut id = self.connection_id_get();
            is.get_uint32(&mut id);
            self.connection_id_set(id);
            let mut p = self.position_get();
            for v in &mut p {
                is.get_float32(v);
            }
            self.position_set(p);
            self.model_state_changed_set(true);
            self.loaded_set(true);
        }
        !is.get_error()
    }

    /// Draws the connection. If the geometry-dirty flag is set, rebuilds the geometry first.
    /// The highlight is drawn with the highlight render state; an empty highlight list counts as one draw.
    /// Pass 0 draws the floor and the walls with the trench render state, wrapping and filtering set, and returns 2.
    /// Pass 1 sets the self-lit shade from the watered-state colour for the piece. Without the piece flag it draws the piece in one call. With the flag, it draws two vertices at a time, using each triangle's normalized normal for a lighting colour. Then it resets the shade.
    /// The two models are positioned at the piece's translation and their heights, and each mesh gets the extra material flag and render state before being rendered. Finally the shade is reset and the dirty flag is cleared.
    /// When the wall index count exceeds four, only the first four walls are drawn; the original reads past them.
    pub fn draw(&self, ctx: &mut dyn ConnectionDrawContext, highlight: bool) -> i32 {
        if self.model_state_changed_get() {
            self.create_geometry();
        }
        let rs = |c: &'static std::thread::LocalKey<Cell<u64>>| {
            let v = c.with(Cell::get);
            PackedRenderStateBits { state: v.trunc::<u32>(), mask: (v >> 32) as u32 }
        };
        if highlight {
            let h = self.highlight.borrow();
            if h.is_empty() {
                return 1;
            }
            ctx.reset_model_view_transform();
            ctx.set_render_state(&rs(&HIGHLIGHT_PACKED_RENDER_STATE));
            ctx.draw_prims_v3f(1, 10, h.len().trunc::<u32>(), &h);
            return 1;
        }
        if ctx.pass() == 0 {
            let ft = self.floor_texture.borrow().clone();
            if let Some(t) = ft {
                let f = self.floor.borrow();
                if !f.is_empty() {
                    ctx.reset_model_view_transform();
                    ctx.set_render_state(&rs(&TRENCH_PACKED_RENDER_STATE));
                    ctx.set_texture(binding_texture(&t), 0);
                    ctx.set_tex_wrap_modes(2, 2, 0);
                    ctx.set_tex_filtering(1, 1, 0);
                    ctx.draw_prims_v3f(6, 10, f.len().trunc::<u32>(), &f);
                }
            }
            let wt = self.wall_texture.borrow().clone();
            let Some(wt) = wt else { return 2 };
            if self.wall_count_get() == 0 {
                return 2;
            }
            ctx.reset_model_view_transform();
            ctx.set_render_state(&rs(&TRENCH_PACKED_RENDER_STATE));
            ctx.set_texture(binding_texture(&wt), 0);
            ctx.set_tex_wrap_modes(2, 2, 0);
            ctx.set_tex_filtering(1, 1, 0);
            let walls = self.walls.borrow();
            for w in walls.iter().take(self.wall_count_get() as usize) {
                if !w.is_empty() {
                    ctx.draw_prims_v3f(6, 10, w.len().trunc::<u32>(), w);
                }
            }
            return 2;
        }
        if ctx.pass() == 1 {
            let shade_idx = self.watered_state_get().clamp(0, 1).wrap::<usize>();
            ctx.set_self_lit_shade(&WATERED_STATE_RGBS[shade_idx]);
            let pt = self.piece_texture.borrow().clone();
            if let Some(t) = pt {
                let p = self.piece.borrow();
                if !p.is_empty() {
                    ctx.reset_model_view_transform();
                    ctx.set_render_state(&rs(&TRENCH_PACKED_RENDER_STATE));
                    ctx.set_texture(binding_texture(&t), 0);
                    ctx.set_tex_wrap_modes(3, 3, 0);
                    ctx.set_tex_filtering(1, 1, 0);
                    let n = p.len();
                    if !self.geometry_info().shaded_by_quads {
                        if n != 0 {
                            ctx.draw_prims_v3f(1, 10, n.trunc::<u32>(), &p);
                        }
                    } else if n != 2 {
                        let mut i = 0usize;
                        loop {
                            let pos = |k: usize| [p[k].x, p[k].y, p[k].z];
                            let mut nrm = [0f32; 3];
                            ::av_lib::geometry_utilities::GeometryUtilities::get_normal_to_triangle(
                                &pos(i),
                                &pos(i + 1),
                                &pos(i + 2),
                                &mut nrm,
                            );
                            let len = (nrm[2] * nrm[2] + (nrm[0] * nrm[0] + nrm[1] * nrm[1])).sqrt();
                            let inv = 1.0f32 / len;
                            let v = Vector3 { x: nrm[0] * inv, y: nrm[1] * inv, z: inv * nrm[2] };
                            let r = av_iface::prelude::ctx().renderer();
                            let lm = r.get_lighting_manager().expect("GetLightingManager (null: the original crashes)");
                            let c = lm.get_color_vector(&v);
                            ctx.set_shade(&[c.x, c.y, c.z]);
                            ctx.draw_prims_v3f(1, 10, 4, &p[i..]);
                            i += 2;
                            if n.wrapping_sub(2) <= i {
                                break;
                            }
                        }
                    }
                    ctx.reset_shade();
                }
            }
            for (m, y) in [(&self.model, self.building_height_get()), (&self.model2, self.base_height_get())] {
                let model = m.borrow().clone();
                let Some(model) = model else { continue };
                let pos = self.position_get();
                let mut mm = self.model_matrix_get();
                mm[3] = pos[0];
                mm[7] = y;
                mm[11] = pos[2];
                mm[15] = 1.0;
                self.model_matrix_set(mm);
                ctx.set_model_transform(&mm);
                // Fetch the model's draw attributes.
                let attrs = model.get_draw_attributes();
                // COM_Interface<ModelInstanceInterface, MeshAndMaterialInterface> (0x26a68448).
                if let Some(mam) = model.as_mesh_and_material() {
                    let count = mam.mesh_count();
                    let mut i = 0;
                    while i < count {
                        // Get the material and the mesh at index i.
                        let mat = mam.material_mut(i.cast_unsigned());
                        let mesh = mam.mesh_mut(i.cast_unsigned());
                        {
                            // SAFETY: an interior pointer of the live mesh-and-material (`mam`).
                            let mt = unsafe { &mut *mat };
                            // Set the 0x10 bit in `flags`, then write 0x04 and 0x05 to `b9` and
                            // `ba`.
                            mt.flags |= 0x10;
                            mt.b9 = 0x04;
                            mt.ba = 0x05;
                        }
                        ctx.set_model_shade(&model);
                        ctx.set_render_state_material(mat, &attrs);
                        ctx.render_mesh(mesh);
                        ctx.reset_shade();
                        i += 1;
                    }
                }
            }
            ctx.reset_shade();
        }
        self.model_state_changed_set(false);
        1
    }

    /// The `custom_geometry` value that Init stores; the bodies read it without a null test.
    fn geometry_info(&self) -> Rc<ConnectionGeometryInfo> {
        self.custom_geometry
            .borrow()
            .clone()
            .expect("+0x2f0 tCustomGeometryInfo null (Init not run): the original crashes")
    }

    /// Empties the piece vector and releases the piece texture and the two models. Fetches the piece texture from the texture binding factory, with no null check.
    /// Copies the info's vertices. The height comes from the building's position, or from the building occupant found in the cell.
    /// Loads each model from the resource manager and sets this object as its owner.
    /// Base vertices get y = 0. The depth comes from the underground occupant's query data, or is -15 below the height. The top vertices are placed at the depth difference minus the info's offset. The piece matrix gets the translation (x, height, z).
    /// With vertices, computes the x/z extent and `size` = |max(dz, dx)|. Each vertex gets u = (index >> 1) if the flag is set, otherwise (size/2 + x) / size; v = |y| / size; white colour; and the piece matrix is applied.
    /// Then releases and refetches the floor and wall textures and calls `model_state_changed`.
    /// The building occupant found here is dropped at the end instead of being leaked.
    pub fn create_piece_model(&self) {
        self.piece.borrow_mut().clear();
        drop(self.piece_texture.borrow_mut().take());
        drop(self.model.borrow_mut().take());
        drop(self.model2.borrow_mut().take());
        let info = self.geometry_info();
        let factory = ctx().texture_binding_factory();
        let tex_key = |group: u32, inst: u32| PersistResourceKey {
            type_id: TEX_TYPE_UNDERGROUND,
            group_id: group,
            instance_id: inst,
        };
        *self.piece_texture.borrow_mut() =
            factory.get_binding_by_key(&tex_key(TEX_GROUP_UNDERGROUND, info.piece_texture_instance));
        {
            let mut piece = self.piece.borrow_mut();
            piece.clear();
            piece.extend_from_slice(&info.vertices);
        }
        let building = self.building_occupant.borrow().clone();
        let building = building.or_else(|| Self::find_building_occupant(self.cell_x_get(), self.cell_z_get()));
        if let Some(b) = building {
            let mut p = [0f32; 3];
            b.get_position(&mut p);
            self.building_height_set(p[1]);
        }
        for (inst, slot) in [(info.piece_model_instance, &self.model), (info.piece_model2_instance, &self.model2)] {
            let key = PersistResourceKey { type_id: PIECE_MODEL_TYPE, group_id: PIECE_MODEL_GROUP, instance_id: inst };
            let rm =
                RES_MAN.with(|r| r.borrow().clone()).expect("spResMan null (StaticInit not run): the original crashes");
            let mut found = None;
            if !rm.get_resource(&key, IID_IS3_D_RES_MODEL, &mut found, 0, None) {
                continue;
            }
            let res = found
                .and_then(|f| f.role::<dyn ResModelInterface>())
                .expect("GetResource(0x9ad0e7e3) is no cIS3DResModel");
            let mut inst = None;
            res.get_model_instance(0, &mut inst);
            *slot.borrow_mut() = inst.clone();
            if let Some(m) = inst {
                let me = av_iface::occupant_handle(self.this().occupant());
                m.set_owner(Some(&me));
            }
        }
        {
            let mut piece = self.piece.borrow_mut();
            for &k in &info.top_vertex_indices[..info.vertex_index_count as usize] {
                piece[k.wrap::<usize>()].y = 0.0;
            }
        }
        let ug = self.underground_occupant.borrow().clone();
        let bottom = match ug {
            Some(u) => {
                let (mut a, mut b, mut c, mut d) = (0u32, 0i32, [0f32; 4], 0f32);
                u.get_query_data(&mut a, &mut b, &mut c, &mut d);
                d
            }
            None => TRENCH_DEPTH + self.building_height_get(),
        };
        self.base_height_set(bottom);
        if info.vertex_index_count != 0 {
            let depth = bottom - self.building_height_get();
            let mut piece = self.piece.borrow_mut();
            for &k in &info.bottom_vertex_indices[..info.vertex_index_count as usize] {
                piece[k.wrap::<usize>()].y = depth - info.bottom_depth_offset;
            }
        }
        let (mut min_x, mut max_x, mut min_z, mut max_z) = (0f32, 0f32, 0f32, 0f32);
        for v in self.piece.borrow().iter() {
            min_x = minss(v.x, min_x);
            max_x = maxss(v.x, max_x);
            min_z = minss(v.z, min_z);
            max_z = maxss(v.z, max_z);
        }
        let pos = self.position_get();
        let mut m = self.piece_matrix_get();
        m[3] = pos[0];
        m[7] = self.building_height_get();
        m[11] = pos[2];
        m[15] = 1.0;
        self.piece_matrix_set(m);
        if !self.piece.borrow().is_empty() {
            let size = maxss(max_z - min_z, max_x - min_x).abs();
            let half = 0.5 * size;
            for (i, v) in self.piece.borrow_mut().iter_mut().enumerate() {
                let (x, y, z) = (v.x, v.y, v.z);
                let u = if info.shaded_by_quads {
                    ((i.trunc::<u32>()) >> 1).cast_signed().to_f32_lossy()
                } else {
                    (half + x) / size
                };
                let w = y.abs() / size;
                v.x = ((m[0] * x + m[1] * y) + m[2] * z) + m[3];
                v.y = ((m[4] * x + m[5] * y) + m[6] * z) + m[7];
                v.z = ((x * m[8] + y * m[9]) + z * m[10]) + m[11];
                v.color = [0xff; 4];
                v.u = u;
                v.v = w;
            }
        }
        drop(self.floor_texture.borrow_mut().take());
        drop(self.wall_texture.borrow_mut().take());
        *self.floor_texture.borrow_mut() =
            factory.get_binding_by_key(&tex_key(WALL_TEX_GROUP, info.floor_texture_instance));
        *self.wall_texture.borrow_mut() =
            factory.get_binding_by_key(&tex_key(WALL_TEX_GROUP, info.wall_texture_instance));
        self.model_state_changed();
    }

    /// Empties the highlight and adds the corners in the order 1, 0, 2, 3. Each corner's y is its top height, with colour 0x64e8877f. Then calls `model_state_changed`.
    pub fn create_highlight(&self) {
        self.highlight.borrow_mut().clear();
        let c = self.corners_get();
        let top = self.top_heights_get();
        for &i in &HIGHLIGHT_CORNERS {
            let mut v = c[i];
            v.y = top[i];
            v.color = HIGHLIGHT_COLOR.to_le_bytes();
            self.highlight.borrow_mut().push(v);
        }
        self.model_state_changed();
    }

    /// `h` of 0 empties the highlight; any other value rebuilds it. Then calls `model_state_changed`. The base's highlight bits are not changed.
    pub fn set_highlight(&self, h: i32, _post: bool) {
        if h == 0 {
            self.highlight.borrow_mut().clear();
        } else {
            self.create_highlight();
        }
        self.model_state_changed();
    }

    /// Posts the message through the base implementation.
    /// Messages 0x99ef1142 and 0x99ef1143 also post 0x8b87a974 and 0x8b87a975 with the same payload as the base: this object as void1 and unknown, flag 4 as data2, the type as data3, and the data as data4. Posting is not sent immediately.
    /// Only 0x99ef1146 is sent through the base's send path.
    pub fn post_occupant_message(&self, msg_type: u32, msg_data: u32) {
        let occ = self.this().occupant();
        self.occ.post_occupant_message(&*occ, msg_type, msg_data);
        if msg_type | 1 != MSG_OCCUPANT_99EF1143 {
            return;
        }
        let t = if msg_type == MSG_OCCUPANT_99EF1142 {
            MSG_UNDERGROUND_CONNECTION_8B87A974
        } else {
            MSG_UNDERGROUND_CONNECTION_8B87A975
        };
        self.occ.post_occupant_message(&*occ, t, msg_data);
    }

    /// Handles messages. On 0x8b87a975 from the underground occupant, releases it, marks geometry dirty, and sets the bottom to the position's y minus 15.
    /// On 0x8b87a974, adopts the occupant of the same cell and calls `model_state_changed`. If the message comes from the connection itself, it notifies the underground occupant instead.
    /// On 0x8b8b2cee from the building, releases it, removes this connection from the occupant manager, then calls `update_network_occupant` and `shutdown`.
    /// On 0xa6b79602, if the data field 4 differs between the two messages, rebuilds the geometry.
    /// Always returns `true`.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        let det = framework::clock::deterministic();
        match msg.get_type() {
            MSG_UNDERGROUND_CONNECTION_8B87A975 => {
                if !det {
                    let Some(held) = self.underground_occupant.borrow().as_ref().map(|u| Rc::as_ptr(u).cast::<()>())
                    else {
                        return true;
                    };
                    // Only the removal of the held piece changes anything (a sender without its occupant still
                    // goes on, to fail as the original does).
                    let m = piece_message(msg);
                    if m.addr == 0 || (m.has_sender && m.piece.is_none_or(|(p, _, _)| !std::ptr::eq(p, held))) {
                        return true;
                    }
                }
                let this = self.this();
                let (addr, o) = msg_void1(msg);
                if addr == 0 {
                    return true;
                }
                let o = o.expect("GetVoid1: the cISC4Occupant of SetIGZUnknown");
                let Some(l38) = this.query_occupant_interface(&o) else {
                    return true;
                };
                let same = self.underground_occupant.borrow().as_ref().is_some_and(|c| same_underground(c, &l38));
                if same {
                    drop(self.underground_occupant.borrow_mut().take());
                    self.model_state_changed_set(true);
                    let mut pos = [0f32; 3];
                    this.occupant().get_position(&mut pos);
                    self.base_height_set(pos[1] + TRENCH_DEPTH);
                }
                drop(l38);
            }
            MSG_UNDERGROUND_CONNECTION_8B87A974 => {
                let this = self.this();
                if !det {
                    let m = piece_message(msg);
                    if m.addr != occ_addr(&*this.occupant()) {
                        if giant_replay_defer_underground_connections() {
                            return true;
                        }
                        // Only a piece placed on this connection's cell changes anything (a sender without its
                        // occupant still goes on, to fail as the original does).
                        let here = (self.cell_x_get(), self.cell_z_get());
                        if (m.addr == 0 || m.has_sender) && m.piece.is_none_or(|(_, x, z)| (x, z) != here) {
                            return true;
                        }
                    }
                }
                let (addr, o) = msg_void1(msg);
                let found = if addr != 0 {
                    this.query_occupant_interface(o.as_ref().expect("GetVoid1: the cISC4Occupant of SetIGZUnknown"))
                } else {
                    None
                };
                if let Some(l38) = found {
                    let (mut x, mut z) = (0i32, 0i32);
                    l38.get_cell(&mut x, &mut z);
                    if self.cell_x_get() == x && self.cell_z_get() == z {
                        drop(self.underground_occupant.borrow_mut().take());
                        *self.underground_occupant.borrow_mut() = Some(l38.clone());
                        self.model_state_changed();
                    }
                    drop(l38);
                    return true;
                }
                if addr == occ_addr(&*this.occupant()) {
                    let u = self.underground_occupant.borrow().clone();
                    if let Some(u) = u {
                        u.slot_108(true);
                    }
                }
            }
            MSG_8B8B2CEE => {
                let this = self.this();
                let addr = msg.get_data(1);
                if addr == 0 {
                    return true;
                }
                let cur = self.building_occupant.borrow().as_ref().map(|b| Rc::as_ptr(b).cast::<()>() as u64);
                if cur != Some(addr) {
                    return true;
                }
                drop(self.building_occupant.borrow_mut().take());
                let mgr = ctx().occupant_manager();
                let me = this.occupant();
                mgr.remove_occupant(Some(&me), false, 0);
                this.update_network_occupant();
                me.shutdown();
            }
            MSG_A6B79602 => {
                let (a, b) = (
                    <msg::ViewChanged as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().camera_ptr,
                    <msg::ViewChanged as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().view_ptr,
                );
                // SAFETY: the senders of 0xa6b79602 store pointers to live structs in data 1 and 2
                // (the original reads +4 of both without a check).
                let pa = unsafe { (a as *const u32).add(1) };
                // SAFETY: as above for the second struct.
                let pb = unsafe { (b as *const u32).add(1) };
                // SAFETY: `pa` is inside the first live struct.
                let fa = unsafe { *pa };
                // SAFETY: `pb` is inside the second live struct.
                let fb = unsafe { *pb };
                if fa != fb {
                    self.create_geometry();
                }
            }
            _ => {}
        }
        true
    }

    // Runs static init once. If already initialized, returns `true`.
    // Otherwise initializes the base with the ID and info. If not loaded, releases the underground occupant and the building.
    // Computes the cell from the position and stores the height and the height minus 15. Copies the terrain corner altitudes, computes the four corners from the cell corner positions and truncated cell widths, with y = altitude - 15 and the texture coordinates. Both matrices are set to identity, and the packed render state is set up. Marks the object initialized and geometry dirty.
    // Looks for an underground occupant in the cell. If none is found, checks the eight neighbours for an underground occupant or a connection of the same kind. Any neighbour that is not loaded gets network occupants placed with the network tool for the given type, then the cell is searched again.
    // If found, calls `update_network_occupant`. Computes the bounding box, registers the four spMS2 notifications, and returns `true`.
    // `net_iid` and `net_type` are the interface ID and network type supplied by the complete object.
    pub fn init_with(&self, id: u32, info: Rc<ConnectionGeometryInfo>, net_iid: u32, net_type: u32) -> bool {
        if !THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.sb_piece_connections_inited)) {
            static_init();
        }
        let this = self.this();
        let occ = this.occupant();
        if occ.is_initialized() {
            return true;
        }
        self.occ.init(&*occ);
        self.connection_id_set(id);
        *self.custom_geometry.borrow_mut() = Some(info);
        if !self.loaded_get() {
            drop(self.underground_occupant.borrow_mut().take());
            drop(self.building_occupant.borrow_mut().take());
        }
        let city = ctx().city();
        let mut p = [0f32; 3];
        occ.get_position(&mut p);
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(p[0], p[2], &mut cx, &mut cz);
        self.cell_x_set(cx);
        self.cell_z_set(cz);
        self.building_height_set(p[1]);
        self.base_height_set(p[1] + TRENCH_DEPTH);
        let terrain = city.get_terrain().expect("GetTerrain (null: the original crashes)");
        let mut top = [0f32; 4];
        terrain.get_cell_corner_altitudes(cx.cast_unsigned(), cz.cast_unsigned(), &mut top);
        self.top_heights_set(top);
        let (mut fx, mut fz) = (0f32, 0f32);
        city.cell_corner_to_position(cx, cz, &mut fx, &mut fz);
        let wx = city.cell_width_x().trunc_sat::<i32>();
        let wz = city.cell_width_z().trunc_sat::<i32>();
        let z1 = wz.to_f32_lossy() + fz;
        let x2 = wx.to_f32_lossy() + fx;
        let mut c = self.corners_get();
        let pos = [
            [fx, top[0] + TRENCH_DEPTH, fz],
            [fx, top[1] + TRENCH_DEPTH, z1],
            [x2, top[2] + TRENCH_DEPTH, z1],
            [x2, TRENCH_DEPTH + top[3], fz],
        ];
        for i in 0..4 {
            c[i].x = pos[i][0];
            c[i].y = pos[i][1];
            c[i].z = pos[i][2];
            c[i].u = K_TEXTURE_U[i];
            c[i].v = K_TEXTURE_V[i];
        }
        self.corners_set(c);
        self.model_matrix_set(IDENTITY4);
        self.piece_matrix_set(IDENTITY4);
        setup_packed_render_state();
        self.watered_state_set(1);
        self.model_state_changed_set(true);
        drop(self.underground_occupant.borrow_mut().take());
        let find = |x: i32, z: i32| -> Option<Rc<dyn UndergroundOccupantVirtuals>> {
            crate::underground_network_tool::UndergroundNetworkTool::find_underground_occupant(x, z, net_iid)
        };
        *self.underground_occupant.borrow_mut() = find(cx, cz);
        if self.underground_occupant.borrow().is_none() {
            for (dx, dz) in NEIGHBOUR_OFFSETS {
                let (nx, nz) = (cx + dx, cz + dz);
                let hit = find(nx, nz).is_some()
                    || crate::underground_network_tool::UndergroundNetworkTool::find_underground_connection_occupant(
                        nx, nz, net_iid,
                    )
                    .is_some();
                if hit && !self.loaded_get() {
                    let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager()");
                    let tool = nm
                        .get_network_tool(NetworkManager_eNetworkType(net_type as _), false)
                        .expect("GetNetworkTool (null: the original crashes)");
                    tool.init();
                    tool.place_network_occupants(cx, cz, nx, nz, 0, None, true, -1);
                    tool.shutdown();
                }
            }
            *self.underground_occupant.borrow_mut() = find(cx, cz);
            if self.underground_occupant.borrow().is_some() {
                this.update_network_occupant();
            }
        } else {
            this.update_network_occupant();
        }
        let (mut a, mut b) = ([0f32; 3], [0f32; 3]);
        self.compute_bounding_box(&mut a, &mut b);
        self.bounding_box_set([a, b]);
        let ms2 = sl_ms2().expect("SL::spMS2 (null crashes the original)");
        let target = this.message_target();
        for t in [MSG_UNDERGROUND_CONNECTION_8B87A974, MSG_UNDERGROUND_CONNECTION_8B87A975, MSG_8B8B2CEE, MSG_A6B79602]
        {
            ms2.add_notification(&target, t);
        }
        true
    }
    /// Starts the piece matrix as the identity. If the info flag is set, multiplies it by the Y rotation from the camera's first view angle.
    /// Sets the piece matrix translation to (x, height, z).
    /// The model matrix is the identity times the Y rotation of the zoom-and-rotation angle, with the same translation.
    /// Then calls `create_piece_model`, `create_walls` and `create_floor`.
    pub fn create_geometry(&self) {
        let info = self.geometry_info();
        let vu = ctx().view_utility_statics();
        let mut piece = Matrix4 { m: rows(&IDENTITY4) };
        if info.faces_camera {
            let (mut a, mut b, mut c) = (0f32, 0f32, 0f32);
            vu.get_camera_view_angles(&mut a, &mut b, &mut c);
            let co = framework::x86_libm::cosf(a);
            let si = framework::x86_libm::sinf(-a);
            let t30 = co * 0.0;
            let t31 = 0.0 * si;
            let r = Matrix4 {
                m: [
                    [co - t31, 0.0, si + t30, 0.0],
                    [t30 - t31, 1.0, t30 + t31, 0.0],
                    [t30 - si, 0.0, t31 + co, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ],
            };
            piece = crate::operator::mul(&piece, &r);
        }
        let pos = self.position_get();
        let h = self.building_height_get();
        let mut pm = flat(&piece.m);
        pm[3] = pos[0];
        pm[7] = h;
        pm[11] = pos[2];
        pm[15] = 1.0;
        self.piece_matrix_set(pm);

        let (mut zoom, mut rot) = (0i32, 0i32);
        vu.get_zoom_and_rotation(&mut zoom, &mut rot);
        let r = [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let (s, c) = framework::x86_libm::sincosf(vu.get_object_y_rotation_angle(rot));
        let r00 = c * r[0][0] - s * r[0][2];
        let r10 = c * r[1][0] - s * r[1][2];
        let r20 = c * r[2][0] - s * r[2][2];
        let r02 = r[0][2] * c + r[0][0] * s;
        let r12 = r[1][2] * c + r[1][0] * s;
        let r22 = c * r[2][2] + s * r[2][0];
        let m2 = Matrix4 {
            m: [[r00, r[0][1], r02, 0.0], [r10, r[1][1], r12, 0.0], [r20, r[2][1], r22, 0.0], [0.0, 0.0, 0.0, 1.0]],
        };
        let prod = crate::operator::mul(&Matrix4 { m: rows(&IDENTITY4) }, &m2);
        let mut mm = IDENTITY4;
        for (i, row) in prod.m.iter().enumerate() {
            mm[i * 4..i * 4 + 3].copy_from_slice(&row[..3]);
        }
        let h = self.building_height_get();
        mm[3] = pos[0];
        mm[7] = h;
        mm[11] = pos[2];
        mm[15] = 1.0;
        self.model_matrix_set(mm);
        self.create_piece_model();
        self.create_walls();
        self.create_floor();
    }

    pub fn get_gzclsid(&self) -> u32 {
        CLSID_UNDERGROUND_CONNECTION_OCCUPANT
    }

    pub fn has_view_dependent_model(&self) -> bool {
        false
    }

    pub fn get_sort_value(&self, v: &mut u32) {
        *v = CLSID_UNDERGROUND_CONNECTION_OCCUPANT;
    }

    pub fn get_hidden_triangles(&self, a: &mut bool, b: &mut bool, c: &mut bool) {
        Self::hidden_triangles(a, b, c);
    }

    /// Reads none of the object's state. It is called non-virtually on the pipe connection occupant, which is exposed through its `OccupantInterface` interface.
    pub fn hidden_triangles(a: &mut bool, b: &mut bool, c: &mut bool) {
        av_iface::underground_connection_hidden_triangles(a, b, c);
    }

    /// Copies out the stored position.
    pub fn get_position(&self, p: &mut [f32; 3]) {
        *p = self.position_get();
    }

    pub fn set_position(&self, p: &[f32; 3]) {
        self.position_set(*p);
    }

    /// Both ends start at the position (via `get_position`) and grow through the corners. The maximum y comes from the top heights.
    /// Comparisons are ordered so that NaN does not swap the ends.
    pub fn compute_bounding_box(&self, min: &mut [f32; 3], max: &mut [f32; 3]) {
        self.get_position(min);
        self.get_position(max);
        let c = self.corners_get();
        let top = self.top_heights_get();
        for i in 0..4 {
            if min[0] > c[i].x {
                min[0] = c[i].x;
            }
            if min[1] > c[i].y {
                min[1] = c[i].y;
            }
            if min[2] > c[i].z {
                min[2] = c[i].z;
            }
            if c[i].x > max[0] {
                max[0] = c[i].x;
            }
            if top[i] > max[1] {
                max[1] = top[i];
            }
            if c[i].z > max[2] {
                max[2] = c[i].z;
            }
        }
    }

    /// Has the same body as `compute_bounding_box`.
    pub fn get_bounding_box(&self, min: &mut [f32; 3], max: &mut [f32; 3]) {
        self.compute_bounding_box(min, max);
    }

    /// Calls `get_bounding_box` on both ends.
    pub fn get_world_bounds(&self, b: &mut BoundingBox) {
        let (mut lo, mut hi) = (a3(&b.min), a3(&b.max));
        self.get_bounding_box(&mut lo, &mut hi);
        b.min = v3(lo);
        b.max = v3(hi);
    }

    /// Brings the world box into local space using the inverse of the transform: a transposed rotation (with flag 4), translation -(R^T * t), and, with flag 2, scale 1/s applied only to the translation.
    /// Then transforms the box with the shared bounding-box transform.
    pub fn get_bounds(&self, b: &mut BoundingBox) {
        self.get_bounds_with(b, |t, bb| ctx().view_utility_statics().transform_bounding_box(t, bb));
    }

    /// Like [`Self::get_bounds`], but with the supplied bounding-box transform, which tests can substitute.
    pub fn get_bounds_with(&self, b: &mut BoundingBox, tbb: impl FnOnce(&Transform, &mut BoundingBox)) {
        self.get_world_bounds(b);
        let src = self.transform.borrow();
        let mut t = Transform { rot: src.rot, ..Transform::default() };
        t.trans_scale[3] = src.trans_scale[3];
        let flags = src.flags;
        t.flags = flags;
        let (a, bb, c) = (-src.trans_scale[0], -src.trans_scale[1], -src.trans_scale[2]);
        let (mut tx, mut ty, mut tz) = (a, bb, c);
        if flags & 4 != 0 {
            let r = &src.rot.rows;
            t.rot.rows[0].y = r[1].x;
            t.rot.rows[1].x = r[0].y;
            t.rot.rows[0].z = r[2].x;
            t.rot.rows[2].x = r[0].z;
            t.rot.rows[1].z = r[2].y;
            t.rot.rows[2].y = r[1].z;
            tx = r[2].x * c + (r[1].x * bb + r[0].x * a);
            ty = r[2].y * c + (r[1].y * bb + r[0].y * a);
            tz = r[2].z * c + (r[1].z * bb + r[0].z * a);
        }
        if flags & 2 != 0 {
            let s = 1.0 / src.trans_scale[3];
            t.trans_scale[3] = s;
            tx *= s;
            ty *= s;
            tz *= s;
        }
        t.trans_scale[0] = tx;
        t.trans_scale[1] = ty;
        t.trans_scale[2] = tz;
        t.generation = 1;
        drop(src);
        tbb(&t, b);
    }

    /// Copies the transform into the destination: the destination takes a reference, then the contents and flags are copied.
    pub fn get_transform(&self, t: &mut Transform) {
        t.assign(&self.transform.borrow());
    }

    pub fn set_transform(&self, t: &Transform) {
        self.transform.borrow_mut().assign(t);
    }

    /// Returns the object's own model instance (`model`), with an added reference.
    pub fn get_model_instances(
        &self,
        model: &Rc<dyn ModelInstanceInterface>,
        out: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        count: &mut i32,
    ) {
        *count = 1;
        out[0] = Some(model.clone());
    }

    /// Adds four vertices for the wall between corners `i` and `j`, in white with the corner's alpha.
    /// The v coordinates of the two vertices at corner `j` use corner `i`'s height.
    pub fn add_wall_quad(&self, i: usize, j: usize, out: &mut Vec<VfV3fC4ubT2f>) {
        let c = self.corners_get();
        let top = self.top_heights_get();
        let white = |mut p: VfV3fC4ubT2f| {
            p.color[0] = 0xff;
            p.color[1] = 0xff;
            p.color[2] = 0xff;
            p
        };
        let mut p = c[i];
        p.y = top[i];
        p.u = 0.0;
        p.v = 0.0;
        out.push(white(p));
        p.y = c[i].y;
        p.u = 0.0;
        p.v = (top[i] - c[i].y) * 0.0625;
        out.push(white(p));
        let mut q = c[j];
        q.u = 1.0;
        q.v = (top[i] - c[i].y) * 0.0625;
        out.push(white(q));
        q.y = top[j];
        q.u = 1.0;
        q.v = 0.0;
        out.push(white(q));
    }

    /// Returns the last building-type occupant in cell (x, z) as a shared handle, or `None` if the cell has no building.
    pub fn find_building_occupant(x: i32, z: i32) -> Option<Rc<dyn OccupantInterface>> {
        let mut list = Vec::new();
        let cell = [x, z];
        let mgr = ctx().occupant_manager();
        mgr.get_occupants_by_standard_city_cells_filter(&mut list, Some(&cell), Some(&cell), None, ALL_OCCUPANT_FLAGS);
        list.into_iter().rfind(|occ| occ.get_type() == OCCUPANT_TYPE_BUILDING)
    }

    /// Empties the four wall vectors. If an underground occupant is present, nothing more is done.
    /// Otherwise adds the walls for corner pairs (1,0), (0,3), (3,2) and (2,1) through `add_wall_quad`, recording each in the index vector, which counts up to four. Then calls `model_state_changed`.
    pub fn create_walls(&self) {
        for w in self.walls.borrow_mut().iter_mut() {
            w.clear();
        }
        if self.underground_occupant.borrow().is_some() {
            return;
        }
        self.wall_count_set(0);
        for (i, j) in [(1usize, 0usize), (0, 3), (3, 2), (2, 1)] {
            let k = self.wall_count_get() as usize;
            let mut out = std::mem::take(&mut self.walls.borrow_mut()[k]);
            self.add_wall_quad(i, j, &mut out);
            self.walls.borrow_mut()[k] = out;
            self.wall_count_set(self.wall_count_get() + 1);
        }
        self.model_state_changed();
    }

    /// Empties the floor. If an underground occupant is present, nothing more is done.
    /// Otherwise sets the four corners to white, keeping each corner's alpha, then calls `model_state_changed`.
    pub fn create_floor(&self) {
        self.floor.borrow_mut().clear();
        if self.underground_occupant.borrow().is_some() {
            return;
        }
        for c in &self.corners_get() {
            let mut v = *c;
            v.color[0] = 0xff;
            v.color[1] = 0xff;
            v.color[2] = 0xff;
            self.floor.borrow_mut().push(v);
        }
        self.model_state_changed();
    }

    /// Acts once only, guarded by the geometry flag.
    /// Recomputes the bounding box with `compute_bounding_box`. If bit 1 of the base flags is set, asks the renderer to change the model instance to mode 3. The result is not used, and the renderer is not null-checked.
    /// The model instance is the model's base subobject.
    pub fn model_state_changed(&self) {
        if self.model_state_changed_get() {
            return;
        }
        self.model_state_changed_set(true);
        let (mut lo, mut hi) = ([0f32; 3], [0f32; 3]);
        self.compute_bounding_box(&mut lo, &mut hi);
        self.bounding_box_set([lo, hi]);
        if self.occ.get_flags() & 2 == 0 {
            return;
        }
        let r = ctx().renderer();
        let model = self.this().model_instance();
        let _ = r.change_model(model.as_ref(), 3);
    }

    /// If there is an underground occupant, calls its `model_state_changed` with `true`.
    pub fn update_network_occupant(&self) {
        let o = self.underground_occupant.borrow().clone();
        if let Some(o) = o {
            o.model_state_changed(true);
        }
    }

    /// Setting the same occupant does nothing. Otherwise releases the old occupant and keeps the new one.
    /// With no building, removes this connection from the occupant manager.
    pub fn set_building_occupant(&self, this: &Rc<dyn OccupantInterface>, occ: Option<&Rc<dyn OccupantInterface>>) {
        let same = match (self.building_occupant.borrow().as_ref(), occ) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = self.building_occupant.borrow_mut().take();
        drop(old);
        *self.building_occupant.borrow_mut() = occ.cloned();
        if occ.is_some() {
            return;
        }
        let mgr = ctx().occupant_manager();
        mgr.remove_occupant(Some(this), true, 0);
    }
}

#[cfg(test)]
mod tests_state;

#[cfg(test)]
mod tests_messages;

/// Moves the cell, both model matrices, every world-space vertex list, the corners, the bounding box, the transform
/// and the position by `(dx_cells, dz_cells)` cells, in x and z only. The base occupant resets its cached cell box.
impl av_iface::world_translate::WorldTranslate for UndergroundConnectionOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        self.cell_x_set(self.cell_x_get().wrapping_add(dx_cells));
        self.cell_z_set(self.cell_z_get().wrapping_add(dz_cells));
        let mut a = self.model_matrix_get();
        crate::network_occupant::shift_matrix4_xz(&mut a, dx, dz);
        self.model_matrix_set(a);
        let mut a = self.piece_matrix_get();
        crate::network_occupant::shift_matrix4_xz(&mut a, dx, dz);
        self.piece_matrix_set(a);
        for w in self.walls.borrow_mut().iter_mut() {
            crate::network_occupant::shift_vertices_xz(w, dx, dz);
        }
        crate::network_occupant::shift_vertices_xz(&mut self.floor.borrow_mut(), dx, dz);
        crate::network_occupant::shift_vertices_xz(&mut self.highlight.borrow_mut(), dx, dz);
        crate::network_occupant::shift_vertices_xz(&mut self.piece.borrow_mut(), dx, dz);
        let mut c = self.corners_get();
        crate::network_occupant::shift_vertices_xz(&mut c, dx, dz);
        self.corners_set(c);
        let mut bb = self.bounding_box_get();
        for p in &mut bb {
            p[0] += dx;
            p[2] += dz;
        }
        self.bounding_box_set(bb);
        crate::network_occupant::shift_transform_xz(&mut self.transform.borrow_mut(), dx, dz);
        let p = self.position_get();
        self.position_set([p[0] + dx, p[1], p[2] + dz]);
        self.occ.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn connection_shifts_cell_geometry_and_position() {
        let c = UndergroundConnectionOccupant::new();
        c.cell_x_set(3);
        c.cell_z_set(4);
        c.position_set([56.0, 7.0, 72.0]);
        c.bounding_box_set([[48.0, 0.0, 64.0], [64.0, 9.0, 80.0]]);
        let mut mm = IDENTITY4;
        mm[3] = 56.0;
        mm[11] = 72.0;
        c.model_matrix_set(mm);
        c.piece_matrix_set(mm);
        let v = VfV3fC4ubT2f { x: 56.0, y: 1.0, z: 72.0, ..Default::default() };
        c.walls.borrow_mut()[0].push(v);
        c.floor.borrow_mut().push(v);
        c.highlight.borrow_mut().push(v);
        c.piece.borrow_mut().push(v);
        c.corners_set([v; 4]);
        c.occ.set_occupant_manager_b_box(&[1, 2, 3, 4]);

        c.translate_world(256, 256);

        assert_eq!((c.cell_x_get(), c.cell_z_get()), (259, 260));
        assert_eq!(c.position_get(), [4152.0, 7.0, 4168.0]);
        assert_eq!(c.bounding_box_get(), [[4144.0, 0.0, 4160.0], [4160.0, 9.0, 4176.0]]);
        for m in [c.model_matrix_get(), c.piece_matrix_get()] {
            assert_eq!((m[3], m[7], m[11]), (4152.0, 0.0, 4168.0));
        }
        let want = VfV3fC4ubT2f { x: 4152.0, y: 1.0, z: 4168.0, ..Default::default() };
        assert_eq!(c.walls.borrow()[0][0], want);
        assert_eq!(c.floor.borrow()[0], want);
        assert_eq!(c.highlight.borrow()[0], want);
        assert_eq!(c.piece.borrow()[0], want);
        assert_eq!(c.corners_get()[3], want);
        assert_eq!(c.transform.borrow().trans_scale[0], 4096.0);
        let mut b = [0u8; 4];
        assert!(!c.occ.get_occupant_manager_b_box(&mut b));
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<UndergroundConnectionState>();
    }

    #[test]
    fn new_occupant_starts_with_identity_matrices_and_zero_cell() {
        let o = UndergroundConnectionOccupant::new();
        assert_eq!(o.model_matrix_get(), IDENTITY4);
        assert_eq!(o.piece_matrix_get(), IDENTITY4);
        assert_eq!((o.cell_x_get(), o.cell_z_get()), (0, 0));
        assert!(!o.loaded_get());
    }

    #[test]
    fn setters_do_not_hold_the_state_borrow() {
        let o = UndergroundConnectionOccupant::new();
        o.cell_x_set(o.cell_x_get() + 3);
        o.cell_z_set(o.cell_x_get() + 1);
        assert_eq!((o.cell_x_get(), o.cell_z_get()), (3, 4));
    }
}
