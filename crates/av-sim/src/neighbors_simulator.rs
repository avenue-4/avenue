//! The property holder is an `Rc<SCPropertyHolder>` member with its own reference count rather than a shared one.
//! Date members keep only their julian day, the only field this code uses.
//! Lists are `Vec`s: the front is index 0 and the back is the last element.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::load_save_help::{LoadError, MAX_VECTOR_COUNT, read_bounded_count};
use ::av_lib::property::PropertyHolder;
use ::av_lib::response_curve::ResponseCurve;
use av_iface::*;
use framework::message2::{
    Message2 as Msg2, MessageRef, MessageServer2Ext, MessageServer2Interface, MessageTarget2Interface, StandardMessage,
    TargetRef,
};

/// Interface ID of `MessageTarget2Interface`, which the simulator's query-interface answers.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Class ID reported by the neighbor connection.
pub const CLSID_NEIGHBOR_CONNECTION: u32 = 0x0a13_4f24;
/// Class ID reported by the neighbor deal.
pub const CLSID_NEIGHBOR_DEAL: u32 = 0x2a13_4f42;
/// Class ID reported by the neighbors simulator.
pub const CLSID_NEIGHBORS_SIMULATOR: u32 = 0xc990_c0a4;

/// Message type sent when reporting deal status.
pub const MSG_NEIGHBOR_DEAL_STATUS: u32 = <msg::UtilityStatus as MessageId>::ID;
/// The seven notifications subscribed at init and dropped at shutdown, in that order.
pub const NOTIFICATIONS: Subscriptions = subscriptions![
    msg::NetworkOccupantDestroyed,
    msg::TerrainEditA,
    msg::UtilityStatus,
    msg::SymmetricConnectionsDone,
    msg::OccupantRemoved,
    msg::SeedingOn,
    msg::AdvisorSystemB
];
/// The tuning exemplar's key.
pub const TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x7a4a_8458, instance_id: 0x6a46_9021 };
/// The response curve property read from the tuning exemplar (Init: GetProperty(172397395)).
pub const PROP_DEAL_RESPONSE_CURVE: u32 = 0x0a46_9353;
/// The tuning exemplar's garbage cost curve: the garbage unit cost as a function of garbage spending per unit
/// handled, read again on each commodity update.
pub const PROP_GARBAGE_COST_CURVE: u32 = 0x4b61_ffc9;
/// Months of landfill reserve used by `simulate_deals`, scaled by 12.0.
pub const PROP_DEAL_MONTHS: u32 = 0xea46_934f;
/// Days a suspended deal waits, as used by `simulate_deals`.
pub const PROP_DEAL_GRACE_DAYS: u32 = 0x6b58_8fad;
/// The extra days of the second suspension stage.
pub const PROP_DEAL_SUSPENSION_DAYS: u32 = 0x8b58_c59e;
/// The deal type checked against the export surplus.
pub const DEAL_TYPE_GARBAGE_EXPORT: u32 = 0x4773_ffe5;
/// The bool property of a connection's marker props (`DoTerrainChanged`, `CreateConnection`,
/// `DeleteConnection`: -895195755).
pub const PROP_CONNECTION_MARKER: u32 = 0xcaa4_6595;
/// The connection marker prop's exemplar (`CreateConnection`: CreateProp(703660032)).
pub const CONNECTION_PROP_ID: u32 = 0x29f1_0000;
/// `CreateConnection` posts it (type, x, z).
pub const MSG_CONNECTION_CREATED: u32 = <msg::ConnectionCreated as MessageId>::ID;
/// `DeleteConnection` posts it (type, x, z).
pub const MSG_CONNECTION_DELETED: u32 = <msg::ConnectionDeleted as MessageId>::ID;

/// The interface ID for the power pole occupant, used when the power line occupant reads its poles and when `DoMessage` queries for it. No constant for it exists in the av_iface crate.
pub const IID_POWER_POLE_OCCUPANT_QI: u32 = 0xa8c8_6142;
/// The interface ID for the network occupant, used by the interface lookup.
pub const IID_NETWORK_OCCUPANT_QI: u32 = 0xa821_ef94;
/// Occupant types DoMessage/DeleteOccupantConnection check: the network and power pole occupants.
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772_bf98;
pub const OCCUPANT_TYPE_POWER_POLE: u32 = 0x2890_d4de;

/// Deal flags (the CheckFlagsOr/SetFlags masks of this file).
pub const DEAL_FLAG_PROPOSED: i32 = 1;
pub const DEAL_FLAG_ACTIVE: i32 = 2;
pub const DEAL_FLAG_CANCELLED: i32 = 4;
pub const DEAL_FLAG_NO_REPORT: i32 = 128;

thread_local! {
    /// Records whether static initialisation has run; set once by Init.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

fn same<T: ?Sized, U: ?Sized>(a: &Rc<T>, b: &Rc<U>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Copies a property's data into a response curve. The call sites ignore the bool result.
fn set_response_curve_data(curve: &mut ResponseCurve, prop: &Rc<dyn PropertyInterface>) {
    curve.set_response_curve_data_from_property(Some(&**prop));
}

// ---------------------------------------------------------------------------------------------
// NeighborConnection
// ---------------------------------------------------------------------------------------------

/// Implements the neighbor connection interface, serialization, the property holder base,
/// and the traffic source interface.
pub struct NeighborConnection {
    /// Self handle: `as_traffic_source`, `update_traffic_volume` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The property holder base.
    holder: Rc<PropertyHolder>,
    /// Reference count. Release has no side effect; the field is kept because recorded test fixtures read it.
    ref_count: framework::refcount::RefCount,
    /// The connection type. The constructor leaves it uninitialised, so it is 0 here.
    pub type_: Cell<i32>,
    /// The connection cell in the city.
    pub cell: Cell<(i32, i32)>,
    /// The region cell on the other side.
    pub region_cell: Cell<(i32, i32)>,
    /// Bit 0 visited this cycle, bit 1 inactive.
    pub state_flags: Cell<u8>,
    /// A list of trip data (`TripData`).
    trips: Rc<RefCell<Vec<Rc<TripData>>>>,
    /// Flag for whether the traffic volume needs updating.
    pub traffic_volume_dirty: Cell<u8>,
}

impl NeighborConnection {
    /// Starts with count 0, a zeroed 17-byte block of cell and flag fields, an empty trip list, and a flag set to 1.
    /// Drop clears the trip list and releases the property holder's fields.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            holder: PropertyHolder::new().into_rc(),
            ref_count: framework::refcount::RefCount::new(0),
            type_: Cell::new(0),
            cell: Cell::new((0, 0)),
            region_cell: Cell::new((0, 0)),
            state_flags: Cell::new(0),
            trips: Rc::new(RefCell::new(Vec::new())),
            traffic_volume_dirty: Cell::new(1),
        })
    }

    /// The property holder base.
    pub fn property_holder(&self) -> &Rc<PropertyHolder> {
        &self.holder
    }
}

impl Object for NeighborConnection {
    // Interface lookup. AddRef increments the count. Release decrements it while it is above 1; at 1 the value is freed through its Rc and 0 is returned. The count is not behaviour beyond that (trait defaults).
    framework::interfaces! { NeighborConnection {
        dyn Serializable,
        dyn Object,
        dyn NeighborConnectionInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.ref_count.add_ref(),
            framework::refcount::Op::Release => self.ref_count.release(|| ()),
            framework::refcount::Op::Get => self.ref_count.get(),
        }
    }
}

impl NeighborConnectionInterface for NeighborConnection {
    fn as_serializable(self: Rc<Self>) -> Option<Rc<dyn Serializable>> {
        Some(self)
    }
    /// Returns the property-holder face of this connection.
    fn as_isc_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone() as Rc<dyn PropertyHolderInterface>)
    }

    /// Returns the traffic-source face of this connection.
    fn as_traffic_source(&self) -> Option<Rc<dyn TrafficSource>> {
        self.me.upgrade().map(|r| r as Rc<dyn TrafficSource>)
    }

    /// Returns the connection type.
    fn get_type(&self) -> i32 {
        self.type_.get()
    }

    /// Writes the connection cell's two coordinates to the outputs.
    fn get_connection_cell(&self, out_x: &mut i32, out_z: &mut i32) {
        (*out_x, *out_z) = self.cell.get();
    }

    /// Maps a connection cell lying just outside the city to the nearest inner edge cell, using the city's `CellCountX` and `CellCountZ` (no null check).
    /// Only when exactly one coordinate is outside the city is that coordinate clamped to the edge (0 or count-1) and true returned. Otherwise returns false and leaves the outputs untouched.
    fn get_connection_inner_cell(&self, inner_x: &mut i32, inner_z: &mut i32) -> bool {
        let city = ctx().city();
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        let (x, z) = self.cell.get();
        let out_x = x >= cx || x < 0;
        let out_z = z >= cz || z < 0;
        if out_z == out_x {
            return false;
        }
        *inner_x = x;
        *inner_z = z;
        if !out_x {
            *inner_z = if z < 0 { 0 } else { cz - 1 };
            return true;
        }
        *inner_x = if x < 0 { 0 } else { cx - 1 };
        true
    }

    fn get_region_cell_on_other_side_of_connection(&self, out_x: &mut i32, out_z: &mut i32) {
        (*out_x, *out_z) = self.region_cell.get();
    }

    /// Returns the city on the other side of the connection: none if there is no region or no city on the far side, otherwise the far region cell's city.
    fn get_city_on_other_side_of_connection(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        let region = ctx().try_sc4()?.get_region()?;
        let (x, z) = self.region_cell.get();
        region.get_city(x, z)
    }

    /// Repairs the connection by converting its connection cell into the neighbouring region cell, stored in the connection's region-cell fields.
    fn repair(&self, regional_city: Option<&Rc<dyn RegionalCityInterface>>) {
        let (x, z) = self.cell.get();
        let (mut rx, mut rz) = self.region_cell.get();
        NeighborsSimulator::convert_connection_cell_to_neighboring_region_cell(x, z, &mut rx, &mut rz, regional_city);
        self.region_cell.set((rx, rz));
    }

    /// Returns the visited-this-cycle flag.
    fn get_visited_this_cycle(&self) -> bool {
        self.state_flags.get() & 1 != 0
    }

    /// Sets the visited-this-cycle flag.
    fn set_visited_this_cycle(&self, visited_this_cycle: bool) {
        let v = self.state_flags.get();
        self.state_flags.set(if visited_this_cycle { v | 1 } else { v & 0xfe });
    }

    /// Returns whether the connection is active. The stored bit means inactive, so this is true when that bit is clear.
    fn get_is_active(&self) -> bool {
        (!(self.state_flags.get() >> 1)) & 1 != 0
    }

    /// Sets whether the connection is active. The stored bit means inactive, so setting active clears it.
    fn set_is_active(&self, is_active: bool) {
        let v = self.state_flags.get();
        self.state_flags.set(if is_active { v & 0xfd } else { v | 2 });
    }
}

impl Serializable for NeighborConnection {
    /// Serialises the connection: a version of 1, the type, the four cell coordinates, the flags byte, then the property holder's data. Returns false if the stream has an error.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(1);
        ostream.set_uint32(self.type_.get().cast_unsigned());
        let (x, z) = self.cell.get();
        let (rx, rz) = self.region_cell.get();
        ostream.set_sint32(x);
        ostream.set_sint32(z);
        ostream.set_sint32(rx);
        ostream.set_sint32(rz);
        ostream.set_uint8(self.state_flags.get());
        self.holder.write(ostream);
        !ostream.get_error()
    }

    /// Deserialises the connection. Only version 1 is accepted. The type is read into a temporary, so a failed read leaves it 0. Cells and flags are read in place, then the property holder's data. Returns false if the stream has an error.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut version = 0u16;
        istream.get_uint16(&mut version);
        if version != 1 {
            return false;
        }
        let mut t = 0u32;
        istream.get_uint32(&mut t);
        self.type_.set(t.cast_signed());
        let (mut x, mut z) = self.cell.get();
        istream.get_sint32(&mut x);
        istream.get_sint32(&mut z);
        self.cell.set((x, z));
        let (mut rx, mut rz) = self.region_cell.get();
        istream.get_sint32(&mut rx);
        istream.get_sint32(&mut rz);
        self.region_cell.set((rx, rz));
        let mut f = self.state_flags.get();
        istream.get_uint8(&mut f);
        self.state_flags.set(f);
        self.holder.read(istream);
        !istream.get_error()
    }

    framework::gzclsid! {
        /// Returns the class ID identifying neighbor connections.
        return CLSID_NEIGHBOR_CONNECTION
    }
}

impl TrafficSource for NeighborConnection {
    /// Returns the shared trip-data list of this connection.
    fn get_trip_data_list(&self) -> Rc<RefCell<Vec<Rc<TripData>>>> {
        self.trips.clone()
    }

