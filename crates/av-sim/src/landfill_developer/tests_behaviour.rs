//! Behaviour of the landfill developer against fake services: the budget line and efficiency, the
//! monthly garbage intake (supply, funding, per-tile and per-month caps, zone order), history
//! records, the funding, view level, post-init and terrain messages, zone removal and dezoning,
//! the tunables, Init and Shutdown, and the save round trip.
use super::*;
use crate::landfill_zone::tests_support::{region, zone_with_heaps};
use crate::landfill_zone::{GarbageHeap, ZoneCell, set_default_landfill_tile_cost};
use av_testkit::api::{
    FakeAutomataControllerInterface, FakeBudgetSimulatorInterface, FakeDepartmentBudgetInterface,
    FakeLineItemInterface, FakePollutionSimulatorInterface, FakeSimulatorInterface, FakeTrafficSimulatorInterface,
    FakeView3DWinInterface, FakeVisualEffectInterface, FakeZoneManagerInterface,
};
use av_testkit::{FakeCity, FakeOccupantManager, Msg, RamSegment, World};
use std::cell::Cell;

// ------------------------------------------------------------------------------------------------
// Fakes

/// Line item 30: its current expenses (the budget) and the full expenses written to it.
#[derive(Default)]
struct Line {
    current: Cell<i64>,
    full: Cell<i64>,
}
impl Object for Line {}
impl FakeLineItemInterface for Line {
    fn get_current_expenses(&self) -> i64 {
        self.current.get()
    }
    fn set_full_expenses(&self, v: i64) {
        self.full.set(v);
    }
}

/// The landfill department: line item 30 only, and a funding percentage.
struct Dept {
    line: Rc<Line>,
    funding: Cell<f32>,
}
impl Object for Dept {}
impl FakeDepartmentBudgetInterface for Dept {
    fn get_line_item(&self, id: u32) -> Option<Rc<dyn LineItemInterface>> {
        (id == LANDFILL_LINE_ITEM).then(|| self.line.clone() as Rc<dyn LineItemInterface>)
    }
    fn get_funding_percentage(&self) -> Percentage {
        Percentage(self.funding.get())
    }
}

/// The pollution simulator: garbage figures in, and every garbage call out.
#[derive(Default)]
struct Pollution {
    supply: Cell<i32>,
    uncollected: Cell<i32>,
    capacity_set: RefCell<Vec<i32>>,
    supply_added: RefCell<Vec<i32>>,
    put_in_landfill: RefCell<Vec<i32>>,
}
impl Object for Pollution {}
impl FakePollutionSimulatorInterface for Pollution {
    fn get_garbage_supply(&self) -> i32 {
        self.supply.get()
    }
    fn get_total_garbage_uncollected(&self) -> i32 {
        self.uncollected.get()
    }
    fn set_garbage_capacity(&self, v: i32) {
        self.capacity_set.borrow_mut().push(v);
    }
    fn add_to_garbage_supply(&self, v: i32) {
        self.supply_added.borrow_mut().push(v);
    }
    fn garbage_put_in_landfill(&self, v: i32) {
        self.put_in_landfill.borrow_mut().push(v);
    }
}

/// A traffic simulator under which every zone touches one subnetwork with occupants: every zone is connected.
struct Traffic;
impl Object for Traffic {}
impl FakeTrafficSimulatorInterface for Traffic {
    fn get_subnetworks_in_region(&self, _r: &CellRegion<i32>, out: &mut Vec<u32>) {
        out.push(0);
    }
    fn get_occupant_count_for_all_subnetworks(&self, _t: u32, out: &mut Vec<u32>) {
        out.clear();
        out.push(1);
    }
}

/// The simulator: agents added and removals asked.
#[derive(Default)]
struct Sim {
    agents: RefCell<Vec<(i32, String, u32)>>,
    removed: Cell<u32>,
}
impl Object for Sim {}
impl FakeSimulatorInterface for Sim {
    fn add_agent(&self, _t: Option<&TargetRef>, index: i32, name: &EngineString, flags: u32) -> bool {
        self.agents.borrow_mut().push((index, name.as_str().to_string(), flags));
        true
    }
    fn remove_agent_by_target(&self, _t: Option<&TargetRef>) -> bool {
        self.removed.set(self.removed.get() + 1);
        true
    }
}

