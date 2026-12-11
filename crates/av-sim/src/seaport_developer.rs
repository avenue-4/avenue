//! Seaport developer. Besides its base, it keeps flags for whether lots need a water access recheck, whether the water access map needs rebuilding, and whether the city has sea.
//! The water access map holds one byte per cell: bit 7 means the cell has water, and bits 0..3 record whether a flood fill from the top, left, right or bottom edge reached it. Its size is kept as cell counts in x and z.
//! The department budget is shared with the airport developer (`airport_developer::PortBudget`).

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::cast::*;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

use crate::airport_developer::{PORT_DEPARTMENT_TYPE, PortBudget, cvtt_i32, cvtt_i64, funding_ratio};
use crate::port_developer::{PortDeveloperHost, PortDeveloperImpl, PortLotRef};

/// Class ID of the seaport developer.
pub const CLSID_SEAPORT_DEVELOPER: u32 = 0xea230a28;
/// Simulator type reported for seaports.
pub const SIMULATOR_TYPE_SEAPORT: i32 = 0xea3957adu32.cast_signed();
/// Department ID of the seaport budget.
pub const SEAPORT_DEPARTMENT_ID: u32 = 0x4a4155ab;
/// SetDepartmentName(group, instance) of the seaport department (Init).
pub const SEAPORT_DEPARTMENT_NAME: (u32, u32) = (0x6a3ff01c, 0xca493af3);
/// Maximum allowed funding ratio for the seaport department: 1.2.
pub const SEAPORT_MAX_FUNDING: f32 = 1.2;
/// The upgrade advisor event, also the message that grows the ports (`DoMessage`).
pub const MSG_SEAPORT_UPGRADE: u32 = <msg::SeaportUpgrade as MessageId>::ID;
/// The message that rebuilds the water access map (`DoMessage`).
pub const MSG_SEAPORT_REBUILD_WATER_MAP: u32 = <msg::SeaportRebuildWaterMap as MessageId>::ID;
/// Advisor event when a seaport lost its water access (`DoMonthlyTick`).
pub const MSG_SEAPORT_NO_WATER: u32 = <msg::SeaportNoWater as MessageId>::ID;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::SeaportUpgrade, msg::SeaportRebuildWaterMap];
/// Prop state `DoMonthlyTick` sets on the props of a seaport without water access.
pub const SEAPORT_PROP_STATE_NO_WATER: u32 = 0xc98204b8;

/// Water access map read callback: every cell reads as water (0x80), regardless of coordinates.
pub fn am_fill_read(_x: i32, _y: i32) -> i32 {
    0x80
}

/// Water access map write callback: ORs `flag` into the cell at `y * width + x`, computed as a 32-bit unsigned index.
pub fn am_fill_write(map: &mut [u8], width: u32, x: i32, y: i32, mark: i32) {
    let i = (y.cast_unsigned()).wrapping_mul(width).wrapping_add(x.cast_unsigned()) as usize;
    map[i] |= mark.trunc::<u8>();
}

/// Flood-fill test callback: true when the cell has water and has not yet been reached from this edge, i.e. `(map[y * width + x] & (flag | 0x80)) == 0x80`.
pub fn am_fill_test(map: &[u8], width: u32, x: i32, y: i32, mark: i32) -> bool {
    let i = (y.cast_unsigned()).wrapping_mul(width).wrapping_add(x.cast_unsigned()) as usize;
    (i32::from(map[i]) & (mark | 0x80)) == 0x80
}

/// SeaportDeveloper (sizeof 0xe0).
pub struct SeaportDeveloper {
    /// Self handle: `target`, `as_isc4_port_developer` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<SeaportDeveloper>,
    /// The port developer subobject.
    pub base: PortDeveloperImpl,
    pub(crate) budget: PortBudget,
    /// Whether to recheck the water access of the lots on the next `DoMonthlyTick`.
    pub recheck_access: Cell<bool>,
    /// Whether to rebuild the water access map on the next `DoMonthlyTick` (nothing sets it in the
    /// class; `BuildWaterAccessMap` clears it).
    pub rebuild_map: Cell<bool>,
    /// Whether some edge cell has water.
    pub has_sea: Cell<bool>,
    /// The water access map.
    pub water_map: RefCell<Vec<u8>>,
    /// Number of cells in x.
    pub width: Cell<u32>,
    /// Number of cells in z.
    pub height: Cell<u32>,
}

