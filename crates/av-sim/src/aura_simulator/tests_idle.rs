//! The monthly idle state machine and the messages that drive it.

use super::tests_support::*;
use super::*;
use av_testkit::api::{
    FakeBudgetSimulatorInterface, FakeCrimeSimulatorInterface, FakeDepartmentBudgetInterface,
    FakeOrdinanceSimulatorInterface, FakeSimulatorInterface,
};
use av_testkit::{Msg, World};
use std::cell::Cell;

struct Ordinances(i32);
impl Object for Ordinances {}
impl FakeOrdinanceSimulatorInterface for Ordinances {
    fn get_cumulative_offset(&self, id: u32, _index: u32) -> i32 {
        assert_eq!(id, 0xaa5b_8407);
        self.0
    }
}

struct Dept(f32);
impl Object for Dept {}
impl FakeDepartmentBudgetInterface for Dept {
    fn get_funding_percentage(&self) -> Percentage {
        Percentage(self.0)
    }
}
struct Budget(f32);
impl Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    fn get_department_budget(&self, id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        (id == 0x8a42_60a6 || id == 5).then(|| Rc::new(Dept(self.0)) as Rc<dyn DepartmentBudgetInterface>)
    }
    fn get_tax_rate(&self, _i: i32) -> f32 {
        9.0
    }
}

struct Crime(Rc<dyn SimGridInterface<u8>>);
impl Object for Crime {}
impl FakeCrimeSimulatorInterface for Crime {
    fn get_crime_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        Some(self.0.clone())
    }
}

struct Date(Cell<i32>);
impl Object for Date {}
impl FakeSimulatorInterface for Date {
    fn get_sim_date_number(&self) -> i32 {
        self.0.get()
    }
}

fn blend(offset: i32, old: i8, cells: &[(usize, usize, i8)]) -> i8 {
    let _w = World::builder().ordinance_sim(Rc::new(Ordinances(offset))).build();
    let s = AuraSimulator::new();
    let fine = grid::<i8>(1, 4, -128);
    for &(x, z, v) in cells {
        put(&fine, x, z, v);
    }
    let coarse = grid::<i8>(4, 4, old);
    *s.grid_60.borrow_mut() = Some(fine);
    *s.grid_68.borrow_mut() = Some(coarse.clone());
    s.set_idle_state(14);
    s.do_idle(5);
    assert_eq!(s.idle_state(), 15);
    get(&coarse, 0, 0)
}

/// Behaviour: a fresh tract takes the average of its developed cells. Why: the original averages the cells that are not -128 with integer division and uses it directly when the old value is -128.
#[test]
fn new_tract_takes_the_average_of_developed_cells() {
    assert_eq!(blend(0, -128, &[(0, 0, 10), (3, 3, 21)]), 15);
}

/// Behaviour: a tract with nothing on it has no aura. Why: with no counted cell the original writes -128 even over an old value.
#[test]
fn undeveloped_tract_loses_its_aura() {
    assert_eq!(blend(7, 50, &[]), -128);
}

/// Behaviour: the long-term aura moves 40% of the way each month, rounding away from zero. Why: the original scales the step by 1 - 0.6 and rounds it down when negative and up when positive.
#[test]
fn aura_moves_part_of_the_way_each_month() {
    assert_eq!(blend(0, 0, &[(0, 0, 11)]), 5);
    assert_eq!(blend(0, 0, &[(0, 0, -11)]), -5);
    assert_eq!(blend(0, 100, &[(0, 0, 100)]), 100);
    assert_eq!(blend(0, 0, &[(0, 0, 1)]), 1);
}

/// Behaviour: ordinances shift the target aura, which stays within the byte range. Why: the original adds the cumulative offset to the average and clamps to -127..127.
#[test]
fn ordinance_offset_is_added_and_clamped() {
    assert_eq!(blend(6, -128, &[(0, 0, 10)]), 16);
    assert_eq!(blend(20, -128, &[(0, 0, 120)]), 127);
    assert_eq!(blend(-20, -128, &[(0, 0, -120)]), -127);
}

/// Behaviour: the park map is the park effects scaled by park funding. Why: the original assigns the source with the funding percentage of the park department.
#[test]
fn park_map_follows_park_funding() {
    let _w = World::builder().budget_sim(Rc::new(Budget(0.5))).build();
    let s = AuraSimulator::new();
    let src = grid::<i16>(4, 8, 40);
    put(&src, 1, 1, -40);
    let park = grid::<i16>(4, 8, 0);
    *s.grid_80.borrow_mut() = Some(src);
    *s.park_map.borrow_mut() = Some(park.clone());
    s.set_idle_state(2);
    s.do_idle(5);
    assert_eq!((get(&park, 0, 0), get(&park, 1, 1), s.idle_state()), (20, -40, 3));
}

