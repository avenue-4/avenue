//! BuildingPropFilter: port of the original game module (sheet R3-O0-07).

use av_iface::msg::{self, MessageId};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::rc::{Rc, Weak};

use ::av_lib::occupant_filter::OccupantFilter;
use av_iface::*;

/// Boolean property tested by the building property filter when deciding whether an occupant is included.
pub const PROP_BUILDING_FILTER_BOOL: u32 = 0x6a95e503;

/// Building property filter, 24 bytes. Its destructor does nothing, so no `Drop` is implemented.
pub struct BuildingPropFilter {
    /// Holds the `OccupantFilter` part of this filter.
    pub base: OccupantFilter,
}

impl BuildingPropFilter {
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new() })
    }
}

::av_lib::occupant_filter_com!(BuildingPropFilter, unknown);

impl OccupantFilterInterface for BuildingPropFilter {
    /// Returns the occupant's boolean property 0x6a95e503 from its property holder, or false if the occupant or the property is absent.
    /// The lookup goes through the property holder's `GetProperty`, then `GetPropertyValue` and `GetValBool`.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let a2 = occupant.expect("cISC4Occupant*");
        let mut l17 = false;
        let holder = a2.as_property_holder().expect("cISCPropertyHolder*");
        if let Some(prop) = holder.get_property(PROP_BUILDING_FILTER_BOOL) {
            prop.get_property_value().get_val_bool(&mut l17);
        }
        l17
    }
    framework::delegate! { to self.base;
        /// The base's IsOccupantTypeIncluded (true).
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        /// The base's IsPropertyHolderIncluded (true).
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

use std::cell::{Cell, RefCell};

use crate::automata::{AutomataStatePlayerDrive, Automaton, AutomatonClass, tween_value};

/// CLSID (and own IID in the interface lookup) of Aircraft.
pub const CLSID_AIRCRAFT: u32 = 0xc96e_75dc;

/// Applies the x86 SSE NaN rules to the result `r` of an operation on `a` (destination) and `b`
/// (source). A NaN `a` wins, then a NaN `b`, each keeping its payload with the quiet bit set; a
/// NaN made from two numbers is the default NaN (0xffc00000). The NaN is built from the operand
/// bits because Rust leaves the payload of an arithmetic NaN unspecified.
fn x86_nan(r: f32, a: f32, b: f32) -> f32 {
    const QUIET_BIT: u32 = 0x0040_0000;
    if a.is_nan() {
        f32::from_bits(a.to_bits() | QUIET_BIT)
    } else if b.is_nan() {
        f32::from_bits(b.to_bits() | QUIET_BIT)
    } else if r.is_nan() {
        f32::from_bits(0xffc0_0000)
    } else {
        r
    }
}
fn mulss(a: f32, b: f32) -> f32 {
    x86_nan(a * b, a, b)
}
fn addss(a: f32, b: f32) -> f32 {
    x86_nan(a + b, a, b)
}
fn subss(a: f32, b: f32) -> f32 {
    x86_nan(a - b, a, b)
}
fn divss(a: f32, b: f32) -> f32 {
    x86_nan(a / b, a, b)
}
fn sqrtss(a: f32) -> f32 {
    x86_nan(a.sqrt(), a, 0.0)
}
/// `minss dst, src`: `dst < src ? dst : src` (a NaN on either side gives src).
fn minss(dst: f32, src: f32) -> f32 {
    if dst < src { dst } else { src }
}

/// Returns (sin, cos) of the angle, computed in double precision and rounded to float.
/// This can differ by one ulp from the platform libm at a few angles, and matches the approach used by other float trig helpers in this port.
fn sincosf(a: f32) -> (f32, f32) {
    let d = f64::from(a);
    (d.sin().to_f32_lossy(), d.cos().to_f32_lossy())
}

thread_local! {
    /// The shared random source: the random generator of the aircraft manager whose Init ran most recently. Init stores it and Shutdown clears it.
    /// Held as a weak reference to the manager's base part, whose `random` field is that generator.
    static RANDOM: RefCell<Option<Weak<AutomataManager>>> = const { RefCell::new(None) };
}

/// Runs `f` with the shared aircraft-manager random generator. If no manager is registered, this panics rather than dereferencing null.
pub fn with_aircraft_manager_random<R>(f: impl FnOnce(&mut framework::random::RandomSuper) -> R) -> R {
    let m = RANDOM.with(|p| p.borrow().as_ref().and_then(std::rc::Weak::upgrade));
    let m = m.expect("cSC4AircraftManager::mpRandom null: the original crashes");
    let mut r = m.random.borrow_mut();
    f(&mut r)
}

/// The heading (float) stored in the current state, which the player-drive tick turns by. The port keeps the stored bits; entering a state zeroes it.
/// A missing state, or a state of another type, panics.
fn player_drive_heading(s: Option<&Rc<RefCell<tAutomataState>>>) -> f32 {
    let s = s.expect("cSC4Aircraft::DoPlayerDriveTick: GetState() null (the original crashes)");
    let st = s.borrow();
    let p = st.as_state::<AutomataStatePlayerDrive>().expect("tAutomataStatePlayerDrive (+0x6c)");
    f32::from_bits(p.value_6c)
}

/// Sets the repeat limit and repeat delay for one player-drive command on the given state.
/// The state being entered is already on the stack when this runs. Unlike the original, which would write past the end of a smaller state block, this only writes into a player-drive state.
fn set_player_drive_command_repeat(s: &Rc<RefCell<tAutomataState>>, cmd: usize, limit: i32, delay: f32) {
    let mut st = s.borrow_mut();
    if let Some(p) = st.as_state_mut::<AutomataStatePlayerDrive>() {
        p.cmds.repeat_limit[cmd] = limit;
        p.cmds.repeat_delay[cmd] = delay;
    }
}

/// Runs the base automaton's initialisation, called directly rather than through the vtable.
fn automaton_init(this: &dyn AutomatonClass) -> bool {
    this.automaton().init(this)
}
/// Writes the base automaton's data, called directly rather than through the vtable.
fn automaton_write(this: &dyn AutomatonClass, os: &dyn OStream) -> bool {
    this.automaton().write(this, os)
}
/// Reads the base automaton's data, called directly rather than through the vtable.
fn automaton_read(this: &dyn AutomatonClass, is: &dyn IStream) -> bool {
    this.automaton().read(this, is)
}
/// Base automaton's handling of entering a state.
fn automaton_handle_enter_state(this: &dyn AutomatonClass, s: &Rc<RefCell<tAutomataState>>) {
    Automaton::handle_enter_state(this, Some(s));
}
/// Runs the base automaton's player-drive tick, called directly rather than through the vtable.
fn automaton_do_player_drive_tick(this: &dyn AutomatonClass, dt: f32) -> bool {
    this.automaton().do_player_drive_tick(this, dt)
}

/// Aircraft: a base automaton plus two extra fields.
/// Destruction does nothing beyond the base automaton's, so no `Drop` is implemented.
pub struct Aircraft {
    /// Holds the `Automaton` part of the aircraft.
    pub automaton: Automaton,
    /// Set to 1.0 (1065353216) by the constructor; nothing in this class reads it.
    pub dispatch_efficiency: Cell<f32>,
    /// Holds the player drive state (16).
    pub in_player_drive_state: Cell<u8>,
}

/// Virtual methods the aircraft adds on top of the automaton's.
pub trait AircraftClass: AutomatonClass {
    fn aircraft(&self) -> &Aircraft;
    /// This aircraft as the `Rc` the interface lookup (CLSID 0xc96e75dc) hands out (the AddRef): the
    /// derived class answers from its `me`, as `WatercraftClass::me_watercraft`.
    fn me_aircraft(&self) -> Option<Rc<dyn AircraftClass>>;
    /// Places the aircraft in the world; the virtual entry point for placement.
    fn place_self(&self) -> bool {
        self.aircraft().place_self(self.as_class())
    }
}

impl Aircraft {
    /// Builds the aircraft around a base automaton with default values: the first extra field starts at 1.0 and the second at 0.
    /// The occupant type is set to 0x480e6151, and bit 0x10 is set in the occupant flags byte.
    pub fn new(automaton: Automaton) -> Self {
        let a = Self {
            automaton,
            dispatch_efficiency: Cell::new(f32::from_bits(0x3f80_0000)),
            in_player_drive_state: Cell::new(0),
        };
        a.automaton.occ.set_type(0x480e_6151);
        let f = a.automaton.occ.get_flags();
        a.automaton.occ.set_all_flags(f | 0x10);
        a
    }

    /// Answers queries for the aircraft's own interface ID (0xc96e75dc, -915507748) by returning this with a reference added, which is what `aircraft_of` requests as an `Rc<dyn AircraftClass>`.
    /// Other IDs are handled by the base automaton's query.
    pub fn query_face(this: &dyn AircraftClass, iid: u32) -> Option<framework::DynObj> {
        if iid == CLSID_AIRCRAFT {
            return this.me_aircraft().map(|o| framework::answer!(dyn AircraftClass, o));
        }
        Automaton::query_face(this.as_class(), iid)
    }

    /// Initialises the aircraft: clears the second extra field, sets automata flag 0x2000 to true, then runs the base automaton's init.
    pub fn init(&self, this: &dyn AutomatonClass) -> bool {
        self.in_player_drive_state.set(0);
        this.set_automata_flag(0x2000, true);
        automaton_init(this)
    }

    /// Shuts the aircraft down by running the base automaton's shutdown.
    pub fn shutdown(&self, this: &dyn AutomatonClass) -> bool {
        self.automaton.shutdown(this)
    }

    /// Returns the class ID 0xc96e75dc (-915507748).
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_AIRCRAFT
    }

    /// Only when self-controlling: picks x and z uniformly at random between 0 and the terrain's cell counts (cell counts, not meters), converted to float.
    /// Sets y to the terrain altitude at that point plus 500.0, sets the position, and returns true.
    pub fn place_self(&self, this: &dyn AutomatonClass) -> bool {
        if !this.get_self_controlling() {
            return false;
        }
        let terrain = ctx().terrain();
        let city = ctx().city();
        let mut l64 = [0f32; 3];
        let cx = city.cell_count_x();
        let x = with_aircraft_manager_random(|r| r.random_double_range_uniform(0.0, f64::from(cx))).to_f32_lossy();
        l64[0] = x;
        let cz = city.cell_count_z();
        let z = with_aircraft_manager_random(|r| r.random_double_range_uniform(0.0, f64::from(cz))).to_f32_lossy();
        l64[2] = z;
        l64[1] = addss(terrain.get_altitude(x, z), 500.0);
        this.set_position(&l64);
        true
    }

    /// Writes version 1 as a 16-bit value, then the base automaton's data.
    pub fn write(&self, this: &dyn AutomatonClass, os: &dyn OStream) -> bool {
        os.set_uint16(1);
        automaton_write(this, os)
    }

    /// Reads a 16-bit version, which must be 1, then the base automaton's data.
    pub fn read(&self, this: &dyn AutomatonClass, is: &dyn IStream) -> bool {
        let mut l34 = 0u16;
        is.get_uint16(&mut l34);
        if l34 != 1 {
            return false;
        }
        automaton_read(this, is)
    }

    /// Tracks whether the player-drive state (16) is being entered or is anywhere in the stack.
    /// While it is, the top state gets command 7's repeat limit 15 and repeat delay 2000.0. Then runs the base automaton's state-entry handling.
    pub fn handle_enter_state(&self, this: &dyn AutomatonClass, state: &Rc<RefCell<tAutomataState>>) {
        let id = state.borrow().base().qword_8.trunc::<u32>();
        let set = if id == 16 {
            self.in_player_drive_state.set(1);
            true
        } else {
            let in_stack = this.find_state(16);
            self.in_player_drive_state.set(u8::from(in_stack.is_some()));
            in_stack.is_some()
        };
        if set && let Some(top_state) = this.get_state() {
            set_player_drive_command_repeat(&top_state, 7, 15, f32::from_bits(0x44fa_0000));
        }
        automaton_handle_enter_state(this, state);
    }

    /// Leaving the player-drive state (16) clears the flag; then runs the base automaton's state-exit handling.
    pub fn handle_exit_state(&self, this: &dyn AutomatonClass, state: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        if let Some(s) = state
            && s.borrow().base().qword_8.trunc::<u32>() == 16
        {
            self.in_player_drive_state.set(0);
        }
        self.automaton.handle_exit_state(this, state)
    }

    /// Runs the base animation tick, then queries whether the aircraft is self-controlling; the result is discarded.
    pub fn do_animation_tick(&self, this: &dyn AutomatonClass, ticks: u32, dt: f32) -> bool {
        let result = self.automaton.do_animation_tick(this, ticks, dt);
        this.get_self_controlling();
        result
    }

    /// Player-drive tick. When the base tick returns true, the orientation is turned by the state's heading and stored back, then the position moves along that direction by the current speed times dt.
    /// Always: the stored speed is set to the length of the position change divided by dt.
    pub fn do_player_drive_tick(&self, this: &dyn AutomatonClass, dt: f32) -> bool {
        let p = self.automaton.position.get();
        let moved = automaton_do_player_drive_tick(this, dt);
        if moved {
            let s = this.get_state();
            let o = self.automaton.orientation.get();
            let (sn, c) = sincosf(player_drive_heading(s.as_ref()));
            let x1 = mulss(c, 0.0);
            let x2 = mulss(sn, 0.0);
            let x6 = subss(c, x2);
            let x7 = subss(x1, x2);
            let x4 = subss(x1, sn);
            let x0 = addss(sn, x1);
            let x1b = addss(x1, x2);
            let x2b = addss(x2, c);
            let x5 = mulss(o.y, 0.0);
            let n0 = addss(mulss(x0, o.z), addss(mulss(x6, o.x), x5));
            let n1 = addss(mulss(x1b, o.z), addss(mulss(x7, o.x), o.y));
            let n2 = addss(mulss(x2b, o.z), addss(mulss(x4, o.x), x5));
            self.automaton.orientation.set(Vector3 { x: n0, y: n1, z: n2 });
            let v = mulss(tween_value(self.automaton.rd(|s| s.speed_tween)), dt);
            let pos = self.automaton.position.get();
            let l80 = [addss(mulss(n0, v), pos.x), addss(mulss(n1, v), pos.y), addss(mulss(v, n2), pos.z)];
            this.move_to(Some(&l80), Some(&[n0, n1, n2]));
        }
        let q = self.automaton.position.get();
        let d0 = subss(q.x, p.x);
        let d1 = subss(q.y, p.y);
        let d2 = subss(q.z, p.z);
        let sum = addss(mulss(d2, d2), addss(mulss(d1, d1), mulss(d0, d0)));
        self.automaton.put_actual_speed(divss(sqrtss(sum), dt));
        moved
    }

    /// Returns the altitude at a point. Outside the terrain's bounds, this is the sea level.
    /// Inside, it is the higher of water level and terrain altitude, unless the lot at that point has its bit 0 flag set, in which case the lot's altitude is used.
    pub fn get_altitude(&self, p: &Vector3) -> f32 {
        let t = ctx().terrain();
        if !t.location_is_in_bounds(p.x, p.z) {
            return t.get_sea_level();
        }
        let terrain_alt = t.get_altitude(p.x, p.z);
        let water_alt = t.get_water_level_xz(p.x, p.z);
        let max = if water_alt > terrain_alt { water_alt } else { terrain_alt };
        let lm = ctx().lot_manager();
        let Some(lot) = lm.get_lot_by_position(p) else {
            return max;
        };
        if lot.get_flags() & 1 == 0 {
            return max;
        }
        lot.get_altitude()
    }

    /// Clamps the point to the world. The limits are the terrain's maximum height and the city's size in X and Z, each extended by 1000.0.
    /// [`Self::clip_to_world_with`] does the clamping.
    pub fn clip_to_world(&self, p: &mut Vector3) {
        let max_h = addss(ctx().terrain().max_height(), 1000.0);
        let city = ctx().city();
        let max_x = addss(city.size_x(), 1000.0);
        let max_z = addss(city.size_z(), 1000.0);
        Self::clip_to_world_with(p, max_h, max_x, max_z);
    }

    /// Clamps x to [-1000, `max_x`], y to [0, `max_y`] and z to [-1000, `max_z`].
    pub fn clip_to_world_with(p: &mut Vector3, max_y: f32, max_x: f32, max_z: f32) {
        let x = p.x;
        let y = p.y;
        p.x = if x < -1000.0 { -1000.0 } else { minss(max_x, x) };
        p.y = if y < 0.0 { 0.0 } else { minss(max_y, y) };
        let z = p.z;
        p.z = if z < -1000.0 { -1000.0 } else { minss(max_z, z) };
    }
}

