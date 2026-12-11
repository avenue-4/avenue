//! Landfill developer: owns the landfill zones in a `Vec` kept in insertion order (every insert is a `push_back`). It sums their capacity and maintenance, feeds them the city's garbage each month, and reacts to zoning, terrain, funding and view messages.
//! Interfaces take `&self`; mutable state lives in `Cell`/`RefCell`. Zones are `Rc<ZoneCell>` (a `RefCell` over the zone in `landfill_zone.rs`). Their reference counting is kept, and dropping the last `Rc` is what deletes a zone.

use av_iface::msg::{self, MessageId, MessageServer2Ext as _, Subscriptions, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::{
    Message2 as IGZMessage2New, MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef,
};

use crate::landfill_zone::LandfillZone as Zone;

/// A zone in the `zones` list.
pub type ZoneRef = Rc<crate::landfill_zone::ZoneCell>;

/// Class ID of the landfill developer.
pub const CLSID_LANDFILL_DEVELOPER: u32 = 0xea09_d4ae;
/// Simulator type identifier.
pub const SIMULATOR_TYPE: u32 = 0x2a39_8ed6;
/// Interface ID of the serializable interface.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fd_a3d4;
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;

/// Zone-change message, registered at init and handled in `do_message`.
pub const MSG_ZONE_CHANGED: u32 = <msg::ZoneChange as MessageId>::ID;
pub const MSG_POST_CITY_INIT: u32 = <msg::CityPostInit as MessageId>::ID;
pub const MSG_FUNDING_CHANGED: u32 = <msg::FundsChanged as MessageId>::ID;
pub const MSG_TERRAIN_CHANGED: u32 = <msg::TerrainEditA as MessageId>::ID;
pub const MSG_VIEW_LEVEL: u32 = <msg::ViewLevel as MessageId>::ID;
/// The monthly agent message (the simulator agent, Init: `AddAgent`(.., 6, ..)).
pub const MSG_MONTHLY: u32 = <msg::GraphsView as MessageId>::ID;
/// Message type used to record history data.
pub const MSG_HISTORY: u32 = <msg::RecordHistoryData as MessageId>::ID;

/// History id for capacity, recorded during the monthly simulation.
pub const HISTORY_CAPACITY: u32 = 0x2a8c_4696;
pub const HISTORY_GARBAGE: u32 = 0x2a8c_4697;
/// Budget department of the landfill service; its line item 30 is set by `update_budget_requirements`.
pub const LANDFILL_DEPARTMENT: u32 = 0x6a42_a8f5;
pub const LANDFILL_LINE_ITEM: u32 = 30;
/// The zone type of landfills (`DoZoneChange` `cmpl $0xe`).
pub const ZONE_TYPE_LANDFILL: u32 = 14;

// ---------------------------------------------------------------- tunables (statics)

thread_local! {
    static K_LANDFILL_DECAY_RATE: Cell<f32> = const { Cell::new(f32::from_bits(0x3dcc_cccd)) };
    static K_MAX_GARBAGE_TO_TAKE_PER_MONTH_PER_TILE: Cell<u32> = const { Cell::new(5000) };
    static K_MAX_GARBAGE_TO_DECAY_PER_MONTH_PER_ZONE: Cell<u32> = const { Cell::new(3000) };
}

pub fn level_tolerance_threshold() -> f32 {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.k_level_tolerance_threshold))
}
pub fn set_level_tolerance_threshold(v: f32) {
    THREAD_STATE.with(|tls| tls.k_level_tolerance_threshold.set(v));
}
pub fn max_garbage_to_take_per_month() -> u32 {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.k_max_garbage_to_take_per_month))
}
pub fn cost_per_cell_height_change() -> f32 {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.k_cost_per_cell_height_change))
}
pub fn set_cost_per_cell_height_change(v: f32) {
    THREAD_STATE.with(|tls| tls.k_cost_per_cell_height_change.set(v));
}
/// The share of a heap's garbage that decays each month.
pub fn landfill_decay_rate() -> f32 {
    K_LANDFILL_DECAY_RATE.with(std::cell::Cell::get)
}
pub fn set_landfill_decay_rate(v: f32) {
    K_LANDFILL_DECAY_RATE.with(|c| c.set(v));
}
/// The most garbage a zone takes in a month for each of its tiles.
pub fn max_garbage_to_take_per_month_per_tile() -> u32 {
    K_MAX_GARBAGE_TO_TAKE_PER_MONTH_PER_TILE.with(std::cell::Cell::get)
}
pub fn set_max_garbage_to_take_per_month_per_tile(v: u32) {
    K_MAX_GARBAGE_TO_TAKE_PER_MONTH_PER_TILE.with(|c| c.set(v));
}
/// The monthly cap on the garbage decayed, as tuned for landfill zones.
pub fn max_garbage_to_decay_per_month_per_zone() -> u32 {
    K_MAX_GARBAGE_TO_DECAY_PER_MONTH_PER_ZONE.with(std::cell::Cell::get)
}
pub fn set_max_garbage_to_decay_per_month_per_zone(v: u32) {
    K_MAX_GARBAGE_TO_DECAY_PER_MONTH_PER_ZONE.with(|c| c.set(v));
}