    /// Recomputes this connection's trip traffic from the matching connection on the other side. Runs once per dirty flag, which is cleared first. If there is no connection across, the trip list is cleared.
    /// Otherwise, trips of type 2 or lower are totalled once per (type, index). Then, for each type and index: if there is less traffic than wanted, the deficit (truncated to 16 bits) goes to the first trip of that type and index in state 5, or else to a new trip appended at the back with state 4 and flag 0. If there is more traffic than wanted, matching trips in state 5 are trimmed or removed from the front, then matching trips in any state are trimmed or removed from the front.
    /// The second pass never advances past a trip of another type or index, so when it reaches one it loops forever, and this port does too.
    /// The new trip's remaining fields are zeroed rather than left stale. An add whose type * 9 + index passes the 27 counters is dropped.
    fn update_traffic_volume(&self) {
        if self.traffic_volume_dirty.get() == 0 {
            return;
        }
        self.traffic_volume_dirty.set(0);
        let ns = ctx().neighbors_sim();
        let me: Rc<dyn NeighborConnectionInterface> = self.me.upgrade().expect("cSC4NeighborConnection outside its Rc");
        let Some(other) = ns.find_connection_on_other_side_by_connection(Some(&me)) else {
            self.trips.borrow_mut().clear();
            return;
        };
        let mut counts = [0u32; 27];
        for t in self.trips.borrow().iter() {
            if t.byte_34 <= 2 {
                let i = t.byte_34 as usize * 9 + t.byte_35 as usize;
                if i < counts.len() {
                    counts[i] = counts[i].wrapping_add(t.value_30);
                }
            }
        }
        for ty in 0..3u8 {
            let mut want: Vec<u32> = Vec::new();
            let holder =
                other.as_isc_property_holder().expect("AsISCPropertyHolder null (GetPropertyValue dereferences it)");
            prop_u32s(&*holder, PROP_NEIGHBOR_TRIPS_LAST + u32::from(ty), &mut want);
            want.resize(9, 0);
            for idx in 0..9u8 {
                let have = counts[ty as usize * 9 + idx as usize];
                let want = want[idx as usize];
                if have < want {
                    let deficit = want.wrapping_sub(have).trunc::<u16>();
                    if deficit == 0 {
                        continue;
                    }
                    let mut l = self.trips.borrow_mut();
                    let mut left = deficit;
                    for t in l.iter_mut() {
                        if t.byte_34 == ty && t.byte_35 == idx && t.byte_37 == 5 {
                            let t = Rc::make_mut(t);
                            t.value_30 = t.value_30.wrapping_add(u32::from(deficit));
                            left = 0;
                            break;
                        }
                    }
                    if left != 0 {
                        l.push(Rc::new(TripData {
                            value_30: u32::from(deficit),
                            byte_34: ty,
                            byte_35: idx,
                            byte_36: 4,
                            byte_37: 0,
                            float_3c: 0.0,
                            ..Default::default()
                        }));
                    }
                } else if have > want {
                    let mut excess = have - want;
                    let mut l = self.trips.borrow_mut();
                    let mut i = 0;
                    while i < l.len() && excess != 0 {
                        let t = &l[i];
                        if t.byte_34 == ty && t.byte_35 == idx && t.byte_37 == 5 {
                            let c = t.value_30;
                            if excess < c {
                                Rc::make_mut(&mut l[i]).value_30 = c - excess;
                                excess = 0;
                                break;
                            }
                            excess -= c;
                            l.remove(i);
                        } else {
                            i += 1;
                        }
                    }
                    // The second pass starts at the front and only advances by erasing, so it never looks beyond the front node.
                    while !l.is_empty() && excess != 0 {
                        let t = &l[0];
                        if t.byte_34 != ty || t.byte_35 != idx {
                            // The front trip is not the one being trimmed: leave the excess untrimmed.
                            break;
                        }
                        let c = t.value_30;
                        if excess >= c {
                            excess -= c;
                            l.remove(0);
                        } else {
                            Rc::make_mut(&mut l[0]).value_30 = c - excess;
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Returns the rectangle a trip from this connection starts in: the connection's own cell, used as both corners, so the rectangle covers exactly that one cell.
    fn get_source_cells(&self) -> GridRect<i32> {
        let (x, z) = self.cell.get();
        GridRect { x1: x, y1: z, x2: x, y2: z }
    }
}

// ---------------------------------------------------------------------------------------------
// NeighborDeal
// ---------------------------------------------------------------------------------------------

/// Implements the neighbor deal interface, serialization, and the property holder base.
pub struct NeighborDeal {
    /// Self handle: `report_deal_status` hands out `this` from the deal's methods, which run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The property holder base.
    holder: Rc<PropertyHolder>,
    /// Reference count; Release has no side effect. Kept because recorded test fixtures read it.
    ref_count: framework::refcount::RefCount,
    /// The deal type. The constructor leaves it uninitialised, so it is 0 here.
    pub type_: Cell<i32>,
    /// The region cell on the other side (uninitialised by the ctor; 0 here).
    pub other_cell: Cell<(i32, i32)>,
    /// The region cell on the city side (uninitialised by the ctor; 0 here).
    pub city_cell: Cell<(i32, i32)>,
    pub amount: Cell<i32>,
    pub inc_amount: Cell<i32>,
    /// Not saved.
    pub inc_amount2: Cell<i32>,
    pub last_amount: Cell<i32>,
    /// Not saved.
    pub last_inc_amount: Cell<i32>,
    pub amount_used: Cell<i32>,
    pub cost: Cell<i64>,
    /// The julian day of each date: start, expiration, current, and suspension.
    pub start_date: Cell<u32>,
    pub expiration_date: Cell<u32>,
    pub current_date: Cell<u32>,
    pub suspension_date: Cell<u32>,
    pub flags: Cell<i32>,
}

impl NeighborDeal {
    /// Starts with count 0, zeroes the 32-byte amounts and cost block, sets four dates to their defaults, and sets flags to 129.
    /// Drop only releases the property holder's fields.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            holder: PropertyHolder::new().into_rc(),
            ref_count: framework::refcount::RefCount::new(0),
            type_: Cell::new(0),
            other_cell: Cell::new((0, 0)),
            city_cell: Cell::new((0, 0)),
            amount: Cell::new(0),
            inc_amount: Cell::new(0),
            inc_amount2: Cell::new(0),
            last_amount: Cell::new(0),
            last_inc_amount: Cell::new(0),
            amount_used: Cell::new(0),
            cost: Cell::new(0),
            start_date: Cell::new(0),
            expiration_date: Cell::new(0),
            current_date: Cell::new(0),
            suspension_date: Cell::new(0),
            flags: Cell::new(129),
        })
    }

    /// The property holder base.
    pub fn property_holder(&self) -> &Rc<PropertyHolder> {
        &self.holder
    }
}

/// Sends a deal status report message for the given deal.
/// A new standard message is built with type 0xea418d8f, data1 0, and the deal attached. A null deal still sends, with no attached unknown. The message is sent immediately when `post` is false and posted otherwise, through the message service with no null check.
pub fn report_deal_status(post: bool, deal: Option<&NeighborDeal>) {
    let deal: Option<Rc<dyn NeighborDealInterface>> = match deal {
        None => None,
        Some(d) => {
            // Self handle: the deal's methods run through `&dyn NeighborDealInterface`
            let Some(me) = d.me.upgrade() else { return };
            Some(me as Rc<dyn NeighborDealInterface>)
        }
    };
    let ms2 = sl_ms2().expect("SL::spMS2 (the original does not check)");
    let status = msg::UtilityStatus { status: 0, deal };
    if post {
        ms2.post(&status, false);
    } else {
        ms2.send(&status);
    }
}

impl Object for NeighborDeal {
    // Interface lookup. AddRef increments the count. Release decrements it while it is above 1; at 1 the value is freed through its Rc and 0 is returned. The count is not behaviour beyond that (trait defaults).
    framework::interfaces! { NeighborDeal {
        dyn Serializable,
        dyn Object,
        dyn NeighborDealInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.ref_count.add_ref(),
            framework::refcount::Op::Release => self.ref_count.release(|| ()),
            framework::refcount::Op::Get => self.ref_count.get(),
        }
    }
}

impl NeighborDealInterface for NeighborDeal {
    fn as_serializable(self: Rc<Self>) -> Option<Rc<dyn Serializable>> {
        Some(self)
    }
    /// Stores the two coordinates of the region cell on the city side of the connection.
    fn set_region_cell_on_city_side_of_connection(&self, x: i32, z: i32) {
        self.city_cell.set((x, z));
    }
    /// Returns the region cell on the city side of the connection through the two outputs.
    fn get_region_cell_on_city_side_of_connection(&self, out_x: &mut i32, out_z: &mut i32) {
        (*out_x, *out_z) = self.city_cell.get();
    }
    /// Stores the region cell (two coordinates) for the city on the other side of the connection.
    fn set_region_cell_on_other_side_of_connection(&self, x: i32, z: i32) {
        self.other_cell.set((x, z));
    }
    /// Reads the region cell on the other side of the connection into the two output values.
    fn get_region_cell_on_other_side_of_connection(&self, out_x: &mut i32, out_z: &mut i32) {
        (*out_x, *out_z) = self.other_cell.get();
    }

    /// Returns the city on the other side of the connection. Returns `None` when there is no region; otherwise returns the city at the stored region cell.
    fn get_city_on_other_side_of_connection(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        let region = ctx().try_sc4()?.get_region()?;
        let (x, z) = self.other_cell.get();
        region.get_city(x, z)
    }

    /// Returns the deal type.
    fn get_type(&self) -> i32 {
        self.type_.get()
    }
    /// Sets the deal type.
    fn set_type(&self, kind: i32) {
        self.type_.set(kind);
    }
    /// Returns the amount.
    fn get_amount(&self) -> i32 {
        self.amount.get()
    }

    /// Sets the amount. Does nothing without a city or its neighbors simulator, or when flags 0x300 are set. Otherwise stores the amount, reports the deal status unless flag 128 is set, and recalculates the cost directly.
    fn set_amount(&self, amount: i32) {
        let Some(city) = ctx().try_city() else { return };
        if city.get_neighbors_simulator().is_none() {
            return;
        }
        if self.check_flags_or(768) {
            return;
        }
        self.amount.set(amount);
        if !self.check_flags_or(DEAL_FLAG_NO_REPORT) {
            report_deal_status(false, Some(self));
        }
        self.update_cost();
    }

    /// Returns the last amount.
    fn get_last_amount(&self) -> i32 {
        self.last_amount.get()
    }
    /// Sets the last amount.
    fn set_last_amount(&self, last_amount: i32) {
        self.last_amount.set(last_amount);
    }
    /// Returns the last increment amount.
    fn get_last_inc_amount(&self) -> i32 {
        self.last_inc_amount.get()
    }
    /// Sets the last increment amount.
    fn set_last_inc_amount(&self, last_inc_amount: i32) {
        self.last_inc_amount.set(last_inc_amount);
    }
    /// Returns the increment amount.
    fn get_inc_amount(&self) -> i32 {
        self.inc_amount.get()
    }
    /// Sets the increment amount.
    fn set_inc_amount(&self, inc_amount: i32) {
        self.inc_amount.set(inc_amount);
    }
    /// Returns the second increment amount.
    fn get_inc_amount2(&self) -> i32 {
        self.inc_amount2.get()
    }
    /// Sets the second increment amount.
    fn set_inc_amount2(&self, second_amount: i32) {
        self.inc_amount2.set(second_amount);
    }
    /// Returns the amount used.
    fn get_amount_used(&self) -> i32 {
        self.amount_used.get()
    }
    /// Sets the amount used.
    fn set_amount_used(&self, amount_used: i32) {
        self.amount_used.set(amount_used);
    }
    /// Returns the stored cost.
    fn get_cost(&self) -> i64 {
        self.cost.get()
    }

    /// Recalculates the cost. Does nothing when flags 0x300 are set. Otherwise asks the city's neighbors simulator for the deal cost for this type and amount, using the city on the other side of the connection without checking whether that city exists. The result is truncated to an integer, and a zero cost becomes 1. Then reports the deal status (forced) unless flag 128 is set.
    fn update_cost(&self) {
        if self.check_flags_or(768) {
            return;
        }
        let ns = ctx()
            .try_city()
            .and_then(|c| c.get_neighbors_simulator())
            .expect("spCity->GetNeighborsSimulator (the original does not check)");
        let amount = f64::from(self.amount.get());
        let other = self.get_city_on_other_side_of_connection();
        let c = ns.get_deal_cost(self.type_.get(), amount, other.as_ref()).trunc_sat::<i64>();
        self.cost.set(if c != 0 { c } else { 1 });
        if self.check_flags_or(DEAL_FLAG_NO_REPORT) {
            return;
        }
        report_deal_status(true, Some(self));
    }

    /// Writes the start date into the given date object.
    fn get_start_date(&self, date: &dyn DateInterface) {
        date.set_4(self.start_date.get());
    }
    /// Stores the day number of the given date as the start date.
    fn set_start_date(&self, date: &dyn DateInterface) {
        self.start_date.set(date.day_number());
    }
    /// Writes the expiration date into the given date object.
    fn get_expiration_date(&self, date: &dyn DateInterface) {
        date.set_4(self.expiration_date.get());
    }
    /// Stores the day number of the given date as the expiration date.
    fn set_expiration_date(&self, date: &dyn DateInterface) {
        self.expiration_date.set(date.day_number());
    }
    /// Writes the current date into the given date object.
    fn get_current_date(&self, date_out: &dyn DateInterface) {
        date_out.set_4(self.current_date.get());
    }
    /// Stores the day number of the given date as the current date.
    fn set_current_date(&self, source_date: &dyn DateInterface) {
        self.current_date.set(source_date.day_number());
    }
    /// Writes the suspension date into the given date object.
    fn get_suspension_date(&self, date_out: &dyn DateInterface) {
        date_out.set_4(self.suspension_date.get());
    }
    /// Stores the day number of the given date as the suspension date.
    fn set_suspension_date(&self, source_date: &dyn DateInterface) {
        self.suspension_date.set(source_date.day_number());
    }

    /// Copies all fields from another deal, in this order: amount, amount used, cost, type, flags, increment amount, last amount, amount used again, the four dates (start, expiration, current, suspension) through one shared date object, then the two region cells.
    fn copy(&self, source_deal: &dyn NeighborDealInterface) {
        self.amount.set(source_deal.get_amount());
        self.amount_used.set(source_deal.get_amount_used());
        self.cost.set(source_deal.get_cost());
        self.type_.set(source_deal.get_type());
        self.flags.set(source_deal.get_flags());
        self.inc_amount.set(source_deal.get_inc_amount());
        self.last_amount.set(source_deal.get_last_amount());
        self.amount_used.set(source_deal.get_amount_used());
        let d = SharedDate::new(0);
        source_deal.get_start_date(&d);
        self.start_date.set(d.day_number());
        source_deal.get_expiration_date(&d);
        self.expiration_date.set(d.day_number());
        source_deal.get_current_date(&d);
        self.current_date.set(d.day_number());
        source_deal.get_suspension_date(&d);
        self.suspension_date.set(d.day_number());
        let (mut x, mut z) = self.other_cell.get();
        source_deal.get_region_cell_on_other_side_of_connection(&mut x, &mut z);
        self.other_cell.set((x, z));
        let (mut x, mut z) = self.city_cell.get();
        source_deal.get_region_cell_on_city_side_of_connection(&mut x, &mut z);
        self.city_cell.set((x, z));
    }

    /// Refreshes the deal state and returns 1 if the deal can go ahead, otherwise 0. For the deal types 0x4773ffe0, 0x4773ffe2 and 0x4773ffe4 (mask 21), if the cost exceeds the regional city's budget, sets flag 16 and returns 0. With a city on the other side, searches the neighbors simulator for a suitable connection: if one is found, returns 1. Otherwise sets flag 8 and returns 0.
    fn update_state(&self) -> i32 {
        let rc = ctx().try_sc4().and_then(|a| a.get_regional_city());
        let t = (self.type_.get().cast_unsigned()).wrapping_sub(0x4773_ffe0);
        if t <= 4 && (21u64 >> t) & 1 != 0 {
            let rc = rc.expect("spSC4->GetRegionalCity (the original does not check)");
            let budget = rc.get_budget();
            if (self.cost.get().to_f64_lossy()) > budget {
                self.set_flags(16, true);
                return 0;
            }
        }
        if let Some(city) = self.get_city_on_other_side_of_connection() {
            let ns = ctx().neighbors_sim();
            let found = ns.find_connection_suitable_for_deal(
                NeighborsSimulator_DealType(self.type_.get().cast_unsigned()),
                Some(&city),
            );
            if found.is_some() {
                return 1;
            }
        }
        self.set_flags(8, true);
        0
    }

    /// Cancels the deal: sets flag 4, clears flag 2, and sets the amount to 0.
    fn cancel(&self) {
        self.set_flags(DEAL_FLAG_CANCELLED, true);
        self.set_flags(DEAL_FLAG_ACTIVE, false);
        self.set_amount(0);
    }

    /// Activates a proposed deal (flag 1) that has none of flags 0x38. Sets flag 2, clears flags 1 and 4, and returns true. Otherwise does nothing.
    fn activate(&self) -> bool {
        if !self.check_flags_or(DEAL_FLAG_PROPOSED) {
            return false;
        }
        if self.check_flags_or(56) {
            return false;
        }
        self.set_flags(DEAL_FLAG_ACTIVE, true);
        self.set_flags(DEAL_FLAG_PROPOSED, false);
        self.set_flags(DEAL_FLAG_CANCELLED, false);
        true
    }

    /// Returns the flags.
    fn get_flags(&self) -> i32 {
        self.flags.get()
    }

    /// Clears or sets the given flag bits. When flag 0x100 is already set, the 0x38 bits are removed from the mask first. Then reports the deal status unless flag 128 of the new flags is set or nothing changed. Always returns true.
    fn set_flags(&self, bits: i32, enable: bool) -> bool {
        let old = self.flags.get();
        let new = if enable {
            let masked = if (old >> 8) & 1 == 0 { bits } else { bits & (0xffff_ffc7u32.cast_signed()) };
            (if bits & 0x38 == 0 { bits } else { masked }) | old
        } else {
            !bits & old
        };
        self.flags.set(new);
        if self.check_flags_or(DEAL_FLAG_NO_REPORT) || new == old {
            return true;
        }
        report_deal_status(true, Some(self));
        true
    }

    /// Returns whether all of the given flag bits are set.
    fn check_flags_and(&self, bits: i32) -> bool {
        self.flags.get() & bits == bits
    }
    /// Returns whether any of the given flag bits are set.
    fn check_flags_or(&self, bits: i32) -> bool {
        self.flags.get() & bits != 0
    }

    /// Creates a new deal holding a copy of this one's contents, with flag 128 set to the given value, and returns it. If both region cells have a city and the current regional city is not the one on the city side, the clone is seen from the other city: its cells are swapped, and the type's e0/e1, e2/e3 and e4/e5 pairs are swapped. A missing city sets flag 4 on the clone.
    fn clone(&self, no_report: bool) -> Option<Rc<dyn NeighborDealInterface>> {
        let deal = NeighborDeal::new();
        let d: Rc<dyn NeighborDealInterface> = deal.clone();
        d.copy(self);
        d.set_flags(DEAL_FLAG_NO_REPORT, no_report);
        let app = ctx().sc4();
        let current = app.get_regional_city();
        let (cx, cz) = self.city_cell.get();
        let (ox, oz) = self.other_cell.get();
        let city_side = app.get_region().expect("spSC4->GetRegion").get_city(cx, cz);
        let other_side = app.get_region().expect("spSC4->GetRegion").get_city(ox, oz);
        match (city_side, other_side) {
            (Some(cs), Some(_)) => {
                let is_current = current.as_ref().is_some_and(|c| same(c, &cs));
                if !is_current {
                    d.set_region_cell_on_city_side_of_connection(ox, oz);
                    d.set_region_cell_on_other_side_of_connection(cx, cz);
                    let swapped = match d.get_type().cast_unsigned() {
                        0x4773_ffe0 => Some(0x4773_ffe1u32),
                        0x4773_ffe1 => Some(0x4773_ffe0),
                        0x4773_ffe2 => Some(0x4773_ffe3),
                        0x4773_ffe3 => Some(0x4773_ffe2),
                        0x4773_ffe4 => Some(0x4773_ffe5),
                        0x4773_ffe5 => Some(0x4773_ffe4),
                        _ => None,
                    };
                    if let Some(t) = swapped {
                        d.set_type(t.cast_signed());
                    }
                }
            }
            _ => {
                d.set_flags(DEAL_FLAG_CANCELLED, true);
            }
        }
        Some(d)
    }
}

impl Serializable for NeighborDeal {
    /// Writes the deal to the stream: a version marker of 5, then type, other cell, amount, amount used, cost as a signed 64-bit value, flags, city cell, increment amount, last amount, amount used again, the current, start and expiration days, the property holder, and the suspension day. Returns true if the stream has no error. The second increment amount and the last increment amount are not written.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(5);
        ostream.set_uint32(self.type_.get().cast_unsigned());
        let (ox, oz) = self.other_cell.get();
        ostream.set_sint32(ox);
        ostream.set_sint32(oz);
        ostream.set_sint32(self.amount.get());
        ostream.set_sint32(self.amount_used.get());
        ostream.set_sint64(self.cost.get());
        ostream.set_sint32(self.flags.get());
        let (cx, cz) = self.city_cell.get();
        ostream.set_sint32(cx);
        ostream.set_sint32(cz);
        ostream.set_sint32(self.inc_amount.get());
        ostream.set_sint32(self.last_amount.get());
        ostream.set_sint32(self.amount_used.get());
        ostream.set_uint32(self.current_date.get());
        ostream.set_uint32(self.start_date.get());
        ostream.set_uint32(self.expiration_date.get());
        self.holder.write(ostream);
        ostream.set_uint32(self.suspension_date.get());
        !ostream.get_error()
    }

    /// Reads the deal in the same order as it is written. The version is not checked, except that the suspension day is only read for version 5 or later. The type and dates are read into temporaries, so a failed read leaves 0 for the type and the previous date for the dates. The other fields are read directly.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut version = 0u16;
        istream.get_uint16(&mut version);
        let mut t = 0u32;
        istream.get_uint32(&mut t);
        self.type_.set(t.cast_signed());
        let rd = |c: &Cell<i32>| {
            let mut v = c.get();
            istream.get_sint32(&mut v);
            c.set(v);
        };
        let (mut ox, mut oz) = self.other_cell.get();
        istream.get_sint32(&mut ox);
        istream.get_sint32(&mut oz);
        self.other_cell.set((ox, oz));
        rd(&self.amount);
        rd(&self.amount_used);
        let mut cost = self.cost.get();
        istream.get_sint64(&mut cost);
        self.cost.set(cost);
        rd(&self.flags);
        let (mut cx, mut cz) = self.city_cell.get();
        istream.get_sint32(&mut cx);
        istream.get_sint32(&mut cz);
        self.city_cell.set((cx, cz));
        rd(&self.inc_amount);
        rd(&self.last_amount);
        rd(&self.amount_used);
        let mut day = 0u32;
        istream.get_uint32(&mut day);
        self.current_date.set(day);
        istream.get_uint32(&mut day);
        self.start_date.set(day);
        istream.get_uint32(&mut day);
        self.expiration_date.set(day);
        self.holder.read(istream);
        if version >= 5 {
            istream.get_uint32(&mut day);
            self.suspension_date.set(day);
        }
        !istream.get_error()
    }

    framework::gzclsid! {
        /// Returns the class identifier for neighbor deals.
        return CLSID_NEIGHBOR_DEAL
    }
}

// ---------------------------------------------------------------------------------------------
// NeighborsSimulator
// ---------------------------------------------------------------------------------------------

/// Plain-data core of [`NeighborsSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct NeighborsState {
    pub enabled: u8,
    /// Set by Init and Shutdown.
    pub initialized: bool,
    /// A list of iterators into `deals` (here: indices into `deals`, pushed in increasing
    /// order and erased from the back, so they stay valid).
    pub deal_iters: Vec<usize>,
    /// The response curve for deals.
    pub curve: ResponseCurve,
    /// Whether local deals are dirty.
    pub local_deals_dirty: u8,
    /// Whether import/export is dirty.
    pub import_export_dirty: u8,
    /// UI disable flag.
    pub ui_disable_flag: u8,
    pub in_simulate_deals: u8,
}