/// The budget simulator: hands out one department and records which ids were asked for.
struct Budget {
    dept: Rc<Dept>,
    asked: RefCell<Vec<u32>>,
}
impl Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    fn get_department_budget(&self, id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        self.asked.borrow_mut().push(id);
        Some(self.dept.clone())
    }
}

/// A truck generator that records each activation.
#[derive(Default)]
struct Trucks(RefCell<Vec<bool>>);
impl Object for Trucks {}
impl FakeAutomataControllerInterface for Trucks {
    fn activate(&self, active: bool) {
        self.0.borrow_mut().push(active);
    }
}

/// The seagull effect: started or not, and the transitions asked.
#[derive(Default)]
struct Gulls {
    started: Cell<bool>,
    calls: RefCell<Vec<(&'static str, u32)>>,
}
impl Object for Gulls {}
impl FakeVisualEffectInterface for Gulls {
    fn is_started(&self) -> bool {
        self.started.get()
    }
    fn start(&self, t: VisualEffectTransitionType) {
        self.calls.borrow_mut().push(("start", t.0));
    }
    fn stop(&self, t: VisualEffectTransitionType) {
        self.calls.borrow_mut().push(("stop", t.0));
    }
}

struct View(i32);
impl Object for View {}
impl FakeView3DWinInterface for View {
    fn get_current_view_level(&self) -> i32 {
        self.0
    }
}

/// The zone manager: answers a zone count and records the zone types asked.
#[derive(Default)]
struct Zones(RefCell<Vec<i32>>);
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_count(&self, ty: i32) -> i32 {
        self.0.borrow_mut().push(ty);
        37
    }
}

// ------------------------------------------------------------------------------------------------
// Fixtures

/// Restores the landfill tunables (thread-local statics) when a test is done with them.
struct Tunables {
    decay: f32,
    per_tile: u32,
    per_zone: u32,
    per_month: u32,
    tile_cost: u64,
}
impl Tunables {
    fn save() -> Tunables {
        crate::thread_state::THREAD_STATE.with(|t| Tunables {
            decay: landfill_decay_rate(),
            per_tile: max_garbage_to_take_per_month_per_tile(),
            per_zone: max_garbage_to_decay_per_month_per_zone(),
            per_month: t.k_max_garbage_to_take_per_month.get(),
            tile_cost: t.landfill_zone_k_default_landfill_tile_cost.get(),
        })
    }
    fn set_per_month(v: u32) {
        crate::thread_state::THREAD_STATE.with(|t| t.k_max_garbage_to_take_per_month.set(v));
    }
}
impl Drop for Tunables {
    fn drop(&mut self) {
        set_landfill_decay_rate(self.decay);
        set_max_garbage_to_take_per_month_per_tile(self.per_tile);
        set_max_garbage_to_decay_per_month_per_zone(self.per_zone);
        Tunables::set_per_month(self.per_month);
        set_default_landfill_tile_cost(self.tile_cost);
    }
}

struct Rig {
    w: World,
    d: Rc<LandfillDeveloper>,
    line: Rc<Line>,
    dept: Rc<Dept>,
    pollution: Rc<Pollution>,
    _tunables: Tunables,
}

/// A developer wired to a bus, a 16 x 16 cell city (with an empty occupant manager), a connected
/// traffic network, a pollution simulator and the landfill department. Tile cost is 7 a cell.
fn rig() -> Rig {
    let tunables = Tunables::save();
    set_default_landfill_tile_cost(7);
    let pollution = Rc::new(Pollution::default());
    let city = FakeCity::new().with_size(256.0, 256.0).with_occupant_manager(FakeOccupantManager::new().rc()).rc();
    let w = World::builder()
        .bus()
        .no_resources()
        .city(city.clone())
        .traffic_sim(Rc::new(Traffic))
        .pollution_sim(pollution.clone())
        .build();
    let line = Rc::new(Line::default());
    let dept = Rc::new(Dept { line: line.clone(), funding: Cell::new(1.0) });
    let d = LandfillDeveloper::new();
    *d.city.borrow_mut() = Some(city);
    *d.pollution_sim.borrow_mut() = Some(pollution.clone());
    *d.department_budget.borrow_mut() = Some(dept.clone());
    *d.message_server.borrow_mut() = Some(w.ms2());
    Rig { w, d, line, dept, pollution, _tunables: tunables }
}