impl SeaportDeveloper {
    /// Creates the seaport developer with the base initialised and the flags and water access map cleared. Tunables: exemplar 0xea29ad92, zone type 12, history ID 0xea3e904a, department 0x4a4155ab and occupant group 0x1509.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let base = PortDeveloperImpl::new();
            base.put_tuning_instance(0xea29ad92);
            base.put_zone_type(12);
            base.put_history_id(0xea3e904a);
            base.put_occupant_group(0x1509);
            SeaportDeveloper {
                me: me.clone(),
                base,
                budget: PortBudget::new(SEAPORT_DEPARTMENT_ID),
                recheck_access: Cell::new(false),
                rebuild_map: Cell::new(false),
                has_sea: Cell::new(false),
                water_map: RefCell::new(Vec::new()),
                width: Cell::new(0),
                height: Cell::new(0),
            }
        })
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4SeaportDeveloper without its Rc") as TargetRef
    }

    fn ms2(&self) -> Rc<dyn framework::message2::MessageServer2Interface> {
        self.base.ms2.borrow().clone().expect("this+0x30 null (the original does not check)")
    }

    fn city(&self) -> Rc<dyn CityInterface> {
        self.base.city.borrow().clone().expect("this+0x48 null (the original does not check)")
    }

    /// Flood-fills the water access map from an edge cell as part of [`build_water_access_map`], marking reached cells with `flag` through the read, write and test callbacks, with this developer and `flag` as context.
    fn fill_from(&self, x: u32, y: u32, mark: i32) {
        let w = self.width.get();
        let h = self.height.get();
        let map = &self.water_map;
        let mut get = |x: i32, y: i32| am_fill_read(x, y);
        let mut set = |x: i32, y: i32, _v: i32| am_fill_write(&mut map.borrow_mut(), w, x, y, mark);
        let mut test = |x: i32, y: i32, _v: i32| am_fill_test(&map.borrow(), w, x, y, mark);
        ::av_lib::map_utilities::MapUtilities::flood_fill(
            x.cast_signed(),
            y.cast_signed(),
            0,
            0,
            0,
            w.cast_signed(),
            h.cast_signed(),
            &mut get,
            &mut set,
            Some(&mut test),
        );
    }

    /// Rebuilds the water access map. Does nothing if no terrain is available.
    /// Sizes the map from the terrain's cell counts, resizes it (new bytes zero) and fills each cell with the water bit (0x80) row by row. Then clears the has-sea flag and scans the four edges in the order top (flag 1), bottom (8), left (2), right (4): the first water cell of each run sets has-sea and flood fills with that edge's flag.
    /// Finally clears the rebuild flag. A zero height with a nonzero width (or the reverse) panics.
    pub fn build_water_access_map(&self) {
        let Some(terrain) = ctx().try_terrain() else { return };
        let w = terrain.cell_count_x().cast_unsigned();
        self.width.set(w);
        let h = terrain.cell_count_z().cast_unsigned();
        self.height.set(h);
        self.water_map.borrow_mut().resize(w.wrapping_mul(h) as usize, 0);
        for z in 0..h {
            for x in 0..w {
                let water = terrain.cell_has_water(x, z);
                let i = w.wrapping_mul(z).wrapping_add(x) as usize;
                self.water_map.borrow_mut()[i] = u8::from(water) << 7;
            }
        }
        self.has_sea.set(false);
        let cell = |i: u32| self.water_map.borrow()[i as usize] & 0x80;
        if w != 0 {
            let mut prev = 255u8;
            for x in 0..w {
                let v = cell(x);
                if v != prev {
                    if v == 0 {
                        prev = 0;
                    } else {
                        self.has_sea.set(true);
                        self.fill_from(x, 0, 1);
                        prev = v;
                    }
                }
            }
            let mut prev = 255u8;
            let row = h.wrapping_sub(1);
            for x in 0..w {
                let v = cell(row.wrapping_mul(w).wrapping_add(x));
                if v != prev {
                    if v == 0 {
                        prev = 0;
                    } else {
                        self.has_sea.set(true);
                        self.fill_from(x, row, 8);
                        prev = v;
                    }
                }
            }
        }
        if h != 0 {
            let mut prev = 255u8;
            for z in 0..h {
                let v = cell(w.wrapping_mul(z));
                if v != prev {
                    if v == 0 {
                        prev = 0;
                    } else {
                        self.has_sea.set(true);
                        self.fill_from(0, z, 2);
                        prev = v;
                    }
                }
            }
            let mut prev = 255u8;
            for z in 0..h {
                let v = cell(w.wrapping_mul(z).wrapping_add(w).wrapping_sub(1));
                if v != prev {
                    if v == 0 {
                        prev = 0;
                    } else {
                        self.has_sea.set(true);
                        self.fill_from(w.wrapping_sub(1), z, 4);
                        prev = v;
                    }
                }
            }
        }
        self.rebuild_map.set(false);
    }

    /// Initialises the developer. Does nothing if already initialised.
    /// Runs the base init first, then creates the seaport department (ID 0x4a4155ab) if missing, with type 0xaa369059, the department name set, max funding 1.2, and the display flag of its line item turned off.
    /// Registers the two notifications, then builds the water access map.
    pub fn init(&self) -> bool {
        if self.base.initialized() {
            return true;
        }
        if !self.base.init(self) {
            return false;
        }
        let budget_sim = self.base.budget_sim.borrow().clone().expect("this+0x50 null (the original does not check)");
        let dept = if let Some(d) = budget_sim.get_department_budget(SEAPORT_DEPARTMENT_ID) {
            d
        } else {
            let d = budget_sim
                .create_department_budget(SEAPORT_DEPARTMENT_ID, PORT_DEPARTMENT_TYPE)
                .expect("CreateDepartmentBudget null (the original does not check)");
            d.set_department_name(SEAPORT_DEPARTMENT_NAME.0, SEAPORT_DEPARTMENT_NAME.1);
            d.set_max_allowed_funding_percentage(&Percentage(SEAPORT_MAX_FUNDING));
            let line = d.create_line_item(1, false).expect("CreateLineItem null (the original does not check)");
            line.set_display_flag(1, false);
            d
        };
        *self.budget.department.borrow_mut() = Some(dept);
        let ms2 = self.ms2();
        let target = self.target();
        SUBSCRIPTIONS.add(&*ms2, &target);
        self.build_water_access_map();
        true
    }

    /// Only effective after init: removes the two notifications, runs the base shutdown and returns its result, then releases the department.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized() {
            return true;
        }
        let ms2 = self.ms2();
        let target = self.target();
        SUBSCRIPTIONS.remove(&*ms2, &target);
        let r = self.base.shutdown(self);
        self.budget.department.borrow_mut().take();
        r
    }

    /// Handles the upgrade message by growing the ports. Handles the rebuild message by rebuilding the water access map and flagging an access recheck; both return true. Other messages go to the base.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::SeaportUpgrade(_) => {
                self.base.grow_ports_to_next_stage(self);
                true
            }
            msg::SeaportRebuildWaterMap(_) => {
                self.build_water_access_map();
                self.recheck_access.set(true);
                true
            }
            _ => self.base.do_message(self, msg),
        })
    }

    /// Writes version 2 as a u16, then the base's data.
    pub fn write(&self, os: &dyn OStream) -> bool {
        os.set_uint16(2);
        self.base.write(os)
    }

    /// Returns false unless the stored version is 2; otherwise reads the base data. The version field starts at 0 here.
    pub fn read(&self, is: &dyn IStream) -> bool {
        let mut version = 0u16;
        is.get_uint16(&mut version);
        if version != 2 {
            return false;
        }
        self.base.read(is)
    }

    pub fn send_advisor_upgrade_message(&self, _lot: &PortLotRef) {
        self.base.send_advisor_message(MSG_SEAPORT_UPGRADE);
    }

    /// Sets the lot's maximum trip capacity for type 3 to the stage's capacity multiplied by the funding ratio, truncated to a whole number. Applied through the traffic simulator on the lot's property holder.
    pub fn update_trip_capacity(&self, pl: &PortLotRef) {
        let line = self.budget.dept().get_line_item(1);
        let ratio = funding_ratio(line.as_ref());
        let lot = pl.borrow().get_lot().expect("cPortLot::GetLot null (the original dereferences it)");
        let trips = {
            let l = pl.borrow();
            self.base.config_of(&l).rules[l.stage as usize].trips
        };
        let cap = cvtt_i64(trips.to_f32_lossy() * ratio);
        let traffic = ctx().traffic_sim();
        let holder = lot.as_property_holder();
        traffic.set_max_trip_capacity(holder.as_ref(), 3, cap.trunc::<u32>());
    }

    /// Updates the lot's trip capacity and flags an access recheck.
    /// If the configuration has an altitude grid whose size (rows x first row) matches the lot's (x2 - x1) * (z2 - z1), every cell in [x1, x2) x [z1, z2) sets the terrain altitude at its truncated centre to the grid value chosen by the lot's facing: 0: [x-x1][z-z1], 1: [z2-z-1][x2-x-1], 2: [x2-x-1][z2-z-1], 3: [z-z1][x-x1].
    /// The terrain is acquired without a null check.
    pub fn on_new_lot_created(&self, pl: &PortLotRef) {
        self.update_trip_capacity(pl);
        self.recheck_access.set(true);
        let cfg = self.base.config_of(&pl.borrow());
        if cfg.table.is_empty() {
            return;
        }
        let terrain = ctx().terrain();
        let lot = pl.borrow().get_lot().expect("cPortLot::GetLot null (the original dereferences it)");
        let mut r = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut r);
        let cfg = self.base.config_of(&pl.borrow());
        if cfg.table.is_empty() {
            return;
        }
        let dx = r.x2.wrapping_sub(r.x1);
        let area = r.y2.wrapping_sub(r.y1).wrapping_mul(dx);
        let rows = cfg.table.len() as u64;
        let cols = cfg.table[0].len() as u64;
        if rows.wrapping_mul(cols) != i64::from(area).cast_unsigned() {
            return;
        }
        let facing = lot.get_facing();
        let city = self.city();
        let grid = &cfg.table;
        let stamp = |x: i32, z: i32, v: f32| {
            let (mut fx, mut fz) = (0.0f32, 0.0f32);
            city.cell_center_to_position(x, z, &mut fx, &mut fz);
            terrain.set_altitude_at_vertex(cvtt_i32(fx), cvtt_i32(fz), v);
        };
        let idx = |a: i32, b: i32| grid[(a as isize).cast_unsigned()][(b as isize).cast_unsigned()];
        if !matches!(facing, 0..=3) {
            return;
        }
        let mut z = r.y1;
        while z < r.y2 {
            let mut x = r.x1;
            while x < r.x2 {
                let v = match facing {
                    0 => idx(x - r.x1, z - r.y1),
                    1 => idx(r.y2 - z - 1, r.x2 - x - 1),
                    2 => idx(r.x2 - x - 1, r.y2 - z - 1),
                    _ => idx(z - r.y1, x - r.x1),
                };
                stamp(x, z, v);
                x += 1;
            }
            z += 1;
        }
    }

    /// Returns the number of type-3 trips arriving at the lot, from the city's traffic simulator.
    pub fn get_trips_for_port(&self, pl: &PortLot) -> u32 {
        let traffic = self.city().get_traffic_simulator().expect("GetTrafficSimulator null (the original AddRefs it)");
        let lot = pl.get_lot().expect("cPortLot::GetLot null (the original dereferences it)");
        let holder = lot.as_property_holder();
        traffic.get_traffic_arrived(holder.as_ref(), 3).cast_unsigned()
    }

    /// True if any cell in the lot's inclusive bounding rectangle was reached from an edge (low four bits set).
    pub fn calculate_water_accessible(&self, pl: &PortLot) -> bool {
        let lot = pl.get_lot().expect("cPortLot::GetLot null (the original dereferences it)");
        let mut r = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut r);
        let w = self.width.get();
        let map = self.water_map.borrow();
        let mut z = r.y1;
        if z > r.y2 {
            return false;
        }
        loop {
            if r.x1 <= r.x2 {
                let row = w.wrapping_mul(z.cast_unsigned());
                let mut x = r.x1;
                loop {
                    if map[row.wrapping_add(x.cast_unsigned()) as usize] & 0xf != 0 {
                        return true;
                    }
                    let more = x < r.x2;
                    x += 1;
                    if !more {
                        break;
                    }
                }
            }
            let more = z < r.y2;
            z += 1;
            if !more {
                return false;
            }
        }
    }

    /// Collects the props in the lot's area that match `kind`, using a prop filter over the world rectangle of the lot's cells (from the cell corner positions of (x1, z1) and (x2 + 1, z2 + 1)). Returns 0.
    pub fn get_lot_props(&self, lot: &dyn LotInterface, list: &mut Vec<Rc<dyn OccupantInterface>>, kind: u32) -> u32 {
        let mut r = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut r);
        let city = self.city();
        let mut world = [0.0f32; 4];
        {
            let (a, b) = world.split_at_mut(1);
            city.cell_corner_to_position(r.x1, r.y1, &mut a[0], &mut b[0]);
        }
        {
            let (a, b) = world.split_at_mut(3);
            city.cell_corner_to_position(r.x2.wrapping_add(1), r.y2.wrapping_add(1), &mut a[2], &mut b[0]);
        }
        let filter: Rc<dyn OccupantFilterInterface> =
            LotPropFilter::new([world[0], world[1], world[2], world[3]], kind);
        let p1 = [r.x1, r.y1];
        let p2 = [r.x2, r.y2];
        let om = ctx().occupant_manager();
        om.get_occupants_by_standard_city_cells_filter(list, Some(&p1), Some(&p2), Some(&filter), u32::MAX);
        0
    }

    /// Sets the state to `state` of each prop that `get_lot_props` returns for `kind` and is a prop occupant, then releases the list through the occupant manager and clears it.
    pub fn set_lot_props_state(&self, lot: &dyn LotInterface, kind: u32, state: i32) {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        self.get_lot_props(lot, &mut list, kind);
        for occ in &list {
            if let Some(prop) = occ.as_prop_occupant() {
                prop.set_state(state.cast_unsigned());
            }
        }
        let om = ctx().occupant_manager();
        om.release_occupant_list(&mut list);
        list.clear();
    }

    /// Rebuilds the water access map if flagged, and updates the trip capacity of every lot.
    /// If the access recheck flag is set, it is cleared, and lots without water access have their props set to 0xc98204b8 with state 1. If any were found, the advisor event 0x4a490d33 is sent.
    pub fn do_monthly_tick(&self) {
        if self.rebuild_map.get() {
            self.build_water_access_map();
        }
        let lots = self.base.lots.borrow().clone();
        for pl in &lots {
            self.update_trip_capacity(pl);
        }
        if !self.recheck_access.get() {
            return;
        }
        self.recheck_access.set(false);
        let mut any = false;
        for pl in &lots {
            if !self.calculate_water_accessible(&pl.borrow()) {
                let lot = pl.borrow().get_lot().expect("cPortLot::GetLot null (the original passes it on)");
                self.set_lot_props_state(&*lot, SEAPORT_PROP_STATE_NO_WATER, 1);
                any = true;
            }
        }
        if any {
            self.base.send_advisor_message(MSG_SEAPORT_NO_WATER);
        }
    }

    pub fn update_budget(&self) {
        self.budget.update_budget(&self.base);
    }

    pub fn get_allocated_funding(&self) -> i64 {
        self.budget.get_allocated_funding()
    }

    pub fn get_seaport_usage_values(
        &self,
        lot: Option<&Rc<dyn LotInterface>>,
        trips: &mut u32,
        capacity: &mut u32,
    ) -> bool {
        self.budget.get_usage_values(self, lot, trips, capacity)
    }

    /// Returns the water access map byte for the cell, indexed as `z * width + x`.
    pub fn get_cell_sea_access(&self, x: u32, z: u32) -> i32 {
        let i = z.wrapping_mul(self.width.get()).wrapping_add(x) as usize;
        i32::from(self.water_map.borrow()[i])
    }

    /// Sums the trips for all ports in the list, wrapping on 32-bit overflow.
    pub fn get_num_seaport_trips(&self) -> i32 {
        let mut n = 0i32;
        let lots = self.base.lots.borrow().clone();
        for pl in &lots {
            n = n.wrapping_add(self.get_trips_for_port(&pl.borrow()).cast_signed());
        }
        n
    }

    pub fn get_maintenance_cost(&self, lot: Option<&Rc<dyn LotInterface>>) -> i64 {
        self.budget.get_maintenance_cost(&self.base, lot)
    }

    /// Returns the city has-sea flag.
    pub fn city_has_sea(&self) -> bool {
        self.has_sea.get()
    }

    /// Returns the number of seaports in the list.
    pub fn get_num_seaports(&self) -> i32 {
        self.base.lots.borrow().len().trunc::<i32>()
    }
}