impl NeighborsState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            enabled: 0,
            initialized: false,
            deal_iters: Vec::new(),
            curve: ResponseCurve::new(),
            local_deals_dirty: 1,
            import_export_dirty: 0,
            ui_disable_flag: 0,
            in_simulate_deals: 0,
        }
    }
}

/// Implements the neighbors simulator interface, the message target interface,
/// and serialization.
pub struct NeighborsSimulator {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The reference count.
    ref_count: framework::refcount::RefCount,
    /// The city, taken by Init.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The message server, taken by Init.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// A list of ref-counted neighbor connections.
    pub connections: RefCell<Vec<Rc<dyn NeighborConnectionInterface>>>,
    /// A list of ref-counted neighbor deals.
    pub deals: RefCell<Vec<Rc<dyn NeighborDealInterface>>>,
    /// The exemplar used for tuning.
    pub tuning_exemplar: RefCell<Option<Rc<dyn ResExemplarInterface>>>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<NeighborsState>,
}

/// Generates the by-value getter and setter of every plain `Copy` field of the state, so no borrow guard
/// ever escapes a call.
macro_rules! state_accessors {
    ($($get:ident, $set:ident: $ty:ty;)*) => {
        $(
            pub fn $get(&self) -> $ty {
                self.st.borrow().$get
            }
            pub fn $set(&self, v: $ty) {
                self.st.borrow_mut().$get = v;
            }
        )*
    };
}

impl NeighborsSimulator {
    state_accessors! {
        enabled, set_enabled: u8;
        initialized, set_initialized: bool;
        local_deals_dirty, set_local_deals_dirty: u8;
        import_export_dirty, set_import_export_dirty: u8;
        in_simulate_deals, set_in_simulate_deals: u8;
    }
}

