//! The U-Drive-It/MySim dispatcher: it holds the trip state, four locations (current, default destination, destination and route), the route, the models per type and the queue of destinations.
//! Reference-counted fields become `Rc`, and dropping the field releases the reference. Fields whose type is not yet identified stay `Rc<dyn Object>` until the owning type is known.
//! The `MySim` is held by a strong `Rc<MySim>`. The two refer to each other, forming a cycle that is broken when the `MySim` drops its reference to the dispatcher.
//! Ordered containers are `VecDeque` and `BTreeMap`. Ordering and lower-bound lookup behave the same, and no separate start index is needed.
//! Every interface ID answers with this object and true, because the requested ID is replaced by 1 before delegating to the base class. This quirk is intentionally kept.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::{Message2, MessageServer2Ext, StandardMessage, Subscriptions};
use framework::{match_msg, subscriptions};

use crate::my_sim::MySim;

/// Interface ID of `MessageTarget2Interface`, answered by the interface lookup.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Interface ID of this class, answered by the interface lookup.
/// Save version whose route steps store their cell as 16-bit values (version 1 stores bytes).
const VERSION_WIDE_ROUTE: i32 = 2;
pub const IID_MY_SIM_DISPATCH: u32 = 0xeb8b_6f9a;
/// Class ID returned by `GetCLSID`.
pub const CLSID_MY_SIM_DISPATCH: u32 = 0xcbc1_4674;
/// Interface ID of `AutomatonInterface`, requested by `set_model_offset`.
pub const IID_AUTOMATON: u32 = 0xa9b4_0f05;
/// Interface ID of `PylonOccupantInterface`, queried when choosing an occupant to track.
pub const IID_PYLON_OCCUPANT: u32 = 0xc9b6_d7d6;
/// IID of the location's `occupant` in Read (649819774).
pub const IID_LOCATION_OCCUPANT: u32 = 0x26bb_767e;
/// Message type used when notifying the `MySim`.
pub const MSG_MY_SIM_DISPATCH: u32 = <msg::MySimDispatch as MessageId>::ID;
/// Network flag used when snapping the current path segment to the nearest network tile.
pub const SNAP_NETWORK_FLAGS: u32 = 8143;
/// Base value of the vehicle groups. A group is a vehicle when its offset from the base is at most 46, and that offset selects a bit in the vehicle mask.
pub const VEHICLE_GROUP_BASE: i32 = 16896;
pub const VEHICLE_GROUP_MASK: u64 = 87960940709889;
/// pickAutomataManager: the pedestrian groups.
pub const PEDESTRIAN_GROUPS: [i32; 3] = [16647, 16713, 16714];
/// The -16.0f (0xc1800000) that the location constructors put into `x` and `z`.
pub const LOCATION_UNSET_POS: f32 = -16.0;
/// The float trick of `SetByOccupant`'s rounding: 1.5 * 2^23 and its bits.
const ROUND_MAGIC: f32 = 12582912.0;
const ROUND_MAGIC_BITS: i32 = 0x4b40_0000;

/// A location: an optional occupant, a cell position, and a world position with flags.
#[derive(Clone)]
pub struct Location {
    /// Holds the occupant, with its reference count increased.
    pub occupant: Option<Rc<dyn OccupantInterface>>,
    /// Position in the world, on the X axis.
    pub x: f32,
    /// Position in the world, on the Z axis.
    pub z: f32,
    /// Cell coordinate on the X axis.
    pub cell_x: i32,
    /// Cell coordinate on the Z axis.
    pub cell_z: i32,
    pub neighbor_city_x: i32,
    pub neighbor_city_z: i32,
    pub in_city: u8,
    /// Set when the location is used for a commute.
    pub is_commute: u8,
    pub dwell_time: i32,
    pub deadline: i32,
}

impl Default for Location {
    fn default() -> Self {
        Self::new()
    }
}

impl Location {
    /// Starts with no occupant at world position (-16, -16), with both cell coordinates -1, the first flag 1, the second flag 0, and the two trailing values 0.
    pub fn new() -> Self {
        Self {
            occupant: None,
            x: LOCATION_UNSET_POS,
            z: LOCATION_UNSET_POS,
            cell_x: -1,
            cell_z: -1,
            neighbor_city_x: -1,
            neighbor_city_z: -1,
            in_city: 1,
            is_commute: 0,
            dwell_time: 0,
            deadline: 0,
        }
    }

    /// Sets the cell coordinates and the world corner, which is the cell coordinate times 16.
    pub fn set_cell_position(&mut self, x: i32, z: i32) {
        self.cell_x = x;
        self.cell_z = z;
        self.x = (x << 4).to_f32_lossy();
        self.z = (z << 4).to_f32_lossy();
    }

    /// Releases the current occupant and resets the position and cell fields to their defaults, and sets the first flag to 1.
    /// Takes the new occupant, adding a reference to it and releasing the old one. With an occupant, the world position is copied from the occupant and the cell is the floor of x / 16, using the rounding described below. Returns true.
    pub fn set_by_occupant(&mut self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let old = self.occupant.take();
        let d = Location::new();
        self.x = d.x;
        self.z = d.z;
        self.cell_x = d.cell_x;
        self.cell_z = d.cell_z;
        self.neighbor_city_x = d.neighbor_city_x;
        self.neighbor_city_z = d.neighbor_city_z;
        self.in_city = 1;
        self.is_commute = d.is_commute;
        self.dwell_time = d.dwell_time;
        self.deadline = d.deadline;
        // The original already cleared the occupant and released it; the "old" value in the
        // comparison is the re-read occupant (null).
        drop(old);
        self.occupant = occ.cloned();
        let Some(o) = self.occupant.clone() else { return true };
        let mut p = [0.0f32; 3];
        o.get_position(&mut p);
        self.x = p[0];
        self.z = p[2];
        self.cell_x = floor_cell(p[0] * 0.0625f32, false);
        self.cell_z = floor_cell(p[2] * 0.0625f32, true);
        true
    }

    /// Sets the second flag to 1 and returns true.
    pub fn set_by_commute(&mut self) -> bool {
        self.is_commute = 1;
        true
    }

    /// Two locations are equal when their first flag, occupant, second flag and four cell values match, in that order. The world position and trailing values are ignored.
    pub fn eq_loc(&self, o: &Location) -> bool {
        self.in_city == o.in_city
            && occ_addr(&self.occupant) == occ_addr(&o.occupant)
            && self.is_commute == o.is_commute
            && self.cell_x == o.cell_x
            && self.cell_z == o.cell_z
            && self.neighbor_city_x == o.neighbor_city_x
            && self.neighbor_city_z == o.neighbor_city_z
    }

    /// Writes the location to the stream: the occupant as a serializable, the world x and z as floats, the four cell values as 32-bit integers, the two flags as bytes, and the two trailing values. Returns true if the stream has no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        let su = s;
        ::av_lib::load_save::write_serializable_rc(su, self.occupant.as_ref());
        s.set_float32(self.x);
        s.set_float32(self.z);
        s.set_sint32(self.cell_x);
        s.set_sint32(self.cell_z);
        s.set_sint32(self.neighbor_city_x);
        s.set_sint32(self.neighbor_city_z);
        s.set_uint8(self.in_city);
        s.set_uint8(self.is_commute);
        s.set_sint32(self.dwell_time);
        s.set_sint32(self.deadline);
        !s.get_error()
    }

    /// Reads the location back in the same order as it was written. Releases the current occupant and reads a new one through the serialization helper using its fixed class ID, then reads the fields. Each flag is read as a byte and is true when non-zero. Returns true if the stream has no error.
    pub fn read(&mut self, s: &dyn IStream) -> bool {
        drop(self.occupant.take());
        let su = s;
        let occ: Option<Rc<dyn OccupantInterface>> = ::av_lib::load_save::read_serializable(su, false).ok().flatten();
        self.occupant = occ;
        s.get_float32(&mut self.x);
        s.get_float32(&mut self.z);
        s.get_sint32(&mut self.cell_x);
        s.get_sint32(&mut self.cell_z);
        s.get_sint32(&mut self.neighbor_city_x);
        s.get_sint32(&mut self.neighbor_city_z);
        let mut b = 0u8;
        if s.get_uint8(&mut b) {
            self.in_city = u8::from(b != 0);
        }
        let mut b = 0u8;
        if s.get_uint8(&mut b) {
            self.is_commute = u8::from(b != 0);
        }
        s.get_sint32(&mut self.dwell_time);
        s.get_sint32(&mut self.deadline);
        !s.get_error()
    }
}

// Callers pass the `Option` slots they hold by reference.
#[allow(clippy::ref_option)]
fn occ_addr(o: &Option<Rc<dyn OccupantInterface>>) -> *const u8 {
    o.as_ref().map_or(std::ptr::null(), |o| Rc::as_ptr(o).cast::<u8>())
}

/// Floors a coordinate to a cell index. Computes round-half-even of `v - 0.5` with the float magic-number trick, then adds one when the rounded value plus one equals `v`. NaN leaves the rounded value unchanged. The z path sums the same two terms in the other order, which gives the same result.
fn floor_cell(v: f32, z: bool) -> i32 {
    // The operand order is kept: it decides which NaN payload survives.
    #[allow(clippy::if_same_then_else)]
    let t = if z { -0.5f32 + v } else { v + -0.5f32 };
    let bits = (t + ROUND_MAGIC).to_bits().cast_signed();
    let r = bits.wrapping_sub(ROUND_MAGIC_BITS);
    let r1 = bits.wrapping_sub(ROUND_MAGIC_BITS - 1);
    if v == r1.to_f32_lossy() { r1 } else { r }
}

/// A map from an integer to a `ModelEntry`, a persistent resource key paired with an integer.
pub type ModelEntry = (PersistResourceKey, i32);

/// The dispatch is a base object with a reference counter, a message target,
/// and a serialisable object.
pub struct MySimDispatch {
    pub me: Weak<Self>,
    /// Plain scalar state, kept in one `Send + Sync` struct behind a single borrow cell.
    st: RefCell<MySimDispatchState>,
    pub change_counter: Cell<i32>,
    /// Current stage of the dispatch.
    pub state: Cell<i32>,
    /// Flag bits, set with `set_flags` and checked through the flag test.
    /// The third byte is noted separately.
    pub flags: Cell<i32>,
    /// Where the sim is right now.
    pub current_location: RefCell<Location>,
    /// Fallback destination.
    pub default_destination: RefCell<Location>,
    /// Where the sim is headed.
    pub destination: RefCell<Location>,
    /// Destination of a commute trip.
    pub commute_destination: RefCell<Location>,
    /// Holds a reference to the tracked object (the type of the owning card).
    pub tracked_occupant: RefCell<Option<Rc<dyn Object>>>,
    /// A string.
    pub name: RefCell<EngineString>,
    /// The tracked occupant, an automaton.
    pub automaton_occupant: RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// Holds the sim, with its reference count increased.
    pub my_sim: RefCell<Option<Rc<MySim>>>,
    /// Holds a reference to the object (the type of the owning card).
    pub clock_24_hour: RefCell<Option<Rc<dyn Object>>>,
    /// The path finder. Set up during init from the traffic sim; the commute location check
    /// calls into it.
    pub path_finder: RefCell<Option<Rc<dyn PathFinderInterface>>>,
    /// The route: a queue of path-finder route data. It is shared through `Rc` because the path finder keeps a reference to it and fills it in.
    pub route: Rc<RefCell<VecDeque<PathFinder_RouteData>>>,
    /// A map from the model type to a persistent resource key and an offset.
    pub models: RefCell<BTreeMap<i32, ModelEntry>>,
    /// A double-ended queue of locations for the destinations.
    pub destinations: RefCell<VecDeque<Location>>,
    pub loaded_from_save: Cell<u8>,
}

/// Plain-data members of [`MySimDispatch`].
#[derive(Clone, Debug)]
pub(crate) struct MySimDispatchState {
    pub(crate) udi_grabbed: u8,
    /// Travel parameters, set when initialised from the sim's tuning.
    pub(crate) param_near_dist: i32,
    pub(crate) param_far_dist: i32,
    pub(crate) param_wait_time: i32,
    pub(crate) param_min_dwell: i32,
    pub(crate) param_transit_wait: i32,
    pub(crate) transit_automaton_group: i32,
    /// End of the current route segment.
    pub(crate) leg_end: i32,
    /// Current index into the route.
    pub(crate) route_index: i32,
    pub(crate) seen_change_counter: i32,
    pub(crate) tracking_handle: i32,
    pub(crate) previous_state: i32,
    /// Counter of days or ticks.
    pub(crate) clock_counter: i32,
    /// The travel type, from the traffic simulator's travel-type enumeration.
    pub(crate) travel_type: i32,
    /// Wait for the transport switch.
    pub(crate) transit_switch_wait: i32,
    pub(crate) path_retry_count: i32,
    pub(crate) tracking_id: i32,
    pub(crate) current_model_type: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<MySimDispatchState>();
};

plain_state_accessors!(MySimDispatch, st, {
    udi_grabbed / put_udi_grabbed: u8,
    /// Travel parameters, set when initialised from the sim's tuning.
    param_near_dist / put_param_near_dist: i32,
    param_far_dist / put_param_far_dist: i32,
    param_wait_time / put_param_wait_time: i32,
    param_min_dwell / put_param_min_dwell: i32,
    param_transit_wait / put_param_transit_wait: i32,
    transit_automaton_group / put_transit_automaton_group: i32,
    /// End of the current route segment.
    leg_end / put_leg_end: i32,
    /// Current index into the route.
    route_index / put_route_index: i32,
    seen_change_counter / put_seen_change_counter: i32,
    tracking_handle / put_tracking_handle: i32,
    previous_state / put_previous_state: i32,
    /// Counter of days or ticks.
    clock_counter / put_clock_counter: i32,
    /// The travel type, from the traffic simulator's travel-type enumeration.
    travel_type / put_travel_type: i32,
    /// Wait for the transport switch.
    transit_switch_wait / put_transit_switch_wait: i32,
    path_retry_count / put_path_retry_count: i32,
    tracking_id / put_tracking_id: i32,
    current_model_type / put_current_model_type: i32,
});

impl MySimDispatch {
    /// Starts with two fields at 10, two at 5, the state and two others at -1, the travel type at 255, the four locations at their defaults, an empty string, and the `MySim` held by a strong reference. Everything else is zeroed, and the last field is -1.
    /// `gzcom_create` allocates a dispatcher with no `MySim` and returns it.
    pub fn gzcom_create() -> Rc<Self> {
        Self::new(None)
    }

