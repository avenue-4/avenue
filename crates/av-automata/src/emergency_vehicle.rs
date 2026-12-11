//! Emergency-vehicle behaviour, layered over the base vehicle type; the dispatch state sits in the members after the base vehicle's fields.
//! Concrete vehicles (fire truck, ambulance, patrol car) implement [`EmergencyVehicleClass`] and route their trait methods to [`EmergencyVehicle`].
//! Every virtual call made on `self` is a trait call here. Direct calls to base-class behaviour go through the `base_*` default methods of [`EmergencyVehicleClass`] (the base body; no class overrides them), so tests can observe them.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::rc::Rc;

use av_iface::*;
use framework::string::EngineString;

use crate::automata::{Automaton, DispatchLocation, with_tuning_params};
use crate::traffic_automata::{TrafficAutomaton, TrafficAutomatonClass, TrafficTileInfo, close_enough_with};
use crate::vehicle::{Vehicle, VehicleClass};

/// Shutdown, HandleEnterState(16) and `SetDispatchState` post this event to stop the siren.
pub const SSE_SIREN_STOP: u32 = 0x6a45_1908;
/// The `DoAnimationTick` path posts this event every tick, with flag 0x80.
pub const SSE_SIREN_UPDATE: u32 = 0xca45_190f;
/// The sound event SetDispatchState(3) posts with the siren id (`-364570365`).
pub const SSE_SIREN_START: u32 = 0xea45_1903;
/// The two siren ids SetDispatchState(3) chooses from (occupant groups 0x4228 / 0x4202).
pub const SIREN_ID_A: u32 = 0x29de_9021;
pub const SIREN_ID_B: u32 = 0x09dc_5728;
/// The message type of `SendPathBlockedMessage` (`-896676428`).
pub const MSG_PATH_BLOCKED: u32 = <msg::PathBlocked as MessageId>::ID;
/// The IID Read gives `ReadSerializable` for the source occupant (649819774).
pub const IID_SOURCE_OCCUPANT: u32 = 0x26bb_767e;
/// Controller template that `ShowEmergencyLights(true)` requests.
pub const PULLOVER_TEMPLATE: &str = "automata_pullover";
/// Speed scale used by Init: 1/3600, stored as its float bit pattern.
const SPEED_SCALE: f32 = f32::from_bits(0x3991_a2b5);
/// Opacity limit for `DoTeleportTick`.
const TELEPORT_OPACITY: f32 = 0.6;

// ---- SL::spSSE -------------------------------------------------------------------------------

/// The sound system that siren events are posted to. It takes five integer arguments.
/// It has no slot in `av_iface::sl`: the app installs it with [`set_sp_sse`]. When unset, posting is skipped (a null check).
pub trait SseSlots {
    /// (event, a, b, c, d) as the callers pass them.
    fn post(&self, event: u32, a: u32, b: i64, c: i64, d: i64);
}

thread_local! {
    static SSE: RefCell<Option<Rc<dyn SseSlots>>> = const { RefCell::new(None) };
}

/// Installs `SL::spSSE`.
pub fn set_sp_sse(s: Option<Rc<dyn SseSlots>>) {
    SSE.with(|c| *c.borrow_mut() = s);
}

fn sse() -> Option<Rc<dyn SseSlots>> {
    SSE.with(|c| c.borrow().clone())
}

/// The `movl %ebx, %edx` the original uses as the source id: the low 32 bits of `this`.
fn source_id(this: &dyn EmergencyVehicleClass) -> u32 {
    (std::ptr::from_ref::<EmergencyVehicle>(this.emergency()) as usize).trunc::<u32>()
}

use framework::cast::*;
use framework::x86::cvttss2si64;

/// `SL::spMS2` as the MessageServer2Interface.
fn ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Tile info from the traffic network map, exposed as the `TrafficTileInfo` trait (since J2).
fn tile_info(t: &Rc<TrafficNetworkMap_TileInfo>) -> Rc<dyn TrafficTileInfo> {
    t.clone()
}

// ---- base functions no sheet has ported yet --------------------------------------------------

/// Automaton-level attraction update.
fn automaton_update_attraction(this: &dyn EmergencyVehicleClass) {
    Automaton::update_attraction(this.as_class());
}
/// Handles dispatch to the automaton by sending callback message 6 with argument 0 through the automaton's callback hook. The position and occupant arguments are not read.
/// automata.rs has no body for it yet, so it lives here.
fn automaton_handle_dispatched(
    this: &dyn EmergencyVehicleClass,
    _p: &Vector3,
    _occ: Option<&Rc<dyn OccupantInterface>>,
) {
    this.send_callback_msg(6, 0);
}
/// The vehicle base's player-drive tick (see vehicle.rs). The emergency vehicle's version just forwards to it.
fn vehicle_do_player_drive_tick(this: &dyn EmergencyVehicleClass, dt: f32) -> bool {
    crate::vehicle::Vehicle::do_player_drive_tick(this.as_vehicle_class(), dt)
}
/// Vehicle base's player-drive command handler. It zero-extends the bool argument and tail-forwards to the automaton's handler, as in `mayor_limo.rs`.
fn vehicle_handle_player_drive_command(
    this: &dyn EmergencyVehicleClass,
    cmd: Automaton_ePlayerDriveCommand,
    b: bool,
) -> bool {
    Automaton::handle_player_drive_command(this.as_class(), cmd, b)
}
/// Uses the vehicle base's enter-state body from vehicle.rs, called directly rather than through trait dispatch.
fn vehicle_handle_enter_state(this: &dyn EmergencyVehicleClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
    Vehicle::handle_enter_state(this.as_vehicle_class(), s)
}

// ---- the class --------------------------------------------------------------------------------

/// Plain-data dispatch members of [`EmergencyVehicle`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmergencyState {
    /// The dispatch destination, set when a dispatch arrives and returned by its getter.
    pub dispatch_destination: Vector3,
    /// The repath attempts (logged as `repath attempts: %d`).
    pub repath_attempts: u8,
    /// The call number of the active dispatch.
    pub call_number: u16,
    /// Current dispatch state, as the dispatch manager's state enum.
    pub dispatch_state: u32,
}