impl NeighborsSimulator {
    /// Creates an empty simulator: the count, city and ms2 fields are zeroed, three lists are empty, the exemplar reference is cleared, the response curve is set up, and a trailing status field is set to 1.
    /// Frees the response curve's storage, releases the exemplar, and clears the three lists.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(NeighborsState::new()),
            ref_count: framework::refcount::RefCount::new(0),
            city: RefCell::new(None),
            ms2: RefCell::new(None),
            connections: RefCell::new(Vec::new()),
            deals: RefCell::new(Vec::new()),
            tuning_exemplar: RefCell::new(None),
        })
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// A null city means the regional city. Returns true when exactly one of x, z lies on a city edge (-1 or 64 * size).
    pub fn is_valid_connection_cell(x: i32, z: i32, city: Option<&Rc<dyn RegionalCityInterface>>) -> bool {
        let city = match city {
            Some(c) => c.clone(),
            None => ctx().sc4().get_regional_city().expect("GetRegionalCity (the original does not check)"),
        };
        let (mut sx, mut sz) = (0, 0);
        city.get_city_size(&mut sx, &mut sz);
        let z_edge = z == -1 || sz << 6 == z;
        if x != -1 && sx << 6 != x {
            return z_edge;
        }
        !z_edge
    }

    /// A null city means the regional city. Computes the region cell across the edge that (x, z) is past: west when x < 0 (rx - 1, rz + z / 64), north when z < 0 (rx + x >> 6, rz - 1), east past the city's x extent, south past its z extent. Inside the city, returns only the city's position.
    /// Returns no value (`()`).
    pub fn convert_connection_cell_to_neighboring_region_cell(
        x: i32,
        z: i32,
        rx: &mut i32,
        rz: &mut i32,
        city: Option<&Rc<dyn RegionalCityInterface>>,
    ) {
        let city = match city {
            Some(c) => c.clone(),
            None => ctx().sc4().get_regional_city().expect("GetRegionalCity (the original does not check)"),
        };
        let (mut sx, mut sz) = (0, 0);
        city.get_city_size(&mut sx, &mut sz);
        let dz;
        if x < 0 {
            city.get_position(rx, rz);
            dz = z / 64;
            *rx = rx.wrapping_sub(1);
        } else if z < 0 {
            city.get_position(rx, rz);
            *rx = rx.wrapping_add((x.cast_unsigned() >> 6).cast_signed());
            dz = -1;
        } else if sx << 6 > x {
            let edge_z = sz << 6;
            city.get_position(rx, rz);
            if edge_z > z {
                return;
            }
            *rx = rx.wrapping_add((x.cast_unsigned() >> 6).cast_signed());
            dz = sz;
        } else {
            city.get_position(rx, rz);
            dz = (z.cast_unsigned() >> 6).cast_signed();
            *rx = rx.wrapping_add(sx);
        }
        *rz = rz.wrapping_add(dz);
    }

    /// The side of a connection cell (`x < 0` 3, `z < 0` 0, east 1, south 2, inside -1 as u32),
    /// shared by the two conversions below.
    fn edge_side(x: i32, z: i32, w: i32, h: i32) -> u32 {
        if x < 0 {
            3
        } else if z < 0 {
            0
        } else if w > x {
            if h > z { u32::MAX } else { 2 }
        } else {
            1
        }
    }

    /// Clears the outputs. Takes the side from the city's cell counts along X/Z, and the region cell across that edge from the regional city's position and size. Looks up the city there through the region, then the cell within it. Returns false when there is no regional city, region or city.
    #[allow(clippy::too_many_arguments)]
    pub fn convert_connection_cell_to_neighbor_cell(
        x: i32,
        z: i32,
        rx: &mut i32,
        rz: &mut i32,
        out_city: &mut Option<Rc<dyn RegionalCityInterface>>,
        nx: &mut i32,
        nz: &mut i32,
    ) -> bool {
        *out_city = None;
        *nz = 0;
        *nx = 0;
        let city = ctx().city();
        let w = city.cell_count_x();
        let h = city.cell_count_z();
        let side = Self::edge_side(x, z, w, h);
        let app = ctx().sc4();
        let Some(rc) = app.get_regional_city() else { return false };
        rc.get_position(rx, rz);
        let (mut sx, mut sz) = (0, 0);
        rc.get_city_size(&mut sx, &mut sz);
        if side <= 3 {
            let mut dz = z / 64;
            match side {
                0 => {
                    *rx = rx.wrapping_add(x / 64);
                    dz = -1;
                }
                1 => *rx = rx.wrapping_add(sx),
                2 => {
                    *rx = rx.wrapping_add(x / 64);
                    dz = sz;
                }
                _ => *rx = rx.wrapping_sub(1),
            }
            *rz = rz.wrapping_add(dz);
        }
        let Some(region) = app.get_region() else { return false };
        let Some(other) = region.get_city(*rx, *rz) else { return false };
        *out_city = Some(other.clone());
        let (mut ox, mut oz) = (0, 0);
        other.get_position(&mut ox, &mut oz);
        let (mut osx, mut osz) = (0, 0);
        other.get_city_size(&mut osx, &mut osz);
        if side <= 3 {
            let mx = x % 64;
            let dx = rx.wrapping_sub(ox);
            let dzz = rz.wrapping_sub(oz);
            let v = match side {
                0 => {
                    *nx = (dx << 6).wrapping_add(mx);
                    osz << 6
                }
                1 => {
                    *nx = -1;
                    (dzz << 6).wrapping_add(z % 64)
                }
                2 => {
                    *nx = (dx << 6).wrapping_add(mx);
                    -1
                }
                _ => {
                    *nx = osx << 6;
                    (dzz << 6).wrapping_add(z % 64)
                }
            };
            *nz = v;
        }
        true
    }

    /// The inverse of the above. Takes the side from the neighbour's city size and the region cell across its edge from its position. That neighbour must be this simulator's regional city (pointer comparison); the cell is then within that city.
    pub fn convert_neighbor_cell_to_connection_cell(
        city: &dyn RegionalCityInterface,
        x: i32,
        z: i32,
        cx: &mut i32,
        cz: &mut i32,
    ) -> bool {
        let app = ctx().sc4();
        let current = app.get_regional_city();
        *cz = 0;
        *cx = 0;
        let (mut sx, mut sz) = (0, 0);
        city.get_city_size(&mut sx, &mut sz);
        let side = Self::edge_side(x, z, sx << 6, sz << 6);
        let (mut px, mut pz) = (0, 0);
        city.get_position(&mut px, &mut pz);
        if side <= 3 {
            match side {
                0 => {
                    px = px.wrapping_add(x / 64);
                    pz = pz.wrapping_sub(1);
                }
                1 => {
                    px = px.wrapping_add(sx);
                    pz = pz.wrapping_add(z / 64);
                }
                2 => {
                    px = px.wrapping_add(x / 64);
                    pz = pz.wrapping_add(sz);
                }
                _ => {
                    px = px.wrapping_sub(1);
                    pz = pz.wrapping_add(z / 64);
                }
            }
        }
        let Some(region) = app.get_region() else { return false };
        let Some(found) = region.get_city(px, pz) else { return false };
        let Some(current) = current.filter(|c| same(c, &found)) else { return false };
        let (mut cpx, mut cpz) = (0, 0);
        current.get_position(&mut cpx, &mut cpz);
        let (mut csx, mut csz) = (0, 0);
        current.get_city_size(&mut csx, &mut csz);
        if side <= 3 {
            let mx = x % 64;
            let mz = z % 64;
            let dx = px.wrapping_sub(cpx);
            let dz = pz.wrapping_sub(cpz);
            let v = match side {
                0 => {
                    *cx = (dx << 6).wrapping_add(mx);
                    csz << 6
                }
                1 => {
                    *cx = -1;
                    (dz << 6).wrapping_add(mz)
                }
                2 => {
                    *cx = (dx << 6).wrapping_add(mx);
                    -1
                }
                _ => {
                    *cx = csx << 6;
                    (dz << 6).wrapping_add(mz)
                }
            };
            *cz = v;
        }
        true
    }

    /// For each connection whose cell, clamped to the city, lies inside the rect, moves its marker props. Each marker's position is the cell centre, and its y is the terrain height plus 15.5 for connection types 3, 7 and 11 (tested with `0x888 >> type`). Props at that cell with the marker bool property are repositioned and moved as occupants. Then the occupant list is released.
    pub fn do_terrain_changed(&self, rect: &GridRect<i32>) {
        let city = self.city.borrow().clone().expect("+0x20 spCity (the original does not check)");
        let w = city.cell_count_x();
        let h = city.cell_count_z();
        let conns = self.connections.borrow().clone();
        for c in &conns {
            let (mut x, mut z) = (0, 0);
            c.get_connection_cell(&mut x, &mut z);
            if x < 0 {
                x = 0;
            } else if x >= w {
                x = w - 1;
            }
            if z < 0 {
                z = 0;
            } else if z >= h {
                z = h - 1;
            }
            if !(rect.x1 <= x && rect.y1 <= z && rect.x2 >= x && rect.y2 >= z) {
                continue;
            }
            let mut pos = [0f32; 3];
            let (mut px, mut pz) = (0f32, 0f32);
            city.cell_center_to_position(x, z, &mut px, &mut pz);
            pos[0] = px;
            pos[2] = pz;
            pos[1] = ctx().terrain().get_max_surface_level(x.cast_unsigned(), z.cast_unsigned());
            let ty = c.get_type().cast_unsigned();
            if ty <= 11 && (0x888u32 >> ty) & 1 != 0 {
                pos[1] += 15.5f32;
            }
            let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            let r = GridRect { x1: x, y1: z, x2: x, y2: z };
            ctx().prop_manager().get_city_props(&mut list, &r);
            let om = ctx().occupant_manager();
            for occ in &list {
                let mut b = false;
                let holder = occ.as_property_holder().expect("AsPropertyHolder (the original does not check)");
                prop_bool(&*holder, PROP_CONNECTION_MARKER, &mut b);
                if b {
                    occ.set_position(&pos);
                    om.move_occupant(Some(occ), true);
                }
            }
            om.release_occupant_list(&mut list);
            list.clear();
        }
    }

    /// Does nothing while the simulator is off. If already running (re-entered), posts message 0xea418d8f with data 8. Otherwise marks itself busy, updates the city's commodity stats, runs the deal pass unless the UI has disabled deals (then updates the stats again), updates deals in regional cities, and clears busy.
    pub fn simulate_deals(&self) {
        if self.enabled() == 0 {
            return;
        }
        if self.in_simulate_deals() != 0 {
            post_message2(MSG_NEIGHBOR_DEAL_STATUS, 8);
            return;
        }
        self.set_in_simulate_deals(1);
        self.update_commodity_stats(ctx().try_city().as_ref());
        if self.st.borrow().ui_disable_flag == 0 {
            self.simulate_deal_list();
            self.update_commodity_stats(ctx().try_city().as_ref());
        }
        self.update_deals_in_regional_cities(self.local_deals_dirty() != 0, self.import_export_dirty() != 0);
        self.set_in_simulate_deals(0);
    }

    /// Clears the ended-deal queue. Months is tuning value 0xea46934f * 12.0; free landfill space is capacity minus usage; exports, production and imports of commodity 3 come from the regional city. With deals enabled, available = (1 - 1 / (months + 0.000107)) * free + (produced + imported). Each deal is then processed from the front; ended deals are queued and removed from the back of that queue. The dirty flag is set when the queue is non-empty.
    pub fn simulate_deal_list(&self) {
        self.st.borrow_mut().deal_iters.clear();
        let tuning = self.get_tuning_exemplar().expect("GetTuningExemplar (the original does not check)");
        let holder = tuning.as_isc_property_holder().expect("AsISCPropertyHolder");
        let mut months = 0f32;
        prop_f32(&*holder, PROP_DEAL_MONTHS, &mut months);
        months *= 12.0f32;
        let (mut used, mut cap) = (0u32, 0u32);
        ctx().landfill_developer().get_landfill_usage(&mut used, &mut cap);
        // An overfull landfill has no free space.
        let free = cap.saturating_sub(used);
        let rc = ctx().sc4().get_regional_city().expect("GetRegionalCity (the original does not check)");
        let mut exported = rc.get_exported(3);
        let produced = rc.get_produced(3);
        let imported = rc.get_imported(3);
        if !self.deals.borrow().is_empty() {
            let base = produced + imported;
            let k = months + 0.000107f32;
            let avail = f64::from((1.0f32 - 1.0f32 / k) * free.to_f32_lossy()) + base;
            let mut i = 0;
            while i < self.deals.borrow().len() {
                let deal = self.deals.borrow()[i].clone();
                // Deals flagged as not reported are skipped.
                if deal.check_flags_or(DEAL_FLAG_NO_REPORT) {
                    i += 1;
                    continue;
                }
                deal.update_state();
                let ty = deal.get_type();
                if exported > avail && ty.cast_unsigned() == DEAL_TYPE_GARBAGE_EXPORT {
                    let amount = f64::from(deal.get_amount());
                    exported -= amount;
                    deal.set_flags(0x20, true);
                }
                self.simulate_one_deal(i, &deal, &*holder, &rc);
                i += 1;
            }
        }
        let n = self.st.borrow().deal_iters.len();
        if n != 0 {
            self.set_local_deals_dirty(self.local_deals_dirty() | 1);
        }
        loop {
            let Some(idx) = self.st.borrow_mut().deal_iters.pop() else { break };
            let d = self.deals.borrow_mut().remove(idx);
            drop(d);
        }
    }

    /// One deal, after updating its state and checking for garbage exports.
    fn simulate_one_deal(
        &self,
        i: usize,
        deal: &Rc<dyn NeighborDealInterface>,
        holder: &dyn PropertyHolderInterface,
        rc: &Rc<dyn RegionalCityInterface>,
    ) {
        let sim = || ctx().simulator();
        let end = |status: i32| {
            self.st.borrow_mut().deal_iters.push(i);
            report_deal_status_iface(status, Some(deal));
            deal.set_amount(0);
        };
        if deal.check_flags_or(0x3c) {
            if deal.check_flags_or(DEAL_FLAG_CANCELLED) {
                end(2);
            } else if deal.check_flags_or(0x200) {
                if deal.check_flags_or(8) {
                    end(3);
                } else if deal.check_flags_or(0x10) {
                    end(4);
                } else if deal.check_flags_or(0x20) {
                    end(5);
                }
            } else {
                deal.set_flags(0x100, true);
                deal.set_flags(0x38, false);
                let now = sim().get_sim_date().expect("GetSimDate");
                deal.set_suspension_date(&*now);
            }
        } else if deal.check_flags_or(DEAL_FLAG_PROPOSED) {
            if deal.activate() {
                let now = sim().get_sim_date().expect("GetSimDate");
                deal.set_current_date(&*now);
                report_deal_status_iface(1, Some(deal));
                self.set_import_export_dirty(1);
            }
        } else if deal.check_flags_or(DEAL_FLAG_ACTIVE) {
            let exp = SharedDate::new(0);
            let now = SharedDate::new(sim().get_sim_date().expect("GetSimDate").day_number());
            deal.set_current_date(&now);
            deal.get_expiration_date(&exp);
            if deal.check_flags_or(0x100) {
                let mut grace = 0f32;
                prop_f32(holder, PROP_DEAL_GRACE_DAYS, &mut grace);
                let d = SharedDate::new(0);
                deal.get_suspension_date(&d);
                d.set_4(d.day_number().wrapping_add(cvttss2si(grace).cast_unsigned()));
                if now.day_number() >= d.day_number() {
                    deal.set_flags(0x100, false);
                    deal.set_flags(0x200, true);
                }
            } else if deal.check_flags_or(0x200) {
                let mut extra = 0f32;
                prop_f32(holder, PROP_DEAL_SUSPENSION_DAYS, &mut extra);
                let mut grace = 0f32;
                prop_f32(holder, PROP_DEAL_GRACE_DAYS, &mut grace);
                let d = SharedDate::new(0);
                deal.get_suspension_date(&d);
                d.set_4(d.day_number().wrapping_add(cvttss2si(grace + extra).cast_unsigned()));
                if now.day_number() >= d.day_number() {
                    deal.set_flags(0x200, false);
                }
            } else if deal.check_flags_and(0x40) {
                deal.set_flags(0x40, false);
                let k = (deal.get_type().cast_unsigned()).wrapping_sub(0x4773_ffe1);
                let payer = if k <= 4 && (0x15u32 >> k) & 1 != 0 {
                    deal.get_city_on_other_side_of_connection()
                        .expect("GetCityOnOtherSideOfConnection (the original does not check)")
                } else {
                    rc.clone()
                };
                deal.update_cost();
                let cost = deal.get_cost();
                let budget = payer.get_budget();
                if budget >= cost.to_f64_lossy() {
                    let start = SharedDate::new(0);
                    let exp2 = SharedDate::new(0);
                    let today = SharedDate::new(sim().get_sim_date().expect("GetSimDate").day_number());
                    deal.set_current_date(&today);
                    deal.get_start_date(&start);
                    deal.get_expiration_date(&exp2);
                    let e = exp2.day_number();
                    let s = start.day_number();
                    deal.set_start_date(&today);
                    let t = today.day_number();
                    deal.set_expiration_date(&SharedDate::new(e.wrapping_sub(s).wrapping_add(t)));
                    report_deal_status_iface(7, Some(deal));
                } else {
                    deal.set_flags(0x10, true);
                }
            } else if now.day_number() >= exp.day_number() {
                deal.set_flags(0x40, true);
                report_deal_status_iface(6, Some(deal));
            }
        } else {
            deal.cancel();
        }
    }

    /// Clears the symmetric connection on the city across. Removes the inner cell's marker props (bool property 0xcaa46595), releases the occupant list, and posts message 0xea0d163e with type, x and z. With erase, removes the connection from the list.
    pub fn delete_connection_obj(&self, conn: &Rc<dyn NeighborConnectionInterface>, erase: bool) {
        if let Some(other) = conn.get_city_on_other_side_of_connection() {
            other.change_symmetric_connection(Some(conn), false);
        }
        let pm = ctx().prop_manager();
        let (mut x, mut z) = (0, 0);
        conn.get_connection_cell(&mut x, &mut z);
        let (mut ix, mut iz) = (x, z);
        if ix < 0 {
            ix += 1;
        } else if iz < 0 {
            iz += 1;
        } else {
            let w = self.city.borrow().clone().expect("+0x20 spCity").cell_count_x();
            if ix < w {
                iz -= 1;
            } else {
                ix -= 1;
            }
        }
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        pm.get_city_props(&mut list, &GridRect { x1: ix, y1: iz, x2: ix, y2: iz });
        for occ in &list {
            let mut b = false;
            let holder = occ.as_property_holder().expect("AsPropertyHolder (the original does not check)");
            prop_bool(&*holder, PROP_CONNECTION_MARKER, &mut b);
            if b {
                pm.remove_prop_a(Some(occ));
            }
        }
        ctx().occupant_manager().release_occupant_list(&mut list);
        let msg = StandardMessage::new();
        let m: &dyn Msg2 = &*msg;
        m.set_type(MSG_CONNECTION_DELETED);
        m.set_data(1, u64::from(conn.get_type().cast_unsigned()));
        m.set_data(2, u64::from(x.cast_unsigned()));
        m.set_data(3, u64::from(z.cast_unsigned()));
        let msg: MessageRef = msg;
        sl_ms2().expect("SL::spMS2 (the original does not check)").message_post(&msg, false);
        if erase {
            let removed: Vec<_> = {
                let mut v = self.connections.borrow_mut();
                let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut *v).into_iter().partition(|c| same(c, conn));
                *v = keep;
                gone
            };
            drop(removed);
        }
        list.clear();
    }
}

/// Reads a uint32 vector property from the holder into `out`, resized to the property's count. Returns false, leaving `out` untouched, if any lookup step fails.
fn prop_u32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value_mut();
    let values = var.uint32_values();
    // The count is clamped to the stored values so a hostile count cannot force a huge allocation.
    let n = (var.get_count() as usize).min(values.len());
    out.resize(n, 0);
    out[..n].copy_from_slice(&values[..n]);
    true
}

/// The uint32 vector that the traffic volume update reads from the connection on the other side, for trip types 0..=2. `traffic_simulator.rs` uses the same constant.
pub const PROP_NEIGHBOR_TRIPS_LAST: u32 = 0xaa9e_a81d;

use av_iface::get_property_value as prop_f32;

/// Reads a bool property from the holder into `out`.
fn prop_bool(h: &dyn PropertyHolderInterface, id: u32, out: &mut bool) -> bool {
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_bool(out) != 0,
        None => false,
    }
}

use framework::x86::cvttss2si;

/// Posts a message of the given type with data1 set and the other fields zero, through the message service.
fn post_message2(msg_type: u32, d1: u32) {
    let ms2 = sl_ms2();
    let svc = ::av_lib::utility::UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
    ::av_lib::utility::broadcast_message2(msg_type, d1, 0, 0, 0, None, &svc);
}

/// The occupant (`OccupantInterface`) read from the occupant messages (see `AdvisorBase`).
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

/// Builds a standard message of type 0xea418d8f with the status as data1 and the deal as its interface object, then posts it to the message service with the flag false.
pub fn report_deal_status_iface(status: i32, deal: Option<&Rc<dyn NeighborDealInterface>>) {
    let deal: Option<Rc<dyn NeighborDealInterface>> = deal.cloned();
    sl_ms2()
        .expect("SL::spMS2 (the original does not check)")
        .post(&msg::UtilityStatus { status: status.cast_unsigned(), deal }, false);
}

/// `SL::spSC4` as the `AppUtil` of `GetPopupModalDialogsEnabled` and of AutoGamePause's clock
/// (the SysServPtr<ApplicationInterface> of `GamePause` is the same object).
struct DialogApp(Rc<dyn ApplicationInterface>);
impl ::av_lib::utility::AppUtil for DialogApp {
    fn get_popup_dialogs_enabled(&self) -> bool {
        ::av_lib::utility::AppUtil::get_popup_dialogs_enabled(&*self.0)
    }
    fn hidden_pause_clock(&self, pause: bool) {
        ::av_lib::utility::AppUtil::hidden_pause_clock(&*self.0, pause);
    }
}

/// `SL::spSimulator` as the `SimulatorPause` of AutoGamePause (the SysServPtr<SimulatorInterface>
/// of `GamePause` is the same object).
struct DialogSim(Rc<dyn SimulatorInterface>);
impl ::av_lib::utility::SimulatorPause for DialogSim {
    fn hidden_pause(&self) {
        ::av_lib::utility::SimulatorPause::hidden_pause(&*self.0);
    }
    fn hidden_resume(&self) {
        ::av_lib::utility::SimulatorPause::hidden_resume(&*self.0);
    }
}

/// Shows a confirmation dialog with default button labels, using the window manager and the UI script service. Returns whether it was confirmed.
fn generic_confirmation_dialog(title: &EngineString, text: &EngineString) -> bool {
    let app = ctx().try_sc4().map(DialogApp);
    let sim = ctx().try_simulator().map(DialogSim);
    // Fetches the UI script service from the system service registry, as window creation does.
    let ui_script = ::av_lib::utility::ui_script_service();
    let wm = av_win::services::wm().expect("RZ::WM()");
    let util = ::av_lib::utility::UtilityServices {
        ui_script: ui_script.as_deref(),
        sim: sim.as_ref().map(|s| s as &dyn ::av_lib::utility::SimulatorPause),
        app: app.as_ref().map(|a| a as &dyn ::av_lib::utility::AppUtil),
        ..Default::default()
    };
    let svc = ::av_advisors::n_ui::DialogServices { util, wm: &wm };
    ::av_advisors::n_ui::generic_confirmation_dialog(&svc, title, text, None, None)
}