/// A zone over cells (x, z)..=(x + 2, z + 2), all set: four heaps of capacity 1000 holding `garbage` each.
fn zone_3x3(x: i32, z: i32, garbage: u32, p: &Rc<Pollution>) -> ZoneRef {
    let cells: Vec<(i32, i32)> = (x..x + 3).flat_map(|cx| (z..z + 3).map(move |cz| (cx, cz))).collect();
    let mut zone = zone_with_heaps(&region(x, z, x + 2, z + 2, &cells), &[(1000, garbage); 4]);
    for h in &mut zone.heaps {
        h.full = garbage > 0;
    }
    zone.pollution = Some(p.clone());
    Rc::new(ZoneCell::new(zone))
}

/// A zone over cells (x, z)..=(x + 2, z + 2) with no cell set.
fn empty_zone(x: i32, z: i32) -> ZoneRef {
    Rc::new(ZoneCell::new(zone_with_heaps(&region(x, z, x + 2, z + 2, &[]), &[])))
}

/// The history records sent on the bus, as (history id, value).
fn history(w: &World) -> Vec<(u32, u32)> {
    w.sent().iter().filter(|s| s.id == MSG_HISTORY).map(|s| (s.data(1) as u32, s.data(2) as u32)).collect()
}

fn heap_garbage(z: &ZoneRef) -> Vec<u32> {
    z.borrow().heaps.iter().map(|h| h.garbage).collect()
}

// ------------------------------------------------------------------------------------------------
// Budget and efficiency

/// Behaviour: the current budget is line item 30's current expenses.
/// Why: the original reads `GetCurrentExpenses` of the landfill department's item 30.
#[test]
fn current_budget_is_line_item_30() {
    let r = rig();
    r.line.current.set(777);
    assert_eq!(LandfillDeveloperInterface::get_current_budget(&*r.d), 777);
}

/// Behaviour: efficiency is budget over maintenance; with no positive maintenance it is 1.
/// Why: the original divides only when the maintenance figure is above zero.
#[test]
fn efficiency_is_budget_over_maintenance() {
    let r = rig();
    r.line.current.set(50);
    for (maint, eff) in [(200, 0.25), (40, 1.25), (0, 1.0), (-10, 1.0)] {
        r.d.put_maintenance_costs(maint);
        assert_eq!(LandfillDeveloperInterface::get_efficiency(&*r.d), eff, "maintenance {maint}");
    }
}

/// Behaviour: budget requirements are the zones' tile costs summed, written as line 30's full expenses and kept as the maintenance figure.
/// Why: the original sums `GetMaintenanceCost` over the zones (every set cell at the tile cost) into `SetFullExpenses`.
#[test]
fn budget_requirements_sum_the_zone_tiles() {
    let r = rig();
    r.d.zones.borrow_mut().extend([zone_3x3(0, 0, 0, &r.pollution), zone_3x3(5, 5, 0, &r.pollution), empty_zone(9, 9)]);
    r.d.update_budget_requirements();
    assert_eq!(r.line.full.get(), 2 * 9 * 7);
    assert_eq!(r.d.maintenance_costs(), 126);
}

/// Behaviour: a zone with a negative maintenance cost sets the requirement to the largest value.
/// Why: the original replaces the sum by `i64::MAX` when a zone reports a negative cost.
#[test]
fn negative_zone_cost_saturates_the_requirement() {
    let r = rig();
    set_default_landfill_tile_cost(u64::MAX);
    r.d.zones.borrow_mut().extend([empty_zone(9, 9), zone_3x3(0, 0, 0, &r.pollution)]);
    r.d.update_budget_requirements();
    assert_eq!(r.line.full.get(), i64::MAX);
    assert_eq!(r.d.maintenance_costs(), i64::MAX);
}

// ------------------------------------------------------------------------------------------------
// Monthly simulation

