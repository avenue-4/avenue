//! The train's struct (the car base plus train-only fields), its extra class slots over `VehicleClass`, and the bodies that take `this` as that trait. Every vtable call goes through the trait so the leaf object's impls pick overrides.
//! Car-level members and the car calls this code depends on are declared here, with `todo!` bodies until they are ported.
//! Floats are plain f32 operations in source order, converted with `as f64` where the random generator takes doubles.

use av_iface::msg::{self, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;

use crate::automata::{
    Automaton, AutomatonClass, K_UNINIT_3D_VECTOR, tween_set_desired, with_s_random, with_tuning_params,
};
use crate::traffic_automata::{TrafficAutomaton, TrafficAutomatonClass};
use crate::vehicle::{KF_AUTOMATON_ORIENTATION_EPSILON, Vehicle, VehicleClass};

/// The train's class ID, and the interface ID under which its `query_interface` answers with this object.
pub const CLSID_TRAIN: u32 = 0x8a41_625a;
/// The automata flag that `Init` clears.
const FLAG_TRAILER: u32 = 0x1000_0000;
/// The flags DoPathTick/StartTrip/DoAnimationTick test and set.
const FLAG_20: u32 = 0x20;
const FLAG_STUCK: u32 = 0x4;
const FLAG_40: u32 = 0x40;
const FLAG_OFF_ROAD: u32 = 0x2000;
/// The flag `snap_to_path` tests before asking the controller's direction.
const FLAG_4000: u32 = 0x4000;
/// Fade rate applied to the following cars each tick (0.01).
/// Last argument passed to `find_path_intersection` (0.1).
const FADE_RATE: f32 = f32::from_bits(0x3c23_d70a);
const INTERSECT_MIN_COS: f32 = f32::from_bits(0x3dcc_cccd);
/// Scale applied to the speed draw in `Init` (1/3600).
const SPEED_SCALE: f32 = f32::from_bits(0x3991_a2b5);
/// Derail timer: while the speed modifier is above 0.01, each tick adds `dt * 0.001` to the timer.
/// The removal draw is taken from 10.0.
const TIMER_SCALE: f32 = 0.001;
const TIMER_MIN_MODIFIER: f32 = f32::from_bits(0x3c23_d70a);
const TIMER_LIMIT: f32 = 10.0;
/// Degrees to radians conversion factor.
const DEG_TO_RAD: f32 = 0.017_453_292;
/// Cap for `get_safe_distance` in `do_path_tick` (16.0).
/// A separate value of 0.5 is also used there.
const SAFE_CAP: f32 = 16.0;
const HALF: f32 = 0.5;
/// Tolerance used when comparing against the uninitialised 3D vector (0.0001).
const UNINIT_TOL: f32 = 0.0001;
/// Occupant groups that `Init` tests through the occupant's `is_occupant_group`, each paired with the car type stored for it.
const TRAIN_GROUPS: [(u32, u32); 5] =
    [(0x4216, 0x4203), (0x4215, 0x4201), (0x4217, 0x4208), (0x422c, 0x422d), (0x422e, 0x422f)];
/// The car type whose count comes from the tuning parameters at bytes 0x1c2 and 0x1c3 (the others
/// use bytes 0x1c4 and 0x1c5).
const CAR_TYPE_4203: u32 = 0x4203;
/// tAutomataStatePlayerDrive and the state HandleEnterState/HandleExitState mirror on the cars.
const STATE_PLAYER_DRIVE: u32 = 0x10;
const STATE_1E: u32 = 0x1e;
/// Behavior value 0x14, for which `tick_following_cars` is skipped.
const BEHAVIOR_NO_FOLLOW: u32 = 0x14;

// ---- seams: functions of other fichas ---------------------------------------------------------

/// Starts a trip on the traffic automaton with the given occupant, key and flag, and returns whether it started.
fn traffic_start_trip(
    this: &dyn TrainClass,
    occ: Option<&Rc<dyn NetworkOccupantInterface>>,
    key: u32,
    b: bool,
) -> bool {
    TrafficAutomaton::start_trip(this.as_traffic_class(), occ, key, b)
}
/// Creates an accident of the given radius and time at this train's occupant, through the traffic automata manager's effect manager. The manager is assumed present (no null check), and the returned effect is discarded.
fn create_accident(this: &dyn TrainClass, radius: i32, time: u32) {
    let mgr =
        this.get_traffic_automata_manager().expect("GetTrafficAutomataManager: the original does not test for null");
    let occ = this.as_occupant().expect("cSC4Train: the +0x8 cISC4Occupant");
    mgr.create_accident(&occ, radius, time);
}
/// Checks whether the train's occupant is initialised, and whether it belongs to an occupant group, through its occupant view (`as_occupant`).
fn occupant_is_initialized(this: &dyn TrainClass) -> bool {
    this.as_occupant().expect("cSC4Train: the +0x8 cISC4Occupant").is_initialized()
}
fn occupant_is_group(this: &dyn TrainClass, group: u32) -> bool {
    this.as_occupant().expect("cSC4Train: the +0x8 cISC4Occupant").is_occupant_group(group)
}
/// Updates the automaton's ghost model. Nothing in the hierarchy overrides this.
fn update_ghost_model(this: &dyn TrainClass) {
    crate::automata::Automaton::update_ghost_model(this.as_class());
}
/// The state `HandleEnterState` writes as tAutomataStatePlayerDrive (id 16 is that class).
fn player_drive_state(s: &RefCell<tAutomataState>, f: impl FnOnce(&mut crate::automata::AutomataStatePlayerDrive)) {
    let mut b = s.borrow_mut();
    f(b.as_state_mut::<crate::automata::AutomataStatePlayerDrive>().expect("state 16 = tAutomataStatePlayerDrive"));
}
/// Stores the given bits unchanged in the f32 field at offset 0x40. `handle_enter_state` writes 0
/// this way.
fn player_drive_set_f40(s: &RefCell<tAutomataState>, v: u32) {
    player_drive_state(s, |p| p.value_40 = f32::from_bits(v));
}
/// The player-drive parameter at offset 0x44 (the group's player-drive parameter, or 1.0).
fn player_drive_set_f44(s: &RefCell<tAutomataState>, v: f32) {
    player_drive_state(s, |p| p.value_44 = v);
}

/// Tail call to the vehicle's collide tick, returning its result.
fn vehicle_do_collide_tick(this: &dyn VehicleClass, dt: f32) -> bool {
    Vehicle::do_collide_tick(this, dt)
}

/// `SL::spMS2` as the framework's message server.
fn ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3 { x: a[0], y: a[1], z: a[2] }
}

// Callers pass the `Option` slots they hold by reference.
#[allow(clippy::ref_option)]
fn same_occupant(a: &Option<Rc<dyn NetworkOccupantInterface>>, b: &Option<Rc<dyn NetworkOccupantInterface>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
        _ => false,
    }
}

/// `|v - kUninit3DVector| < 0.0001f` for the three components (`andps` abs, `ucomiss`).
fn is_uninit(v: &Vector3) -> bool {
    let k = K_UNINIT_3D_VECTOR;
    let a = v.x - k[0];
    if !((if a < 0.0 { -a } else { a }) < UNINIT_TOL) {
        return false;
    }
    let b = v.y - k[1];
    if !((if b < 0.0 { -b } else { b }) < UNINIT_TOL) {
        return false;
    }
    let c = v.z - k[2];
    (if c < 0.0 { -c } else { c }) < UNINIT_TOL
}

/// Sets the transform to identity: identity rotation, zero translation, unit scale, and the generation and flags fields set to
/// 0.
fn transform_identity(t: &mut Transform) {
    t.generation = 0;
    t.flags = 0;
    t.rot = Matrix3 { rows: [v3([1.0, 0.0, 0.0]), v3([0.0, 1.0, 0.0]), v3([0.0, 0.0, 1.0])] };
    t.trans_scale = [0.0, 0.0, 0.0, 1.0];
}

// ---- TrainCar (R-O3-05b) -------------------------------------------------------------------

/// The car struct: the vehicle base plus the car-only fields that follow it.
/// Its functions are ported separately under R-O3-05b.
/// Plain-data state of [`TrainCar`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrainCarState {
    /// Whether the car fades in tunnels. Set at init and in the constructor; read by `SnapToPath`
    /// and `SetPath`.
    pub fades_in_tunnels: u8,
    /// The back of the car: the output of `FindBackPosition`.
    pub back_position: Vector3,
}

plain_state_accessors!(TrainCar, st, {
    fades_in_tunnels / put_fades_in_tunnels: u8,
    back_position / put_back_position: Vector3,
});

pub struct TrainCar {
    /// The vehicle base, which comes first in the struct.
    pub vehicle: Vehicle,
    /// The plain-data members (tunnel fade flag and back position).
    pub(crate) st: RefCell<TrainCarState>,
}

/// The TrainCar class accessors Train needs (R-O3-05b adds its slots).
pub trait TrainCarClass: VehicleClass {
    /// The embedded class.
    fn train_car(&self) -> &TrainCar;
    /// The object as this trait (for the default bodies).
    fn as_train_car_class(&self) -> &dyn TrainCarClass;
    /// Whether the car is an engine. The car's body returns false; the train overrides it.
    fn is_engine(&self) -> bool {
        TrainCar::is_engine()
    }
}

// ---- TrainCar ctor, Init, SetPath, HandleEnterState (T-Automata-14) ---------------------

/// Occupant groups for cars that fade in tunnels, checked in order: 0x4217, then 0x4208.
const TUNNEL_FADE_GROUPS: [u32; 2] = [0x4217, 0x4208];
/// The automata flags that Init raises, in order.
const INIT_FLAGS: [u32; 3] = [0x1_0000, 0x4000, 0x1000_0000];
/// Opacity set by `set_path` for a zipper piece of type 2: 1.0 with fade 0.1.
/// For any other underground piece: 0.0 with fade 0.6.
const ZIPPER_TYPE_FADE_IN: i32 = 2;
const OPACITY_IN: (f32, f32) = (1.0, f32::from_bits(0x3dcc_cccd));
const OPACITY_OUT: (f32, f32) = (0.0, f32::from_bits(0x3f19_999a));
/// `HandleEnterState`: the collide state (`cmpl $0x14, 0x8(%rbx)`), the crashed behavior of the
/// leader (`cmpl $0x14, %eax`) and the `SetVoidParams` param types (0x10 own occupant, 0x11 the
/// leader's).
const STATE_COLLIDE: u32 = 0x14;
const PARAM_OWN_OCCUPANT: u32 = 0x10;
const PARAM_LEADER_OCCUPANT: u32 = 0x11;

/// The interface ID under which the underground occupant answers `query_interface` with itself.
pub const IID_UNDERGROUND_OCCUPANT: u32 = 0x4a10_afc2;

pub use av_iface::UndergroundZipperPiece;
use framework::cast::*;

/// Calls the vehicle's `handle_enter_state` directly with the given state.
fn vehicle_handle_enter_state(this: &dyn VehicleClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
    Vehicle::handle_enter_state(this, s)
}

/// The pointer handed to visual effects for an automaton: its occupant view (`as_occupant`), which is the same object's occupant part.
fn occupant_ptr(o: Option<Rc<dyn OccupantInterface>>) -> *mut std::ffi::c_void {
    o.map_or(std::ptr::null_mut(), |o| Rc::as_ptr(&o).cast::<()>() as *mut std::ffi::c_void)
}

/// Calls the car makes outside its own tunnel-fade field: slots on `this`, direct vehicle calls, and calls into objects those reach.
/// The real class implements them through the impl below. Tests use a small double.
pub trait TrainCarCalls {
    /// Whether the car fades in tunnels.
    fn tcc_f421(&self) -> u8;
    /// Stores the tunnel-fade flag.
    fn tcc_put_f421(&self, v: u8);
    /// The occupant subobject: whether it is initialized, and whether it belongs to a given
    /// occupant group.
    fn tcc_occupant_is_initialized(&self) -> bool;
    fn tcc_occupant_is_group(&self, group: u32) -> bool;
    /// Calls the vehicle's `init` directly.
    fn tcc_vehicle_init(&self) -> bool;
    /// SetAutomataFlag(unsigned int, bool).
    fn tcc_set_automata_flag(&self, flag_id: u32, on: bool);
    /// Calls the vehicle's `set_path` directly.
    fn tcc_vehicle_set_path(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        b: bool,
    ) -> bool;
    /// The network occupant the car is on, if any (a traffic automaton).
    fn tcc_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>>;
    /// The interface lookup (0x4a10afc2) of it.
    fn tcc_underground(&self, occ: &Rc<dyn NetworkOccupantInterface>) -> Option<Rc<dyn UndergroundZipperPiece>>;
    /// SetOpacity(float, float).
    fn tcc_set_opacity(&self, opacity: f32, time: f32);
    /// Calls the vehicle's `handle_enter_state` directly.
    fn tcc_vehicle_handle_enter_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool;
    /// `AsOccupant()`, as the pointer `SetVoidParams` stores.
    fn tcc_as_occupant_ptr(&self) -> *mut std::ffi::c_void;
    /// The leader: whether there is one, and its behavior and state.
    fn tcc_has_leader(&self) -> bool;
    fn tcc_leader_get_behavior(&self) -> u32;
    fn tcc_leader_get_state(&self) -> Option<Rc<RefCell<tAutomataState>>>;
    fn tcc_leader_as_occupant_ptr(&self) -> *mut std::ffi::c_void;
    /// `IsEngine()` const.
    fn tcc_is_engine(&self) -> bool;
    /// HandleCollision(null, pos).
    fn tcc_handle_collision(&self, pos: &Vector3) -> bool;
}