use framework::cast::*;
use std::collections::BTreeMap;

use framework::message2::{MessageRef, TargetRef};

use crate::automata::{
    AutomataManager, IID_CHASE_AUTOMATON, IID_TUNING_EXEMPLAR, PROP_SKIP_AUTOMATA_TRACKING, TUNING_EXEMPLAR_KEY,
    with_tuning_params, write_gz_serializable,
};

/// The class ID of the aircraft manager, which is also the interface ID its query answers with `this`.
pub const CLSID_AIRCRAFT_MANAGER: u32 = 0xc98f_9d4a;
/// Messages the manager handles before the base: occupant inserted and occupant removed.
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
/// u8 property of a building: the kind of helicopter it hosts (read when an occupant is inserted).
pub const PROP_HELICOPTER_KIND: u32 = 0xabb9_0e58;
/// u8 property of a building: the kind of the second automaton.
pub const PROP_SECOND_AIRCRAFT_KIND: u32 = 0x0bfa_15a5;
/// u8 property: the runway marker index of an occupant.
pub const PROP_RUNWAY_MARKER: u32 = 0x8bfb_1072;
/// u8 tuning property: the minimum zoom plus 1 (read when tuning parameters change).
pub const PROP_AIRCRAFT_MIN_ZOOM: u32 = 0x4998_c91a;
/// Occupant group that dispatch treats as police.
pub const GROUP_POLICE_HELICOPTER: u32 = 0x4301;