/// Behaviour: a month with no landfill records the capacity and the garbage total (supply and uncollected clamped at 0, plus used), clears the requirement and reports no garbage capacity.
/// Why: the original's empty-list path sends the two history records, updates the budget and sets capacity 0.
#[test]
fn month_without_landfill_records_history() {
    let r = rig();
    r.d.put_total_capacity(900);
    r.d.put_used_capacity(70);
    r.line.full.set(5);
    r.pollution.supply.set(-5);
    r.pollution.uncollected.set(30);
    r.d.do_monthly_simulation();
    assert_eq!(history(&r.w), vec![(HISTORY_CAPACITY, 900), (HISTORY_GARBAGE, 100)]);
    assert_eq!(*r.pollution.capacity_set.borrow(), vec![0]);
    assert_eq!(r.line.full.get(), 0);
}

/// Behaviour: without the message server the month still runs; only the history records are skipped.
/// Why: the original's RecordHistoryData returns when the server pointer is null.
#[test]
fn month_without_message_server_still_runs() {
    let r = rig();
    r.d.message_server.borrow_mut().take();
    r.d.do_monthly_simulation();
    assert!(history(&r.w).is_empty());
    assert_eq!(*r.pollution.capacity_set.borrow(), vec![0]);
}

/// Behaviour: a connected zone decays each heap, takes the month's garbage heap by heap, spreads it again over the heaps, and reports the free capacity, the requirement and the history.
/// Why: this is the original's monthly path: UpdateZone (decay, intake, redistribution), then capacity, budget and the two history records.
#[test]
fn month_fills_a_connected_zone() {
    let r = rig();
    let z = zone_3x3(0, 0, 100, &r.pollution);
    r.d.zones.borrow_mut().push(z.clone());
    r.line.current.set(1000);
    r.pollution.supply.set(1500);
    r.pollution.uncollected.set(20);
    r.d.do_monthly_simulation();
    // Each heap decays 100 -> 90; the first takes 910, the second 590; then 1860 is spread at 1000 a heap.
    assert_eq!(*r.pollution.put_in_landfill.borrow(), vec![910, 590]);
    assert_eq!(*r.pollution.supply_added.borrow(), vec![-910, -590]);
    assert_eq!(heap_garbage(&z), vec![1000, 860, 0, 0]);
    assert!(z.borrow().connected);
    assert_eq!(*r.pollution.capacity_set.borrow(), vec![4000 - 1860]);
    assert_eq!(r.line.full.get(), 63);
    assert_eq!((r.d.total_capacity(), r.d.used_capacity()), (4000, 1860));
    assert_eq!(history(&r.w), vec![(HISTORY_CAPACITY, 4000), (HISTORY_GARBAGE, 1500 + 20 + 1860)]);
}

/// Runs one month on a fresh connected zone and returns the garbage it took.
fn intake(supply: i32, budget: i64, maintenance: i64, per_tile: u32, per_month: u32) -> Vec<i32> {
    let r = rig();
    set_max_garbage_to_take_per_month_per_tile(per_tile);
    Tunables::set_per_month(per_month);
    r.d.zones.borrow_mut().push(zone_3x3(0, 0, 100, &r.pollution));
    r.line.current.set(budget);
    r.d.put_maintenance_costs(maintenance);
    r.pollution.supply.set(supply);
    r.d.do_monthly_simulation();
    r.pollution.put_in_landfill.take()
}

/// Behaviour: an underfunded landfill takes the supply scaled by budget over maintenance, truncated.
/// Why: the original multiplies the month's garbage by `budget / maintenance` when the budget falls short.
#[test]
fn underfunding_scales_the_intake() {
    assert_eq!(intake(1500, 250, 1000, 5000, 40_000), vec![375]);
    assert_eq!(intake(1001, 1, 3, 5000, 40_000), vec![333], "1001 / 3 truncates");
    assert_eq!(intake(1500, 0, 1000, 5000, 40_000), Vec::<i32>::new(), "no budget, no intake");
    assert_eq!(intake(500, 2000, 1000, 5000, 40_000), vec![500], "overfunding does not raise it");
}