impl TrainCarCalls for dyn TrainCarClass + '_ {
    fn tcc_f421(&self) -> u8 {
        self.train_car().fades_in_tunnels()
    }
    fn tcc_put_f421(&self, v: u8) {
        self.train_car().put_fades_in_tunnels(v);
    }
    fn tcc_occupant_is_initialized(&self) -> bool {
        self.as_occupant().expect("cSC4TrainCar: the +0x8 cISC4Occupant").is_initialized()
    }
    fn tcc_occupant_is_group(&self, group: u32) -> bool {
        self.as_occupant().expect("cSC4TrainCar: the +0x8 cISC4Occupant").is_occupant_group(group)
    }
    fn tcc_vehicle_init(&self) -> bool {
        Vehicle::init(self.as_vehicle_class())
    }
    fn tcc_set_automata_flag(&self, flag_id: u32, on: bool) {
        self.set_automata_flag(flag_id, on);
    }
    fn tcc_vehicle_set_path(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        b: bool,
    ) -> bool {
        Vehicle::set_path(self.as_vehicle_class(), occ, key, path, b)
    }
    fn tcc_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.traffic().network_occupant.borrow().clone()
    }
    fn tcc_underground(&self, occ: &Rc<dyn NetworkOccupantInterface>) -> Option<Rc<dyn UndergroundZipperPiece>> {
        // Queries the occupant for the port-only underground zipper piece interface on the same object. Returns `None` if the query fails. See the trait for why this face exists.
        occ.clone().as_underground_zipper_piece()
    }
    fn tcc_set_opacity(&self, opacity: f32, time: f32) {
        self.set_opacity(opacity, time);
    }
    fn tcc_vehicle_handle_enter_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        vehicle_handle_enter_state(self.as_vehicle_class(), s)
    }
    fn tcc_as_occupant_ptr(&self) -> *mut std::ffi::c_void {
        occupant_ptr(self.as_occupant())
    }
    fn tcc_has_leader(&self) -> bool {
        self.automaton().leader.borrow().is_some()
    }
    fn tcc_leader_get_behavior(&self) -> u32 {
        let l = self.automaton().leader.borrow().clone().expect("leader");
        l.get_behavior()
    }
    fn tcc_leader_get_state(&self) -> Option<Rc<RefCell<tAutomataState>>> {
        let l = self.automaton().leader.borrow().clone().expect("leader");
        l.get_state()
    }
    fn tcc_leader_as_occupant_ptr(&self) -> *mut std::ffi::c_void {
        let l = self.automaton().leader.borrow().clone().expect("leader");
        occupant_ptr(l.as_occupant())
    }
    fn tcc_is_engine(&self) -> bool {
        self.is_engine()
    }
    fn tcc_handle_collision(&self, pos: &Vector3) -> bool {
        self.handle_collision(None, pos)
    }
}

/// The effect of a collide state, if it has one. Collide states are the `AutomataStateCollide` created for state code 0x14.
fn collide_effect(s: &RefCell<tAutomataState>) -> Option<Rc<dyn VisualEffectInterface>> {
    let b = s.borrow();
    b.as_state::<crate::automata::AutomataStateCollide>().and_then(|c| c.collide_effect.clone())
}

impl TrainCar {
    /// Wraps a built vehicle base as a train car. The tunnel-fade flag and the back point fields start at zero.
    /// The vehicle base is built beforehand, and `construct` runs the rest once `this` exists.
    pub fn new(vehicle: Vehicle) -> Self {
        TrainCar { vehicle, st: RefCell::new(TrainCarState::default()) }
    }

    /// Finishes construction once `this` exists. Runs the vehicle's own construction, including its random draw.
    /// Then sets the default speed to a random integer from the tuning range at bytes 0x1c8 to 0x1cc, scaled by 1/3600.
    /// Finally sets the tween's desired value to that speed, with 0 as the remaining argument. The computed value is used directly.
    pub fn construct(this: &dyn TrainCarClass) {
        Vehicle::construct(this.as_vehicle_class());
        let (lo, hi) = with_tuning_params(|p| (p.ints_1c8[0].cast_signed(), p.ints_1c8[1].cast_signed()));
        let r = with_s_random(|r| r.random_sint32_range_uniform(lo, hi));
        let speed = (r.to_f32_lossy()) * SPEED_SCALE;
        let a = this.automaton();
        a.put_default_speed(speed);
        let mut t = a.rd(|s| s.speed_tween);
        tween_set_desired(&mut t, speed, 0.0);
        a.put_speed_tween(t);
    }

    /// Initialises the car. An occupant that is already initialised returns true at once.
    /// Otherwise runs the vehicle's `init`, raises the automata flags, and sets the tunnel-fade flag when the occupant is in group 0x4217, or else 0x4208.
    /// Returns the vehicle's `init` result.
    pub fn init(this: &dyn TrainCarClass) -> bool {
        Self::init_with(this)
    }

    /// [`TrainCar::init`] over [`TrainCarCalls`].
    pub fn init_with<H: TrainCarCalls + ?Sized>(h: &H) -> bool {
        if h.tcc_occupant_is_initialized() {
            return true;
        }
        let r = h.tcc_vehicle_init();
        for f in INIT_FLAGS {
            h.tcc_set_automata_flag(f, true);
        }
        let fade = h.tcc_occupant_is_group(TUNNEL_FADE_GROUPS[0]) || h.tcc_occupant_is_group(TUNNEL_FADE_GROUPS[1]);
        h.tcc_put_f421(u8::from(fade));
        r
    }

    /// Sets the car's path. Runs the vehicle's `set_path` first.
    /// Then, for a tunnel-fading car on an underground occupant, reads the zipper piece type and sets the opacity: type 2 gets 1.0 with fade 0.1, any other type gets 0.0 with fade 0.6.
    /// Releases the queried face afterwards. Returns the vehicle's `set_path` result.
    pub fn set_path(
        this: &dyn TrainCarClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        b: bool,
    ) -> bool {
        Self::set_path_with(this, occ, key, path, b)
    }

    /// [`TrainCar::set_path`] over [`TrainCarCalls`].
    pub fn set_path_with<H: TrainCarCalls + ?Sized>(
        h: &H,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        b: bool,
    ) -> bool {
        let r = h.tcc_vehicle_set_path(occ, key, path, b);
        if h.tcc_f421() == 0 {
            return r;
        }
        let Some(net) = h.tcc_network_occupant() else {
            return r;
        };
        let Some(u) = h.tcc_underground(&net) else {
            return r;
        };
        let mut flip = false;
        let (o, t) = if u.get_zipper_piece_type(&mut flip) == ZIPPER_TYPE_FADE_IN { OPACITY_IN } else { OPACITY_OUT };
        h.tcc_set_opacity(o, t);
        drop(u);
        r
    }

    /// Handles entering a state. Runs the vehicle's handler first.
    /// If entering a collide state (0x14) that has an effect, sets that effect's void params for this car.
    /// If there is a leader that is also crashed (behavior 0x14) and whose state has an effect, sets params for the leader too.
    /// For the engine, handles a null collision at the origin. Returns the vehicle handler's result.
    pub fn handle_enter_state(this: &dyn TrainCarClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        Self::handle_enter_state_with(this, s)
    }

    /// [`TrainCar::handle_enter_state`] over [`TrainCarCalls`].
    pub fn handle_enter_state_with<H: TrainCarCalls + ?Sized>(h: &H, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        let r = h.tcc_vehicle_handle_enter_state(s);
        let Some(st) = s else {
            return r;
        };
        if st.borrow().base().qword_8.trunc::<u32>() != STATE_COLLIDE {
            return r;
        }
        let Some(effect) = collide_effect(st) else {
            return r;
        };
        let own = h.tcc_as_occupant_ptr();
        effect.set_void_params(VisualEffectParamType(PARAM_OWN_OCCUPANT), &[own]);
        if h.tcc_has_leader()
            && h.tcc_leader_get_behavior() == STATE_COLLIDE
            && let Some(ls) = h.tcc_leader_get_state()
            && collide_effect(&ls).is_some()
        {
            let lo = h.tcc_leader_as_occupant_ptr();
            effect.set_void_params(VisualEffectParamType(PARAM_LEADER_OCCUPANT), &[lo]);
        }
        if !h.tcc_is_engine() {
            return r;
        }
        h.tcc_handle_collision(&Vector3 { x: 0.0, y: 0.0, z: 0.0 });
        r
    }
}

// ---- Train -------------------------------------------------------------------------------

/// The train: the car base plus its train-only fields.
/// Plain-data state of [`Train`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrainState {
    /// The desired number of cars. The field is 32 bits wide: `SetDesiredNumCars` stores the byte
    /// zero-extended, Read takes the whole 32 bits, and `AddCarAtEnd`, Write and `DoAnimationTick` read
    /// the full value. `GetDesiredNumCars` and `SetPath` take only the low byte.
    pub desired_num_cars: u32,
    /// The car type. Set at init from the occupant group; `AddCarAtEnd` spawns it.
    pub car_type: u32,
    /// The tail's position when last recorded; (-1, -1, -1) until then.
    pub tail_position: Vector3,
    /// The tail's path key at that time.
    pub tail_path_key: u32,
    /// The timer for the removal draw in `DoAnimationTick`.
    pub removal_timer: f32,
    /// The measure the cars are wobbled by in `DoAnimationTick`. Player drive only.
    pub wobble_measure: f32,
    /// Whether the train is bouncing. Player drive only.
    pub bouncing_flag: u8,
}

impl Default for TrainState {
    fn default() -> Self {
        TrainState {
            desired_num_cars: 0,
            car_type: 0,
            tail_position: Vector3 { x: -1.0, y: -1.0, z: -1.0 },
            tail_path_key: 0,
            removal_timer: 0.0,
            wobble_measure: 0.0,
            bouncing_flag: 0,
        }
    }
}

plain_state_accessors!(Train, st, {
    desired_num_cars / put_desired_num_cars: u32,
    car_type / put_car_type: u32,
    tail_position / put_tail_position: Vector3,
    tail_path_key / put_tail_path_key: u32,
    removal_timer / put_removal_timer: f32,
    wobble_measure / put_wobble_measure: f32,
    bouncing_flag / put_bouncing_flag: u8,
});

pub struct Train {
    /// The car base, which comes first in the struct.
    pub car: TrainCar,
    /// The plain-data members (car counts, tail bookkeeping, wobble and bounce state).
    pub(crate) st: RefCell<TrainState>,
    /// The cars, in order, each held by a reference.
    pub cars: RefCell<Vec<Rc<dyn TrainCarClass>>>,
    /// The network occupant under the tail at that time, held by a reference.
    pub tail_network_occupant: RefCell<Option<Rc<dyn NetworkOccupantInterface>>>,
}

/// Class slots the train adds on top of the car trait (slots 199 to 206). Defaults are the train's bodies.
/// Methods marked with a todo are to be ported in a later step.
pub trait TrainClass: TrainCarClass {
    /// The embedded class.
    fn train(&self) -> &Train;
    /// The object as this trait (for the default bodies).
    fn as_train_class(&self) -> &dyn TrainClass;
    /// Chooses a random path for the occupant and key. `handle_exit_network` calls this through the class.
    fn choose_random_path(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32) -> bool {
        self.traffic().choose_random_path(self.as_traffic_class(), occ, key)
    }
    /// Returns the automata manager as the interface that offers `create_automaton`, which the add-car path calls.
    /// The traffic automaton's ops type does not offer it, so the default takes the city's vehicle manager.
    fn get_traffic_automata_manager_iface(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        ctx().city().get_vehicle_manager()
    }
    /// Sets the current number of cars on the train.
    fn set_num_cars(&self, n: u8) {
        Train::set_num_cars(self.as_train_class(), n);
    }
    /// Sets the number of cars the train should have.
    fn set_desired_num_cars(&self, n: u8) {
        Train::set_desired_num_cars(self.as_train_class(), n);
    }
    /// Returns the desired car count: the low byte of the stored value, zero-extended to u32.
    fn get_desired_num_cars(&self) -> u32 {
        u32::from(self.train().desired_num_cars().trunc::<u8>())
    }
    /// Returns the number of cars in the train.
    fn get_num_cars(&self) -> u8 {
        Train::get_num_cars(self.as_train_class())
    }
    /// Advances the cars that follow the engine by the given time step.
    fn tick_following_cars(&self, dt: f32) {
        Train::tick_following_cars(self.as_train_class(), dt);
    }
    /// Adds one car at the end of the train and returns whether that succeeded.
    fn add_car_at_end(&self) -> bool {
        Train::add_car_at_end(self.as_train_class())
    }
}

impl Train {
    /// Creates a train around the given car base with no cars and no tail occupant.
    /// The path anchor starts at (-1, -1, -1) to mark it as unset. Fields that Init sets start at 0 until then.
    pub fn new(car: TrainCar) -> Self {
        Train {
            car,
            st: RefCell::new(TrainState::default()),
            cars: RefCell::new(Vec::new()),
            tail_network_occupant: RefCell::new(None),
        }
    }

    /// Initializes a train. If it is already initialized (the occupant reports `IsInitialized`), returns true immediately.
    /// Otherwise it runs the train-car initialization, clears automata flag `0x1000_0000`, and picks a default speed. The speed is a uniform random value between the tuning minimum and maximum, each divided by 3600, and is applied as the desired speed with a tween of 0.
    /// The car type is taken from the first occupant group the object belongs to (0x4216, 0x4215, 0x4217, 0x422c, 0x422e).
    /// The number of cars is `lo + RandomUint32Uniform(hi - lo)` and is passed to `SetDesiredNumCars`. The tuning bytes for `lo` and `hi` depend on the type: one pair for 0x4203, another pair for any other type, and no cars for type 0.
    /// Two internal fields are reset to 0. Returns the result of the train-car initialization.
    pub fn init(this: &dyn TrainClass) -> bool {
        if occupant_is_initialized(this) {
            return true;
        }
        let r = TrainCar::init(this.as_train_car_class());
        this.set_automata_flag(FLAG_TRAILER, false);
        let (lo, hi) = with_tuning_params(|p| (p.ints_1c8[0], p.ints_1c8[1]));
        let lo = (lo.to_f32_lossy()) * SPEED_SCALE;
        let hi = (hi.to_f32_lossy()) * SPEED_SCALE;
        let speed = with_s_random(|r| r.random_double_range_uniform(f64::from(lo), f64::from(hi))).to_f32_lossy();
        let a = this.automaton();
        a.put_default_speed(speed);
        let mut tw = a.rd(|s| s.speed_tween);
        tween_set_desired(&mut tw, speed, 0.0);
        a.put_speed_tween(tw);
        let t = this.train();
        for (group, ty) in TRAIN_GROUPS {
            if occupant_is_group(this, group) {
                t.put_car_type(ty);
                break;
            }
        }
        let ty = t.car_type();
        if ty != 0 {
            let (lo, hi) = with_tuning_params(|p| {
                if ty == CAR_TYPE_4203 { (p.bytes_1c0[2], p.bytes_1c0[3]) } else { (p.bytes_1c0[4], p.bytes_1c0[5]) }
            });
            let lo = u32::from(lo);
            let n = with_s_random(|r| r.random_uint32_uniform(u32::from(hi).wrapping_sub(lo)));
            this.set_desired_num_cars(lo.wrapping_add(n).trunc::<u8>());
        }
        t.put_wobble_measure(0.0);
        t.put_bouncing_flag(0);
        r
    }

    /// Does nothing without a traffic network. Otherwise it takes the cell of the node's occupant and marks this train in that cell, or unmarks it when mark is false.
    /// The train is handed to the map through its traffic-automaton interface ([`crate::traffic_automata::traffic_ops`]).
    pub fn mark_train_in_cell(this: &dyn TrainClass, occupant: Option<&Rc<dyn NetworkOccupantInterface>>, mark: bool) {
        let Some(map) = ctx().try_traffic_network_map() else {
            return;
        };
        let (mut x, mut z) = (0u32, 0u32);
        occupant.expect("tPathNode without occupant: the original dereferences null").get_occupied_cell(&mut x, &mut z);
        let me = this
            .me_automaton()
            .and_then(|a| crate::traffic_automata::traffic_ops(&a))
            .expect("cSC4Train is a cSC4TrafficAutomaton");
        if mark {
            map.mark_train_in_cell(&me, x.cast_signed(), z.cast_signed());
        } else {
            map.unmark_train_in_cell(&me, x.cast_signed(), z.cast_signed());
        }
    }