impl Default for EmergencyState {
    fn default() -> Self {
        EmergencyState { dispatch_destination: zero3(), repath_attempts: 0, call_number: 0, dispatch_state: 0 }
    }
}

plain_state_accessors!(EmergencyVehicle, st, {
    dispatch_destination / put_dispatch_destination: Vector3,
    repath_attempts / put_repath_attempts: u8,
    call_number / put_call_number: u16,
    dispatch_state / put_dispatch_state: u32,
});

/// The emergency vehicle: the base vehicle's fields followed by the dispatch members.
pub struct EmergencyVehicle {
    /// The shared vehicle state from `Vehicle`, which occupies the start of the struct.
    pub base: Vehicle,
    /// The plain-data dispatch members (destination, repath attempts, call number, dispatch state).
    pub st: RefCell<EmergencyState>,
    /// The source occupant (a smart pointer: the dispatch handler adds a reference to it, and Shutdown
    /// releases it).
    pub source: RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// The emergency lights model (loaded as auxiliary model 2).
    pub lights: RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>,
    /// The `automata_pullover` controller that `show_emergency_lights` creates.
    pub pullover: RefCell<Option<Rc<dyn AutomataControllerInterface>>>,
}

/// Methods beyond `VehicleClass`, and the direct base calls.
/// `GetDispatchDestination` is overridden by this class. `TrafficAutomatonClass::get_dispatch_destination` has no default, so an emergency vehicle answers `self.emergency().get_dispatch_destination()` there. Routing it through the traffic base's close-enough check would be wrong; see the test `tests_teleport_and_dispatch_state`.
pub trait EmergencyVehicleClass: VehicleClass {
    /// The embedded class.
    fn emergency(&self) -> &EmergencyVehicle;
    /// The object as this trait (for the default bodies).
    fn as_emergency_class(&self) -> &dyn EmergencyVehicleClass;
    /// The const `get_dispatch_type()`: pure virtual here (the fire truck class answers 1).
    fn get_dispatch_type(&self) -> u32;
    /// Shows or hides the emergency lights according to `on`.
    fn show_emergency_lights(&self, on: bool) {
        EmergencyVehicle::show_emergency_lights(self.as_emergency_class(), on);
    }
    /// Per-tick update for the en-route state, given time step `dt`.
    fn do_en_route_tick(&self, dt: f32) -> bool {
        EmergencyVehicle::do_en_route_tick(self.as_emergency_class(), dt)
    }
    /// Per-tick update for the repathing state, given time step `dt`.
    fn do_repathing_tick(&self, dt: f32) -> bool {
        EmergencyVehicle::do_repathing_tick(self.as_emergency_class(), dt)
    }
    /// Per-tick update for the handling-event state, given time step `dt`.
    fn do_handling_event_tick(&self, dt: f32) -> bool {
        EmergencyVehicle::do_handling_event_tick(dt)
    }
    /// Per-tick update for the teleport state, given time step `dt`.
    fn do_teleport_tick(&self, dt: f32) -> bool {
        EmergencyVehicle::do_teleport_tick(self.as_emergency_class(), dt)
    }

    // Direct calls of the original (not virtual): the default is the base body.

    /// The vehicle base's Init. This class's Init calls it directly.
    fn base_vehicle_init(&self) -> bool {
        Vehicle::init(self.as_vehicle_class())
    }
    /// The vehicle base's shutdown. This class's Shutdown tail-calls it.
    fn base_vehicle_shutdown(&self) -> bool {
        Vehicle::shutdown(self.as_vehicle_class())
    }
    /// The vehicle base's animation tick, taking a tick count and a time step.
    fn base_vehicle_do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        Vehicle::do_animation_tick(self.as_vehicle_class(), ticks, dt)
    }
    /// The vehicle base's per-tick state update.
    fn base_vehicle_do_state_tick(&self, dt: f32) -> bool {
        Vehicle::do_state_tick(self.as_vehicle_class(), dt)
    }
    /// The vehicle base's per-tick path update.
    fn base_vehicle_do_path_tick(&self, dt: f32) -> bool {
        Vehicle::do_path_tick(self.as_vehicle_class(), dt)
    }
    /// The traffic base's straight-line tick.
    fn base_traffic_do_straight_line_tick(&self, dt: f32) -> bool {
        TrafficAutomaton::do_straight_line_tick(self.as_traffic_class(), dt)
    }
    /// The vehicle base's player-drive tick.
    fn base_vehicle_do_player_drive_tick(&self, dt: f32) -> bool {
        vehicle_do_player_drive_tick(self.as_emergency_class(), dt)
    }
    /// The automaton base's attraction update.
    fn base_automaton_update_attraction(&self) {
        automaton_update_attraction(self.as_emergency_class());
    }
    /// The vehicle base's player-drive command handler.
    fn base_vehicle_handle_player_drive_command(&self, cmd: Automaton_ePlayerDriveCommand, b: bool) -> bool {
        vehicle_handle_player_drive_command(self.as_emergency_class(), cmd, b)
    }
    /// The vehicle base's enter-state handler.
    fn base_vehicle_handle_enter_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        vehicle_handle_enter_state(self.as_emergency_class(), s)
    }
    /// The traffic base's exit-state handler.
    fn base_traffic_handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        TrafficAutomaton::handle_exit_state(self.as_traffic_class(), s)
    }
    /// The automaton base's reached-route-destination handler.
    fn base_automaton_handle_reached_route_destination(&self) {
        Automaton::handle_reached_route_destination(self.as_class());
    }
    /// The traffic base's network-occupant-removed handler.
    fn base_traffic_handle_network_occupant_removed(&self) {
        self.traffic().handle_network_occupant_removed(self.as_traffic_class());
    }
    /// The automaton base's dispatch handler.
    fn base_automaton_handle_dispatched(&self, p: &Vector3, occ: Option<&Rc<dyn OccupantInterface>>) {
        automaton_handle_dispatched(self.as_emergency_class(), p, occ);
    }
    /// Whether this automaton should collide with `other`, per the automaton base.
    fn base_automaton_should_collide(&self, other: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        Automaton::should_collide(self.as_class(), other)
    }
    /// Extra debug text from the vehicle base.
    fn base_vehicle_get_debug_extra_text(&self) -> EngineString {
        Vehicle::get_debug_extra_text(self.as_vehicle_class())
    }
    /// Writes the vehicle base's state to the stream.
    fn base_vehicle_write(&self, os: &dyn OStream) -> bool {
        Vehicle::write(self.as_vehicle_class(), os)
    }
    /// Reads the vehicle base's state from the stream.
    fn base_vehicle_read(&self, is: &dyn IStream) -> bool {
        Vehicle::read(self.as_vehicle_class(), is)
    }
    /// The automaton base's removal of a model instance.
    fn base_automaton_remove_model_instance(&self, m: &Rc<dyn ModelInstanceAnimatedInterface>) {
        self.automaton().remove_model_instance(self.as_class(), m);
    }
}