    pub fn new(my_sim: Option<&Rc<MySim>>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(MySimDispatchState {
                udi_grabbed: 0,
                param_near_dist: 10,
                param_far_dist: 10,
                param_wait_time: 5,
                param_min_dwell: 0,
                param_transit_wait: 5,
                transit_automaton_group: 0,
                leg_end: 0,
                route_index: 0,
                seen_change_counter: 0,
                tracking_handle: -1,
                previous_state: -1,
                clock_counter: 0,
                travel_type: 255,
                transit_switch_wait: 0,
                path_retry_count: 0,
                tracking_id: 0,
                current_model_type: -1,
            }),
            change_counter: Cell::new(0),
            state: Cell::new(-1),
            flags: Cell::new(0),
            current_location: RefCell::new(Location::new()),
            default_destination: RefCell::new(Location::new()),
            destination: RefCell::new(Location::new()),
            commute_destination: RefCell::new(Location::new()),
            tracked_occupant: RefCell::new(None),
            name: RefCell::new(EngineString::new()),
            automaton_occupant: RefCell::new(None),
            my_sim: RefCell::new(my_sim.cloned()),
            clock_24_hour: RefCell::new(None),
            path_finder: RefCell::new(None),
            route: Rc::new(RefCell::new(VecDeque::new())),
            models: RefCell::new(BTreeMap::new()),
            destinations: RefCell::new(VecDeque::new()),
            loaded_from_save: Cell::new(0),
        })
    }

    /// Returns the class ID of this dispatcher.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_MY_SIM_DISPATCH
    }

    /// Returns the current state.
    pub fn get_state(&self) -> i32 {
        self.state.get()
    }

    /// Returns the current travel type.
    pub fn get_travel_type(&self) -> i32 {
        self.travel_type()
    }

    /// Returns the current location by reference.
    pub fn get_current_location(&self) -> &RefCell<Location> {
        &self.current_location
    }

    /// Returns the current destination by reference.
    pub fn get_current_destination(&self) -> &RefCell<Location> {
        &self.destination
    }

    /// Returns the default destination by reference.
    pub fn get_current_default_destination(&self) -> &RefCell<Location> {
        &self.default_destination
    }

    /// Returns the commute destination by reference.
    pub fn get_current_commute_destination(&self) -> &RefCell<Location> {
        &self.commute_destination
    }

    /// Returns true if any status flag selected by `mask` is set.
    pub fn check_flags(&self, mask: i32) -> bool {
        self.flags.get() & mask != 0
    }

    /// Sends a message carrying the four values to the `MySim`. Does nothing without a `MySim`.
    /// Otherwise creates a standard message with the dispatch message type, sets its four data values, passes it to the `MySim`'s message handler, and then releases it.
    pub fn notify_my_sim(&self, a: i32, b: i32, c: i32, d: i32) {
        let Some(sim) = self.my_sim.borrow().clone() else { return };
        let m = StandardMessage::new();
        m.set_type(MSG_MY_SIM_DISPATCH);
        m.set_data(1, i64::from(a).cast_unsigned());
        m.set_data(2, i64::from(b).cast_unsigned());
        m.set_data(3, i64::from(c).cast_unsigned());
        m.set_data(4, i64::from(d).cast_unsigned());
        let msg: framework::message2::MessageRef = m;
        sim.do_message(&msg);
    }

    /// Adds a destination to the queue. Bit 4 clears the queue first. Bit 1 pushes to the front, otherwise the destination goes to the back. Returns true.
    pub fn add_destination_location(&self, loc: &Location, flags: i32) -> bool {
        let mut q = self.destinations.borrow_mut();
        if flags & 4 != 0 {
            q.clear();
        }
        if flags & 1 == 0 {
            q.push_back(loc.clone());
        } else {
            q.push_front(loc.clone());
        }
        true
    }

    /// Stores the resource key and offset for the given model type, replacing any previous entry. Returns true.
    pub fn set_model_base_res_key(&self, model_type: i32, key: &PersistResourceKey, offset: i32) -> bool {
        self.models.borrow_mut().insert(model_type, (*key, offset));
        true
    }

    /// Sets the offset for the model type. Returns false if the type has no entry.
    /// When `apply` is set and the occupant is an automaton, the result is that of playing the animation with the new offset. Otherwise returns true.
    pub fn set_model_offset(&self, model_type: i32, offset: i32, apply: bool) -> bool {
        {
            let mut m = self.models.borrow_mut();
            let Some(e) = m.get_mut(&model_type) else { return false };
            e.1 = offset;
        }
        if !apply {
            return true;
        }
        let Some(occ) = self.automaton_occupant.borrow().clone() else { return true };
        let Some(auto) = occ.as_automaton() else { return true };
        auto.play_anim_by_id(offset.cast_unsigned())
    }

    /// Chooses the occupant to track. Returns `None` unless the masked status flags (mask 0x104) equal 0x100.
    /// Without bit 0x10 and outside state 3, returns the stored occupant. Otherwise returns the current location's occupant unless it is a pylon. For a pylon or no occupant, returns the stored occupant. No reference is added.
    pub fn get_occupant_to_track(&self) -> Option<Rc<dyn OccupantInterface>> {
        let f = self.flags.get();
        if f & 0x104 != 0x100 {
            return None;
        }
        let tracked = self.automaton_occupant.borrow().clone();
        if f & 0x10 == 0 && self.state.get() != 3 {
            return tracked;
        }
        let Some(cur) = self.current_location.borrow().occupant.clone() else { return tracked };
        let pylon = cur.as_pylon_occupant();
        if pylon.is_none() { Some(cur) } else { tracked }
    }

    /// True if the location's occupant is a building.
    pub fn is_building(&self, loc: &Location) -> bool {
        let Some(o) = loc.occupant.as_ref() else { return false };
        o.as_building_occupant().is_some()
    }

    /// Returns the automata manager for a group. Vehicle groups (those within 46 of the vehicle base, as a bitmask) give the vehicle manager. The pedestrian groups `16647`, `16713` and `16714` give the pedestrian manager. Other groups give `None`.
    pub fn pick_automata_manager(&self, group: i32) -> Option<Rc<dyn AutomataManagerInterface>> {
        match pick_automata_manager_kind(group) {
            1 => ctx().try_vehicle_manager(),
            2 => ctx().try_pedestrian_manager(),
            _ => None,
        }
    }

    /// Returns the cell rectangle a location covers. If the occupant has a lot, the rectangle is that lot's bounding rectangle. Otherwise it is the lot at the location's cell, if any, and with no lot it is the single-cell rectangle.
    /// The lot manager is not checked for absence.
    pub fn get_location_cell_rect(&self, loc: &Location) -> GridRect<i32> {
        let lm = ctx().lot_manager();
        let lot = match loc.occupant.as_ref() {
            None => lm.get_lot(loc.cell_x, loc.cell_z, false),
            Some(o) => lm.get_occupant_lot(Some(o)),
        };
        let Some(lot) = lot else {
            return GridRect { x1: loc.cell_x, y1: loc.cell_z, x2: loc.cell_x, y2: loc.cell_z };
        };
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        r
    }

    /// Fills the output with the route segment from the current position up to the end (exclusive). Without `append`, the output is cleared first. Returns true if anything was pushed.
    pub fn get_next_switch_path_segment(&self, out: &mut VecDeque<PathFinder_RouteData>, append: bool) -> bool {
        if !append {
            out.clear();
        }
        let route = self.route.borrow();
        let mut n = -1i32;
        let mut i = self.route_index();
        while i < self.leg_end() {
            out.push_back(route[i.wrap::<usize>()]);
            i += 1;
            n += 1;
        }
        n >= 0
    }

    /// Walks forward from the current path position toward the end. The first node whose cell has a network occupant with the network flag stops the search and returns true. Each node that fails advances the position. Returns false if none is found.
    pub fn snap_current_path_segment_to_nearest_network_tile(&self) -> bool {
        if self.route_index() >= self.leg_end() {
            return false;
        }
        let map = ctx().traffic_network_map();
        loop {
            let n = self.route.borrow()[self.route_index().wrap::<usize>()];
            if map.find_network_occupant_of_type(i32::from(n.x), i32::from(n.z), SNAP_NETWORK_FLAGS, false).is_some() {
                return true;
            }
            let v = self.route_index() + 1;
            self.put_route_index(v);
            if v >= self.leg_end() {
                return false;
            }
        }
    }

    /// Returns the automaton group and model type for a travel type.
    /// Car (0) and 254 give model type 1, or 2 when the travel type is 254 or a flag is set. If the model map has a non-null key, the group is 16647. Otherwise the group is 16714 minus the `MySim`'s male flag.
    /// Travel type 1 gives group 0 and model type 16907. Travel types 2, 3, 6, 7 and 8 give model type -1, with the group taken from a table. Any other travel type gives group -1 and model 0.
    /// Null outputs are not written.
    pub fn get_auto_group_and_model_type(&self, travel: i32, group: Option<&mut i32>, model: Option<&mut i32>) {
        let (m, g) = match travel {
            0 | 254 => {
                let t = (i32::from(travel == 254) | (self.flags.get() & 1)) + 1;
                let keyed = self.models.borrow().get(&t).map(|e| e.0.type_id | e.0.group_id | e.0.instance_id != 0);
                let g = if keyed == Some(true) {
                    16647
                } else {
                    let sim = self.my_sim.borrow().clone().expect("cSC4MySimDispatch +0x170");
                    16714 - i32::from(MySimInterface::is_male(&*sim))
                };
                (t, g)
            }
            1 => (0, 16907),
            2 => (-1, 16896),
            3 => (-1, 16917),
            6 => (-1, 16919),
            7 => (-1, 16940),
            8 => (-1, 16942),
            _ => (-1, 0),
        };
        if let Some(model) = model {
            *model = m;
        }
        if let Some(group) = group {
            *group = g;
        }
    }

    /// Without the `0x10` flag and when `clock_counter - transit_switch_wait >= 16`, zeroes
    /// `transit_switch_wait`; returns `transit_switch_wait`.
    pub fn get_transit_switch_wait_time_munutes(&self) -> i32 {
        if self.flags.get() & 0x10 == 0 && self.clock_counter().wrapping_sub(self.transit_switch_wait()) >= 16 {
            self.put_transit_switch_wait(0);
        }
        self.transit_switch_wait()
    }

    // In transit (2) by car (`travel_type` 1) with an automaton in `automaton_occupant`, returns true.
    // At the location (3), returns true at the default destination or on the route; otherwise false.
    pub fn can_u_drive_it(&self) -> bool {
        let mut aut: Option<Rc<dyn AutomatonInterface>> = None;
        let mut r = None;
        if self.state.get() == 2
            && let Some(o) = self.automaton_occupant.borrow().clone()
        {
            aut = o.as_automaton();
            if aut.is_some() && self.travel_type() == 1 {
                r = Some(true);
            }
        }
        let r = r.unwrap_or_else(|| {
            if self.state.get() == 3 {
                let cur = self.current_location.borrow();
                cur.eq_loc(&self.default_destination.borrow()) || cur.eq_loc(&self.commute_destination.borrow())
            } else {
                false
            }
        });
        drop(aut);
        r
    }

    /// Looks up the city at (x, z) through the region of the sim's game state. With no city (null), returns false.
    /// Otherwise, for each of the 13 entries of the valid-neighbour connection-type table, asks the neighbours sim for connections of that type to the city. A nonempty list gives true.
    /// The list is cleared before the first query and after each one. The sim and region are expected to exist; an `expect` panics if they do not.
    pub fn any_travel_connection_exists(_loc: &Location, a: i32, b: i32) -> bool {
        let app = ctx().sc4();
        let region = app.get_region().expect("GetRegion: the original does not test it");
        let Some(city) = region.get_city(a, b) else { return false };
        let ns = ctx().try_neighbors_sim();
        let mut list: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        let mut i = 0;
        if K_VALID_NEIGHBOR_CONNECTION_TYPE_ARRAY[0] == 13 {
            return false;
        }
        loop {
            let ty = K_VALID_NEIGHBOR_CONNECTION_TYPE_ARRAY[i];
            ns.as_ref().expect("SL::spNeighborsSim: the original does not test it").get_connections_of_type_to_city(
                NeighborsSimulator_ConnectionType(ty.cast_unsigned()),
                Some(&city),
                &mut list,
            );
            if !list.is_empty() {
                list.clear();
                return true;
            }
            let next = K_VALID_NEIGHBOR_CONNECTION_TYPE_ARRAY[i + 1];
            list.clear();
            i += 1;
            if next == 13 {
                return false;
            }
        }
    }

    /// If the location's `in_city` flag is set, returns 0. Otherwise looks up the city at the
    /// location's city coordinates through the region; if a city is found, builds and clears an empty
    /// connection list, which has no effect and is not kept here.
    /// Always returns 0 (`false`). The integer argument is unused. The sim and region are expected
    /// to exist (`expect`), not tested.
    pub fn update_neighbor_location(&self, _a: i32, loc: &mut Location) -> bool {
        if loc.in_city != 0 {
            return false;
        }
        let app = ctx().sc4();
        let region = app.get_region().expect("GetRegion: the original does not test");
        let city = region.get_city(loc.neighbor_city_x, loc.neighbor_city_z);
        drop(city);
        false
    }
}

// ---------------------------------------------------------------------------------------------
// R9-O0-03: flags/state, path, writing, default destination, tracking, closest road,
// distance, automaton and CanUDriveIt.

/// notifyMySim of setFlags (`1270009888`) and of setState (`1270009792`).
pub const MSG_DISPATCH_FLAGS: i32 = 1_270_009_888;
pub const MSG_DISPATCH_STATE: i32 = 1_270_009_792;
/// notifyMySim of setStuck (`-341808110`).
pub const MSG_DISPATCH_STUCK: i32 = -341_808_110;
/// IIDs of Read: `tracked_occupant` and `automaton_occupant` (0x26bb767e), `my_sim`
/// (the sim, `-1950343170`) and `clock_24_hour` (`1746654522`).
pub const IID_READ_MY_SIM: u32 = 0x8bc0_1ffe;
pub const IID_READ_F178: u32 = 1_746_654_522;
/// The notification that Read subscribes to on the spMS2 (`651370177`).
pub const MSG_DISPATCH_READ_NOTIFY: u32 = <msg::CityPostInit as MessageId>::ID;
/// The network type of snapToNearestRoadTile (`2121`).
pub const SNAP_ROAD_NETWORK: u32 = 2121;
/// `CreateAutomaton` of createAutomaton: creation type (`2179138`) and the bool property
/// (`465841225`) written onto the automaton.
pub const AUTOMATON_CREATE_KIND: u32 = 2_179_138;
pub const PROP_MY_SIM_AUTOMATON: u32 = 465_841_225;

impl Location {
    /// If the location's `in_city` flag is clear, returns whether a travel connection exists at its
    /// city coordinates. Otherwise checks that the cells are non-negative and below the city's cell
    /// counts in X and Z.
    pub fn is_valid(&self) -> bool {
        if self.in_city == 0 {
            return MySimDispatch::any_travel_connection_exists(self, self.neighbor_city_x, self.neighbor_city_z);
        }
        let x = self.cell_x;
        if x >= 0 && self.cell_z >= 0 {
            let city = ctx().city();
            if x < city.cell_count_x() {
                let z = self.cell_z;
                if z < city.cell_count_z() {
                    return true;
                }
            }
        }
        false
    }
}

impl MySimDispatch {
    /// Sets or clears `mask` in `flags`. If the value changed, notifies the sim
    /// (`notifyMySim(1270009888, old, new, 0)`) and increments the change counter. Returns true.
    pub fn set_flags(&self, mask: i32, on: bool) -> bool {
        let old = self.flags.get();
        let new = if on { old | mask } else { !mask & old };
        self.flags.set(new);
        if old == new {
            return true;
        }
        self.notify_my_sim(MSG_DISPATCH_FLAGS, old, new, 0);
        self.change_counter.set(self.change_counter.get().wrapping_add(1));
        true
    }