    /// Unmarks every lookahead node and path-history node from the train's cells, then shuts down the vehicle base.
    /// Releases the tail occupant, then removes and releases each car and empties the list. Returns the vehicle base's result.
    pub fn shutdown(this: &dyn TrainClass) -> bool {
        let look: Vec<_> = this.traffic().lookahead.borrow().iter().map(|n| n.occupant.clone()).collect();
        for occ in &look {
            Self::mark_train_in_cell(this, occ.as_ref(), false);
        }
        let hist: Vec<_> = this.vehicle().path_history.borrow().iter().map(|n| n.occupant.clone()).collect();
        for occ in &hist {
            Self::mark_train_in_cell(this, occ.as_ref(), false);
        }
        let r = Vehicle::shutdown(this.as_vehicle_class());
        let t = this.train();
        let old = t.tail_network_occupant.borrow_mut().take();
        drop(old);
        let cars: Vec<_> = t.cars.borrow().clone();
        for car in &cars {
            car.remove(false);
        }
        t.cars.borrow_mut().clear();
        r
    }

    /// Runs the vehicle base's animation tick first.
    /// While the anchor position is unset (negative x or z), records the tail position, its network occupant (held by reference) and its path key. The tail is the last car, or the engine if there are none.
    /// If there are fewer cars than desired, adds a car at the end.
    /// If the behaviour is not 20, advances the following cars.
    /// With flag 0x20 and a speed modifier above 0.01, the timer grows by dt times 0.001. Once it reaches 10, a random draw up to 0x7ffffffe removes the train. Without the flag the timer is reset to 0.
    /// In player drive with the wobble parameter not 0, the first matching group's player-drive parameters cause a wobble when their threshold is above that parameter. Each object gets a random tilt within a limit scaled by the wobble measure, rotated about the z axis, then set back.
    /// Each car starts from an identity transform when the previous one did not. Then the ghost model is updated. Returns the base's result.
    pub fn do_animation_tick(this: &dyn TrainClass, ticks: u32, dt: f32) -> bool {
        let r = Vehicle::do_animation_tick(this.as_vehicle_class(), ticks, dt);
        let t = this.train();
        let e = t.tail_position();
        if e.x < 0.0 || e.z < 0.0 {
            let last = t.cars.borrow().last().cloned();
            let tail: &dyn TrainCarClass = match &last {
                Some(c) => &**c,
                None => this.as_train_car_class(),
            };
            let mut p = [e.x, e.y, e.z];
            tail.get_position(&mut p);
            t.put_tail_position(v3(p));
            let occ = tail.get_network_occupant();
            let old = t.tail_network_occupant.borrow().clone();
            if !same_occupant(&old, &occ) {
                let prev = std::mem::replace(&mut *t.tail_network_occupant.borrow_mut(), occ);
                drop(prev);
            }
            t.put_tail_path_key(tail.get_path_key());
        }
        if (t.desired_num_cars() as usize) > t.cars.borrow().len() {
            this.add_car_at_end();
        }
        if this.get_behavior() != BEHAVIOR_NO_FOLLOW {
            this.tick_following_cars(dt);
        }
        if this.check_automata_flag(FLAG_20) {
            if this.get_speed_modifier() > TIMER_MIN_MODIFIER {
                let timer = dt * TIMER_SCALE + t.removal_timer();
                t.put_removal_timer(timer);
                if timer >= TIMER_LIMIT {
                    let n = with_s_random(av_iface::RandomSuper::random_uint32_uniform_raw);
                    if n <= 0x7fff_fffe {
                        this.remove(false);
                    }
                }
            }
        } else {
            t.put_removal_timer(0.0);
        }
        if this.find_state(STATE_PLAYER_DRIVE).is_some() && t.wobble_measure() != 0.0 {
            let mut g = this.get_automata_group_template();
            let mut params = None;
            while let Some(gr) = g {
                if let Some(p) = crate::automata_scripts::group_player_drive_params(&gr) {
                    params = Some(p);
                    break;
                }
                g = gr.parent.borrow().clone();
            }
            if let Some(p) = params {
                // The wobble parameter from the player-drive parameters, read as float 17 after the
                // two ints.
                let (p4c, p50) = (p.f[17], p.f[18]);
                let f470 = t.wobble_measure();
                if p4c > f470 {
                    let a = (p50 * DEG_TO_RAD) * (f470 / p4c);
                    let hi = f64::from(a);
                    let lo = f64::from(-a);
                    let axis = Vector3 { x: 0.0, y: 0.0, z: 1.0 };
                    let angle = with_s_random(|r| r.random_double_range_uniform(lo, hi)).to_f32_lossy();
                    let mut tr = Transform::default();
                    transform_identity(&mut tr);
                    this.get_transform(&mut tr);
                    tr.rotate(&axis, angle);
                    this.set_transform(&tr);
                    let cars: Vec<_> = t.cars.borrow().clone();
                    for car in &cars {
                        let angle = with_s_random(|r| r.random_double_range_uniform(lo, hi)).to_f32_lossy();
                        if tr.flags != 0 {
                            let c = tr.generation.wrapping_add(1);
                            transform_identity(&mut tr);
                            tr.generation = c;
                        }
                        car.get_transform(&mut tr);
                        tr.rotate(&axis, angle);
                        car.set_transform(&tr);
                    }
                }
            }
        }
        update_ghost_model(this);
        r
    }

    /// Moves each car behind the engine along the traffic path. Returns nothing.
    /// The search walks the train's path backwards from the second-to-last point, then the path history from newest to oldest. A node without occupant, path info or path, or the end of the history, ends the search for the rest of the tick. The search state carries over from car to car.
    /// Each car gets two passes.
    /// Front pass: the search distance is half the leader's radius plus half the car's radius (the engine leads the first car). The intersection becomes the car's path position, even when none was found, in which case the last one found is used.
    /// Back pass: the distance is the car's radius. The back point is the intersection or, without one, path position minus heading times distance.
    /// The last car, when there are as many cars as desired, unmarks the cell of its network occupant from the train cells when that differs from the search's occupant.
    /// The path is set on the car. Its heading is path position minus back, or the previous heading when that is too short, or the engine's heading when that is unset or too short.
    /// The car moves to path position minus half the heading, with a normalized heading, and that heading is stored normalized. It then takes the previous car as leader, and it leads the next car.
    /// Every pass leaves the intersection as the anchor of the next search.
    /// Before the passes a car fades with the engine: its opacity follows the engine's, and it updates by dt, while the engine's opacity is below 1 and it has flag 1.
    /// A tail check in the history search has no effect, so it is omitted.
    pub fn tick_following_cars(this: &dyn TrainClass, dt: f32) {
        let net = ctx().city().get_traffic_network();
        let tr = this.traffic();
        let zero = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let mut path: Option<PathInfoPath> = tr.path.borrow().clone();
        // -0x80 the point under test, -0xa0 the one before it, -0x70 the anchor, -0x60 the result.
        let mut cur = zero;
        let mut prev_pt = zero;
        let mut out = zero;
        // The history reverse iterator as the index of its base: `rend()` (= begin) at first.
        let mut base: usize = 0;
        let opacity = this.get_opacity();
        let mut occ = tr.network_occupant.borrow().clone();
        let mut key = tr.rd(|s| s.path_key);
        let mut idx: u32 = 0;
        let mut has_path = false;
        if let Some(p) = &path
            && let Some(last_point) = p.points.last()
        {
            prev_pt = *last_point;
            idx = (p.points.len().trunc::<u32>()).wrapping_sub(2);
            has_path = true;
        }
        let t = this.train();
        let last = t.cars.borrow().last().cloned();
        let mut anchor = this.train_car().back_position();
        let eps = KF_AUTOMATON_ORIENTATION_EPSILON;
        let mut front = true;
        let mut leader: Option<Rc<dyn TrainCarClass>> = None;
        let mut i = 0usize;
        loop {
            let car = t.cars.borrow().get(i).cloned();
            let Some(car) = car else { break };
            if 1.0f32 > opacity && this.check_automata_flag(1) {
                car.set_opacity(opacity, FADE_RATE);
                car.update_opacity(dt);
            }
            let d = if front {
                let lr = match &leader {
                    Some(l) => l.get_radius(),
                    None => this.get_radius(),
                };
                let h = lr * HALF;
                car.get_radius() * HALF + h
            } else {
                car.get_radius()
            };
            let mut found = false;
            if has_path {
                loop {
                    if let Some(p) = &path
                        && (idx as usize) < p.points.len()
                    {
                        cur = p.points[idx as usize];
                        found =
                            Vehicle::find_path_intersection(&cur, &prev_pt, &anchor, d, &mut out, INTERSECT_MIN_COS);
                    }
                    if found {
                        break;
                    }
                    if idx != 0 {
                        idx -= 1;
                        prev_pt = cur;
                        continue;
                    }
                    let node = {
                        let hist = this.vehicle().path_history.borrow();
                        base = if base == 0 { hist.len() } else { base - 1 };
                        if base == 0 { None } else { Some(hist[base - 1].clone()) }
                    };
                    let Some(node) = node else {
                        idx = 0;
                        has_path = false;
                        break;
                    };
                    let Some(o) = node.occupant else {
                        idx = 0;
                        has_path = false;
                        break;
                    };
                    let Some(pi) = o.get_path_info() else {
                        idx = 0;
                        has_path = false;
                        break;
                    };
                    let Some(p) = pi.get_path_by_key(node.key, None) else {
                        idx = 0;
                        has_path = false;
                        path = None;
                        break;
                    };
                    idx = (p.points.len().trunc::<u32>()).wrapping_sub(2);
                    key = node.key;
                    path = Some(p);
                    occ = Some(o);
                    prev_pt = cur;
                }
            }
            if front {
                car.vehicle().put_path_pos(out);
            } else {
                let back = if found {
                    out
                } else {
                    let pp = car.vehicle().path_pos();
                    let h = car.automaton().orientation.get();
                    Vector3 { x: pp.x - h.x * d, y: pp.y - h.y * d, z: pp.z - d * h.z }
                };
                car.train_car().put_back_position(back);
                let is_last = last.as_ref().is_some_and(|l| Rc::ptr_eq(l, &car));
                if is_last && t.cars.borrow().len() == t.desired_num_cars() as usize {
                    let o = car.get_network_occupant();
                    if !same_occupant(&o, &occ)
                        && let Some(o) = o
                    {
                        let (mut x, mut z) = (0u32, 0u32);
                        o.get_occupied_cell(&mut x, &mut z);
                        let me = this
                            .me_automaton()
                            .and_then(|a| crate::traffic_automata::traffic_ops(&a))
                            .expect("cSC4Train is a cSC4TrafficAutomaton");
                        net.as_ref().expect("GetTrafficNetwork (the original does not test)").unmark_train_in_cell(
                            &me,
                            x.cast_signed(),
                            z.cast_signed(),
                        );
                    }
                }
                car.set_path(occ.as_ref(), key, path.as_ref(), true);
                let pp = car.vehicle().path_pos();
                let b = car.train_car().back_position();
                let (mut hx, mut hy, mut hz) = (pp.x - b.x, pp.y - b.y, pp.z - b.z);
                if eps > ((hx * hx + hy * hy) + hz * hz).sqrt() {
                    let po = car.vehicle().prev_orient();
                    (hx, hy, hz) = (po.x, po.y, po.z);
                    if is_uninit(&po) || eps > ((hx * hx + hy * hy) + hz * hz).sqrt() {
                        let f = this.automaton().orientation.get();
                        (hx, hy, hz) = (f.x, f.y, f.z);
                    }
                }
                let mid = [pp.x - hx * HALF, pp.y - hy * HALF, pp.z - hz * HALF];
                let inv = 1.0f32 / ((hx * hx + hy * hy) + hz * hz).sqrt();
                let h = [hx * inv, hy * inv, inv * hz];
                car.move_to(Some(&mid), Some(&h));
                car.vehicle().put_prev_orient(v3(h));
                let lead = match &leader {
                    Some(l) => l.me_automaton(),
                    None => this.me_automaton(),
                };
                car.set_leader(lead.as_ref());
                leader = Some(car.clone());
                i += 1;
            }
            front = !front;
            anchor = out;
        }
    }

    /// Advances the train along its path by speed times modifier times dt. Returns true while it is moving or has reached its destination.
    /// On a special route with no route data left and flag 0x20, it returns true once the destination is reached.
    /// The step is limited by the safe distance. If that is under 16, the train takes the leader's speed (set to 0.5).
    /// A positive move restarts from the anchor if the path position has a negative component, then interpolates along the path. Off the path it sets flag 4 and sends callback 4, 0.
    /// On the path it finds the back point at the back distance, sets the heading from the path position minus that back point (or the previous heading when short, or none if still unset or short), moves the train to the new point minus half the heading, stores the normalized heading and anchor, and clears flag 0x20. Returns true.
    /// A move of 0 or less sets flag 0x20 and the speed to 0. If the move is below minus the radius, the train is removed unless flag 0x40 is set. The function returns false when it removed the train, and true otherwise.
    pub fn do_path_tick(this: &dyn TrainClass, dt: f32) -> bool {
        let _ = ctx().city().get_traffic_network();
        let speed = this.get_current_speed();
        let modifier = this.get_speed_modifier();
        let a = this.automaton();
        a.put_actual_speed(speed);
        if Automaton::get_special_route_flag(this.as_class())
            && this.traffic().route_info.borrow().is_empty()
            && this.check_automata_flag(FLAG_20)
        {
            this.handle_reached_route_destination();
            return true;
        }
        let step = speed * modifier * dt;
        this.update_collision();
        let safe = this.get_safe_distance();
        if SAFE_CAP > safe {
            let leader = a.leader.borrow().clone();
            if let Some(l) = leader {
                let ls = l.get_current_speed();
                this.set_speed(ls, HALF);
            }
        }
        let mv = if step < safe { step } else { safe };
        if mv > 0.0 {
            let v = this.vehicle();
            let pp = v.path_pos();
            if pp.x < 0.0 || pp.y < 0.0 || pp.z < 0.0 {
                v.put_path_pos(a.position.get());
            }
            let mut out = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            let start = v.path_pos();
            let points = this.traffic().path.borrow().as_ref().map(|p| p.points.clone());
            let tr = this.traffic();
            let mut remaining = v.trailer_distance();
            let ok = tr.interpolate_along_path(
                this.as_traffic_class(),
                mv,
                &start,
                &mut out,
                Some(&tr.path_index),
                points.as_deref(),
                Some(&mut remaining),
            );
            v.put_trailer_distance(remaining);
            if ok {
                let tc = this.train_car();
                let mut back = tc.back_position();
                {
                    let hist = v.path_history.borrow();
                    this.find_back_position(&out, &mut back, a.rd(|s| s.radius), &hist);
                }
                tc.put_back_position(back);
                let pp = v.path_pos();
                let mut x = pp.x - back.x;
                let mut z = pp.z - back.z;
                let mut y = pp.y - back.y;
                let len = (z * z + (x * x + y * y)).sqrt();
                let eps = KF_AUTOMATON_ORIENTATION_EPSILON;
                let mut go = true;
                if eps > len {
                    let po = v.prev_orient();
                    x = po.x;
                    y = po.y;
                    z = po.z;
                    go = !is_uninit(&po) && !(eps > ((x * x + y * y) + z * z).sqrt());
                }
                if go {
                    let mid = Vector3 { x: out.x - x * HALF, y: out.y - y * HALF, z: out.z - HALF * z };
                    a.destination.set(mid);
                    let l = ((x * x + y * y) + z * z).sqrt();
                    let inv = 1.0f32 / l;
                    let h = [x * inv, y * inv, inv * z];
                    let m = [mid.x, mid.y, mid.z];
                    this.move_to(Some(&m), Some(&h));
                    v.put_prev_orient(v3(h));
                    v.put_path_pos(out);
                    this.set_automata_flag(FLAG_20, false);
                }
            } else {
                this.set_automata_flag(FLAG_STUCK, true);
                this.send_callback_msg(4, 0);
            }
            return true;
        }
        this.set_automata_flag(FLAG_20, true);
        a.put_actual_speed(0.0);
        let r = this.get_radius();
        if -r > mv {
            if this.check_automata_flag(FLAG_40) {
                return true;
            }
            this.remove(false);
            return false;
        }
        true
    }