/// Behaviour: the intake is capped by the city-wide monthly maximum and by the zone's cells times the per-tile maximum.
/// Why: the original clamps the supply to kMaxGarbageToTakePerMonth, and each zone to its cell count times kMaxGarbageToTakePerMonthPerTile.
#[test]
fn intake_is_capped() {
    assert_eq!(intake(1500, 0, 0, 5000, 200), vec![200], "monthly cap");
    assert_eq!(intake(1500, 0, 0, 10, 40_000), vec![90], "9 cells x 10");
    assert_eq!(intake(-40, 0, 0, 5000, 40_000), Vec::<i32>::new(), "negative supply counts as none");
}

/// Behaviour: zones take garbage in list order; a later zone only gets what earlier ones left.
/// Why: the original passes the same remaining amount through every zone's UpdateZone.
#[test]
fn zones_fill_in_list_order() {
    let r = rig();
    let a = zone_3x3(0, 0, 100, &r.pollution);
    let b = zone_3x3(5, 5, 100, &r.pollution);
    r.d.zones.borrow_mut().extend([a.clone(), b.clone()]);
    r.pollution.supply.set(4000);
    r.d.do_monthly_simulation();
    // The first zone fills every heap (4 x 910 after decay); the second gets the 360 left.
    assert_eq!(*r.pollution.put_in_landfill.borrow(), vec![910, 910, 910, 910, 360]);
    assert_eq!(heap_garbage(&a), vec![1000; 4]);
    assert_eq!(heap_garbage(&b), vec![720, 0, 0, 0], "4 x 90 left after decay plus 360, spread again");
}

// ------------------------------------------------------------------------------------------------
// Tunables

/// Behaviour: a heap decays its garbage times the tuned rate, rounded, at least 1 and at most the tuned per-zone maximum.
/// Why: the original's DecayGarbage reads kLandfillDecayRate and kMaxGarbageToDecayPerMonthPerZone.
#[test]
fn tuned_rate_and_cap_drive_decay() {
    let _t = Tunables::save();
    set_landfill_decay_rate(0.5);
    set_max_garbage_to_decay_per_month_per_zone(30);
    assert_eq!((landfill_decay_rate(), max_garbage_to_decay_per_month_per_zone()), (0.5, 30));
    let decay = |g: u32| {
        let mut h = GarbageHeap { garbage: g, ..Default::default() };
        let taken = h.decay_garbage();
        (taken, h.garbage)
    };
    assert_eq!(decay(100), (30, 70), "capped");
    assert_eq!(decay(11), (6, 5), "5.5 rounds to even");
    assert_eq!(decay(0), (0, 0));
    set_landfill_decay_rate(0.01);
    assert_eq!(decay(10), (1, 9), "0.1 rounds to 0, the minimum is 1");
}

/// Behaviour: the remaining tunables read back what was set.
/// Why: they are plain statics the tuning exemplar overwrites.
#[test]
fn tunables_read_back() {
    let _t = Tunables::save();
    let (level, cost) = (level_tolerance_threshold(), cost_per_cell_height_change());
    set_max_garbage_to_take_per_month_per_tile(12);
    set_level_tolerance_threshold(2.5);
    set_cost_per_cell_height_change(0.75);
    assert_eq!(max_garbage_to_take_per_month_per_tile(), 12);
    assert_eq!(level_tolerance_threshold(), 2.5);
    assert_eq!(cost_per_cell_height_change(), 0.75);
    set_level_tolerance_threshold(level);
    set_cost_per_cell_height_change(cost);
}

// ------------------------------------------------------------------------------------------------
// Messages

/// Behaviour: a funding change switches every zone's truck generator on when funding is above 0 and off at 0.
/// Why: the original activates the generators with `funding > 0`.
#[test]
fn funding_switches_the_trucks() {
    let r = rig();
    let trucks = Rc::new(Trucks::default());
    let z = empty_zone(0, 0);
    z.borrow_mut().truck_generator = Some(trucks.clone());
    r.d.zones.borrow_mut().extend([z, empty_zone(5, 5)]);
    for f in [0.5, 0.0, -0.1] {
        r.dept.funding.set(f);
        assert!(MessageTarget2Interface::do_message(&*r.d, &Msg::new().message(MSG_FUNDING_CHANGED)));
    }
    assert_eq!(*trucks.0.borrow(), vec![true, false, false]);
}