/// Behaviour: the landmark map is the sum of every department's grid at its funding, one grid per step. Why: the original assigns the first grid, adds the next ones, and copies the sum to the landmark map after the last.
#[test]
fn landmark_map_sums_department_grids() {
    let _w = World::builder().budget_sim(Rc::new(Budget(0.5))).build();
    let s = AuraSimulator::new();
    let sum = grid::<i16>(4, 8, 999);
    let landmark = grid::<i16>(4, 8, 7);
    *s.grid_b0.borrow_mut() = Some(sum);
    *s.landmark_map.borrow_mut() = Some(landmark.clone());
    s.grid_map.borrow_mut().insert(0, Some(grid::<i16>(4, 8, 30)));
    s.grid_map.borrow_mut().insert(5, Some(grid::<i16>(4, 8, 20)));
    s.set_idle_state(3);
    s.do_idle(5);
    s.do_idle(5);
    assert_eq!((s.idle_state(), get(&landmark, 0, 0)), (3, 7), "not yet copied");
    s.do_idle(5);
    assert_eq!((s.idle_state(), get(&landmark, 0, 0)), (4, 40));
    assert_eq!(s.budget_map_key(), -1);
}

/// Behaviour: with no department grids the landmark step is skipped. Why: an empty map moves the original straight to the lot pass and leaves the landmark map alone.
#[test]
fn no_department_grids_skips_the_landmark_step() {
    let s = AuraSimulator::new();
    s.set_idle_state(3);
    s.do_idle(5);
    assert_eq!(s.idle_state(), 4);
}

/// Behaviour: an empty city ends the cycle at the lot pass. Why: the original clears the cell grid to -128 and goes idle when there are no lots.
#[test]
fn empty_city_goes_idle_at_the_lot_pass() {
    let _w = World::builder().lot_manager(Lots::new(Vec::new())).build();
    let s = AuraSimulator::new();
    let cells = grid::<i8>(1, 4, 33);
    *s.grid_60.borrow_mut() = Some(cells.clone());
    s.set_idle_state(4);
    s.do_idle(5);
    assert_eq!((s.idle_state(), get(&cells, 2, 2)), (0, -128));
}

/// Behaviour: each lot paints its base aura on its cells; where lots overlap the higher wins. Why: the original raises every cell of the lot's rectangle that is below the lot's aura, then moves on once the list ends.
#[test]
fn lots_paint_their_aura_on_their_cells() {
    set_base_auras(40, -10, 0);
    let lots = Lots::new(vec![
        Lot { pops: vec![(0x1010, 5)], rect: GridRect { x1: 1, y1: 1, x2: 2, y2: 2 }, ..Lot::default() },
        Lot { pops: vec![(0x1020, 5)], rect: GridRect { x1: 2, y1: 2, x2: 3, y2: 3 }, ..Lot::default() },
        Lot { building: false, rect: GridRect { x1: 0, y1: 0, x2: 0, y2: 0 }, ..Lot::default() },
    ]);
    let _w = World::builder().lot_manager(lots.clone()).build();
    let s = AuraSimulator::new();
    let cells = grid::<i8>(1, 4, -128);
    *s.grid_60.borrow_mut() = Some(cells.clone());
    *s.lot_iterator.borrow_mut() = Some(lots.list.get_iterator());
    s.set_idle_state(5);
    s.do_idle(1_000_000_000);
    assert_eq!(s.idle_state(), 6);
    assert_eq!((get(&cells, 1, 1), get(&cells, 2, 2), get(&cells, 3, 3)), (40, 40, -10));
    assert_eq!(get(&cells, 0, 0), -128);
}

/// Behaviour: without the park curve the cycle waits. Why: the original leaves the state unchanged when that curve is missing.
#[test]
fn missing_park_curve_stalls_the_cycle() {
    let s = AuraSimulator::new();
    s.set_idle_state(6);
    s.do_idle(5);
    assert_eq!(s.idle_state(), 6);
}

