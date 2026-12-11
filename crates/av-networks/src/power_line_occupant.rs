//! Static initialisation: Rust runs nothing at load time, so each static below starts at its declared value.
//! Shared header constants belong to their owning modules and are not defined here.
//! The texture-id map starts empty with a max load factor of 1.0; its binding type is declared with the power pole occupant.
//! Memory management is left to Rust; only the element sizes of the two occupant allocators are kept, as constants.

use ::av_lib::load_save_help::{LoadError, read_i32_checked, read_u32_checked};
use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};

thread_local! {
    /// Two u32 render-state words, both initially zero.
    pub static POWER_POLE_PACKED_RENDER_STATE: Cell<[u32; 2]> = const { Cell::new([0, 0]) };
    /// An empty list of f32 power line width factors.
    pub static POWER_LINE_WIDTH_FACTORS: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

/// Element size of the power pole occupant allocator.
pub const POWER_POLE_OCCUPANT_ALLOC_SIZE: u32 = 0x1a0;
/// Element size of the power line occupant allocator.
pub const POWER_LINE_OCCUPANT_ALLOC_SIZE: u32 = 0x98;

/// Sixteen 3-component connection points (0xc0 bytes) for the cardinal directions.
pub const CARDINAL_CONNECTION_POINTS: [[f32; 3]; 16] = [
    [0.0, 31.7, 4.8],
    [0.0, 31.7, -4.8],
    [0.0, 38.7, 4.8],
    [0.0, 38.7, -4.8],
    [0.0, 31.7, 6.5],
    [0.0, 31.7, -6.5],
    [0.0, 38.7, 6.5],
    [0.0, 38.7, -6.5],
    [-4.8, 31.7, 0.0],
    [4.8, 31.7, 0.0],
    [-4.8, 38.7, 0.0],
    [4.8, 38.7, 0.0],
    [-6.5, 31.7, 0.0],
    [6.5, 31.7, 0.0],
    [-6.5, 38.7, 0.0],
    [6.5, 38.7, 0.0],
];

/// Sixteen 3-component connection points (0xc0 bytes) for the diagonal directions.
pub const DIAGONAL_CONNECTION_POINTS: [[f32; 3]; 16] = [
    [-3.3, 31.7, 3.3],
    [3.3, 31.7, -3.3],
    [-3.3, 38.7, 3.3],
    [3.3, 38.7, -3.3],
    [-4.5, 31.7, 4.5],
    [4.5, 31.7, -4.5],
    [-4.5, 38.7, 4.5],
    [4.5, 38.7, -4.5],
    [-4.5, 31.7, -4.5],
    [4.5, 31.7, 4.5],
    [-4.5, 38.7, -4.5],
    [4.5, 38.7, 4.5],
    [-3.3, 31.7, -3.3],
    [3.3, 31.7, 3.3],
    [-3.3, 38.7, -3.3],
    [3.3, 38.7, 3.3],
];

// ------------------------------------------------------------------ R-O0-05a: the two classes

use std::rc::{Rc, Weak};

use ::av_lib::occupant::Occupant;
use ::av_scene3d::model::ModelInstanceBasic;
use av_iface::*;
use framework::libcxx::UnorderedMap;

use crate::network_occupant::NetworkVertex;

/// Class ID for the power line occupant, which is also the first interface ID its query-interface method accepts.
pub const CLSID_POWER_LINE_OCCUPANT: u32 = 0xc9c0_5c5d;
/// Second interface ID that the query-interface method accepts, answering by returning the object itself.
pub const IID_POWER_LINE_OCCUPANT_A9764C8C: u32 = 0xa976_4c8c;
/// Interface ID of the power pole occupant interface, requested by the occupant's read (deserialise) path.
pub const IID_POWER_POLE_OCCUPANT: u32 = 0xa8c8_6142;
/// Occupant type stored by the power line occupant constructor.
pub const POWER_LINE_OCCUPANT_TYPE: u32 = 160477930;
/// Occupant type stored by the power pole occupant constructor.
pub const POWER_POLE_OCCUPANT_TYPE: u32 = 680580318;
/// The occupant message AddConnection/UpdateConnection/RemoveConnection post (`-1712385723`).
pub const MSG_POWER_POLE_CHANGED: u32 = <msg::OccupantChanged as MessageId>::ID;
/// The resource key property `LoadModel` and `CreateFloor` read (`662775841`, RKT1).
pub const PROP_RESOURCE_KEY_TYPE1: u32 = 662775841;
/// The float vector `SetModelPosition` adds to the position (`1211483812`).
pub const PROP_MODEL_OFFSET: u32 = 1211483812;
/// The two factors for the 45-degree turn made when creating a floor.
const FLOOR_COS: f32 = f32::from_bits(1060439380);
const FLOOR_SIN: f32 = f32::from_bits(1060439187);

thread_local! {
    /// Cell width along X, filled in by the static init step (zero until then).
    pub static CELL_WIDTH_X: Cell<f32> = const { Cell::new(0.0) };
    /// Cell width along Z.
    pub static CELL_WIDTH_Z: Cell<f32> = const { Cell::new(0.0) };
    /// Maximum horizontal distance between control points.
    pub static MAX_HORIZONTAL_CONTROL_POINT_DISTANCE: Cell<f32> = const { Cell::new(0.0) };
    /// Horizontal control point percent.
    pub static HORIZONTAL_CONTROL_POINT_PERCENT: Cell<f32> = const { Cell::new(0.0) };
    /// Maximum vertical distance between control points.
    pub static MAX_VERTICAL_CONTROL_POINT_DISTANCE: Cell<f32> = const { Cell::new(0.0) };
    /// Vertical control point percent.
    pub static VERTICAL_CONTROL_POINT_PERCENT: Cell<f32> = const { Cell::new(0.0) };
    /// Distance between curve points.
    pub static CURVE_DISTANCE_BETWEEN_POINTS: Cell<f32> = const { Cell::new(0.0) };
    /// Current zoom level; starts at 5.
    pub static CUR_ZOOM: Cell<i32> = const { Cell::new(5) };
    /// Whether initialisation has run; starts false.
    pub static INITED: Cell<bool> = const { Cell::new(false) };
    /// Handle to the resource manager; releasing it happens by dropping the reference.
    pub static RES_MAN: RefCell<Option<Rc<dyn persist::iface::PersistResourceManagerInterface>>> = const { RefCell::new(None) };
    /// Factory used to create texture bindings.
    pub static TEXTURE_BINDING_FACTORY: RefCell<Option<Rc<dyn TextureBindingFactoryInterface>>> = const { RefCell::new(None) };
    /// Maps texture resource ids to texture bindings (max load factor 1.0); an empty entry means the factory returned no binding.
    pub static TEX_RES_ID_TO_INFO_MAP: RefCell<UnorderedMap<u32, Option<Rc<TextureBindingRef>>>> = RefCell::new(UnorderedMap::new());
}

use framework::x86::cvttss2si64;

/// `mulss` on x86: an invalid product (0 * inf) gives the default NaN 0xffc00000 (sign set),
/// a NaN operand propagates. The port runs on arm64 too, whose default NaN is positive.
fn x86_mul(a: f32, b: f32) -> f32 {
    let r = a * b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}

/// Emulates x86 subtraction: an invalid difference (inf - inf) yields the default NaN 0xffc00000, as [`x86_mul`] does.
/// When both operands are NaN, the first is returned, matching x86 and arm64; operand order is kept so NaN selection matches x86.
fn x86_sub(a: f32, b: f32) -> f32 {
    let r = a - b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}

/// The cell `(long)(position / sCellWidth)` of AddConnection/UpdateConnection (cvttss2si 64-bit,
/// low 32 bits kept).
fn cell_of(pos: f32, width: f32) -> u32 {
    cvttss2si64(pos / width).trunc::<u32>()
}

/// Builds an identity transform: flags 0, identity rotation, zero translation, unit scale.
fn identity_transform() -> Transform {
    let mut t = Transform { generation: 0, flags: 0, ..Default::default() };
    t.rot.rows[0] = Vector3 { x: 1.0, y: 0.0, z: 0.0 };
    t.rot.rows[1] = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
    t.rot.rows[2] = Vector3 { x: 0.0, y: 0.0, z: 1.0 };
    t.trans_scale = [0.0, 0.0, 0.0, 1.0];
    t
}

/// Reads the float-vector property `id` from the holder into `out`, one float per reported count.
fn prop_value_vec_f32(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    *out = v.float32_values();
    true
}

/// Reads the property as a resource key: three u32 values (type, group, instance).
fn prop_value_key(h: &dyn PropertyHolderInterface, id: u32, out: &mut PersistResourceKey) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    let values = v.uint32_values();
    // A short array reads as 0.
    out.type_id = values.first().copied().unwrap_or_default();
    out.group_id = values.get(1).copied().unwrap_or_default();
    out.instance_id = values.get(2).copied().unwrap_or_default();
    true
}

// ------------------------------------------------------------------ PowerLineOccupant

/// Plain-data part of a power line occupant: position, cell and flags. It holds no handles, so it is `Send + Sync`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerLineOccupantState {
    /// The coordinates, as three floats.
    pub position: [f32; 3],
    /// The cell index on the x axis, set by `SetPosition` as `(long)(x * 0.0625f)`.
    pub cell_x: i32,
    /// The cell index on the z axis.
    pub cell_z: i32,
    /// The flag stored when the connected poles are set.
    pub connected_flag: bool,
    /// Whether this is a preview.
    pub preview: bool,
}

/// A power line occupant. Its base occupant data is in `occ`.
pub struct PowerLineOccupant {
    /// Self handle: `self_occupant` (`sc4_occupant_impl`!) hands out `this` through `&self` (no `Rc` reaches it).
    me: Weak<PowerLineOccupant>,
    /// The base occupant, including its serialization interface and property holder.
    pub occ: Occupant,
    /// The two connected poles. Each one is reference-counted when it is set.
    pub poles: RefCell<[Option<Rc<dyn PowerPoleOccupantInterface>>; 2]>,
    /// The plain-data position, cell and flags.
    pub st: RefCell<PowerLineOccupantState>,
}

impl PowerLineOccupant {
    /// Creates a power line occupant: base occupant set up, position at the origin, cells zero, the poles, flag and preview fields (18 bytes) cleared, and type 160477930.
    /// Rust allocates the object itself rather than from a fixed-size pool.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| {
            let occ = Occupant::new();
            occ.set_type(POWER_LINE_OCCUPANT_TYPE);
            PowerLineOccupant {
                me: me.clone(),
                occ,
                poles: RefCell::new([None, None]),
                st: RefCell::new(PowerLineOccupantState::default()),
            }
        })
    }

    /// Initialises the base occupant and returns its result.
    fn occ_init(&self) -> bool {
        self.occ.init(self)
    }

    /// Shuts down: first clears the connected poles (set to 0, 0, with flag false), then shuts down the base occupant.
    fn occ_shutdown(&self) -> bool {
        self.set_connected_poles(None, None, false);
        self.occ.shutdown(self)
    }

    /// Copies out the three position floats.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        *p = self.st.borrow().position;
    }

    /// Sets the position, then sets the cell coordinates to x and z each multiplied by 0.0625 and truncated toward zero, keeping the low 32 bits.
    fn occ_set_position(&self, p: &[f32; 3]) {
        self.st.borrow_mut().position = *p;
        self.st.borrow_mut().cell_x = cvttss2si64(p[0] * 0.0625).trunc::<i32>();
        self.st.borrow_mut().cell_z = cvttss2si64(0.0625 * p[2]).trunc::<i32>();
    }

    /// Both bounding box corners are the position.
    fn occ_get_bounding_box(&self, a: &mut [f32; 3], b: &mut [f32; 3]) {
        let p = self.st.borrow().position;
        *b = p;
        *a = p;
    }

    /// No-op: a default exemplar is ignored.
    pub fn set_default_exemplar(&self, _ex: Option<&Rc<dyn ResExemplarInterface>>) {}
}

impl Drop for PowerLineOccupant {
    /// Dropping only tears down the base occupant; the connected poles are not released here.
    fn drop(&mut self) {}
}

/// The concrete face of the power line occupant: its class IID, which interface answers with `this`.
impl framework::object::InterfaceId for PowerLineOccupant {
    const IID: u32 = CLSID_POWER_LINE_OCCUPANT;
}
framework::role_slot!(PowerLineOccupant);

impl Object for PowerLineOccupant {
    // The interface lookup: answers the interface IDs 0xa9764c8c, the class IID 0xc9c05c5d and the power line occupant interface with `this`; anything else is passed to the embedded occupant's the interface lookup.
    framework::interfaces! { PowerLineOccupant {
        id IID_POWER_LINE_OCCUPANT_A9764C8C => |o| o.me.upgrade().map(|m| framework::answer!(dyn PowerLineOccupantInterface, m)),
        struct PowerLineOccupant,
        dyn PowerLineOccupantInterface,
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn ExemplarPropertyHolderInterface => |o| o.occ.exemplar_holder_face(),
        dyn PropertyHolderInterface => |o| o.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference by delegating to the embedded occupant's `add_ref`.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            // Releases a reference by delegating to the embedded occupant's `release`.
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl PowerLineOccupantInterface for PowerLineOccupant {
    /// Returns both connected poles. Each pole is reference-counted when it is set, and the
    /// connected flag is kept alongside.
    fn get_connected_poles(
        &self,
        out_pole: &mut Option<Rc<dyn PowerPoleOccupantInterface>>,
        out_pole2: &mut Option<Rc<dyn PowerPoleOccupantInterface>>,
        out_connected: &mut bool,
    ) {
        let poles = self.poles.borrow().clone();
        let _ = &poles[0];
        *out_pole = poles[0].clone();
        let _ = &poles[1];
        *out_pole2 = poles[1].clone();
        *out_connected = self.st.borrow().connected_flag;
    }
    /// Sets both connected poles: `AddRef` the new pole, release the old one and store it, for each of the two poles; then sets the flag.
    fn set_connected_poles(
        &self,
        pole: Option<&Rc<dyn PowerPoleOccupantInterface>>,
        pole2: Option<&Rc<dyn PowerPoleOccupantInterface>>,
        connected: bool,
    ) {
        for (i, p) in [pole, pole2].into_iter().enumerate() {
            let _ = p;
            let old = self.poles.borrow_mut()[i].take();
            let _ = &old;
            self.poles.borrow_mut()[i] = p.cloned();
        }
        self.st.borrow_mut().connected_flag = connected;
    }
    /// Reads the two cell coordinates, from `cell_x` and `cell_z`.
    fn get_cell(&self, out_x: &mut u32, out_z: &mut u32) {
        *out_x = self.st.borrow().cell_x.cast_unsigned();
        *out_z = self.st.borrow().cell_z.cast_unsigned();
    }
    /// Whether this is a preview, read from `preview`.
    fn is_preview(&self) -> bool {
        self.st.borrow().preview
    }
    /// Sets the preview flag in `preview`.
    fn set_preview(&self, enabled: bool) {
        self.st.borrow_mut().preview = enabled;
    }
}

impl PowerLineOccupant {
    /// Typed form of `read`: [`LoadError::UnsupportedVersion`] for any version but 2 and [`LoadError::StreamError`] when a field cannot be read. A failed occupant base read leaves the rest of the record unread and is judged by the stream's error flag, as `read` does.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 2 {
            return Err(LoadError::UnsupportedVersion { expected: 2, got: u32::from(ver) });
        }
        if !self.occ.read(s) {
            return Ok(());
        }
        let mut p = self.st.borrow().position;
        for v in &mut p {
            if !s.get_float32(v) {
                return Err(LoadError::StreamError);
            }
        }
        let cell_x = read_i32_checked(s)?;
        let cell_z = read_i32_checked(s)?;
        let mut b = 0u8;
        if !s.get_uint8(&mut b) {
            return Err(LoadError::StreamError);
        }
        {
            let mut st = self.st.borrow_mut();
            st.position = p;
            st.cell_x = cell_x;
            st.cell_z = cell_z;
            st.connected_flag = b != 0;
        }
        for i in 0..2 {
            let pole: Option<Rc<dyn PowerPoleOccupantInterface>> =
                ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            self.poles.borrow_mut()[i] = pole;
        }
        Ok(())
    }
}

impl Serializable for PowerLineOccupant {
    /// Writes version 2: the occupant base first, then, if that succeeds, the position, the cells, the flag (as a uint8) and both poles, each as a serializable. Returns `!GetError()`.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        if self.occ.write(self, s) {
            let p = self.st.borrow().position;
            s.set_float32(p[0]);
            s.set_float32(p[1]);
            s.set_float32(p[2]);
            s.set_sint32(self.st.borrow().cell_x);
            s.set_sint32(self.st.borrow().cell_z);
            s.set_uint8(u8::from(self.st.borrow().connected_flag));
            let poles = self.poles.borrow().clone();
            for p in &poles {
                ::av_lib::load_save::write_serializable_rc(s, p.as_ref());
            }
        }
        !s.get_error()
    }
    /// Reads version 2 only, otherwise returns false. Reads the occupant base, then the fields that `write` writes. The poles are read back as serializable power pole occupants, and the previous ones are not released.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok() && !s.get_error()
    }
    framework::gzclsid! {
        /// Returns the class ID for power line occupants.
        return CLSID_POWER_LINE_OCCUPANT
    }
}