    /// Records the previous state in `previous_state` and the new one in `state`.
    /// Entering state 3 turns on flag 2.
    /// If the state changed, notifies the sim (`notifyMySim(1270009792, old, new, 0)`) and increments
    /// the change counter. Returns true.
    pub fn set_state(&self, s: i32) -> bool {
        self.put_previous_state(self.state.get());
        self.state.set(s);
        if s == 3 {
            self.set_flags(2, true);
        }
        if self.previous_state() == self.state.get() {
            return true;
        }
        self.notify_my_sim(MSG_DISPATCH_STATE, self.previous_state(), self.state.get(), 0);
        self.change_counter.set(self.change_counter.get().wrapping_add(1));
        true
    }

    /// Empties the route, clears flags `0x5800`, and sets `leg_end` and `route_index` to 0.
    /// If a path finder (`path_finder`) exists, resets it, clears its travel-type flags, and sets its route info from the route.
    pub fn reset_path(&self) -> bool {
        self.route.borrow_mut().clear();
        let r = self.set_flags(22528, false);
        self.put_leg_end(0);
        self.put_route_index(0);
        let Some(pf) = self.path_finder.borrow().clone() else { return r };
        // Resets the path finder, clears its travel-type flags, and sets its route info from the
        // route.
        pf.reset();
        pf.clear_all_travel_type_flags();
        pf.set_route_info(Some(self.route.clone()));
        r
    }

    /// Writes the dispatch in format version 1 (version 2 when a route cell is past 255, where each step's cell is two 16-bit values instead of two bytes): the flag, the integers from the travel parameters through
    /// the counters, the four locations, the serialisable object in `tracked_occupant`, the next object,
    /// the string in `name`, `automaton_occupant`, `my_sim` and `clock_24_hour`.
    /// Then the route (count, then 3 bytes per step), the models (count, then type, key and offset for
    /// each), the value after the models, and the destinations (count, then each location).
    /// Returns `!GetError()`.
    pub fn write(&self, s: &dyn OStream) -> bool {
        let su = s;
        let wide = self.route.borrow().iter().any(PathFinder_RouteData::is_wide);
        s.set_sint32(if wide { VERSION_WIDE_ROUTE } else { 1 });
        s.set_uint8(self.udi_grabbed());
        for v in [
            self.param_near_dist(),
            self.param_far_dist(),
            self.param_wait_time(),
            self.param_min_dwell(),
            self.param_transit_wait(),
            self.transit_automaton_group(),
            self.leg_end(),
            self.route_index(),
            self.change_counter.get(),
            self.seen_change_counter(),
            self.tracking_handle(),
            self.state.get(),
            self.previous_state(),
            self.flags.get(),
            self.clock_counter(),
            self.travel_type(),
            self.transit_switch_wait(),
            self.path_retry_count(),
        ] {
            s.set_sint32(v);
        }
        self.current_location.borrow().write(s);
        self.default_destination.borrow().write(s);
        self.destination.borrow().write(s);
        self.commute_destination.borrow().write(s);
        ::av_lib::load_save::write_serializable_rc(su, self.tracked_occupant.borrow().as_ref());
        s.set_sint32(self.tracking_id());
        s.set_gz_str(&self.name.borrow());
        let f168 = self.automaton_occupant.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(su, f168.as_ref());
        let sim = self.my_sim.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(su, sim.as_ref());
        ::av_lib::load_save::write_serializable_rc(su, self.clock_24_hour.borrow().as_ref());
        let route = self.route.borrow();
        s.set_sint32(route.len().trunc::<i32>());
        for r in route.iter() {
            if wide {
                s.set_uint16(r.x);
                s.set_uint16(r.z);
            } else {
                s.set_uint8(r.x.trunc::<u8>());
                s.set_uint8(r.z.trunc::<u8>());
            }
            s.set_uint8(r.travel_type);
        }
        drop(route);
        let models = self.models.borrow();
        s.set_sint32(models.len().trunc::<i32>());
        for (k, (key, off)) in models.iter() {
            s.set_sint32(*k);
            ::av_lib::load_save_help::write_resource_key(s, key);
            s.set_sint32(*off);
        }
        drop(models);
        s.set_sint32(self.current_model_type());
        let dests = self.destinations.borrow();
        s.set_sint32(dests.len().trunc::<i32>());
        for d in dests.iter() {
            d.write(s);
        }
        !s.get_error()
    }

    /// Reads back what `write` produces. Skips the version, reads the state and the next field
    /// through a temporary int, and releases each old pointer before reading its replacement.
    /// Models are inserted by key, so a repeated key keeps the existing entry. Destinations are
    /// read into a reused temporary location.
    /// Registers the read notification, stores `!GetError()` in the read-from-save flag, and
    /// returns it.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let su = s;
        let mut version = 0i32;
        s.get_sint32(&mut version);
        let mut b = 0u8;
        if s.get_uint8(&mut b) {
            self.put_udi_grabbed(u8::from(b != 0));
        }
        let rd = |cur: i32| {
            let mut v = cur;
            s.get_sint32(&mut v);
            v
        };
        self.put_param_near_dist(rd(self.param_near_dist()));
        self.put_param_far_dist(rd(self.param_far_dist()));
        self.put_param_wait_time(rd(self.param_wait_time()));
        self.put_param_min_dwell(rd(self.param_min_dwell()));
        self.put_param_transit_wait(rd(self.param_transit_wait()));
        self.put_transit_automaton_group(rd(self.transit_automaton_group()));
        self.put_leg_end(rd(self.leg_end()));
        self.put_route_index(rd(self.route_index()));
        self.change_counter.set(rd(self.change_counter.get()));
        self.put_seen_change_counter(rd(self.seen_change_counter()));
        self.put_tracking_handle(rd(self.tracking_handle()));
        let mut l68 = 0i32;
        s.get_sint32(&mut l68);
        self.state.set(l68);
        s.get_sint32(&mut l68);
        self.put_previous_state(l68);
        self.flags.set(rd(self.flags.get()));
        self.put_clock_counter(rd(self.clock_counter()));
        self.put_travel_type(rd(self.travel_type()));
        self.put_transit_switch_wait(rd(self.transit_switch_wait()));
        self.put_path_retry_count(rd(self.path_retry_count()));
        self.current_location.borrow_mut().read(s);
        self.default_destination.borrow_mut().read(s);
        self.destination.borrow_mut().read(s);
        self.commute_destination.borrow_mut().read(s);
        drop(self.tracked_occupant.borrow_mut().take());
        *self.tracked_occupant.borrow_mut() = read_tracked_occupant(su);
        self.put_tracking_id(rd(self.tracking_id()));
        s.get_gz_str(&mut self.name.borrow_mut());
        drop(self.automaton_occupant.borrow_mut().take());
        let o: Option<Rc<dyn OccupantInterface>> = ::av_lib::load_save::read_serializable(su, false).ok().flatten();
        *self.automaton_occupant.borrow_mut() = o;
        drop(self.my_sim.borrow_mut().take());
        let o: Option<Rc<MySim>> = ::av_lib::load_save::read_serializable(su, false).ok().flatten();
        *self.my_sim.borrow_mut() = o;
        drop(self.clock_24_hour.borrow_mut().take());
        *self.clock_24_hour.borrow_mut() = read_clock_24_hour(su);
        let mut n = 0i32;
        s.get_sint32(&mut n);
        // Reloading replaces whatever the dispatch held before instead of appending to it.
        self.route.borrow_mut().clear();
        self.models.borrow_mut().clear();
        self.destinations.borrow_mut().clear();
        let wide = version == VERSION_WIDE_ROUTE;
        let mut r = PathFinder_RouteData::default();
        for _ in 0..n {
            if s.get_error() {
                break;
            }
            if wide {
                s.get_uint16(&mut r.x);
                s.get_uint16(&mut r.z);
            } else {
                let (mut x, mut z) = (r.x.trunc::<u8>(), r.z.trunc::<u8>());
                s.get_uint8(&mut x);
                s.get_uint8(&mut z);
                (r.x, r.z) = (u16::from(x), u16::from(z));
            }
            s.get_uint8(&mut r.travel_type);
            self.route.borrow_mut().push_back(r);
        }
        let mut off = 0i32;
        let mut k = 0i32;
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        s.get_sint32(&mut n);
        for _ in 0..n {
            if s.get_error() {
                break;
            }
            s.get_sint32(&mut k);
            ::av_lib::load_save_help::read_resource_key(s, &mut key);
            s.get_sint32(&mut off);
            self.models.borrow_mut().entry(k).or_insert((key, off));
        }
        s.get_sint32(&mut l68);
        self.put_current_model_type(l68);
        let mut loc = Location::new();
        s.get_sint32(&mut n);
        for _ in 0..n {
            if s.get_error() {
                break;
            }
            loc.read(s);
            self.destinations.borrow_mut().push_back(loc.clone());
        }
        // A route cursor outside the route that was just read would index past its end.
        let route_len = self.route.borrow().len().trunc::<i32>();
        self.put_route_index(self.route_index().clamp(0, route_len));
        self.put_leg_end(self.leg_end().clamp(0, route_len));
        self.add_read_notification();
        let ok = !s.get_error();
        self.loaded_from_save.set(u8::from(ok));
        drop(loc);
        ok
    }

    /// Registers this dispatch's message target with the message service for the read notification (`651370177`).
    fn add_read_notification(&self) {
        let ms = ms2().expect("SL::spMS2: the original does not test");
        ms.subscribe::<msg::CityPostInit>(self.message_target2().as_ref().expect("this+0x10"));
    }

    /// Sets `route_index` to the start of the current leg, advancing the leg end while the route's
    /// third byte stays the same. Snaps the leg to the road.
    /// Returns immediately if that is done or the leg's type is 254. If the leg is empty
    /// (`route_index` equals the leg end) and still on the route, moves to the next one.
    pub fn set_next_path_leg(&self) -> bool {
        let mut leg_start = self.leg_end();
        loop {
            self.put_route_index(leg_start);
            let route_len = self.route.borrow().len().trunc::<i32>();
            let leg_type = i32::from(
                self.route
                    .borrow()
                    .get(leg_start.wrap::<usize>())
                    .expect("route index out of range: the original reads past the end")
                    .travel_type,
            );
            let mut next_end = leg_start + 1;
            while leg_start < self.route.borrow().len().trunc::<i32>() {
                if leg_type != i32::from(self.route.borrow()[leg_start.wrap::<usize>()].travel_type) {
                    break;
                }
                leg_start += 1;
                self.put_leg_end(next_end);
                next_end += 1;
            }
            let r = self.snap_current_path_segment_to_nearest_network_tile();
            if r || leg_type == 254 {
                return r;
            }
            leg_start = self.route_index();
            if leg_start != self.leg_end() {
                return r;
            }
            if leg_start >= route_len {
                return r;
            }
        }
    }

    /// If the location is invalid, lacks the in-city flag, or has `is_commute` set, clears flag 128
    /// and returns false.
    /// Otherwise, if the current location is the default destination, releases its occupant.
    /// Then copies the location's data (from `x` to the end) into the default destination, taking
    /// a reference on its occupant.
    /// Increments the change counter, sets flag 128, and returns true.
    pub fn set_default_destination(&self, loc: &Location) -> bool {
        if !loc.is_valid() || loc.in_city == 0 || loc.is_commute != 0 {
            self.set_flags(128, false);
            return false;
        }
        let eq = self.current_location.borrow().eq_loc(&self.default_destination.borrow());
        if eq {
            let o = self.current_location.borrow_mut().occupant.take();
            drop(o);
        }
        let same = std::ptr::eq(std::ptr::from_ref::<Location>(loc), self.default_destination.as_ptr().cast_const());
        if !same {
            let mut d = self.default_destination.borrow_mut();
            d.occupant = loc.occupant.clone();
            d.x = loc.x;
            d.z = loc.z;
            d.cell_x = loc.cell_x;
            d.cell_z = loc.cell_z;
            d.neighbor_city_x = loc.neighbor_city_x;
            d.neighbor_city_z = loc.neighbor_city_z;
            d.in_city = loc.in_city;
            d.is_commute = loc.is_commute;
            d.dwell_time = loc.dwell_time;
            d.deadline = loc.deadline;
        }
        self.change_counter.set(self.change_counter.get().wrapping_add(1));
        self.set_flags(128, true);
        true
    }

    /// Clears flag 256. If tracking is active and a dispatch manager exists, stops tracking that
    /// occupant through the dispatch view.
    /// Sets the tracking handle to -1 and releases `tracked_occupant`.
    pub fn stop_tracking(&self) -> bool {
        self.set_flags(256, false);
        if self.tracking_handle() != -1
            && let Some(dm) = ctx().try_dispatch_manager()
        {
            let v = dm.get_dispatch_vehicle_view().expect("GetDispatchVehicleView: the original does not test");
            v.untrack_occupant(self.tracking_handle().cast_unsigned(), false);
        }
        self.put_tracking_handle(-1);
        let o = self.tracked_occupant.borrow_mut().take();
        drop(o);
        true
    }

    /// If the location's cell already holds a road (type 2121), returns true.
    /// Otherwise looks up the roads around the location's rectangle; if there are none, returns false.
    /// Chooses the road in the cell of the route's current step if there is one, else the first. The location moves to that cell (position `<< 4`) and returns true.
    pub fn snap_to_nearest_road_tile(&self, loc: &mut Location) -> bool {
        let map = ctx().traffic_network_map();
        if map.find_network_occupant_of_type(loc.cell_x, loc.cell_z, SNAP_ROAD_NETWORK, false).is_some() {
            return true;
        }
        let rect = self.get_location_cell_rect(loc);
        let mut list: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
        if map.get_surrounding_roads_in_rect(&mut list, &rect, 1, 1, SNAP_ROAD_NETWORK).trailing_zeros() >= 8 {
            return false;
        }
        let route = self.route.borrow();
        let (f40, f3c) = (self.route_index(), self.leg_end());
        let mut pick = list[0].clone();
        if !route.is_empty() && f40 <= f3c && route.len().wrap::<i64>() > i64::from(f40) {
            let rd = route[f40.wrap::<usize>()];
            let (want_x, want_z) = (u32::from(rd.x), u32::from(rd.z));
            for o in &list {
                let (mut cx, mut cz) = (0u32, 0u32);
                o.get_occupied_cell(&mut cx, &mut cz);
                if cx == want_x && cz == want_z {
                    pick = o.clone();
                    break;
                }
            }
        }
        drop(route);
        let (mut cx, mut cz) = (0u32, 0u32);
        pick.get_occupied_cell(&mut cx, &mut cz);
        loc.cell_x = cx.cast_signed();
        loc.cell_z = cz.cast_signed();
        loc.x = ((cx.cast_signed()) << 4).to_f32_lossy();
        loc.z = ((cz.cast_signed()) << 4).to_f32_lossy();
        while let Some(o) = list.pop() {
            drop(o);
        }
        true
    }

    /// Returns the smallest point-to-rectangle distance from the four corners of `b`'s rectangle to `a`'s rectangle.
    pub fn distance_between_locations(&self, a: &Location, b: &Location) -> f32 {
        let ra = self.get_location_cell_rect(a);
        let rb = self.get_location_cell_rect(b);
        let p1 = [rb.x1.to_f32_lossy(), rb.y1.to_f32_lossy()];
        let p2 = [rb.x2.to_f32_lossy(), rb.y2.to_f32_lossy()];
        let p3 = [rb.x2.to_f32_lossy(), rb.y1.to_f32_lossy()];
        let p4 = [rb.x1.to_f32_lossy(), rb.y2.to_f32_lossy()];
        let rmin = [ra.x1.to_f32_lossy(), ra.y1.to_f32_lossy()];
        let rmax = [ra.x2.to_f32_lossy(), ra.y2.to_f32_lossy()];
        use ::av_lib::geometry_utilities::GeometryUtilities as G;
        let d1 = G::point_distance_to_rectangle(&p1, &rmin, &rmax);
        let d2 = G::point_distance_to_rectangle(&p2, &rmin, &rmax);
        let d3 = G::point_distance_to_rectangle(&p3, &rmin, &rmax);
        let d4 = G::point_distance_to_rectangle(&p4, &rmin, &rmax);
        let min_ab = if d4 < d3 { d4 } else { d3 };
        let min_ba = if d2 < d1 { d2 } else { d1 };
        if min_ab < min_ba { min_ab } else { min_ba }
    }

    /// While still within the route (`route_index` is less than the leg end), advances to the next
    /// path leg.
    /// Returns true if still within the route and the step is not of type 254.
    pub fn jump_to_next_switch(&self) -> bool {
        if self.route_index() < self.leg_end() {
            self.set_next_path_leg();
            if self.route_index() < self.leg_end() {
                let t = self.route.borrow()[self.route_index().wrap::<usize>()].travel_type;
                if t != 254 {
                    return true;
                }
            }
        }
        false
    }

    /// Turns on `0x2401` when the flags and travel type match the stuck conditions: without `0x12`, unless idle (flag 1) with a travel type of 1 or less (on foot or by car); with `0x12`, only when flag 1 is clear.
    /// Always turns on `0x440` and sends a notification (`notifyMySim(-341808110, 0, 0, 0)`).
    pub fn set_stuck(&self) {
        let f = self.flags.get().trunc::<u8>();
        if f & 0x12 == 0 {
            if f & 1 == 0 && (self.travel_type().cast_unsigned()) <= 1 {
                self.set_flags(9217, true);
            }
        } else if f & 1 == 0 {
            self.set_flags(9217, true);
        }
        self.set_flags(1088, true);
        self.notify_my_sim(MSG_DISPATCH_STUCK, 0, 0, 0);
    }

    /// Gets the group and model for the travel type, and the model key (zero if absent).
    /// The position is the current location's (x, 0, z), or zero if the location is invalid.
    /// Asks the chosen automata manager to create an automaton with that group, position, model key,
    /// and this dispatch as its message target at priority 255. The new automaton gets property
    /// `465841225` set to true and is returned.
    /// Returns `None` if the manager creates nothing.
    pub fn create_automaton(&self, travel: i32) -> Option<Rc<dyn AutomatonInterface>> {
        let (mut group, mut model) = (0i32, -1i32);
        self.get_auto_group_and_model_type(travel, Some(&mut group), Some(&mut model));
        let key = self
            .models
            .borrow()
            .get(&model)
            .map_or(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }, |e| e.0);
        let loc = self.current_location.borrow().clone();
        let mut pos = Vector3 { x: loc.x, y: 0.0, z: loc.z };
        if !loc.is_valid() {
            pos.x = 0.0;
            pos.z = 0.0;
        }
        let am = self.pick_automata_manager(group).expect("pickAutomataManager null: the original does not test");
        let target = self.message_target();
        let a =
            am.create_automaton(group.cast_unsigned(), &pos, AUTOMATON_CREATE_KIND, &key, target.as_ref(), 255, None)?;
        let occ = a.as_occupant().expect("AsOccupant");
        let ph = occ.as_property_holder().expect("AsPropertyHolder");
        ::av_lib::property::PropertyHelp::set_property_value_bool(&*ph, PROP_MY_SIM_AUTOMATON, true);
        Some(a)
    }

    /// This dispatch's message-target sub-object (`this + 0x10`), exposed as the message target interface.
    fn message_target(&self) -> Option<Rc<dyn MessageTarget2Interface>> {
        self.me.upgrade().map(|m| m as Rc<dyn MessageTarget2Interface>)
    }
}