    /// Snaps the train onto the traffic path at its current position. Returns false when there is no traffic network, no occupant at the cell, or no path info for it.
    /// The path type is 4 when the flag byte is set. Otherwise it is 6 for groups 0x422d and 0x422c, 7 for 0x422f, 7 for 0x422e, and 3 for anything else.
    /// Without flag 0x4000 and with a controller, a direction vector longer than 1e-5 is normalized and the edge is picked from it. Otherwise the edge is 0xff.
    /// It finds the best path. If none exists, returns false. Otherwise it sets the path, empties the path history, and places the path index and position at the last point, with heading last minus first (not normalized).
    /// It finds the back point at the back distance. The heading is position minus back. If that fails, the direction from the previous point (normalized) is used, and back is position minus that times the distance.
    /// It moves the train to position minus half the unnormalized heading, with a normalized heading. Returns true.
    pub fn snap_to_path(this: &dyn TrainClass) -> bool {
        let city = ctx().city();
        let net = city.get_traffic_network();
        let _ = this.get_traffic_automata_manager();
        let a = this.automaton();
        let pos = a.position.get();
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(pos.x, pos.z, &mut cx, &mut cz);
        let Some(occ) = net.expect("GetTrafficNetwork (the original does not test)").find_network_occupant(cx, cz)
        else {
            return false;
        };
        let Some(pi) = occ.get_path_info() else {
            return false;
        };
        let ty = if this.train_car().fades_in_tunnels() != 0 {
            4
        } else if occupant_is_group(this, 0x422d) || occupant_is_group(this, 0x422c) {
            6
        } else if occupant_is_group(this, 0x422f) {
            7
        } else {
            u32::from(occupant_is_group(this, 0x422e)) * 4 + 3
        };
        let mut edge: u8 = 0xff;
        if !this.check_automata_flag(FLAG_4000) && a.controller.borrow().is_some() {
            let v = a.rd(|s| s.attraction_vector);
            let len = ((v.x * v.x + v.y * v.y) + v.z * v.z).sqrt();
            if len > KF_AUTOMATON_ORIENTATION_EPSILON {
                let inv = 1.0f32 / len;
                let n = Vector3 { x: v.x * inv, y: v.y * inv, z: v.z * inv };
                a.put_attraction_vector(n);
                this.get_edge_from_vector(&occ, &n, &mut edge, true);
            }
        }
        // -0x4c is not initialized by the original; GetBestPath writes it.
        let mut key = 0u32;
        let Some(best) = pi.get_best_path(PathInfoPathType(ty), 0xff, edge, &a.position.get(), Some(&mut key), None)
        else {
            return false;
        };
        this.set_path(Some(&occ), key, Some(&best), true);
        this.vehicle().path_history.borrow_mut().clear();
        let tr = this.traffic();
        let points = tr.path.borrow().as_ref().expect("SnapToPath: +0x328 after SetPath").points.clone();
        let idx = (points.len().trunc::<i32>()).wrapping_sub(1);
        tr.path_index.set(idx);
        let v = this.vehicle();
        let pp = points[idx.wrap::<usize>()];
        v.put_path_pos(pp);
        let p0 = points[0];
        a.orientation.set(Vector3 { x: pp.x - p0.x, y: pp.y - p0.y, z: pp.z - p0.z });
        let tc = this.train_car();
        let mut back = tc.back_position();
        let ok = {
            let hist = v.path_history.borrow();
            this.find_back_position(&pp, &mut back, a.rd(|s| s.radius), &hist)
        };
        tc.put_back_position(back);
        let pp = v.path_pos();
        let (mid, h);
        if ok {
            let b = tc.back_position();
            let (dx, dy, dz) = (pp.x - b.x, pp.y - b.y, pp.z - b.z);
            mid = [pp.x - dx * HALF, pp.y - dy * HALF, pp.z - dz * HALF];
            let inv = 1.0f32 / ((dx * dx + dy * dy) + dz * dz).sqrt();
            h = [dx * inv, dy * inv, inv * dz];
        } else {
            let q = points[(tr.path_index.get() - 1).wrap::<usize>()];
            let (ex, ey, ez) = (pp.x - q.x, pp.y - q.y, pp.z - q.z);
            let inv = 1.0f32 / ((ex * ex + ey * ey) + ez * ez).sqrt();
            h = [ex * inv, ey * inv, inv * ez];
            let fb0 = a.rd(|s| s.radius);
            let (bx, by, bz) = (h[0] * fb0, h[1] * fb0, h[2] * fb0);
            tc.put_back_position(Vector3 { x: pp.x - bx, y: pp.y - by, z: pp.z - bz });
            mid = [pp.x - bx * HALF, pp.y - by * HALF, pp.z - bz * HALF];
        }
        this.move_to(Some(&mid), Some(&h));
        true
    }

    /// Saves the path history with room for twice the desired car count, then sets the path on the base car.
    pub fn set_path(
        this: &dyn TrainClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        b: bool,
    ) -> bool {
        let n = (this.train().desired_num_cars().trunc::<u8>()) << 1;
        {
            let mut hist = this.vehicle().path_history.borrow_mut();
            this.save_path_history(&mut hist, n);
        }
        TrainCar::set_path(this.as_train_car_class(), occ, key, path, b)
    }

    /// Starts a trip on the given occupant and key. If the occupant's cell has a rail accident, an accident is created there (radius 2, 20000) and a message with the cell coordinates is posted.
    /// Calls the automaton's `StartTrip`. Returns its answer when that fails, or when the train has a path and flag 0x2000 is set.
    /// When not continuing, the path index is points minus 2 and the path position is the last point. When continuing with a positive remainder, the remainder is the smaller of itself and the safe distance, and the path is interpolated from its first point to the path position. Otherwise the point is snapped to the path.
    /// It finds the back point at the back distance. A NaN back point falls back to the path direction (last minus first, normalized, times the distance) from the last point.
    /// It moves the train to path position minus half d, with d normalized, or null when d is not longer than the epsilon. The heading is set to d and flag 0x20 is cleared.
    pub fn start_trip(
        this: &dyn TrainClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        b: bool,
    ) -> bool {
        let o = occ.expect("StartTrip without occupant: the original dereferences null");
        let (mut x, mut z) = (0u32, 0u32);
        o.get_occupied_cell(&mut x, &mut z);
        let sim = ctx().traffic_sim();
        if sim.check_rail_accident(x.cast_signed(), z.cast_signed()) {
            create_accident(this, 2, 20000);
            if let Some(ms) = ms2() {
                ms.post(&msg::RailAccident { data1: x, data2: z }, false);
            }
        }
        let ok = traffic_start_trip(this, occ, key, b);
        let tr = this.traffic();
        let points = tr.path.borrow().as_ref().map(|p| p.points.clone());
        let Some(points) = points else {
            return ok;
        };
        // A path emptied by a demolished network leaves nothing to place the train on.
        if points.is_empty() {
            return ok;
        }
        if !ok || this.check_automata_flag(FLAG_OFF_ROAD) {
            return ok;
        }
        let v = this.vehicle();
        if b {
            let rem = v.trailer_distance();
            if rem > 0.0 {
                let safe = this.get_safe_distance();
                let d = if rem < safe { rem } else { safe };
                v.put_trailer_distance(d);
                let start = points[0];
                let mut out = v.path_pos();
                let mut remaining = d;
                tr.interpolate_along_path(
                    this.as_traffic_class(),
                    d,
                    &start,
                    &mut out,
                    Some(&tr.path_index),
                    Some(&points),
                    Some(&mut remaining),
                );
                v.put_path_pos(out);
                v.put_trailer_distance(remaining);
            } else {
                let info = tr.path_info.borrow().clone();
                if let Some(info) = info {
                    let mut p = v.path_pos();
                    info.snap_point_to_path(&mut p, Some(&points));
                    v.put_path_pos(p);
                }
            }
        } else {
            tr.path_index.set((points.len().trunc::<i32>()).wrapping_sub(2));
            v.put_path_pos(*points.last().expect("empty path"));
        }
        let a = this.automaton();
        let tc = this.train_car();
        let mut back = tc.back_position();
        {
            let hist = v.path_history.borrow();
            this.find_back_position(&v.path_pos(), &mut back, a.rd(|s| s.radius), &hist);
        }
        tc.put_back_position(back);
        let (dx, dy, dz, px, py, pz);
        if back.x.is_nan() || back.y.is_nan() || back.z.is_nan() {
            let last = *points.last().expect("empty path");
            v.put_path_pos(last);
            let p0 = points[0];
            let ex = last.x - p0.x;
            let ez = last.z - p0.z;
            let ey = last.y - p0.y;
            let inv = 1.0f32 / ((ex * ex + ey * ey) + ez * ez).sqrt();
            let (nx, ny, nz) = (ex * inv, inv * ey, inv * ez);
            let fb0 = a.rd(|s| s.radius);
            dx = nx * fb0;
            dy = fb0 * ny;
            dz = fb0 * nz;
            (px, py, pz) = (last.x, last.y, last.z);
        } else {
            let pp = v.path_pos();
            dx = pp.x - back.x;
            dy = pp.y - back.y;
            dz = pp.z - back.z;
            (px, py, pz) = (pp.x, pp.y, pp.z);
        }
        let mid = Vector3 { x: px - dx * HALF, y: py - dy * HALF, z: pz - dz * HALF };
        a.destination.set(mid);
        let len = (dz * dz + (dx * dx + dy * dy)).sqrt();
        let m = [mid.x, mid.y, mid.z];
        let h = if len > KF_AUTOMATON_ORIENTATION_EPSILON {
            let inv = 1.0f32 / len;
            let h = [dx * inv, dy * inv, inv * dz];
            this.move_to(Some(&m), Some(&h));
            h
        } else {
            this.move_to(Some(&m), None);
            [dx, dy, dz]
        };
        v.put_prev_orient(v3(h));
        this.set_automata_flag(FLAG_20, false);
        ok
    }

    /// Chooses a new destination through the automaton. If there are desired cars and lookahead nodes remain, it marks the train's cells.
    /// Only the newest lookahead node is marked when there was one before the call. Otherwise every lookahead node and every path-history node is marked.
    pub fn choose_new_destination(this: &dyn TrainClass) -> bool {
        let before = this.traffic().lookahead.borrow().len();
        let r = TrafficAutomaton::choose_new_destination(this.as_traffic_class());
        if this.train().desired_num_cars() == 0 || this.traffic().lookahead.borrow().is_empty() {
            return r;
        }
        if before != 0 {
            let occ = this.traffic().lookahead.borrow().back().and_then(|n| n.occupant.clone());
            Self::mark_train_in_cell(this, occ.as_ref(), true);
            return r;
        }
        let look: Vec<_> = this.traffic().lookahead.borrow().iter().map(|n| n.occupant.clone()).collect();
        for occ in &look {
            Self::mark_train_in_cell(this, occ.as_ref(), true);
        }
        let hist: Vec<_> = this.vehicle().path_history.borrow().iter().map(|n| n.occupant.clone()).collect();
        for occ in &hist {
            Self::mark_train_in_cell(this, occ.as_ref(), true);
        }
        r
    }

    /// Runs the base enter-state handling. A player-drive (0x10) or 0x1e state is pushed onto every car whose behaviour differs from it.
    /// In player drive, a counter is reset to 0. If the car has a group, a second value is set from the first player-drive parameter found walking up the parent groups, defaulting to 1.0.
    pub fn handle_enter_state(this: &dyn TrainClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        let r = TrainCar::handle_enter_state(this.as_train_car_class(), s);
        let Some(st) = s else {
            return r;
        };
        let id = st.borrow().base().qword_8.trunc::<u32>();
        if id == STATE_PLAYER_DRIVE || id == STATE_1E {
            let cars: Vec<_> = this.train().cars.borrow().clone();
            for car in &cars {
                if car.get_behavior() != id {
                    car.push_state(id, None, -1.0, false, 0, 0, None);
                }
            }
        }
        if id != STATE_PLAYER_DRIVE {
            return r;
        }
        player_drive_set_f40(st, 0);
        let Some(mut g) = this.get_automata_group_template() else {
            return r;
        };
        let f44 = loop {
            if let Some(p) = crate::automata_scripts::group_player_drive_params(&g) {
                break p.f[0];
            }
            let parent = g.parent.borrow().clone();
            match parent {
                Some(pg) => g = pg,
                None => break 1.0,
            }
        };
        player_drive_set_f44(st, f44);
        r
    }

    /// Leaving state 0x1e pops it from every car currently in it. Then runs the automaton's exit handling.
    pub fn handle_exit_state(this: &dyn TrainClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        if let Some(st) = s {
            let id = st.borrow().base().qword_8.trunc::<u32>();
            if id == STATE_1E {
                let cars: Vec<_> = this.train().cars.borrow().clone();
                for car in &cars {
                    if car.get_behavior() == id {
                        car.pop_state();
                    }
                }
            }
        }
        TrafficAutomaton::handle_exit_state(this.as_traffic_class(), s)
    }
}

// ---- R-O1-01: TrainCar glue, Train collisions and player drive ---------------------