::av_lib::sc4_occupant_impl!(PowerLineOccupant, occ, self_handle me, kind {
    fn as_power_line_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::PowerLineOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::PowerLineOccupantInterface>)
    }
});

// ------------------------------------------------------------------ PowerPoleOccupant

/// `TLineInfo` is 24 bytes; `update_line_occupants` reads only the line at offset 8.
pub struct TLineInfo {
    /// Not read here.
    pub f0: [u32; 2],
    /// The occupant for this power line.
    pub line: Rc<PowerLineOccupant>,
    /// Not read here.
    pub f10: [u32; 2],
}

/// `TConnection` is 0x60 bytes.
pub struct TConnection {
    /// The other pole, with its reference count increased when the connection is made.
    pub pole: Option<Rc<PowerPoleOccupant>>,
    /// A list of power line occupants, each reference-counted when the line occupants are updated.
    pub lines: Vec<Rc<PowerLineOccupant>>,
    /// A flag that is cleared when the connection is removed.
    pub lines_inserted: bool,
    /// Whether this pole draws the wires, using the cell order used when the connection was added
    /// and when it is drawn.
    pub owner: bool,
    /// The other pole's cell, as that pole reports it.
    pub cell: [i32; 2],
    /// A list of lists of 3D vectors: the four wires.
    pub wires: Vec<Vec<[f32; 3]>>,
    /// The 3-point curves added when one of the cells has water.
    pub water_wires: Vec<Vec<[f32; 3]>>,
}

/// Plain-data part of a power pole occupant: transform, position, cell, flags and the floor and wall quads. It holds no handles, so it is `Send + Sync`.
#[derive(Clone, Debug, PartialEq)]
pub struct PowerPoleOccupantState {
    /// A 3D transform, the identity in the constructor.
    pub transform: Transform,
    /// The coordinates, as three floats.
    pub position: [f32; 3],
    /// Compared with 1 and 8 when the model is loaded. It is the night model flag used when
    /// looking up the model instance ID.
    pub night_model_flag_100: i32,
    /// The view rotation from the draw context, -1 in the constructor.
    pub rotation: i32,
    /// The zoom from the draw context, -1 in the constructor.
    pub zoom: i32,
    /// The cell coordinates.
    pub cell_x: u32,
    pub cell_z: u32,
    /// Whether the wires changed. It is true in the constructor.
    pub dirty: bool,
    /// The cell box for the bounding box (min x, min z, max x, max z).
    pub bbox_cells: [u32; 4],
    /// The connection point table, either cardinal or diagonal, set up when the connection points
    /// are initialized.
    pub connection_points: Option<&'static [[f32; 3]; 16]>,
    /// The floor quad, as a list of `NetworkVertex`.
    pub floor: Vec<NetworkVertex>,
    /// The two wall quads.
    pub walls: [Vec<NetworkVertex>; 2],
    /// The height of the walls' base.
    pub wall_base: f32,
    /// Two bytes read and written by Write, Init and Shutdown.
    pub byte_18c: u8,
    pub notification_registered: u8,
    /// Flag for whether the pole is distressed, read and set through the getter and setter.
    pub distressed: bool,
    /// Flag for preview mode, read and set through the getter and setter.
    pub preview: bool,
}

impl Default for PowerPoleOccupantState {
    /// The constructor's values: identity transform, zeroed position and cells, rotation and zoom -1, dirty set, empty quads.
    fn default() -> Self {
        Self {
            transform: identity_transform(),
            position: [0.0; 3],
            night_model_flag_100: 0,
            rotation: -1,
            zoom: -1,
            cell_x: 0,
            cell_z: 0,
            dirty: true,
            bbox_cells: [0; 4],
            connection_points: None,
            floor: Vec::new(),
            walls: [Vec::new(), Vec::new()],
            wall_base: 0.0,
            byte_18c: 0,
            notification_registered: 0,
            distressed: false,
            preview: false,
        }
    }
}

/// A power pole occupant. The occupant base is `occ`, and the 3D model instance base is
/// `model_basic`.
pub struct PowerPoleOccupant {
    /// Self handle: `me_rc`, `self_occupant` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<PowerPoleOccupant>,
    /// The occupant base, including its serialization interface and property holder.
    pub occ: Occupant,
    /// The base for 3D model instances.
    pub model_basic: ModelInstanceBasic,
    /// A list of connections.
    pub connections: RefCell<Vec<TConnection>>,
    /// The 3D model instance, if one is set.
    pub model: RefCell<Option<Rc<dyn ModelInstanceInterface>>>,
    /// The "powerpolezap" effect, played when the distressed state is set.
    pub effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The plain-data transform, position, cell, flags and quads.
    pub st: RefCell<PowerPoleOccupantState>,
}

framework::concrete_slot!(PowerPoleOccupant);

impl PowerPoleOccupant {
    /// Creates a pole occupant with its base parts initialised, an identity transform at offset 0xa4, position and connection list zeroed, the field at 0x100 zero, no model, rotation and zoom -1, cell 0, dirty set, no effect, not a preview, and the 87 bytes from offset 0x138 zeroed. The type id is 680580318. Allocation happens in the constructor itself rather than from a pool.
    pub fn new() -> Rc<Self> {
        let rc = {
            Rc::new_cyclic(|me| {
                let occ = Occupant::new();
                occ.set_type(POWER_POLE_OCCUPANT_TYPE);
                PowerPoleOccupant {
                    me: me.clone(),
                    occ,
                    model_basic: ModelInstanceBasic::new(),
                    connections: RefCell::new(Vec::new()),
                    model: RefCell::new(None),
                    effect: RefCell::new(None),
                    st: RefCell::new(PowerPoleOccupantState::default()),
                }
            })
        };
        PowerPoleOccupant::publish_concrete(&rc);
        rc
    }