// ---------------------------------------------------------------------------------------------
// R-O0-05a: tracking, automaton occupant, route validation, dispatch and switchTravel.

/// Interface ID of the traffic automaton, used to query for it.
pub const IID_TRAFFIC_AUTOMATON: u32 = 0x8b99_ee7c;
/// notifyMySim of switchTravel: far from the destination (`732707215`), arrived (`-341808172`),
/// route/model (`-341808176`) and transport stop (`-341806290`).
pub const MSG_DISPATCH_FAR: i32 = 732_707_215;
pub const MSG_DISPATCH_ARRIVED: i32 = -341_808_172;
pub const MSG_DISPATCH_ROUTE: i32 = -341_808_176;
pub const MSG_DISPATCH_TRANSIT_STOP: i32 = -341_806_290;
/// Group IDs indexed by `TravelType - 2`, used only for travel types 2, 3, 6, 7 and 8 (mask `0x73`): the transport automaton's group and the stop's group.
pub const TRANSIT_AUTOMATON_GROUPS: [i32; 7] = [16896, 16917, 16896, 16896, 16919, 16940, 16942];
pub const TRANSIT_STOP_GROUPS: [i32; 7] = [4865, 4864, 4865, 4865, 4866, 4867, 4871];

use framework::cast::*;
use framework::x86::cvttss2si;

// Callers pass the `Option` slots they hold by reference.
#[allow(clippy::ref_option)]
fn unk_addr(o: &Option<Rc<dyn Object>>) -> *const u8 {
    o.as_ref().map_or(std::ptr::null(), |o| Rc::as_ptr(o).cast::<u8>())
}

// Sets the route info on a traffic automaton (route data, plus two flags), reached through the class object that the traffic automaton interface ID resolves to.
fn traffic_set_route_info<T: framework::Object + ?Sized>(
    a: &Rc<T>,
    route: &VecDeque<PathFinder_RouteData>,
    begin: bool,
    b: bool,
) -> bool {
    let t = ::av_automata::traffic_automata::traffic_class_of(a)
        .expect("QI cSC4TrafficAutomaton (the caller already did it)");
    t.set_route_info(route, begin, b)
}

impl MySimDispatch {
    /// Turns on flag 256 and stores the id and name. Stopping tracking keeps flag 256.
    /// If flag 4 is set or already tracking, returns the tracking handle.
    /// Otherwise starts tracking the occupant through the dispatch view with the id, passing the name
    /// only when the id is 0. A result of 0 becomes -1; otherwise the occupant is kept in
    /// `tracked_occupant`.
    /// If the occupant is `automaton_occupant` and the in-city flag is set, the vehicle manager's camera
    /// follows it.
    pub fn start_tracking(&self, id: i32, name: &EngineString) -> i32 {
        self.set_flags(256, true);
        self.put_tracking_id(id);
        *self.name.borrow_mut() = EngineString::from_str(name.as_str());
        let keep = self.flags.get() & 0x100 != 0;
        self.stop_tracking();
        self.set_flags(256, keep);
        if self.flags.get() & 4 != 0 || self.tracking_handle() != -1 {
            return self.tracking_handle();
        }
        let dm = ctx().dispatch_manager();
        let view = dm.get_dispatch_vehicle_view().expect("GetDispatchVehicleView: the original does not test");
        let Some(occ) = self.get_occupant_to_track() else { return self.tracking_handle() };
        let h = view.track_occupant(
            Some(&occ),
            av_iface::DispatchVehicleView_TrackerType(3),
            id.cast_unsigned(),
            if id == 0 { Some(name) } else { None },
        );
        self.put_tracking_handle(h.cast_signed());
        if h == 0 {
            self.put_tracking_handle(-1);
        } else {
            let old = self.tracked_occupant.borrow().clone();
            if unk_addr(&old) != Rc::as_ptr(&occ).cast::<u8>() {
                let new: Rc<dyn Object> = occ.clone();
                *self.tracked_occupant.borrow_mut() = Some(new);
                drop(old);
            }
        }
        if Rc::as_ptr(&occ).cast::<u8>() != occ_addr(&self.automaton_occupant.borrow()) || self.udi_grabbed() == 0 {
            return self.tracking_handle();
        }
        let aut = occ.as_automaton();
        let vm = ctx().vehicle_manager();
        vm.set_camera_follow(aut.as_ref());
        drop(aut);
        self.tracking_handle()
    }

    /// If the seen change counter matches the change counter and `tracked_occupant` is the one to
    /// track, does nothing.
    /// Otherwise, if tracking, stops tracking (flag 256 stays). If flag 256 is set, starts tracking
    /// with the stored id and name.
    /// Flag 256 is restored to its entry value. Returns true.
    pub fn update_tracking_occupant(&self) -> bool {
        if self.seen_change_counter() == self.change_counter.get() {
            let cur = unk_addr(&self.tracked_occupant.borrow());
            let want = occ_addr(&self.get_occupant_to_track());
            if cur == want {
                return true;
            }
        }
        let saved_flags = self.flags.get();
        if self.tracked_occupant.borrow().is_some() || self.tracking_handle() != -1 {
            self.stop_tracking();
            self.set_flags(256, saved_flags & 0x100 != 0);
        }
        if saved_flags & 0x100 == 0 {
            self.set_flags(256, false);
            return true;
        }
        // Passes the stored `name` back in (assigning it to itself changes nothing).
        let name = EngineString::from_str(self.name.borrow().as_str());
        self.start_tracking(self.tracking_id(), &name);
        self.set_flags(256, saved_flags & 0x100 != 0);
        true
    }