/// Per-kind tables indexed by kind - 1: the state the first automaton is pushed into (0 = none), the group of its exemplar, and the second automaton's group.
const KIND_STATE: [u32; 5] = [54, 56, 55, 0, 0];
const KIND_GROUP: [u32; 5] = [0x4301, 0x4305, 0x4304, 0x4307, 0x4308];
const SECOND_KIND_GROUP: [u32; 5] = [0x4306, 0x4303, 0x4311, 0x4312, 0x4313];
/// Orientation for each prop facing. `CreateAutomaton` receives a copy.
const K_FACING: [Vector3; 4] = [
    Vector3 { x: 0.0, y: 0.0, z: 1.0 },
    Vector3 { x: -1.0, y: 0.0, z: 0.0 },
    Vector3 { x: 0.0, y: 0.0, z: -1.0 },
    Vector3 { x: 1.0, y: 0.0, z: 0.0 },
];
/// Sentinel fill value used by `GetRunwayList`.
pub const K_INVALID_VECTOR: Vector3 = Vector3 { x: -1.0, y: -2.0, z: -3.0 };
/// Tolerance used for vector equality comparisons.
const K_EPS: f32 = 0.0001;

/// Payload of a node in the runway marker list: the marker's position and runway index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunwayMarker {
    pub pos: Vector3,
    pub index: u8,
}