impl Drop for SeaportDeveloper {
    /// Frees the water access map, then the remaining fields are dropped.
    fn drop(&mut self) {
        self.water_map.get_mut().clear();
    }
}

impl Object for SeaportDeveloper {
    // Interface ID 0xca22fe3e returns this object; other IDs are forwarded to the base port developer's query.
    framework::interfaces! { SeaportDeveloper {
        dyn SeaportDeveloperInterface,
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn PortDeveloperInterface,
    } }

    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference through the base port developer.
            framework::refcount::Op::AddRef => self.base.add_ref(),
            // Releases a reference through the base port developer.
            framework::refcount::Op::Release => self.base.release(self),
            framework::refcount::Op::Get => self.base.ref_count(),
        }
    }
}

impl PortDeveloperHost for SeaportDeveloper {
    fn port_base(&self) -> &PortDeveloperImpl {
        &self.base
    }
    fn as_message_target(&self) -> TargetRef {
        self.target()
    }
    framework::delegate! { to self.base;
        /// Forwarded to the base port developer.
        fn get_avg_efficiency(&self) -> f32;
        /// Forwarded to the base port developer.
        fn get_num_ports(&self, sizes: i32, stages: i32) -> i32;
    }
    framework::delegate! { to self.base, hooks self;
        /// Forwarded to the base port developer.
        fn final_release(&self) -> u32;
    }
    fn get_trips_for_port(&self, lot: &PortLot) -> u32 {
        SeaportDeveloper::get_trips_for_port(self, lot)
    }
    /// Called when a port lot changes stage; updates the trip capacity.
    fn on_stage_change(&self, lot: &PortLotRef) {
        self.update_trip_capacity(lot);
    }
    fn on_new_lot_created(&self, lot: &PortLotRef) {
        SeaportDeveloper::on_new_lot_created(self, lot);
    }
    fn send_advisor_upgrade_message(&self, lot: &PortLotRef) {
        SeaportDeveloper::send_advisor_upgrade_message(self, lot);
    }
    fn do_monthly_tick(&self) {
        SeaportDeveloper::do_monthly_tick(self);
    }
    fn update_budget(&self) {
        SeaportDeveloper::update_budget(self);
    }
    fn get_allocated_funding(&self) -> i64 {
        SeaportDeveloper::get_allocated_funding(self)
    }
}