impl NeighborsSimulator {
    /// Does nothing when both flags are false. Otherwise, for each adjacent city from the back, sets local deals (a copy of the list) if `deals` is true, and updates import/export if `import_export` is true. Then does the same for the regional city, without a null check. Finally clears both dirty flags.
    pub fn update_deals_in_regional_cities(&self, deals: bool, import_export: bool) {
        if !deals && !import_export {
            return;
        }
        let mut cities: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
        self.get_adjacent_cities(&mut cities, false);
        let current = ctx().try_sc4().and_then(|a| a.get_regional_city());
        while let Some(c) = cities.pop() {
            if deals {
                let mut list = self.deals.borrow().clone();
                c.set_local_deals(&mut list);
            }
            if import_export {
                c.update_import_export();
            }
        }
        let current = current.expect("spSC4->GetRegionalCity (the original does not check)");
        if deals {
            let mut list = self.deals.borrow().clone();
            current.set_local_deals(&mut list);
        }
        if import_export {
            current.update_import_export();
        }
        if deals {
            self.set_local_deals_dirty(0);
        }
        if import_export {
            self.set_import_export_dirty(0);
        }
    }

    /// Shifts a cloned deal's dates by the difference, in days, between the simulation date and the deal's current date. The current, start, expiration and suspension dates each move by that offset.
    fn shift_deal_dates(deal: &dyn NeighborDealInterface) {
        let sim = ctx().simulator();
        let now = sim.get_sim_date().expect("GetSimDate").day_number();
        let start = SharedDate::new(0);
        let current = SharedDate::new(0);
        let exp = SharedDate::new(0);
        let susp = SharedDate::new(0);
        deal.get_current_date(&current);
        deal.get_start_date(&start);
        deal.get_expiration_date(&exp);
        deal.get_suspension_date(&susp);
        let diff = now.wrapping_sub(current.day_number());
        deal.set_current_date(&SharedDate::new(current.day_number().wrapping_add(diff)));
        deal.set_start_date(&SharedDate::new(start.day_number().wrapping_add(diff)));
        deal.set_expiration_date(&SharedDate::new(exp.day_number().wrapping_add(diff)));
        deal.set_suspension_date(&SharedDate::new(susp.day_number().wrapping_add(diff)));
    }
}

impl Object for NeighborsSimulator {
    // Interface query checks the supported interface ids in sequence. AddRef increments the reference count. Release decrements it and returns the new count while it is at least 2. Otherwise it shuts down, frees the object and returns 0.
    framework::interfaces! { NeighborsSimulator [ref_count => NeighborsSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn NeighborsSimulatorInterface,
    } }
}