/// The car's class and interface IDs both resolve to this object.
pub const CLSID_TRAIN_CAR: u32 = 0x4a41_6254;
/// A block of exactly this size comes from and returns to a dedicated pool. Other sizes use the global heap.
/// Unlike the original game, the port allocates through Rc and has no pool. The size is kept for reference.
pub const TRAIN_CAR_ALLOC_SIZE: usize = 1072;
/// Behaviour pushed when a car collides, with a state time of 20000.0.
const BEHAVIOR_CRASH: u32 = 0x14;
const CRASH_TIME: f32 = 20000.0;
/// Random heading push applied to each car on collision.
const CRASH_PUSH: f32 = 0.25;
/// A train derails when the 5th car's heading dot the engine's heading is under 0.05 and a random draw is under 0.1.
const DERAIL_DOT: f32 = 0.05;
const DERAIL_CHANCE: f64 = 0.100_000_001_490_116_12;
/// SetAutomataFlag(0x8000000, true) and SendCallbackMessage(11, 1) of a derail.
const FLAG_DERAILED: u32 = 0x0800_0000;
const EVENT_DERAILED: u32 = 11;
/// Milliseconds per second, used to convert player-drive commands from ms to s.
const MS_PER_S: f32 = 1000.0;
/// During a disaster the state time is raised to at least 10000.0.
const DISASTER_STATE_TIME: f32 = 10000.0;

/// Calls into base-class behaviour that lives outside this module. The real type gets them through the blanket impl below, and tests use a small stand-in.
pub trait TrainCalls {
    /// The train members: the train data, the automaton, and the car count.
    fn tc_train(&self) -> &Train;
    /// The automaton members: the heading and the current speed.
    fn tc_automaton(&self) -> &Automaton;
    /// The cars: how many, the address of car `i` (pointer identity) and its heading.
    fn tc_car_count(&self) -> usize;
    fn tc_car_addr(&self, i: usize) -> *const ();
    fn tc_car_heading(&self, i: usize) -> Vector3;
    fn tc_set_car_heading(&self, i: usize, v: Vector3);
    fn tc_set_car_fc8(&self, i: usize, v: f32);
    /// Car `i`: `GetBehavior` and `PushState` (null controller and template).
    fn tc_car_get_behavior(&self, i: usize) -> u32;
    fn tc_car_push_state(&self, i: usize, id: u32, f: f32, b: bool, aux_a: u32, aux_b: u32) -> bool;
    /// slots 59 `GetBehavior`, 52 `PushState` (null controller and template), 36 `SetSpeed`, 30
    /// `SetAutomataFlag`, 31 `CheckAutomataFlag`, 109 `SendCallbackMessage` of `this`.
    fn tc_get_behavior(&self) -> u32;
    fn tc_push_state(&self, id: u32, f: f32, b: bool, aux_a: u32, aux_b: u32) -> bool;
    fn tc_set_speed(&self, a: f32, b: f32);
    fn tc_set_automata_flag(&self, flag_id: u32, on: bool);
    fn tc_check_automata_flag(&self, flag_id: u32) -> bool;
    fn tc_send_callback_msg(&self, event: u32, event_data: u32);
    /// HandleCollision(this, pos) on `this`.
    fn tc_handle_collision_self(&self, pos: &Vector3) -> bool;
    /// Looks up the group's automata, then walks up the parents until one has player drive
    /// parameters.
    fn tc_group_drive_params(&self) -> Option<crate::automata_scripts::AutomataPlayerDriveParams>;
    /// Calls the base automaton's speed modifier directly.
    fn tc_base_get_speed_modifier(&self) -> f32;
    /// Calls the base automaton's player-drive command translation directly.
    fn tc_base_translate_player_drive_commands(&self, cmds: &mut crate::automata::PlayerDriveCommands, dt: f32)
    -> bool;
    /// Calls the base automaton's collision check directly.
    fn tc_base_should_collide(&self, other: &Rc<dyn AutomatonInterface>) -> bool;
    /// Whether the train has a network occupant.
    /// Returns the tuning values for the 0x1b4 to 0x1b8 range.
    /// Sets the wobble parameter.
    fn tc_has_network_occupant(&self) -> bool;
    /// Returns two tuning parameters of the automata manager.
    fn tc_tuning_1b4_1b8(&self) -> (f32, f32);
    /// Sets the wobble parameter (a percentage) on the AEMS service.
    fn tc_aems_set_param_wobble(&self, v: f32);
    /// Draws a uniform random double from the automaton's random source.
    fn tc_random_double_uniform(&self) -> f64;
}

impl TrainCalls for dyn TrainClass + '_ {
    fn tc_train(&self) -> &Train {
        self.train()
    }
    fn tc_automaton(&self) -> &Automaton {
        self.automaton()
    }
    fn tc_car_count(&self) -> usize {
        self.train().cars.borrow().len()
    }
    fn tc_car_addr(&self, i: usize) -> *const () {
        Rc::as_ptr(&self.train().cars.borrow()[i]).cast::<()>()
    }
    fn tc_car_heading(&self, i: usize) -> Vector3 {
        self.train().cars.borrow()[i].automaton().orientation.get()
    }
    fn tc_set_car_heading(&self, i: usize, v: Vector3) {
        self.train().cars.borrow()[i].automaton().orientation.set(v);
    }
    fn tc_set_car_fc8(&self, i: usize, v: f32) {
        self.train().cars.borrow()[i].automaton().put_actual_speed(v);
    }
    fn tc_car_get_behavior(&self, i: usize) -> u32 {
        let car = self.train().cars.borrow()[i].clone();
        car.get_behavior()
    }
    fn tc_car_push_state(&self, i: usize, id: u32, f: f32, b: bool, state_index: u32, sub_index: u32) -> bool {
        let car = self.train().cars.borrow()[i].clone();
        car.push_state(id, None, f, b, state_index, sub_index, None)
    }
    fn tc_get_behavior(&self) -> u32 {
        AutomatonInterface::get_behavior(self)
    }
    fn tc_push_state(&self, id: u32, f: f32, b: bool, state_index: u32, sub_index: u32) -> bool {
        AutomatonInterface::push_state(self, id, None, f, b, state_index, sub_index, None)
    }
    fn tc_set_speed(&self, a: f32, b: f32) {
        AutomatonInterface::set_speed(self, a, b);
    }
    fn tc_set_automata_flag(&self, flag_id: u32, on: bool) {
        AutomatonInterface::set_automata_flag(self, flag_id, on);
    }
    fn tc_check_automata_flag(&self, flag_id: u32) -> bool {
        AutomatonInterface::check_automata_flag(self, flag_id)
    }
    fn tc_send_callback_msg(&self, event: u32, event_data: u32) {
        AutomatonClass::send_callback_msg(self, event, event_data);
    }
    fn tc_handle_collision_self(&self, pos: &Vector3) -> bool {
        let me = self.me_automaton();
        AutomatonInterface::handle_collision(self, me.as_ref(), pos)
    }
    fn tc_group_drive_params(&self) -> Option<crate::automata_scripts::AutomataPlayerDriveParams> {
        let mut g = self.get_automata_group_template();
        while let Some(gr) = g {
            if let Some(p) = crate::automata_scripts::group_player_drive_params(&gr) {
                return Some(p);
            }
            g = gr.parent.borrow().clone();
        }
        None
    }
    fn tc_base_get_speed_modifier(&self) -> f32 {
        Automaton::get_speed_modifier(self.as_class())
    }
    fn tc_base_translate_player_drive_commands(
        &self,
        cmds: &mut crate::automata::PlayerDriveCommands,
        dt: f32,
    ) -> bool {
        Automaton::translate_player_drive_commands(cmds, dt)
    }
    fn tc_base_should_collide(&self, other: &Rc<dyn AutomatonInterface>) -> bool {
        Automaton::should_collide(self.as_class(), Some(other))
    }
    fn tc_has_network_occupant(&self) -> bool {
        self.traffic().network_occupant.borrow().is_some()
    }
    fn tc_tuning_1b4_1b8(&self) -> (f32, f32) {
        with_tuning_params(|p| (p.floats_1a4[4], p.floats_1a4[5]))
    }
    fn tc_aems_set_param_wobble(&self, v: f32) {
        ::av_lib::sl_accessor::aems().expect("SL::AEMS() (not checked)").set_param_wobble(Percentage(v));
    }
    fn tc_random_double_uniform(&self) -> f64 {
        with_s_random(av_iface::RandomSuper::random_double_uniform)
    }
}

impl TrainCar {
    /// Headlight display is the vehicle base's behaviour.
    pub fn show_headlights(this: &dyn TrainCarClass, on: bool, fade: bool) {
        Vehicle::show_headlights(this.as_vehicle_class(), on, fade);
    }

    /// Cars do not walk the path themselves, since the engine places them. Returns true without doing anything.
    pub fn do_path_tick(_dt: f32) -> bool {
        true
    }

    /// During a disaster, the current state's time is raised to 10000.0 (the state is not null-checked). Then runs the vehicle base's collide tick.
    pub fn do_collide_tick(this: &dyn TrainCarClass, dt: f32) -> bool {
        let dl = ctx().disaster_layer();
        if dl.is_a_disaster_ongoing() {
            let st = this.get_state().expect("GetState (not checked)");
            let mut s = st.borrow_mut();
            let b = s.base_mut();
            if DISASTER_STATE_TIME > b.float_1c {
                b.float_1c = DISASTER_STATE_TIME;
            }
        }
        vehicle_do_collide_tick(this.as_vehicle_class(), dt)
    }

    /// Player-drive ticks do nothing for cars and return false.
    pub fn do_player_drive_tick(_dt: f32) -> bool {
        false
    }

    /// Writes version 2, then the vehicle base's data.
    pub fn write(this: &dyn TrainCarClass, os: &dyn OStream) -> bool {
        os.set_uint16(2);
        Vehicle::write(this.as_vehicle_class(), os)
    }

    /// Reads the version, which must be 2 (otherwise false), then the vehicle base's data.
    pub fn read(this: &dyn TrainCarClass, is: &dyn IStream) -> bool {
        let mut v: u16 = 0;
        is.get_uint16(&mut v);
        if v != 2 {
            return false;
        }
        Vehicle::read(this.as_vehicle_class(), is)
    }

    /// The car's interface ID answers with this object, adding a reference. Every other ID goes to the vehicle base.
    /// Returns true when the answer is this object's primary interface.
    pub fn query_interface_is_this(iid: u32) -> bool {
        iid == CLSID_TRAIN_CAR || Vehicle::query_interface_is_this(iid)
    }

    /// Returns the colliding automaton found by the city's automata manager within radius r, using the same lookup as the vehicle base.
    pub fn get_colliding_automaton(this: &dyn TrainCarClass, r: f32) -> Option<Rc<dyn AutomatonInterface>> {
        Vehicle::get_colliding_automaton(this.as_vehicle_class(), r)
    }

    /// Inherits the traffic automaton's handling when a network occupant is removed.
    pub fn handle_network_occupant_removed(this: &dyn TrainCarClass) {
        this.traffic().handle_network_occupant_removed(this.as_traffic_class());
    }

    /// With no leader, returns the car itself. Otherwise returns the leader's driving automaton, as a direct tail call.
    pub fn find_driving_automaton(this: &dyn TrainCarClass) -> Option<Rc<dyn AutomatonInterface>> {
        let leader = this.automaton().leader.borrow().clone();
        match leader {
            None => this.me_automaton(),
            Some(l) => l.find_driving_automaton(),
        }
    }

    /// If the car has not already crashed (behaviour not 0x14), the driving automaton handles the collision. Returns true.
    pub fn handle_collision(
        this: &dyn TrainCarClass,
        other: Option<&Rc<dyn AutomatonInterface>>,
        pos: &Vector3,
    ) -> bool {
        if this.get_behavior() != BEHAVIOR_CRASH
            && let Some(d) = this.find_driving_automaton()
        {
            d.handle_collision(other, pos);
        }
        true
    }

    /// The class ID for train cars: 0x4a416254.
    pub fn get_gzclsid() -> u32 {
        CLSID_TRAIN_CAR
    }

    /// Train cars are never engines: always false.
    pub fn is_engine() -> bool {
        false
    }

    /// Always true for train cars.
    pub fn is_train() -> bool {
        true
    }

    /// Resets the path offset field to zero (a 4-byte field).
    pub fn recalculate_path_offset(this: &dyn TrainCarClass) {
        this.traffic().put_path_offset(0.0);
    }

    /// Intersection density is always accepted: always true.
    pub fn check_intersection_density() -> bool {
        true
    }
}

/// Nothing to do here; the base vehicle's drop releases its members.
impl Drop for TrainCar {
    fn drop(&mut self) {}
}

/// Releases the tail occupant, then frees the car list without releasing the cars (shutdown already did that), then the base drops.
/// Unlike the original game, a list still holding cars drops their `Rc`s. Shutdown empties it, so the normal lifecycle sees no difference.
impl Drop for Train {
    fn drop(&mut self) {
        let tail = self.tail_network_occupant.get_mut().take();
        drop(tail);
    }
}

impl Train {
    /// Only applies in player drive. Checks the 5th car, or the last car if there are fewer than five (no check if there are none). If the dot product of that car's heading with the engine's heading is below 0.05 and a random double is below 0.1, the train derails: it receives a collision at the origin, flag 0x8000000 is set, and callback message (11, 1) is sent.
    /// Then, if a stored value is nonzero and above the threshold of the first group with player drive parameters, the wobble parameter is set to 0 and the same derail happens.
    pub fn player_drive_check_for_derail(this: &dyn TrainClass) {
        Self::player_drive_check_for_derail_with(this);
    }

    /// Body of the derail check, expressed over [`TrainCalls`].
    pub fn player_drive_check_for_derail_with<H: TrainCalls + ?Sized>(h: &H) {
        let t = h.tc_train();
        if t.bouncing_flag() == 0 {
            return;
        }
        let n = h.tc_car_count();
        if n == 0 {
            return;
        }
        let car = h.tc_car_heading(n.min(5) - 1);
        let me = h.tc_automaton().orientation.get();
        // mulss x, then mulps (y, z) and two addss: (x + y) + z.
        let dot = (me.x * car.x + car.y * me.y) + car.z * me.z;
        let zero = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        if DERAIL_DOT > dot {
            let r = h.tc_random_double_uniform();
            if DERAIL_CHANCE > r {
                h.tc_handle_collision_self(&zero);
                h.tc_set_automata_flag(FLAG_DERAILED, true);
                h.tc_send_callback_msg(EVENT_DERAILED, 1);
            }
        }
        if t.wobble_measure() == 0.0 {
            return;
        }
        let Some(p) = h.tc_group_drive_params() else {
            return;
        };
        // The wobble parameter from the player-drive parameters, read as float 17.
        if t.wobble_measure() > p.f[17] {
            h.tc_aems_set_param_wobble(0.0);
            h.tc_handle_collision_self(&zero);
            h.tc_set_automata_flag(FLAG_DERAILED, true);
            h.tc_send_callback_msg(EVENT_DERAILED, 1);
        }
    }