impl SeaportDeveloperInterface for SeaportDeveloper {
    fn init(&self) -> bool {
        SeaportDeveloper::init(self)
    }
    fn shutdown(&self) -> bool {
        SeaportDeveloper::shutdown(self)
    }
    fn get_avg_efficiency(&self) -> f32 {
        self.base.get_avg_efficiency()
    }
    fn get_simulator_type(&self) -> i32 {
        SIMULATOR_TYPE_SEAPORT
    }
    framework::delegate! { to self.base;
        /// Forwards to the embedded base developer's implementation.
        fn get_least_efficient_port(&self, out_percentage: &mut Percentage, out_point: &mut GridPoint<i32>) -> bool;
        /// Forwards to the embedded base developer's implementation.
        fn get_all_port_lots(&self, out_lots: &mut Vec<Rc<dyn LotInterface>>);
        fn get_num_ports(&self, size_a: i32, size_b: i32) -> i32;
    }
    /// Returns the embedded base object as the port developer interface.
    fn as_port_developer(&self) -> Option<Rc<dyn PortDeveloperInterface>> {
        self.me.upgrade().map(|me| me as Rc<dyn PortDeveloperInterface>)
    }
    fn get_num_seaports(&self) -> i32 {
        SeaportDeveloper::get_num_seaports(self)
    }
    fn get_seaport_usage_values(
        &self,
        lot: Option<&Rc<dyn LotInterface>>,
        out_used: &mut u32,
        out_capacity: &mut u32,
    ) -> bool {
        SeaportDeveloper::get_seaport_usage_values(self, lot, out_used, out_capacity)
    }
    fn get_num_seaport_trips(&self) -> i32 {
        SeaportDeveloper::get_num_seaport_trips(self)
    }
    fn get_maintenance_cost(&self, lot: Option<&Rc<dyn LotInterface>>) -> i64 {
        SeaportDeveloper::get_maintenance_cost(self, lot)
    }
    fn city_has_sea(&self) -> bool {
        SeaportDeveloper::city_has_sea(self)
    }
    fn get_cell_sea_access(&self, x: u32, z: u32) -> i32 {
        SeaportDeveloper::get_cell_sea_access(self, x, z)
    }
}