impl NeighborsSimulatorInterface for NeighborsSimulator {
    /// Runs once. Loads the tuning exemplar and its response-curve property, registers agents 6, 4 and 10 with the simulator, and registers seven notifications with the message service (kept). Stores the current city. Repairs every connection against the regional city. For each adjacent city from the back, fetches the city at its position and reloads it in the region.
    /// Then updates local deals of the current city and clears its local deal list. For each other adjacent city, updates its local deals and clones each of its deals from the back (without the usual flags). A clone with a city on the other side gets flag 128 cleared via `SetFlags(128, 0)`, is appended to the local deal list, and has its dates shifted to the simulation date. Finally runs the deal update with both flags true, and returns true.
    fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        self.set_initialized(true);
        if self.tuning_exemplar.borrow().is_none() {
            let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (the original does not check)");
            let ex =
                rm.get_resource(&TUNING_KEY, IID_ISC_RES_EXEMPLAR).and_then(|b| b.role::<dyn ResExemplarInterface>());
            *self.tuning_exemplar.borrow_mut() = ex.clone();
            if let Some(ex) = ex {
                let holder = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
                if let Some(prop) = holder.get_property(PROP_DEAL_RESPONSE_CURVE) {
                    set_response_curve_data(&mut self.st.borrow_mut().curve, &prop);
                }
            }
        }
        STATIC_INITIALIZED.with(|c| {
            if !c.get() {
                c.set(true);
            }
        });
        if let Some(sim) = ctx().try_simulator() {
            let name = EngineString::from_str("cSC4NeighborsSimulator");
            let t = self.as_target();
            sim.add_agent(t.as_ref(), 6, &name, 2);
            sim.add_agent(t.as_ref(), 4, &name, 2);
            sim.add_agent(t.as_ref(), 10, &name, 2);
        }
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2().expect("SL::spMS2 (the original does not check)");
            *self.ms2.borrow_mut() = Some(ms2.clone());
            let t = self.as_target().expect("cSC4NeighborsSimulator outside its Rc");
            NOTIFICATIONS.add(&*ms2, &t);
        }
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = ctx().try_city();
        }
        let app = ctx().sc4();
        let rc = app.get_regional_city();
        let conns = self.connections.borrow().clone();
        for c in &conns {
            c.repair(rc.as_ref());
        }
        let mut adjacent: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
        self.get_adjacent_cities(&mut adjacent, false);
        while let Some(c) = adjacent.pop() {
            let (mut x, mut z) = (0, 0);
            c.get_position(&mut x, &mut z);
            let region = app.get_region().expect("spSC4->GetRegion");
            let mut found = region.get_city(x, z);
            if found.is_some() {
                app.get_region().expect("spSC4->GetRegion").reload_city(&mut found);
            }
        }
        self.get_adjacent_cities(&mut adjacent, false);
        let current = app.get_regional_city().expect("spSC4->GetRegionalCity");
        current.update_local_deals();
        let old = std::mem::take(&mut *self.deals.borrow_mut());
        drop(old);
        while let Some(c) = adjacent.pop() {
            if same(&c, &current) {
                continue;
            }
            let mut local: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
            c.update_local_deals();
            c.get_local_deals(&mut local);
            while let Some(d) = local.pop() {
                let Some(cl) = NeighborDealInterface::clone(&*d, false) else { continue };
                if cl.get_city_on_other_side_of_connection().is_some() {
                    cl.set_flags(DEAL_FLAG_NO_REPORT, false);
                    self.deals.borrow_mut().push(cl.clone());
                    Self::shift_deal_dates(&*cl);
                }
            }
        }
        self.update_deals_in_regional_cities(true, true);
        true
    }

    /// Only acts once initialized. Drops the city and message service references, removes the seven notifications, removes this simulator as an agent from the city's simulator, clears connections and deals, and releases the tuning exemplar. Returns true.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.set_initialized(false);
        let city = self.city.borrow_mut().take();
        drop(city);
        let ms2 = self.ms2.borrow_mut().take();
        if let Some(ms2) = ms2 {
            let t = self.as_target().expect("cSC4NeighborsSimulator outside its Rc");
            NOTIFICATIONS.remove(&*ms2, &t);
        }
        let sim = ctx().city().get_simulator();
        if let Some(sim) = sim {
            sim.remove_agent_by_target(self.as_target().as_ref());
        }
        let conns = std::mem::take(&mut *self.connections.borrow_mut());
        drop(conns);
        let deals = std::mem::take(&mut *self.deals.borrow_mut());
        drop(deals);
        let ex = self.tuning_exemplar.borrow_mut().take();
        drop(ex);
        true
    }

    /// If no connection exists at the cell, asks the player to confirm. The dialog text is formatted with the name of the city on the other side when that city is established, otherwise a default name. Returns true only when confirmed.
    fn request_create_connection(
        &self,
        connection_type: NeighborsSimulator_ConnectionType,
        x: i32,
        z: i32,
        confirm_dialog: bool,
    ) -> bool {
        if self.has_connection(connection_type, x, z) {
            return false;
        }
        let _ = confirm_dialog;
        let title = ::av_lib::sl_string::SLString::from_ids(0x6a23_1eaa, 0xaa8e_151b, true);
        let fmt = ::av_lib::sl_string::SLString::from_ids(0x6a23_1eaa, 0x0a8e_152d, true);
        let mut name = ::av_lib::sl_string::SLString::from_ids(0x6a23_1eaa, 0x0a8e_15f9, true);
        if let Some(c) = self.find_city_on_other_side_of_connection(x, z)
            && c.get_established()
        {
            c.get_city_name(&mut name.string);
        }
        // Replaces the single %s in the format with the name.
        let text = EngineString::from_str(&fmt.string.to_char().replacen("%s", name.string.to_char(), 1));
        generic_confirmation_dialog(&title.string, &text)
    }

    /// If a connection already exists at the cell, returns true. Otherwise creates a new connection with the type, cell and region cell, appends it to the list, and sets the symmetric connection on the city across. Unless the type is 9, adds the marker prop 0x29f10000 on the inner cell (orientation from the side and the bool). Its y is the altitude plus 15.5 for types 3, 7 and 11. Types 5 and 6 also get extra city props (0xcaa45670, plus 0xcaa45672 or 0xcaa45671). Posts message 0x8a0d15da with type, x and z. Returns false.
    fn create_connection(
        &self,
        connection_type: NeighborsSimulator_ConnectionType,
        cell_x: i32,
        cell_z: i32,
        inner_side: bool,
    ) -> bool {
        if self.has_connection(connection_type, cell_x, cell_z) {
            return true;
        }
        let ty = connection_type.0;
        let conn = NeighborConnection::new();
        let dynconn: Rc<dyn NeighborConnectionInterface> = conn.clone();
        self.connections.borrow_mut().push(dynconn.clone());
        let (mut rx, mut rz) = (0, 0);
        Self::convert_connection_cell_to_neighboring_region_cell(cell_x, cell_z, &mut rx, &mut rz, None);
        conn.type_.set(ty.cast_signed());
        conn.cell.set((cell_x, cell_z));
        conn.region_cell.set((rx, rz));
        if let Some(other) = dynconn.get_city_on_other_side_of_connection() {
            other.change_symmetric_connection(Some(&dynconn), true);
        }
        if ty != 9 {
            let pm = ctx().prop_manager();
            let city = self.city.borrow().clone().expect("+0x20 spCity (the original does not check)");
            let b = i32::from(inner_side);
            let (orient, cx, cz) = if cell_x < 0 {
                (if b == 0 { 3 } else { 1 }, cell_x + 1, cell_z)
            } else if cell_z < 0 {
                (b << 1, cell_x, cell_z + 1)
            } else if city.cell_count_x() > cell_x {
                (if b == 0 { 2 } else { 0 }, cell_x, cell_z - 1)
            } else {
                ((b << 1) + 1, cell_x - 1, cell_z)
            };
            let (mut px, mut pz) = (0f32, 0f32);
            city.cell_center_to_position(cx, cz, &mut px, &mut pz);
            let mut y = ctx().terrain().get_altitude(px, pz);
            if ty <= 11 && (0x888u32 >> ty) & 1 != 0 {
                y += 15.5f32;
            }
            let pos = [px, y, pz];
            let mut prop: Option<Rc<dyn PropOccupantInterface>> = None;
            if pm.create_prop(CONNECTION_PROP_ID, &mut prop) {
                let prop = prop.expect("CreateProp true with no prop (the original crashes)");
                prop.as_occupant().expect("AsOccupant").set_position(&pos);
                prop.set_orientation(orient);
                let h = prop.as_occupant().expect("AsOccupant").as_property_holder().expect("AsPropertyHolder");
                h.add_property_u32(PROP_CONNECTION_MARKER, 1, false);
                if ty == 5 {
                    h.add_property_u32(0xcaa4_5670, 1, false);
                    h.add_property_u32(0xcaa4_5672, 1, false);
                } else if ty == 6 {
                    h.add_property_u32(0xcaa4_5670, 1, false);
                    h.add_property_u32(0xcaa4_5671, 1, false);
                }
                pm.add_city_prop_occupant(prop.as_occupant().as_ref());
            }
        }
        let msg = StandardMessage::new();
        let m: &dyn Msg2 = &*msg;
        m.set_type(MSG_CONNECTION_CREATED);
        m.set_data(1, u64::from(ty));
        m.set_data(2, u64::from(cell_x.cast_unsigned()));
        m.set_data(3, u64::from(cell_z.cast_unsigned()));
        let msg: MessageRef = msg;
        sl_ms2().expect("SL::spMS2 (the original does not check)").message_post(&msg, false);
        false
    }

    /// Finds the connection at the cell and type, then deletes it with erase set.
    fn delete_connection(&self, connection_type: NeighborsSimulator_ConnectionType, cell_x: i32, cell_z: i32) {
        if let Some(c) = self.find_connection(connection_type, cell_x, cell_z) {
            self.delete_connection_obj(&c, true);
        }
    }

    /// For a network occupant (type 0xc772bf98), maps its network to a connection type. Later checks override earlier ones: 4→5, 11→10, 0→2, 6→8, 12→12, 2→3, 7→6, 8→7, 9→11, 1→1. A power pole (0x2890d4de) maps to 4. Otherwise does nothing. If the occupant's cell lies on an edge, deletes the connection just outside it, checking the x side first.
    fn delete_occupant_connection(&self, occupant: Option<&Rc<dyn OccupantInterface>>) {
        let occ = occupant.expect("DeleteOccupantConnection(nullptr) (the original crashes)");
        let t = occ.get_type();
        let ty: i32 = if t == OCCUPANT_TYPE_NETWORK {
            match occ.as_network_occupant() {
                None => 0,
                Some(n) => {
                    let f = |k: u32| n.is_of_type(NetworkManager_eNetworkType(k));
                    let (b4, b11, b0, b6, b12, b2, b7, b8, b9, b1) =
                        (f(4), f(11), f(0), f(6), f(12), f(2), f(7), f(8), f(9), f(1));
                    let mut v = i32::from(b4) * 5;
                    if b11 {
                        v = 10;
                    }
                    if b0 {
                        v = 2;
                    }
                    if b6 {
                        v = 8;
                    }
                    if b12 {
                        v = 12;
                    }
                    if b2 {
                        v = 3;
                    }
                    if b7 {
                        v = 6;
                    }
                    if b8 {
                        v = 7;
                    }
                    if b9 {
                        v = 11;
                    }
                    if b1 {
                        v = 1;
                    }
                    v
                }
            }
        } else if t == OCCUPANT_TYPE_POWER_POLE {
            4
        } else {
            return;
        };
        if ty == 0 {
            return;
        }
        let ct = NeighborsSimulator_ConnectionType(ty.cast_unsigned());
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let city = self.city.borrow().clone().expect("+0x20 spCity (the original does not check)");
        let (mut cx, mut cz) = (0, 0);
        city.position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        if cx == 0 {
            self.delete_connection(ct, -1, cz);
        } else if cx == city.cell_count_x() - 1 {
            self.delete_connection(ct, cx + 1, cz);
        }
        if cz == 0 {
            self.delete_connection(ct, cx, -1);
            return;
        }
        if cz != city.cell_count_z() - 1 {
            return;
        }
        self.delete_connection(ct, cx, cz + 1);
    }

    /// Deletes each connection of the type without erasing it, then removes them from the list. The type is queried again for each connection, in order.
    fn delete_all_connections_of_type(&self, connection_type: NeighborsSimulator_ConnectionType) {
        let conns = self.connections.borrow().clone();
        for c in &conns {
            if c.get_type().cast_unsigned() == connection_type.0 {
                self.delete_connection_obj(c, false);
            }
        }
        let all = std::mem::take(&mut *self.connections.borrow_mut());
        let (gone, keep): (Vec<_>, Vec<_>) =
            all.into_iter().partition(|c| c.get_type().cast_unsigned() == connection_type.0);
        *self.connections.borrow_mut() = keep;
        drop(gone);
    }

    /// Returns true when a connection of the type exists at the cell.
    fn has_connection(&self, connection_type: NeighborsSimulator_ConnectionType, cell_x: i32, cell_z: i32) -> bool {
        self.find_connection(connection_type, cell_x, cell_z).is_some()
    }

    /// Returns the first connection from the front that is at the cell and has the type.
    fn find_connection(
        &self,
        connection_type: NeighborsSimulator_ConnectionType,
        cell_x: i32,
        cell_z: i32,
    ) -> Option<Rc<dyn NeighborConnectionInterface>> {
        let conns = self.connections.borrow().clone();
        for c in conns {
            let (mut x, mut z) = (0, 0);
            c.get_connection_cell(&mut x, &mut z);
            if c.get_type().cast_unsigned() == connection_type.0 && x == cell_x && z == cell_z {
                return Some(c);
            }
        }
        None
    }

    /// Returns the city across the edge from the cell: computes the region cell across, then looks up the city there in the region.
    fn find_city_on_other_side_of_connection(&self, cell_x: i32, cell_z: i32) -> Option<Rc<dyn RegionalCityInterface>> {
        let (mut rx, mut rz) = (0, 0);
        Self::convert_connection_cell_to_neighboring_region_cell(cell_x, cell_z, &mut rx, &mut rz, None);
        let region = ctx().sc4().get_region()?;
        region.get_city(rx, rz)
    }

    /// Finds the matching connection on the neighbouring city, using the converted cell.
    fn find_connection_on_other_side(
        &self,
        connection_type: NeighborsSimulator_ConnectionType,
        cell_x: i32,
        cell_z: i32,
    ) -> Option<Rc<dyn NeighborConnectionInterface>> {
        let (mut rx, mut rz, mut nx, mut nz) = (0, 0, 0, 0);
        let mut city: Option<Rc<dyn RegionalCityInterface>> = None;
        if !Self::convert_connection_cell_to_neighbor_cell(
            cell_x, cell_z, &mut rx, &mut rz, &mut city, &mut nx, &mut nz,
        ) {
            return None;
        }
        city.expect("ConvertConnectionCellToNeighborCell true with no city").find_connection(
            connection_type.0.cast_signed(),
            nx,
            nz,
        )
    }

    /// Takes the type and cell from the connection and finds the matching connection on the other side.
    fn find_connection_on_other_side_by_connection(
        &self,
        neighbor_connection: Option<&Rc<dyn NeighborConnectionInterface>>,
    ) -> Option<Rc<dyn NeighborConnectionInterface>> {
        let c = neighbor_connection.expect("FindConnectionOnOtherSide(nullptr) (the original crashes)");
        let t = c.get_type();
        let (mut x, mut z) = (0, 0);
        c.get_connection_cell(&mut x, &mut z);
        self.find_connection_on_other_side(NeighborsSimulator_ConnectionType(t.cast_unsigned()), x, z)
    }

    /// Returns the first connection of the type that has not been visited this cycle and whose city across is the given city (pointer comparison).
    fn find_unvisited_connection(
        &self,
        connection_type: NeighborsSimulator_ConnectionType,
        regional_city: Option<&Rc<dyn RegionalCityInterface>>,
    ) -> Option<Rc<dyn NeighborConnectionInterface>> {
        let conns = self.connections.borrow().clone();
        conns.into_iter().find(|c| {
            c.get_type().cast_unsigned() == connection_type.0
                && !c.get_visited_this_cycle()
                && same_city(c.get_city_on_other_side_of_connection().as_ref(), regional_city)
        })
    }

    /// Replaces the output with all connections.
    fn get_all_connections(&self, out_connections: &mut Vec<Rc<dyn NeighborConnectionInterface>>) {
        out_connections.clear();
        out_connections.extend(self.connections.borrow().iter().cloned());
    }

    /// Replaces the output with the connections of the type.
    fn get_connections_of_type(
        &self,
        connection_type: NeighborsSimulator_ConnectionType,
        out_neighbor_connections: &mut Vec<Rc<dyn NeighborConnectionInterface>>,
    ) {
        out_neighbor_connections.clear();
        let conns = self.connections.borrow().clone();
        for c in conns {
            if c.get_type().cast_unsigned() == connection_type.0 {
                out_neighbor_connections.push(c);
            }
        }
    }

    /// Replaces the output with the connections of the type whose city across is the given city.
    fn get_connections_of_type_to_city(
        &self,
        connection_type: NeighborsSimulator_ConnectionType,
        regional_city: Option<&Rc<dyn RegionalCityInterface>>,
        out_neighbor_connections: &mut Vec<Rc<dyn NeighborConnectionInterface>>,
    ) {
        out_neighbor_connections.clear();
        let conns = self.connections.borrow().clone();
        for c in conns {
            if c.get_type().cast_unsigned() == connection_type.0
                && same_city(c.get_city_on_other_side_of_connection().as_ref(), regional_city)
            {
                out_neighbor_connections.push(c);
            }
        }
    }

    /// Replaces the output with the connections whose city across is the given city.
    fn get_connections_to_city(
        &self,
        regional_city: Option<&Rc<dyn RegionalCityInterface>>,
        out_neighbor_connections: &mut Vec<Rc<dyn NeighborConnectionInterface>>,
    ) {
        out_neighbor_connections.clear();
        let conns = self.connections.borrow().clone();
        for c in conns {
            if same_city(c.get_city_on_other_side_of_connection().as_ref(), regional_city) {
                out_neighbor_connections.push(c);
            }
        }
    }
    /// Clears the output. Gets the regional city's position and size, then collects the cities found in the region cells along the four edges (top and bottom per column, left and right per row). Keeps all cities if `a1` is true, otherwise only established ones. Appends the collected set to the output in pointer order.
    fn get_adjacent_cities(
        &self,
        out_regional_citys: &mut Vec<Rc<dyn RegionalCityInterface>>,
        include_unestablished: bool,
    ) {
        out_regional_citys.clear();
        let app = ctx().sc4();
        let region = app.get_region().expect("spSC4->GetRegion (the original does not check)");
        let rc = app.get_regional_city().expect("spSC4->GetRegionalCity (the original does not check)");
        let (mut x, mut z, mut w, mut h) = (0, 0, 0, 0);
        rc.get_position(&mut x, &mut z);
        rc.get_city_size(&mut w, &mut h);
        let mut set: std::collections::BTreeMap<usize, Rc<dyn RegionalCityInterface>> =
            std::collections::BTreeMap::new();
        let mut add = |c: Option<Rc<dyn RegionalCityInterface>>| {
            if let Some(c) = c
                && (include_unestablished || c.get_established())
            {
                set.entry(rc_addr(&c)).or_insert(c);
            }
        };
        for i in 0..w {
            let cx = x.wrapping_add(i);
            add(region.get_city(cx, z.wrapping_sub(1)));
            add(region.get_city(cx, z.wrapping_add(h)));
        }
        for j in 0..h {
            let cz = z.wrapping_add(j);
            add(region.get_city(x.wrapping_sub(1), cz));
            add(region.get_city(x.wrapping_add(w), cz));
        }
        out_regional_citys.extend(set.into_values());
    }

    /// Clears the output. For each connection whose type is 1 to 3 or 6 to 12, appends the city across when it exists and is not already present. Unless `a1` is true, only established cities are added.
    fn get_connected_cities(
        &self,
        out_regional_citys: &mut Vec<Rc<dyn RegionalCityInterface>>,
        include_unestablished: bool,
    ) {
        out_regional_citys.clear();
        let mut conns = Vec::new();
        self.get_all_connections(&mut conns);
        for conn in &conns {
            if !connection_links_cities(conn.get_type()) {
                continue;
            }
            let Some(c) = conn.get_city_on_other_side_of_connection() else { continue };
            if !include_unestablished && !c.get_established() {
                continue;
            }
            if !out_regional_citys.iter().any(|e| same(e, &c)) {
                out_regional_citys.push(c);
            }
        }
    }

    /// Breadth-first search outward from the regional city, following connections of the types used by `get_connected_cities`. Each city across a connection is added once. Then removes the starting city and, unless `a1` is true, removes cities that are not established. A missing regional city is not representable and is expected to be present.
    fn get_all_connected_cities(
        &self,
        out_regional_citys: &mut Vec<Rc<dyn RegionalCityInterface>>,
        include_unestablished: bool,
    ) {
        out_regional_citys.clear();
        let rc = ctx().sc4().get_regional_city().expect("spSC4->GetRegionalCity");
        out_regional_citys.push(rc.clone());
        let mut i = 0;
        while i < out_regional_citys.len() {
            let city = out_regional_citys[i].clone();
            let mut conns = Vec::new();
            if same(&city, &rc) {
                self.get_all_connections(&mut conns);
            } else {
                city.get_all_connections(&mut conns);
            }
            for conn in &conns {
                if !connection_links_cities(conn.get_type()) {
                    continue;
                }
                if let Some(c) = conn.get_city_on_other_side_of_connection()
                    && !out_regional_citys.iter().any(|e| same(e, &c))
                {
                    out_regional_citys.push(c);
                }
            }
            i += 1;
        }
        out_regional_citys.remove(0);
        if include_unestablished {
            return;
        }
        out_regional_citys.retain(|c| c.get_established());
    }

    /// Finds a connection that can be used for a deal of the given type, or none.
    /// Power deals consider type-4 connections to the city and water deals consider type-5 ones. The first candidate that is active (odd connection types), or whose other side finds a connection (even types; no connection means not suitable), is returned, and the other candidates are popped off the list.
    /// Garbage deals check connection type 3, then 12, 8, 2 and 10, returning the first found without the active check.
    /// Other deal types yield none.
    fn find_connection_suitable_for_deal(
        &self,
        deal_type: NeighborsSimulator_DealType,
        regional_city: Option<&Rc<dyn RegionalCityInterface>>,
    ) -> Option<Rc<dyn NeighborConnectionInterface>> {
        let ct = NeighborsSimulator_ConnectionType;
        let mut l = Vec::new();
        let (own_side, t) = match deal_type.0 {
            0x4773_ffe1 => (true, 4),
            0x4773_ffe0 => (false, 4),
            0x4773_ffe3 => (true, 5),
            0x4773_ffe2 => (false, 5),
            0x4773_ffe5 | 0x4773_ffe4 => {
                for t in [3, 12, 8, 2] {
                    self.get_connections_of_type_to_city(ct(t), regional_city, &mut l);
                    if let Some(c) = l.first() {
                        return Some(c.clone());
                    }
                }
                self.get_connections_of_type_to_city(ct(10), regional_city, &mut l);
                return l.first().cloned();
            }
            _ => return None,
        };
        self.get_connections_of_type_to_city(ct(t), regional_city, &mut l);
        while let Some(c) = l.first().cloned() {
            let other = self.find_connection_on_other_side_by_connection(Some(&c));
            let active = if own_side { c.get_is_active() } else { other.is_some_and(|o| o.get_is_active()) };
            if active {
                return Some(c);
            }
            l.remove(0);
        }
        None
    }

    /// Proposes a new deal of the given type with the city. Returns false if no suitable connection exists.
    /// Otherwise the deal gets the connection's region cell on the other side, the regional city's position, its type, and an amount of zero. It is returned through the output and the result is true.
    fn propose_deal(
        &self,
        deal_type: NeighborsSimulator_DealType,
        regional_city: Option<&Rc<dyn RegionalCityInterface>>,
        out_neighbor_deal: &mut Option<Rc<dyn NeighborDealInterface>>,
    ) -> bool {
        let deal: Rc<dyn NeighborDealInterface> = NeighborDeal::new();
        let Some(conn) = self.find_connection_suitable_for_deal(deal_type, regional_city) else { return false };
        let (mut x, mut z) = (0, 0);
        conn.get_region_cell_on_other_side_of_connection(&mut x, &mut z);
        deal.set_region_cell_on_other_side_of_connection(x, z);
        let rc = ctx().sc4().get_regional_city().expect("spSC4->GetRegionalCity (the original does not check)");
        rc.get_position(&mut x, &mut z);
        deal.set_region_cell_on_city_side_of_connection(x, z);
        deal.set_type(deal_type.0.cast_signed());
        deal.set_amount(0);
        *out_neighbor_deal = Some(deal);
        true
    }

    /// Proposes export and import deals with each adjacent established city. Returns true immediately when no update is pending.
    /// Refreshes the commodity statistics first and clears the output list. Commodity rows for power, water and garbage use a minimum budget of 0.0 and a cost factor of 1.0 from the tuning exemplar. One tuning value is read but unused.
    /// For each adjacent established city, in order, and each row: an export deal (amount 0) is proposed when a suitable connection exists, no such deal with that city exists yet, the smaller of the minimum and the max deal amount is at least the minimum, and our budget exceeds both the cost and the minimum budget (cost times factor). The import deal is proposed the same way using the other city's budget.
    /// Proposed deals are flagged as dirty and regional cities are updated with `update_deals_in_regional_cities(true, true)`. Always returns true.
    fn propose_deals(&self, out_deals: &mut Vec<Rc<dyn NeighborDealInterface>>, mark_dirty: bool) -> bool {
        if self.enabled() == 0 {
            return true;
        }
        self.update_commodity_stats(ctx().try_city().as_ref());
        out_deals.clear();
        let rc = ctx().sc4().get_regional_city();
        let mut mins = [0.0f32; 3];
        let holder = self.tuning_holder_const();
        prop_f32(&*holder, PROP_POWER_DEAL_UNIT, &mut mins[0]);
        prop_f32(&*holder, PROP_WATER_DEAL_UNIT, &mut mins[1]);
        prop_f32(&*holder, PROP_GARBAGE_DEAL_UNIT, &mut mins[2]);
        let mut unused = 1.0f32;
        prop_f32(&*holder, (-901344442i32).cast_unsigned(), &mut unused);
        let mut min_budget = 0.0f32;
        prop_f32(&*holder, (-364189201i32).cast_unsigned(), &mut min_budget);
        let mut factor = 1.0f32;
        prop_f32(&*holder, (-901344481i32).cast_unsigned(), &mut factor);
        let rows: [(u32, u32, f32); 3] = [
            (0x4773_ffe0, 0x4773_ffe1, mins[0]),
            (0x4773_ffe2, 0x4773_ffe3, mins[1]),
            (0x4773_ffe4, 0x4773_ffe5, mins[2]),
        ];
        let mut cities = Vec::new();
        self.get_adjacent_cities(&mut cities, false);
        while let Some(city) = cities.first().cloned() {
            for &(export, import, min) in &rows {
                for (t, budget_of) in [(export, None), (import, Some(&city))] {
                    let dt = NeighborsSimulator_DealType(t);
                    if self.find_connection_suitable_for_deal(dt, Some(&city)).is_none() {
                        continue;
                    }
                    let mut existing = Vec::new();
                    self.find_deals_of_type_to_city(dt, Some(&city), &mut existing);
                    if !existing.is_empty() {
                        continue;
                    }
                    let budget = match budget_of {
                        None => rc.as_ref().expect("spSC4->GetRegionalCity (the original does not check)").get_budget(),
                        Some(c) => c.get_budget(),
                    };
                    let max = self.get_deal_max_amount(t.cast_signed(), Some(&city));
                    let m = f64::from(min);
                    let amount = if m < max { m } else { max };
                    if amount >= m {
                        let cost = self.get_deal_cost(t.cast_signed(), amount, Some(&city));
                        if budget > cost && budget > f64::from(min_budget) && budget > cost * f64::from(factor) {
                            self.create_deal_proposition(dt, 0, Some(&city), out_deals, mark_dirty);
                        }
                    }
                }
            }
            cities.remove(0);
        }
        if !out_deals.is_empty() && mark_dirty {
            self.set_local_deals_dirty(1);
            self.update_deals_in_regional_cities(true, true);
        }
        true
    }

    /// Adds a deal: clears flag 128 on it (no null check), appends it to the deal list, updates regional cities, and returns true.
    fn add_deal(&self, neighbor_deal: Option<&Rc<dyn NeighborDealInterface>>) -> bool {
        let deal = neighbor_deal.expect("AddDeal(nullptr): the original calls SetFlags on it");
        deal.set_flags(DEAL_FLAG_NO_REPORT, false);
        self.deals.borrow_mut().push(deal.clone());
        self.update_deals_in_regional_cities(true, true);
        true
    }

    /// Sets the UI-disable flag.
    fn set_ui_disable_flag(&self, ui_disable_flag: bool) {
        self.st.borrow_mut().ui_disable_flag = u8::from(ui_disable_flag);
    }

    /// Replaces the output list with a copy of all deals.
    fn find_deals_all(&self, out_neighbor_deals: &mut Vec<Rc<dyn NeighborDealInterface>>) {
        *out_neighbor_deals = self.deals.borrow().clone();
    }

    /// Clears the output list, then fills it with the deals of the given type.
    fn find_deals_of_type(
        &self,
        deal_type: NeighborsSimulator_DealType,
        list: &mut Vec<Rc<dyn NeighborDealInterface>>,
    ) {
        list.clear();
        let deals = self.deals.borrow().clone();
        for d in deals {
            if d.get_type() == deal_type.0.cast_signed() {
                list.push(d);
            }
        }
    }

    /// Clears the output list, then fills it with the deals of the given type whose city on the other side is the given city (pointer equality).
    fn find_deals_of_type_to_city(
        &self,
        deal_type: NeighborsSimulator_DealType,
        regional_city: Option<&Rc<dyn RegionalCityInterface>>,
        out_neighbor_deals: &mut Vec<Rc<dyn NeighborDealInterface>>,
    ) {
        out_neighbor_deals.clear();
        let deals = self.deals.borrow().clone();
        for d in deals {
            if d.get_type() == deal_type.0.cast_signed()
                && same_city(d.get_city_on_other_side_of_connection().as_ref(), regional_city)
            {
                out_neighbor_deals.push(d);
            }
        }
    }

    /// Marks the deals as dirty.
    fn mark_deals_dirty(&self) {
        self.set_local_deals_dirty(1);
    }

    /// Returns the total monthly income from neighbor deals: the sum of costs of deals without flags 61 set whose type is one of the income types (`0x4773ffe1`, `0xe3`, `0xe5`).
    fn get_total_monthly_neighbor_deal_income(&self) -> i64 {
        self.sum_deal_costs(0x4773_ffe1)
    }

    /// Returns the total monthly expense from neighbor deals, summing the same way over the expense types (`0x4773ffe0`, `0xe2`, `0xe4`).
    fn get_total_monthly_neighbor_deal_expense(&self) -> i64 {
        self.sum_deal_costs(0x4773_ffe0)
    }

    /// Refreshes the commodity statistics from the given city, but only when it is the sim city.
    /// Copies the budget's funds and monthly income into the regional city, sums export deal costs per commodity (each cost rounded through single precision), and updates regional cities.
    /// For power, water and garbage it stores produced, demanded, exported, imported and cost per unit, and records history with values truncated to integers.
    /// Cost per unit for power and water is (exports + department expenses) / (imported + produced + 1), or 1e-5 when there is no department. Garbage uses the response curve at (exports + expenses + the power line item) / (imported + produced + 1).
    /// A missing months property is treated as 0. Only the current sim date is read.
    fn update_commodity_stats(&self, city_opt: Option<&Rc<dyn CityInterface>>) {
        let Some(city) = city_opt else { return };
        match ctx().try_city() {
            Some(sp) if same(&sp, city) => {}
            _ => return,
        }
        let rc = ctx().sc4().get_regional_city().expect("spSC4->GetRegionalCity (the original does not check)");
        let budget_sim =
            || ctx().try_city().and_then(|c| c.get_budget_simulator()).expect("spCity->GetBudgetSimulator");
        rc.set_budget(budget_sim().get_total_funds().to_f64_lossy());
        rc.set_income(budget_sim().get_total_monthly_income().to_f64_lossy());
        let holder = self.tuning_holder_const();
        let history = ctx().try_city().and_then(|c| c.get_history_warehouse()).expect("spCity->GetHistoryWarehouse");
        let mut months = 0.0f32;
        prop_f32(&*holder, PROP_DEAL_MONTHS, &mut months);
        let months = months * 12.0f32;
        let _ = ctx().simulator().get_sim_date();
        let (mut power_out, mut water_out, mut garbage_out) = (0.0f64, 0.0f64, 0.0f64);
        let deals = self.deals.borrow().clone();
        for d in &deals {
            let cost = d.get_cost().to_f32_lossy();
            match d.get_type().cast_unsigned() {
                0x4773_ffe0 => power_out += f64::from(cost),
                0x4773_ffe2 => water_out += f64::from(cost),
                0x4773_ffe4 => garbage_out += f64::from(cost),
                _ => {}
            }
        }
        self.update_deals_in_regional_cities(true, true);
        let budget = ctx().budget_sim();

        let power = ctx().power_sim();
        let produced = power.get_monthly_production();
        let demanded = power.get_monthly_requirement();
        let imported = rc.get_imported(1);
        let exported = rc.get_exported(1);
        let dept = budget.get_department_budget((-1995391862i32).cast_unsigned());
        let produced = f64::from(produced);
        let cpu = match &dept {
            None => f64::from(1e-5f32),
            Some(d) => (power_out + d.get_total_expenses().to_f64_lossy()) / (imported + produced + 1.0),
        };
        rc.set_produced(1, produced);
        rc.set_demanded(1, f64::from(demanded));
        rc.set_exported(1, exported);
        rc.set_imported(1, imported);
        rc.set_cost_per_unit(1, cpu);
        history.record_history_data((-1441662921i32).cast_unsigned(), cvttsd2si(imported));
        history.record_history_data((-1441662918i32).cast_unsigned(), cvttsd2si(exported));
        let dept = dept.expect("power department: the original calls GetLineItem (+0xa0) without a check");
        let line_item = match dept.get_line_item(0x1f47_0000) {
            None => 0.0,
            Some(li) => li.get_full_expenses().to_f64_lossy(),
        };

        let plumbing = ctx().plumbing_sim();
        let produced = plumbing.get_water_production_capacity();
        let demanded = plumbing.get_water_demand();
        let imported = rc.get_imported(2);
        let exported = rc.get_exported(2);
        let dept = budget.get_department_budget((-1438640972i32).cast_unsigned());
        let produced = f64::from(produced);
        let cpu = match &dept {
            None => f64::from(1e-5f32),
            Some(d) => (water_out + d.get_total_expenses().to_f64_lossy()) / (imported + produced + 1.0),
        };
        rc.set_produced(2, produced);
        rc.set_demanded(2, f64::from(demanded));
        rc.set_exported(2, exported);
        rc.set_imported(2, imported);
        rc.set_cost_per_unit(2, cpu);
        history.record_history_data(169143221, cvttsd2si(imported));
        history.record_history_data((-904598586i32).cast_unsigned(), cvttsd2si(exported));

        let (mut first, mut second) = (0u32, 0u32);
        ctx().landfill_developer().get_landfill_usage(&mut first, &mut second);
        let pollution = ctx().pollution_sim();
        let incinerators = pollution.get_monthly_incinerator_capacity();
        let wte = pollution.get_monthly_waste_to_energy_capacity();
        let recycled = pollution.get_garbage_recycled_prev_month();
        let abducted = pollution.get_garbage_abducted_prev_month();
        let garbage = pollution.get_garbage_produced_prev_month();
        let imported = rc.get_imported(3);
        let exported = rc.get_exported(3);
        let dept = budget.get_department_budget(1782753525);
        let landfill = second.wrapping_sub(first).to_f32_lossy() / months;
        let handled =
            ((landfill + incinerators.to_f32_lossy()) + wte.to_f32_lossy()) + recycled.cast_signed().to_f32_lossy();
        let produced_f = abducted.to_f32_lossy() + handled;
        let produced = f64::from(produced_f);
        let cpu = match &dept {
            None => f64::from(1e-5f32),
            Some(d) => {
                let expenses = d.get_total_expenses();
                if let Some(p) = holder.get_property(PROP_GARBAGE_COST_CURVE) {
                    set_response_curve_data(&mut self.st.borrow_mut().curve, &p);
                }
                let input =
                    ((garbage_out + expenses.to_f64_lossy() + line_item) / (imported + produced + 1.0)).to_f32_lossy();
                f64::from(self.st.borrow().curve.get_output_value(input))
            }
        };
        rc.set_produced(3, produced);
        rc.set_demanded(3, garbage.cast_signed().to_f64_lossy());
        rc.set_exported(3, exported);
        rc.set_imported(3, imported);
        rc.set_cost_per_unit(3, cpu);
        history.record_history_data((-367984261i32).cast_unsigned(), cvttsd2si(exported));
        history.record_history_data((-367984258i32).cast_unsigned(), cvttsd2si(imported));
        history.record_history_data((-346754258i32).cast_unsigned(), garbage.trunc::<i32>());
        history.record_history_data(1263858483, cvttss2si(produced_f));
    }

    /// Returns 0.0 for amounts below 1e-8 units.
    /// The importer is the other city for export types and this city for import types. The price spread comes from the commodity's exemplar values (scale, per-commodity surplus, and two tuning values plus one), and the response curve is applied to the seller's and the buyer's balances, averaged.
    /// For unrecognised commodity types, the low 32 bits of the regional city pointer are passed through as the commodity value.
    fn get_deal_cost(&self, deal_type: i32, amount: f64, regional_city: Option<&Rc<dyn RegionalCityInterface>>) -> f64 {
        let rc = ctx().sc4().get_regional_city().expect("spSC4->GetRegionalCity (the original does not check)");
        let holder = self
            .tuning_exemplar
            .borrow()
            .clone()
            .expect("this+0x78")
            .as_isc_property_holder()
            .expect("AsISCPropertyHolder");
        let mut scale = 1.0f32;
        let mut surplus = 0.0f32;
        prop_f32(&*holder, PROP_DEAL_SCALE, &mut scale);
        if 1e-8 > amount {
            return 0.0;
        }
        let (import, commodity) = match deal_commodity(deal_type) {
            Some((import, c, prop)) => {
                prop_f32(&*holder, prop, &mut surplus);
                (import, c)
            }
            None => (true, rc_addr(&rc).trunc::<i32>()),
        };
        let city = regional_city.expect("GetDealCost: the original does not check the city");
        let mut existing = Vec::new();
        self.find_deals_of_type_to_city(
            NeighborsSimulator_DealType(deal_type.cast_unsigned()),
            Some(city),
            &mut existing,
        );
        let ex = match existing.first() {
            None => 0.0,
            Some(d) => f64::from(d.get_amount()),
        };
        let (seller, buyer) = if import { (rc.clone(), city.clone()) } else { (city.clone(), rc.clone()) };
        let dem17 = buyer.get_demanded(commodity);
        let exp17 = buyer.get_exported(commodity);
        let dem16 = seller.get_demanded(commodity);
        let exp16 = seller.get_exported(commodity);
        let prod17 = buyer.get_produced(commodity);
        let imp17 = buyer.get_imported(commodity);
        let prod16 = seller.get_produced(commodity);
        let imp16 = seller.get_imported(commodity);
        let ratio = surplus / scale + 1.0f32;
        let mut hi_k = 1.0f64;
        prop_f64(&*holder, 0xca46_9346, &mut hi_k);
        hi_k += 1.0;
        let mut lo_k = 1.0f64;
        prop_f64(&*holder, 0x6a46_9342, &mut lo_k);
        lo_k += 1.0;
        let cpu = seller.get_cost_per_unit(commodity);
        let need = dem17 + exp17;
        let have = prod17 + imp17 - ex;
        let r = f64::from(ratio);
        let top = if r > need { r } else { need };
        let in1 = (1.0 - (top - have)) / amount;
        let lo = lo_k * cpu;
        let hi = cpu * hi_k;
        let out1 = self.st.borrow().curve.get_output_value(in1.to_f32_lossy());
        let used = dem16 + exp16 - ex;
        let supply = prod16 + imp16;
        let supply = if 1e-8 > supply { 1e-8 } else { supply };
        let in2 = (supply - amount - used) / supply;
        let out2 = self.st.borrow().curve.get_output_value(in2.to_f32_lossy());
        let t = f64::midpoint(f64::from(out2), f64::from(out1));
        let price = (hi - lo) * t + lo;
        let price = if lo > price { lo } else { price };
        let price = if hi < price { hi } else { price };
        price * amount
    }

    /// Returns the larger of 0 and the smaller of what the seller can spare and what the buyer can take. Existing deal amounts are counted on both sides.
    /// A null city yields 0.0.
    fn get_deal_max_amount(&self, deal_type: i32, regional_city: Option<&Rc<dyn RegionalCityInterface>>) -> f64 {
        let rc = ctx().sc4().get_regional_city();
        let Some(city) = regional_city else { return 0.0 };
        let holder = self.tuning_holder_const();
        let mut scale = 1.0f32;
        let mut surplus = 0.0f32;
        prop_f32(&*holder, PROP_DEAL_SCALE, &mut scale);
        let (import, commodity) = match deal_commodity(deal_type) {
            Some((import, c, prop)) => {
                prop_f32(&*holder, prop, &mut surplus);
                (import, c)
            }
            None => (true, 1),
        };
        let mut existing = Vec::new();
        self.find_deals_of_type_to_city(
            NeighborsSimulator_DealType(deal_type.cast_unsigned()),
            Some(city),
            &mut existing,
        );
        let ex = match existing.first() {
            None => 0.0,
            Some(d) => f64::from(d.get_amount()),
        };
        let rc = rc.expect("spSC4->GetRegionalCity (the original does not check)");
        let (seller, buyer) = if import { (rc, city.clone()) } else { (city.clone(), rc) };
        let dem16 = buyer.get_demanded(commodity);
        let exp16 = buyer.get_exported(commodity);
        let ratio = surplus / scale + 1.0f32;
        let prod16 = buyer.get_produced(commodity);
        let imp16 = buyer.get_imported(commodity);
        let prod15 = seller.get_produced(commodity);
        let imp15 = seller.get_imported(commodity);
        let dem15 = seller.get_demanded(commodity);
        let exp15 = seller.get_exported(commodity);
        let need = dem16 + exp16;
        let r = f64::from(ratio);
        let top = if r > need { r } else { need };
        let take = f64::from(scale) * top - (prod16 + imp16 - ex);
        let spare = prod15 + imp15 - (dem15 + exp15 - ex);
        let m = if spare < take { spare } else { take };
        if 0.0 > m { 0.0 } else { m }
    }

    /// Returns the tuning exemplar.
    fn get_tuning_exemplar(&self) -> Option<Rc<dyn ResExemplarInterface>> {
        self.tuning_exemplar.borrow().clone()
    }
}