/// An entry of the `occupants` map, pairing an occupant with its automaton (both
/// reference-counted).
pub type OccupantAircraft = (Option<Rc<dyn OccupantInterface>>, Option<Rc<dyn AutomatonInterface>>);

/// The map key: the occupant's pointer address. Unlike the original game, the address is the Rc's,
/// so the order of two occupants is not the original's heap order.
fn occupant_key(o: Option<&Rc<dyn OccupantInterface>>) -> usize {
    o.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as usize)
}

/// |d| < 0.0001, as the cmpltss/andnps/xorps abs and the ucomiss of the inline operator== (a NaN
/// difference is not near).
fn near(d: f32) -> bool {
    let a = if d < 0.0 { -d } else { d };
    K_EPS > a
}

/// Reads a u8 property from the holder. If the property is absent, returns false and leaves `out` untouched; otherwise writes the property's u8 value to `out`, read through the mutable value accessor.
fn prop_u8(h: &dyn PropertyHolderInterface, id: u32, out: &mut u8) -> bool {
    match h.get_property(id) {
        Some(p) => p.get_property_value_mut().get_val_uint8(out) & 0xff != 0,
        None => false,
    }
}

/// The occupant a 0x99ef1142/0x99ef1143 message carries (its `GetVoid1`, The port's
/// `Object` convention of the base's `DoMessage`).
fn message_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

/// The aircraft behind a dispatched automaton. The aircraft manager only dispatches aircraft, so
/// anything else is a broken invariant.
fn aircraft_of(a: &Rc<dyn AutomatonInterface>) -> Rc<dyn AircraftClass> {
    crate::automata::automaton_class_of(a)
        .and_then(|c| c.as_aircraft())
        .expect("cSC4Aircraft (static cast in the original)")
}

/// Constructs a helicopter leaf automaton.
fn new_helicopter() -> Rc<dyn AutomatonInterface> {
    crate::automata_leaves::SC4HelicopterCom::new() as Rc<dyn AutomatonInterface>
}

/// Constructs a blimp leaf automaton.
fn new_blimp() -> Rc<dyn AutomatonInterface> {
    crate::automata_leaves::SC4BlimpCom::new() as Rc<dyn AutomatonInterface>
}

/// Altitude a dispatched aircraft flies at above (x, z): the terrain height inside the map bounds, otherwise sea level, plus 200.0.
fn dispatch_altitude(p: &Vector3) -> f32 {
    let t = ctx().terrain();
    let h = if t.location_is_in_bounds(p.x, p.z) { t.get_altitude(p.x, p.z) } else { t.get_sea_level() };
    addss(h, 200.0)
}

/// The states Dispatch pushes (`PushState`, slot 52): police (53 for 10000.0, then 51) or not (57).
fn push_dispatch_states(a: &dyn AutomatonInterface, police: bool) {
    if police {
        a.push_state(53, None, 10000.0, false, 0, 0, None);
        a.push_state(51, None, -1.0, false, 0, 0, None);
    } else {
        a.push_state(57, None, -1.0, false, 0, 0, None);
    }
}