    /// Shared view of the transform inside the state. Keep the guard short: it borrows the whole state.
    pub fn transform_ref(&self) -> std::cell::Ref<'_, Transform> {
        std::cell::Ref::map(self.st.borrow(), |s| &s.transform)
    }
    /// Mutable view of the transform inside the state.
    pub fn transform_mut(&self) -> std::cell::RefMut<'_, Transform> {
        std::cell::RefMut::map(self.st.borrow_mut(), |s| &mut s.transform)
    }
    /// Shared view of the floor quad inside the state.
    pub fn floor_ref(&self) -> std::cell::Ref<'_, Vec<NetworkVertex>> {
        std::cell::Ref::map(self.st.borrow(), |s| &s.floor)
    }
    /// Mutable view of the floor quad inside the state.
    pub fn floor_mut(&self) -> std::cell::RefMut<'_, Vec<NetworkVertex>> {
        std::cell::RefMut::map(self.st.borrow_mut(), |s| &mut s.floor)
    }
    /// Shared view of the two wall quads inside the state.
    pub fn walls_ref(&self) -> std::cell::Ref<'_, [Vec<NetworkVertex>; 2]> {
        std::cell::Ref::map(self.st.borrow(), |s| &s.walls)
    }
    /// Mutable view of the two wall quads inside the state.
    pub fn walls_mut(&self) -> std::cell::RefMut<'_, [Vec<NetworkVertex>; 2]> {
        std::cell::RefMut::map(self.st.borrow_mut(), |s| &mut s.walls)
    }

    fn me_rc(&self) -> Rc<PowerPoleOccupant> {
        self.me.upgrade().expect("cSC4PowerPoleOccupant alive")
    }

    /// Gets the default exemplar of the occupant and views it as a property holder.
    /// The original game does no null check on this.
    fn exemplar_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        let holder = self.occ.as_property_holder()?;
        let eh = holder.as_exemplar_property_holder()?;
        let ex = eh.get_default_exemplar();
        ex?.as_isc_property_holder()
    }

    /// Each line in the given list is add-ref'd and appended to the connection's line list.
    pub fn update_line_occupants(&self, conn: &mut TConnection, lines: Option<&[TLineInfo]>) {
        let Some(lines) = lines else { return };
        for li in lines {
            conn.lines.push(li.line.clone());
        }
    }

    /// Writes the four connection points for direction `dir & 3` from the table at offset 0x138, plus the position. Returns true.
    pub fn get_line_connection_points(&self, dir: u8, out: &mut [[f32; 3]; 4]) -> bool {
        let table = self.st.borrow().connection_points.expect("+0x138 connection points (null: the original crashes)");
        let d = (dir & 3) as usize;
        let p = self.st.borrow().position;
        for (i, o) in out.iter_mut().enumerate() {
            let v = table[d * 4 + i];
            *o = [v[0] + p[0], v[1] + p[1], v[2] + p[2]];
        }
        true
    }

    /// Computes the two Bezier control points between `a` and `b`, which sag below the straight line, and the point count. The min/max selection keeps the static sag constant when the comparison holds, and the count is truncated toward zero.
    pub fn get_control_points(a: [f32; 3], b: [f32; 3], c1: &mut [f32; 3], c2: &mut [f32; 3], n: &mut i32) {
        // Subtracting infinities gives NaN, the same default NaN x86 produces.
        let dx = x86_sub(b[0], a[0]);
        let dy = x86_sub(b[1], a[1]);
        let dz = x86_sub(b[2], a[2]);
        let len = ((dx * dx) + (dy * dy) + (dz * dz)).sqrt();
        let inv = 1.0f32 / len; // k_one
        // Coincident points: 0 * inf is NaN, the x86 default NaN (0xffc00000), not arm64's.
        let ux = x86_mul(dx, inv);
        let uy = x86_mul(dy, inv);
        let uz = x86_mul(dz, inv);
        let h = HORIZONTAL_CONTROL_POINT_PERCENT.with(std::cell::Cell::get) / 100.0 * len;
        let max_h = MAX_HORIZONTAL_CONTROL_POINT_DISTANCE.with(std::cell::Cell::get);
        let h = if max_h < h { max_h } else { h };
        let v = VERTICAL_CONTROL_POINT_PERCENT.with(std::cell::Cell::get) / 100.0 * (len * len);
        let max_v = MAX_VERTICAL_CONTROL_POINT_DISTANCE.with(std::cell::Cell::get);
        let v = if max_v < v { max_v } else { v };
        let half = 0.5f32 * len;
        let s = half - h;
        *c1 = [ux * s + a[0], (uy * s + a[1]) - v, a[2] + s * uz];
        let s = half + h;
        *c2 = [ux * s + a[0], (uy * s + a[1]) - v, s * uz + a[2]];
        let q = len / CURVE_DISTANCE_BETWEEN_POINTS.with(std::cell::Cell::get);
        let m = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.s_min_num_bezier_points)).to_f32_lossy();
        *n = cvttss2si(if m > q { m } else { q });
    }

    /// Samples `n` points along the cubic Bezier at t = 1/n, 2/n, and so on. t is accumulated in double precision, the Bernstein weights are computed in double, and each coordinate is rounded to float.
    pub fn bezier_3d_4_controls_array(
        p1: &[f32; 3],
        p2: &[f32; 3],
        p3: &[f32; 3],
        p4: &[f32; 3],
        out: &mut [[f32; 3]],
        n: i32,
    ) {
        if n <= 0 {
            return;
        }
        let step = 1.0f64 / f64::from(n);
        let mut t = step;
        for o in out.iter_mut().take(n.wrap::<usize>()) {
            let t2 = t * t;
            let t3 = t * t2;
            let t_3 = t * 3.0;
            let b0 = ((1.0 - t_3) + t2 * 3.0) - t3;
            let b1 = (t2 * -6.0 + t_3) + t3 * 3.0;
            let b2 = t2 * 3.0 - t3 * 3.0;
            for k in 0..3 {
                let x = f64::from(p1[k]) * b0 + f64::from(p2[k]) * b1;
                let x = f64::from(p3[k]) * b2 + x;
                let x = f64::from(p4[k]) * t3 + x;
                o[k] = x.to_f32_lossy();
            }
            t += step;
        }
    }

    /// One wire of AddConnection/UpdateConnection: control points, `count` points (the first the
    /// pole's own point, the rest from `Bezier3D4ControlsArray` with count - 1).
    fn build_wire(a: &[f32; 3], b: &[f32; 3]) -> (Vec<[f32; 3]>, [f32; 3], [f32; 3]) {
        let mut c1 = [0.0f32; 3];
        let mut c2 = [0.0f32; 3];
        let mut n = 0i32;
        Self::get_control_points(*a, *b, &mut c1, &mut c2, &mut n);
        let mut pts = vec![[0.0f32; 3]; n.wrap::<usize>()];
        pts[0] = *a;
        Self::bezier_3d_4_controls_array(a, &c1, &c2, b, &mut pts[1..], n - 1);
        (pts, c1, c2)
    }

    fn cell_has_water(x: u32, z: u32) -> bool {
        ctx().terrain().cell_has_water(x, z)
    }

    fn post_changed(&self) {
        OccupantInterface::post_occupant_message(self, MSG_POWER_POLE_CHANGED, 0);
    }

    /// Does nothing if a connection to the other pole's cell already exists, or if the other pole is in this pole's own cell (compared by position divided by cell width).
    /// Otherwise adds a connection: the other pole is ref-counted, and the owner is whichever cell comes first in z, then x.
    /// When this pole is the owner, it builds the four wires (plus three-point water curves when either cell has water) and the lines, then sends the changed message.
    /// Marks dirty, then appends the connection.
    pub fn add_connection(&self, other: Option<&Rc<PowerPoleOccupant>>, lines: Option<&[TLineInfo]>) {
        let Some(other) = other else { return };
        let (mut x2, mut z2) = (0i32, 0i32);
        PowerPoleOccupantInterface::get_cell(&**other, &mut x2, &mut z2);
        let (x2, z2) = (x2.cast_unsigned(), z2.cast_unsigned());
        if self.connections.borrow().iter().any(|c| c.cell[0].cast_unsigned() == x2 && c.cell[1].cast_unsigned() == z2)
        {
            return;
        }
        let p = self.st.borrow().position;
        let own_x = cell_of(p[0], CELL_WIDTH_X.with(std::cell::Cell::get));
        let own_z = cell_of(p[2], CELL_WIDTH_Z.with(std::cell::Cell::get));
        if x2 == own_x && z2 == own_z {
            return;
        }
        let dir = crate::network_placement_utils::get_0_to_3_direction(own_x, own_z, x2, z2).trunc::<u8>();
        let owner = match own_z.cmp(&z2) {
            std::cmp::Ordering::Less => true,
            std::cmp::Ordering::Equal => x2 > own_x,
            std::cmp::Ordering::Greater => false,
        };
        let mut conn = TConnection {
            pole: Some(other.clone()),
            lines: Vec::new(),
            lines_inserted: false,
            owner,
            cell: [x2.cast_signed(), z2.cast_signed()],
            wires: Vec::new(),
            water_wires: Vec::new(),
        };
        let water =
            Self::cell_has_water(self.st.borrow().cell_x, self.st.borrow().cell_z) || Self::cell_has_water(x2, z2);
        if owner {
            let mut mine = [[0.0f32; 3]; 4];
            let mut theirs = [[0.0f32; 3]; 4];
            self.get_line_connection_points(dir, &mut mine);
            other.get_line_connection_points(dir, &mut theirs);
            for i in 0..4 {
                let (pts, c1, c2) = Self::build_wire(&mine[i], &theirs[i]);
                conn.wires.push(pts);
                if water {
                    let mut p3 = vec![[0.0f32; 3]; 3];
                    Self::bezier_3d_4_controls_array(&mine[i], &c1, &c2, &theirs[i], &mut p3, 3);
                    conn.water_wires.push(p3);
                }
            }
            self.update_line_occupants(&mut conn, lines);
            self.post_changed();
        }
        self.st.borrow_mut().dirty = true;
        self.connections.borrow_mut().push(conn);
    }

    /// Finds the first connection to `other` that this pole owns, unless the other pole is in this pole's own cell.
    /// Rebuilds its wires. Water curves are appended again rather than cleared.
    /// Sends the changed message and marks dirty.
    pub fn update_connection(&self, other: Option<&Rc<PowerPoleOccupant>>) {
        let Some(other) = other else { return };
        let (mut x2, mut z2) = (0i32, 0i32);
        PowerPoleOccupantInterface::get_cell(&**other, &mut x2, &mut z2);
        let n = self.connections.borrow().len();
        for i in 0..n {
            let hit = {
                let c = &self.connections.borrow()[i];
                c.pole.as_ref().is_some_and(|p| Rc::ptr_eq(p, other)) && c.owner
            };
            if !hit {
                continue;
            }
            let p = self.st.borrow().position;
            let own_x = cell_of(p[0], CELL_WIDTH_X.with(std::cell::Cell::get));
            let own_z = cell_of(p[2], CELL_WIDTH_Z.with(std::cell::Cell::get));
            if x2 == own_x.cast_signed() && z2 == own_z.cast_signed() {
                break;
            }
            self.connections.borrow_mut()[i].wires.clear();
            let dir = crate::network_placement_utils::get_0_to_3_direction(
                own_x,
                own_z,
                x2.cast_unsigned(),
                z2.cast_unsigned(),
            )
            .trunc::<u8>();
            let mut mine = [[0.0f32; 3]; 4];
            let mut theirs = [[0.0f32; 3]; 4];
            self.get_line_connection_points(dir, &mut mine);
            other.get_line_connection_points(dir, &mut theirs);
            for k in 0..4 {
                let (pts, c1, c2) = Self::build_wire(&mine[k], &theirs[k]);
                self.connections.borrow_mut()[i].wires.push(pts);
                if Self::cell_has_water(self.st.borrow().cell_x, self.st.borrow().cell_z)
                    || Self::cell_has_water(x2.cast_unsigned(), z2.cast_unsigned())
                {
                    let mut p3 = vec![[0.0f32; 3]; 3];
                    Self::bezier_3d_4_controls_array(&mine[k], &c1, &c2, &theirs[k], &mut p3, 3);
                    self.connections.borrow_mut()[i].water_wires.push(p3);
                }
            }
            self.post_changed();
            self.st.borrow_mut().dirty = true;
            break;
        }
    }

    /// Called when the other pole is released: each line is removed from the occupant manager with `RemoveOccupant(line, true, 0)` and released, and the list is cleared.
    /// Clears the field at offset 0x20.
    /// Sends the changed message when this pole owns the connection and `quiet` is false. Marks dirty.
    pub fn remove_connection_at(&self, i: usize, quiet: bool) {
        let pole = self.connections.borrow_mut()[i].pole.take();
        drop(pole);
        let om = ctx().city().get_occupant_manager();
        let lines = self.connections.borrow().get(i).map(|c| c.lines.clone()).unwrap_or_default();
        for line in &lines {
            let occ: Rc<dyn OccupantInterface> = line.clone();
            om.as_ref().expect("cISC4OccupantManager").remove_occupant(Some(&occ), true, 0);
        }
        let owner = {
            let mut conns = self.connections.borrow_mut();
            let c = &mut conns[i];
            c.lines.clear();
            c.lines_inserted = false;
            c.owner
        };
        if owner && !quiet {
            self.post_changed();
        }
        self.st.borrow_mut().dirty = true;
    }

    /// Looks up the first connection to `other` (the other pole's cell lookup is unused), removes it, and erases it from the list.
    pub fn remove_connection(&self, other: Option<&Rc<PowerPoleOccupant>>, quiet: bool) {
        let Some(other) = other else { return };
        let (mut x, mut z) = (0i32, 0i32);
        PowerPoleOccupantInterface::get_cell(&**other, &mut x, &mut z);
        let pos = self.connections.borrow().iter().position(|c| c.pole.as_ref().is_some_and(|p| Rc::ptr_eq(p, other)));
        if let Some(i) = pos {
            self.remove_connection_at(i, quiet);
            self.connections.borrow_mut().remove(i);
        }
    }

    /// Sets the owner flag of the connection to `other` to `draw`, with this cell ordered before the other's (z, then x).
    /// Returns nothing.
    pub fn draw_connection(&self, other: &Rc<PowerPoleOccupant>, draw: bool) {
        let (mut x, mut z) = (0i32, 0i32);
        PowerPoleOccupantInterface::get_cell(&**other, &mut x, &mut z);
        let n = self.connections.borrow().len();
        for i in 0..n {
            if !self.connections.borrow()[i].pole.as_ref().is_some_and(|p| Rc::ptr_eq(p, other)) {
                continue;
            }
            let mut flag = draw;
            if flag {
                let (mut x2, mut z2) = (0i32, 0i32);
                PowerPoleOccupantInterface::get_cell(&**other, &mut x2, &mut z2);
                let (own_x, own_z) = (self.st.borrow().cell_x, self.st.borrow().cell_z);
                flag = match own_z.cmp(&z2.cast_unsigned()) {
                    std::cmp::Ordering::Less => true,
                    std::cmp::Ordering::Equal => own_x < x2.cast_unsigned(),
                    std::cmp::Ordering::Greater => false,
                };
            }
            self.connections.borrow_mut()[i].owner = flag;
            return;
        }
    }

    /// Sets the model's transform so its translation is the position plus the exemplar's offset vector.
    pub fn set_model_position(&self) {
        let Some(model) = self.model.borrow().clone() else { return };
        let mut t = identity_transform();
        model.get_transform(&mut t);
        let mut pos = [0.0f32; 3];
        OccupantInterface::get_position(self, &mut pos);
        let mut offs = Vec::new();
        let holder = self.exemplar_holder().expect("default exemplar (null: the original crashes)");
        prop_value_vec_f32(&*holder, PROP_MODEL_OFFSET, &mut offs);
        t.trans_scale[0] = pos[0] + offs[0];
        t.trans_scale[1] = pos[1] + offs[1];
        t.trans_scale[2] = pos[2] + offs[2];
        t.flags |= 1;
        t.generation = t.generation.wrapping_add(1);
        model.set_transform(&t);
    }

    /// Loads the model for the RKT1 key of the instance given by zoom and rotation (the instance id from `GetModelInstanceID`; the field at 0x100 is 1 or 8), taking the model resource from the resource manager.
    /// Its instance 0 replaces the old model.
    /// Then sets the model position and owner, and rotates the model by the view angle. Returns 0.
    pub fn load_model(&self) -> i32 {
        let Some(holder) = self.exemplar_holder() else { return 0 };
        let c = (-4982291868632946665i64).cast_unsigned();
        let mut key = PersistResourceKey { type_id: c.trunc::<u32>(), group_id: (c >> 32) as u32, instance_id: 0 };
        prop_value_key(&*holder, PROP_RESOURCE_KEY_TYPE1, &mut key);
        let flag = i32::from(self.st.borrow().night_model_flag_100 == 1 || self.st.borrow().night_model_flag_100 == 8);
        key.instance_id = crate::model_maker_utility::get_model_instance_id_occupant(
            self,
            self.st.borrow().zoom,
            self.st.borrow().rotation,
            flag,
            false,
            None,
            None,
        );
        if RES_MAN.with(|r| r.borrow().is_none()) {
            return 0;
        }
        let Some(res) =
            ::av_res::exemplar_cache::sp_rm_slots().and_then(|rm| rm.get_resource(&key, IID_IS3_D_RES_MODEL))
        else {
            return 0;
        };
        let Some(res) = res.role::<dyn ResModelInterface>() else { return 0 };
        let old = self.model.borrow_mut().take();
        drop(old);
        let mut inst = None;
        res.get_model_instance(0, &mut inst);
        *self.model.borrow_mut() = inst.clone();
        if let Some(model) = inst {
            self.set_model_position();
            let me = av_iface::occupant_handle(self.me_rc());
            model.set_owner(Some(&me));
            let mut t = identity_transform();
            model.get_transform(&mut t);
            let angle = view_utilities_f24();
            let co = framework::x86_libm::cosf(angle);
            let si = framework::x86_libm::sinf(-angle);
            let s0 = si * 0.0;
            let nc = -(co * 0.0);
            let s0p = s0 + 0.0;
            t.rot.rows[0] = Vector3 { x: co, y: nc, z: si };
            t.rot.rows[1] = Vector3 { x: s0p, y: 1.0 - s0 * 0.0, z: nc };
            t.rot.rows[2] = Vector3 { x: 0.0 - si, y: s0p, z: co };
            t.flags |= 4;
            t.generation = t.generation.wrapping_add(1);
            model.set_transform(&t);
        }
        0
    }

    /// Builds the floor quad from corners (-1,-1), (-1,1), (1,1), (1,-1), each scaled by 10 times 0.5 around the position.
    /// Turns it 45 degrees when the high word of the RKT1 instance is 0x0503 or 0x0504.
    /// UVs use `kTextureU` and `kTextureV`, and the colour is -1.
    pub fn create_floor(&self) {
        const CORNERS: [[f32; 2]; 4] = [[-1.0, -1.0], [-1.0, 1.0], [1.0, 1.0], [1.0, -1.0]];
        const KU: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
        const KV: [f32; 4] = [0.0, 1.0, 1.0, 0.0];
        let (mut m18, mut m20, mut m24, mut m2c, mut m30) = (1.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut m38 = 1.0f32;
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let holder = self.exemplar_holder().expect("default exemplar (null: the original crashes)");
        if prop_value_key(&*holder, PROP_RESOURCE_KEY_TYPE1, &mut key) {
            let hi = key.instance_id & 0xffff_0000;
            if hi == 0x0503_0000 || hi == 0x0504_0000 {
                let (o18, o20, o24, o2c, o30) = (m18, m20, m24, m2c, m30);
                m18 = o18 * FLOOR_COS - o20 * FLOOR_SIN;
                m24 = o24 * FLOOR_COS - o2c * FLOOR_SIN;
                m30 = o30 * FLOOR_COS - 1.0 * FLOOR_SIN;
                m20 = o20 * FLOOR_COS + o18 * FLOOR_SIN;
                m2c = o2c * FLOOR_COS + o24 * FLOOR_SIN;
                m38 = 1.0 * FLOOR_COS + o30 * FLOOR_SIN;
            }
        }
        let p = self.st.borrow().position;
        let mut floor = self.floor_mut();
        floor.clear();
        for i in 0..4 {
            let x = CORNERS[i][0] * 10.0 * 0.5;
            let z = CORNERS[i][1] * 10.0 * 0.5;
            let rx = m18 * x + m24 * 0.0 + m30 * z;
            let rz = x * m20 + m2c * 0.0 + z * m38;
            floor.push(NetworkVertex { pos: [rx + p[0], p[1], rz + p[2]], color: [0xff; 4], uv: [KU[i], KV[i]] });
        }
    }

    /// Clears `out`, then appends floor[a], (a.x, base, a.z), (b.x, base, b.z), and floor[b].
    /// UVs are (0,0), (0,(a.y-base)/16), (1,(b.y-base)/16), (1,0).
    /// Colour bytes 0..2 are 0xff, and byte 3 is the floor vertex's.
    pub fn add_wall_quad(&self, a: u32, b: u32, out: &mut Vec<NetworkVertex>) {
        out.clear();
        let floor = self.floor_ref();
        let fa = floor[a as usize];
        let fb = floor[b as usize];
        let base = self.st.borrow().wall_base;
        let col = |v: &NetworkVertex| [0xff, 0xff, 0xff, v.color[3]];
        out.push(NetworkVertex { pos: fa.pos, color: col(&fa), uv: [0.0, 0.0] });
        out.push(NetworkVertex {
            pos: [fa.pos[0], base, fa.pos[2]],
            color: col(&fa),
            uv: [0.0, (fa.pos[1] - base) * 0.0625],
        });
        out.push(NetworkVertex {
            pos: [fb.pos[0], base, fb.pos[2]],
            color: col(&fb),
            uv: [1.0, (fb.pos[1] - base) * 0.0625],
        });
        out.push(NetworkVertex { pos: fb.pos, color: col(&fb), uv: [1.0, 0.0] });
    }

    /// Clears both wall vectors, then builds the two visible walls for the rotation at offset 0x110.
    pub fn create_walls(&self) {
        const SIDES: [[usize; 2]; 4] = [[2, 3], [3, 0], [0, 1], [1, 2]];
        const EDGES: [[u32; 2]; 4] = [[0, 1], [3, 0], [2, 3], [1, 2]];
        let mut walls = std::mem::take(&mut *self.walls_mut());
        walls[0].clear();
        walls[1].clear();
        let r = self.st.borrow().rotation.wrap::<usize>();
        let e0 = EDGES[SIDES[r][0]];
        self.add_wall_quad(e0[0], e0[1], &mut walls[0]);
        let e1 = EDGES[SIDES[r][1]];
        self.add_wall_quad(e1[0], e1[1], &mut walls[1]);
        *self.walls_mut() = walls;
    }

    /// On a new zoom, each texture in the texture-resource map is released and fetched again (ids 0x7ab50e44, 0x1abe787d, and the stored id). A failed fetch is tried once more.
    /// Then stores the rotation and zoom, and reloads the model, floor and walls.
    /// The draw context is not used here: the caller passes its zoom and rotation.
    pub fn change_zoom_level(&self, zoom: i32, rotation: i32) {
        if CUR_ZOOM.with(std::cell::Cell::get) != zoom {
            CUR_ZOOM.with(|z| z.set(zoom));
            let keys: Vec<u32> = TEX_RES_ID_TO_INFO_MAP.with(|m| m.borrow().iter().map(|(k, _)| *k).collect());
            for id in keys {
                let old =
                    TEX_RES_ID_TO_INFO_MAP.with(|m| m.borrow_mut().get_mut(&id).and_then(std::option::Option::take));
                drop(old);
                let key = PersistResourceKey { type_id: 0x7ab5_0e44, group_id: 0x1abe_787d, instance_id: id };
                let f = TEXTURE_BINDING_FACTORY
                    .with(|f| f.borrow().clone())
                    .expect("cSC4PowerPoleOccupant::spTextureBindingFactory");
                let b = f.get_binding_by_key(&key).or_else(|| f.get_binding_by_key(&key));
                TEX_RES_ID_TO_INFO_MAP.with(|m| {
                    if let Some(slot) = m.borrow_mut().get_mut(&id) {
                        *slot = b;
                    }
                });
            }
        }
        self.st.borrow_mut().rotation = rotation;
        self.st.borrow_mut().zoom = zoom;
        self.load_model();
        self.create_floor();
        self.create_walls();
    }

    // R-O0-05b: the overrides the Occupant base dispatches to, and the class's own virtuals.

    /// The object as a message target.
    fn as_target(&self) -> framework::message2::TargetRef {
        self.me_rc() as Rc<dyn framework::message2::MessageTarget2Interface>
    }

    /// Gets the default exemplar of the occupant, without adding a reference.
    fn default_exemplar(&self) -> Option<Rc<dyn ResExemplarInterface>> {
        let holder = self.occ.as_property_holder()?;
        let eh = holder.as_exemplar_property_holder()?;

        eh.get_default_exemplar()
    }

    /// Runs the base occupant init, then reads the cell width in X and Z from the city.
    /// Sends the occupant-inserted notification once (flag at 0x18d), then releases the model. Returns true.
    fn occ_init(&self) -> bool {
        self.occ.init(self);
        let city = ctx().city();
        CELL_WIDTH_X.with(|c| c.set(city.cell_width_x()));
        CELL_WIDTH_Z.with(|c| c.set(city.cell_width_z()));
        let is_unregistered = self.st.borrow().notification_registered == 0;
        if is_unregistered && let Some(ms2) = sl_ms2() {
            ms2.subscribe::<msg::OccupantInserted>(&self.as_target());
            self.st.borrow_mut().notification_registered = 1;
        }
        let m = self.model.borrow_mut().take();
        drop(m);
        true
    }

    /// Breaks all connections at the destination with `true`, clears the field at 0x120, and releases the model.
    /// Empties the floor and wall vectors, and removes the notification when the flag at 0x18d is set.
    /// Stops the effect if it is started, then releases it, and runs the base shutdown. Returns true.
    fn occ_shutdown(&self) -> bool {
        PowerPoleOccupantInterface::break_all_connections_at_destination(self, true);
        self.st.borrow_mut().dirty = false;
        let m = self.model.borrow_mut().take();
        drop(m);
        self.floor_mut().clear();
        {
            let mut w = self.walls_mut();
            w[0].clear();
            w[1].clear();
        }
        let is_unregistered = self.st.borrow().notification_registered == 0;
        if !is_unregistered && let Some(ms2) = sl_ms2() {
            ms2.unsubscribe::<msg::OccupantInserted>(&self.as_target());
            self.st.borrow_mut().notification_registered = 0;
        }
        let effect = self.effect.borrow().clone();
        if let Some(e) = effect {
            if e.is_started() {
                e.stop(VisualEffectTransitionType(1));
            }
            let e = self.effect.borrow_mut().take();
            drop(e);
        }
        self.occ.shutdown(self);
        true
    }

    /// Copies the position from the three floats at offsets 0xdc to 0xe4.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        *p = self.st.borrow().position;
    }

    /// Stores the position and updates the model position.
    /// Sets the cell to the position divided by cell width (low 32 bits).
    /// Sets the wall base to the lowest of the cell's four corner altitudes (strict comparison), then creates the floor and walls.
    /// If there is an effect, sets its source transform to identity with translation at the position, count 1 and flags 1.
    fn occ_set_position(&self, p: &[f32; 3]) {
        self.st.borrow_mut().position = *p;
        self.set_model_position();
        let t = ctx().terrain();
        let w = t.cell_width();
        let cx = cvttss2si64(p[0] / w).trunc::<u32>();
        self.st.borrow_mut().cell_x = cx;
        let cz = cvttss2si64(p[2] / w).trunc::<u32>();
        self.st.borrow_mut().cell_z = cz;
        let mut h = [0f32; 4];
        t.get_cell_corner_altitudes(cx, cz, &mut h);
        let mut m = h[0];
        self.st.borrow_mut().wall_base = m;
        for &v in &h[1..] {
            if m > v {
                self.st.borrow_mut().wall_base = v;
                m = v;
            }
        }
        self.create_floor();
        self.create_walls();
        let effect = self.effect.borrow().clone();
        let Some(e) = effect else { return };
        let mut tr = identity_transform();
        let pos = self.st.borrow().position;
        tr.trans_scale = [pos[0], pos[1], pos[2], 1.0];
        tr.generation = 1;
        tr.flags = 1;
        e.set_source_transform(&tr);
    }

    /// When the flag at 0x120 is set, rebuilds the cell box (offsets 0x124 to 0x130) from the own cell (position divided by cell width, truncated to int) and the cells of connections that have wires, using unsigned comparisons.
    /// The z maximum is only tested when the minimum did not move. The flag is then cleared.
    /// Min is (cell * width, wall base) and max is ((cell + 1) * width, y + 60).
    fn occ_get_bounding_box(&self, a: &mut [f32; 3], b: &mut [f32; 3]) {
        let wx = CELL_WIDTH_X.with(std::cell::Cell::get);
        if self.st.borrow().dirty {
            let p = self.st.borrow().position;
            let x = cvttss2si(p[0] / wx).cast_unsigned();
            let z = cvttss2si(p[2] / CELL_WIDTH_Z.with(std::cell::Cell::get)).cast_unsigned();
            let mut bc = [x, z, x, z];
            let (mut min_z, mut max_z) = (z, z);
            for c in self.connections.borrow().iter() {
                if c.wires.is_empty() {
                    continue;
                }
                let cx = c.cell[0].cast_unsigned();
                if bc[0] <= cx {
                    if bc[2] < cx {
                        bc[2] = cx;
                    }
                } else {
                    bc[0] = cx;
                }
                let cz = c.cell[1].cast_unsigned();
                if min_z > cz {
                    bc[1] = cz;
                    min_z = cz;
                } else if max_z < cz {
                    bc[3] = cz;
                    max_z = cz;
                }
            }
            self.st.borrow_mut().bbox_cells = bc;
            self.st.borrow_mut().dirty = false;
        }
        let bc = self.st.borrow().bbox_cells;
        let wz = CELL_WIDTH_Z.with(std::cell::Cell::get);
        a[0] = bc[0].cast_signed().to_f32_lossy() * wx;
        a[2] = bc[1].cast_signed().to_f32_lossy() * wz;
        a[1] = self.st.borrow().wall_base;
        b[0] = bc[2].wrapping_add(1).cast_signed().to_f32_lossy() * wx;
        b[2] = bc[3].wrapping_add(1).cast_signed().to_f32_lossy() * wz;
        b[1] = self.st.borrow().position[1] + 60.0;
    }

    /// Takes the default exemplar's key. If the low nibble of (instance >> 8) + 15 is 0 to 3, selects the connection-point table for offset 0x138: cardinal, cardinal, diagonal, diagonal.
    /// Returns nothing.
    pub fn init_connection_points(&self) {
        let ex = self.default_exemplar().expect("default exemplar (null: the original crashes)");
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        ex.get_key(&mut key);
        let v = ((key.instance_id >> 8).trunc::<u8>()).wrapping_add(15);
        if v & 0xf <= 3 {
            self.st.borrow_mut().connection_points = Some(CONNECTION_POINT_TABLES[(v & 0xf) as usize]);
        }
    }

    /// Does nothing if it is already the default exemplar.
    /// Otherwise stores the new exemplar (ref-counted, releasing the old one), reloads the model, reinitialises connection points, and updates each connection both ways.
    pub fn set_default_exemplar(&self, ex: Option<&Rc<dyn ResExemplarInterface>>) {
        let cur = self.default_exemplar();
        let same = match (&cur, ex) {
            (None, None) => true,
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            _ => false,
        };
        if same {
            return;
        }
        ExemplarPropertyHolderInterface::set_default_exemplar(&**self.occ.holder(), ex);
        self.load_model();
        self.init_connection_points();
        let me = self.me_rc();
        let n = self.connections.borrow().len();
        for i in 0..n {
            let p = self.connections.borrow()[i].pole.clone();
            self.update_connection(p.as_ref());
            if let Some(p) = p {
                p.update_connection(Some(&me));
            }
        }
    }

    /// Runs the static init once. If already initialised, returns true.
    /// Otherwise runs the base init and takes rotation and zoom from the view utilities.
    /// Stores `a3` at offset 0x100, sets the default exemplar, loads the model, and initialises connection points.
    /// Empties the floor and wall vectors, sets the u16 draw attribute at 0x90 to 0 and the float at 0xa0 to 1.0.
    /// When distressed, sets distressed to true.
    pub fn init_with(&self, ex: Option<&Rc<dyn ResExemplarInterface>>, night_model_flag: i32) -> bool {
        if !INITED.with(std::cell::Cell::get) {
            static_init();
        }
        if self.occ.is_initialized() {
            return true;
        }
        OccupantInterface::init(self);
        let (mut zoom, mut rot) = (0i32, 0i32);
        ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rot);
        self.st.borrow_mut().rotation = rot;
        self.st.borrow_mut().zoom = zoom;
        self.st.borrow_mut().night_model_flag_100 = night_model_flag;
        self.set_default_exemplar(ex);
        self.load_model();
        self.init_connection_points();
        self.floor_mut().clear();
        {
            let mut w = self.walls_mut();
            w[0].clear();
            w[1].clear();
        }
        let mut a = self.model_basic.get_draw_attributes();
        a[0] &= 0xffff_0000;
        a[4] = 1.0f32.to_bits();
        self.model_basic.set_draw_attributes(&a);
        if self.st.borrow().distressed {
            PowerPoleOccupantInterface::set_distressed(self, true);
        }
        true
    }

    /// The transform's translation is set to the position, flags gain bit 1, and count goes up by one.
    /// The object itself (ref-counted) is the one instance. Returns 0.
    pub fn get_model_instances(
        &self,
        _zoom: i32,
        _rotation: i32,
        out: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        _max: i32,
        count: &mut i32,
    ) -> bool {
        let mut p = [0f32; 3];
        OccupantInterface::get_position(self, &mut p);
        *count = 0;
        {
            let mut t = self.transform_mut();
            t.trans_scale[0] = p[0];
            t.trans_scale[1] = p[1];
            t.trans_scale[2] = p[2];
            t.flags |= 1;
            t.generation = t.generation.wrapping_add(1);
        }
        out[(*count).wrap::<usize>()] = Some(self.me_rc() as Rc<dyn ModelInstanceInterface>);
        *count += 1;
        false
    }

    /// Gets the wire cells of the first connection to `other`. Returns 0 if there is no such connection.
    pub fn get_wire_cells_to(&self, other: &PowerPoleOccupant, out: &mut Vec<GridPoint<u32>>) -> i32 {
        let n = self.connections.borrow().len();
        for i in 0..n {
            let hit = self.connections.borrow()[i].pole.as_ref().is_some_and(|p| std::ptr::eq(&raw const **p, other));
            if hit {
                return PowerPoleOccupantInterface::get_wire_cells(self, i.trunc::<i32>(), out);
            }
        }
        0
    }

    /// Stores `h` in the byte at 0x91 of the draw attributes block at 0x70, and sets bit 0 of the byte at 0x90 to whether `h` is nonzero.
    pub fn set_highlight_impl(&self, h: i32, _on: bool) {
        let mut a = self.model_basic.get_draw_attributes();
        let b0 = a[0].trunc::<u8>();
        let b0 = if h == 0 { b0 & 0xfe } else { b0 | 1 };
        a[0] = (a[0] & 0xffff_0000) | ((u32::from(h.trunc::<u8>())) << 8) | u32::from(b0);
        self.model_basic.set_draw_attributes(&a);
    }

    /// For this occupant only: removes the notification when the flag at 0x18d is set, then inserts all power line occupants.
    /// `is_me` is a pointer comparison against the owner field at 0x10.
    pub fn do_occupant_inserted(&self, is_me: bool) {
        if !is_me {
            return;
        }
        let is_unregistered = self.st.borrow().notification_registered == 0;
        if !is_unregistered && let Some(ms2) = sl_ms2() {
            ms2.unsubscribe::<msg::OccupantInserted>(&self.as_target());
            self.st.borrow_mut().notification_registered = 0;
        }
        PowerPoleOccupantInterface::insert_all_power_line_occupants(self);
    }

    /// Returns false when there is no model.
    /// Otherwise the box is the model's bounds (from min 1 and max 0) moved to the position and grown by every vertex of the two walls (strict comparisons).
    /// A ray hit from `origin` along `dir` that is nearer than the current `dist` replaces it.
    /// The three context fields are passed as arguments.
    pub fn pick_ray(&self, origin: &[f32; 3], dir: &[f32; 3], dist: &mut f32) -> bool {
        let Some(m) = self.model.borrow().clone() else { return false };
        let mut bb = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        m.get_bounds(&mut bb);
        let p = self.st.borrow().position;
        let mut lo = [bb.min.x + p[0], bb.min.y + p[1], bb.min.z + p[2]];
        let mut hi = [p[0] + bb.max.x, p[1] + bb.max.y, p[2] + bb.max.z];
        for w in self.walls_ref().iter() {
            for v in w {
                for (k, l) in lo.iter_mut().enumerate() {
                    if *l > v.pos[k] {
                        *l = v.pos[k];
                    }
                }
                for (k, h) in hi.iter_mut().enumerate() {
                    if v.pos[k] > *h {
                        *h = v.pos[k];
                    }
                }
            }
        }
        let mut hit = [0f32; 3];
        if !::av_lib::geometry_utilities::GeometryUtilities::ray_intersects_bounding_box(
            origin,
            dir,
            &lo,
            &hi,
            Some(&mut hit),
        ) {
            return false;
        }
        let d = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line(origin, &hit);
        if *dist > d {
            *dist = d;
            return true;
        }
        false
    }

    /// The light of a quad (Draw): `GetNormalToTriangle` of its first three points, normalized
    /// (`k_one / sqrt`, the sum as the original: x*x + y*y, then z*z + that), and the lighting
    /// manager's GetColor(normal, first point) (slot 21) times the highlight colour.
    fn quad_shade(lm: &dyn LightingManagerInterface, v: &[NetworkVertex], hc: &[f32; 3]) -> [f32; 3] {
        let mut n = [0f32; 3];
        ::av_lib::geometry_utilities::GeometryUtilities::get_normal_to_triangle(
            &v[0].pos, &v[1].pos, &v[2].pos, &mut n,
        );
        let s = n[0] * n[0] + n[1] * n[1];
        let s = n[2] * n[2] + s;
        let inv = 1.0f32 / s.sqrt();
        let nv = Vector3 { x: n[0] * inv, y: n[1] * inv, z: inv * n[2] };
        let p = Vector3 { x: v[0].pos[0], y: v[0].pos[1], z: v[0].pos[2] };
        let c = lm.get_color_vector_normal(&nv, &p);
        [c.x * hc[0], c.y * hc[1], c.z * hc[2]]
    }

    /// Without a model, loads the model, floor and walls first.
    /// The highlight colour is white, or taken from the context's table at offset 0x88, indexed at 0x91.
    /// Calls `ChangeZoomLevel` on a new zoom or rotation, then draws the model with this object's draw attributes.
    /// Lights the floor and the two walls with the renderer's lighting manager (foundation top and wall textures), then draws the power lines.
    pub fn draw_with(&self, ctx: &mut dyn PowerPoleDrawContext, highlight: bool) -> bool {
        if self.model.borrow().is_none() {
            self.load_model();
            self.create_floor();
            self.create_walls();
        }
        let hc = if highlight {
            ctx.highlight_color((self.model_basic.get_draw_attributes()[0] >> 8).trunc::<u8>() as usize)
        } else {
            [1.0f32, 1.0, 1.0]
        };
        let cur = CUR_ZOOM.with(std::cell::Cell::get);
        if cur != ctx.zoom() || self.st.borrow().zoom != cur || self.st.borrow().rotation != ctx.rotation() {
            self.change_zoom_level(ctx.zoom(), ctx.rotation());
        }
        let model = self.model.borrow().clone();
        if let Some(m) = model {
            let mut attrs = self.model_basic.get_draw_attributes();
            m.set_draw_attributes(&mut attrs);
            m.draw(ctx.draw_context(), false);
        }
        let rs = POWER_POLE_PACKED_RENDER_STATE.with(std::cell::Cell::get);
        ctx.set_render_state(&::av_scene3d::packed_render_state::PackedRenderStateBits { state: rs[0], mask: rs[1] });
        ctx.reset_model_view_transform();
        let r = av_iface::prelude::ctx().renderer();
        let lm = r.get_lighting_manager().expect("cISC4LightingManager (null: the original crashes)");
        let floor = self.floor_ref().clone();
        let shade = Self::quad_shade(&*lm, &floor, &hc);
        ctx.set_shade(&shade);
        let top = texture_of(K_FOUNDATION_TOP_TEXTURE);
        ctx.set_tex_filtering(1, 1, 0);
        ctx.set_tex_wrap_modes(2, 2, 0);
        ctx.set_texture(top, 0);
        ctx.draw_prims(6, 10, floor.len().trunc::<u32>(), &floor);
        ctx.reset_shade();
        let wall = texture_of(K_FOUNDATION_WALL_TEXTURE);
        ctx.set_tex_filtering(1, 1, 0);
        ctx.set_tex_wrap_modes(3, 3, 0);
        ctx.set_texture(wall, 0);
        let walls = self.walls_ref().clone();
        for w in &walls {
            let shade = Self::quad_shade(&*lm, w, &hc);
            ctx.set_shade(&shade);
            ctx.draw_prims(6, 10, w.len().trunc::<u32>(), w);
        }
        ctx.reset_shade();
        self.draw_powerlines(ctx);
        true
    }

    /// Only runs with a positive (or NaN) width factor for the zoom (offset 0x114).
    /// For each connection this pole owns: a quad per wire segment (half-width `factor` across the xz direction, v = length / 8) with the power line texture.
    /// Then a buoy quad (factor * 4) at every water-curve point except the last, with the buoy texture.
    /// Vertex format `V3F_T2F`, drawn as fans of 4.
    pub fn draw_powerlines(&self, ctx: &mut dyn PowerPoleDrawContext) {
        let z = (self.st.borrow().zoom as isize).cast_unsigned();
        let factor = || POWER_LINE_WIDTH_FACTORS.with(|f| f.borrow()[z]);
        if factor() <= 0.0 {
            return;
        }
        let conns = self.connections.borrow();
        for c in conns.iter() {
            if !c.owner {
                continue;
            }
            ctx.set_texture(texture_of(K_POWER_LINE_TEXTURE), 0);
            for wire in &c.wires {
                let n = wire.len().trunc::<i32>();
                if n < 2 {
                    continue;
                }
                for k in 0..(n - 1).wrap::<usize>() {
                    let (p, q) = (wire[k], wire[k + 1]);
                    let dx = q[0] - p[0];
                    let dz = q[2] - p[2];
                    let len = (dx * dx + dz * dz).sqrt();
                    let inv = 1.0f32 / len;
                    let ux = dx * inv;
                    let uz = inv * dz;
                    let w = factor();
                    let l = len * 0.125;
                    let quad = [
                        [p[0] - w * uz, p[1], w * ux + p[2], 0.0, 0.0],
                        [w * uz + p[0], p[1], p[2] - w * ux, 0.0, 1.0],
                        [w * uz + q[0], q[1], q[2] - w * ux, l, 1.0],
                        [q[0] - uz * w, q[1], ux * w + q[2], l, 0.0],
                    ];
                    ctx.draw_prims_v3f_t2f(6, 2, 4, &quad);
                }
            }
            if c.water_wires.is_empty() {
                continue;
            }
            ctx.set_texture(texture_of(K_POWER_LINE_BUOY_TEXTURE), 0);
            for ww in &c.water_wires {
                let n = ww.len().trunc::<i32>() - 1;
                if n <= 0 {
                    continue;
                }
                for p in ww.iter().take(n.wrap::<usize>()) {
                    let w4 = factor() * 4.0;
                    let quad = [
                        [p[0] - w4, p[1], p[2] - w4, 0.0, 0.0],
                        [p[0] - w4, p[1], w4 + p[2], 0.0, 1.0],
                        [w4 + p[0], p[1], w4 + p[2], 1.0, 1.0],
                        [w4 + p[0], p[1], p[2] - w4, 1.0, 0.0],
                    ];
                    ctx.draw_prims_v3f_t2f(6, 2, 4, &quad);
                }
            }
        }
    }
}

