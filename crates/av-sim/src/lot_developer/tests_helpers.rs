//! Pure helpers of the lot developer: rounding, foundation corner pick, identity, condition scan for states that need no services, and the flags a daily pass starts with.
use super::*;
use crate::lot::LotImpl;

/// Behaviour: the lot developer reports the simulator type id the game registers it under. Why: the simulator list looks simulators up by this number.
#[test]
fn simulator_type_id() {
    let d = LotDeveloper::new();
    assert_eq!(d.get_simulator_type(), 1_746_462_153);
}

/// Behaviour: the foundation altitude is the midpoint of the two corners that share the lot's front edge, for each facing. Why: the original averages corner[facing] and corner[facing + 1 mod 4].
#[test]
fn corner_pick_is_midpoint_of_front_corners() {
    let corners = [10.0f32, 20.0, 40.0, 100.0];
    assert_eq!(corner_pick_altitude(0, &corners), 15.0);
    assert_eq!(corner_pick_altitude(1, &corners), 30.0);
    assert_eq!(corner_pick_altitude(2, &corners), 70.0);
}

/// Behaviour: facing 3 wraps around to corner 0. Why: the original takes the next index modulo four.
#[test]
fn corner_pick_wraps_after_last_corner() {
    let corners = [10.0f32, 20.0, 40.0, 100.0];
    assert_eq!(corner_pick_altitude(3, &corners), 55.0);
}

/// Behaviour: the result does not depend on which front corner is higher. Why: the original adds half the difference to the lower corner.
#[test]
fn corner_pick_is_order_independent() {
    assert_eq!(corner_pick_altitude(0, &[8.0, 2.0, 0.0, 0.0]), 5.0);
    assert_eq!(corner_pick_altitude(0, &[2.0, 8.0, 0.0, 0.0]), 5.0);
}

/// Behaviour: equal front corners give that same altitude. Why: half of a zero difference is added to the corner height.
#[test]
fn corner_pick_flat_edge() {
    assert_eq!(corner_pick_altitude(1, &[0.0, 33.25, 33.25, 0.0]), 33.25);
}

/// Behaviour: the cell index of a coordinate rounds down, also for negative values. Why: the original uses a floor trick on the float bits.
#[test]
fn floor_magic_floors_negative_values() {
    assert_eq!(floor_magic(-0.25), -1);
    assert_eq!(floor_magic(-1.0), -1);
    assert_eq!(floor_magic(-1.5), -2);
}

/// Behaviour: whole numbers stay as they are and fractions drop. Why: the cell a point falls in is its floor.
#[test]
fn floor_magic_keeps_integers_and_drops_fractions() {
    assert_eq!(floor_magic(0.0), 0);
    assert_eq!(floor_magic(7.0), 7);
    assert_eq!(floor_magic(7.9), 7);
    assert_eq!(floor_magic(255.99), 255);
}

/// Behaviour: a lot that is neither livable nor abandoned keeps its condition. Why: the original scan returns the stored condition for every state other than 3 and 4.
#[test]
fn condition_is_kept_outside_states_three_and_four() {
    let d = LotDeveloper::new();
    let lot = LotImpl::new_default();
    for s in [0u8, 1, 2, 5, 6, 7] {
        lot.put_state(s);
        lot.put_condition(2);
        assert_eq!(d.test_condition(&*lot, 0, 0), 2, "state {s}");
    }
}

/// Behaviour: an abandoned lot with no recorded condition counts as condition 1. Why: the original promotes condition 0 to 1 before looking at how long it has been abandoned.
#[test]
fn abandoned_lot_with_zero_condition_becomes_one() {
    let d = LotDeveloper::new();
    let lot = LotImpl::new_default();
    lot.put_state(4);
    lot.put_condition(0);
    assert_eq!(d.test_condition(&*lot, 0, 0), 1);
}

/// Behaviour: a freshly abandoned lot keeps its condition while the day counter is under the limit. Why: the original only steps the condition once more days than the limit have passed.
#[test]
fn recently_abandoned_lot_keeps_condition() {
    let d = LotDeveloper::new();
    let lot = LotImpl::new_default();
    lot.put_state(4);
    lot.put_condition(3);
    assert_eq!(d.test_condition(&*lot, 0, 0), 3);
}

/// Behaviour: the condition scan ignores the lot's position. Why: the original does not use the coordinates.
#[test]
fn condition_scan_ignores_coordinates() {
    let d = LotDeveloper::new();
    let lot = LotImpl::new_default();
    lot.put_state(5);
    lot.put_condition(3);
    assert_eq!(d.test_condition(&*lot, 0, 0), d.test_condition(&*lot, 255, 255));
}

/// Behaviour: with no flora type ids the picker answers 0 without consulting any service. Why: the original returns 0 for an empty list.
#[test]
fn flora_pick_with_no_ids_is_zero() {
    let d = LotDeveloper::new();
    assert_eq!(d.pick_flora_type_for_lot(&[], &[0.0; 3]), 0);
}

/// A lot manager whose list is empty but which reports one lot, so a daily pass starts and ends at once.
struct OneLotCount(crate::safe_list::SafeList<framework::libcxx::ByAddress<Rc<dyn LotInterface>>>);
impl framework::Object for OneLotCount {}
impl av_testkit::api::FakeLotManager for OneLotCount {
    fn get_safe_lot_iterator(&self) -> Rc<SafeListIterator_Lot> {
        self.0.get_iterator()
    }
    fn get_lot_count(&self) -> i32 {
        1
    }
}

struct Day;
impl framework::Object for Day {}
impl av_testkit::api::FakeSimulatorInterface for Day {
    fn get_sim_date_number(&self) -> i32 {
        100
    }
}

/// Behaviour: starting a daily pass copies both "changed" flags, network and business unit, into the
/// pass flags and clears them, so a unit change made during one pass updates the travel designates of
/// the unit's members in the next pass. Why: the original copies the two adjacent byte flags with one
/// 16-bit move and clears both with one 16-bit store; a member that is not the unit's first lot then
/// gets the first as travel designate and stops making trips of its own.
#[test]
fn daily_pass_start_takes_the_unit_changed_flag() {
    let d = LotDeveloper::new();
    *d.lot_manager.borrow_mut() = Some(Rc::new(OneLotCount(crate::safe_list::SafeList::new())));
    ctx().set_simulator(Some(Rc::new(Day) as Rc<dyn SimulatorInterface>));
    d.set_network_changed_flag(0);
    d.set_unit_changed_flag(1);
    d.do_daily_simulation();
    ctx().set_simulator(None);
    assert_eq!(d.update_road_access_pass(), 0);
    assert_eq!(d.update_designates_pass(), 1);
    assert_eq!(d.unit_changed_flag(), 0);
}

/// Behaviour: before the simulator calibrates the limit timer (coefficient 1.0), the daily pass's
/// 5 ms timer gets a deadline 5 clock units after the clock read that starts it.
/// Why: `LotDeveloper::DoDailySimulation` builds its inline dynamic limit timer with a deadline
/// of `mach_absolute_time() + LimitTimer::sMillisecsToCyclesCoeff * 5.0f`, the process-wide
/// coefficient that starts at 1.0f and is only rewritten by the simulator's calibration (B0606).
#[test]
fn daily_pass_budget_uses_the_limit_timer_coefficient() {
    let _clock = crate::tests_limit_timer_clock::LimitTimerClock::install();
    let now = framework::clock::mach_absolute_time();
    let timer = VisitLotsTimer::start();
    assert_eq!(timer.deadline.wrapping_sub(now), 5);
}