// ---------------------------------------------------------------- helpers

/// `SL::spMS2`.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Returns the 3D view window from `ctx().try_view3d`, if available.
fn sl_view3d() -> Option<Rc<dyn View3DWinInterface>> {
    ctx().try_view3d()
}

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_i64;

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as prop_bool;
use framework::cast::*;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions =
    subscriptions![msg::ZoneChange, msg::CityPostInit, msg::FundsChanged, msg::TerrainEditA, msg::ViewLevel];

/// The inline loop `for x in x1..=x2 { for z in y1..=y2 }` of the original (`cmp; inc; jl`: the
/// bound is compared before the increment, so `x2 == i32::MAX` does not overflow).
fn for_each_cell(r: &GridRect<i32>, mut f: impl FnMut(i32, i32)) {
    let mut x = r.x1;
    if x > r.x2 {
        return;
    }
    loop {
        let mut z = r.y1;
        if z <= r.y2 {
            loop {
                f(x, z);
                if z >= r.y2 {
                    break;
                }
                z += 1;
            }
        }
        if x >= r.x2 {
            break;
        }
        x += 1;
    }
}

/// The inline cell test (relative to the bounds, unsigned against width/height, `bt`).
fn region_cell(r: &CellRegion<i32>, x: i32, z: i32) -> bool {
    r.is_cell_set(x.wrapping_sub(r.bounds.x1).cast_unsigned(), z.wrapping_sub(r.bounds.y1).cast_unsigned())
}

/// The zone's bounds (the rect of its `region`).
fn zone_bounds(z: &ZoneRef) -> GridRect<i32> {
    z.borrow().region.as_deref().expect("cSC4LandfillZone +0x10").bounds
}

// ---------------------------------------------------------------- LandfillDeveloper

/// Plain-data members of [`LandfillDeveloper`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LandfillDeveloperState {
    /// Whether the developer has been initialized.
    pub initialized: bool,
    /// Whether the zones came from a save (read from file): the post-city-init message Inits them.
    pub loaded_from_save: bool,
    /// Maintenance costs.
    pub maintenance_costs: i64,
    /// Total capacity.
    pub total_capacity: u32,
    /// Used capacity.
    pub used_capacity: u32,
    /// Whether the tunables were read.
    pub tuning_read: bool,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<LandfillDeveloperState>();
};

plain_state_accessors!(LandfillDeveloper, st, {
    initialized / put_initialized: bool,
    loaded_from_save / put_loaded_from_save: bool,
    maintenance_costs / put_maintenance_costs: i64,
    total_capacity / put_total_capacity: u32,
    used_capacity / put_used_capacity: u32,
    tuning_read / put_tuning_read: bool,
});

/// LandfillDeveloper (sizeof 0x88 in the original; the ctor is inline in the class factory:
/// every field zero).
pub struct LandfillDeveloper {
    /// Self handle: `target` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The plain-data members, kept in one `Send + Sync` state struct.
    pub st: RefCell<LandfillDeveloperState>,
    /// Reference count.
    pub ref_count: framework::refcount::RefCount,
    /// Handle to the message server.
    pub message_server: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// Handle to the city.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// Handle to the pollution simulator.
    pub pollution_sim: RefCell<Option<Rc<dyn PollutionSimulatorInterface>>>,
    /// Handle to the terrain.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// Handle to the budget simulator.
    pub budget_sim: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// The landfill department budget.
    pub department_budget: RefCell<Option<Rc<dyn DepartmentBudgetInterface>>>,
    /// A list of pointers to landfill zones (its size is `zones.len()`).
    pub zones: RefCell<Vec<ZoneRef>>,
}