    /// If `occ` differs from `tracked_occupant`, stops tracking (flag 256 stays).
    /// If the current automaton (`automaton_occupant`) is not `occ`, removes the callback registered on
    /// this dispatch's message target and calls `Remove(false)` on the current automaton.
    /// Sets `automaton_occupant` to `occ`, increments the change counter, and returns true.
    pub fn set_automata_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let p = occ.map_or(std::ptr::null(), |o| Rc::as_ptr(o).cast::<u8>());
        if unk_addr(&self.tracked_occupant.borrow()) != p {
            let keep = self.flags.get() & 0x100 != 0;
            self.stop_tracking();
            self.set_flags(256, keep);
        }
        let cur_automaton = self.automaton_occupant.borrow().clone();
        let mut l40: Option<Rc<dyn AutomatonInterface>> = None;
        if let Some(cur) = cur_automaton.as_ref() {
            l40 = cur.as_automaton();
            if let Some(a) = l40.as_ref()
                && occ_addr(&a.as_occupant()) != p
            {
                a.remove_callback(self.message_target().as_ref());
                a.remove(false);
            }
        }
        if occ_addr(&cur_automaton) != p {
            *self.automaton_occupant.borrow_mut() = occ.cloned();
            drop(cur_automaton);
        }
        self.change_counter.set(self.change_counter.get().wrapping_add(1));
        drop(l40);
        true
    }

    /// Resets the path and returns the location to the default, with `is_commute` set. Without flag
    /// `0x80`, returns false.
    /// The path finder (`path_finder`) searches for the city exit from the default destination
    /// (`default_destination`): sets flags 1 and 16, filter 0, destination by the sim's wealth (3: 4,
    /// 2: 2, otherwise 1), density 1, starts the search rect, and sets travel-type flag 463 to true.
    /// If `FindPath` does not return 1, returns false.
    /// If the final cell is inside the city, the location takes the building of its lot (keeping
    /// `is_commute`) and the in-city flag is set to 1.
    /// If outside, the neighbouring city on the other side (taken from the neighbours sim) is used: the
    /// cell is clamped to the edge, the in-city flag is cleared, no occupant is set, position is
    /// `cell << 4`, and the x and z position take the neighbouring city's position.
    pub fn validate_commute_location(&self, loc: &mut Location) -> bool {
        self.reset_path();
        let old = loc.occupant.take();
        drop(old);
        let mut d = Location::new();
        d.is_commute = 1;
        *loc = d;
        if self.flags.get() & 0x80 == 0 {
            return false;
        }
        let pf = self.path_finder.borrow().clone().expect("cSC4MySimDispatch +0x180: the original does not test");
        pf.set_flag(PathFinder_TripSettings(1));
        pf.set_flag(PathFinder_TripSettings(16));
        pf.set_trip_destination_filter(PathFinder_TripDestinationFilter(0));
        let sim = self.my_sim.borrow().clone().expect("cSC4MySimDispatch +0x170: the original does not test");
        let flag = match MySimInterface::get_wealth(&*sim) {
            3 => 4,
            2 => 2,
            _ => 1,
        };
        pf.set_destination_flag(PathFinder_DestinationFlag(flag));
        pf.set_traffic_density(1);
        let dd = self.default_destination.borrow().clone();
        pf.set_start_rect(self.get_location_cell_rect(&dd));
        pf.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(463), true);
        if pf.find_path() != 1 {
            return false;
        }
        let (mut x, mut z) = (0i32, 0i32);
        pf.get_end_cell(&mut x, &mut z);
        let city = ctx().city();
        if city.cell_is_in_bounds(x, z) {
            let lm = ctx().lot_manager();
            let Some(lot) = lm.get_lot(x, z, false) else { return false };
            let Some(b) = lot.get_building() else { return false };
            let old_occupant = loc.occupant.clone();
            let was_commute = loc.is_commute;
            let o = b.as_occupant();
            loc.set_by_occupant(Some(&o));
            loc.is_commute = was_commute;
            loc.in_city = 1;
            drop(old_occupant);
            return true;
        }
        let ns = ctx().neighbors_sim();
        let Some(rc) = ns.find_city_on_other_side_of_connection(x, z) else { return false };
        if x < 0 {
            x = 0;
        }
        if z < 0 {
            z = 0;
        }
        if x >= city.cell_count_x() {
            x = city.cell_count_x() - 1;
        }
        if z >= city.cell_count_z() {
            z = city.cell_count_z() - 1;
        }
        loc.in_city = 0;
        let old = loc.occupant.take();
        drop(old);
        loc.cell_x = x;
        loc.cell_z = z;
        loc.x = (x << 4).to_f32_lossy();
        loc.z = (z << 4).to_f32_lossy();
        rc.get_position(&mut loc.neighbor_city_x, &mut loc.neighbor_city_z);
        true
    }

    /// Dispatches a simulated vehicle or pedestrian along a route. An empty route returns 255. The `TravelType` is taken from the first step.
    /// The given automaton is reused if it belongs to the right occupant group (`IsOccupantGroup`) and does not have flag 1; otherwise a new one is created.
    /// With an automaton, the flags are set: `0x1_0000`, 0x40, 0x200000 and `0x100_0000` on; 0x200 and 0x2000 off; 0x100 if `walk`; 0x40 and 0x20 if not `walk`. Priority is set to 255. A traffic automaton then gets `SetRouteInfo`, plays the animation (model offset) and goes to state 0, or, when on foot, goes to state 7 with the offset.
    /// On success it becomes the dispatch's automaton, its model is recorded, and its position is set to the current location (cells are derived using the same rounding as `SetByOccupant`).
    /// On failure the automaton is removed (callback removed, then removal) and 255 is returned.
    pub fn basic_dispatch(
        &self,
        route: &mut VecDeque<PathFinder_RouteData>,
        automaton: Option<Rc<dyn AutomatonInterface>>,
        walk: bool,
    ) -> i32 {
        if route.is_empty() {
            return 255;
        }
        let (mut group, mut model) = (0i32, -1i32);
        let mut l96 = automaton.clone();
        let mut travel_type = i32::from(route[0].travel_type);
        self.get_auto_group_and_model_type(travel_type, Some(&mut group), Some(&mut model));
        let (automaton, has_automaton) = match automaton {
            None => {
                l96 = self.create_automaton(travel_type);
                (l96.clone(), l96.is_some())
            }
            Some(a) => {
                let occ = a.as_occupant().expect("AsOccupant: the original does not test");
                if !occ.is_occupant_group(group.cast_unsigned()) || a.check_automata_flag(1) {
                    drop(l96.take());
                    drop(a);
                    l96 = self.create_automaton(travel_type);
                    (l96.clone(), l96.is_some())
                } else {
                    (Some(a), true)
                }
            }
        };
        let Some(automaton) = automaton.filter(|_| has_automaton) else {
            drop(l96);
            return 255;
        };
        let mut ok = has_automaton;
        automaton.set_automata_flag(65536, true);
        automaton.set_automata_flag(64, true);
        automaton.set_automata_flag(2097152, true);
        automaton.set_automata_flag(16777216, true);
        automaton.set_automata_flag(512, false);
        automaton.set_automata_flag(8192, false);
        automaton.set_automata_flag(256, walk);
        automaton.set_automata_flag(64, !walk);
        automaton.set_automata_flag(32, !walk);
        automaton.set_priority(255);
        let anim_id = self.models.borrow().get(&model).map_or(-1, |e| e.1);
        // the TrafficAutomaton face is the class trait (its embedded class is `traffic()`)
        let l88 = ::av_automata::traffic_automata::traffic_class_of(&automaton);
        match l88.as_ref() {
            None => ok = false,
            Some(_t) => {
                if walk {
                    automaton.set_state(
                        7,
                        None,
                        -1.0,
                        false,
                        if anim_id < 0 { 0 } else { anim_id.cast_unsigned() },
                        0,
                        None,
                    );
                } else {
                    ok = traffic_set_route_info(&automaton, route, true, false);
                    if anim_id >= 0 {
                        automaton.play_anim_by_id(anim_id.cast_unsigned());
                    }
                    automaton.set_state(0, None, -1.0, false, 0, 0, None);
                }
            }
        }
        if ok {
            let occ = automaton.as_occupant();
            self.set_automata_occupant(occ.as_ref());
            self.put_current_model_type(model);
            let tracked = self.automaton_occupant.borrow().clone().expect("cSC4MySimDispatch +0x168");
            let mut pos = [0f32; 3];
            tracked.get_position(&mut pos);
            let mut cur = self.current_location.borrow_mut();
            cur.x = pos[0];
            cur.z = pos[2];
            cur.cell_x = floor_cell(pos[0] * 0.0625, false);
            cur.cell_z = floor_cell(pos[2] * 0.0625, true);
        } else {
            automaton.remove_callback(self.message_target().as_ref());
            automaton.remove(false);
            travel_type = 255;
        }
        drop(l88);
        drop(automaton);
        drop(l96);
        travel_type
    }

    /// Takes the path segment up to the next switch. With two or more steps, dispatches it via basic dispatch; otherwise returns 255.
    pub fn basic_dispatch_on_new_path_leg(&self, a: Option<Rc<dyn AutomatonInterface>>, walk: bool) -> i32 {
        let mut l88 = VecDeque::new();
        if self.get_next_switch_path_segment(&mut l88, false) && l88.len() >= 2 {
            self.basic_dispatch(&mut l88, a, walk)
        } else {
            255
        }
    }

    /// The route step `route_index` (or `route_index - 1`).
    fn route_at(&self, i: i32) -> PathFinder_RouteData {
        self.route.borrow()[i.wrap::<usize>()]
    }

    /// Makes the step before `route_index` the current location (cell and `cell << 4`) and returns its
    /// travel type. Called by switch travel after jumping to the next switch.
    fn take_previous_step(&self) -> i32 {
        let rd = self.route_at(self.route_index() - 1);
        let (x, z) = (i32::from(rd.x), i32::from(rd.z));
        let mut cur = self.current_location.borrow_mut();
        cur.cell_x = x;
        cur.cell_z = z;
        cur.x = (x << 4).to_f32_lossy();
        cur.z = (z << 4).to_f32_lossy();
        i32::from(rd.travel_type)
    }

    /// The destination (`destination`) becomes the current location (occupant and the position fields
    /// onward) if it is a building.
    fn move_to_destination_building(&self) {
        let dest = self.destination.borrow().clone();
        if self.is_building(&dest) {
            *self.current_location.borrow_mut() = dest;
        }
    }

    /// The deadline is the clock counter plus the given amount (the current location's deadline).
    fn set_deadline(&self, add: i32) {
        self.current_location.borrow_mut().deadline = self.clock_counter().wrapping_add(add);
    }

    /// The transport switch state machine. Computes the new travel type, the state, and the flags to
    /// clear and set.
    /// At the end writes the travel type (incrementing the change counter if it changed), sets the state,
    /// calls `set_stuck` with 0x40, sets `0x2401` with 1, clears the flags to clear and sets the flags
    /// to set. Returns true.
    pub fn switch_travel(&self) -> bool {
        let mut travel_type = self.travel_type();
        let flags = self.flags.get();
        let (mut state, flags_clear, flags_set): (i32, i32, i32);
        if flags & 0x41 == 64 {
            state = -1;
            flags_clear = 0;
            flags_set = 0;
        } else {
            state = self.state.get();
            if flags & 1 == 0 {
                let early = travel_type == 254 && flags & 4 == 0 && {
                    let cur = self.current_location.borrow();
                    !cur.eq_loc(&self.default_destination.borrow()) && !cur.eq_loc(&self.commute_destination.borrow())
                };
                if early {
                    self.set_deadline(self.param_wait_time());
                    flags_clear = 0;
                    flags_set = 1;
                } else {
                    (travel_type, state, flags_clear, flags_set) = self.switch_travel_moving(travel_type, flags, state);
                }
            } else {
                (travel_type, state, flags_clear, flags_set) = self.switch_travel_idle(travel_type, state);
            }
        }
        if self.travel_type() != travel_type {
            self.change_counter.set(self.change_counter.get().wrapping_add(1));
        }
        self.put_travel_type(travel_type);
        self.set_state(state);
        if flags_set & 0x40 != 0 {
            self.set_stuck();
        }
        if flags_set & 1 != 0 {
            self.set_flags(9217, true);
        }
        self.set_flags(flags_clear, false);
        self.set_flags(flags_set, true);
        true
    }

    /// switchTravel without flag 1 (L1006b0bb5): transport wait (0x10), wait (4), switch in the middle of the
    /// route (0x20) or a new leg. Returns (v2, v4, v5, v6).
    fn switch_travel_moving(&self, mut travel_type: i32, flags_in: i32, mut state: i32) -> (i32, i32, i32, i32) {
        let (flags_clear, mut flags_set): (i32, i32);
        if flags_in & 0x10 != 0 {
            return self.switch_travel_transit(travel_type, state);
        }
        if flags_in & 4 != 0 {
            if self.current_location.borrow().deadline < self.clock_counter() {
                travel_type = self.basic_dispatch_on_new_path_leg(None, false);
                return if travel_type == 255 { (travel_type, state, 0, 64) } else { (travel_type, state, 1078, 512) };
            }
            return (travel_type, state, 0, 0);
        }
        if flags_in & 0x20 == 0 {
            travel_type = self.basic_dispatch_on_new_path_leg(None, false);
            if travel_type != 255 {
                return (travel_type, state, 1078, 512);
            }
            if !self.jump_to_next_switch() {
                self.notify_my_sim(MSG_DISPATCH_STUCK, 0, 0, 0);
                return (travel_type, -1, 0, 0);
            }
            travel_type = self.take_previous_step();
            return (travel_type, state, 2, 544);
        }
        let rd = self.route_at(self.route_index());
        let t = i32::from(rd.travel_type);
        if t == 254 {
            let both = {
                let cur = self.current_location.borrow();
                cur.in_city != 0 && self.destination.borrow().in_city != 0
            };
            if both {
                flags_set = 2;
            } else {
                let o = self.current_location.borrow_mut().occupant.take();
                drop(o);
                self.set_automata_occupant(None);
                flags_set = 6;
            }
            let (dest, cur) = (self.destination.borrow().clone(), self.current_location.borrow().clone());
            let d = cvttss2si(self.distance_between_locations(&dest, &cur));
            if d > self.param_far_dist().wrapping_mul(self.param_far_dist()) {
                flags_set |= 0x421;
                self.set_deadline(self.param_wait_time());
                self.notify_my_sim(MSG_DISPATCH_FAR, 0, 0, 0);
                travel_type = 254;
                flags_clear = 1120;
            } else {
                let flags = self.flags.get();
                let away = ((flags | flags_set) & 4 | flags & 1) == 0 && {
                    let dest = self.destination.borrow();
                    !dest.eq_loc(&self.default_destination.borrow()) && !dest.eq_loc(&self.commute_destination.borrow())
                };
                if away {
                    flags_set |= 0x421;
                    self.set_deadline(self.param_wait_time());
                    self.notify_my_sim(MSG_DISPATCH_ARRIVED, 0, 0, 0);
                    travel_type = 254;
                    flags_clear = 1120;
                } else {
                    {
                        let mut cur = self.current_location.borrow_mut();
                        cur.dwell_time = cur.dwell_time.wrapping_add(self.clock_counter());
                    }
                    self.move_to_destination_building();
                    self.notify_my_sim(MSG_DISPATCH_ARRIVED, 0, 0, 0);
                    state = 3;
                    travel_type = 254;
                    flags_clear = 33888;
                }
            }
            return self.switch_travel_end_leg(travel_type, state, flags_clear, flags_set);
        }
        if travel_type == t {
            let aut = self.automaton_occupant.borrow().clone().and_then(|o| o.as_automaton());
            let flags_out = self.basic_dispatch_on_new_path_leg(aut.clone(), false);
            if flags_out == 255 {
                self.set_stuck();
            } else {
                self.set_flags(512, true);
                self.set_flags(1024, false);
                if self.travel_type() != flags_out {
                    self.change_counter.set(self.change_counter.get().wrapping_add(1));
                }
                self.put_travel_type(flags_out);
            }
            drop(aut);
            self.clear_destinations_and_wait();
            return (254, state, 32, 3);
        }
        if (0..=8).contains(&travel_type) && (463u32 >> travel_type) & 1 != 0 {
            if t <= 8 {
                if (460u32 >> t) & 1 != 0 {
                    let o = self.current_location.borrow_mut().occupant.take();
                    drop(o);
                    flags_set = 16;
                    self.set_deadline(self.param_transit_wait());
                } else if (3u32 >> t) & 1 != 0 {
                    let o = self.current_location.borrow_mut().occupant.take();
                    drop(o);
                    flags_set = 1;
                    self.set_deadline(self.param_wait_time());
                } else {
                    flags_set = 0;
                }
            } else {
                flags_set = 0;
            }
            self.set_automata_occupant(None);
            return self.switch_travel_end_leg(travel_type, state, 32, flags_set);
        }
        if (travel_type.cast_unsigned()).wrapping_sub(254) < 2 {
            state = -1;
        }
        self.clear_destinations_and_wait();
        (254, state, 32, 3)
    }

    /// Without any of the flags 0x53, turns on 3, clears the destinations, the deadline, and 254.
    fn switch_travel_end_leg(
        &self,
        mut travel_type: i32,
        state: i32,
        flags_clear: i32,
        mut flags_set: i32,
    ) -> (i32, i32, i32, i32) {
        if flags_set & 0x53 == 0 {
            flags_set |= 3;
            self.clear_destinations_and_wait();
            travel_type = 254;
        }
        (travel_type, state, flags_clear, flags_set)
    }

    /// Clears `destinations` and sets the deadline to the clock counter plus the given amount.
    fn clear_destinations_and_wait(&self) {
        let ds = std::mem::take(&mut *self.destinations.borrow_mut());
        drop(ds);
        self.set_deadline(self.param_wait_time());
    }

    /// Switch travel with flag `0x10`: with no occupant at the location, looks for the stop of the
    /// current step's transport around it and places itself on it.
    /// With a stop, past the deadline, a new leg, or the transport's automaton in the cell, enters the new leg.
    fn switch_travel_transit(&self, mut leg: i32, prev_val: i32) -> (i32, i32, i32, i32) {
        let rd = self.route_at(self.route_index());
        let om = ctx().occupant_manager();
        let (mut status, mut ret_code): (i32, i32);
        if self.current_location.borrow().occupant.is_none() {
            let i = rd.travel_type.wrapping_add(254);
            let group_id = if i <= 6 && (0x73u32 >> i) & 1 != 0 {
                self.put_transit_automaton_group(TRANSIT_AUTOMATON_GROUPS[i as usize]);
                TRANSIT_STOP_GROUPS[i as usize]
            } else {
                0
            };
            let (x, z) = (i32::from(rd.x), i32::from(rd.z));
            let (cx, cz) = {
                let c = self.current_location.borrow();
                (c.cell_x, c.cell_z)
            };
            let (x1, x2) = if cx > x { (x, cx) } else { (cx, x) };
            let (z1, z2) = if cz > z { (z, cz) } else { (cz, z) };
            let lo = [x1 - 1, z1 - 1];
            let hi = [x2 + 1, z2 + 1];
            let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&lo), Some(&hi), None, u32::MAX);
            for o in &list {
                if !o.is_occupant_group(group_id.cast_unsigned()) {
                    continue;
                }
                let tracked = {
                    let mut cur = self.current_location.borrow_mut();
                    if occ_addr(&cur.occupant) != Rc::as_ptr(o).cast::<u8>() {
                        cur.occupant = Some(o.clone());
                    }
                    cur.occupant.clone().unwrap()
                };
                let mut pos = [0f32; 3];
                tracked.get_position(&mut pos);
                {
                    let mut cur = self.current_location.borrow_mut();
                    cur.x = pos[0];
                    cur.z = pos[2];
                    cur.cell_x = floor_cell(pos[0] * 0.0625, false);
                    cur.cell_z = floor_cell(pos[2] * 0.0625, true);
                }
                self.set_deadline(self.param_transit_wait());
                self.put_transit_switch_wait(self.clock_counter());
                self.notify_my_sim(MSG_DISPATCH_TRANSIT_STOP, group_id, 0, 0);
                self.set_automata_occupant(None);
                break;
            }
            om.release_occupant_list(&mut list);
            drop(list);
            if self.current_location.borrow().occupant.is_none() {
                return (leg, prev_val, 0, 64);
            }
        }
        let mut l216: Option<Rc<dyn AutomatonInterface>> = None;
        if self.current_location.borrow().deadline < self.clock_counter() {
            leg = self.basic_dispatch_on_new_path_leg(None, false);
            if leg == 255 {
                ret_code = 64;
                status = 0;
            } else {
                ret_code = 512;
                status = 1078;
            }
        } else {
            let (cx, cz) = {
                let c = self.current_location.borrow();
                (c.cell_x, c.cell_z)
            };
            let cell = [cx, cz];
            let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&cell), Some(&cell), None, u32::MAX);
            status = 0;
            ret_code = 0;
            for o in &list {
                let exit_code = self.transit_automaton_group();
                drop(l216.take());
                if !o.is_occupant_group(exit_code.cast_unsigned()) {
                    continue;
                }
                let Some(a) = o.as_automaton() else { continue };
                l216 = Some(a.clone());
                a.add_callback(self.message_target().as_ref());
                a.set_automata_flag(16777216, true);
                a.set_automata_flag(65536, true);
                a.set_priority(255);
                leg = self.basic_dispatch_on_new_path_leg(Some(a), false);
                if leg == 255 {
                    ret_code = 64;
                    status = 0;
                } else {
                    ret_code = 512;
                    status = 1078;
                }
                break;
            }
            om.release_occupant_list(&mut list);
            drop(list);
        }
        drop(l216);
        (leg, prev_val, status, ret_code)
    }

    /// The U-Drive-It case, when flag 1 is set. If the automaton (`automaton_occupant`) is in state 7 of
    /// model 2 and the sim is on foot or by car, it only waits (or, with flag `0x2000`, goes on to the
    /// final step below). Otherwise the current location moves to the nearest road and a one-step walking
    /// dispatch is made. In the final step: within the deadline, plays the model's animation at its offset.
    /// Once expired, clears flag 1 and either reaches the destination or follows the route.
    fn switch_travel_idle(&self, mut leg: i32, mut stuck_val: i32) -> (i32, i32, i32, i32) {
        let mut l88 = self.automaton_occupant.borrow().clone().and_then(|o| o.as_automaton());
        let state = l88.as_ref().and_then(|a| a.get_state());
        let flag_bits = self.flags.get();
        let final_bits = flag_bits & 0x2000;
        let anim_offset = if final_bits == 0 {
            -1
        } else {
            self.notify_my_sim(MSG_DISPATCH_ROUTE, 0, 0, 0);
            self.models.borrow().get(&self.current_model_type()).map_or(-1, |e| e.1)
        };
        let tt = self.travel_type();
        let waiting = l88.is_some()
            && state
                .as_ref()
                .is_some_and(|s| self.current_model_type() == 2 && s.borrow().base().qword_8.trunc::<u32>() == 7)
            && (tt == 0 || tt == 254);
        if waiting {
            if flag_bits & 0x2000 == 0 {
                drop(l88);
                return (leg, stuck_val, 8194, 0);
            }
        } else {
            let mut l160 = self.current_location.borrow().clone();
            let rd = self.route_at(self.route_index());
            if rd.travel_type != 254 {
                let (x, z) = (i32::from(rd.x), i32::from(rd.z));
                l160.cell_x = x;
                l160.cell_z = z;
                l160.x = (x << 4).to_f32_lossy();
                l160.z = (z << 4).to_f32_lossy();
            }
            let snapped = {
                let mut cur = self.current_location.borrow().clone();
                let ok = self.snap_to_nearest_road_tile(&mut cur);
                if ok {
                    *self.current_location.borrow_mut() = cur;
                }
                ok || self.snap_to_nearest_road_tile(&mut l160)
            };
            let is_final;
            if snapped {
                *self.current_location.borrow_mut() = l160.clone();
                let rd = self.route_at(self.route_index());
                let mut l216 = VecDeque::new();
                l216.push_back(PathFinder_RouteData::new(rd.x, rd.z, 0));
                self.notify_my_sim(MSG_DISPATCH_ROUTE, 0, 0, 0);
                let dispatch_code = self.basic_dispatch(&mut l216, None, true);
                if dispatch_code == 255 {
                    self.notify_my_sim(MSG_DISPATCH_STUCK, 0, 0, 0);
                    stuck_val = -1;
                    leg = 255;
                } else if self.travel_type() != 254 {
                    leg = dispatch_code;
                }
                drop(l216);
                is_final = final_bits != 0;
            } else {
                self.notify_my_sim(MSG_DISPATCH_STUCK, 0, 0, 0);
                stuck_val = -1;
                is_final = false;
            }
            drop(l160);
            if !is_final {
                drop(l88);
                return (leg, stuck_val, 8194, 0);
            }
        }
        // L1006b130d
        drop(l88.take());
        l88 = self.automaton_occupant.borrow().clone().and_then(|o| o.as_automaton());
        if self.current_location.borrow().deadline >= self.clock_counter()
            && let Some(a) = l88.as_ref()
        {
            if anim_offset > 0 {
                a.play_anim_by_id(anim_offset.cast_unsigned());
            }
            drop(l88);
            return (leg, stuck_val, 8194, 0);
        }
        self.set_flags(1, false);
        let (dest, cur) = (self.destination.borrow().clone(), self.current_location.borrow().clone());
        let anim_len = cvttss2si(self.distance_between_locations(&dest, &cur));
        let anim_idx = self.param_far_dist().wrapping_mul(self.param_far_dist());
        let r;
        if self.travel_type() == 254 && self.flags.get() & 0x20 != 0 {
            if self.is_building(&dest) && (anim_len < anim_idx) {
                *self.current_location.borrow_mut() = dest;
            }
            let f24 = self.current_location.borrow().dwell_time;
            self.set_deadline(f24);
            r = (leg, 3, 41987, 0);
        } else {
            leg = self.basic_dispatch_on_new_path_leg(None, false);
            if leg == 255 {
                if self.jump_to_next_switch() {
                    leg = self.take_previous_step();
                    r = (leg, stuck_val, 8194, 544);
                } else if anim_len < anim_idx {
                    self.move_to_destination_building();
                    let f24 = self.current_location.borrow().dwell_time;
                    self.set_deadline(f24);
                    r = (255, 3, 41987, 0);
                } else {
                    self.notify_my_sim(MSG_DISPATCH_STUCK, 0, 0, 0);
                    r = (leg, -1, 8194, 0);
                }
            } else {
                r = (leg, stuck_val, 9271, 512);
            }
        }
        drop(l88);
        r
    }
}