/// The port developer interface only has its first ten methods. The trait here also carries the
/// airport's remaining methods, which nobody calls on a seaport.
impl PortDeveloperInterface for SeaportDeveloper {
    fn init(&self) -> bool {
        SeaportDeveloper::init(self)
    }
    fn shutdown(&self) -> bool {
        SeaportDeveloper::shutdown(self)
    }
    fn get_avg_efficiency(&self) -> f32 {
        self.base.get_avg_efficiency()
    }
    fn get_simulator_type(&self) -> i32 {
        SIMULATOR_TYPE_SEAPORT
    }
    framework::delegate! { to self.base;
        fn get_least_efficient_port(&self, out_percentage: &mut Percentage, out_point: &mut GridPoint<i32>) -> bool;
        fn get_all_port_lots(&self, out_lots: &mut Vec<Rc<dyn LotInterface>>);
        fn get_num_ports(&self, size_a: i32, size_b: i32) -> i32;
    }
    fn as_port_developer(&self) -> Option<Rc<dyn PortDeveloperInterface>> {
        self.me.upgrade().map(|me| me as Rc<dyn PortDeveloperInterface>)
    }
    fn get_num_airports(&self, _a0: ePortSize) -> i32 {
        unreachable!("slot 11 of the seaport's +0x8 vtable is a destructor, not GetNumAirports")
    }
    fn get_airport_usage_values(&self, _a0: Option<&Rc<dyn LotInterface>>, _a1: &mut u32, _a2: &mut u32) -> bool {
        unreachable!("slot 12 of the seaport's +0x8 vtable is FinalRelease")
    }
    fn get_num_airport_trips(&self) -> i32 {
        unreachable!("slot 13 of the seaport's +0x8 vtable is Write")
    }
    fn get_maintenance_cost(&self, _a0: Option<&Rc<dyn LotInterface>>) -> i64 {
        unreachable!("slot 14 of the seaport's +0x8 vtable is Read")
    }
}