/// Behaviour: crime lowers the aura through its curve on every developed cell. Why: the original adds the curve of the unsigned crime value and skips cells without aura.
#[test]
fn crime_lowers_developed_cells() {
    let _w = World::builder().crime_sim(Rc::new(Crime(grid::<u8>(1, 4, 200)))).build();
    let s = AuraSimulator::new();
    let cells = grid::<i8>(1, 4, 50);
    put(&cells, 0, 0, -128);
    *s.grid_60.borrow_mut() = Some(cells.clone());
    s.st.borrow_mut().curve_180 = Some(Box::new(curve(&[(0.0, 0.0), (200.0, -80.0)])));
    s.set_idle_state(10);
    s.do_idle(5);
    assert_eq!((get(&cells, 1, 1), get(&cells, 0, 0), s.idle_state()), (-30, -128, 11));
}

/// Behaviour: the local effects grid is added as it is. Why: the original adds the signed bytes without a curve.
#[test]
fn local_effects_are_added_to_cells() {
    let s = AuraSimulator::new();
    let cells = grid::<i8>(1, 4, 10);
    put(&cells, 0, 0, -128);
    *s.grid_60.borrow_mut() = Some(cells.clone());
    *s.grid_78.borrow_mut() = Some(grid::<i8>(1, 4, -25));
    s.set_idle_state(13);
    s.do_idle(5);
    assert_eq!((get(&cells, 1, 1), get(&cells, 0, 0), s.idle_state()), (-15, -128, 14));
}

/// Behaviour: transient effects fade to 40% each month and the cycle announces its end. Why: the original multiplies each non-zero cell by 0.4, truncates toward zero, posts the end-of-cycle message and goes idle.
#[test]
fn transient_effects_decay_and_the_cycle_ends() {
    let w = World::builder().bus().build();
    let s = AuraSimulator::new();
    *s.ms2.borrow_mut() = Some(w.ms2());
    let t = grid::<i8>(4, 8, 0);
    put(&t, 0, 0, 10);
    put(&t, 0, 1, -9);
    put(&t, 1, 0, 1);
    *s.transient_aura_grid.borrow_mut() = Some(t.clone());
    s.set_value_d0(5);
    s.set_idle_state(17);
    s.do_idle(5);
    assert_eq!((get(&t, 0, 0), get(&t, 0, 1), get(&t, 1, 0)), (4, -3, 0));
    assert_eq!((s.idle_state(), s.value_d0()), (0, 0));
    assert_eq!(w.sent().iter().filter(|m| m.id == 0x2a09_b21a).count(), 1);
}

/// Behaviour: the monthly message starts a cycle only when none is running. Why: the original moves state 0 to 1 and ignores the message otherwise.
#[test]
fn monthly_message_starts_only_an_idle_simulator() {
    let s = AuraSimulator::new();
    let m = Msg::new().message(0x6695_6816);
    assert!(s.do_message_impl(&m));
    assert_eq!(s.idle_state(), 1);
    s.set_idle_state(9);
    assert!(s.do_message_impl(&m));
    assert_eq!(s.idle_state(), 9);
}

/// Behaviour: the daily message asks for more time while the cycle lags behind the days elapsed. Why: the original returns false when the state number is below the days since the cycle started.
#[test]
fn daily_message_reports_a_lagging_cycle() {
    let date = Rc::new(Date(Cell::new(100)));
    let _w = World::builder().simulator(date.clone()).build();
    let s = AuraSimulator::new();
    let m = Msg::new().message(0x6695_6814);
    assert!(s.do_message_impl(&m), "idle");
    s.set_idle_state(6);
    assert!(!s.do_message_impl(&m));
    date.0.set(6);
    assert!(s.do_message_impl(&m));
}

/// Behaviour: the cycle only starts once the simulator is initialized, and notes the start day. Why: state 1 of the original returns until initialized, then stores the date number.
#[test]
fn cycle_start_waits_for_init() {
    let _w = World::builder().simulator(Rc::new(Date(Cell::new(77)))).build();
    let s = AuraSimulator::new();
    s.set_idle_state(1);
    s.do_idle(5);
    assert_eq!(s.idle_state(), 1);
    s.set_initialized(true);
    s.do_idle(5);
    assert_eq!((s.idle_state(), s.start_sim_date()), (2, 77));
}

/// Behaviour: enacting an ordinance refreshes the aura offset at once. Why: the original re-reads the cumulative offset on that message.
#[test]
fn ordinance_message_refreshes_the_offset() {
    let _w = World::builder().ordinance_sim(Rc::new(Ordinances(-4))).build();
    let s = AuraSimulator::new();
    s.do_message_impl(&Msg::new().message((-1_027_566_252_i32).cast_unsigned()));
    assert_eq!(s.ordinance_offset(), -4);
}