// ---------------------------------------------------------------------------------------------
// R-O0-05b: Init/Shutdown/Reset, updateState, GoTo, DoMessage, the trip and U-Drive-It.

/// Message IDs that Init subscribes to on the message service: the tick (`1148682801`), the U-Drive-It one (`-1950625238`), and two end-of-direction ones (`-1497917951`, `-1497917935`).
pub const MSG_DISPATCH_TICK: u32 = <msg::MinuteChanged as MessageId>::ID;
/// The messages Init subscribes to, in order.
const DISPATCH_SUBSCRIPTIONS: Subscriptions =
    subscriptions![msg::MinuteChanged, msg::DispatchPylonGrab, msg::PostViewZoom, msg::PostViewRotate];
pub const MSG_DISPATCH_UDI: u32 = <msg::DispatchPylonGrab as MessageId>::ID;
pub const MSG_DISPATCH_DRIVE_END_A: u32 = <msg::PostViewZoom as MessageId>::ID;
pub const MSG_DISPATCH_DRIVE_END_B: u32 = <msg::PostViewRotate as MessageId>::ID;
/// `DoMessage`: U-Drive-It exit (`196289725`), update (`-2035478290`) and the automaton's callback
/// (`165228483` = 0x09d92fc3, with the code in data 2).
pub const MSG_DISPATCH_EXIT_UDI: u32 = <msg::PlayerDriveCallback as MessageId>::ID;
pub const MSG_DISPATCH_UPDATE: u32 = <msg::AnimationTick as MessageId>::ID;
pub const MSG_AUTOMATON_CALLBACK: u32 = <msg::AutomatonCallback as MessageId>::ID;
/// notifyMySim of the new trip (`-341808140`) and of the route without automaton (`1270291070`).
pub const MSG_DISPATCH_COMMUTE: i32 = -341_808_140;
pub const MSG_DISPATCH_ROUTE_READY: i32 = 1_270_291_070;
/// The `EnterUDriveIt` group (`0x4209`) and the advisor it notifies (`0x1d`).
pub const UDI_SITUATION_GROUP: u32 = 0x4209;
pub const UDI_ADVISOR: i32 = 0x1d;

/// The automaton occupant (`automaton_occupant`) viewed as an automaton.
fn automaton_of(o: &Rc<dyn OccupantInterface>) -> Option<Rc<dyn AutomatonInterface>> {
    o.as_automaton()
}

/// Gets the route info from a traffic automaton.
fn traffic_get_route_info(
    t: &Rc<dyn ::av_automata::traffic_automata::TrafficAutomatonClass>,
) -> Rc<RefCell<VecDeque<PathFinder_RouteData>>> {
    t.traffic().get_route_info()
}

impl MySimDispatch {
    /// Without a path finder (`path_finder`), subscribes the four messages on the message service and the
    /// automata tick at priority 255. It requests the path finder from the traffic simulator after releasing the
    /// old one.
    /// If read from a save, stops there. Otherwise sets `clock_24_hour` to the 24-hour clock, sends the default
    /// and route destinations back to the default (the route one with `is_commute` set), makes the current
    /// location the route one, sets state 3, resets the path, and clears the in-city flag. Returns true.
    pub fn init(&self) -> bool {
        if self.path_finder.borrow().is_none() {
            let t = self.message_target2();
            let ms = ms2().expect("SL::spMS2: the original does not test");
            DISPATCH_SUBSCRIPTIONS.add(&*ms, t.as_ref().expect("this+0x10"));
            if let Some(atm) = animation_tick_manager() {
                // Adds this dispatch as a tickable object at priority 255 on the automata manager.
                atm.add_tickable_object(t.as_ref(), 0xff);
            }
            let ts = ctx().traffic_sim();
            let old = self.path_finder.borrow_mut().take();
            drop(old);
            let mut pf = None;
            ts.create_path_finder(&mut pf);
            *self.path_finder.borrow_mut() = pf;
        }
        if self.loaded_from_save.get() != 0 {
            return true;
        }
        // Sets `clock_24_hour` to the 24-hour clock, taking a reference on the new one and
        // releasing the old one.
        {
            let clock = ctx().try_clock_24_hour().map(|c| c as Rc<dyn Object>);
            let old = std::mem::replace(&mut *self.clock_24_hour.borrow_mut(), clock);
            drop(old);
        }
        {
            let mut d = Location::new();
            d.deadline = self.default_destination.borrow().deadline;
            *self.default_destination.borrow_mut() = d;
            let mut c = Location::new();
            c.deadline = self.commute_destination.borrow().deadline;
            c.is_commute = 1;
            *self.commute_destination.borrow_mut() = c;
            self.copy_location(&self.commute_destination, &self.current_location);
            self.set_state(3);
            self.reset_path();
            self.put_udi_grabbed(0);
            true
        }
    }

    /// If a path finder exists, removes the automata-manager tick subscription (priority 255) and the four
    /// message-service subscriptions. Stops tracking while preserving flag 256 (saved and restored), resets,
    /// releases the 24-hour clock at `clock_24_hour` and the path finder. Returns true.
    pub fn shutdown(&self) -> bool {
        if self.path_finder.borrow().is_some() {
            let t = self.message_target2();
            if let Some(atm) = animation_tick_manager() {
                // Removes the dispatch's message target from the animation tick manager, using tick value `0xff`.
                atm.remove_tickable_object(t.as_ref(), 0xff);
            }
            let ms = ms2().expect("SL::spMS2: the original does not test");
            DISPATCH_SUBSCRIPTIONS.remove(&*ms, t.as_ref().expect("this+0x10"));
        }
        let saved_flag = self.flags.get() & 0x100 != 0;
        self.stop_tracking();
        self.set_flags(256, saved_flag);
        self.reset();
        let o = self.clock_24_hour.borrow_mut().take();
        drop(o);
        let p = self.path_finder.borrow_mut().take();
        drop(p);
        true
    }

    /// Resets the dispatch to its initial state. Stops tracking, and the tracked automaton loses its callback
    /// and leaves (`remove(false)`).
    /// Clears all flags and empties the destination queue. The current location, destination and default
    /// destination return to the default. The copy does not reset the last field, so the old value is kept.
    /// Sets the travel type to 255, incrementing the change counter if it changed. Sets the state to -1,
    /// resets the path, and releases the tracked occupant. Returns true.
    pub fn reset(&self) -> bool {
        self.stop_tracking();
        let tracked = self.automaton_occupant.borrow().clone();
        let l88 = tracked.as_ref().and_then(automaton_of);
        if let Some(a) = l88.as_ref() {
            a.remove_callback(self.message_target().as_ref());
            a.remove(false);
        }
        self.set_flags(-1, false);
        self.destinations.borrow_mut().clear();
        for l in [&self.current_location, &self.destination, &self.default_destination] {
            let mut d = Location::new();
            d.deadline = l.borrow().deadline;
            *l.borrow_mut() = d;
        }
        if self.travel_type() != 255 {
            self.change_counter.set(self.change_counter.get().wrapping_add(1));
        }
        self.put_travel_type(255);
        self.set_state(-1);
        self.reset_path();
        let o = self.automaton_occupant.borrow_mut().take();
        drop(o);
        drop(l88);
        true
    }

    /// `dst = src`, like assigning one location to another: the occupant (with reference counting)
    /// and the position fields onward.
    fn copy_location(&self, src: &RefCell<Location>, dst: &RefCell<Location>) {
        let s = src.borrow().clone();
        *dst.borrow_mut() = s;
    }

    /// Teleports to the default destination. The current location becomes the default, the travel type
    /// becomes 254, and the deadline becomes `clock_counter + 0x94`. Sends notice -341808110, and releases
    /// the tracked automaton (removes its callback, `Remove(false)`, clears `automaton_occupant`).
    fn teleport_to_default(&self) {
        self.copy_location(&self.default_destination, &self.current_location);
        self.bump_travel_type_254();
        self.notify_my_sim(MSG_DISPATCH_STUCK, 0, 0, 0);
        let tracked = self.automaton_occupant.borrow().clone();
        if let Some(t) = tracked
            && let Some(a) = automaton_of(&t)
        {
            a.remove_callback(self.message_target().as_ref());
            a.remove(false);
            let o = self.automaton_occupant.borrow_mut().take();
            drop(o);
            drop(a);
        }
    }

    /// Increments the change counter by 1, plus 1 more if the travel type was not already 254. Sets the
    /// travel type to 254 and the deadline becomes `clock_counter + 0x94`.
    fn bump_travel_type_254(&self) {
        let mut n = self.change_counter.get();
        if self.travel_type() != 254 {
            n = n.wrapping_add(1);
        }
        self.put_travel_type(254);
        self.change_counter.set(n.wrapping_add(1));
        let mut cur = self.current_location.borrow_mut();
        cur.deadline = self.clock_counter().wrapping_add(cur.dwell_time);
    }

    /// The state machine: -1 idle, 2 in transit, 3 stopped. It always ends by calling `update_tracking_occupant`, except in state 2 with flag `0x1_0000` (U-Drive-It), which returns earlier. Returns true.
    pub fn update_state(&self) -> bool {
        match self.state.get() {
            -1 => self.update_state_idle(),
            2 => {
                if !self.update_state_transit() {
                    return true;
                }
            }
            3 => self.update_state_stopped(),
            _ => {}
        }
        self.update_tracking_occupant();
        true
    }