fn state_id(s: &RefCell<tAutomataState>) -> u32 {
    s.borrow().base().qword_8.trunc::<u32>()
}

fn same_state(a: Option<&Rc<RefCell<tAutomataState>>>, b: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        _ => false,
    }
}

fn same_automaton(a: Option<&Rc<dyn AutomatonInterface>>, b: Option<&Rc<dyn AutomatonInterface>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
        _ => false,
    }
}

fn zero3() -> Vector3 {
    Vector3 { x: 0.0, y: 0.0, z: 0.0 }
}

/// A `DispatchLocation` of kind 1: a world point, given by its x, y and z floats.
fn location_point(p: &Vector3) -> DispatchLocation {
    DispatchLocation { kind: 1, occupant: None, words: [p.x.to_bits(), p.y.to_bits(), p.z.to_bits(), 0] }
}

/// A `DispatchLocation` of kind 0: an occupant, held in `occupant`.
fn location_occupant(o: Option<Rc<dyn OccupantInterface>>) -> DispatchLocation {
    DispatchLocation { kind: 0, occupant: o, words: [0; 4] }
}

/// Evaluates the teleport tween. The elapsed fraction `t` is clamped to at most 1.0 and becomes 0 when negative, then the value is interpolated from `start` to `end`. When the duration is not above 0, `end` is returned.
pub fn teleport_opacity(t: [f32; 4]) -> f32 {
    let [start, end, dur, elapsed] = t;
    if dur > 0.0 {
        let x = elapsed / dur;
        let m = if 1.0f32 < x { 1.0f32 } else { x };
        let c = if x < 0.0 { 0.0 } else { m };
        c * (end - start) + start
    } else {
        end
    }
}

/// Tests whether `pos` is at least `limit` (scaled by 16) away from `src` in 3D, using the Euclidean distance.
pub fn teleport_far_enough(pos: &[f32; 3], src: &Vector3, limit: u8) -> bool {
    let dx = pos[0] - src.x;
    let dy = pos[1] - src.y;
    let dz = pos[2] - src.z;
    let dist = (dz * dz + (dx * dx + dy * dy)).sqrt();
    dist >= ((i32::from(limit) << 4).to_f32_lossy())
}

/// Default speed: the u32 tuning value converted to float and divided by 3600.
pub fn init_speed(tuning_178: u32) -> f32 {
    i64::from(tuning_178).to_f32_lossy() * SPEED_SCALE
}

impl EmergencyVehicle {
    /// Builds the emergency vehicle around a base vehicle, which starts with no manager and key 0. The emergency-specific fields are zeroed.
    pub fn new(base: Vehicle) -> Self {
        EmergencyVehicle {
            base,
            st: RefCell::new(EmergencyState::default()),
            source: RefCell::new(None),
            lights: RefCell::new(None),
            pullover: RefCell::new(None),
        }
    }

    /// Initialises the vehicle. Returns true at once when the occupant is already initialised, and false when the base init fails. With flag 0x80 set, turns the emergency lights on, sets the default speed from the tuning value (see [`init_speed`]), and sets the speed to 1.0. Returns true.
    pub fn init(this: &dyn EmergencyVehicleClass) -> bool {
        if this.automaton().occ.is_initialized() {
            return true;
        }
        if !this.base_vehicle_init() {
            return false;
        }
        if !this.check_automata_flag(0x80) {
            return true;
        }
        this.show_emergency_lights(true);
        let v = init_speed(with_tuning_params(|p| p.value_178));
        this.automaton().put_default_speed(v);
        this.set_speed(v, 1.0);
        true
    }

    /// Shuts down the vehicle. Releases the source occupant and the lights model (clearing the lights reference before release), posts a siren-stop message, then runs the base shutdown.
    pub fn shutdown(this: &dyn EmergencyVehicleClass) -> bool {
        let e = this.emergency();
        let s = e.source.borrow_mut().take();
        drop(s);
        let l = e.lights.borrow_mut().take();
        drop(l);
        if let Some(sse) = sse() {
            sse.post(SSE_SIREN_STOP, source_id(this), 0, 0, 0);
        }
        this.base_vehicle_shutdown()
    }

    /// Runs the base animation tick. With flag 0x80 set and the vehicle not marked for removal, updates the surrounding-automata removal using the tuning value as u8, and updates the siren with the position components truncated to integers. Returns the base result.
    pub fn do_animation_tick(this: &dyn EmergencyVehicleClass, ticks: u32, dt: f32) -> bool {
        let r = this.base_vehicle_do_animation_tick(ticks, dt);
        if !this.check_automata_flag(0x80) {
            return r;
        }
        if this.get_marked_for_remove() {
            return r;
        }
        let occ = this.traffic().network_occupant.borrow().clone();
        let depth = i32::from(with_tuning_params(|p| p.bytes_17c[0]));
        this.remove_surrounding_automata(occ.as_ref(), depth);
        if let Some(sse) = sse() {
            let p = this.automaton().position.get();
            sse.post(SSE_SIREN_UPDATE, source_id(this), cvttss2si64(p.x), cvttss2si64(p.y), cvttss2si64(p.z));
        }
        r
    }