/// The view angle that `LoadModel` turns the model by: the rotation as a float times pi/2, the same product the camera update stores. Both start at zero.
/// The static class has no member access here, so the value is recomputed from the zoom-and-rotation getter, giving bit-identical results.
fn view_utilities_f24() -> f32 {
    let (mut zoom, mut rotation) = (0i32, 0i32);
    ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
    rotation.to_f32_lossy() * f32::from_bits(0x3fc9_0fdb)
}

impl Drop for PowerPoleOccupant {
    /// Releases the model and effect, and frees the vertex vectors and connections. The connections' poles and lines are not released.
    fn drop(&mut self) {
        drop(self.model.get_mut().take());
        let _ = self.effect.get_mut().as_ref();
    }
}

impl Object for PowerPoleOccupant {
    // Interface query: the message-target interface is the object at offset 8.
    // The concrete class and pole-occupant interfaces return this.
    // The mesh-and-material interface returns the model when there is one.
    // Everything else falls through to the base occupant's query, then to the model-instance query.
    framework::interfaces! { PowerPoleOccupant {
        dyn framework::message2::MessageTarget2Interface,
        struct PowerPoleOccupant,
        id IID_POWER_LINE_OCCUPANT_A9764C8C => |o| o.me.upgrade().map(|m| m as framework::DynObj),
        dyn PowerPoleOccupantInterface,
        dyn MeshAndMaterialInterface => |o| o.model.borrow().clone().and_then(|m| m.as_mesh_and_material()),
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn ExemplarPropertyHolderInterface => |o| o.occ.exemplar_holder_face(),
        dyn PropertyHolderInterface => |o| o.occ.property_holder_face(),
        dyn ModelInstanceInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Delegates to the base occupant's add-ref on the occupant at offset 0x10.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            // Delegates to the base occupant's release on the occupant at offset 0x10.
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl PowerPoleOccupantInterface for PowerPoleOccupant {
    /// Returns this pole's occupant base view without adding a reference; the returned Rc is a borrowed pointer.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.me_rc() as Rc<dyn OccupantInterface>)
    }
    /// Returns the number of connections, which is the length of the connection list.
    fn get_number_of_connections(&self) -> i32 {
        self.connections.borrow().len().trunc::<i32>()
    }
    /// Returns 0 for an out-of-range index. If the connection belongs to the other pole, the other pole answers the query instead, given this pole. Otherwise `out` is cleared and filled with the cells along a DDA walk from this pole's cell (position divided by the cell width, as float) to the other pole's cell. The walk has `max(|dx|, |dz|) + 1` points, with each coordinate truncated toward zero. The long axis steps by 1 and the short axis steps by the ratio, which is 0 when dz is 0. Returns 1.
    fn get_wire_cells(&self, index: i32, out_cells: &mut Vec<GridPoint<u32>>) -> i32 {
        if index < 0 {
            return 0;
        }
        let i = index.wrap::<usize>();
        let (owner, pole, cell) = {
            let c = self.connections.borrow();
            if c.len() <= i {
                return 0;
            }
            (c[i].owner, c[i].pole.clone(), c[i].cell)
        };
        if !owner && let Some(p) = pole {
            return p.get_wire_cells_to(self, out_cells);
        }
        out_cells.clear();
        let pos = self.st.borrow().position;
        let mut x = pos[0] / CELL_WIDTH_X.with(std::cell::Cell::get);
        let mut z = pos[2] / CELL_WIDTH_Z.with(std::cell::Cell::get);
        let dx = cell[0].cast_unsigned().to_f32_lossy() - x;
        let dz = cell[1].cast_unsigned().to_f32_lossy() - z;
        let ax = dx.abs();
        let az = dz.abs();
        let mut n = cvttss2si64(if az > ax { az } else { ax }).trunc::<i32>();
        let (sx, sz) = if ax > az { (1.0f32, az / ax) } else { (if 0.0 == dz { 0.0 } else { ax / az }, 1.0f32) };
        if n.wrapping_add(1) == 0 {
            return 1;
        }
        let sx = if dx < 0.0 { -sx } else { sx };
        let sz = if dz < 0.0 { -sz } else { sz };
        loop {
            out_cells.push(GridPoint { x: cvttss2si(x).cast_unsigned(), y: cvttss2si(z).cast_unsigned() });
            if n == 0 {
                return 1;
            }
            x += sx;
            z += sz;
            n -= 1;
        }
    }
    /// Breaks every connection from both ends. For each connection, the other pole first removes its connection back to this pole without quiet mode, then this pole removes the connection with the given quiet flag.
    fn break_all_connections_at_destination(&self, quiet_mode: bool) {
        let me = self.me_rc();
        let n = self.connections.borrow().len();
        for i in 0..n {
            let other = self.connections.borrow()[i].pole.clone();
            if let Some(o) = other {
                o.remove_connection(Some(&me), false);
            }
            self.remove_connection_at(i, quiet_mode);
        }
    }
    /// Returns the pole at the far end of connection `a0` as a borrowed reference, without incrementing the count.
    fn get_connection_occupant(&self, index: i32) -> Option<Rc<dyn PowerPoleOccupantInterface>> {
        self.connections.borrow()[(index as isize).cast_unsigned()]
            .pole
            .clone()
            .map(|p| p as Rc<dyn PowerPoleOccupantInterface>)
    }
    /// Writes the stored cell coordinates into the two outputs.
    fn get_cell(&self, out_x: &mut i32, out_z: &mut i32) {
        *out_x = self.st.borrow().cell_x.cast_signed();
        *out_z = self.st.borrow().cell_z.cast_signed();
    }
    /// Puts the power lines of each connection not yet inserted into the occupant manager, with flag 0, and marks each connection as inserted.
    fn insert_all_power_line_occupants(&self) {
        let om = ctx().try_occupant_manager();
        let n = self.connections.borrow().len();
        for i in 0..n {
            if self.connections.borrow()[i].lines_inserted {
                continue;
            }
            let lines = self.connections.borrow()[i].lines.clone();
            for l in &lines {
                let o: Rc<dyn OccupantInterface> = l.clone();
                om.as_ref().expect("SL::spOccupantManager (null: the original crashes)").insert_occupant(Some(&o), 0);
            }
            self.connections.borrow_mut()[i].lines_inserted = true;
        }
    }
    /// Returns the stored demolition cost as a 64-bit value.
    fn get_cost_of_demolition(&self) -> u64 {
        THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.sn_cost_of_demolition))
    }
    /// Returns the distressed flag.
    fn get_distressed(&self) -> bool {
        self.st.borrow().distressed
    }
    /// Sets the distressed flag. Clearing it stops the zap effect if it is running and releases the effect. Setting it does nothing if an effect already exists. Otherwise it creates the "powerpolezap" visual effect; if creation fails it stops there. On success it sets an identity transform translated to the pole's position, with count 1 and flags `0x101`, and starts the effect. A successful create that returns no effect is not guarded against.
    fn set_distressed(&self, is_distressed: bool) {
        self.st.borrow_mut().distressed = is_distressed;
        if !is_distressed {
            let effect = self.effect.borrow().clone();
            let Some(e) = effect else { return };
            if e.is_started() {
                e.stop(VisualEffectTransitionType(0));
            }
            let e = self.effect.borrow_mut().take();
            drop(e);
            return;
        }
        if self.effect.borrow().is_some() {
            return;
        }
        let mgr = ctx().effects_manager();
        let mut created = None;
        let ok = mgr.create_visual_effect_by_name("powerpolezap", &mut created);
        if !ok {
            return;
        }
        *self.effect.borrow_mut() = created;
        let e = self.effect.borrow().clone().expect("CreateVisualEffect gave a null effect (the original crashes)");
        let mut tr = identity_transform();
        let pos = self.st.borrow().position;
        tr.trans_scale = [pos[0], pos[1], pos[2], 1.0];
        tr.generation = 1;
        tr.flags = 1;
        e.set_source_transform(&tr);
        e.start(VisualEffectTransitionType(0));
    }
    /// Returns the preview flag.
    fn is_preview(&self) -> bool {
        self.st.borrow().preview
    }
    /// Sets the preview flag.
    fn set_preview(&self, enabled: bool) {
        self.st.borrow_mut().preview = enabled;
    }
}