/// Aircraft manager: a base automata manager plus the map of building occupants to their aircraft, the runway markers, and an occupant filter.
/// Virtual calls on `this` go through the `&dyn AutomataManagerInterface` the methods take, as in the crate's other managers.
/// Dropping the manager clears the marker list and tree without releasing the automata (Shutdown already released them); the remaining fields drop their Rc references.
pub struct AircraftManager {
    /// Holds the `AutomataManager` part of the manager.
    pub automata: Rc<AutomataManager>,
    /// The class of the automata it makes (the CLSID of `Aircraft`, 0xc96e75dc).
    pub automaton_clsid: Cell<u32>,
    /// Maps each occupant, by its address, to its automaton.
    pub occupants: RefCell<BTreeMap<usize, OccupantAircraft>>,
    /// A list of `RunwayMarker` entries, in the order they were added; its size is kept in a separate
    /// field.
    pub runways: RefCell<Vec<RunwayMarker>>,
    /// The building prop filter that initialisation makes, held as a shared pointer (the Rc).
    pub building_prop_filter: RefCell<Option<Rc<BuildingPropFilter>>>,
}

impl AircraftManager {
    /// Builds the base automata manager, with empty map and marker list, the runway count and occupant filter at zero, and fixed initial values for the remaining fields.
    pub fn new(automata: Rc<AutomataManager>) -> Self {
        automata.put_exemplar_type(0x18);
        automata.put_default_group(0x4003);
        Self {
            automata,
            automaton_clsid: Cell::new(CLSID_AIRCRAFT),
            occupants: RefCell::new(BTreeMap::new()),
            runways: RefCell::new(Vec::new()),
            building_prop_filter: RefCell::new(None),
        }
    }

    /// The manager's own class ID returns `this` (offset 0) after `AddRef`. Every other interface ID is forwarded to the base automata manager, using the same subobject-offset convention.
    pub fn query_interface(&self, iid: u32) -> Option<usize> {
        if iid == CLSID_AIRCRAFT_MANAGER {
            self.automata.add_ref();
            return Some(0);
        }
        self.automata.query_interface(iid)
    }