    /// Handles the idle state (-1).
    fn update_state_idle(&self) {
        self.set_flags(65101, false);
        let mut teleported = false;
        if self.flags.get() & 0x80 != 0 {
            let eq = self.current_location.borrow().eq_loc(&self.default_destination.borrow());
            if eq {
                self.set_state(3);
            } else {
                self.set_flags(50, false);
                let eq = self.current_location.borrow().eq_loc(&self.default_destination.borrow());
                if self.flags.get() & 0x80 != 0 && !eq {
                    self.teleport_to_default();
                    self.set_state(3);
                    teleported = true;
                }
            }
        }
        // The destination queue's size is checked here.
        if !teleported && !self.destinations.borrow().is_empty() {
            self.set_state(3);
        }
    }

    /// Handles the in-transit state (2). Returns false at the early return when flag `0x1_0000` (U-Drive-It) is set.
    fn update_state_transit(&self) -> bool {
        let flags = self.flags.get();
        if flags & 0x1000 != 0 {
            if flags & 0x1_0000 != 0 {
                return false;
            }
            if flags & 0x40 != 0 {
                self.set_state(-1);
            } else if flags & 0x400 != 0 {
                self.switch_travel();
            } else if flags & 0x200 == 0 {
                let next_leg = self.basic_dispatch_on_new_path_leg(None, false);
                if next_leg == 255 {
                    self.set_stuck();
                } else {
                    self.set_flags(512, true);
                    self.set_flags(1024, false);
                    if self.travel_type() != next_leg {
                        self.change_counter.set(self.change_counter.get().wrapping_add(1));
                    }
                    self.put_travel_type(next_leg);
                }
            }
            return true;
        }
        let pf = || self.path_finder.borrow().clone().expect("cSC4MySimDispatch +0x180: the original does not test");
        // The final rectangle (x1, y1, x2, y2). With flag 0x800 it is not computed, and the single-cell test then gives false.
        let mut end_rect: Option<GridRect<i32>> = None;
        let l120f8;
        if flags & 0x800 == 0 {
            let tt = self.travel_type();
            l120f8 = flags & 0x4000 != 0 && self.automaton_occupant.borrow().is_some() && (tt | 1) != 255;
            self.reset_path();
            let p = pf();
            p.set_route_info(Some(self.route.clone()));
            p.set_flag(PathFinder_TripSettings(1));
            p.set_flag(PathFinder_TripSettings(16));
            p.set_traffic_density(1);
            if flags & 0x4000 != 0 && (tt.cast_unsigned() & 0xffff_fffe) != 254 {
                for (bit, t) in [(2, 1), (1, 0), (4, 2), (8, 3), (64, 6), (128, 7), (256, 8)] {
                    p.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(bit), tt == t);
                }
            } else {
                let no_drive = self.flags.get() & 0x20000 == 0;
                p.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(2), true);
                p.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(1), no_drive);
                for bit in [4, 8, 64, 128, 256] {
                    let walk = self.current_location.borrow().in_city == 0;
                    p.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(bit), walk & no_drive);
                }
            }
            p.set_trip_destination_filter(PathFinder_TripDestinationFilter(3));
            if self.destination.borrow().is_commute != 0 {
                self.copy_location(&self.destination, &self.commute_destination);
            }
            let r = self.get_location_cell_rect(&self.current_location.borrow().clone());
            p.set_start_rect(r);
            let r = self.get_location_cell_rect(&self.destination.borrow().clone());
            p.set_end_rect(r);
            end_rect = Some(r);
        } else {
            l120f8 = false;
        }
        let end_flag = pf().find_path();
        if end_flag == 1 {
            let in_range = self.route.borrow().len().wrap::<i64>();
            self.set_flags(2080, false);
            self.set_flags(4096, true);
            let seg_idx = if l120f8 { self.flags.get() & 1 != 0 } else { true };
            self.set_flags(1024, seg_idx);
            self.put_leg_end(0);
            self.put_route_index(0);
            let last = *self
                .route
                .borrow()
                .get((in_range - 1).wrap::<usize>())
                .expect("empty route: the original reads before the start");
            if let Some(r) = end_rect.filter(|r| r.x1 == r.x2 && r.y1 == r.y2) {
                self.route.borrow_mut().push_back(PathFinder_RouteData::new(
                    r.x1.trunc::<u16>(),
                    r.y1.trunc::<u16>(),
                    last.travel_type,
                ));
            }
            self.route.borrow_mut().push_back(PathFinder_RouteData::new(last.x, last.z, 254));
            self.set_next_path_leg();
            if !l120f8 {
                self.notify_my_sim(MSG_DISPATCH_ROUTE_READY, 0, 0, 0);
                return true;
            }
            let tracked = self.automaton_occupant.borrow().clone().expect("+0x168");
            let _l120 = ::av_automata::traffic_automata::traffic_class_of(&tracked)
                .expect("QI cSC4TrafficAutomaton: the original does not test");
            let mut l104 = VecDeque::new();
            self.get_next_switch_path_segment(&mut l104, false);
            traffic_set_route_info(&tracked, &l104, true, false);
            return true;
        }
        if end_flag == 2 {
            return true;
        }
        let f68 = self.path_retry_count().wrapping_add(1);
        if self.destination.borrow().in_city == 0 {
            let mut d = self.destination.borrow().clone();
            let ok = self.update_neighbor_location(f68, &mut d);
            *self.destination.borrow_mut() = d;
            if ok {
                pf().set_end_rect(self.get_location_cell_rect(&self.destination.borrow().clone()));
                return true;
            }
        } else if self.current_location.borrow().in_city == 0 {
            let mut c = self.current_location.borrow().clone();
            let ok = self.update_neighbor_location(f68, &mut c);
            *self.current_location.borrow_mut() = c;
            if ok {
                pf().set_start_rect(self.get_location_cell_rect(&self.current_location.borrow().clone()));
                return true;
            }
        }
        self.set_state(-1);
        self.notify_my_sim(MSG_DISPATCH_STUCK, 0, 0, 0);
        true
    }

    /// Handles the stopped state (3).
    fn update_state_stopped(&self) {
        {
            let mut d = self.destination.borrow_mut();
            d.occupant = None;
            d.in_city = 1;
            d.is_commute = 0;
            d.cell_x = -1;
            d.cell_z = -1;
            d.x = LOCATION_UNSET_POS;
            d.z = LOCATION_UNSET_POS;
        }
        if self.current_location.borrow().occupant.is_some() {
            self.set_automata_occupant(None);
        }
        let cur_valid = || self.current_location.borrow().is_valid();
        if !(self.clock_counter() > self.current_location.borrow().deadline
            || !cur_valid()
            || self.get_occupant_to_track().is_none())
        {
            return;
        }
        if !cur_valid() {
            let mut to_default = true;
            if self.current_location.borrow().is_commute != 0 {
                let ok = cur_valid() || {
                    let mut c = self.current_location.borrow().clone();
                    let ok = self.validate_commute_location(&mut c);
                    *self.current_location.borrow_mut() = c;
                    ok
                };
                if ok {
                    self.copy_location(&self.current_location, &self.commute_destination);
                    self.notify_my_sim(MSG_DISPATCH_COMMUTE, 0, 0, 0);
                    to_default = false;
                }
            }
            if to_default && self.default_destination.borrow().is_valid() {
                self.copy_location(&self.default_destination, &self.current_location);
                self.notify_my_sim(MSG_DISPATCH_STUCK, 0, 0, 0);
            }
        }
        let walk = self.current_location.borrow().in_city == 0;
        self.set_flags(4, walk);
        loop {
            let front_ok = match self.destinations.borrow().front() {
                None => break,
                Some(f) => f.clone(),
            }
            .is_valid();
            if front_ok {
                break;
            }
            self.destinations.borrow_mut().pop_front();
        }
        let mut l104 = Location::new();
        let front = self.destinations.borrow().front().cloned();
        match front {
            None => {
                if self.flags.get() & 0x80 != 0 {
                    let eq = self.current_location.borrow().eq_loc(&self.default_destination.borrow());
                    if !eq && self.default_destination.borrow().is_valid() {
                        l104 = self.default_destination.borrow().clone();
                    }
                }
            }
            Some(f) => {
                l104 = f;
                self.destinations.borrow_mut().pop_front();
            }
        }
        self.put_path_retry_count(0);
        if l104.is_commute != 0 && !l104.is_valid() && self.validate_commute_location(&mut l104) {
            *self.commute_destination.borrow_mut() = l104.clone();
            self.notify_my_sim(MSG_DISPATCH_COMMUTE, 0, 0, 0);
        }
        if !l104.is_valid() {
            if self.flags.get() & 0x80 != 0 {
                let eq = self.current_location.borrow().eq_loc(&self.default_destination.borrow());
                if !eq {
                    self.set_state(-1);
                }
            } else {
                self.set_state(-1);
            }
        } else if !self.current_location.borrow().eq_loc(&l104) {
            {
                // The copy does not fill the destination's deadline from the source value.
                let mut d = self.destination.borrow_mut();
                let f28 = d.deadline;
                *d = l104.clone();
                d.deadline = f28;
                d.deadline = d.dwell_time.wrapping_add(self.clock_counter());
            }
            self.set_state(2);
            self.set_flags(22528, false);
        }
    }

    /// Copies the location, occupant included. Outside transit, sets the saved time to
    /// `clock_counter` - 1, makes the queue contain only this location, and returns true.
    /// In transit, the location becomes the destination with an empty queue. If the tracked automaton has
    /// flag 1 set, clears 0x5800 and 0x4000 and returns true. Otherwise clears 0x5800, sets 0x4000, and calls
    /// `update_state`.
    /// An empty route, or a missing leg (`route_index` == 0x3c), marks the dispatch stuck and returns false.
    pub fn go_to(&self, loc: &Location) -> bool {
        let mut l96 = loc.clone();
        if l96.occupant.is_some() && l96.dwell_time < self.param_min_dwell() {
            l96.dwell_time = self.param_min_dwell();
        }
        if self.state.get() != 2 {
            let mut cur = self.current_location.borrow_mut();
            cur.deadline = self.clock_counter().wrapping_sub(1);
            drop(cur);
            let mut q = self.destinations.borrow_mut();
            q.clear();
            q.push_back(l96);
            return true;
        }
        self.destinations.borrow_mut().clear();
        *self.destination.borrow_mut() = l96;
        let tracked = self.automaton_occupant.borrow().clone();
        let l48 = tracked.as_ref().and_then(automaton_of);
        if l48.as_ref().is_some_and(|a| a.check_automata_flag(1)) {
            self.set_flags(22528, false);
            self.set_flags(16384, false);
            return true;
        }
        self.set_flags(22528, false);
        self.set_flags(16384, true);
        self.update_state();
        if !self.route.borrow().is_empty() && self.route_index() != self.leg_end() {
            return true;
        }
        self.set_stuck();
        drop(l48);
        false
    }

    /// Copies the location. If it is valid, or `notify` is set and the dispatch is in transit, or `notify` is set and
    /// `validate_commute_location` succeeds, it becomes the commute destination
    /// (`commute_destination`) and the function returns true. If `notify` is set, sends notice -341808140.
    /// Otherwise returns false.
    pub fn set_current_commute_destination(&self, loc: &Location, notify: bool) -> bool {
        let mut l96 = loc.clone();
        let ok = l96.is_valid() || (notify && (self.state.get() == 2 || self.validate_commute_location(&mut l96)));
        if !ok {
            return false;
        }
        *self.commute_destination.borrow_mut() = l96;
        if notify {
            self.notify_my_sim(MSG_DISPATCH_COMMUTE, 0, 0, 0);
        }
        true
    }

    /// Makes the current location the trip destination. Increments the trip counter by (travel type != 254) + 1,
    /// sets the travel type to 254, sets the saved time to `clock_counter` plus a second stored value, and sets
    /// the state to 3.
    pub fn teleport_to_commute_location(&self) -> bool {
        self.copy_location(&self.commute_destination, &self.current_location);
        self.bump_travel_type_254();
        self.set_state(3)
    }

    /// Without `can_u_drive_it`, returns false. In state 3 (stopped), at the default destination it
    /// goes to the commute destination, and vice versa (flag 0x20000 and `go_to`), returning true.
    /// Elsewhere it returns false.
    /// In transit (2), the tracked automaton enters the driving view. Advisor 0x1d is notified through its
    /// interface slot. With the situations manager, the automaton is treated as group 0x4209 if the group
    /// exists, and a joyride is started if `initiate_situation_for_occupant` fails or there is no group.
    /// Without a manager, `automata_enter_player_drive_view` is used.
    /// Sets flag `0x1_0000` and returns true. Any other state returns false.
    pub fn enter_u_drive_it(&self) -> bool {
        if !self.can_u_drive_it() {
            return false;
        }
        if self.state.get() != 2 {
            if self.state.get() != 3 {
                return false;
            }
            let at_def = self.current_location.borrow().eq_loc(&self.default_destination.borrow());
            let target = if at_def {
                &self.commute_destination
            } else {
                let at_com = self.current_location.borrow().eq_loc(&self.commute_destination.borrow());
                if !at_com {
                    return false;
                }
                &self.default_destination
            };
            self.set_flags(131072, true);
            let l = target.borrow().clone();
            self.go_to(&l);
            return true;
        }
        let tracked = self.automaton_occupant.borrow().clone();
        let Some(l40) = tracked.as_ref().and_then(automaton_of) else { return true };
        let sys = ctx().advisor_system();
        if let Some(adv) = sys.get_advisor(UDI_ADVISOR) {
            // Notifies the city-situations advisor, through its interface slot, to update my-sim advices.
            adv.update_my_sim_advices();
        }
        let city = ctx().city();
        match city.get_city_situation_manager() {
            None => {
                automata_enter_player_drive_view(&l40, self.message_target2().as_ref());
            }
            Some(m) => {
                let target = self.message_target2();
                if m.is_situation_available_by_guid(UDI_SITUATION_GROUP) {
                    m.treat_automaton_as_group(Some(&l40), UDI_SITUATION_GROUP);
                    let occ = l40.as_occupant();
                    if !m.initiate_situation_for_occupant(occ.as_ref(), None) {
                        m.start_joyride(Some(&l40), true, target.as_ref());
                    }
                } else {
                    m.start_joyride(Some(&l40), true, target.as_ref());
                }
            }
        }
        self.set_flags(65536, true);
        drop(l40);
        true
    }

    /// Outside U-Drive-It (flag `0x1_0000`), only clears flag 0x30000.
    /// Otherwise the tracked automaton loses its callback and leaves, the destination queue empties, and the
    /// current location and destination become the default destination. The travel type becomes 255,
    /// incrementing the trip counter if it changed. The state becomes -1, the path is reset, the tracked
    /// occupant is released, and flag 0x30000 is cleared. Returns true.
    pub fn exit_u_drive_it(&self) -> bool {
        if self.flags.get() & 0x1_0000 == 0 {
            self.set_flags(196608, false);
            return true;
        }
        let tracked = self.automaton_occupant.borrow().clone();
        let l40 = tracked.as_ref().and_then(automaton_of);
        if let Some(a) = l40.as_ref() {
            a.remove_callback(self.message_target().as_ref());
            a.remove(false);
        }
        drop(tracked);
        self.destinations.borrow_mut().clear();
        self.copy_location(&self.default_destination, &self.current_location);
        self.copy_location(&self.default_destination, &self.destination);
        if self.travel_type() != 255 {
            self.change_counter.set(self.change_counter.get().wrapping_add(1));
        }
        self.put_travel_type(255);
        self.set_state(-1);
        self.reset_path();
        let o = self.automaton_occupant.borrow_mut().take();
        drop(o);
        drop(l40);
        self.set_flags(196608, false);
        true
    }

    /// Always returns true.
    /// Unlike the original game, here data value 1 of the message is the automaton's address,
    /// as posted by the automata module, and it is compared by address with the tracked occupant,
    /// which is the same Rc.
    pub fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        match_msg!(msg {
            msg::DispatchPylonGrab(m) => {
                let _ = msg.get_unknown();
                self.put_udi_grabbed(u8::from(m.grabbed != 0));
            }
            msg::PlayerDriveCallback(_) => {
                if self.flags.get() & 0x1_0000 != 0 && msg.get_data(2).trunc::<u32>() == 1 {
                    self.exit_u_drive_it();
                }
            }
            msg::PostViewZoom(_) | msg::PostViewRotate(_) => {
                if self.udi_grabbed() == 0 {
                    return true;
                }
                let vm = ctx().vehicle_manager();
                if vm.is_camera_follow_updating() || vm.is_driving_mode() {
                    return true;
                }
                vm.set_camera_follow(None);
                self.put_udi_grabbed(0);
            }
            msg::CityPostInit(_) => {
                if self.loaded_from_save.get() == 0 {
                    return true;
                }
                self.init();
                self.loaded_from_save.set(0);
                let ms = ms2().expect("SL::spMS2: the original does not test");
                ms.unsubscribe::<msg::CityPostInit>(self.message_target2().as_ref().expect("this+0x10"));
                self.notify_my_sim(MSG_DISPATCH_FLAGS, 0, self.flags.get(), 0);
                self.notify_my_sim(MSG_DISPATCH_STATE, -2, self.state.get(), 0);
            }
            msg::AnimationTick(_) => {
                if self.path_finder.borrow().is_some() {
                    self.update_state();
                }
            }
            msg::AutomatonCallback(_) => self.on_automaton_callback(msg),
            msg::MinuteChanged(_) if self.path_finder.borrow().is_some() => {
                self.put_clock_counter(self.clock_counter().wrapping_add(5));
            }
            _ => {}
        });
        true
    }

    /// Is the message's data value 1 the tracked automaton (`automaton_occupant`)?
    fn is_tracked(&self, msg: &framework::message2::MessageRef) -> bool {
        let p = msg.get_data(1).wrap::<usize>() as *const ();
        self.automaton_occupant.borrow().as_ref().is_some_and(|o| Rc::as_ptr(o).cast::<()>() == p)
    }

    /// The position of the tracked occupant: x, z and the cells by rounding the position,
    /// as when a location is set from an occupant.
    fn tracked_cell(&self) -> (f32, f32, i32, i32) {
        let t = self.automaton_occupant.borrow().clone().expect("+0x168");
        let mut p = [0f32; 3];
        t.get_position(&mut p);
        (p[0], p[2], floor_cell(p[0] * 0.0625, false), floor_cell(p[2] * 0.0625, true))
    }

    /// Handles the callback message sent by the tracked automaton.
    fn on_automaton_callback(&self, msg: &framework::message2::MessageRef) {
        match msg.get_data(2).trunc::<u32>() {
            1 => {
                if self.flags.get() & 1 != 0 {
                    self.set_flags(8192, true);
                    self.update_state();
                }
            }
            5 => {
                if self.state.get() != 2 || self.flags.get() & 0x1_0000 != 0 {
                    return;
                }
                let tracked = self.automaton_occupant.borrow().clone().expect("+0x168: the original does not test");
                let l88 = ::av_automata::traffic_automata::traffic_class_of(&tracked)
                    .expect("QI cSC4TrafficAutomaton: the original does not test");
                let info = traffic_get_route_info(&l88);
                if info.borrow().len() >= 2 {
                    let rest: VecDeque<_> = info.borrow().iter().skip(1).copied().collect();
                    traffic_set_route_info(&tracked, &rest, true, false);
                } else {
                    let (x, z, cx, cz) = self.tracked_cell();
                    {
                        let mut cur = self.current_location.borrow_mut();
                        cur.x = x;
                        cur.z = z;
                        cur.cell_x = cx;
                        cur.cell_z = cz;
                    }
                    self.set_flags(1056, true);
                    self.set_next_path_leg();
                    self.update_state();
                }
            }
            2 => {
                if !self.is_tracked(msg) {
                    return;
                }
                if self.flags.get() & 0x1_0000 == 0 {
                    let d = self.destination.borrow().clone();
                    self.go_to(&d);
                    self.set_flags(1025, true);
                } else {
                    self.exit_u_drive_it();
                }
            }
            9 => {
                if !self.is_tracked(msg) {
                    return;
                }
                let o = self.current_location.borrow_mut().occupant.take();
                if o.is_some() {
                    drop(o);
                    self.change_counter.set(self.change_counter.get().wrapping_add(1));
                }
                if self.flags.get() & 0x20000 != 0 {
                    self.set_flags(131072, false);
                    self.enter_u_drive_it();
                }
                let (x, z, cx, cz) = self.tracked_cell();
                let (ccx, ccz) = {
                    let c = self.current_location.borrow();
                    (c.cell_x, c.cell_z)
                };
                if !((cx == ccx && cz == ccz) || self.flags.get() & 0x1_0000 != 0) {
                    let (dx0, dz0) = {
                        let d = self.destination.borrow();
                        (d.cell_x, d.cell_z)
                    };
                    let dx = (cx.cast_unsigned()).wrapping_sub(dx0.cast_unsigned());
                    let dz = (cz.cast_unsigned()).wrapping_sub(dz0.cast_unsigned());
                    let f24 = self.param_near_dist().cast_unsigned();
                    self.set_flags(
                        32768,
                        dx.wrapping_mul(dx).wrapping_add(dz.wrapping_mul(dz)) < f24.wrapping_mul(f24),
                    );
                }
                let mut cur = self.current_location.borrow_mut();
                cur.x = x;
                cur.z = z;
                cur.cell_x = cx;
                cur.cell_z = cz;
            }
            _ => {}
        }
    }
}