    /// Runs the current state's tick. Returns false when the state stack is empty or there is no current state. States 100 to 103 run the en-route, repathing, handling-event and teleport ticks. Any other state runs the base state tick.
    pub fn do_state_tick(this: &dyn EmergencyVehicleClass, dt: f32) -> bool {
        if this.automaton().state_stack.borrow().is_empty() {
            return false;
        }
        let s = this.get_state();
        let Some(st) = &s else { return false };
        match state_id(st) {
            100 => this.do_en_route_tick(dt),
            101 => this.do_repathing_tick(dt),
            102 => this.do_handling_event_tick(dt),
            103 => this.do_teleport_tick(dt),
            _ => {
                if this.base_vehicle_do_state_tick(dt) {
                    return true;
                }
                let now = this.get_state();
                !same_state(s.as_ref(), now.as_ref())
            }
        }
    }

    /// When there is no network occupant, looks up the occupant at the vehicle's current cell on the traffic network and sets the path accordingly. Returns whether a network occupant is now set.
    pub fn validate_network_occupant(this: &dyn EmergencyVehicleClass) -> bool {
        if this.traffic().network_occupant.borrow().is_some() {
            return true;
        }
        let mut p = [0.0f32; 3];
        this.get_position(&mut p);
        let city = ctx().city();
        let (mut x, mut z) = (0i32, 0i32);
        city.position_to_cell(p[0], p[2], &mut x, &mut z);
        let map = city.get_traffic_network().expect("GetTrafficNetwork (not checked)");
        let occ = map.find_network_occupant(x, z);
        TrafficAutomatonClass::set_path(this, occ.as_ref(), 0, None, false);
        this.traffic().network_occupant.borrow().is_some()
    }

    /// Runs the en-route tick. When both this vehicle and the leader have flag 0x20 set and a route remains, the leader is replaced by the one found via `FindLeader`.
    pub fn do_en_route_tick(this: &dyn EmergencyVehicleClass, dt: f32) -> bool {
        if !this.get_reached_destination() && this.traffic().network_occupant.borrow().is_some() {
            if this.check_automata_flag(0x2000) {
                this.base_traffic_do_straight_line_tick(dt);
            } else {
                this.base_vehicle_do_path_tick(dt);
            }
        }
        if this.get_reached_destination() && !this.get_marked_for_remove() && !this.choose_new_destination() {
            if Automaton::get_special_route_flag(this.as_class()) {
                this.handle_reached_route_destination();
            } else {
                this.remove(false);
            }
        }
        if !Self::validate_network_occupant(this) {
            this.remove(false);
            return true;
        }
        if this.traffic().route_info.borrow().is_empty() {
            return true;
        }
        if !this.check_automata_flag(0x20) {
            return true;
        }
        let leader = this.automaton().leader.borrow().clone();
        let Some(l) = &leader else { return true };
        if !l.check_automata_flag(0x20) {
            return true;
        }
        let found = TrafficAutomatonClass::find_leader(this);
        if same_automaton(leader.as_ref(), found.as_ref()) {
            return true;
        }
        *this.automaton().leader.borrow_mut() = found;
        drop(leader);
        true
    }

    /// Posts a path-blocked message carrying the dispatch type and the repath attempts, with the vehicle's occupant attached. The message service is not null-checked.
    pub fn send_path_blocked_message(this: &dyn EmergencyVehicleClass) {
        let ms = ms2().expect("SL::spMS2 (not checked)");
        ms.post(
            &msg::PathBlocked {
                dispatch_type: this.get_dispatch_type(),
                data2: u32::from(this.emergency().repath_attempts()),
                occupant: this.as_occupant(),
            },
            false,
        );
    }

    /// Repathing tick. The city's vehicle manager is consulted first. If the network occupant is invalid or no repath attempt has been made yet, dispatches the vehicle to its source. When dispatch succeeds, sets the dispatch state to 3, pops the state and resets attempts to 0. Otherwise increments the attempts (u8). While attempts are within the tuning limit, sends a path-blocked message and pushes state 7 with the tuning delay times 1000. Beyond the limit, or when invalid with attempts, removes the vehicle. Returns true.
    pub fn do_repathing_tick(this: &dyn EmergencyVehicleClass, _dt: f32) -> bool {
        let city = ctx().city();
        let vm = city.get_vehicle_manager();
        let e = this.emergency();
        if Self::validate_network_occupant(this) || e.repath_attempts() == 0 {
            if let Some(vm) = &vm {
                let from = location_occupant(None);
                let to = location_point(&e.dispatch_destination());
                let me = this.me_automaton();
                if vm.dispatch_existing(me.as_ref(), &from, &to, 0, 3).is_some() {
                    this.set_dispatch_state(DispatchManagerDispatchState(3));
                    this.pop_state();
                    e.put_repath_attempts(0);
                    return true;
                }
            }
            let n = e.repath_attempts().wrapping_add(1);
            e.put_repath_attempts(n);
            let (limit, secs) = with_tuning_params(|p| (p.bytes_174[1], p.float_170));
            if n <= limit {
                Self::send_path_blocked_message(this);
                this.push_state(7, None, secs * 1000.0f32, false, 0, 0, None);
                return true;
            }
        }
        this.remove(false);
        true
    }

    /// Handling-event tick is a no-op and always returns true.
    pub fn do_handling_event_tick(_dt: f32) -> bool {
        true
    }