    /// Class ID of this manager: 0xc98f9d4a.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_AIRCRAFT_MANAGER
    }

    /// Does not handle messages; always returns false.
    pub fn do_message(&self, _m: &mut Message) -> bool {
        false
    }

    /// Runs once, guarded by an initialized flag: initializes the base manager, creates the building-prop filter (reference added), points the random source at the embedded generator, applies tuning parameters, and sets the flag. Returns true.
    pub fn init(&self, this: &dyn AutomataManagerInterface, target: &TargetRef) -> bool {
        if self.automata.rd(|s| s.initialized) {
            return true;
        }
        self.automata.init(this, target);
        *self.building_prop_filter.borrow_mut() = Some(BuildingPropFilter::new());
        RANDOM.with(|p| *p.borrow_mut() = Some(Rc::downgrade(&self.automata)));
        this.handle_tuning_parameters_changed();
        self.automata.put_initialized(true);
        true
    }

    /// If not initialized, returns true. Otherwise releases each map entry's occupant and then its automaton in key order, empties the tree and runway list, releases the filter, shuts down the base manager, and clears the random source. Returns true.
    pub fn shutdown(&self, this: &dyn AutomataManagerInterface, target: &TargetRef) -> bool {
        if !self.automata.rd(|s| s.initialized) {
            return true;
        }
        let m = std::mem::take(&mut *self.occupants.borrow_mut());
        for (_, (o, a)) in m {
            drop(o);
            drop(a);
        }
        self.runways.borrow_mut().clear();
        self.building_prop_filter.borrow_mut().take();
        self.automata.shutdown(this, target);
        RANDOM.with(|p| *p.borrow_mut() = None);
        true
    }

    /// Writes version 5, then the base manager's data. If that succeeds, writes the map size, each entry's occupant and automaton in key order, the runway marker count, and each marker's x, y, z as floats and index as a byte. Returns whether the stream has no error.
    pub fn write(&self, os: &dyn OStream) -> bool {
        os.set_uint16(5);
        if self.automata.write(os) {
            let entries: Vec<OccupantAircraft> = self.occupants.borrow().values().cloned().collect();
            os.set_uint32(entries.len().trunc::<u32>());
            for (o, a) in &entries {
                write_gz_serializable(os, o.as_ref());
                write_gz_serializable(os, a.as_ref());
            }
            let r = self.runways.borrow();
            os.set_uint32(r.len().trunc::<u32>());
            for m in r.iter() {
                os.set_float32(m.pos.x);
                os.set_float32(m.pos.y);
                os.set_float32(m.pos.z);
                os.set_uint8(m.index);
            }
        }
        !os.get_error()
    }

    /// Reads the version. Versions up to 4 read only the base manager's data; any other version than 5 returns false.
    /// Version 5 reads the base data and, if that succeeds, the map entries (occupant and automaton, both read without adding references) and then the runway markers, returning whether the stream has no error.
    /// Values left unset by a failed read are zero.
    pub fn read(&self, this: &dyn AutomataManagerInterface, is: &dyn IStream) -> bool {
        let mut l74 = 0u16;
        is.get_uint16(&mut l74);
        if l74 <= 4 {
            return self.automata.read_internal(this, is, l74);
        }
        if l74 != 5 {
            return false;
        }
        if self.automata.read(this, is) {
            let mut n = 0u32;
            is.get_uint32(&mut n);
            for _ in 0..n {
                let o: Option<Rc<dyn OccupantInterface>> =
                    ::av_lib::load_save::read_serializable_as(is, IID_OCCUPANT, false).ok().flatten();
                let a: Option<Rc<dyn AutomatonInterface>> =
                    ::av_lib::load_save::read_serializable_as(is, IID_CHASE_AUTOMATON, false).ok().flatten();
                let mut m = self.occupants.borrow_mut();
                let e = m.entry(occupant_key(o.as_ref())).or_insert((o, None));
                e.1 = a;
            }
            let mut n = 0u32;
            is.get_uint32(&mut n);
            let mut idx = 0u8;
            for _ in 0..n {
                let (mut x, mut y, mut z) = (0f32, 0f32, 0f32);
                is.get_float32(&mut x);
                is.get_float32(&mut y);
                is.get_float32(&mut z);
                is.get_uint8(&mut idx);
                self.runways.borrow_mut().push(RunwayMarker { pos: Vector3 { x, y, z }, index: idx });
            }
        }
        !is.get_error()
    }

    /// Handles an occupant being inserted by reading three u8 properties of it, each time through its property holder:
    /// Property 0xabb90e58 in 1..=5: a random exemplar from `KIND_GROUP[k-1]` (`ChooseRandomExemplar(group, 0, -1, -1)`) becomes an automaton via `CreateAutomaton(0x4300, ...)` at the bounding box's minimum y, with flags `0x1_0002`, that exemplar's key, null, 0, and facing `kFacing[facing]`. Once created, both are stored in the map, and if `KIND_STATE[k-1]` is nonzero it is pushed with `PushState(state, null, -1.0, 0, 0, 0, null)`.
    /// Property 0x0bfa15a5 in 1..=5: the same, using `SECOND_KIND_GROUP` and group 0x4302, with no state pushed.
    /// Property 0x8bfb1072 nonzero: a runway marker (position, index) is pushed back.
    /// The facing is the occupant's orientation from its property-holder interface, or 0 if it has none. A facing above 3 would index past `kFacing` and panics. A null exemplar also panics.
    /// If the occupant is already in the map, the new automaton replaces the old entry, and the old reference is dropped with its Rc.
    pub fn handle_occupant_inserted(&self, this: &dyn AutomataManagerInterface, occ: &Rc<dyn OccupantInterface>) {
        let holder = || occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder (no test in the original)");
        let mut l90 = 0u8;
        prop_u8(&*holder(), PROP_HELICOPTER_KIND, &mut l90);
        let k = l90.wrapping_sub(1) as usize;
        if k <= 4 {
            self.insert_aircraft(this, occ, KIND_GROUP[k], 0x4300, KIND_STATE[k]);
        }
        let mut l89 = 0u8;
        prop_u8(&*holder(), PROP_SECOND_AIRCRAFT_KIND, &mut l89);
        let k = l89.wrapping_sub(1) as usize;
        if k <= 4 {
            self.insert_aircraft(this, occ, SECOND_KIND_GROUP[k], 0x4302, 0);
        }
        let mut l68 = 0u8;
        prop_u8(&*holder(), PROP_RUNWAY_MARKER, &mut l68);
        if l68 == 0 {
            return;
        }
        let mut p = [0f32; 3];
        occ.get_position(&mut p);
        self.runways.borrow_mut().push(RunwayMarker { pos: Vector3 { x: p[0], y: p[1], z: p[2] }, index: l68 });
    }

    /// One `CreateAutomaton` block of the insertion handler; both property branches share this shape.
    fn insert_aircraft(
        &self,
        this: &dyn AutomataManagerInterface,
        occ: &Rc<dyn OccupantInterface>,
        group: u32,
        create_group: u32,
        state: u32,
    ) {
        let ex = this.choose_random_exemplar(group, AutomataManager_PopulateLayer(0), -1, -1);
        let mut l128 = [0f32; 3];
        occ.get_position(&mut l128);
        // l68/l80 are uninitialized in the original; GetBoundingBox writes both.
        let (mut l68, mut l80) = ([0f32; 3], [0f32; 3]);
        occ.get_bounding_box(&mut l68, &mut l80);
        l128[1] = l68[1];
        let prop = occ.as_prop_occupant();
        let facing = prop.as_ref().map_or(0, |p| p.get_orientation().cast_signed());
        let dir = K_FACING[usize::try_from(facing).expect("kFacing index < 0: the original reads before the table")];
        let ex = ex.expect("ChooseRandomExemplar null: the original passes 0x10 as the key");
        let pos = Vector3 { x: l128[0], y: l128[1], z: l128[2] };
        let a = this.create_automaton(create_group, &pos, 0x1_0002, &ex.model_key, None, 0, Some(&dir));
        if let Some(a) = a {
            self.occupants.borrow_mut().insert(occupant_key(Some(occ)), (Some(occ.clone()), Some(a.clone())));
            if state != 0 {
                a.push_state(state, None, -1.0, false, 0, 0, None);
            }
        }
        drop(prop);
    }

    /// Handles an occupant being removed. If it is in the map, its automaton is removed (`Remove(false)`), the entry is erased, and the automaton and then the occupant are released.
    /// If the runway property is nonzero, the first runway marker with that index within 0.0001 of the occupant's position is erased ([`Self::remove_runway_marker`]).
    pub fn handle_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>) {
        let key = occupant_key(Some(occ));
        let found = self.occupants.borrow().get(&key).map(|e| e.1.clone());
        if let Some(a) = found {
            // An entry whose automaton failed to load has nothing to remove, but must still be erased.
            if let Some(a) = &a {
                a.remove(false);
            }
            let e = self.occupants.borrow_mut().remove(&key);
            drop(a);
            if let Some((o, a)) = e {
                drop(a);
                drop(o);
            }
        }
        let mut l17 = 0u8;
        prop_u8(&*occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder"), PROP_RUNWAY_MARKER, &mut l17);
        if l17 == 0 {
            return;
        }
        let mut p = [0f32; 3];
        occ.get_position(&mut p);
        self.remove_runway_marker(&Vector3 { x: p[0], y: p[1], z: p[2] }, l17);
    }

    /// Finds the first runway marker with this index whose position is within 0.0001 on each of x, y and z (comparing node minus position, in that order). It is unlinked, and the marker count is decremented.
    pub fn remove_runway_marker(&self, p: &Vector3, index: u8) {
        let mut r = self.runways.borrow_mut();
        let hit = r.iter().position(|m| {
            m.index == index && near(subss(m.pos.x, p.x)) && near(subss(m.pos.y, p.y)) && near(subss(m.pos.z, p.z))
        });
        if let Some(i) = hit {
            r.remove(i);
        }
    }

    /// Routes the message. Message 0x99ef1142 calls `HandleOccupantInserted` unless the occupant has property 0x029244db, and returns true. Message 0x99ef1143 calls `HandleOccupantRemoved` and returns false.
    /// The base automata manager's `DoMessage` always runs as well, and its result is OR'd with this flag.
    pub fn do_message_2(&self, this: &dyn AutomataManagerInterface, msg: &MessageRef) -> bool {
        let occ_result = msg::match_msg!(msg {
            msg::OccupantInserted(_) => {
                let occ = message_occupant(msg).expect("GetVoid1 null: the original crashes");
                let h = occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder");
                if !h.has_property(PROP_SKIP_AUTOMATA_TRACKING) {
                    self.handle_occupant_inserted(this, &occ);
                }
                true
            }
            msg::OccupantRemoved(_) => {
                let occ = message_occupant(msg).expect("GetVoid1 null: the original crashes");
                let h = occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder");
                if !h.has_property(PROP_SKIP_AUTOMATA_TRACKING) {
                    self.handle_occupant_removed(&occ);
                }
                false
            }
            _ => false,
        });
        self.automata.do_message_2(this, msg) | occ_result
    }

    /// Adds an automaton. If none is given, a random draw from this manager's random source (`RandomUint32Uniform()`) chooses a new helicopter when the draw is at most 0x7ffffffe, or a new blimp otherwise.
    /// Then the base automata manager's `AddAutomaton` is called and its result is returned.
    pub fn add_automaton(&self, this: &dyn AutomataManagerInterface, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let a = if let Some(a) = a {
            a.clone()
        } else {
            let v = self.automata.random.borrow_mut().random_uint32_uniform_raw();
            if v <= 0x7fff_fffe { new_helicopter() } else { new_blimp() }
        };
        self.automata.add_automaton(this, Some(&a))
    }

    /// Handles a tuning change. Sets the max count from the tuning parameters.
    /// If the tuning exemplar with key {0x6534284a, 0xa998d30b, 1} is found (interface 0xa52160f5), its u8 property 0x4998c91a (1 if absent), minus 1, is stored in a field of
    /// the manager.
    /// Returns true.
    pub fn handle_tuning_parameters_changed(&self, this: &dyn AutomataManagerInterface) -> bool {
        this.set_max_count(with_tuning_params(|tp| tp.int_params[0]).cast_signed());
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM");
        let Some(res) = rm.get_resource(&TUNING_EXEMPLAR_KEY, IID_TUNING_EXEMPLAR) else { return true };
        let Some(ex) = res.role::<dyn ResExemplarInterface>() else { return true };
        let h = ex.as_isc_property_holder().expect("cISCResExemplar slot 6");
        let mut v = 1u8;
        prop_u8(&*h, PROP_AIRCRAFT_MIN_ZOOM, &mut v);
        self.automata.put_min_zoom(v.wrapping_sub(1));
        true
    }

    /// Dispatches from an occupant location only (kind 0, non-null); other locations are ignored.
    /// A police station uses its station efficiency and the police states. Otherwise a fire station uses its efficiency. Otherwise the efficiency is 1.0.
    /// The aircraft is the automaton of the first map entry (in key order) whose occupant sits on the station's lot. The lot is found from the lot manager's lookup of the occupant's lot and its occupant list, which is released afterwards.
    /// The aircraft flies to the destination, 200 above terrain, gets the efficiency in `dispatch_efficiency`, and has the states pushed. The other arguments are unused.
    pub fn dispatch_new(
        &self,
        this: &dyn AutomataManagerInterface,
        _group: u32,
        from: &tDispatchLocation,
        to: &tDispatchLocation,
        _u5: u32,
        _u6: u8,
        _key: &PersistResourceKey,
        _u8: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.dispatch_new_with(this, from, to, &|a, eff| aircraft_of(a).aircraft().dispatch_efficiency.set(eff))
    }

    /// The body of [`Self::dispatch_new`], with the store of `dispatch_efficiency` as `set_eff`
    /// (the test records it; the fakes are not `Aircraft`).
    pub fn dispatch_new_with(
        &self,
        this: &dyn AutomataManagerInterface,
        from: &tDispatchLocation,
        to: &tDispatchLocation,
        set_eff: &dyn Fn(&Rc<dyn AutomatonInterface>, f32),
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let loc = from;
        if loc.kind != 0 {
            return None;
        }
        let occ = loc.occupant.clone()?;
        let police = ctx().police_sim();
        let (is_police, eff) = if police.is_police_station(Some(&occ)) {
            (true, police.get_station_efficiency(Some(&occ)))
        } else {
            let fire = ctx().fire_protection_sim();
            if fire.is_fire_station(Some(&occ)) {
                (false, fire.get_station_efficiency(Some(&occ)))
            } else {
                (false, 1.0)
            }
        };
        let lot = ctx().lot_manager().get_occupant_lot(Some(&occ))?;
        let mut l80: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        lot.get_lot_occupants(&mut l80);
        let found = {
            let m = self.occupants.borrow();
            let mut r = None;
            for (k, e) in m.iter() {
                if l80.iter().any(|o| occupant_key(Some(o)) == *k) {
                    r = Some(e.1.clone());
                    break;
                }
            }
            r.flatten()
        };
        ctx().occupant_manager().release_occupant_list(&mut l80);
        l80.clear();
        let a = found?;
        let mut p = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        if !this.translate_dispatch_location_point(to, &mut p) {
            return None;
        }
        p.y = dispatch_altitude(&p);
        a.set_destination(&[p.x, p.y, p.z]);
        set_eff(&a, eff);
        push_dispatch_states(&*a, is_police);
        Some(a)
    }

    /// Dispatches an existing automaton to a destination 200 above terrain. The destination is translated from the dispatch location; if translation fails it is null.
    /// The aircraft is police when its occupant is of group 0x4301. From an occupant location, the efficiency comes from the police simulator if the station is a police station, otherwise from the fire protection simulator. It is 1.0 when the location is not a station. Otherwise `dispatch_efficiency` is 1.0.
    /// Then the police or the other states are applied.
    pub fn dispatch_existing(
        &self,
        this: &dyn AutomataManagerInterface,
        a: Option<&Rc<dyn AutomatonInterface>>,
        from: &tDispatchLocation,
        to: &tDispatchLocation,
        _u5: u32,
        _u6: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.dispatch_existing_with(this, a, from, to, &|a, eff| aircraft_of(a).aircraft().dispatch_efficiency.set(eff))
    }

    /// The body of [`Self::dispatch_existing`], with the store of `dispatch_efficiency` as
    /// `set_eff`.
    pub fn dispatch_existing_with(
        &self,
        this: &dyn AutomataManagerInterface,
        a: Option<&Rc<dyn AutomatonInterface>>,
        from: &tDispatchLocation,
        to: &tDispatchLocation,
        set_eff: &dyn Fn(&Rc<dyn AutomatonInterface>, f32),
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let a = a?.clone();
        let mut p = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        if !this.translate_dispatch_location_point(to, &mut p) {
            return None;
        }
        p.y = dispatch_altitude(&p);
        a.set_destination(&[p.x, p.y, p.z]);
        let occ = a.as_occupant().expect("cISC4Automaton::AsOccupant (no test in the original)");
        let police = occ.is_occupant_group(GROUP_POLICE_HELICOPTER);
        let loc = from;
        let eff = match (&loc.kind, &loc.occupant) {
            (0, Some(o)) => {
                if police {
                    let ps = ctx().police_sim();
                    if ps.is_police_station(Some(o)) { ps.get_station_efficiency(Some(o)) } else { 1.0 }
                } else {
                    let fire = ctx().fire_protection_sim();
                    if fire.is_fire_station(Some(o)) { fire.get_station_efficiency(Some(o)) } else { 1.0 }
                }
            }
            _ => 1.0,
        };
        set_eff(&a, eff);
        push_dispatch_states(&*a, police);
        Some(a)
    }

    /// Clears `out`. If there is no lot at `pos`, returns with `out` empty. See [`Self::get_runway_list_with`].
    pub fn get_runway_list(&self, pos: &Vector3, out: &mut Vec<Vector3>) {
        let lm = ctx().lot_manager();
        self.get_runway_list_with(
            |p| lm.get_lot_by_position(p).map(|l| Rc::as_ptr(&l).cast::<()>() as usize),
            pos,
            out,
        );
    }

    /// Fills `out` from the runway markers on the same lot as `pos`, comparing lots by address.
    /// Each marker, in list order, with index i goes to slot 2*i-2 while that slot still holds the invalid-vector sentinel (within 0.0001 of (-1, -2, -3)). Otherwise it goes to slot 2*i-1.
    /// `out` is first grown to 2*i entries, filled with the sentinel.
    /// Index 0 would compute a negative slot and panics.
    pub fn get_runway_list_with(
        &self,
        lot_at: impl Fn(&Vector3) -> Option<usize>,
        pos: &Vector3,
        out: &mut Vec<Vector3>,
    ) {
        out.clear();
        let Some(lot) = lot_at(pos) else { return };
        let markers: Vec<RunwayMarker> = self.runways.borrow().clone();
        for m in &markers {
            if lot_at(&m.pos) != Some(lot) {
                continue;
            }
            let n = m.index as usize * 2;
            if out.len() < n {
                out.resize(n, K_INVALID_VECTOR);
            }
            let v = out[n - 2];
            let i = if near(addss(v.x, 1.0)) && near(addss(v.y, 2.0)) && near(addss(v.z, 3.0)) { n - 2 } else { n - 1 };
            out[i] = m.pos;
        }
    }
}