impl PowerPoleOccupant {
    /// Typed form of `read`. Versions below 4 are [`LoadError::UnsupportedVersion`], counts above the vector limit are [`LoadError::CountExceedsLimit`], and a field the stream cannot supply is [`LoadError::StreamError`]. `Ok(true)` means the whole record was read; `Ok(false)` means the occupant base rejected its part, so the rest was left unread and the caller judges by the stream's error flag.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<bool, LoadError> {
        use ::av_lib::load_save_help::{MAX_VECTOR_COUNT, read_bounded_count};
        if !INITED.with(std::cell::Cell::get) {
            static_init();
        }
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver < 4 {
            return Err(LoadError::UnsupportedVersion { expected: 5, got: u32::from(ver) });
        }
        if !self.occ.read(s) {
            return Ok(false);
        }
        let mut t = self.st.borrow().transform.clone();
        if ver <= 4 {
            ::av_lib::load_save_help::transform_legacy_load(s, &mut t);
        } else {
            ::av_lib::load_save_help::read_s3d_transform(s, &mut t);
        }
        let mut p = self.st.borrow().position;
        for v in &mut p {
            s.get_float32(v);
        }
        {
            let mut st = self.st.borrow_mut();
            st.transform = t;
            st.position = p;
        }
        let n = read_bounded_count(s, MAX_VECTOR_COUNT)?;
        self.connections.borrow_mut().truncate(n as usize);
        for i in 0..n as usize {
            let pole: Option<Rc<PowerPoleOccupant>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            let m = read_bounded_count(s, MAX_VECTOR_COUNT)?;
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            let mut lines = Vec::with_capacity((m as usize).min(4096));
            for _ in 0..m {
                let line: Option<Rc<PowerLineOccupant>> =
                    ::av_lib::load_save::read_serializable(s, false).ok().flatten();
                if s.get_error() {
                    return Err(LoadError::StreamError);
                }
                lines.extend(line);
            }
            let (mut f20, mut owner) = (0u8, 0u8);
            s.get_uint8(&mut f20);
            s.get_uint8(&mut owner);
            let cx = read_i32_checked(s)?;
            let cz = read_i32_checked(s)?;
            let wires = read_points(s).ok_or(LoadError::InvalidData("wire curves"))?;
            let water_wires = read_points(s).ok_or(LoadError::InvalidData("water wire curves"))?;
            let conn = TConnection {
                pole,
                lines,
                lines_inserted: f20 != 0,
                owner: owner != 0,
                cell: [cx, cz],
                wires,
                water_wires,
            };
            let mut conns = self.connections.borrow_mut();
            if i < conns.len() {
                conns[i] = conn;
            } else {
                conns.push(conn);
            }
        }
        let night_model_flag = read_u32_checked(s)?.cast_signed();
        let rotation = read_i32_checked(s)?;
        let zoom = read_i32_checked(s)?;
        let cell_x = read_i32_checked(s)?.cast_unsigned();
        let cell_z = read_i32_checked(s)?.cast_unsigned();
        {
            let mut st = self.st.borrow_mut();
            st.night_model_flag_100 = night_model_flag;
            st.rotation = rotation;
            st.zoom = zoom;
            st.cell_x = cell_x;
            st.cell_z = cell_z;
        }
        self.init_connection_points();
        for _ in 0..4 {
            let mut v = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            ::av_lib::load_save_help::read_s3d_vector3(s, &mut v);
        }
        let mut floor = Vec::new();
        read_from_stream(s, &mut floor);
        let mut walls = [Vec::new(), Vec::new()];
        read_from_stream(s, &mut walls[0]);
        read_from_stream(s, &mut walls[1]);
        let mut wall_base = self.st.borrow().wall_base;
        s.get_float32(&mut wall_base);
        let mut b = 0u8;
        s.get_uint8(&mut b);
        let mut a = self.model_basic.get_draw_attributes();
        let (mut b0, mut b1) = (a[0].trunc::<u8>(), (a[0] >> 8).trunc::<u8>());
        s.get_uint8(&mut b0);
        s.get_uint8(&mut b1);
        a[0] = (a[0] & 0xffff_0000) | ((u32::from(b1)) << 8) | u32::from(b0);
        let mut fa0 = f32::from_bits(a[4]);
        s.get_float32(&mut fa0);
        a[4] = fa0.to_bits();
        self.model_basic.set_draw_attributes(&a);
        let mut d = u8::from(self.st.borrow().distressed);
        s.get_uint8(&mut d);
        {
            let mut st = self.st.borrow_mut();
            st.floor = floor;
            st.walls = walls;
            st.wall_base = wall_base;
            st.byte_18c = u8::from(b != 0);
            st.distressed = d != 0;
        }
        let m = self.model.borrow_mut().take();
        drop(m);
        Ok(true)
    }
}