/// Puts the automaton into the player drive view, passing the dispatch's message target.
fn automata_enter_player_drive_view(a: &Rc<dyn AutomatonInterface>, t: Option<&framework::message2::TargetRef>) {
    ::av_automata::automata::AutomataManager::enter_player_drive_view(Some(a), t);
}

impl MySimDispatch {
    /// Returns the dispatch's own message2 target, whose `do_message` handles its messages.
    fn message_target2(&self) -> Option<framework::message2::TargetRef> {
        self.me.upgrade().map(|m| m as framework::message2::TargetRef)
    }
}

/// Returns the global animation tick manager, if available.
fn animation_tick_manager() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    ::av_lib::sl_accessor::atm_typed()
}

/// `SL::spMS2` as the message server.
fn ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Chooses the automata manager by group: 1 for vehicles, 2 for pedestrians, 0 for none.
pub fn pick_automata_manager_kind(group: i32) -> u32 {
    let v = group.wrapping_sub(VEHICLE_GROUP_BASE).cast_unsigned();
    if v <= 46 && (VEHICLE_GROUP_MASK >> (v & 63)) & 1 != 0 {
        1
    } else if PEDESTRIAN_GROUPS.contains(&group) {
        2
    } else {
        0
    }
}

impl Drop for MySimDispatch {
    /// Releases `my_sim` (zeroing it) first. Then releases the queue (`destinations`), the map, the route,
    /// another field, `clock_24_hour`, `automaton_occupant`, the string, `tracked_occupant`, and the
    /// occupants of `commute_destination`, `destination`, `default_destination` and `current_location`,
    /// in that order.
    fn drop(&mut self) {
        drop(self.my_sim.get_mut().take());
        self.destinations.get_mut().clear();
        self.models.get_mut().clear();
        self.route.borrow_mut().clear();
        drop(self.path_finder.get_mut().take());
        drop(self.clock_24_hour.get_mut().take());
        drop(self.automaton_occupant.get_mut().take());
        drop(std::mem::replace(self.name.get_mut(), EngineString::new()));
        drop(self.tracked_occupant.get_mut().take());
        drop(self.commute_destination.get_mut().occupant.take());
        drop(self.destination.get_mut().occupant.take());
        drop(self.default_destination.get_mut().occupant.take());
        drop(self.current_location.get_mut().occupant.take());
    }
}

/// Reads the tracked occupant from the stream, kept as a generic unknown.
fn read_tracked_occupant(su: &dyn IStream) -> Option<Rc<dyn Object>> {
    // The face 0x26bb767e holds the `Rc<dyn OccupantInterface>`: read as that, then upcast.
    let o: Option<Rc<dyn OccupantInterface>> = ::av_lib::load_save::read_serializable(su, false).ok().flatten();
    o.map(|o| o as Rc<dyn Object>)
}

/// Reads the 24-hour clock from the stream, kept as a generic unknown.
fn read_clock_24_hour(su: &dyn IStream) -> Option<Rc<dyn Object>> {
    // The face 0x681bd53a holds the `Rc<dyn TwentyFourHourClockInterface>`: read as that, then upcast.
    let o: Option<Rc<dyn TwentyFourHourClockInterface>> =
        ::av_lib::load_save::read_serializable(su, false).ok().flatten();
    o.map(|o| o as Rc<dyn Object>)
}

/// Neighbor connection types tried in order when checking for a travel connection. 13 marks the end of the list.
pub const K_VALID_NEIGHBOR_CONNECTION_TYPE_ARRAY: [i32; 10] = [3, 12, 8, 2, 10, 1, 7, 11, 6, 13];

framework::interface_id!(struct MySimDispatch = crate::my_sim::IID_MY_SIM_DISPATCH);

/// The dispatch as an object, written as part of the sim's save. It lives as long as its `Rc`.
impl Object for MySimDispatch {
    // Exposes the serializable and message-target interfaces, and answers its class ID with
    // itself, which is what the sim's read expects. Any other ID also gives the object itself.
    framework::interfaces! { MySimDispatch {
        dyn Serializable,
        dyn framework::message2::MessageTarget2Interface,
        struct MySimDispatch,
        _ id => |o: &Rc<MySimDispatch>, _iid: u32| o.me.upgrade().map(|m| m as framework::DynObj),
    } }
}

/// The message-target part of the dispatch. Its messages go to `do_message`.
impl framework::message2::MessageTarget2Interface for MySimDispatch {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        MySimDispatch::do_message(self, msg)
    }
}

/// Receives the automaton's callback messages through the same subobject. The old-style message (type and data 1..3) is converted to a standard message2 and passed to `do_message`.
impl MessageTarget2Interface for MySimDispatch {
    fn do_message(&mut self, msg: &dyn framework::message::Message2) -> bool {
        let m = crate::my_street_sim::old_message_to_ref(msg);
        MySimDispatch::do_message(self, &m)
    }
}

/// The `Serializable` part of the dispatch.
impl Serializable for MySimDispatch {
    /// Writes the dispatch's state to the output stream.
    fn write(&self, s: &dyn OStream) -> bool {
        MySimDispatch::write(self, s)
    }
    /// Reads the dispatch's state from the input stream.
    fn read(&self, s: &dyn IStream) -> bool {
        MySimDispatch::read(self, s)
    }
    /// Returns the dispatch's class ID, as used when saving.
    fn get_gzclsid(&self) -> u32 {
        MySimDispatch::get_gzclsid(self)
    }
}

#[cfg(test)]
mod tests_load_faces {
    use super::*;
    use av_iface::prelude::RoleLookup;
    use av_testkit::ObjectIStream;

    /// The sim's read gets its dispatch back by reading the dispatch's own class ID, which query-interface answers with `this`. Here it is read as `Rc<MySimDispatch>`. A null result after a load would break every later use.
    #[test]
    fn the_dispatch_answers_its_class_id_as_itself() {
        let d = MySimDispatch::new(None);
        let face = Rc::clone(&d).by_id(crate::my_sim::IID_MY_SIM_DISPATCH).expect("a face for its class ID");
        assert!(face.role::<MySimDispatch>().is_some_and(|m| Rc::ptr_eq(&m, &d)));

        let is = ObjectIStream::new(vec![d.clone() as Rc<dyn Serializable>]);
        let s: &dyn IStream = &*is;
        let read =
            ::av_lib::load_save::read_serializable_as::<MySimDispatch>(s, crate::my_sim::IID_MY_SIM_DISPATCH, false)
                .expect("read");
        assert!(read.is_some_and(|m| Rc::ptr_eq(&m, &d)));
    }

    /// An occupant that is also the 24-hour clock, as the serializer would create it: answers
    /// OccupantInterface (0x26bb767e), TwentyFourHourClockInterface (0x681bd53a) and Serializable.
    struct Saved;
    impl Object for Saved {
        framework::interfaces! { Saved { dyn OccupantInterface, dyn TwentyFourHourClockInterface, dyn Serializable } }
    }
    impl FakeOccupantInterface for Saved {}
    impl FakeTwentyFourHourClockInterface for Saved {}
    impl FakeSerializable for Saved {}

    /// Reading restores a saved occupant and hour clock, each looked up by its interface ID, so they are not dropped when the requested type differs.
    #[test]
    fn read_restores_the_tracked_occupant_and_the_clock() {
        let saved = Rc::new(Saved);
        let is = ObjectIStream::new(vec![saved.clone(), saved.clone()]);
        let s: &dyn IStream = &*is;
        let occupant = read_tracked_occupant(s);
        let clock = read_clock_24_hour(s);
        assert!(occupant.is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(&o), Rc::as_ptr(&saved))));
        assert!(clock.is_some_and(|c| std::ptr::addr_eq(Rc::as_ptr(&c), Rc::as_ptr(&saved))));
    }
}

#[cfg(test)]
mod tests_read_bounds;
#[cfg(test)]
mod tests_state;

#[cfg(test)]
mod state_tests {
    use super::*;

    /// Behaviour: the plain-data state of the dispatch can cross threads.
    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<MySimDispatchState>();
    }

    /// Behaviour: a new dispatch starts with its constructor parameters (near 10, far 10, wait 5). Why: they are the original defaults before any route is planned.
    #[test]
    fn new_dispatch_has_constructor_defaults() {
        let d = MySimDispatch::new(None);
        assert_eq!((d.param_near_dist(), d.param_far_dist(), d.param_wait_time()), (10, 10, 5));
        assert_eq!(d.param_min_dwell(), 0);
        assert_eq!(d.udi_grabbed(), 0);
    }

    /// Behaviour: setters read back and nested read-in-write arguments do not panic.
    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let d = MySimDispatch::new(None);
        d.put_leg_end(4);
        d.put_leg_end(d.leg_end() + 1);
        assert_eq!(d.leg_end(), 5);
        d.put_route_index(2);
        assert_eq!(d.route_index(), 2);
    }
}