    /// Teleport tick. Proceeds only while the teleport opacity (see [`teleport_opacity`]) is at most 0.6; a NaN opacity returns early. Unless marked for removal, sets opacity to 1.0 with the tuning fade. With a source occupant and the vehicle at least the tuning distance from it (see [`teleport_far_enough`]), sets dispatch state 6 and asks the vehicle manager to dispatch the vehicle to its source. On success, resets repath attempts to 0 and sets state 0 with no timeout; otherwise removes the vehicle. When closer than that or without a source, removes the vehicle. Returns true.
    pub fn do_teleport_tick(this: &dyn EmergencyVehicleClass, _dt: f32) -> bool {
        let opacity = teleport_opacity(this.automaton().rd(|s| s.opacity_tween));
        if !(opacity <= TELEPORT_OPACITY) {
            return true;
        }
        if this.get_marked_for_remove() {
            return true;
        }
        let fade = with_tuning_params(|p| p.floats_120[5]);
        this.set_opacity(1.0, fade);
        let e = this.emergency();
        let src = e.source.borrow().clone();
        let Some(src) = src else {
            this.remove(false);
            return true;
        };
        let mut a = [0.0f32; 3];
        src.get_position(&mut a);
        let a = Vector3 { x: a[0], y: a[1], z: a[2] };
        let mut b = [0.0f32; 3];
        this.get_position(&mut b);
        if !teleport_far_enough(&b, &a, with_tuning_params(|p| p.bytes_174[0])) {
            this.remove(false);
            return true;
        }
        this.set_dispatch_state(DispatchManagerDispatchState(6));
        let city = ctx().city();
        let Some(vm) = city.get_vehicle_manager() else {
            this.remove(false);
            return true;
        };
        let from = location_point(&this.automaton().position.get());
        let to = location_occupant(e.source.borrow().clone());
        let me = this.me_automaton();
        if vm.dispatch_existing(me.as_ref(), &from, &to, 2, 2).is_some() {
            e.put_repath_attempts(0);
            this.set_state(0, None, -1.0, false, 0, 0, None);
        } else {
            this.remove(false);
        }
        drop(vm);
        true
    }

    /// Player-drive tick defers to the base vehicle behaviour.
    pub fn do_player_drive_tick(this: &dyn EmergencyVehicleClass, dt: f32) -> bool {
        this.base_vehicle_do_player_drive_tick(dt)
    }

    /// Updates attraction. For vehicles with flag 0x80 or behavior 52, the controller is cleared and released; otherwise the base attraction update runs.
    pub fn update_attraction(this: &dyn EmergencyVehicleClass) {
        if !this.check_automata_flag(0x80) && this.get_behavior() != 52 {
            this.base_automaton_update_attraction();
            return;
        }
        let c = this.automaton().controller.borrow_mut().take();
        drop(c);
    }

    /// Handles a player drive command. Command 9 on release toggles the emergency lights, turning them on when no lights model is present. Other commands go to the base vehicle.
    pub fn handle_player_drive_command(
        this: &dyn EmergencyVehicleClass,
        cmd: Automaton_ePlayerDriveCommand,
        pressed: bool,
    ) -> bool {
        if cmd.0 == 9 && !pressed {
            let off = this.emergency().lights.borrow().is_none();
            this.show_emergency_lights(off);
            return true;
        }
        this.base_vehicle_handle_player_drive_command(cmd, pressed)
    }

    /// Handles entering a state. State 103 sets opacity to 0.0 with the tuning fade. State 16 runs the base enter handling, sets the dispatch state to 3, sends callback 7 with the current dispatch state, turns the lights off, stops the siren and returns true. State 52 turns the lights on. Then, including when there is no state, the base enter handling runs.
    pub fn handle_enter_state(this: &dyn EmergencyVehicleClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        if let Some(st) = s {
            match state_id(st) {
                103 => {
                    let fade = with_tuning_params(|p| p.floats_120[5]);
                    this.set_opacity(0.0, fade);
                }
                16 => {
                    this.base_vehicle_handle_enter_state(s);
                    this.emergency().put_dispatch_state(3);
                    let d = this.get_dispatch_state().0;
                    this.send_callback_msg(7, d);
                    this.show_emergency_lights(false);
                    if let Some(sse) = sse() {
                        sse.post(SSE_SIREN_STOP, source_id(this), 0, 0, 0);
                    }
                    return true;
                }
                52 => this.show_emergency_lights(true),
                _ => {}
            }
        }
        this.base_vehicle_handle_enter_state(s)
    }

    /// Handles leaving a state. Leaving state 16 or 52 turns the lights off. Then the traffic automaton's exit handling runs.
    pub fn handle_exit_state(this: &dyn EmergencyVehicleClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        if let Some(st) = s {
            let id = state_id(st);
            if id == 16 || id == 52 {
                this.show_emergency_lights(false);
            }
        }
        this.base_traffic_handle_exit_state(s)
    }

    /// Handles reaching the route destination. With flag 0x80 and dispatch state 3, sends callback 5 with 0. If not close enough to the dispatch destination, sets dispatch state 1, resets repath attempts, sets state 101 with no timeout, and pushes state 7 with the tuning delay times 1000. If close enough, clears flag 4, resets repath attempts, sets opacity to 1.0 with no fade, sets state 102, sets flag 0x4000 and sets dispatch state 5. Dispatch state 1 does nothing. Otherwise the base handling runs.
    pub fn handle_reached_route_destination(this: &dyn EmergencyVehicleClass) {
        if this.check_automata_flag(0x80) {
            let e = this.emergency();
            if e.dispatch_state() == 3 {
                this.send_callback_msg(5, 0);
                if !this.close_enough_to_dispatch_destination() {
                    this.set_dispatch_state(DispatchManagerDispatchState(1));
                    e.put_repath_attempts(0);
                    this.set_state(101, None, -1.0, false, 0, 0, None);
                    let secs = with_tuning_params(|p| p.float_170);
                    this.push_state(7, None, secs * 1000.0f32, false, 0, 0, None);
                    return;
                }
                this.set_automata_flag(4, false);
                e.put_repath_attempts(0);
                this.set_opacity(1.0, 0.0);
                this.set_state(102, None, -1.0, false, 0, 0, None);
                this.set_automata_flag(0x4000, true);
                this.set_dispatch_state(DispatchManagerDispatchState(5));
                return;
            }
            if e.dispatch_state() == 1 {
                return;
            }
        }
        this.base_automaton_handle_reached_route_destination();
    }