    /// Returns false if there is no group with player drive parameters. Otherwise, with `t = dt / 1000`: if command 0 is set, speed increases by `t * p10`; else if command 1 is set, speed decreases by `t * p14`; else speed is set to 0. Returns true.
    /// The state's speed is its field `s`. The command block lives apart, see [`crate::automata::PlayerDriveCommands`].
    pub fn translate_player_drive_commands(
        this: &dyn TrainClass,
        cmds: &mut crate::automata::PlayerDriveCommands,
        s: &mut dyn crate::vehicle::PlayerDriveMembers,
        dt: f32,
    ) -> bool {
        Self::translate_player_drive_commands_with(this, cmds, s, dt)
    }

    /// Body of `translate_player_drive_commands`, expressed over [`TrainCalls`].
    pub fn translate_player_drive_commands_with<H: TrainCalls + ?Sized>(
        h: &H,
        cmds: &mut crate::automata::PlayerDriveCommands,
        s: &mut dyn crate::vehicle::PlayerDriveMembers,
        dt: f32,
    ) -> bool {
        h.tc_base_translate_player_drive_commands(cmds, dt);
        let Some(p) = h.tc_group_drive_params() else {
            return false;
        };
        let t = dt / MS_PER_S;
        if cmds.press_times[0] >= 0.0 {
            // The parameter used when the speed is increased.
            s.set_f38(t * p.f[2] + s.f38());
        } else if cmds.press_times[1] >= 0.0 {
            // The parameter used when the speed is decreased.
            s.set_f38(s.f38() - t * p.f[3]);
        } else {
            s.set_f38(0.0);
        }
        true
    }

    /// Returns the modifier `m` unchanged when the train is not on a network, when flag 0x40 is set, or on level ground (or NaN).
    /// On a network without that flag, the slope scales it: `a = asin(y)` of the heading, and `t = a * slope_scale / slope_limit` from the tuning parameters. Uphill (y > 0): `m * (1 if t < 0 else 1 - min(slope_limit, t))`. Downhill (y < 0): `m * (1 if t < 0 else min(slope_limit, t) + 1)`. `min` returns `t` when the comparison fails, NaN included.
    pub fn get_speed_modifier(this: &dyn TrainClass) -> f32 {
        Self::get_speed_modifier_with(this)
    }

    /// Body of `get_speed_modifier`, expressed over [`TrainCalls`].
    pub fn get_speed_modifier_with<H: TrainCalls + ?Sized>(h: &H) -> f32 {
        let m = h.tc_base_get_speed_modifier();
        if !h.tc_has_network_occupant() {
            return m;
        }
        if h.tc_check_automata_flag(FLAG_40) {
            return m;
        }
        let y = h.tc_automaton().orientation.get().y;
        let a = framework::x86_libm::asinf(y);
        let (f1b4, f1b8) = h.tc_tuning_1b4_1b8();
        if y > 0.0 {
            let t = a * f1b8 / f1b4;
            let c = if f1b8 < t { f1b8 } else { t };
            let k = if t < 0.0 { 1.0 } else { 1.0 - c };
            return m * k;
        }
        if 0.0 > y {
            let t = a * f1b8 / f1b4;
            let c = (if f1b8 < t { f1b8 } else { t }) + 1.0;
            let k = if t < 0.0 { 1.0 } else { c };
            return m * k;
        }
        m
    }

    /// The engine is the driving automaton, so this returns itself.
    pub fn find_driving_automaton(this: &dyn TrainClass) -> Option<Rc<dyn AutomatonInterface>> {
        this.me_automaton()
    }

    /// Never collides with one of its own cars; otherwise defers to the automaton's own decision.
    pub fn should_collide(this: &dyn TrainClass, other: &Rc<dyn AutomatonInterface>) -> bool {
        Self::should_collide_with(this, other)
    }

    /// Body of `should_collide`, expressed over [`TrainCalls`].
    pub fn should_collide_with<H: TrainCalls + ?Sized>(h: &H, other: &Rc<dyn AutomatonInterface>) -> bool {
        let p = Rc::as_ptr(other).cast::<()>();
        for i in 0..h.tc_car_count() {
            if h.tc_car_addr(i) == p {
                return false;
            }
        }
        h.tc_base_should_collide(other)
    }

    /// The collision position is not used. If the train has not crashed yet (behaviour not 0x14), it is pushed into the crash state (0x14, time 20000.0), and a failed push is ignored for the train itself.
    /// A local random generator seeded with -1 then pushes each car. Each car's field is set to the engine's value. A random direction of length 0.25 (when its squared length is above 0), with y removed, is added to the car's heading, which is then normalized. A car already crashed is skipped without a speed change. Otherwise its crash push failing makes the result false.
    /// Finally the speed is set to zero and the result is returned.
    pub fn handle_collision(
        this: &dyn TrainClass,
        _other: Option<&Rc<dyn AutomatonInterface>>,
        _pos: &Vector3,
    ) -> bool {
        Self::handle_collision_with(this)
    }

    /// Body of `handle_collision`, expressed over [`TrainCalls`].
    pub fn handle_collision_with<H: TrainCalls + ?Sized>(h: &H) -> bool {
        let mut r = true;
        if h.tc_get_behavior() != BEHAVIOR_CRASH {
            r = h.tc_push_state(BEHAVIOR_CRASH, CRASH_TIME, true, 0, 0);
        }
        let mut rng = framework::random::Random::new(0xffff_ffff);
        for i in 0..h.tc_car_count() {
            h.tc_set_car_fc8(i, h.tc_automaton().rd(|s| s.actual_speed));
            let d = ::av_scene3d::utilities::random_direction3(&mut rng);
            let (mut x, y, mut z) = (d[0], d[1], d[2]);
            let l2 = (x * x + y * y) + z * z;
            if l2 > 0.0 {
                let k = CRASH_PUSH / l2.sqrt();
                x *= k;
                z *= k;
            }
            let c = h.tc_car_heading(i);
            let nx = x + c.x;
            let ny = c.y + 0.0;
            let nz = z + c.z;
            let len = (nz * nz + (ny * ny + nx * nx)).sqrt();
            let inv = 1.0f32 / len;
            h.tc_set_car_heading(i, Vector3 { x: nx * inv, y: ny * inv, z: inv * nz });
            if h.tc_car_get_behavior(i) == BEHAVIOR_CRASH {
                return true;
            }
            if !h.tc_car_push_state(i, BEHAVIOR_CRASH, CRASH_TIME, true, 0, 0) {
                r = false;
            }
        }
        h.tc_set_speed(0.0, 0.0);
        r
    }

    /// Interface IDs 0x8a41625a and 0x4a416254 return this, with a reference added. Other IDs go to the vehicle base. Returns true when the answer is this object.
    pub fn query_interface_is_this(iid: u32) -> bool {
        iid == CLSID_TRAIN || iid == CLSID_TRAIN_CAR || Vehicle::query_interface_is_this(iid)
    }

    /// Trains are always engines: true.
    pub fn is_engine() -> bool {
        true
    }

    /// The number of cars, as a byte.
    pub fn get_num_cars(this: &dyn TrainClass) -> u8 {
        this.train().cars.borrow().len().trunc::<u8>()
    }

    /// The desired lookahead count is 6.
    pub fn get_desired_lookahead_count() -> u32 {
        6
    }
}

// ---- T-Automata-08: SetNumCars, SetDesiredNumCars, AddCarAtEnd, HandleExitNetwork, Write, Read ----

/// Factor applied to the tail's radius when placing a new car: -0.5.
const ADD_CAR_RADIUS_FACTOR: f32 = -0.5;
/// Car type given to the last car of a 0x4203 train.
const CAR_TYPE_421A: u32 = 0x421a;
/// Behaviour (state 16) pushed onto a newly added car, with time -1.0.
const BEHAVIOR_16: u32 = 0x10;
const PUSH_STATE_TIME_FOREVER: f32 = -1.0;
/// Building occupant groups that count as stations, checked in this order when a train leaves the network: 0x1300, 0x1302, 0x1509. The stop state is 30, held for 5000.0.
const STATION_GROUPS: [u32; 3] = [0x1300, 0x1302, 0x1509];
const STATE_STOP_AT_STATION: u32 = 30;
const STOP_AT_STATION_TIME: f32 = 5000.0;
/// Stream format version for trains. The inlined car write and read use the same version.
const TRAIN_STREAM_VERSION: u16 = 2;

impl Train {
    /// While there are more cars than `n`, the last car is removed (with the flag off) and dropped. With exactly `n` cars nothing happens. With fewer, this delegates to `set_desired_num_cars`.
    pub fn set_num_cars(this: &dyn TrainClass, n: u8) {
        let t = this.train();
        let n = n as usize;
        let mut len = t.cars.borrow().len();
        if len > n {
            loop {
                let car = t.cars.borrow().last().cloned();
                if let Some(car) = car {
                    car.remove(false);
                    drop(car);
                }
                let mut v = t.cars.borrow_mut();
                v.pop();
                len = v.len();
                drop(v);
                if len <= n {
                    return;
                }
            }
        }
        if len == n {
            return;
        }
        this.set_desired_num_cars(n.trunc::<u8>());
    }

    /// If there are more cars than `n`, trims them down to `n`. Then stores `n` as the desired count.
    pub fn set_desired_num_cars(this: &dyn TrainClass, n: u8) {
        if this.train().cars.borrow().len() > n as usize {
            this.set_num_cars(n);
        }
        this.train().put_desired_num_cars(u32::from(n));
    }

    /// Adds a car behind the current tail (the last car, or the train itself if it has none). Its spacing is `-0.5 * radius + dist`, where `dist` is the distance from the recorded tail position, and the call fails if that is less than `2 * radius` or NaN.
    /// Fails if there is no traffic automata manager or the car type is 0. Type 0x4203 becomes 0x421a when the car count reaches the desired count minus one. The automaton is created with the train's flags and fails if creation, or the train-car cast, fails.
    /// The new car has flag 2 cleared, its leader set to the tail, is moved to the recorded tail position and the tail's heading, and gets its path set. It is then pushed into behaviour 16 with time -1.0. Returns true. The creation handle is an `Rc` and is dropped at the end.
    pub fn add_car_at_end(this: &dyn TrainClass) -> bool {
        let t = this.train();
        let last = t.cars.borrow().last().cloned();
        let tail: &dyn TrainCarClass = match &last {
            Some(c) => &**c,
            None => this.as_train_car_class(),
        };
        let r = tail.get_radius();
        let back = tail.train_car().back_position();
        let p = t.tail_position();
        let dy = back.y - p.y;
        let dx = back.x - p.x;
        let dz = back.z - p.z;
        let dist = ((dz * dz) + ((dy * dy) + (dx * dx))).sqrt();
        let gap = ADD_CAR_RADIUS_FACTOR * r + dist;
        if !(gap >= r + r) {
            return false;
        }
        let Some(mgr) = this.get_traffic_automata_manager_iface() else { return false };
        let mut ty = t.car_type();
        if ty == 0 {
            return false;
        }
        if ty == CAR_TYPE_4203 && t.cars.borrow().len() as u64 == u64::from(t.desired_num_cars().wrapping_sub(1)) {
            ty = CAR_TYPE_421A;
        }
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let a = this.automaton();
        let Some(created) =
            mgr.create_automaton(ty, &p, a.rd(|s| s.automata_flags), &key, None, a.rd(|s| s.priority), None)
        else {
            return false;
        };
        let Some(car) = crate::automata::automaton_class_of(&created).and_then(|c| c.as_train_car()) else {
            return false;
        };
        car.set_automata_flag(2, false);
        let lead: Rc<dyn AutomatonInterface> = match &last {
            Some(c) => c.clone(),
            None => this.me_automaton().expect("cSC4Train: me"),
        };
        car.set_leader(Some(&lead));
        let pos = t.tail_position();
        let dir = tail.automaton().orientation.get();
        car.move_to(Some(&[pos.x, pos.y, pos.z]), Some(&[dir.x, dir.y, dir.z]));
        let occ = t.tail_network_occupant.borrow().clone();
        car.set_path(occ.as_ref(), t.tail_path_key(), None, true);
        t.cars.borrow_mut().push(car.clone());
        if this.get_behavior() == BEHAVIOR_16 {
            car.push_state(BEHAVIOR_16, None, PUSH_STATE_TIME_FOREVER, false, 0, 0, None);
        }
        true
    }

    /// If the lot's building is an occupant in station group 0x1300, 0x1302 or 0x1509 (checked in that order) and a random path is found, the train is pushed into stop state 30 (time 5000.0) and returns true.
    /// Otherwise it chooses a random path, removes itself with the flag off, and returns false. This is inlined from the traffic automaton's version, which calls path choice directly. That is equivalent here because trains do not override path choice. The building handle is an `Rc` and is dropped here.
    pub fn handle_exit_network(
        this: &dyn TrainClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        lot: Option<&Rc<dyn LotInterface>>,
        rect: &GridRect<i32>,
    ) -> bool {
        if let Some(l) = lot
            && let Some(b) = l.get_building()
        {
            let o = b.as_occupant();
            if STATION_GROUPS.iter().any(|&g| o.is_occupant_group(g)) && this.choose_random_path(occ, key) {
                this.push_state(STATE_STOP_AT_STATION, None, STOP_AT_STATION_TIME, false, 0, 0, None);
                return true;
            }
        }
        let _ = rect;
        this.choose_random_path(occ, key);
        this.remove(false);
        false
    }

    /// Writes the train in the stream format, via `write_with`, using the vehicle base writer.
    pub fn write(this: &dyn TrainClass, os: &dyn OStream) -> bool {
        Self::write_with(this, os, &|os| Vehicle::write(this.as_vehicle_class(), os))
    }

    /// Writes version 2 twice (the train's and the car's), then the base data, returning false at once if it fails. Then writes the car count and each car, the desired count (u32), the recorded tail position, the tail occupant and the field after it. Returns the base's result.
    pub fn write_with(this: &dyn TrainClass, os: &dyn OStream, base: &dyn Fn(&dyn OStream) -> bool) -> bool {
        os.set_uint16(TRAIN_STREAM_VERSION);
        os.set_uint16(TRAIN_STREAM_VERSION);
        let r = base(os);
        if !r {
            return r;
        }
        let t = this.train();
        let cars = t.cars.borrow().clone();
        os.set_uint32(cars.len().trunc::<u32>());
        for c in &cars {
            crate::automata::write_gz_serializable(os, Some(c));
        }
        os.set_uint32(t.desired_num_cars());
        ::av_lib::load_save_help::write_s3d_vector3(os, &t.tail_position());
        let occ = t.tail_network_occupant.borrow().clone();
        crate::automata::write_gz_serializable(os, occ.as_ref());
        os.set_uint32(t.tail_path_key());
        r
    }

    /// Reads the train from the stream, via `read_with`, using the vehicle base reader.
    pub fn read(this: &dyn TrainClass, is: &dyn IStream) -> bool {
        Self::read_with(this, is, &|is| Vehicle::read(this.as_vehicle_class(), is))
    }