/// Behaviour: a funding change before the department is known does nothing.
/// Why: the original returns when its department pointer is null.
#[test]
fn funding_without_department_is_ignored() {
    let r = rig();
    r.d.department_budget.borrow_mut().take();
    let trucks = Rc::new(Trucks::default());
    let z = empty_zone(0, 0);
    z.borrow_mut().truck_generator = Some(trucks.clone());
    r.d.zones.borrow_mut().push(z);
    assert!(MessageTarget2Interface::do_message(&*r.d, &Msg::new().message(MSG_FUNDING_CHANGED)));
    assert!(trucks.0.borrow().is_empty());
}

/// Behaviour: at view level 1 stopped seagulls start (transition 0); at any other level running ones stop (transition 1).
/// Why: the original only shows the landfill's seagulls when zoomed in closest.
#[test]
fn view_level_drives_the_seagulls() {
    for (level, started, expected) in
        [(1, false, vec![("start", 0)]), (1, true, vec![]), (2, true, vec![("stop", 1)]), (5, false, vec![])]
    {
        let _w = World::builder().view3d(Rc::new(View(level))).build();
        let d = LandfillDeveloper::new();
        let gulls = Rc::new(Gulls::default());
        gulls.started.set(started);
        let z = empty_zone(0, 0);
        z.borrow_mut().seagulls = Some(gulls.clone());
        d.zones.borrow_mut().push(z);
        assert!(MessageTarget2Interface::do_message(&*d, &Msg::new().message(MSG_VIEW_LEVEL)));
        assert_eq!(*gulls.calls.borrow(), expected, "level {level}, started {started}");
    }
}

/// Behaviour: with no landfill the view level message is accepted without asking the view.
/// Why: the original returns before reading the view level when the zone list is empty.
#[test]
fn view_level_without_zones_is_ignored() {
    let _w = World::builder().build();
    assert!(MessageTarget2Interface::do_message(&*LandfillDeveloper::new(), &Msg::new().message(MSG_VIEW_LEVEL)));
}

/// Behaviour: after the city's init the developer takes the landfill department; a new city stops there.
/// Why: the original looks up department 0x6a42a8f5 and only refreshes budget and capacity for a loaded city.
#[test]
fn post_init_takes_the_landfill_department() {
    let r = rig();
    r.d.department_budget.borrow_mut().take();
    let budget = Rc::new(Budget { dept: r.dept.clone(), asked: RefCell::new(Vec::new()) });
    *r.d.budget_sim.borrow_mut() = Some(budget.clone());
    r.line.full.set(5);
    assert!(MessageTarget2Interface::do_message(&*r.d, &Msg::new().message(MSG_POST_CITY_INIT)));
    assert_eq!(*budget.asked.borrow(), vec![LANDFILL_DEPARTMENT]);
    assert!(r.d.department_budget.borrow().is_some());
    assert_eq!(r.line.full.get(), 5, "a new city keeps its budget line");
}

/// Behaviour: after a loaded city's init the budget line and capacity figures are refreshed.
/// Why: the original runs UpdateBudgetRequirements and UpdateCapacityValues when the developer was read from a save.
#[test]
fn post_init_of_a_loaded_city_refreshes_the_budget() {
    let r = rig();
    let budget = Rc::new(Budget { dept: r.dept.clone(), asked: RefCell::new(Vec::new()) });
    *r.d.budget_sim.borrow_mut() = Some(budget);
    r.d.put_loaded_from_save(true);
    r.d.put_total_capacity(10);
    r.line.full.set(5);
    assert!(MessageTarget2Interface::do_message(&*r.d, &Msg::new().message(MSG_POST_CITY_INIT)));
    assert_eq!(r.line.full.get(), 0);
    assert_eq!(r.d.total_capacity(), 0);
}