impl Serializable for SeaportDeveloper {
    fn write(&self, ostream: &dyn OStream) -> bool {
        SeaportDeveloper::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        SeaportDeveloper::read(self, istream)
    }
    framework::gzclsid! {
        return CLSID_SEAPORT_DEVELOPER
    }
}

impl MessageTarget2Interface for SeaportDeveloper {
    fn do_message(&self, msg: &MessageRef) -> bool {
        SeaportDeveloper::do_message(self, msg)
    }
}

/// Occupant type ID of a prop.
pub const OCCUPANT_TYPE_PROP: u32 = 0xa823_821e;

/// An occupant filter that holds a world rectangle (min x, min z, max x, max z) and a property id, where 0 matches any prop.
/// Built inline by `GetLotProps`. Dropping it has no other effect.
pub struct LotPropFilter {
    /// Serialization (write and read) and the class ID come from the occupant filter base.
    base: ::av_lib::occupant_filter::OccupantFilter,
    pub min_x: Cell<f32>,
    pub min_z: Cell<f32>,
    pub max_x: Cell<f32>,
    pub max_z: Cell<f32>,
    pub kind: Cell<u32>,
}

impl LotPropFilter {
    /// The inline constructor of `GetLotProps`: count 0, `rect` = (min x, min z, max x, max z).
    pub fn new(rect: [f32; 4], kind: u32) -> Rc<Self> {
        Rc::new(Self {
            base: ::av_lib::occupant_filter::OccupantFilter::new(),
            min_x: Cell::new(rect[0]),
            min_z: Cell::new(rect[1]),
            max_x: Cell::new(rect[2]),
            max_z: Cell::new(rect[3]),
            kind: Cell::new(kind),
        })
    }
}