impl Serializable for PowerPoleOccupant {
    /// Writes the pole in save format version 5, starting with the occupant base data. If that succeeds, it writes the transform, position, connections (poles and lines as serializable objects, plus two flags), the cell, the wires and water curves as counted vec3 lists, a further value, rotation, zoom, the cell again, the first 4 connection points from the connection table, the floor and wall vertices, the wall base, another value, the two draw attribute bytes, a float and the distressed byte. Returns true only if the stream has no error.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(5);
        if self.occ.write(self, s) {
            ::av_lib::load_save_help::write_s3d_transform(s, &self.transform_ref());
            let p = self.st.borrow().position;
            s.set_float32(p[0]);
            s.set_float32(p[1]);
            s.set_float32(p[2]);
            let conns = self.connections.borrow();
            s.set_uint32(conns.len().trunc::<u32>());
            for c in conns.iter() {
                ::av_lib::load_save::write_serializable_rc(s, c.pole.as_ref());
                s.set_uint32(c.lines.len().trunc::<u32>());
                for l in &c.lines {
                    ::av_lib::load_save::write_serializable_rc(s, Some(l));
                }
                s.set_uint8(u8::from(c.lines_inserted));
                s.set_uint8(u8::from(c.owner));
                s.set_sint32(c.cell[0]);
                s.set_sint32(c.cell[1]);
                write_points(s, &c.wires);
                write_points(s, &c.water_wires);
            }
            drop(conns);
            s.set_uint32(self.st.borrow().night_model_flag_100.cast_unsigned());
            s.set_sint32(self.st.borrow().rotation);
            s.set_sint32(self.st.borrow().zoom);
            s.set_sint32(self.st.borrow().cell_x.cast_signed());
            s.set_sint32(self.st.borrow().cell_z.cast_signed());
            let table =
                self.st.borrow().connection_points.expect("+0x138 connection points (null: the original crashes)");
            for v in table.iter().take(4) {
                ::av_lib::load_save_help::write_s3d_vector3(s, &Vector3 { x: v[0], y: v[1], z: v[2] });
            }
            write_to_stream(s, &self.floor_ref());
            let walls = self.walls_ref();
            write_to_stream(s, &walls[0]);
            write_to_stream(s, &walls[1]);
            drop(walls);
            s.set_float32(self.st.borrow().wall_base);
            s.set_uint8(self.st.borrow().byte_18c);
            let a = self.model_basic.get_draw_attributes();
            s.set_uint8(a[0].trunc::<u8>());
            s.set_uint8((a[0] >> 8).trunc::<u8>());
            s.set_float32(f32::from_bits(a[4]));
            s.set_uint8(u8::from(self.st.borrow().distressed));
        }
        !s.get_error()
    }
    /// Reads a pole saved in format version 4 or later. The static setup runs once. Version 4 loads the
    /// transform with the legacy loader. The occupant base is read first, then the same fields that
    /// Write writes. Poles and lines are read with their class IDs, and none are released. Connection
    /// points are initialised before the four connection points are read, and the model is released at
    /// the end. Returns true only if the stream has no error.
    /// Unlike the original game, the four connection points are read and discarded, because the point
    /// tables are const and Write writes them back from that same table, so nothing is lost. A line that
    /// fails to load is skipped, so that connection's line count drops by one. Reason: `lines` is a
    /// Vec<Rc<PowerLineOccupant>> with no null entries. A null entry only appears in a save whose line
    /// object failed to load (a truncated stream or an unknown class), and keeping it would force every
    /// user to check for it. Pending: if a real save ever carries a null line, `lines` becomes
    /// `Vec<Option<Rc<..>>>`.
    fn read(&self, s: &dyn IStream) -> bool {
        match self.read_checked(s) {
            Ok(_) => !s.get_error(),
            Err(_) => false,
        }
    }
    framework::gzclsid! {
        /// The class ID this type is saved under: `0x09c0_5c6a`.
        return 0x09c0_5c6a
    }
}

/// The `OccupantInterface` implementation uses the occupant base macro, but overrides `set_highlight` with the pole's own version.
impl OccupantInterface for PowerPoleOccupant {
    fn as_power_pole_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::PowerPoleOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::PowerPoleOccupantInterface>)
    }
    fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    fn init(&self) -> bool {
        self.occ_init()
    }
    fn shutdown(&self) -> bool {
        self.occ_shutdown()
    }
    framework::delegate! { to self.occ;
        fn is_initialized(&self) -> bool;
        fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>>;
        fn get_type(&self) -> u32;
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.occ_get_position(out_position);
    }
    fn set_position(&self, position: &[f32; 3]) {
        self.occ_set_position(position);
    }
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        self.occ_get_bounding_box(out_min, out_max);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
        self.occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, removal_flags: i32);
        fn can_remove(&self, remove_arg: i32) -> bool;
    }
    fn post_occupant_message(&self, msg_value: u32, msg_value_two: u32) {
        self.occ.post_occupant_message(self, msg_value, msg_value_two);
    }
    fn get_highlight(&self) -> i32 {
        self.occ.get_highlight()
    }
    /// Pole-specific highlight handling, not the base occupant's version.
    fn set_highlight(&self, highlight: i32, enabled: bool) {
        self.set_highlight_impl(highlight, enabled);
    }
    fn set_visibility(&self, visible: bool, visible_flag: bool) {
        self.occ.set_visibility(self, visible, visible_flag);
    }
    framework::delegate! { to self.occ;
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>);
    }
    framework::delegate! { to self.occ, hooks self;
        fn is_occupant_group(&self, group: u32) -> bool;
        fn add_occupant_group(&self, group: u32);
        fn get_occupant_groups(&self, out_groups: &mut std::collections::BTreeSet<u32>) -> bool;
    }
    framework::delegate! { to self.occ;
        fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, bounding_box: &[u8; 4]);
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag: u32) {
        self.occ.set_flag(self, flag);
    }
    fn set_all_flags(&self, all_flags: u32) {
        self.occ.set_all_flags(all_flags);
    }
    fn clear_flag(&self, flag: u32) {
        self.occ.clear_flag(self, flag);
    }
    fn is_flag_set(&self, flag_set: u32) -> bool {
        self.occ.is_flag_set(flag_set)
    }
    fn get_flags(&self) -> u32 {
        self.occ.get_flags()
    }
    fn creation_serial(&self) -> u64 {
        self.occ.creation_serial()
    }
}

impl ModelInstanceInterface for PowerPoleOccupant {
    /// A pole has no geometry of its own: it answers with its model's meshes and materials.
    fn as_mesh_and_material(&self) -> Option<std::rc::Rc<dyn av_iface::MeshAndMaterialInterface>> {
        self.model.borrow().clone().and_then(|m| m.as_mesh_and_material())
    }
    /// Returns this object itself as the owner, without incrementing the reference count.
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        Some(av_iface::occupant_handle(self.me_rc()))
    }
    framework::delegate! { to self.model_basic;
        fn set_owner(&self, new_owner: Option<&Rc<dyn Object>>);
        fn get_custom_data(&self) -> *mut std::ffi::c_void;
        fn set_custom_data(&self, data_ptr: *mut std::ffi::c_void);
    }
    /// Forwards to the model's bounds. Does nothing when there is no model.
    fn get_bounds(&self, out_bounds: &mut BoundingBox) {
        let m = self.model.borrow().clone();
        if let Some(m) = m {
            m.get_bounds(out_bounds);
        }
    }
    /// Fills the box's min and max from the model's world bounding box.
    fn get_world_bounds(&self, out_bounding_box: &mut BoundingBox) {
        let (mut a, mut b) = ([0f32; 3], [0f32; 3]);
        OccupantInterface::get_bounding_box(self, &mut a, &mut b);
        out_bounding_box.min = Vector3 { x: a[0], y: a[1], z: a[2] };
        out_bounding_box.max = Vector3 { x: b[0], y: b[1], z: b[2] };
    }
    /// Copies the stored transform into the output.
    fn get_transform(&self, out_transform: &mut Transform) {
        out_transform.assign(&self.transform_ref());
    }
    /// Copies the given transform into the stored transform.
    fn set_transform(&self, new_transform: &Transform) {
        self.transform_mut().assign(new_transform);
    }
    /// Reads the pick ray (origin and direction) and the best distance from the pick context.
    fn pick(&self, pick_context: &mut PickContext) -> bool {
        self.pick_ray(&pick_context.origin, &pick_context.dir, &mut pick_context.dist)
    }
    /// Draws through the shared draw routine, using the context's power-pole draw view.
    fn draw(&self, draw_context: &DrawContext, use_flag: bool) -> bool {
        let mut d: &::av_scene3d::draw_context::DrawContext = draw_context;
        self.draw_with(&mut d, use_flag)
    }
    framework::delegate! { to self.model_basic;
        fn get_properties(&self) -> i32;
        fn set_properties(&self, properties: i32);
        fn get_draw_attributes(&self) -> [u32; 5];
    }
    fn set_draw_attributes(&self, out_draw_attributes: &mut DrawAttributeWords) {
        let a = *out_draw_attributes;
        self.model_basic.set_draw_attributes(&a);
    }
    /// The sort value is the power line texture id.
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        *out_sort_value = K_POWER_LINE_TEXTURE;
    }
    fn get_res_model(&self) -> Option<Rc<dyn ResModelInterface>> {
        self.model_basic.get_res_model()
    }
}

impl framework::message2::MessageTarget2Interface for PowerPoleOccupant {
    /// Message `0x99ef1142` inserts the occupant. The occupant is the address in the message's void value, or the occupant the sender attached as an unknown pointer. Always returns true.
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::OccupantInserted(m) => {
                let me = std::ptr::from_ref::<Self>(self).cast::<()>() as u64;
                let unk = framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
                    .map(|o| Rc::as_ptr(&o).cast::<()>() as u64);
                self.do_occupant_inserted(m.occupant_ptr == me || unk == Some(me));
            }
            _ => {}
        });
        true
    }
}

/// The interface ID this type answers queries with, and the ID used to read poles in connections. Both mean the concrete class.
pub const IID_POWER_POLE_OCCUPANT_CLASS: u32 = 0x09c0_5c6a;

/// The concrete face of PowerPoleOccupant (pattern C): its class IID, which its
/// interface answers with `this` (the power line tool's `static_cast` reads the class).
impl framework::object::InterfaceId for PowerPoleOccupant {
    const IID: u32 = IID_POWER_POLE_OCCUPANT_CLASS;
}
framework::role_slot!(PowerPoleOccupant);
/// MeshAndMaterialInterface (648447048): the interface lookup hands it to the model.
pub const IID_IS3D_MESH_AND_MATERIAL: u32 = 0x26a6_8448;
/// Texture ids used for drawing the pole: foundation top, foundation wall, power line and power line buoy.
pub const K_FOUNDATION_TOP_TEXTURE: u32 = 0x0912_220e;
pub const K_FOUNDATION_WALL_TEXTURE: u32 = 0x0808_0004;
pub const K_POWER_LINE_TEXTURE: u32 = 0xaa9d_a78e;
pub const K_POWER_LINE_BUOY_TEXTURE: u32 = 0xc9af_0fcd;
/// Pointer table that `InitConnectionPoints` indexes to select a set of connection points.
const CONNECTION_POINT_TABLES: [&[[f32; 3]; 16]; 4] = [
    &CARDINAL_CONNECTION_POINTS,
    &CARDINAL_CONNECTION_POINTS,
    &DIAGONAL_CONNECTION_POINTS,
    &DIAGONAL_CONNECTION_POINTS,
];
/// The exemplar of the power line constants `StaticInit` and `InitPowerLineControlVariables` read
/// (type 0x6534284a, group 0xe7e2c2db, instance 0xc911e35b).
const CONTROL_EXEMPLAR_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xc911_e35b };

