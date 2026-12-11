//! The map update, one state per idle step.
use super::tests_support::*;
use super::*;
use av_testkit::World;
use av_testkit::api::FakeTrafficSimulatorInterface;

fn step(d: &GrowthDeveloper, state: i32) {
    d.set_map_update_state(state);
    d.do_idle(1000);
}

/// Behaviour: an update waits until the developer is initialised, then records the start date. Why: the original leaves state 1 alone before Init, and otherwise stores the date number and moves to 2.
#[test]
fn state_one_waits_for_init_and_records_the_date() {
    let _w = World::builder().simulator(Rc::new(Clock(Cell::new(4321)))).build();
    let d = developer(1, 2);
    step(&d, 1);
    assert_eq!(d.map_update_state(), 1);
    d.set_initialized(true);
    step(&d, 1);
    assert_eq!((d.map_update_state(), d.update_start_date()), (2, 4321));
}

/// Behaviour: a new pass starts every tract from the base desirability, not from the growth threshold. Why: the original fills the working map with the base value in state 2.
#[test]
fn state_two_fills_the_working_map_with_the_base_value() {
    let d = developer(1, 2);
    d.base_desirability.set(50);
    d.set_desirability_threshold(90);
    step(&d, 2);
    let g = working(&d);
    assert_eq!([g.get_tract_value(0, 0), g.get_tract_value(1, 1)], [50, 50]);
    assert_eq!(d.map_update_state(), 3);
}

/// Behaviour: a state whose curve is not tuned does nothing but move on. Why: the original tests the curve pointer and advances the state either way.
#[test]
fn states_without_a_curve_only_advance() {
    let d = developer(1, 2);
    for s in [3, 4, 7, 9, 10, 11, 12, 13] {
        step(&d, s);
        assert_eq!(d.map_update_state(), s + 1, "state {s}");
        assert_eq!(working(&d).get_tract_value(0, 0), 0);
    }
}

struct Traffic(Rc<dyn SimGridInterface<u8>>);
impl Object for Traffic {}
impl FakeTrafficSimulatorInterface for Traffic {
    fn get_trip_length_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        Some(self.0.clone())
    }
}

fn trip_run(cells: &[(i32, i32, u8)]) -> i16 {
    let trips = grid::<u8>(1, 2);
    for &(x, z, v) in cells {
        trips.set_tract_value(x, z, v);
    }
    let _w = World::builder().traffic_sim(Rc::new(Traffic(trips))).build();
    let d = developer(2, 2);
    working(&d).set_tract_value(0, 0, 10);
    *d.trip_length_curve.borrow_mut() = Some(boxed(&[(0.0, 0.0), (255.0, 255.0)]));
    step(&d, 12);
    working(&d).get_tract_value(0, 0)
}

/// Behaviour: the commute effect of a tract uses its shortest known trip. Why: the original takes the smallest nonzero trip length of the tract's cells and adds the curve output to the cell.
#[test]
fn trip_length_uses_the_smallest_nonzero_cell() {
    assert_eq!(trip_run(&[(0, 1, 7), (1, 0, 3), (1, 1, 9)]), 13);
}

/// Behaviour: a tract with no trips at all counts as the longest trip. Why: the original starts the minimum at 255 and ignores zero cells.
#[test]
fn trip_length_of_a_tract_without_trips_is_255() {
    assert_eq!(trip_run(&[]), 265);
}

/// Behaviour: with no special buildings the radius effect step ends at once. Why: the original moves to state 16 when the cursor reaches the end of the list.
#[test]
fn radius_effect_step_ends_on_an_empty_list() {
    let d = developer(1, 2);
    step(&d, 15);
    assert_eq!(d.map_update_state(), 16);
}

/// Behaviour: the new desirability is published and only zoned tracts become growth candidates. Why: the original copies the working map into the desirability map and lists the tracts with a nonzero zoned-cell count.
#[test]
fn state_seventeen_publishes_desirability_and_lists_zoned_tracts() {
    let d = developer(1, 2);
    working(&d).set_tract_value(1, 0, 44);
    let marks = d.zoned_cell_count_map.borrow().clone().unwrap();
    marks.set_tract_value(1, 0, 1);
    marks.set_tract_value(0, 1, 2);
    d.growth_list_mut().push(GrowthDeveloper_GrowthItem { x: 9, z: 9, flag: 9 });
    step(&d, 17);
    assert_eq!(d.desirability_map.borrow().clone().unwrap().get_tract_value(1, 0), 44);
    let l: Vec<(i32, i32)> = d.growth_list_ref().iter().map(|i| (i.x, i.z)).collect();
    assert_eq!(l, vec![(0, 1), (1, 0)]);
    assert_eq!(d.map_update_state(), 18);
}