/// Behaviour: terrain edits of kinds 1 to 3 reach the zones, and a zone left with no cell is removed; other kinds are ignored.
/// Why: the original runs DoTerrainChanged only when `data4 - 1 <= 2` (unsigned), and removes completely dezoned zones there.
#[test]
fn terrain_edits_of_kinds_1_to_3_reach_the_zones() {
    for (kind, removed) in [(0u64, false), (1, true), (3, true), (4, false)] {
        let r = rig();
        let full = zone_3x3(10, 10, 0, &r.pollution);
        r.d.zones.borrow_mut().extend([empty_zone(0, 0), full.clone()]);
        let m = Msg::new().data(1, 0x0000_0004).data(2, 0x0001_0004).data(4, kind).message(MSG_TERRAIN_CHANGED);
        assert!(MessageTarget2Interface::do_message(&*r.d, &m));
        let left = r.d.zones.borrow().len();
        assert_eq!(left, if removed { 1 } else { 2 }, "kind {kind}");
        assert!(Rc::ptr_eq(&r.d.zones.borrow()[left - 1], &full), "a zone outside the edit stays");
    }
}

/// Behaviour: with no landfill a terrain edit is accepted without reading the city.
/// Why: the original returns before building the rectangle when the zone list is empty.
#[test]
fn terrain_edit_without_zones_is_ignored() {
    let d = LandfillDeveloper::new();
    let m = Msg::new().data(4, 1).message(MSG_TERRAIN_CHANGED);
    assert!(MessageTarget2Interface::do_message(&*d, &m));
}

/// Behaviour: messages the developer does not handle are accepted and change nothing.
/// Why: the original's DoMessage returns true for every type.
#[test]
fn unknown_messages_are_accepted() {
    let r = rig();
    assert!(MessageTarget2Interface::do_message(&*r.d, &Msg::new().message(0x1234_5678)));
    assert!(r.w.sent().is_empty());
}

// ------------------------------------------------------------------------------------------------
// Zones

/// Behaviour: removing a zone takes it out of the list and keeps the others in order.
/// Why: the original erases the one entry from its vector.
#[test]
fn remove_zone_keeps_the_others_in_order() {
    let d = LandfillDeveloper::new();
    let zs = [empty_zone(0, 0), empty_zone(5, 5), empty_zone(10, 10)];
    d.zones.borrow_mut().extend(zs.iter().cloned());
    d.remove_zone(&zs[1], false);
    let left = d.zones.borrow();
    assert_eq!(left.len(), 2);
    assert!(Rc::ptr_eq(&left[0], &zs[0]) && Rc::ptr_eq(&left[1], &zs[2]));
}

/// Behaviour: removing a zone that is not in the list panics.
/// Why: the original erases `end()`, which is undefined behaviour.
#[test]
#[should_panic(expected = "zone not in the list")]
fn remove_unknown_zone_panics() {
    let d = LandfillDeveloper::new();
    d.zones.borrow_mut().push(empty_zone(0, 0));
    d.remove_zone(&empty_zone(0, 0), false);
}

/// Behaviour: dezoning cells invalidates the heaps around them; when none is left the zone is marked completely dezoned.
/// Why: the original's DezoneArea returns the valid heap count and sets the dezoned flag at zero.
#[test]
fn dezone_area_counts_the_heaps_left() {
    let all: Vec<(i32, i32)> = (0..3).flat_map(|x| (0..3).map(move |z| (x, z))).collect();
    let r = region(0, 0, 2, 2, &all);
    let mut z = zone_with_heaps(&r, &[]);
    let one = region(0, 0, 0, 0, &[(0, 0)]);
    assert_eq!(LandfillDeveloper::dezone_area(&mut z, &one.bounds, &one, false, false), 3);
    assert_eq!(z.completely_dezoned, 0);
    let unset = region(0, 0, 2, 2, &[]);
    assert_eq!(LandfillDeveloper::dezone_area(&mut z, &unset.bounds, &unset, false, false), 3, "unset cells are kept");
    assert_eq!(LandfillDeveloper::dezone_area(&mut z, &r.bounds, &r, false, false), 0);
    assert_eq!(z.completely_dezoned, 1);
}