/// The `DrawContext` members Draw and `DrawPowerlines` use. Each method is the `DrawContext`
/// function or field in its doc.
pub trait PowerPoleDrawContext {
    /// The zoom.
    fn zoom(&self) -> i32;
    /// The rotation.
    fn rotation(&self) -> i32;
    /// The highlight colour table, entry `i`.
    fn highlight_color(&self, i: usize) -> [f32; 3];
    /// The context itself, for the model's Draw(DrawContext*, false).
    fn draw_context(&mut self) -> &DrawContext;
    /// Sets the render state from the packed render state.
    fn set_render_state(&mut self, rs: &::av_scene3d::packed_render_state::PackedRenderStateBits);
    /// Resets the model-view transform.
    fn reset_model_view_transform(&mut self);
    /// `DrawContext::SetShade(Vector3` const&).
    fn set_shade(&mut self, c: &[f32; 3]);
    /// Resets the shade.
    fn reset_shade(&mut self);
    /// Sets minification and magnification texture filtering for the given texture stage.
    fn set_tex_filtering(&mut self, min: u32, mag: u32, stage: i32);
    /// Sets the S and T wrap modes for the given texture stage.
    fn set_tex_wrap_modes(&mut self, s: u32, t: u32, stage: i32);
    /// Binds the texture to the given texture stage.
    fn set_texture(&mut self, tex: u32, stage: i32);
    /// Draws primitives of the given type from vertices in the position, 4-byte colour and 2D texture coordinate layout (format 10).
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[NetworkVertex]);
    /// The same `DrawPrims` with `V3F_T2F` vertices (format 2: x, y, z, u, v).
    fn draw_prims_v3f_t2f(&mut self, prim: u32, format: u32, count: u32, verts: &[[f32; 5]]);
}

/// Draws `count` vertices from `verts` with the draw context. The slice length is checked against `count`, so the one `unsafe` call below is sound for every caller.
fn draw_vertices<T>(ctx: &::av_scene3d::draw_context::DrawContext, prim: u32, format: u32, count: u32, verts: &[T]) {
    assert!(verts.len() >= count as usize);
    // SAFETY: `verts` holds at least `count` vertices laid out as `format` describes (the callers pass
    // `NetworkVertex` and `[f32; 5]` slices), and it outlives the call.
    unsafe {
        ctx.draw_prims_buffer(prim, format, count, verts.as_ptr().cast::<u8>());
    }
}

impl PowerPoleDrawContext for ::av_scene3d::draw_context::DrawContext {
    fn zoom(&self) -> i32 {
        self.view_params.get()[4].cast_signed()
    }
    fn rotation(&self) -> i32 {
        self.view_params.get()[5].cast_signed()
    }
    /// A list of vectors, entry `i`: x, y, z.
    fn highlight_color(&self, i: usize) -> [f32; 3] {
        let c = self.highlight_colors.borrow()[i];
        [c[0], c[1], c[2]]
    }
    fn draw_context(&mut self) -> &DrawContext {
        self
    }
    /// Sets the render state from the packed render state.
    fn set_render_state(&mut self, rs: &::av_scene3d::packed_render_state::PackedRenderStateBits) {
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, rs);
    }
    /// Resets the model-view transform.
    fn reset_model_view_transform(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    /// Sets the shade colour from the given vector.
    fn set_shade(&mut self, c: &[f32; 3]) {
        ::av_scene3d::draw_context::DrawContext::set_shade(self, &Vector3 { x: c[0], y: c[1], z: c[2] });
    }
    /// Resets the shade.
    fn reset_shade(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_shade(self);
    }
    /// Sets the minification and magnification filtering modes for the given texture stage.
    fn set_tex_filtering(&mut self, min: u32, mag: u32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_filtering(self, min.cast_signed(), mag.cast_signed(), stage);
    }
    /// Sets the S and T texture wrap modes for the given texture stage.
    fn set_tex_wrap_modes(&mut self, s: u32, t: u32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_wrap_modes(self, s.cast_signed(), t.cast_signed(), stage);
    }
    /// Binds a texture to the given texture stage.
    fn set_texture(&mut self, tex: u32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, tex.cast_signed(), stage);
    }
    /// Draws `count` primitives of the given type and vertex format from the supplied vertices.
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[NetworkVertex]) {
        draw_vertices(self, prim, format, count, verts);
    }
    /// Same as `draw_prims`, for vertices laid out as position plus texture coordinates (`V3F_T2F`).
    fn draw_prims_v3f_t2f(&mut self, prim: u32, format: u32, count: u32, verts: &[[f32; 5]]) {
        draw_vertices(self, prim, format, count, verts);
    }
}

/// A shared `&DrawContext` (what `ModelInstanceInterface::Draw` receives): the same calls (the
/// context's methods take `&self`).
impl PowerPoleDrawContext for &::av_scene3d::draw_context::DrawContext {
    fn zoom(&self) -> i32 {
        self.view_params.get()[4].cast_signed()
    }
    fn rotation(&self) -> i32 {
        self.view_params.get()[5].cast_signed()
    }
    /// A list of vectors, entry `i`: x, y, z.
    fn highlight_color(&self, i: usize) -> [f32; 3] {
        let c = self.highlight_colors.borrow()[i];
        [c[0], c[1], c[2]]
    }
    fn draw_context(&mut self) -> &DrawContext {
        self
    }
    /// Applies the given packed render state.
    fn set_render_state(&mut self, rs: &::av_scene3d::packed_render_state::PackedRenderStateBits) {
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, rs);
    }
    /// Resets the model-view transform.
    fn reset_model_view_transform(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    /// Sets the shade colour from an RGB vector.
    fn set_shade(&mut self, c: &[f32; 3]) {
        ::av_scene3d::draw_context::DrawContext::set_shade(self, &Vector3 { x: c[0], y: c[1], z: c[2] });
    }
    /// Resets the shade colour to its default.
    fn reset_shade(&mut self) {
        ::av_scene3d::draw_context::DrawContext::reset_shade(self);
    }
    /// Sets the minification and magnification filtering modes for the given texture stage.
    fn set_tex_filtering(&mut self, min: u32, mag: u32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_filtering(self, min.cast_signed(), mag.cast_signed(), stage);
    }
    /// Sets the S and T texture wrap modes for the given texture stage.
    fn set_tex_wrap_modes(&mut self, s: u32, t: u32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_wrap_modes(self, s.cast_signed(), t.cast_signed(), stage);
    }
    /// Binds a texture to the given texture stage.
    fn set_texture(&mut self, tex: u32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, tex.cast_signed(), stage);
    }
    /// Draws `count` primitives of the given type and vertex format from the supplied vertices.
    fn draw_prims(&mut self, prim: u32, format: u32, count: u32, verts: &[NetworkVertex]) {
        draw_vertices(self, prim, format, count, verts);
    }
    /// Same as `draw_prims`, for vertices laid out as position plus texture coordinates (`V3F_T2F`).
    fn draw_prims_v3f_t2f(&mut self, prim: u32, format: u32, count: u32, verts: &[[f32; 5]]) {
        draw_vertices(self, prim, format, count, verts);
    }
}

/// `(int)**binding` of `sTexResIdToInfoMap.find(id)`: a missing node or binding is a crash in the
/// original.
fn texture_of(id: u32) -> u32 {
    let b = TEX_RES_ID_TO_INFO_MAP
        .with(|m| m.borrow().get(&id).cloned().flatten())
        .expect("sTexResIdToInfoMap binding (null: the original crashes)");
    b.texture(0)
}

/// `SL::spMS2`.
fn sl_ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_u32;

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as prop_i64;
use framework::cast::*;

/// Gets the control exemplar from the resource manager and views it as a property holder.
/// The original game does no null check here: a missing resource manager crashes it.
fn control_exemplar() -> Option<(Rc<dyn ResExemplarInterface>, Rc<dyn PropertyHolderInterface>)> {
    let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (null: the original crashes)");
    let res = rm.get_resource(&CONTROL_EXEMPLAR_KEY, IID_ISC_RES_EXEMPLAR)?;
    let ex = res.role::<dyn ResExemplarInterface>()?;
    let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (null: the original crashes)");
    Some((ex, h))
}

/// Initialises the power-line control variables to defaults of 16, 10, 10, 0.15, 8 and 5.
/// Each default is overridden by the matching property of the control exemplar when that property is present.
pub fn init_power_line_control_variables() {
    MAX_HORIZONTAL_CONTROL_POINT_DISTANCE.with(|c| c.set(16.0));
    HORIZONTAL_CONTROL_POINT_PERCENT.with(|c| c.set(10.0));
    MAX_VERTICAL_CONTROL_POINT_DISTANCE.with(|c| c.set(10.0));
    VERTICAL_CONTROL_POINT_PERCENT.with(|c| c.set(f32::from_bits(1041865114)));
    CURVE_DISTANCE_BETWEEN_POINTS.with(|c| c.set(8.0));
    THREAD_STATE.with(|tls| tls.s_min_num_bezier_points.set(5));
    let Some((ex, h)) = control_exemplar() else { return };
    let floats: [(u32, &'static std::thread::LocalKey<Cell<f32>>); 5] = [
        (0xe9a1_8d3f, &MAX_HORIZONTAL_CONTROL_POINT_DISTANCE),
        (0x49a1_e8c4, &HORIZONTAL_CONTROL_POINT_PERCENT),
        (0x89a1_8fc4, &MAX_VERTICAL_CONTROL_POINT_DISTANCE),
        (0xe9a1_e8d4, &VERTICAL_CONTROL_POINT_PERCENT),
        (0x49a1_95c0, &CURVE_DISTANCE_BETWEEN_POINTS),
    ];
    for (id, key) in floats {
        let mut v = key.with(std::cell::Cell::get);
        prop_f32(&*h, id, &mut v);
        key.with(|c| c.set(v));
    }
    let mut n = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.s_min_num_bezier_points));
    prop_u32(&*h, 0x89a1_e8fb, &mut n);
    THREAD_STATE.with(|tls| tls.s_min_num_bezier_points.set(n));
    framework::refcount::release(ex.as_ref()); // Releases the reference taken on the exemplar.
}

/// The shutdown callback that `static_init` registers with the game services.
/// It calls `static_shutdown`.
fn static_shutdown_cb(_data: *mut std::ffi::c_void) -> bool {
    static_shutdown()
}

/// Runs once, guarded by an initialised flag. Takes a reference to the global resource manager and registers the shutdown callback.
/// Keeps the texture-binding factory service, initialises the power-line control variables, and creates the four texture ids in the texture info map in order, with default entries.
/// Sets five width factors to 0.3 and packs the render state once.
/// Then reads the control exemplar's width factors and demolition cost. Returns true.
/// The factory is taken from `SL::spTextureBindingFactory`, the same service used in `network_occupant.rs`.
pub fn static_init() -> bool {
    if INITED.with(std::cell::Cell::get) {
        return true;
    }
    INITED.with(|c| c.set(true));
    RES_MAN.with(|r| *r.borrow_mut() = ctx().try_rm());
    ctx().sc4().register_shutdown_callback_function(Some(static_shutdown_cb), std::ptr::null_mut());
    let f = ctx().texture_binding_factory();
    TEXTURE_BINDING_FACTORY.with(|s| *s.borrow_mut() = Some(f));
    init_power_line_control_variables();
    TEX_RES_ID_TO_INFO_MAP.with(|m| {
        let mut m = m.borrow_mut();
        for id in [K_POWER_LINE_TEXTURE, K_POWER_LINE_BUOY_TEXTURE, K_FOUNDATION_TOP_TEXTURE, K_FOUNDATION_WALL_TEXTURE]
        {
            if let Some(v) = m.get_mut(&id) {
                *v = None;
            } else {
                m.insert(id, None);
            }
        }
    });
    POWER_LINE_WIDTH_FACTORS.with(|f| {
        let mut f = f.borrow_mut();
        f.resize(5, 0.0);
        for v in f.iter_mut().take(5) {
            *v = f32::from_bits(1050253722);
        }
    });
    if !THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.sb_render_state_object_inited)) {
        POWER_POLE_PACKED_RENDER_STATE.with(|s| {
            let [state, mask] = s.get();
            let mut p = ::av_scene3d::packed_render_state::PackedRenderStateBits { state, mask };
            p.pack_render_state(true, true, true, true, false, 1, false, 3, 4, 5, 4, 0.1, 1, -1);
            s.set([p.state, p.mask]);
        });
        THREAD_STATE.with(|tls| tls.sb_render_state_object_inited.set(true));
    }
    if let Some((ex, h)) = control_exemplar() {
        POWER_LINE_WIDTH_FACTORS.with(|f| prop_value_vec_f32(&*h, 0xe9ac_43e7, &mut f.borrow_mut()));
        let mut cost = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.sn_cost_of_demolition)).cast_signed();
        prop_i64(&*h, 0x0a2e_ced8, &mut cost);
        THREAD_STATE.with(|tls| tls.sn_cost_of_demolition.set(cost.cast_unsigned()));
        framework::refcount::release(ex.as_ref()); // Releases the reference taken on the exemplar.
    }
    true
}

/// Runs once after initialisation: releases each cached texture binding in map order, clears the map, and releases the factory and resource manager. Returns true.
pub fn static_shutdown() -> bool {
    if !INITED.with(std::cell::Cell::get) {
        return true;
    }
    INITED.with(|c| c.set(false));
    let vals: Vec<Option<Rc<TextureBindingRef>>> = TEX_RES_ID_TO_INFO_MAP.with(|m| {
        let mut m = m.borrow_mut();
        let v = m.iter().map(|(_, b)| b.clone()).collect();
        m.clear();
        v
    });
    drop(vals);
    TEXTURE_BINDING_FACTORY.with(|f| f.borrow_mut().take());
    RES_MAN.with(|f| f.borrow_mut().take());
    true
}

/// Writes the vertex count as a u32, then for each vertex writes x, y, z, u and v as f32 and the four colour bytes as u8.
pub fn write_to_stream(s: &dyn OStream, v: &[NetworkVertex]) {
    let n = v.len().trunc::<u32>();
    s.set_uint32(n);
    for x in v.iter().take(n as usize) {
        s.set_float32(x.pos[0]);
        s.set_float32(x.pos[1]);
        s.set_float32(x.pos[2]);
        s.set_float32(x.uv[0]);
        s.set_float32(x.uv[1]);
        for c in x.color {
            s.set_uint8(c);
        }
    }
}