    /// Reads version 2 twice and the base data, returning false if any check fails. Then reads the car count and each car, appending non-null cars without clearing the list first. Then reads the desired count, the recorded tail position, replaces the tail occupant (class 0xa821ef94) and reads the field after it. Returns true.
    /// Fields are read in place, so a failed read leaves partial values. The version and count locals start at 0 when a read fails.
    pub fn read_with(this: &dyn TrainClass, is: &dyn IStream, base: &dyn Fn(&dyn IStream) -> bool) -> bool {
        let mut v = 0u16;
        is.get_uint16(&mut v);
        if v != TRAIN_STREAM_VERSION {
            return false;
        }
        let mut v = 0u16;
        is.get_uint16(&mut v);
        if v != TRAIN_STREAM_VERSION {
            return false;
        }
        if !base(is) {
            return false;
        }
        let t = this.train();
        let mut n = 0u32;
        is.get_uint32(&mut n);
        for _ in 0..n {
            let car: Option<Rc<dyn TrainCarClass>> = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            if let Some(c) = car {
                t.cars.borrow_mut().push(c);
            }
        }
        let mut d = t.desired_num_cars();
        is.get_uint32(&mut d);
        t.put_desired_num_cars(d);
        let mut p = t.tail_position();
        ::av_lib::load_save_help::read_s3d_vector3(is, &mut p);
        t.put_tail_position(p);
        drop(t.tail_network_occupant.borrow_mut().take());
        let occ: Option<Rc<dyn NetworkOccupantInterface>> =
            ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        *t.tail_network_occupant.borrow_mut() = occ;
        let mut k = t.tail_path_key();
        is.get_uint32(&mut k);
        t.put_tail_path_key(k);
        true
    }
}

// ---- Train player drive (F17) --------------------------------------------------------------

/// Constants used by `DoPlayerDriveTick`: dial bounce scale 0.1, bounced speed -0.1, 0.5, 12582912.0 (1.5 * 2^23) for the inlined ceil, at most 6 substeps, particle speed 1000.0, junction lookahead radius 4.0, and junction sound id `0x8be8d9ac`.
const DIAL_BOUNCE_SCALE: f32 = f32::from_bits(0x3dcc_cccd);
const DIAL_BOUNCE_BASE: f32 = f32::from_bits(0xbdcc_cccd);
const CEIL_MAGIC: f32 = 12_582_912.0;
const MAX_DRIVE_SUBSTEPS: u32 = 6;
const DRIVE_PARTICLE_SPEED: f32 = 1000.0;
const JUNCTION_LOOKAHEAD_RADIUS: f32 = 4.0;
const SOUND_TRAIN_JUNCTION: u32 = 0x8be8_d9ac;
/// The junction path is kept when its first point is within 2.0 of the end of the current path. The path lookup near the start point uses radius 0.5.
const JUNCTION_PATH_SNAP: f32 = 2.0;
const NEW_DESTINATION_RADIUS: f32 = 0.5;
/// The junction-toggle command, which is command 9. Its "just pressed" state is checked.
/// `thread_local`! static `MAX_DIAL_BOUNCE` is declared below.
const CMD_TOGGLE_JUNCTION: usize = 9;

thread_local! {
    /// Computed on the first call that reaches it as the parameter value times 0.1, then kept. Only the game thread calls this, so a thread-local stands in for the static (one per test thread).
    static MAX_DIAL_BOUNCE: Cell<Option<f32>> = const { Cell::new(None) };
}

/// Computed once, on first use, as the parameter times 0.1.
fn max_dial_bounce(p8: f32) -> f32 {
    MAX_DIAL_BOUNCE.with(|c| {
        if let Some(v) = c.get() {
            v
        } else {
            let v = p8 * DIAL_BOUNCE_SCALE;
            c.set(Some(v));
            v
        }
    })
}

/// Computes the ceiling of `x` with the float rounding trick: `bits(0.5 + x + 12582912.0) - 0x4b400000`, minus one when that value minus one equals `x`. NaN keeps the larger value. The result is capped at 6, and 0 becomes 1.
fn train_drive_substeps(x: f32) -> u32 {
    let b = (0.5f32 + x + CEIL_MAGIC).to_bits();
    let up = b.wrapping_sub(0x4b40_0000);
    let down = b.wrapping_add(0xb4bf_ffff);
    let n = if x == (down.cast_signed()).to_f32_lossy() { down } else { up };
    let m = if n < MAX_DRIVE_SUBSTEPS { n } else { MAX_DRIVE_SUBSTEPS };
    if n != 0 { m } else { 1 }
}

/// `x < 0 ? 0 : (max < x ? max : x)` (minss, cmpltss/andnps) of `DoPlayerDriveTick`'s speed.
fn clamp_drive_speed(x: f32, max: f32) -> f32 {
    let m = if max < x { max } else { x };
    if x < 0.0 { 0.0 } else { m }
}

/// The calls the drive functions make on the train, so they run against the real train and against test doubles. Services are read from `av_iface::sl`.
pub trait TrainDriveCalls {
    /// The train members: the train data, the base tick, and the state.
    fn td_train(&self) -> &Train;
    /// Runs the base automaton's drive tick directly.
    fn td_base_tick(&self, dt: f32) -> bool;
    /// `GetState()`.
    fn td_get_state(&self) -> Option<Rc<RefCell<tAutomataState>>>;
    /// Looks up the group's automata and their parents until one has drive parameters, then gets a
    /// random value in a range and sets the wobble parameter.
    fn td_drive_params(&self) -> Option<crate::automata_scripts::AutomataPlayerDriveParams>;
    /// Uniform random double between `lo` and `hi`, from the automaton's shared generator.
    fn td_random_range(&self, lo: f64, hi: f64) -> f64;
    /// `SL::AEMS()` `SetParamWobble`.
    fn td_aems_set_param_wobble(&self, v: f32);
    /// `GetDesiredLookaheadCount()`.
    fn td_lookahead_count(&self) -> u32;
    /// SetAutomataFlag(flag, on).
    fn td_set_flag(&self, flag_id: u32, on: bool);
    /// Interpolates a point along the path, dist away from start, and writes it to out.
    fn td_interpolate(&self, dist: f32, start: &Vector3, out: &mut Vector3) -> bool;
    /// ChooseNewPlayerDriveDestination(Vector3&).
    fn td_choose_new_destination(&self, heading: &mut Vector3) -> bool;
    /// Remove(false).
    fn td_remove(&self);
    /// Finds the position dist back from pos along the path and writes it to out.
    fn td_find_back_position(&self, pos: &Vector3, out: &mut Vector3, dist: f32) -> bool;
    /// MoveTo(pos, dir).
    fn td_move_to(&self, pos: &[f32; 3], dir: &[f32; 3]);
    /// DoCollisionCheck(Vector3&, float&).
    fn td_collision_check(&self, v: &mut Vector3, k: &mut f32) -> bool;
    /// Resolves a collision for the vehicle directly.
    fn td_resolve_collision(
        &self,
        v: Vector3,
        k: f32,
        s: &mut dyn crate::vehicle::PlayerDriveMembers,
        p: &crate::automata_scripts::AutomataPlayerDriveParams,
    );
    /// Checks whether the train has derailed.
    fn td_check_for_derail(&self);
    /// GetEdgeFromVector(occ, v, edge, true).
    fn td_edge_from_vector(&self, occ: &Rc<dyn NetworkOccupantInterface>, v: &Vector3, edge: &mut u8);
    /// StartTrip(occ, key, b).
    fn td_start_trip(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, b: bool) -> bool;
    /// `SL::spTrafficNetworkMap` MarkTrainInCell(this, x, z).
    fn td_mark_train_in_cell(&self, map: &Rc<dyn TrafficNetworkMapInterface>, x: i32, z: i32);
    /// Plays the junction sound. If the sound manager exists, generates a new instance id, starts the sound, and positions it at the junction's position.
    fn td_junction_sound(&self, junction: &Rc<dyn NetworkOccupantInterface>);
}

impl TrainDriveCalls for dyn TrainClass + '_ {
    fn td_train(&self) -> &Train {
        self.train()
    }
    fn td_base_tick(&self, dt: f32) -> bool {
        self.automaton().do_player_drive_tick(self.as_class(), dt)
    }
    fn td_get_state(&self) -> Option<Rc<RefCell<tAutomataState>>> {
        self.get_state()
    }
    fn td_drive_params(&self) -> Option<crate::automata_scripts::AutomataPlayerDriveParams> {
        TrainCalls::tc_group_drive_params(self)
    }
    fn td_random_range(&self, lo: f64, hi: f64) -> f64 {
        with_s_random(|r| r.random_double_range_uniform(lo, hi))
    }
    fn td_aems_set_param_wobble(&self, v: f32) {
        TrainCalls::tc_aems_set_param_wobble(self, v);
    }
    fn td_lookahead_count(&self) -> u32 {
        self.get_desired_lookahead_count()
    }
    fn td_set_flag(&self, flag_id: u32, on: bool) {
        self.set_automata_flag(flag_id, on);
    }
    fn td_interpolate(&self, dist: f32, start: &Vector3, out: &mut Vector3) -> bool {
        // The traffic automaton's interpolate_along_path is used in both train kinds; the path and
        // the index are the defaults, and the remainder is the trailer distance.
        let t = self.traffic();
        let mut rem = self.vehicle().trailer_distance();
        let r = t.interpolate_along_path(
            self.as_traffic_class(),
            dist,
            start,
            out,
            Some(&t.path_index),
            None,
            Some(&mut rem),
        );
        self.vehicle().put_trailer_distance(rem);
        r
    }
    fn td_choose_new_destination(&self, heading: &mut Vector3) -> bool {
        // Both the train and the mass-transit train use the train's choose-destination routine.
        Train::choose_new_player_drive_destination(self.as_train_class(), heading)
    }
    fn td_remove(&self) {
        self.remove(false);
    }
    fn td_find_back_position(&self, pos: &Vector3, out: &mut Vector3, dist: f32) -> bool {
        // The history is only read (FindBackPosition takes it const): a shared borrow for the call.
        let hist = self.vehicle().path_history.borrow();
        self.find_back_position(pos, out, dist, &hist)
    }
    fn td_move_to(&self, pos: &[f32; 3], dir: &[f32; 3]) {
        self.move_to(Some(pos), Some(dir));
    }
    fn td_collision_check(&self, v: &mut Vector3, k: &mut f32) -> bool {
        self.do_collision_check(v, k)
    }
    fn td_resolve_collision(
        &self,
        v: Vector3,
        k: f32,
        s: &mut dyn crate::vehicle::PlayerDriveMembers,
        p: &crate::automata_scripts::AutomataPlayerDriveParams,
    ) {
        Vehicle::resolve_collision(self.as_vehicle_class(), v, k, s, p);
    }
    fn td_check_for_derail(&self) {
        Train::player_drive_check_for_derail(self.as_train_class());
    }
    fn td_edge_from_vector(&self, occ: &Rc<dyn NetworkOccupantInterface>, v: &Vector3, edge: &mut u8) {
        self.get_edge_from_vector(occ, v, edge, true);
    }
    fn td_start_trip(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, b: bool) -> bool {
        TrafficAutomatonClass::start_trip(self, occ, key, b)
    }
    fn td_mark_train_in_cell(&self, map: &Rc<dyn TrafficNetworkMapInterface>, x: i32, z: i32) {
        let me = self
            .me_automaton()
            .and_then(|a| crate::traffic_automata::traffic_ops(&a))
            .expect("cSC4Train is a cSC4TrafficAutomaton");
        map.mark_train_in_cell(&me, x, z);
    }
    fn td_junction_sound(&self, junction: &Rc<dyn NetworkOccupantInterface>) {
        if let Some(sm) = ::av_audio::audio_sound_manager::sfx::sound_manager() {
            let id = ::av_audio::audio_sound_manager::AudioSoundManager::generate_new_instance_id();
            sm.start_sound(SOUND_TRAIN_JUNCTION, id);
            let mut p = [0f32; 3];
            junction.as_occupant().expect("AsOccupant null: the original calls through it").get_position(&mut p);
            sm.set_sound_position(id, p[0], p[1], p[2]);
        }
    }
}

impl Train {
    /// Player drive tick for the train. Delegates to [`Train::do_player_drive_tick_with`].
    pub fn do_player_drive_tick(this: &dyn TrainClass, dt: f32) -> bool {
        Self::do_player_drive_tick_with(this, dt)
    }