impl LandfillDeveloper {
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            message_server: RefCell::new(None),
            city: RefCell::new(None),
            pollution_sim: RefCell::new(None),
            terrain: RefCell::new(None),
            budget_sim: RefCell::new(None),
            department_budget: RefCell::new(None),
            zones: RefCell::new(Vec::new()),
            st: RefCell::new(LandfillDeveloperState {
                initialized: false,
                loaded_from_save: false,
                maintenance_costs: 0,
                total_capacity: 0,
                used_capacity: 0,
                tuning_read: false,
            }),
        })
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4LandfillDeveloper alive") as TargetRef
    }

    fn zones_snapshot(&self) -> Vec<ZoneRef> {
        self.zones.borrow().clone()
    }

    fn city(&self) -> Rc<dyn CityInterface> {
        self.city.borrow().clone().expect("+0x30 city (the original does not test)")
    }
    fn terrain(&self) -> Rc<dyn TerrainInterface> {
        self.terrain.borrow().clone().expect("+0x40 terrain (the original does not test)")
    }
    fn pollution(&self) -> Rc<dyn PollutionSimulatorInterface> {
        self.pollution_sim.borrow().clone().expect("+0x38 pollution simulator (the original does not test)")
    }
    fn department(&self) -> Rc<dyn DepartmentBudgetInterface> {
        self.department_budget.borrow().clone().expect("+0x50 department budget (the original does not test)")
    }

    /// Sums used and total capacity over the connected zones, each saturating at `u32::MAX`.
    pub fn update_capacity_values(&self) {
        self.put_total_capacity(0);
        self.put_used_capacity(0);
        for z in self.zones_snapshot() {
            let (mut used, mut total) = (0u32, 0u32);
            {
                let zb = z.borrow();
                if zb.connected {
                    let (mut free, mut u, mut t) = (0i32, 0i32, 0i32);
                    zb.get_capacity(&mut free, &mut u, &mut t);
                    used = u.cast_unsigned();
                    total = t.cast_unsigned();
                }
            }
            self.put_used_capacity(self.used_capacity().saturating_add(used));
            self.put_total_capacity(self.total_capacity().saturating_add(total));
        }
    }

    /// Shuts the developer down, then releases it, dropping its zone list.
    pub fn final_release(&self) {
        LandfillDeveloperInterface::shutdown(self);
        self.zones.borrow_mut().clear();
    }

    /// Reads tuning parameters from the exemplar's properties, overwriting each static only when its property is present.
    /// The zone keeps its own copies of the default landfill tile cost and the move-with-terrain flag, which are set here through its setters.
    pub fn read_tuning_params(&self) {
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x67cd_5fa1, instance_id: 0x6a28_06af };
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original does not test)");
        let Some(any) = rm.get_resource(&key, 0xa521_60f5) else { return };
        let Some(ex) = any.role::<dyn ResExemplarInterface>() else { return };
        let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
        let h = &*h;
        let mut f = K_LANDFILL_DECAY_RATE.with(std::cell::Cell::get);
        prop_f32(h, 0x4a28_0510, &mut f);
        K_LANDFILL_DECAY_RATE.with(|c| c.set(f));
        let mut f = level_tolerance_threshold();
        prop_f32(h, 0x4a28_0513, &mut f);
        set_level_tolerance_threshold(f);
        let mut u = max_garbage_to_take_per_month();
        prop_u32(h, 0x4a67_7e5b, &mut u);
        THREAD_STATE.with(|tls| tls.k_max_garbage_to_take_per_month.set(u));
        let mut u = K_MAX_GARBAGE_TO_TAKE_PER_MONTH_PER_TILE.with(std::cell::Cell::get);
        prop_u32(h, 0x4a67_7e5c, &mut u);
        K_MAX_GARBAGE_TO_TAKE_PER_MONTH_PER_TILE.with(|c| c.set(u));
        let mut u = K_MAX_GARBAGE_TO_DECAY_PER_MONTH_PER_ZONE.with(std::cell::Cell::get);
        prop_u32(h, 0x4a67_7e5e, &mut u);
        K_MAX_GARBAGE_TO_DECAY_PER_MONTH_PER_ZONE.with(|c| c.set(u));
        let mut l = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.landfill_developer_k_default_landfill_tile_cost));
        prop_i64(h, 0x4a67_7e5f, &mut l);
        THREAD_STATE.with(|tls| tls.landfill_developer_k_default_landfill_tile_cost.set(l));
        crate::landfill_zone::set_default_landfill_tile_cost(l.cast_unsigned());
        let mut f = cost_per_cell_height_change();
        prop_f32(h, 0x2aa0_0fe7, &mut f);
        set_cost_per_cell_height_change(f);
        let mut b = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.landfill_developer_k_move_with_terrain));
        prop_bool(h, 0x4a67_7e5d, &mut b);
        THREAD_STATE.with(|tls| tls.landfill_developer_k_move_with_terrain.set(b));
        crate::landfill_zone::set_move_with_terrain(b);
    }

    /// Sums the zones' maintenance. A negative one sets the sum to `i64::MAX`, and later ones keep adding with wrapping.
    /// Sets the full expenses on budget line item 30. The department reference is `AddRef`'d when present, and the call is made whether or not it is null. Then the maintenance costs are recorded.
    pub fn update_budget_requirements(&self) {
        let mut sum = 0i64;
        for z in self.zones_snapshot() {
            let v = z.borrow().get_maintenance_cost();
            if v < 0 {
                sum = i64::MAX;
            } else {
                sum = sum.wrapping_add(v);
            }
        }
        let item = self.department().get_line_item(LANDFILL_LINE_ITEM);
        let item = item.expect("line item 30 (the original calls through null)");
        framework::refcount::add_ref(&*item); // Adds a reference.
        item.set_full_expenses(sum);
        framework::refcount::release(&*item); // Releases a reference.
        self.put_maintenance_costs(sum);
    }

    /// Sends a standard message (type 0x89efa536) with `id` as data 1 and `value` as data 2, when the message service is available.
    pub fn record_history_data(&self, id: u32, value: u32) {
        let Some(ms2) = self.message_server.borrow().clone() else { return };
        ms2.send(&msg::RecordHistoryData { history_id: id, value: value.cast_signed() });
    }

    /// With no zones: records history (capacity, plus uncollected, used and supply, each clamped at 0), updates budget requirements and sets garbage capacity to 0.
    /// Otherwise the month's garbage is `min(max(supply, 0), kMaxGarbageToTakePerMonth)` as an unsigned value, scaled by budget over maintenance (f32, truncated) when underfunded.
    /// Every zone is updated with that garbage in order, and the available capacity of the connected zones is summed. Then garbage capacity is set to that sum, and budget, capacity and the two history records are updated.
    pub fn do_monthly_simulation(&self) {
        let p = self.pollution();
        if self.zones.borrow().is_empty() {
            self.record_history_data(HISTORY_CAPACITY, self.total_capacity());
            let a = p.get_total_garbage_uncollected().max(0).wrapping_add(self.used_capacity().cast_signed());
            let b = p.get_garbage_supply().max(0);
            self.record_history_data(HISTORY_GARBAGE, b.wrapping_add(a).cast_unsigned());
            self.update_budget_requirements();
            p.set_garbage_capacity(0);
            return;
        }
        let budget = LandfillDeveloperInterface::get_current_budget(self);
        let supply = p.get_garbage_supply().max(0).cast_unsigned();
        let mut garbage = supply.min(max_garbage_to_take_per_month()).cast_signed();
        let maint = self.maintenance_costs();
        if maint > 0 && budget < maint {
            let ratio = budget.to_f32_lossy() / maint.to_f32_lossy();
            garbage = (garbage.to_f32_lossy() * ratio).trunc_sat::<i32>();
        }
        let mut available = 0i32;
        for z in self.zones_snapshot() {
            let mut zb = z.borrow_mut();
            zb.update_zone(&mut garbage);
            if zb.connected {
                available = available.wrapping_add(zb.get_available_capacity());
            }
        }
        p.set_garbage_capacity(available);
        self.update_budget_requirements();
        self.update_capacity_values();
        self.record_history_data(HISTORY_CAPACITY, self.total_capacity());
        let a = p.get_total_garbage_uncollected().max(0).wrapping_add(self.used_capacity().cast_signed());
        let b = p.get_garbage_supply().max(0);
        self.record_history_data(HISTORY_GARBAGE, b.wrapping_add(a).cast_unsigned());
    }

    /// Removes the zone from the list, erasing just one entry. The zone is in the list once, so this is a plain removal.
    /// With `dezone`, every set cell of the zone's own region is dezoned. Then the zone is shut down and released.
    pub fn remove_zone(&self, zone: &ZoneRef, dezone: bool) {
        {
            let mut v = self.zones.borrow_mut();
            let first = v.iter().position(|z| Rc::ptr_eq(z, zone));
            let Some(mut i) = first else {
                panic!("RemoveZone: zone not in the list (the original erases end(): UB)");
            };
            for j in i + 1..v.len() {
                if !Rc::ptr_eq(&v[j], zone) {
                    v[i] = v[j].clone();
                    i += 1;
                }
            }
            v.remove(i);
        }
        if dezone {
            let region = zone.borrow().region.as_deref().expect("cSC4LandfillZone +0x10").clone();
            for_each_cell(&region.bounds, |x, z| {
                if region_cell(&region, x, z) {
                    zone.borrow_mut().dezone_cell(x, z, true, true);
                }
            });
        }
        let mut zb = zone.borrow_mut();
        zb.shutdown();
        zb.release();
    }

    /// Dezones every cell of `rect` that is set in `region`. If no valid heap is left, marks the zone as fully dezoned.
    /// Returns the valid heap count. Does not touch the developer itself; `handle_zone_overlap` calls it with 0.
    pub fn dezone_area(
        zone: &mut Zone,
        rect: &GridRect<i32>,
        region: &CellRegion<i32>,
        dezone: bool,
        remove_tiles: bool,
    ) -> i32 {
        for_each_cell(rect, |x, z| {
            if region_cell(region, x, z) {
                zone.dezone_cell(x, z, dezone, remove_tiles);
            }
        });
        let n = zone.get_num_valid_heaps();
        if n <= 0 {
            zone.completely_dezoned = 1;
        }
        n
    }

    /// When the zone's rect meets the region's, dezones the intersection with `dezone_area`. A completely dezoned zone is removed with `remove_zone(zone, true)`, otherwise its capacity is recalculated.
    /// Then the terrain is redisplayed over the intersection. No result is returned.
    pub fn handle_zone_overlap(&self, zone: &ZoneRef, region: &CellRegion<i32>, dezone: bool, remove_tiles: bool) {
        let mut r = GridRect::<i32>::default();
        if !r.intersect_rect(&zone_bounds(zone), &region.bounds) {
            return;
        }
        Self::dezone_area(&mut zone.borrow_mut(), &r, region, dezone, remove_tiles);
        let gone = zone.borrow_mut().is_completely_dezoned();
        if gone {
            self.remove_zone(zone, true);
        } else {
            zone.borrow_mut().recalculate_capacity();
        }
        self.terrain().redisplay_terrain_rect(true, true, &r, 5);
    }

    /// Returns the altitude spread over `r` and writes the average, max and min. Min and max start at the altitude of the centre cell, `(x1 + x2) / 2`, using integer division.
    /// Each cell's altitude is raised to sea level + 1 when not above sea level. It lowers `min` when `min` is above it, otherwise raises `max`, and is added to an f32 sum with a count.
    /// `avg` is `sum / count` when the count is positive, else 0. Returns `|max - min|`.
    pub fn get_altitude_variance(&self, r: &GridRect<i32>, avg: &mut f32, max: &mut f32, min: &mut f32) -> f32 {
        let city = self.city();
        let terrain = self.terrain();
        let cx = r.x2.wrapping_add(r.x1) / 2;
        let cz = r.y2.wrapping_add(r.y1) / 2;
        let (mut px, mut pz) = (0f32, 0f32);
        city.cell_center_to_position(cx, cz, &mut px, &mut pz);
        let h = terrain.get_altitude(px, pz);
        *min = h;
        *max = h;
        let sea = terrain.get_sea_level();
        let mut sum = 0f32;
        let mut count = 0f32;
        if r.x1 <= r.x2 {
            let floor = 1.0f32 + sea;
            for_each_cell(r, |x, z| {
                city.cell_center_to_position(x, z, &mut px, &mut pz);
                let h = terrain.get_altitude(px, pz);
                let v = if h <= sea { floor } else { h };
                if *min > v {
                    *min = v;
                } else if v > *max {
                    *max = v;
                }
                sum += v;
                count += 1.0f32;
            });
        }
        *avg = if 0.0f32 < count { sum / count } else { 0.0 };
        (*max - *min).abs()
    }

    /// Applies a zone change over `region`. The zones whose rect meets the region's rect grown by one cell on each side are collected in order.
    /// If there are some: for landfill zoning, each zone's effects are stopped. The first takes the region (adds it, populates it, recalculates capacity, initialises effects) and the others are dezoned under it with `handle_zone_overlap` (dezone and `remove_tiles` false).
    /// For any other zone type, each zone is dezoned with `handle_zone_overlap` (`remove_tiles` true). Then budget requirements are updated.
    /// If there are none and the zoning is landfill: a new zone is created on the region. It is levelled to the average altitude when the variance passes `level_tolerance_threshold()`, otherwise it just gets the average altitude. It is populated, its capacity is recalculated, and it is added to the list.
    /// Finally, capacity values are updated.
    pub fn do_zone_change(&self, region: &CellRegion<i32>, zone_type: u32) {
        let b = region.bounds;
        let grown = GridRect {
            x1: b.x1.wrapping_sub(1),
            y1: b.y1.wrapping_sub(1),
            x2: b.x2.wrapping_add(1),
            y2: b.y2.wrapping_add(1),
        };
        let mut found: Vec<ZoneRef> = Vec::new();
        for z in self.zones_snapshot() {
            let zr = zone_bounds(&z);
            if grown.x2 >= zr.x1 && grown.x1 <= zr.x2 && grown.y2 >= zr.y1 && grown.y1 <= zr.y2 {
                found.push(z);
            }
        }
        let rect = b;
        if !found.is_empty() {
            let mut prev: Option<ZoneRef> = None;
            for z in &found {
                if zone_type == ZONE_TYPE_LANDFILL {
                    z.borrow_mut().shutdown_zone_effects();
                    if prev.is_none() {
                        let mut zb = z.borrow_mut();
                        zb.add_region_to_zone(region);
                        zb.populate_zone();
                        zb.recalculate_capacity();
                        zb.init_zone_effects();
                    } else {
                        self.handle_zone_overlap(z, region, false, false);
                    }
                } else {
                    self.handle_zone_overlap(z, region, false, true);
                }
                prev = Some(z.clone());
            }
            self.update_budget_requirements();
        }
        if zone_type == ZONE_TYPE_LANDFILL && found.is_empty() {
            let zone = Rc::new(crate::landfill_zone::ZoneCell::new(Zone::new_with_region(region)));
            {
                let mut zb = zone.borrow_mut();
                zb.add_ref();
                zb.init();
            }
            let (mut avg, mut max, mut min) = (0f32, 0f32, 0f32);
            let var = self.get_altitude_variance(&rect, &mut avg, &mut max, &mut min);
            {
                let mut zb = zone.borrow_mut();
                if var > level_tolerance_threshold() {
                    zb.level_rect(&rect, avg, false);
                } else {
                    zb.level_altitude = avg;
                }
                zb.populate_zone();
                zb.recalculate_capacity();
            }
            self.zones.borrow_mut().push(zone);
        }
        self.update_capacity_values();
    }

    /// Every zone handles the terrain change over `r`. Zones left completely dezoned are collected in order and removed afterwards with `remove_zone(zone, true)`.
    pub fn do_terrain_changed(&self, r: &GridRect<i32>) {
        let mut gone: Vec<ZoneRef> = Vec::new();
        for z in self.zones_snapshot() {
            let mut zb = z.borrow_mut();
            zb.handle_terrain_change(r);
            if zb.is_completely_dezoned() {
                drop(zb);
                gone.push(z);
            }
        }
        for z in &gone {
            self.remove_zone(z, true);
        }
    }

    /// Handles a message by its type (`data(n)` reads data slot n):
    /// - `0x0772fad4`: with a department set, activates each zone's truck generator when funding is above 0.
    /// - `0x66956816`: runs `do_monthly_simulation`.
    /// - `0xc6cdbf1a`: with zones, each zone's seagulls start when the view level is 1 and they are stopped. At any other level they are stopped when running.
    /// - `0x07699455`: runs `do_zone_change` with the region from void data 2 and the zone type from data 3.
    /// - `0x26d31ec1`: sets the department to the landfill department. If the loaded flag is set, every zone is initialised, then budget requirements and capacity values are updated.
    /// - `0x278e6003`: with zones, builds a rect from the packed data words. The low corner is each high half minus 1 (0 when that half is 0), and the high corner is the low halves, clamped to the cell count minus 1. Runs `do_terrain_changed` when data 4 minus 1 is at most 2.
    ///   Always returns true. The region is the message's void data 2.
    pub fn do_message_typed(
        &self,
        ty: u32,
        data_slot: &dyn Fn(usize) -> u64,
        region: Option<Rc<dyn av_iface::CellRegionHolderInterface>>,
    ) -> bool {
        match ty {
            MSG_FUNDING_CHANGED => {
                let Some(dept) = self.department_budget.borrow().clone() else { return true };
                let pct = dept.get_funding_percentage().0;
                for z in self.zones_snapshot() {
                    let g = z.borrow().truck_generator.clone();
                    if let Some(g) = g {
                        g.activate(pct > 0.0f32);
                    }
                }
            }
            MSG_MONTHLY => self.do_monthly_simulation(),
            MSG_VIEW_LEVEL => {
                if self.zones.borrow().is_empty() {
                    return true;
                }
                let level =
                    sl_view3d().expect("SL::spView3D null (the original does not test)").get_current_view_level();
                for z in self.zones_snapshot() {
                    let fx = z.borrow().seagulls.clone();
                    if let Some(fx) = fx {
                        let started = fx.is_started();
                        if level == 1 {
                            if !started {
                                fx.start(VisualEffectTransitionType(0));
                            }
                        } else if started {
                            fx.stop(VisualEffectTransitionType(1));
                        }
                    }
                }
            }
            MSG_ZONE_CHANGED => {
                let ty = data_slot(3).trunc::<u32>();
                // Void2: the sender's CellRegion<int>, typed (`av_api::zone_change_region`;
                // the original reads it without a test).
                let holder = region.expect("Void2 region null (read unchecked after)");
                self.do_zone_change(&holder.region(), ty);
            }
            MSG_POST_CITY_INIT => {
                let budget = self.budget_sim.borrow().clone().expect("+0x48 budget simulator");
                let dept = budget.get_department_budget(LANDFILL_DEPARTMENT);
                *self.department_budget.borrow_mut() = dept;
                if !self.loaded_from_save() {
                    return true;
                }
                for z in self.zones_snapshot() {
                    z.borrow_mut().init();
                }
                self.update_budget_requirements();
                self.update_capacity_values();
            }
            MSG_TERRAIN_CHANGED => {
                if self.zones.borrow().is_empty() {
                    return true;
                }
                let d1 = data_slot(1).trunc::<u32>();
                let d2 = data_slot(2).trunc::<u32>();
                let hx = d1 >> 16;
                let hz = d2 >> 16;
                let mut r = GridRect {
                    x1: (hx.cast_signed()).wrapping_sub(1),
                    y1: (hz.cast_signed()).wrapping_sub(1),
                    x2: (d1 & 0xffff).cast_signed(),
                    y2: (d2 & 0xffff).cast_signed(),
                };
                let d4 = data_slot(4).trunc::<u32>();
                let city = self.city();
                let nx = city.cell_count_x();
                let nz = city.cell_count_z();
                if hx == 0 {
                    r.x1 = 0;
                }
                if r.x2 >= nx {
                    r.x2 = nx.wrapping_sub(1);
                }
                if hz == 0 {
                    r.y1 = 0;
                }
                if r.y2 >= nz {
                    r.y2 = nz.wrapping_sub(1);
                }
                if d4.wrapping_sub(1) <= 2 {
                    self.do_terrain_changed(&r);
                }
            }
            _ => {}
        }
        true
    }
}