/// Reads the vertex count as a u32 and resizes the vector to match.
/// Then reads the fields in the same order that `write_to_stream` writes them.
pub fn read_from_stream(s: &dyn IStream, v: &mut Vec<NetworkVertex>) {
    let mut n = 0u32;
    s.get_uint32(&mut n);
    // The count comes from the save: grow as vertices arrive and stop at the first failed read.
    v.clear();
    for _ in 0..n {
        if s.get_error() {
            break;
        }
        v.push(NetworkVertex { pos: [0.0; 3], color: [0; 4], uv: [0.0; 2] });
        let x = v.last_mut().unwrap();
        s.get_float32(&mut x.pos[0]);
        s.get_float32(&mut x.pos[1]);
        s.get_float32(&mut x.pos[2]);
        s.get_float32(&mut x.uv[0]);
        s.get_float32(&mut x.uv[1]);
        for c in &mut x.color {
            s.get_uint8(c);
        }
    }
}

fn write_points(s: &dyn OStream, curves: &[Vec<[f32; 3]>]) {
    s.set_uint32(curves.len().trunc::<u32>());
    for c in curves {
        s.set_uint32(c.len().trunc::<u32>());
        for p in c {
            ::av_lib::load_save_help::write_s3d_vector3(s, &Vector3 { x: p[0], y: p[1], z: p[2] });
        }
    }
}

/// Reads a list of curves. Returns `None` for a count beyond any real save or a stream error.
fn read_points(s: &dyn IStream) -> Option<Vec<Vec<[f32; 3]>>> {
    let max = ::av_lib::load_save_help::MAX_VECTOR_COUNT;
    let mut n = 0u32;
    s.get_uint32(&mut n);
    if n > max {
        return None;
    }
    let mut out = Vec::with_capacity((n as usize).min(4096));
    for _ in 0..n {
        let mut m = 0u32;
        s.get_uint32(&mut m);
        if m > max || s.get_error() {
            return None;
        }
        let mut c = Vec::with_capacity((m as usize).min(4096));
        for _ in 0..m {
            let mut v = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            ::av_lib::load_save_help::read_s3d_vector3(s, &mut v);
            if s.get_error() {
                return None;
            }
            c.push([v.x, v.y, v.z]);
        }
        out.push(c);
    }
    Some(out)
}

#[cfg(test)]
mod tests_line_and_curves;

/// Moves the position and the cell. The poles it links are separate occupants with their own shift.
impl av_iface::world_translate::WorldTranslate for PowerLineOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        let p = self.st.borrow().position;
        self.st.borrow_mut().position = [p[0] + dx, p[1], p[2] + dz];
        {
            let mut st = self.st.borrow_mut();
            st.cell_x = st.cell_x.wrapping_add(dx_cells);
        }
        {
            let mut st = self.st.borrow_mut();
            st.cell_z = st.cell_z.wrapping_add(dz_cells);
        }
        self.occ.translate_world(dx_cells, dz_cells);
    }
}

/// Moves the position, the cell, the transform, the connection cells with their wire curves, and the floor and wall
/// vertices. The cached cell box is marked dirty so it is derived again from the new cells. The linked poles and lines
/// are separate occupants with their own shift.
impl av_iface::world_translate::WorldTranslate for PowerPoleOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        let p = self.st.borrow().position;
        self.st.borrow_mut().position = [p[0] + dx, p[1], p[2] + dz];
        crate::network_occupant::shift_transform_xz(&mut self.transform_mut(), dx, dz);
        {
            let mut st = self.st.borrow_mut();
            st.cell_x = st.cell_x.wrapping_add_signed(dx_cells);
        }
        {
            let mut st = self.st.borrow_mut();
            st.cell_z = st.cell_z.wrapping_add_signed(dz_cells);
        }
        for c in self.connections.borrow_mut().iter_mut() {
            c.cell[0] = c.cell[0].wrapping_add(dx_cells);
            c.cell[1] = c.cell[1].wrapping_add(dz_cells);
            for curve in c.wires.iter_mut().chain(c.water_wires.iter_mut()) {
                for pt in curve {
                    pt[0] += dx;
                    pt[2] += dz;
                }
            }
        }
        for v in self.floor_mut().iter_mut() {
            v.pos[0] += dx;
            v.pos[2] += dz;
        }
        for w in self.walls_mut().iter_mut() {
            for v in w {
                v.pos[0] += dx;
                v.pos[2] += dz;
            }
        }
        self.st.borrow_mut().dirty = true;
        self.occ.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn line_shifts_position_and_cell() {
        let l = PowerLineOccupant::new();
        l.st.borrow_mut().position = [40.0, 6.0, 56.0];
        l.st.borrow_mut().cell_x = 2;
        l.st.borrow_mut().cell_z = 3;
        l.occ.set_occupant_manager_b_box(&[1, 1, 1, 1]);
        l.translate_world(256, 256);
        assert_eq!(l.st.borrow().position, [4136.0, 6.0, 4152.0]);
        assert_eq!((l.st.borrow().cell_x, l.st.borrow().cell_z), (258, 259));
        let mut b = [0u8; 4];
        assert!(!l.occ.get_occupant_manager_b_box(&mut b));
    }

    #[test]
    fn pole_shifts_everything_in_world_space() {
        let p = PowerPoleOccupant::new();
        p.st.borrow_mut().position = [40.0, 6.0, 56.0];
        p.transform_mut().trans_scale = [40.0, 6.0, 56.0, 1.0];
        p.st.borrow_mut().cell_x = 2;
        p.st.borrow_mut().cell_z = 3;
        p.st.borrow_mut().dirty = false;
        p.connections.borrow_mut().push(TConnection {
            pole: None,
            lines: Vec::new(),
            lines_inserted: false,
            owner: true,
            cell: [5, 6],
            wires: vec![vec![[48.0, 9.0, 64.0], [80.0, 9.5, 96.0]]],
            water_wires: vec![vec![[16.0, 1.0, 32.0]]],
        });
        let nv = NetworkVertex { pos: [40.0, 6.0, 56.0], ..Default::default() };
        p.floor_mut().push(nv);
        p.walls_mut()[1].push(nv);

        p.translate_world(256, 256);

        assert_eq!(p.st.borrow().position, [4136.0, 6.0, 4152.0]);
        assert_eq!(p.transform_ref().trans_scale, [4136.0, 6.0, 4152.0, 1.0]);
        assert_eq!((p.st.borrow().cell_x, p.st.borrow().cell_z), (258, 259));
        assert!(p.st.borrow().dirty);
        let cs = p.connections.borrow();
        assert_eq!(cs[0].cell, [261, 262]);
        assert_eq!(cs[0].wires[0], vec![[4144.0, 9.0, 4160.0], [4176.0, 9.5, 4192.0]]);
        assert_eq!(cs[0].water_wires[0], vec![[4112.0, 1.0, 4128.0]]);
        assert_eq!(p.floor_ref()[0].pos, [4136.0, 6.0, 4152.0]);
        assert_eq!(p.walls_ref()[1][0].pos, [4136.0, 6.0, 4152.0]);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;
    use av_testkit::RamSegment;

    fn assert_send_sync<T: Send + Sync>() {}

    /// Runs a typed reader over the record `(1, 2, 3)` of the segment and returns its result.
    struct ReadProbe<R> {
        read: Box<dyn Fn(&dyn IStream) -> R>,
        out: RefCell<Option<R>>,
    }
    impl<R: 'static> Object for ReadProbe<R> {}
    impl<R: 'static> Serializable for ReadProbe<R> {
        fn write(&self, _s: &dyn OStream) -> bool {
            false
        }
        fn read(&self, s: &dyn IStream) -> bool {
            *self.out.borrow_mut() = Some((self.read)(s));
            true
        }
        fn get_gzclsid(&self) -> u32 {
            0
        }
    }

    fn probe_line(seg: &RamSegment, bytes: Vec<u8>) -> Result<(), LoadError> {
        seg.set_record(1, 2, 3, bytes);
        let l = PowerLineOccupant::new();
        let p = ReadProbe { read: Box::new(move |s| l.read_checked(s)), out: RefCell::new(None) };
        seg.read(&p, 1, 2, 3);
        p.out.take().expect("probe ran")
    }

    fn probe_pole(seg: &RamSegment, bytes: Vec<u8>) -> Result<bool, LoadError> {
        seg.set_record(1, 2, 3, bytes);
        INITED.with(|c| c.set(true));
        let l = PowerPoleOccupant::new();
        let p = ReadProbe { read: Box::new(move |s| l.read_checked(s)), out: RefCell::new(None) };
        seg.read(&p, 1, 2, 3);
        p.out.take().expect("probe ran")
    }

    fn ready_pole() -> Rc<PowerPoleOccupant> {
        INITED.with(|c| c.set(true));
        let p = PowerPoleOccupant::new();
        p.st.borrow_mut().connection_points = Some(CONNECTION_POINT_TABLES[0]);
        // Loading re-derives the connection points from the default exemplar's key, so give it one.
        // The key is non-zero and the resource lookup resolves it back, so a load restores the exemplar.
        let ex: Rc<dyn ResExemplarInterface> = ::av_lib::sc_res_exemplar::ResExemplar::new();
        ex.set_key(&PersistResourceKey { type_id: 0x6534_284a, group_id: 0x1234, instance_id: 0x100 });
        let shared = ex.clone();
        ::av_lib::property::set_sp_rm_get_exemplar(Some(Rc::new(move |_key, _iid| Some(shared.clone()))));
        let holder = p.occ.as_property_holder().expect("property holder");
        holder.as_exemplar_property_holder().expect("exemplar holder").set_default_exemplar(Some(&ex));
        p
    }

    #[test]
    fn occupant_states_are_send_sync() {
        assert_send_sync::<PowerLineOccupantState>();
        assert_send_sync::<PowerPoleOccupantState>();
    }

    /// The constructors' values: line all zero; pole identity transform, rotation and zoom -1, dirty.
    #[test]
    fn fresh_states_match_the_constructors() {
        assert_eq!(*PowerLineOccupant::new().st.borrow(), PowerLineOccupantState::default());
        let p = PowerPoleOccupant::new();
        let st = p.st.borrow();
        assert_eq!((st.rotation, st.zoom, st.dirty), (-1, -1, true));
        assert_eq!(st.transform, identity_transform());
        assert!(st.floor.is_empty() && st.walls.iter().all(Vec::is_empty));
    }

    /// A line record of any other version is `UnsupportedVersion`, an empty one too.
    #[test]
    fn line_read_checked_reports_versions() {
        let seg = RamSegment::new();
        assert_eq!(
            probe_line(&seg, 3u16.to_le_bytes().to_vec()),
            Err(LoadError::UnsupportedVersion { expected: 2, got: 3 })
        );
        assert_eq!(probe_line(&seg, Vec::new()), Err(LoadError::UnsupportedVersion { expected: 2, got: 0 }));
    }

    /// A line record cut short never panics: it is an error, and the plain read is false.
    #[test]
    fn line_truncated_record_is_an_error() {
        let seg = RamSegment::new();
        let l = PowerLineOccupant::new();
        OccupantInterface::set_position(&*l, &[1.0, 2.0, 3.0]);
        assert!(seg.write(&*l, 1, 2, 3));
        let full = seg.record(1, 2, 3).unwrap();
        for cut in [2, full.len() / 2, full.len() - 1] {
            seg.set_record(1, 2, 3, full[..cut].to_vec());
            assert!(!seg.read(&*PowerLineOccupant::new(), 1, 2, 3), "cut {cut}");
        }
    }

    /// Save, load, save gives the same bytes, and every field survives into the state.
    #[test]
    fn line_save_load_save_is_byte_identical() {
        let seg = RamSegment::new();
        let l = PowerLineOccupant::new();
        OccupantInterface::set_position(&*l, &[100.5, 7.25, 250.0]);
        l.st.borrow_mut().connected_flag = true;
        assert!(seg.write(&*l, 1, 2, 3));
        let first = seg.record(1, 2, 3).unwrap();
        let b = PowerLineOccupant::new();
        assert!(seg.read(&*b, 1, 2, 3));
        assert_eq!(b.st.borrow().position, [100.5, 7.25, 250.0]);
        assert_eq!(*b.st.borrow(), *l.st.borrow());
        assert!(seg.write(&*b, 4, 5, 6));
        assert_eq!(seg.record(4, 5, 6).unwrap(), first);
    }

    #[test]
    fn pole_read_checked_reports_versions() {
        let seg = RamSegment::new();
        assert_eq!(
            probe_pole(&seg, 3u16.to_le_bytes().to_vec()),
            Err(LoadError::UnsupportedVersion { expected: 5, got: 3 })
        );
    }

    /// A connection count past the vector limit is `CountExceedsLimit`.
    #[test]
    fn pole_corrupt_count_is_count_exceeds_limit() {
        let seg = RamSegment::new();
        let p = ready_pole();
        p.st.borrow_mut().position = [1.25, 2.5, 3.75];
        assert!(seg.write(&*p, 1, 2, 3));
        let mut rec = seg.record(1, 2, 3).unwrap();
        let mut needle = Vec::new();
        for f in [1.25f32, 2.5, 3.75] {
            needle.extend_from_slice(&f.to_le_bytes());
        }
        let at = rec.windows(12).position(|w| w == needle.as_slice()).expect("position in record") + 12;
        rec[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        let got = probe_pole(&seg, rec);
        assert!(matches!(got, Err(LoadError::CountExceedsLimit { count: u32::MAX, .. })), "{got:?}");
    }

    /// A pole record cut short never panics and the plain read is false.
    #[test]
    fn pole_truncated_record_is_an_error() {
        let seg = RamSegment::new();
        let p = ready_pole();
        assert!(seg.write(&*p, 1, 2, 3));
        let full = seg.record(1, 2, 3).unwrap();
        for cut in [2, full.len() / 2, full.len() - 1] {
            seg.set_record(1, 2, 3, full[..cut].to_vec());
            assert!(!seg.read(&*ready_pole(), 1, 2, 3), "cut {cut}");
        }
    }

    /// Save, load, save gives the same bytes for a pole with a floor, walls and flags set.
    #[test]
    fn pole_save_load_save_is_byte_identical() {
        let seg = RamSegment::new();
        let p = ready_pole();
        let nv = NetworkVertex { pos: [1.0, 2.0, 3.0], color: [1, 2, 3, 4], uv: [0.5, 0.25] };
        {
            let mut st = p.st.borrow_mut();
            st.position = [4.5, 5.5, 6.5];
            st.rotation = 2;
            st.zoom = 3;
            st.cell_x = 7;
            st.cell_z = 9;
            st.wall_base = 1.5;
            st.byte_18c = 1;
            st.distressed = true;
            st.night_model_flag_100 = 8;
            st.floor = vec![nv; 4];
            st.walls = [vec![nv; 4], vec![nv; 4]];
        }
        assert!(seg.write(&*p, 1, 2, 3));
        let first = seg.record(1, 2, 3).unwrap();
        let b = ready_pole();
        assert!(seg.read(&*b, 1, 2, 3));
        {
            let (a, c) = (p.st.borrow(), b.st.borrow());
            assert_eq!(a.position, c.position);
            assert_eq!((a.rotation, a.zoom, a.cell_x, a.cell_z), (c.rotation, c.zoom, c.cell_x, c.cell_z));
            assert_eq!((a.wall_base, a.byte_18c, a.distressed), (c.wall_base, c.byte_18c, c.distressed));
            assert_eq!(a.night_model_flag_100, c.night_model_flag_100);
            assert_eq!((&a.floor, &a.walls), (&c.floor, &c.walls));
        }
        assert!(seg.write(&*b, 4, 5, 6));
        assert_eq!(seg.record(4, 5, 6).unwrap(), first);
    }
}