#[cfg(test)]
mod tests_m_automata_07 {
    //! On entering the state, sets two of command 7's entries to 15 and 2000.0.
    //! The drive tick reads one float and computes its sine and cosine.
    use super::*;
    use crate::automata::AutomataStateBumped;

    #[test]
    fn player_drive_command_repeat_and_heading() {
        let pd = Rc::new(RefCell::new(AutomataStatePlayerDrive::default()));
        let s: Rc<RefCell<tAutomataState>> = pd.clone();
        set_player_drive_command_repeat(&s, 7, 15, f32::from_bits(1157234688));
        {
            let p = pd.borrow();
            assert_eq!(p.cmds.repeat_limit[7], 15);
            assert_eq!(p.cmds.repeat_delay[7].to_bits(), 0x44fa_0000);
            assert!(p.cmds.repeat_limit.iter().enumerate().all(|(i, v)| i == 7 || *v == 0));
            assert!(p.cmds.repeat_delay.iter().enumerate().all(|(i, v)| i == 7 || v.to_bits() == 0));
        }
        // Another state on top: the original writes past its block; the port leaves it alone.
        let other: Rc<RefCell<tAutomataState>> = Rc::new(RefCell::new(AutomataStateBumped::default()));
        set_player_drive_command_repeat(&other, 7, 15, 2000.0);
        pd.borrow_mut().value_6c = 0x3f00_0000;
        assert_eq!(player_drive_heading(Some(&s)).to_bits(), 0x3f00_0000);
    }
}

#[cfg(test)]
mod tests_new_aircraft;

#[cfg(test)]
mod tests_base;
#[cfg(test)]
mod tests_failed_load_removal;