impl Object for LandfillDeveloper {
    // Interface IDs 0xe4fda3d4 and 0x452294aa return this, as do 1 and 0x8a09d502, each with a reference added. Any other ID returns false.
    // AddRef increments the count. Release decrements it and returns the new count while it is 2 or more (signed). Otherwise it runs final release and returns 0.
    framework::interfaces! { LandfillDeveloper [ref_count signed => LandfillDeveloper::final_release] {
        dyn LandfillDeveloperInterface,
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
    } }
}

impl MessageTarget2Interface for LandfillDeveloper {
    /// Handles an incoming message, dispatching on its type.
    fn do_message(&self, msg: &MessageRef) -> bool {
        let m: &dyn IGZMessage2New = &**msg;
        self.do_message_typed(m.get_type(), &|n| m.get_data(n), av_iface::zone_change_region(m))
    }
}

impl LandfillDeveloper {
    /// Sets the loaded flag. Returns false unless the version is 3. Reads the zone count and clears the zone list without shutting the old zones down.
    /// Then reads `count` new zones, taking a reference on each and adding it to the list only when its read succeeds. Returns true.
    /// A failed read of the version or count yields 0 here.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        self.put_loaded_from_save(true);
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 3 {
            return Err(LoadError::UnsupportedVersion { expected: 3, got: u32::from(version) });
        }
        let mut count = 0i32;
        s.get_sint32(&mut count);
        self.zones.borrow_mut().clear();
        let mut i = 0;
        while i < count {
            let mut z = Zone::new();
            z.add_ref();
            if z.read(s) {
                self.zones.borrow_mut().push(Rc::new(crate::landfill_zone::ZoneCell::new(z)));
            }
            i += 1;
        }
        Ok(())
    }
}