impl Object for LotPropFilter {
    // Interface lookup exposes the serializable and occupant filter interfaces.
    // Reference counting has no observable behaviour here; the trait defaults apply.
    framework::interfaces! { LotPropFilter {
        dyn Serializable,
        dyn Object,
        dyn OccupantFilterInterface,
    } }
}

impl OccupantFilterInterface for LotPropFilter {
    /// Accepts a prop occupant (type `OCCUPANT_TYPE_PROP`) whose position, starting from the origin, has x within [min x, max x] and z within [min z, max z].
    /// NaN coordinates are rejected.
    /// When the property id is non-zero, the occupant's property holder must have that property.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        if occ.get_type() != OCCUPANT_TYPE_PROP {
            return false;
        }
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let (x, z) = (pos[0], pos[2]);
        if !(x >= self.min_x.get() && z >= self.min_z.get() && self.max_x.get() >= x && self.max_z.get() >= z) {
            return false;
        }
        let kind = self.kind.get();
        if kind != 0 {
            let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
            if !h.has_property(kind) {
                return false;
            }
        }
        true
    }
    /// Accepts every occupant type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Accepts every property holder.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

impl Serializable for LotPropFilter {
    framework::delegate! { to self.base;
        fn write(&self, ostream: &dyn OStream) -> bool;
        fn read(&self, istream: &dyn IStream) -> bool;
        fn get_gzclsid(&self) -> u32;
    }
}

#[cfg(test)]
mod tests_access;
#[cfg(test)]
mod tests_save;
#[cfg(test)]
mod tests_support;