impl NeighborsSimulator {
    /// The typed form of `read`: each failure is reported as the [`LoadError`] naming its cause. A connection that
    /// fails to read is skipped, as in the original.
    pub fn read_checked(&self, istream: &dyn IStream) -> Result<(), LoadError> {
        let mut version = 0u16;
        if !istream.get_uint16(&mut version) {
            return Err(LoadError::StreamError);
        }
        if version != 2 {
            return Err(LoadError::UnsupportedVersion { expected: 2, got: u32::from(version) });
        }
        let count = read_bounded_count(istream, MAX_VECTOR_COUNT)?;
        for _ in 0..count {
            if let Ok(c) = ::av_lib::load_save::read_serializable::<dyn NeighborConnectionInterface>(istream, false) {
                let c = c.ok_or(LoadError::MissingRequiredObject("neighbor connection"))?;
                self.connections.borrow_mut().push(c);
            }
        }
        if istream.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Serializable for NeighborsSimulator {
    /// Writes version 2, the connection count, then each connection in order. Returns whether the stream has no error.
    /// Deals are not saved.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(2);
        let conns = self.connections.borrow().clone();
        ostream.set_uint32(conns.len().trunc::<u32>());
        let s = ostream;
        for c in &conns {
            write_serializable_rc(s, Some(c));
        }
        !ostream.get_error()
    }

    /// Reads a version-2 stream and rejects any other version.
    /// Reads the connection count, then that many connections, appending each one without clearing first. A connection that fails to read is skipped.
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_checked(istream).is_ok()
    }