impl Serializable for LandfillDeveloper {
    /// Writes version 3 as a u16, then the zone count and each zone. Returns true.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        s.set_sint32(self.zones.borrow().len().trunc::<i32>());
        for z in self.zones_snapshot() {
            z.borrow().write(s);
        }
        true
    }

    /// Boolean form of `LandfillDeveloper::read_checked` for the stream contract.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    framework::gzclsid! {
        /// Returns the class identifier for the landfill developer.
        return CLSID_LANDFILL_DEVELOPER
    }
}

impl LandfillDeveloperInterface for LandfillDeveloper {
    /// Initialises the developer once. On first call it loads the tunables and registers the developer as a simulator agent (type 6, flag 2) on the simulator. It also looks up the city, terrain, pollution, and budget services when they are unset, and looks up the message service and subscribes it to five notifications when that is unset. Returns true.
    fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        self.put_initialized(true);
        if !self.tuning_read() {
            self.read_tuning_params();
            self.put_tuning_read(true);
        }
        let sim = ctx().simulator();
        let name = EngineString::from("cSC4LandfillDeveloper");
        sim.add_agent(Some(&self.target()), 6, &name, 2);
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = ctx().try_city();
        }
        if self.terrain.borrow().is_none() {
            *self.terrain.borrow_mut() = ctx().try_terrain();
        }
        if self.pollution_sim.borrow().is_none() {
            *self.pollution_sim.borrow_mut() = ctx().try_pollution_sim();
        }
        if self.budget_sim.borrow().is_none() {
            *self.budget_sim.borrow_mut() = ctx().try_budget_sim();
        }
        if self.message_server.borrow().is_some() {
            return true;
        }
        let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
        *self.message_server.borrow_mut() = Some(ms2.clone());
        let t = self.target();
        SUBSCRIPTIONS.add(&*ms2, &t);
        true
    }

    /// Shuts the developer down once it has been initialised. It removes the five notifications and releases the message service, then shuts down, releases, and erases every zone in order. It releases the services it holds and removes the agent from the city's simulator if it has one. Returns true.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.put_initialized(false);
        let ms2 = self.message_server.borrow_mut().take();
        if let Some(ms2) = ms2 {
            let t = self.target();
            SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        loop {
            let z = {
                let mut v = self.zones.borrow_mut();
                if v.is_empty() {
                    break;
                }
                v.remove(0)
            };
            let mut zb = z.borrow_mut();
            zb.shutdown();
            zb.release();
        }
        self.department_budget.borrow_mut().take();
        self.budget_sim.borrow_mut().take();
        self.pollution_sim.borrow_mut().take();
        self.terrain.borrow_mut().take();
        self.city.borrow_mut().take();
        let city = ctx().city();
        if let Some(sim) = city.get_simulator() {
            sim.remove_agent_by_target(Some(&self.target()));
        }
        true
    }

    /// Returns budget divided by maintenance when maintenance is positive, otherwise 1.0.
    fn get_efficiency(&self) -> f32 {
        let budget = LandfillDeveloperInterface::get_current_budget(self);
        let m = self.maintenance_costs();
        if m > 0 { budget.to_f32_lossy() / m.to_f32_lossy() } else { 1.0 }
    }

    fn get_simulator_type(&self) -> i32 {
        SIMULATOR_TYPE.cast_signed()
    }

    /// Returns the stored maintenance cost figure.
    fn get_maintenance_costs(&self) -> i64 {
        self.maintenance_costs()
    }

    /// Returns the current expenses of line item 30 of the budget.
    fn get_current_budget(&self) -> i64 {
        let item = self.department().get_line_item(LANDFILL_LINE_ITEM);
        item.expect("line item 30 (the original calls through null)").get_current_expenses()
    }

    /// The level is the altitude of the first zone whose rectangle overlaps the region. If no zone overlaps, the level is the average altitude variance when that variance passes the level tolerance threshold, otherwise the cost is 0. The cost is the sum of the absolute difference between the level and each set cell's altitude, as f32, multiplied by the per-cell height-change cost, and rounded to the nearest integer using the add-magic-constant trick.
    fn get_zoning_cost(&self, region: &CellRegion<i32>) -> i32 {
        let r = region.bounds;
        let mut level: Option<f32> = None;
        if !self.zones.borrow().is_empty() {
            for z in self.zones_snapshot() {
                let zr = zone_bounds(&z);
                if r.x2 >= zr.x1 && r.x1 <= zr.x2 && r.y2 >= zr.y1 && r.y1 <= zr.y2 {
                    level = Some(z.borrow().level_altitude);
                    break;
                }
            }
        }
        let level = if let Some(l) = level {
            l
        } else {
            let (mut avg, mut max, mut min) = (0f32, 0f32, 0f32);
            let var = self.get_altitude_variance(&r, &mut avg, &mut max, &mut min);
            if !(var > level_tolerance_threshold()) {
                return 0;
            }
            avg
        };
        let city = self.city();
        let terrain = self.terrain();
        let mut sum = 0f32;
        let (mut px, mut pz) = (0f32, 0f32);
        for_each_cell(&region.bounds, |x, z| {
            if region_cell(region, x, z) {
                city.cell_center_to_position(x, z, &mut px, &mut pz);
                let h = terrain.get_altitude(px, pz);
                sum += (level - h).abs();
            }
        });
        let v = sum * cost_per_cell_height_change() + 12_582_912.0f32;
        (v.to_bits().cast_signed()).wrapping_add(0xb4c0_0000u32.cast_signed())
    }

    /// Reports landfill usage. Total is the stored total capacity; used is the stored usage clamped to total.
    fn get_landfill_usage(&self, used: &mut u32, total: &mut u32) {
        *total = self.total_capacity();
        let u = self.used_capacity();
        *used = u;
        if u > *total {
            *used = *total;
        }
    }

    /// Returns the number of zones of type 14 reported by the zone manager.
    fn get_landfill_tile_count(&self) -> i32 {
        ctx().zone_manager().get_zone_count(ZONE_TYPE_LANDFILL.cast_signed())
    }

    /// Returns the first zone whose area contains the cell, with the low bounds inclusive and the high bounds exclusive.
    fn get_landfill_zone_from_cell(&self, x: i32, z: i32) -> Option<Rc<LandfillZone>> {
        for zone in self.zones_snapshot() {
            let r = zone_bounds(&zone);
            if r.x1 <= x && r.y1 <= z && r.x2 > x && r.y2 > z {
                return Some(zone as Rc<LandfillZone>);
            }
        }
        None
    }

    /// Writes the developer's state to the given stream (interface slot 13).
    fn write(&self, s: &dyn OStream) -> bool {
        Serializable::write(self, s)
    }

    /// Reads the developer's state from the given stream (interface slot 14).
    fn read(&self, s: &dyn IStream) -> bool {
        Serializable::read(self, s)
    }

    /// Returns the class identifier (interface slot 15).
    fn get_gzclsid(&self) -> i32 {
        CLSID_LANDFILL_DEVELOPER.cast_signed()
    }

    /// Handles messages using the framework's older message type, which only exposes Data1 to Data3. The terrain message's Data4 and Void accessors panic, so they must not be used.
    fn do_message(&self, msg: Option<&Rc<dyn Message2>>) -> bool {
        let m = msg.expect("DoMessage without a message (the original does not test)");
        self.do_message_typed(
            m.get_type(),
            &|n| match n {
                1 => m.get_data1(),
                2 => m.get_data2(),
                3 => m.get_data3(),
                _ => panic!("old cIGZMessage2 has no Data{n}"),
            },
            None,
        )
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_state;

#[cfg(test)]
mod tests_behaviour;
