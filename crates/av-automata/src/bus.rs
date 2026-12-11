//! Bus vehicle that stops at bus stops. `handle_exit_network` pushes the stop-at-station state when it leaves the network into a lot whose building is in occupant group 0x1301, and `do_stop_at_station_tick` picks up waiting pedestrians.
//! The struct, a trait of the class slots over `VehicleClass`, and the bodies taking `this` as that trait. The object comes with the COM director.

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_iface::*;

use crate::automata::with_s_random;
use crate::traffic_automata::TrafficAutomaton;
use crate::vehicle::{Vehicle, VehicleClass};

/// Class ID of the bus: 0xaa9f4a3d.
pub const CLSID_BUS: u32 = 0xaa9f_4a3d;
/// Stream version written by `write` and required by `read`.
const STREAM_VERSION: u16 = 2;
/// Occupant group of a bus stop building.
pub const BUS_STOP_OCCUPANT_GROUP: u32 = 0x1301;
/// Stop-at-station state pushed when the bus leaves the network at a stop.
pub const STATE_STOP_AT_STATION: u32 = 30;
/// Duration of the stop-at-station state.
pub const STOP_AT_STATION_TIME: f32 = 5000.0;
/// Occupant type of the waiting passengers that `do_stop_at_station_tick` looks for.
pub const PASSENGER_OCCUPANT_TYPE: u32 = 0x496e_5783;
/// Interface ID of the `AutomatonInterface` interface.
pub const IID_AUTOMATON: u32 = 0xa9b4_0f05;
/// Behavior value that identifies a waiting passenger.
pub const PASSENGER_BEHAVIOR: u32 = 4;
/// Half side of the pick-up box around the bus.
const PICKUP_HALF: f32 = 16.0;
const PICKUP_HALF_NEG: f32 = -16.0;

/// The bus: a vehicle with no fields of its own beyond the base vehicle.
pub struct Bus {
    /// The base vehicle state.
    pub vehicle: Vehicle,
}

/// The slots Bus calls on `this` beyond `VehicleClass`. Defaults are the base bodies.
pub trait BusClass: VehicleClass {
    /// The embedded class.
    fn bus(&self) -> &Bus;
    /// The object as this trait (for the default bodies).
    fn as_bus_class(&self) -> &dyn BusClass;
    /// Inherited from the traffic automaton; the bus does not override it.
    fn choose_random_path(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32) -> bool {
        self.traffic().choose_random_path(self.as_traffic_class(), occ, key)
    }
}

impl Bus {
    /// Wraps a vehicle the caller built (with no network and a zero key). The bus adds no state of its own.
    pub fn new(vehicle: Vehicle) -> Self {
        Bus { vehicle }
    }

    /// Returns the bus class ID, 0xaa9f4a3d.
    pub fn get_gzclsid() -> u32 {
        CLSID_BUS
    }

    /// Initialises the bus by delegating to the base vehicle's init.
    pub fn init(this: &dyn BusClass) -> bool {
        Vehicle::init(this.as_vehicle_class())
    }

    /// Shuts the bus down by delegating to the base vehicle's shutdown.
    pub fn shutdown(this: &dyn BusClass) -> bool {
        Vehicle::shutdown(this.as_vehicle_class())
    }

    /// When the bus leaves the network into a lot whose building is in bus-stop occupant group 0x1301 and a random path can be chosen, pushes the stop-at-station state (state 30, duration 5000.0, no extra arguments) and returns true.
    /// Otherwise defers to the traffic automaton's handling.
    /// The building handle taken for the check is dropped at the end of the call.
    pub fn handle_exit_network(
        this: &dyn BusClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        lot: Option<&Rc<dyn LotInterface>>,
        rect: &GridRect<i32>,
    ) -> bool {
        if let Some(l) = lot
            && let Some(b) = l.get_building()
        {
            let o = b.as_occupant();
            if o.is_occupant_group(BUS_STOP_OCCUPANT_GROUP) && this.choose_random_path(occ, key) {
                this.push_state(STATE_STOP_AT_STATION, None, STOP_AT_STATION_TIME, false, 0, 0, None);
                return true;
            }
        }
        this.traffic().handle_exit_network(this.as_traffic_class(), occ, key, lot, rect)
    }

    /// Without automaton flags 0x20 and 4 (checked in that order), defers to the traffic automaton's tick, passing dt, and returns true.
    /// Otherwise, while the top state's timer is above dt, it counts down by dt. On a random roll at or below 0x7ffffffe, it looks for passenger occupants in a box of ±16 around the bus position (y range unbounded) and removes the first one whose automaton has behavior 4, then stops searching.
    /// The occupant list is released. If no passenger was picked up, or there was no list, the state is popped. Returns true.
    /// If the timer is at or below dt (or NaN), defers to the traffic automaton's tick instead.
    pub fn do_stop_at_station_tick(this: &dyn BusClass, dt: f32) -> bool {
        stop_at_station_tick(&BusHost { this }, dt)
    }

    /// Writes stream version 2, then the base vehicle's output.
    pub fn write(this: &dyn BusClass, os: &dyn OStream) -> bool {
        os.set_uint16(STREAM_VERSION);
        Vehicle::write(this.as_vehicle_class(), os)
    }

    /// Fails unless the stream version is 2. Otherwise returns the base vehicle's read result.
    pub fn read(this: &dyn BusClass, is: &dyn IStream) -> bool {
        let mut v = 0u16;
        is.get_uint16(&mut v);
        if v != STREAM_VERSION {
            return false;
        }
        Vehicle::read(this.as_vehicle_class(), is)
    }
}