    framework::gzclsid! {
        /// Returns the simulator's class identifier.
        return CLSID_NEIGHBORS_SIMULATOR
    }
}

/// Pointer compare of two optional cities (null == null).
fn same_city(a: Option<&Rc<dyn RegionalCityInterface>>, b: Option<&Rc<dyn RegionalCityInterface>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same(a, b),
        _ => false,
    }
}

/// The exemplar's unit scale, 1.0 by default, used by the deal cost and max amount calculations.
pub const PROP_DEAL_SCALE: u32 = 0xea4a_d2ff;
/// Per-commodity deal unit (`ProposeDeals` minimum, GetDealCost/GetDealMaxAmount surplus).
pub const PROP_POWER_DEAL_UNIT: u32 = 0xea46_932c;
pub const PROP_WATER_DEAL_UNIT: u32 = 0x6a46_9337;
pub const PROP_GARBAGE_DEAL_UNIT: u32 = 0x8a46_933d;

fn rc_addr<T: ?Sized>(r: &Rc<T>) -> usize {
    Rc::as_ptr(r).cast::<()>() as usize
}

/// Connection types that link cities: unsigned types up to 12 whose bit is set in a fixed mask.
fn connection_links_cities(t: i32) -> bool {
    let t = t.cast_unsigned();
    t <= 12 && (0x1fce >> t) & 1 != 0
}

/// Maps a deal type to its import side, its commodity, and the commodity's unit property. Other types yield none.
fn deal_commodity(t: i32) -> Option<(bool, i32, u32)> {
    match t.cast_unsigned() {
        0x4773_ffe1 => Some((true, 1, PROP_POWER_DEAL_UNIT)),
        0x4773_ffe0 => Some((false, 1, PROP_POWER_DEAL_UNIT)),
        0x4773_ffe3 => Some((true, 2, PROP_WATER_DEAL_UNIT)),
        0x4773_ffe2 => Some((false, 2, PROP_WATER_DEAL_UNIT)),
        0x4773_ffe5 => Some((true, 3, PROP_GARBAGE_DEAL_UNIT)),
        0x4773_ffe4 => Some((false, 3, PROP_GARBAGE_DEAL_UNIT)),
        _ => None,
    }
}

use av_iface::get_property_value as prop_f64;

use framework::cast::*;
use framework::x86::cvttsd2si;

thread_local! {
    /// Process-wide random source, seeded from the clock on first use.
    static RANDOM: RefCell<Option<framework::random::Random>> = const { RefCell::new(None) };
}

/// Runs a closure with mutable access to the shared random source.
fn s_get_random<R>(f: impl FnOnce(&mut framework::random::Random) -> R) -> R {
    RANDOM.with(|r| f(r.borrow_mut().get_or_insert_with(|| framework::random::Random::new(u32::MAX))))
}

impl NeighborsSimulator {
    /// Gets the tuning exemplar and converts it to a property holder (const).
    /// Neither step is checked.
    fn tuning_holder_const(&self) -> Rc<dyn PropertyHolderInterface> {
        use NeighborsSimulatorInterface as _;
        self.get_tuning_exemplar()
            .expect("tuning exemplar")
            .as_isc_property_holder_const()
            .expect("AsISCPropertyHolder")
    }

    /// Sums the costs of deals without flags 61 set whose type minus the base is 0, 2 or 4.
    fn sum_deal_costs(&self, base: u32) -> i64 {
        let deals = self.deals.borrow().clone();
        let mut sum = 0u64;
        for d in deals {
            if d.check_flags_or(61) {
                continue;
            }
            let k = (d.get_type().cast_unsigned()).wrapping_sub(base);
            if k <= 4 && (21 >> k) & 1 != 0 {
                sum = sum.wrapping_add(d.get_cost().cast_unsigned());
            }
        }
        sum.cast_signed()
    }

    /// Proposes a deal through `propose_deal` and returns false if that fails.
    /// When add is set, flag 128 is cleared and the deal is appended to the deal list. The amount is set.
    /// The duration in years is drawn uniformly from 1.0 to 5.0 (raised to the minimum if needed) in [min, max + 0.001), from the shared random source, stored as single precision, and floored to whole years.
    /// The current and start dates are set to the sim date, and the expiration date is the date that many years * 365 days later. The deal is appended to the output and true is returned.
    pub fn create_deal_proposition(
        &self,
        t: NeighborsSimulator_DealType,
        amount: i32,
        city: Option<&Rc<dyn RegionalCityInterface>>,
        out: &mut Vec<Rc<dyn NeighborDealInterface>>,
        add: bool,
    ) -> bool {
        use NeighborsSimulatorInterface as _;
        let mut proposed = None;
        if !self.propose_deal(t, city, &mut proposed) {
            return false;
        }
        let deal = proposed.expect("ProposeDeal true leaves the deal");
        if add {
            deal.set_flags(DEAL_FLAG_NO_REPORT, false);
            self.deals.borrow_mut().push(deal.clone());
        }
        deal.set_amount(amount);
        let mut years = 1.0f32;
        let mut max_years = 5.0f32;
        let holder = self.tuning_holder_const();
        prop_f32(&*holder, (-1438215349i32).cast_unsigned(), &mut years);
        prop_f32(&*holder, PROP_DEAL_MONTHS, &mut max_years);
        if years > max_years {
            max_years = years;
        }
        let r = s_get_random(|r| r.random_double_range_uniform(f64::from(years), f64::from(max_years) + 0.001));
        let years = r.to_f32_lossy();
        let sim = ctx().simulator();
        let start = SharedDate::new(sim.get_sim_date().expect("GetSimDate").day_number());
        let day = start.day_number();
        let bits = ((-0.5f32 + years) + 12582912.0f32).to_bits().cast_signed();
        let lo = bits.wrapping_sub(0x4b40_0000);
        let hi = bits.wrapping_sub(0x4b3f_ffff);
        let whole = if hi.to_f32_lossy() == years { hi } else { lo };
        let end = SharedDate::new(whole.wrapping_mul(365).wrapping_add(day.cast_signed()).cast_unsigned());
        deal.set_current_date(&start);
        deal.set_start_date(&start);
        deal.set_expiration_date(&end);
        out.push(deal);
        true
    }
}

impl MessageTarget2Interface for NeighborsSimulator {
    /// Always returns true.
    /// A message of one kind marks deals dirty (the second flag when Data1 is 8, otherwise the first) and runs `simulate_deals`. Another kind sets the pending-update flag. Two kinds clear all deals and update regional cities.
    /// A terrain-change message builds a rectangle from the packed Data1 and Data2 values, with the high halves reduced by one and the result clamped, and passes it to `DoTerrainChanged`.
    /// A power-pole message that is not in preview mode goes to `DeleteOccupantConnection`. A second kind of message is handled the same way regardless of type.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::UtilityStatus(_) | msg::GraphsView(_) => {
                if msg.get_type() == 0xea41_8d8f {
                    if (msg.get_data(1).trunc::<u32>() | 8) == 8 {
                        self.set_import_export_dirty(1);
                    } else {
                        self.set_local_deals_dirty(1);
                    }
                }
                self.simulate_deals();
            }
            msg::SymmetricConnectionsDone(_) => self.set_enabled(1),
            msg::AdvisorSystemB(_) | msg::SeedingOn(_) => {
                let old = std::mem::take(&mut *self.deals.borrow_mut());
                drop(old);
                self.update_deals_in_regional_cities(true, true);
            }
            msg::Daily(_) | msg::Idle(_) => {
                self.update_deals_in_regional_cities(
                    self.local_deals_dirty() != 0,
                    self.import_export_dirty() != 0,
                );
            }
            msg::TerrainEditA(_) => {
                let d1 = <msg::TerrainEditA as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().x_span;
                let d2 = <msg::TerrainEditA as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().z_span;
                let (hx, hz) = ((d1 >> 16).cast_signed(), (d2 >> 16).cast_signed());
                let (lx, lz) = ((d1 & 0xffff).cast_signed(), (d2 & 0xffff).cast_signed());
                let mut r = GridRect { x1: hx - 1, y1: hz - 1, x2: lx, y2: lz };
                let city = self.city.borrow().clone().expect("+0x20 spCity (the original does not check)");
                let w = city.cell_count_x();
                let h = city.cell_count_z();
                if hx == 0 {
                    r.x1 = 0;
                }
                if lx >= w {
                    r.x2 = w - 1;
                }
                if hz == 0 {
                    r.y1 = 0;
                }
                if lz >= h {
                    r.y2 = h - 1;
                }
                self.do_terrain_changed(&r);
            }
            msg::OccupantRemoved(_) => {
                let occ = msg_occupant(msg).expect("GetVoid1 null (the original does not check)");
                if occ.get_type() != OCCUPANT_TYPE_POWER_POLE {
                    return true;
                }
                let pole = occ.as_power_pole_occupant()
                    .expect("InterfaceLookup 0xa8c86142 (the original does not check)");
                if !pole.is_preview() {
                    self.delete_occupant_connection(Some(&occ));
                }
            }
            msg::NetworkOccupantDestroyed(_) => {
                let occ = msg_occupant(msg);
                self.delete_occupant_connection(occ.as_ref());
            }
            _ => {}
        });
        true
    }
}

/// Moves the connection's cell by `(dx_cells, dz_cells)`. The region cell on the other side and the type stay: the
/// caller points them at the neighbours of the city that receives the connection.
impl av_iface::world_translate::WorldTranslate for NeighborConnection {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (x, z) = self.cell.get();
        self.cell.set((x.wrapping_add(dx_cells), z.wrapping_add(dz_cells)));
    }
}

/// Whether a connection cell lies on the outer ring of a city of `width` by `height` cells: one coordinate is just
/// outside the city (-1 or the cell count) and the other is inside it. Everything else, including every cell inside
/// the city, is not an outer-edge connection.
#[must_use]
pub fn is_outer_edge_connection_cell(x: i32, z: i32, width: i32, height: i32) -> bool {
    let on_x_ring = x == -1 || x == width;
    let on_z_ring = z == -1 || z == height;
    (on_x_ring && (0..height).contains(&z)) || (on_z_ring && (0..width).contains(&x))
}

impl NeighborsSimulator {
    /// Takes over the connections of a city tile that was transplanted into this (larger) city.
    ///
    /// Every connection is shifted by `(dx_cells, dz_cells)`. Those that land on the outer ring of the
    /// `giant_width` by `giant_height` city are added to this simulator; those that land inside it lay on a seam
    /// between two tiles and are dropped. Returns how many were added.
    ///
    /// Only the connection list changes: marker props and the regional record are the caller's to update.
    pub fn rebase_neighbor_connections(
        &self,
        tile_connections: &[Rc<NeighborConnection>],
        dx_cells: i32,
        dz_cells: i32,
        giant_width: i32,
        giant_height: i32,
    ) -> usize {
        use av_iface::world_translate::WorldTranslate;
        let mut added = 0;
        for conn in tile_connections {
            conn.translate_world(dx_cells, dz_cells);
            let (x, z) = conn.cell.get();
            if is_outer_edge_connection_cell(x, z, giant_width, giant_height) {
                self.connections.borrow_mut().push(conn.clone());
                added += 1;
            }
        }
        added
    }

    /// Removes every connection that is not on the outer ring of a city of `width` by `height` cells and returns how
    /// many were removed. Nothing else is touched.
    pub fn remove_inner_seam_connections(&self, width: i32, height: i32) -> usize {
        let mut conns = self.connections.borrow_mut();
        let before = conns.len();
        conns.retain(|c| {
            let (mut x, mut z) = (0, 0);
            c.get_connection_cell(&mut x, &mut z);
            is_outer_edge_connection_cell(x, z, width, height)
        });
        before - conns.len()
    }

    /// Removes the deals whose two region cells both lie inside the block `first..=last` of region cells (inclusive
    /// corners `(x, z)`): they were struck between cities that now are one city. Returns how many were removed.
    /// Does nothing while the deals are being simulated.
    pub fn remove_deals_within_region_block(&self, first: (i32, i32), last: (i32, i32)) -> usize {
        if self.in_simulate_deals() != 0 {
            return 0;
        }
        let inside = |(x, z): (i32, i32)| (first.0..=last.0).contains(&x) && (first.1..=last.1).contains(&z);
        let mut deals = self.deals.borrow_mut();
        let before = deals.len();
        deals.retain(|d| {
            let (mut cx, mut cz, mut ox, mut oz) = (0, 0, 0, 0);
            d.get_region_cell_on_city_side_of_connection(&mut cx, &mut cz);
            d.get_region_cell_on_other_side_of_connection(&mut ox, &mut oz);
            !(inside((cx, cz)) && inside((ox, oz)))
        });
        let removed = before - deals.len();
        if removed != 0 {
            self.st.borrow_mut().deal_iters.clear();
            self.set_local_deals_dirty(self.local_deals_dirty() | 1);
        }
        removed
    }
}

#[cfg(test)]
mod tests_connections;

#[cfg(test)]
mod tests_plain_state;
#[cfg(test)]
mod tests_rebase;

#[cfg(test)]
mod tests_deals;

#[cfg(test)]
mod tests_simulation;

#[cfg(test)]
mod tests_support;

#[cfg(test)]
mod tests_landfill_overflow {
    use super::tests_support::*;
    use super::*;

    /// A landfill holding more than its capacity has no free space, so a garbage deal beyond what
    /// the city can handle is still suspended.
    #[test]
    fn overfull_landfill_suspends_the_garbage_deal() {
        let w = World::new();
        let west = w.west();
        w.link_west(&west, 3);
        w.tuning.set(PROP_DEAL_MONTHS, V::F(1.0));
        w.landfill.total.set(300);
        w.landfill.used.set(1500);
        w.here.exported.borrow_mut().insert(GARBAGE, 1101.0);
        let deal = w.add_west_deal(IMPORT_GARBAGE, DEAL_FLAG_ACTIVE);
        deal.expiration_date.set(TODAY + 100);
        w.sim.simulate_deal_list();
        assert_eq!(deal.get_flags(), DEAL_FLAG_ACTIVE | 256);
    }
}

#[cfg(test)]
mod tests_no_report_pass {
    use super::tests_support::*;
    use super::*;

    /// Behaviour: a deal flagged as not reported is skipped by the monthly pass, and the deals after it still run. Why: the pass used to spin forever on such a deal, which a saved deal can carry.
    #[test]
    fn a_no_report_deal_does_not_stall_the_deal_pass() {
        let w = World::new();
        let west = w.west();
        w.link_west(&west, 4);
        let silent = w.add_west_deal(IMPORT_POWER, DEAL_FLAG_NO_REPORT);
        let proposed = w.add_west_deal(IMPORT_POWER, DEAL_FLAG_PROPOSED);
        w.sim.simulate_deal_list();
        assert_eq!(silent.get_flags(), DEAL_FLAG_NO_REPORT);
        assert_eq!(proposed.get_flags(), DEAL_FLAG_ACTIVE);
    }
}