    /// Runs the base automaton tick first. If it fails, records the distance moved divided by dt and returns false.
    /// Without drive params, returns after that. With params, returns true at once if damage is above its limit.
    /// Speed is the current speed plus acceleration times dt, clamped between 0 and the max speed.
    /// At full speed, or while bouncing, a running bounce timer with command 1 active ends the bounce: the timer and bounce flag are reset and the speed is set from the clamped acceleration step.
    /// Otherwise the timer grows by dt, the bounce flag is set, and the speed becomes `max * -0.1 + max` plus a random value within plus or minus `k`, where `k = timer / wobble divisor * max dial bounce`.
    /// Below full speed the bounce is reset. Wobble is set to timer / (divisor / 2), or 0 without a positive divisor.
    /// Without a bounce, the tween's desired speed moves toward the target speed by the up rate times dt, or the down rate times dt when slowing. A downward step that does not reach the target becomes 0.
    /// When command 9 has just been pressed, looks up to the desired lookahead count of tiles ahead along the path keys, starting from the train's current keys. The next tile at the key's edge whose path info has paths from the current path's end (radius 4) gives the next key. Two or more paths form a junction: if a train junction path exists and toggling it succeeds, the junction sound plays and the lookahead ends. Chained tiles are tried with the first tile's path info.
    /// Then the substep count is `ceil(tween * dt)` capped at 6 (0 becomes 1). Each substep moves `dt / n * tween` along the path and clears flag `0x2000`.
    /// A substep interpolates along the path from the saved position. If that fails, it chooses a new destination toward the heading; if that also fails, the train is removed and true is returned.
    /// It then finds the back position of the new point. The heading is the saved point minus that back position. A heading shorter than the orientation epsilon falls back to the previous heading, and if that is still missing or short, returns true at once.
    /// The position is the point minus half the heading, and the vehicle moves there with the normalized heading. The heading and point are saved, flag `0x20` is cleared, and the state's position and heading are updated.
    /// A collision check hit goes to collision resolution (with params) and ends the substeps.
    /// Afterwards the damage effect follows the position, and the particle receives position, heading and velocity. The train then checks for derailment, records distance moved divided by dt, and returns true.
    pub fn do_player_drive_tick_with<H: TrainDriveCalls + ?Sized>(h: &H, dt: f32) -> bool {
        let tr = h.td_train();
        let tc = &tr.car;
        let v = &tc.vehicle;
        let t = &v.base;
        let a = &t.base;
        let start = a.position.get();
        let set_fc8 = || {
            let end = a.position.get();
            let (dx, dy, dz) = (end.x - start.x, end.y - start.y, end.z - start.z);
            a.put_actual_speed(((dx * dx + dy * dy) + dz * dz).sqrt() / dt);
        };
        let r = h.td_base_tick(dt);
        if !r {
            set_fc8();
            return r;
        }
        let st = h.td_get_state().expect("GetState (slot 56; the original does not test it)");
        let pd = crate::vehicle::PlayerDriveCell(&st);
        let params = h.td_drive_params();
        if let Some(p) = &params {
            let p8 = p.f[0];
            if (pd.with(|s| s.damage).to_f32_lossy()) > p.f[21] {
                return true;
            }
            pd.with(|s| s.speed = clamp_drive_speed(s.speed_38 * dt + s.speed, p8));
            let tw = crate::automata::tween_value(a.rd(|s| s.speed_tween));
            if tw >= p8 || tr.bouncing_flag() != 0 {
                let f470 = tr.wobble_measure();
                if f470 > 0.0 && pd.with(|s| s.command_press_times[1]) > 0.0 {
                    tr.put_wobble_measure(0.0);
                    tr.put_bouncing_flag(0);
                    pd.with(|s| s.speed = clamp_drive_speed(s.speed_38 * dt + p8, p8));
                } else {
                    tr.put_wobble_measure(f470 + dt);
                    tr.put_bouncing_flag(1);
                    let bounce = max_dial_bounce(p8);
                    let k = tr.wobble_measure() / p.f[17] * bounce;
                    let rnd = h.td_random_range(f64::from(-k), f64::from(k)).to_f32_lossy();
                    pd.with(|s| s.speed = DIAL_BOUNCE_BASE * p8 + p8 + rnd);
                }
            } else {
                tr.put_wobble_measure(0.0);
                tr.put_bouncing_flag(0);
            }
            let half = p.f[17] * HALF;
            let q = tr.wobble_measure() / half;
            h.td_aems_set_param_wobble(if 0.0 < half { q } else { 0.0 });
            if tr.wobble_measure() == 0.0 {
                let tw = crate::automata::tween_value(a.rd(|s| s.speed_tween));
                let target = pd.with(|s| s.speed);
                let mut d = tw;
                if target > tw {
                    let up = tw + p.f[2] * dt;
                    let m = if target < up { target } else { up };
                    d = if up < 0.0 { 0.0 } else { m };
                } else if tw > target {
                    // `minss` with 0 then the select: a step that does not reach the target gives
                    // min(0, step), 0 for a positive one (the original's code, kept).
                    let down = tw - p.f[3] * dt;
                    let m = if 0.0 < down { 0.0 } else { down };
                    d = if down < target { target } else { m };
                }
                let mut tws = a.rd(|s| s.speed_tween);
                tween_set_desired(&mut tws, d, 0.0);
                a.put_speed_tween(tws);
            }
        }
        if pd.with(|s| s.cmds.short_press[CMD_TOGGLE_JUNCTION]) != 0 {
            Self::player_drive_junction_lookahead(h);
        }
        let heading = a.orientation.get();
        let tw = crate::automata::tween_value(a.rd(|s| s.speed_tween));
        let n = train_drive_substeps(tw * dt);
        let tw = crate::automata::tween_value(a.rd(|s| s.speed_tween));
        // -0x40: zeroed once before the substeps; InterpolateAlongPath writes it.
        let mut out = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        h.td_set_flag(FLAG_OFF_ROAD, false);
        let dist = dt / (n.to_f32_lossy()) * tw;
        let eps = KF_AUTOMATON_ORIENTATION_EPSILON;
        let mut i = 0u32;
        while i < n {
            if !h.td_interpolate(dist, &v.path_pos(), &mut out) {
                let mut hd = heading;
                if !h.td_choose_new_destination(&mut hd) {
                    h.td_remove();
                    return true;
                }
            }
            let mut back = tc.back_position();
            h.td_find_back_position(&out, &mut back, a.rd(|s| s.radius));
            tc.put_back_position(back);
            let pp = v.path_pos();
            let back = tc.back_position();
            let (mut x, mut y, mut z) = (pp.x - back.x, pp.y - back.y, pp.z - back.z);
            if eps > ((x * x + y * y) + z * z).sqrt() {
                let po = v.prev_orient();
                if is_uninit(&po) {
                    return true;
                }
                (x, y, z) = (po.x, po.y, po.z);
                if eps > ((x * x + y * y) + z * z).sqrt() {
                    return true;
                }
            }
            let mid = [out.x - x * HALF, out.y - y * HALF, out.z - z * HALF];
            a.destination.set(v3(mid));
            let inv = 1.0f32 / ((x * x + y * y) + z * z).sqrt();
            let dir = [x * inv, y * inv, inv * z];
            h.td_move_to(&mid, &dir);
            v.put_prev_orient(v3(dir));
            v.put_path_pos(out);
            h.td_set_flag(FLAG_20, false);
            let back = tc.back_position();
            pd.with(|s| {
                s.position_54 = [back.x, back.y, back.z];
                s.orientation_60 = dir;
                s.orientation_48 = dir;
            });
            let mut cv = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            let mut k = 1.0f32;
            if h.td_collision_check(&mut cv, &mut k) {
                if let Some(p) = &params {
                    h.td_resolve_collision(cv, k, &mut crate::vehicle::PlayerDriveCell(&st), p);
                }
                break;
            }
            i += 1;
        }
        let pos = a.position.get();
        if let Some(fx) = pd.with(|s| s.damage_effect.clone()) {
            fx.set_source_transform(&crate::vehicle::transform_at(1, 1, [pos.x, pos.y, pos.z]));
        }
        if let Some(part) = pd.with(|s| s.particle.clone()) {
            let obj = part.borrow().object;
            if !obj.is_null() {
                let pos = a.position.get();
                // SAFETY: the particle's rigid body lives in the particle system's simulator while
                // the particle is in its list, as in the original (no other reference is live).
                let b = unsafe { &mut *obj };
                b.pos = [pos.x, pos.z];
                let o = a.orientation.get();
                b.angle = -framework::x86_libm::atan2f(o.x, o.z);
                b.z = pos.y + b.half_height;
                let o = a.orientation.get();
                b.vel = [(o.x * DRIVE_PARTICLE_SPEED) * tw, (DRIVE_PARTICLE_SPEED * o.z) * tw];
            }
        }
        h.td_check_for_derail();
        set_fc8();
        r
    }

    /// The junction lookahead when command 9 has just been pressed. Each step needs the occupant and path info, starting from the train's current keys, and the path of the key. The last point of that path is where the next paths start.
    /// The next tile's occupant is looked up at the key's edge. If there is none, the same step is kept but the count still grows. Otherwise its occupant (none: stop) and path info are used. The edge is `(key + 2) & 3` and the path type is bits 24 to 27 of the key.
    /// For the tile and the tiles chained after it, paths near the end point (radius 4.0) are taken using the first path info. One or more paths: the first key is the next key. Two or more paths with a train junction path and a successful toggle play the junction sound and end the lookahead after this step. No paths on any tile stops.
    /// At most the desired lookahead count of steps is taken, re-read after each step.
    fn player_drive_junction_lookahead<H: TrainDriveCalls + ?Sized>(h: &H) {
        let t = &h.td_train().car.vehicle.base;
        let mut occ = t.network_occupant.borrow().clone();
        let mut pi = t.path_info.borrow().clone();
        let mut key = t.rd(|s| s.path_key);
        if h.td_lookahead_count() == 0 {
            return;
        }
        let mut toggled = false;
        let mut count = 0u32;
        loop {
            let (Some(o), Some(p)) = (occ.clone(), pi.clone()) else { return };
            let Some(path) = p.get_path_by_key(key, None) else { return };
            let Some(&end) = path.points.last() else { return };
            let map = ctx().traffic_network_map();
            if let Some(tile) =
                map.get_tile_info_at_neighbor_edge(Some(&o), key.trunc::<u8>(), false, PathInfoPathType(0))
            {
                let Some(next_occ) = tile.network_occupant() else { return };
                let ptype = PathInfoPathType((key >> 24) & 0xf);
                let next_pi = next_occ.get_path_info();
                let edge = (key.trunc::<u8>()).wrapping_add(2) & 3;
                let mut found = false;
                let mut node = Some(tile);
                while let Some(n) = node {
                    let keys = next_pi
                        .as_ref()
                        .expect("GetPathInfo null: the original calls through it")
                        .get_paths_near_start_point(ptype, &end, edge, 0xff, JUNCTION_LOOKAHEAD_RADIUS);
                    if keys.len() >= 2 {
                        if map.get_train_junction_path(Some(&next_occ), edge) != 0
                            && map.toggle_train_junction(Some(&next_occ))
                        {
                            toggled = true;
                            h.td_junction_sound(&next_occ);
                        }
                        key = keys[0];
                        found = true;
                        break;
                    }
                    if keys.len() == 1 {
                        key = keys[0];
                        found = true;
                        break;
                    }
                    node = n.next();
                }
                occ = Some(next_occ);
                pi = next_pi;
                if !found {
                    return;
                }
            }
            if toggled {
                return;
            }
            count += 1;
            if count >= h.td_lookahead_count() {
                return;
            }
        }
    }

    /// Chooses a new destination for the player's train toward the heading. See [`Train::choose_new_player_drive_destination_with`].
    pub fn choose_new_player_drive_destination(this: &dyn TrainClass, heading: &Vector3) -> bool {
        Self::choose_new_player_drive_destination_with(this, heading)
    }

    /// Chooses a new path when the train reaches the end of its current one. Looks at the tile at the key's edge. If there is none, returns false. The entry edge is `(key + 2) & 3`.
    /// If a train junction path exists and the current path's end is within 2.0 of its first point, that path is used.
    /// Otherwise the edge toward the heading is found, then the first path near the start (radius 0.5), falling back to the best path. If no path is found, returns false.
    /// Then starts a trip on the occupant with the key, and marks the train in the occupant's cell and in the next tile's cell at the new key's edge when there is one. Returns true.
    pub fn choose_new_player_drive_destination_with<H: TrainDriveCalls + ?Sized>(h: &H, heading: &Vector3) -> bool {
        let t = &h.td_train().car.vehicle.base;
        let map = ctx().traffic_network_map();
        let key = t.rd(|s| s.path_key);
        let mut edge = key.trunc::<u8>();
        let ptype = PathInfoPathType((key >> 24) & 0xf);
        let occ = t.network_occupant.borrow().clone();
        let Some(tile) = map.get_tile_info_at_neighbor_edge(occ.as_ref(), key.trunc::<u8>(), false, ptype) else {
            return false;
        };
        let entry = (key.trunc::<u8>()).wrapping_add(2) & 3;
        let next = tile.network_occupant().expect("TileInfo +0x0 null: the original calls through it");
        let pi = next.get_path_info();
        let own_end = || -> Option<Vector3> {
            let p = t.path.borrow();
            p.as_ref().map(|p| *p.points.last().expect("a tPath without points: the original reads before its begin"))
        };
        let mut new_key = map.get_train_junction_path(Some(&next), entry).cast_unsigned();
        let mut picked: Option<Option<PathInfoPath>> = None;
        if new_key != 0 && t.path.borrow().is_some() {
            let pi = pi.as_ref().expect("GetPathInfo null: the original calls through it");
            if let Some(jp) = pi.get_path_by_key(new_key, None) {
                let first = jp.points[0];
                let last = own_end().expect("+0x328 tested above");
                let (dx, dy, dz) = (first.x - last.x, first.y - last.y, first.z - last.z);
                let len = ((dy * dy + dx * dx) + dz * dz).sqrt();
                if !(len > JUNCTION_PATH_SNAP) {
                    picked = Some(pi.get_path_by_key(new_key, None));
                }
            }
        }
        let path = picked.unwrap_or_else(|| {
            h.td_edge_from_vector(&next, heading, &mut edge);
            let pi = pi.as_ref().expect("GetPathInfo null: the original calls through it");
            let end = own_end().expect("+0x328 null: the original reads the end of its points");
            let keys = pi.get_paths_near_start_point(ptype, &end, entry, edge, NEW_DESTINATION_RADIUS);
            match keys.first() {
                Some(&k) => {
                    new_key = k;
                    pi.get_path_by_key(k, None)
                }
                None => pi.get_best_path(ptype, entry, 0xff, &end, Some(&mut new_key), None),
            }
        });
        if path.is_none() {
            return false;
        }
        h.td_start_trip(Some(&next), new_key, true);
        let (mut x, mut z) = (0u32, 0u32);
        next.get_occupied_cell(&mut x, &mut z);
        h.td_mark_train_in_cell(&map, x.cast_signed(), z.cast_signed());
        if let Some(tile) =
            map.get_tile_info_at_neighbor_edge(Some(&next), new_key.trunc::<u8>(), false, PathInfoPathType(0))
            && let Some(o) = tile.network_occupant()
        {
            o.get_occupied_cell(&mut x, &mut z);
            h.td_mark_train_in_cell(&map, x.cast_signed(), z.cast_signed());
        }
        true
    }
}

#[cfg(test)]
mod tests_player_drive;

#[cfg(test)]
mod state_tests {
    use super::*;
    use crate::automata::Automaton;
    use crate::traffic_automata::TrafficAutomaton;
    use av_iface::PersistResourceKey;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<TrainCarState>();
        ok::<TrainState>();
    };

    fn fresh() -> Train {
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        Train::new(TrainCar::new(Vehicle::new(TrafficAutomaton::new(Automaton::new(None, key)))))
    }

    #[test]
    fn default_state_matches_constructors() {
        let t = fresh();
        assert_eq!(t.desired_num_cars(), 0);
        assert_eq!(t.car_type(), 0);
        assert_eq!(t.tail_position(), Vector3 { x: -1.0, y: -1.0, z: -1.0 });
        assert_eq!(t.tail_path_key(), 0);
        assert_eq!((t.removal_timer(), t.wobble_measure(), t.bouncing_flag()), (0.0, 0.0, 0));
        assert_eq!(t.car.fades_in_tunnels(), 0);
        assert_eq!(t.car.back_position(), Vector3::default());
    }

    #[test]
    fn accessor_round_trip_without_borrow_panics() {
        let t = fresh();
        t.put_desired_num_cars(t.desired_num_cars() + 6);
        assert_eq!(t.desired_num_cars(), 6);
        t.put_wobble_measure(t.wobble_measure() + 0.5);
        t.put_removal_timer(1.0);
        t.put_bouncing_flag(1);
        t.put_car_type(0x4216);
        t.put_tail_path_key(9);
        t.put_tail_position(t.car.back_position());
        assert_eq!((t.wobble_measure(), t.removal_timer(), t.bouncing_flag()), (0.5, 1.0, 1));
        assert_eq!((t.car_type(), t.tail_path_key()), (0x4216, 9));
        assert_eq!(t.tail_position(), Vector3::default());
        let p = Vector3 { x: 1.0, y: 2.0, z: 3.0 };
        t.car.put_back_position(p);
        t.car.put_fades_in_tunnels(1);
        assert_eq!(t.car.back_position(), p);
        assert_eq!(t.car.fades_in_tunnels(), 1);
    }
}