/// Behaviour: the landfill tile count is the zone manager's count of landfill zones.
/// Why: the original asks `GetZoneCount(14)`.
#[test]
fn tile_count_asks_for_landfill_zones() {
    let zones = Rc::new(Zones::default());
    let _w = World::builder().zone_manager(zones.clone()).build();
    assert_eq!(LandfillDeveloperInterface::get_landfill_tile_count(&*LandfillDeveloper::new()), 37);
    assert_eq!(*zones.0.borrow(), vec![14]);
}

// ------------------------------------------------------------------------------------------------
// Init, shutdown, save

/// Behaviour: Init registers the monthly agent (6, flag 2), takes the city, pollution and budget services, subscribes to five messages, and runs once.
/// Why: the original's Init adds the agent, fills the null service pointers and subscribes the notifications.
#[test]
fn init_registers_once() {
    let sim = Rc::new(Sim::default());
    let city = FakeCity::new().with_simulator(sim.clone()).rc();
    let budget = Rc::new(Budget {
        dept: Rc::new(Dept { line: Rc::default(), funding: Cell::new(0.0) }),
        asked: RefCell::new(Vec::new()),
    });
    let w = World::builder()
        .bus()
        .no_resources()
        .simulator(sim.clone())
        .city(city)
        .pollution_sim(Rc::new(Pollution::default()))
        .budget_sim(budget)
        .build();
    let d = LandfillDeveloper::new();
    assert!(LandfillDeveloperInterface::init(&*d));
    assert!(LandfillDeveloperInterface::init(&*d));
    assert_eq!(*sim.agents.borrow(), vec![(6, "cSC4LandfillDeveloper".to_string(), 2)]);
    assert!(d.city.borrow().is_some() && d.pollution_sim.borrow().is_some() && d.budget_sim.borrow().is_some());
    assert!(d.tuning_read());
    let mut subs = w.subscriptions(&d);
    subs.sort_unstable();
    let mut want = vec![MSG_ZONE_CHANGED, MSG_POST_CITY_INIT, MSG_FUNDING_CHANGED, MSG_TERRAIN_CHANGED, MSG_VIEW_LEVEL];
    want.sort_unstable();
    assert_eq!(subs, want);

    d.zones.borrow_mut().extend([empty_zone(0, 0), empty_zone(5, 5)]);
    assert!(LandfillDeveloperInterface::shutdown(&*d));
    assert!(w.subscriptions(&d).is_empty());
    assert!(d.zones.borrow().is_empty());
    assert!(d.city.borrow().is_none() && d.pollution_sim.borrow().is_none() && d.message_server.borrow().is_none());
    assert_eq!(sim.removed.get(), 1);
    assert!(LandfillDeveloperInterface::shutdown(&*d), "a second shutdown is a no-op");
    assert_eq!(sim.removed.get(), 1);
}

/// Behaviour: saved zones load back with their rectangle, heaps and connection, and saving again gives the same bytes.
/// Why: the original writes version 3, the zone count and each zone; saves must stay byte-identical.
#[test]
fn zones_survive_a_save_round_trip() {
    let p = Rc::new(Pollution::default());
    let d = LandfillDeveloper::new();
    let a = zone_3x3(0, 0, 100, &p);
    a.borrow_mut().connected = true;
    d.zones.borrow_mut().extend([a, empty_zone(5, 6)]);
    let seg = RamSegment::new();
    assert!(seg.write(&*d, 1, 2, 3));
    let back = LandfillDeveloper::new();
    assert!(seg.read(&*back, 1, 2, 3));
    assert!(back.loaded_from_save());
    let zones = back.zones.borrow();
    assert_eq!(zones.len(), 2);
    assert_eq!(zones[0].borrow().region.as_ref().unwrap().bounds, GridRect { x1: 0, y1: 0, x2: 2, y2: 2 });
    assert_eq!(heap_garbage(&zones[0]), vec![100; 4]);
    assert!(zones[0].borrow().connected);
    assert_eq!(zones[1].borrow().region.as_ref().unwrap().bounds, GridRect { x1: 5, y1: 6, x2: 7, y2: 8 });
    drop(zones);
    assert!(seg.write(&*back, 1, 2, 4));
    assert_eq!(seg.record(1, 2, 4), seg.record(1, 2, 3));
}