    /// Handles removal of the network occupant. With flag 0x80, handles reaching the route destination. Otherwise the traffic automaton's handling runs.
    pub fn handle_network_occupant_removed(this: &dyn EmergencyVehicleClass) {
        if !this.check_automata_flag(0x80) {
            this.base_traffic_handle_network_occupant_removed();
            return;
        }
        this.handle_reached_route_destination();
    }

    /// Appends a route to the nearest road. Looks at roads around the cell containing `p` within the tuning distance and builds a path finder from that cell with travel type 2, zero density, flags 1 and 2, trip destination filter 3, and the current route. For each road in order, measures its occupied cell's squared 2D distance from the cell of `p`. When it is closer than the best so far, clears the route, sets the end rect to that road cell and finds a path. A result of 1 keeps that route and distance. The best route is appended to the vehicle's route. The path finder is never released.
    pub fn append_route_to_nearby_road(this: &dyn EmergencyVehicleClass, x: i32, z: i32, p: &Vector3) {
        let map = ctx().traffic_network_map();
        let city = ctx().city();
        let mut roads: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(p.x, p.z, &mut cx, &mut cz);
        let rect = GridRect { x1: cx, y1: cz, x2: cx, y2: cz };
        let radius = i32::from(with_tuning_params(|p| p.bytes_174[0]));
        let n = map.get_surrounding_roads_in_rect(&mut roads, &rect, radius, 0, 0x1c49);
        if (n.trunc::<u8>()) == 0 {
            return;
        }
        let mut pf: Option<Rc<dyn PathFinderInterface>> = None;
        ctx().traffic_sim().create_path_finder(&mut pf);
        let pf = pf.expect("CreatePathFinder (not checked)");
        let route: Rc<RefCell<VecDeque<PathFinder_RouteData>>> = Rc::new(RefCell::new(VecDeque::new()));
        let mut best: VecDeque<PathFinder_RouteData> = VecDeque::new();
        pf.set_start_rect(GridRect { x1: x, y1: z, x2: x, y2: z });
        pf.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(2), true);
        pf.set_traffic_density(0);
        pf.set_flag(PathFinder_TripSettings(1));
        pf.set_flag(PathFinder_TripSettings(2));
        pf.set_trip_destination_filter(PathFinder_TripDestinationFilter(3));
        pf.set_route_info(Some(route.clone()));
        let cell = [cx.to_f32_lossy(), cz.to_f32_lossy()];
        if !roads.is_empty() {
            let mut best_dist = f32::MAX;
            let mut found = false;
            for r in &roads {
                let (mut ox, mut oz) = (0u32, 0u32);
                r.get_occupied_cell(&mut ox, &mut oz);
                let oc = [ox.to_f32_lossy(), oz.to_f32_lossy()];
                let d = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line_squared_2d(&cell, &oc);
                if best_dist > d {
                    route.borrow_mut().clear();
                    pf.set_end_rect(GridRect {
                        x1: ox.cast_signed(),
                        y1: oz.cast_signed(),
                        x2: ox.cast_signed(),
                        y2: oz.cast_signed(),
                    });
                    if pf.find_path() == 1 {
                        best = route.borrow().clone();
                        best_dist = d;
                        found = true;
                    }
                }
            }
            if found {
                this.traffic().route_info.borrow_mut().extend(best.iter().copied());
            }
        }
    }

    /// Handles dispatch. Runs the base automaton dispatch handling and sets the destination to `p`. If flag 0x400 is set, clears it and sets opacity to 1.0 with no fade. The source occupant is replaced when one is given and kept when none is. With a non-empty route, the first occupant on the last route cell with network flag 0x304 makes it append a route to a nearby road from that cell's coordinates and `p`.
    pub fn handle_dispatched(this: &dyn EmergencyVehicleClass, p: &Vector3, occ: Option<&Rc<dyn OccupantInterface>>) {
        this.base_automaton_handle_dispatched(p, occ);
        let e = this.emergency();
        e.put_dispatch_destination(*p);
        if this.check_automata_flag(0x400) {
            this.set_automata_flag(0x400, false);
            this.set_opacity(1.0, 0.0);
        }
        if let Some(o) = occ {
            let old = e.source.borrow_mut().replace(o.clone());
            drop(old);
        }
        let last = this.traffic().route_info.borrow().back().copied();
        let Some(last) = last else { return };
        let Some(map) = ctx().try_traffic_network_map() else { return };
        let (cx, cz) = (i32::from(last.x), i32::from(last.z));
        let mut t = map.safe_get_tile_info_at_cell(cx, cz);
        while let Some(info) = t {
            let ti = tile_info(&info);
            let no = ti.network_occupant().expect("TileInfo +0x0 (not checked)");
            if no.has_any_network_flag(0x304) {
                Self::append_route_to_nearby_road(this, cx, cz, p);
                return;
            }
            t = ti.next();
        }
    }

    /// Returns the vehicle to its source occupant, unless it is already in dispatch state 6 or a state 16 is on the stack. Then sets dispatch state 6 and pushes state 103 with no timeout.
    pub fn return_to_source_occupant(this: &dyn EmergencyVehicleClass) {
        if this.get_dispatch_state().0 == 6 {
            return;
        }
        if this.find_state(16).is_some() {
            return;
        }
        this.set_dispatch_state(DispatchManagerDispatchState(6));
        this.push_state(103, None, -1.0, false, 0, 0, None);
    }

    /// Debug text: the base vehicle's text, the dispatch state's name and, with flag 0x200, the repath attempts count. Returns a fresh string.
    pub fn get_debug_extra_text(this: &dyn EmergencyVehicleClass) -> EngineString {
        let base = this.base_vehicle_get_debug_extra_text();
        let mut s = base.as_str().to_string();
        match this.emergency().dispatch_state() {
            0 => s.push_str(" [at station]"),
            2 => s.push_str(" [done]"),
            3 => s.push_str(" [en route]"),
            4 => s.push_str(" [no resources]"),
            1 => s.push_str(" [route blocked]"),
            5 => s.push_str(" [handling event]"),
            6 => s.push_str(" [returning home]"),
            _ => {}
        }
        if this.check_automata_flag(0x200) {
            let _ = write!(s, " repath attempts: {}", this.emergency().repath_attempts());
        }
        EngineString::from(s.as_str())
    }

    /// Collision check. Without flag 0x80, defers to the base. Never collides with itself or with nothing. Does not collide with an automaton lacking flag 0x80. Collides with one lacking flag 0x20. Otherwise collides only when this vehicle has no route and fewer than 3 lookahead nodes.
    pub fn should_collide(this: &dyn EmergencyVehicleClass, other: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        if !this.check_automata_flag(0x80) {
            return this.base_automaton_should_collide(other);
        }
        let Some(o) = other else { return false };
        if let Some(me) = this.me_automaton()
            && Rc::as_ptr(&me).cast::<()>() == Rc::as_ptr(o).cast::<()>()
        {
            return false;
        }
        if !o.check_automata_flag(0x80) {
            return false;
        }
        if !o.check_automata_flag(0x20) {
            return true;
        }
        if !this.traffic().route_info.borrow().is_empty() {
            return false;
        }
        this.traffic().lookahead.borrow().len() < 3
    }

    /// Sets the dispatch state, unless it is unchanged or a state 16 is on the stack. Stores it and sends callback 7 with the new state. State 1 stops the siren and sends a path-blocked message. State 3 sets state 100 with no timeout, sets flags 0x80, `0x1_0000`, 0x800 and 0x1000, turns the lights on, and starts siren sound `0xea451903` with variant `0x29de9021` for occupant group `0x4228`, variant `0x09dc5728` for group `0x4202`, and no variant otherwise. State 6 sets state 0 with no timeout, clears flag 0x80, sets `0x1_0000`, clears 0x800 and 0x1000, and turns the lights off. State 6 then stops the siren, as do states 0, 2, 4 and 5.
    pub fn set_dispatch_state(this: &dyn EmergencyVehicleClass, st: DispatchManagerDispatchState) {
        let a2 = st.0;
        let e = this.emergency();
        if e.dispatch_state() == a2 {
            return;
        }
        if this.find_state(16).is_some() {
            return;
        }
        e.put_dispatch_state(a2);
        let d = this.get_dispatch_state().0;
        this.send_callback_msg(7, d);
        if a2 > 6 {
            return;
        }
        let sse = sse();
        match a2 {
            1 => {
                if let Some(s) = &sse {
                    s.post(SSE_SIREN_STOP, source_id(this), 0, 0, 0);
                }
                Self::send_path_blocked_message(this);
            }
            3 => {
                this.set_state(100, None, -1.0, false, 0, 0, None);
                this.set_automata_flag(0x80, true);
                this.set_automata_flag(0x1_0000, true);
                this.set_automata_flag(0x800, true);
                this.set_automata_flag(0x1000, true);
                this.show_emergency_lights(true);
                // The occupant interface of this vehicle is reached through `as_occupant`,
                // which is the embedded occupant part.
                let occ = this.as_occupant().expect("cSC4EmergencyVehicle as cISC4Occupant");
                let id = if occ.is_occupant_group(0x4228) {
                    SIREN_ID_A
                } else if occ.is_occupant_group(0x4202) {
                    SIREN_ID_B
                } else {
                    0
                };
                if let Some(s) = &sse
                    && id != 0
                {
                    s.post(SSE_SIREN_START, id, i64::from(source_id(this)), 0, 0);
                }
            }
            _ => {
                if a2 == 6 {
                    this.set_state(0, None, -1.0, false, 0, 0, None);
                    this.set_automata_flag(0x80, false);
                    this.set_automata_flag(0x1_0000, true);
                    this.set_automata_flag(0x800, false);
                    this.set_automata_flag(0x1000, false);
                    this.show_emergency_lights(false);
                }
                if let Some(s) = &sse {
                    s.post(SSE_SIREN_STOP, source_id(this), 0, 0, 0);
                }
            }
        }
    }

    /// Whether the vehicle is close enough to its dispatch destination: its position must be within the tuning distance (scaled by 16) of the destination, and no network occupant with flag 0x304 may sit on the vehicle's own cell.
    pub fn close_enough_to_dispatch_destination(this: &dyn EmergencyVehicleClass) -> bool {
        let d = this.get_dispatch_destination();
        let pos = this.automaton().position.get();
        if !close_enough_with(&d, &pos, with_tuning_params(|p| p.bytes_174[0])) {
            return false;
        }
        let city = ctx().city();
        let (mut x, mut z) = (0i32, 0i32);
        city.position_to_cell(pos.x, pos.z, &mut x, &mut z);
        let map = ctx().traffic_network_map();
        let mut t = map.safe_get_tile_info_at_cell(x, z);
        while let Some(info) = t {
            let ti = tile_info(&info);
            let no = ti.network_occupant().expect("TileInfo +0x0 (not checked)");
            if no.has_any_network_flag(0x304) {
                return false;
            }
            t = ti.next();
        }
        true
    }

    /// Shows or hides the emergency lights, acting only when the lights model's presence differs from `on`. Any existing pull-over controller is deactivated, removed from the controller manager, shut down and released. Turning off removes and releases the lights model. Turning on loads the lights model and adds a pull-over controller from the `automata_pullover` template. With behavior 16, starts sound 11 when turning on and ends it when turning off.
    pub fn show_emergency_lights(this: &dyn EmergencyVehicleClass, on: bool) {
        let e = this.emergency();
        let has = e.lights.borrow().is_some();
        if !(has ^ on) {
            return;
        }
        let city = ctx().city();
        let mgr = city.get_automata_controller_manager();
        let ctl = e.pullover.borrow().clone();
        if let Some(c) = ctl {
            c.activate(false);
            mgr.as_ref().expect("GetAutomataControllerManager (not checked)").remove_controller_instance(Some(&c));
            c.shutdown();
            let old = e.pullover.borrow_mut().take();
            drop(old);
        }
        if on {
            let occ = this.as_occupant();
            let name = EngineString::from(PULLOVER_TEMPLATE);
            let c = mgr
                .as_ref()
                .expect("GetAutomataControllerManager (not checked)")
                .add_controller_from_template_name(occ.as_ref(), &name, None);
            let same = match (&*e.pullover.borrow(), &c) {
                (Some(a), Some(b)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>(),
                (None, None) => true,
                _ => false,
            };
            if !same {
                let old = std::mem::replace(&mut *e.pullover.borrow_mut(), c);
                drop(old);
            }
            let old = e.lights.borrow_mut().take();
            drop(old);
            this.load_auxiliary_model(2, &e.lights);
        } else {
            let m = e.lights.borrow().clone();
            if let Some(m) = &m {
                this.base_automaton_remove_model_instance(m);
            }
            let old = e.lights.borrow_mut().take();
            drop(old);
        }
        if this.get_behavior() != 16 {
            return;
        }
        let a = ::av_lib::sl_accessor::aems().expect("SL::AEMS() (not checked)");
        if on {
            a.start_sound(AEMSEvents_AEMSEventType(11));
        } else {
            a.end_sound(AEMSEvents_AEMSEventType(11));
        }
    }

    /// Motion blur is never shown; always returns true.
    pub fn show_motion_blur(_on: bool) -> bool {
        true
    }

    /// Writes the vehicle as version 2 (u16), then the base vehicle data, the destination, the source occupant, repath attempts (u8), call number (u16) and dispatch state (u32). Returns the base write result.
    pub fn write(this: &dyn EmergencyVehicleClass, os: &dyn OStream) -> bool {
        os.set_uint16(2);
        let r = this.base_vehicle_write(os);
        if !r {
            return r;
        }
        let e = this.emergency();
        ::av_lib::load_save_help::write_s3d_vector3(os, &e.dispatch_destination());
        let src = e.source.borrow().clone();
        let su = os;
        ::av_lib::load_save::write_serializable_rc(su, src.as_ref());
        os.set_uint8(e.repath_attempts());
        os.set_uint16(e.call_number());
        os.set_uint32(e.dispatch_state());
        r
    }

    /// Reads the vehicle. Fails unless the stream version is 2 and the base read succeeds. Then reads the destination, source occupant, repath attempts, call number and dispatch state; a short tail leaves the earlier values in place.
    pub fn read_checked(
        this: &dyn EmergencyVehicleClass,
        is: &dyn IStream,
    ) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        let mut ver = 0u16;
        is.get_uint16(&mut ver);
        if ver != 2 {
            return Err(LoadError::UnsupportedVersion { expected: 2, got: u32::from(ver) });
        }
        if !this.base_vehicle_read(is) {
            return Err(LoadError::InvalidData("emergency vehicle base record"));
        }
        let e = this.emergency();
        let mut d = e.dispatch_destination();
        ::av_lib::load_save_help::read_s3d_vector3(is, &mut d);
        e.put_dispatch_destination(d);
        let src: Option<Rc<dyn OccupantInterface>> =
            ::av_lib::load_save::read_serializable_as(is, IID_SOURCE_OCCUPANT, false).ok().flatten();
        *e.source.borrow_mut() = src;
        let mut b = e.repath_attempts();
        is.get_uint8(&mut b);
        e.put_repath_attempts(b);
        let mut c = e.call_number();
        is.get_uint16(&mut c);
        e.put_call_number(c);
        let mut st = 0u32;
        is.get_uint32(&mut st);
        e.put_dispatch_state(st);
        Ok(())
    }

    /// Boolean form of [`Self::read_checked`] for the stream contract.
    pub fn read(this: &dyn EmergencyVehicleClass, is: &dyn IStream) -> bool {
        Self::read_checked(this, is).is_ok()
    }

    /// Returns the vehicle's call number.
    pub fn get_call_number(&self) -> u16 {
        self.call_number()
    }

    /// Sets the vehicle's call number.
    pub fn set_call_number(&self, n: u16) {
        self.put_call_number(n);
    }

    /// Returns the vehicle's current dispatch state.
    pub fn get_dispatch_state(&self) -> DispatchManagerDispatchState {
        DispatchManagerDispatchState(self.dispatch_state())
    }

    /// Returns the destination the vehicle is dispatched to.
    pub fn get_dispatch_destination(&self) -> Vector3 {
        self.dispatch_destination()
    }

    /// Consumes the vehicle; its members are released when the struct is dropped, via Rust ownership.
    pub fn destroy(self) {}
}

#[cfg(test)]
mod tests_dispatch_destination;
#[cfg(test)]
mod tests_math;

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<EmergencyState>();
    };

    #[test]
    fn default_state_is_zeroed() {
        let s = EmergencyState::default();
        assert_eq!((s.repath_attempts, s.call_number, s.dispatch_state), (0, 0, 0));
        assert_eq!(s.dispatch_destination, zero3());
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let truck = crate::automata_leaves::SC4FireTruckCom::new();
        let v = truck.emergency();
        v.put_call_number(v.call_number() + 5);
        v.put_dispatch_state(u32::from(v.call_number()));
        v.put_repath_attempts(v.repath_attempts().wrapping_add(255));
        assert_eq!((v.get_call_number(), v.get_dispatch_state().0, v.repath_attempts()), (5, 5, 255));
        let p = Vector3 { x: 1.0, y: 2.0, z: 3.0 };
        v.put_dispatch_destination(p);
        assert_eq!(v.get_dispatch_destination(), p);
    }
}