/// Behaviour: each tract's population is its capacity scaled by its desirability percentage, clamped to 0..100 percent. Why: the original multiplies capacity by `min(max(d / 100, 0), 1)`, rounds ties to even and notifies the tract developer.
/// The slice runs on a frozen virtual clock: with the uncalibrated coefficient of 1.0 the 1000 ms budget is 1000
/// clock units, which on the real clock is 1 µs on Linux and Windows (nanoseconds) and the first check would end it.
#[test]
fn occupancy_scales_capacity_by_desirability() {
    let _clock = crate::tests_limit_timer_clock::LimitTimerClock::install();
    let bds = Bds::new(1);
    let tracts = bds.tract.clone();
    let _w = World::builder().building_development_sim(bds).build();
    let d = developer(1, 2);
    *d.building_development_sim.borrow_mut() = Some(ctx().building_development_sim());
    let cap = d.capacity_map.borrow().clone().unwrap();
    for (x, z, c, des) in [(0, 0, 100u16, 50i16), (1, 0, 100, -20), (0, 1, 100, 150), (1, 1, 5, 50)] {
        cap.set_tract_value(x, z, c);
        working(&d).set_tract_value(x, z, des);
    }
    *d.scan_iterator_mut() =
        Some(Box::new(GrowthScanIterator { rect: GridRect { x1: 0, y1: 0, x2: 1, y2: 1 }, ..Default::default() }));
    step(&d, 18);
    let pop = d.population_map.borrow().clone().unwrap();
    let got =
        [pop.get_tract_value(0, 0), pop.get_tract_value(1, 0), pop.get_tract_value(0, 1), pop.get_tract_value(1, 1)];
    assert_eq!(got, [50, 0, 100, 2]);
    assert_eq!(*tracts.0.borrow(), vec![(0, 0), (1, 0), (0, 1), (1, 1)]);
    assert_eq!(d.map_update_state(), 19);
}

/// Behaviour: before the simulator calibrates the limit timer (coefficient 1.0), the occupancy
/// slice's budget of 1000 ms is 1000 clock units, so with the clock moving on every read the first
/// check (on the first tract, the history step being 1024) finds the time up: no tract is scaled and
/// the state stays 18.
/// Why: `GrowthDeveloper::DoIdle` state 18 builds its inline dynamic limit timer with a deadline
/// of `mach_absolute_time() + (float)ms * LimitTimer::sMillisecsToCyclesCoeff`, the process-wide
/// coefficient that starts at 1.0f and is only rewritten by the simulator's calibration (B0606).
#[test]
fn occupancy_budget_uses_the_limit_timer_coefficient() {
    let bds = Bds::new(1);
    let tracts = bds.tract.clone();
    let _w = World::builder().building_development_sim(bds).build();
    let d = developer(1, 2);
    *d.building_development_sim.borrow_mut() = Some(ctx().building_development_sim());
    let cap = d.capacity_map.borrow().clone().unwrap();
    cap.set_tract_value(0, 0, 100);
    working(&d).set_tract_value(0, 0, 50);
    *d.scan_iterator_mut() =
        Some(Box::new(GrowthScanIterator { rect: GridRect { x1: 0, y1: 0, x2: 1, y2: 1 }, ..Default::default() }));
    let clock = crate::tests_limit_timer_clock::LimitTimerClock::install();
    TIMER_HISTORY_SET_OCCUPANCY.interval.store(1024, std::sync::atomic::Ordering::Relaxed);
    {
        let _step = framework::clock::begin_step();
        step(&d, 18);
    }
    drop(clock);
    assert_eq!(d.population_map.borrow().clone().unwrap().get_tract_value(0, 0), 0);
    assert!(tracts.0.borrow().is_empty());
    assert_eq!(d.map_update_state(), 18);
}

fn displaced(d: &GrowthDeveloper, des: i16, population: i16) {
    working(d).set_tract_value(0, 0, des);
    d.population_map.borrow().as_ref().unwrap().set_tract_value(0, 0, population);
    d.growth_list_mut().push(GrowthDeveloper_GrowthItem { x: 0, z: 0, flag: 1 });
}

fn demand_run(enabled: u8, des: i16, last: i32) -> (Vec<f32>, i32, i32) {
    let demand = Rc::new(Demand::default());
    let d = developer(1, 2);
    *d.source_demand.borrow_mut() = Some(demand.clone());
    d.set_demand_from_population_enabled(enabled);
    d.set_last_population_demand(last);
    displaced(&d, des, 100);
    step(&d, 19);
    let added = demand.added.borrow().clone();
    (added, d.last_population_demand(), d.map_update_state())
}

/// Behaviour: population living below the threshold becomes demand in proportion to the shortfall. Why: the original weights it by `(threshold - desirability) / 100` and adds the change to the source demand.
#[test]
fn population_below_threshold_feeds_the_source_demand() {
    assert_eq!(demand_run(1, 30, 0), (vec![50.0], 50, 20));
}

/// Behaviour: the shortfall weight never exceeds one. Why: the original caps the weight at 1.0.
#[test]
fn shortfall_weight_is_capped_at_one() {
    assert_eq!(demand_run(1, -100, 0), (vec![100.0], 100, 20));
}