/// Everything `do_stop_at_station_tick` uses on the bus, so it can be driven with fakes: the bus's slots, the top state's timer, the occupant manager, and the occupants in its list.
pub(crate) trait StopAtStationHost {
    type Occ;
    type Auto;
    /// Checks an automata flag, see `check_automata_flag`.
    fn check_automata_flag(&self, f: u32) -> bool;
    /// Base traffic-automaton tick, called directly with dt.
    fn base_tick(&self, dt: f32) -> bool;
    /// The top state's timer.
    fn timer(&self) -> f32;
    fn set_timer(&self, v: f32);
    /// The position.
    fn pos(&self) -> Vector3;
    /// The occupant manager finds occupants inside a bounding box, see `occupants_by_bbox`.
    /// The original game does not null-check the occupant manager here.
    fn occupants_by_bbox(&self, list: &mut Vec<Self::Occ>, min: &[f32; 3], max: &[f32; 3], ty: u32, mask: u32) -> bool;
    /// The occupant's the interface lookup for AutomatonInterface (0xa9b40f05).
    fn qi_automaton(&self, o: &Self::Occ) -> Option<Self::Auto>;
    /// Gets the behavior of an automaton, see `behavior`.
    fn behavior(&self, a: &Self::Auto) -> u32;
    /// Removes the automaton, passing false; see `remove`.
    fn remove(&self, a: &Self::Auto);
    /// Releases the occupant, dropping the QI's reference. See `release`.
    fn release(&self, o: &Self::Occ, a: Self::Auto);
    /// The occupant manager releases an occupant list, see `release_list`.
    fn release_list(&self, list: &mut Vec<Self::Occ>);
    /// Pops the top state, see `pop_state`.
    fn pop_state(&self);
}

/// Body of [`Bus::do_stop_at_station_tick`], written against [`StopAtStationHost`] so it can be tested with fakes.
pub(crate) fn stop_at_station_tick<H: StopAtStationHost>(h: &H, dt: f32) -> bool {
    if !h.check_automata_flag(0x20) && !h.check_automata_flag(4) {
        h.base_tick(dt);
        return true;
    }
    let timer = h.timer();
    if !(timer > dt) {
        return h.base_tick(dt);
    }
    h.set_timer(timer - dt);
    let r = with_s_random(av_iface::RandomSuper::random_uint32_uniform_raw);
    if r > 0x7fff_fffe {
        return true;
    }
    let pos = h.pos();
    let min = [pos.x + PICKUP_HALF_NEG, f32::from_bits(0xff7f_ffff), PICKUP_HALF_NEG + pos.z];
    let max = [pos.x + PICKUP_HALF, f32::from_bits(0x7f7f_ffff), pos.z + PICKUP_HALF];
    let mut list: Vec<H::Occ> = Vec::new();
    if !h.occupants_by_bbox(&mut list, &min, &max, PASSENGER_OCCUPANT_TYPE, 0xffff_ffff) {
        h.pop_state();
        return true;
    }
    let found = list.iter().any(|o| {
        let mut hit = false;
        if let Some(a) = h.qi_automaton(o) {
            if h.behavior(&a) == PASSENGER_BEHAVIOR {
                h.remove(&a);
                hit = true;
            }
            h.release(o, a);
        }
        hit
    });
    h.release_list(&mut list);
    if !found {
        h.pop_state();
    }
    true
}

/// [`StopAtStationHost`] over the real object.
struct BusHost<'a> {
    this: &'a dyn BusClass,
}

impl BusHost<'_> {
    fn top(&self) -> Rc<std::cell::RefCell<tAutomataState>> {
        self.this.automaton().state_stack.borrow().last().cloned().expect("top state (the original reads f100[-1])")
    }
}

impl StopAtStationHost for BusHost<'_> {
    type Occ = Rc<dyn OccupantInterface>;
    type Auto = Rc<dyn AutomatonInterface>;
    fn check_automata_flag(&self, f: u32) -> bool {
        self.this.check_automata_flag(f)
    }
    fn base_tick(&self, dt: f32) -> bool {
        TrafficAutomaton::do_stop_at_station_tick(self.this.as_traffic_class(), dt)
    }
    fn timer(&self) -> f32 {
        self.top().borrow().base().float_1c
    }
    fn set_timer(&self, v: f32) {
        self.top().borrow_mut().base_mut().float_1c = v;
    }
    fn pos(&self) -> Vector3 {
        self.this.automaton().position.get()
    }
    fn occupants_by_bbox(&self, list: &mut Vec<Self::Occ>, min: &[f32; 3], max: &[f32; 3], ty: u32, mask: u32) -> bool {
        let mgr = ctx().occupant_manager();
        mgr.get_occupants_by_b_box(list, Some(min), Some(max), ty, mask)
    }
    fn qi_automaton(&self, o: &Self::Occ) -> Option<Self::Auto> {
        o.as_automaton()
    }
    fn behavior(&self, a: &Self::Auto) -> u32 {
        a.get_behavior()
    }
    fn remove(&self, a: &Self::Auto) {
        a.remove(false);
    }
    fn release(&self, _o: &Self::Occ, a: Self::Auto) {
        drop(a);
    }
    fn release_list(&self, list: &mut Vec<Self::Occ>) {
        let mgr = ctx().occupant_manager();
        mgr.release_occupant_list(list);
    }
    fn pop_state(&self) {
        self.this.pop_state();
    }
}