/// Behaviour: turning the feature off withdraws the demand it had added. Why: the original computes a total of 0 when disabled and applies the difference from the last total.
#[test]
fn disabled_population_demand_is_withdrawn() {
    assert_eq!(demand_run(0, 30, 40), (vec![-40.0], 0, 20));
}

/// Behaviour: an unchanged total adds nothing to the demand. Why: the original only calls the demand when the total differs from the last one.
#[test]
fn unchanged_population_demand_is_not_re_added() {
    assert_eq!(demand_run(1, 30, 50), (vec![], 50, 20));
}

/// Builds the lists from one row of tracts with the given desirability values.
fn plan(
    values: &[i16],
    type_: i32,
    demands: &[(u32, f32)],
    stage_curves: Vec<ResponseCurve>,
    cities: (usize, usize),
) -> Rc<GrowthDeveloper> {
    let bds = Bds::new(1);
    let w = World::builder()
        .building_development_sim(bds)
        .demand_sim(Rc::new(Demands(demands.iter().copied().collect())))
        .neighbors_sim(Rc::new(Neighbors { connected: cities.0, all: cities.1 }))
        .build();
    let d = developer(1, 8);
    *d.building_development_sim.borrow_mut() = Some(ctx().building_development_sim());
    d.set_type_(type_);
    d.set_purpose(1);
    d.set_desirability_threshold(80);
    d.set_decline_threshold(50);
    *d.stage_curves_mut() = stage_curves;
    for (x, &v) in values.iter().enumerate() {
        let x = x.trunc::<i32>();
        working(&d).set_tract_value(x, 0, v);
        d.growth_list_mut().push(GrowthDeveloper_GrowthItem { x, z: 0, flag: 1 });
    }
    step(&d, 20);
    drop(w);
    d
}

fn xs(l: &[GrowthDeveloper_GrowthItem]) -> Vec<i32> {
    l.iter().map(|i| i.x).collect()
}

/// Behaviour: tracts at or above the threshold grow, best first, and the update ends. Why: the original sorts by desirability, erases the tracts below the threshold and resets the state to 0.
#[test]
fn growth_list_keeps_the_best_tracts_first() {
    let d = plan(&[90, 10, 120, 80, 79], 3, &[(0x4001, 0.0)], Vec::new(), (0, 0));
    assert_eq!(xs(&d.growth_list_ref()), vec![2, 0, 3]);
    assert_eq!(d.map_update_state(), 0);
}

/// Behaviour: tracts below the decline threshold are listed worst first. Why: the original walks the sorted list backwards and keeps the tracts below the threshold.
#[test]
fn decline_list_is_worst_first() {
    let d = plan(&[40, 90, -3, 49, 50], 3, &[(0x4001, 0.0)], Vec::new(), (0, 0));
    assert_eq!(xs(&d.decline_list_ref()), vec![2, 0, 3]);
}

fn stages(type_: i32, demands: &[(u32, f32)], cities: (usize, usize)) -> Vec<i32> {
    let c = vec![curve(&[(0.0, 50.0)]), curve(&[(0.0, 0.0), (1000.0, 1000.0)])];
    let d = plan(&[100, 99, 98, 97], type_, demands, c, cities);
    d.growth_list_ref().iter().map(|i| i.flag).collect()
}

/// Behaviour: the best tracts get the highest stage in the share the top curve gives; the rest step down. Why: the original compares each item's percentile with the running sum of stage curve outputs, starting at the last curve.
#[test]
fn stages_are_handed_out_by_percentile() {
    assert_eq!(stages(3, &[(0x4001, 50.0)], (0, 0)), vec![2, 2, 1, 1]);
}

/// Behaviour: residential demand adds half the neighbours' demand weighted by the connected share. Why: the original uses `D(0x3001) + connected / all * D(0x3301) / 2` when it beats `D(0x1001)`.
#[test]
fn residential_demand_includes_connected_neighbours() {
    assert_eq!(stages(1, &[(0x3001, 30.0), (0x3301, 40.0), (0x1001, 5.0)], (1, 2)), vec![2, 2, 1, 1]);
}

/// Behaviour: a stronger local demand replaces the regional one for residences. Why: the original takes the larger of the two.
#[test]
fn residential_demand_takes_the_larger_value() {
    assert_eq!(stages(1, &[(0x3001, 30.0), (0x3301, 40.0), (0x1001, 80.0)], (1, 2)), vec![2, 2, 2, 2]);
}

/// Behaviour: commercial demand has no local alternative and ignores the neighbour term when nothing is reachable. Why: the original skips the `0x3301` query when there are no reachable cities.
#[test]
fn commercial_demand_without_neighbours_is_the_base_demand() {
    assert_eq!(stages(2, &[(0x3001, 30.0)], (0, 0)), vec![2, 2, 1, 1]);
}
