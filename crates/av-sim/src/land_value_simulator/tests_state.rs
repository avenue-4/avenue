//! Tests of the land value simulator's state: the messages that make it recompute, the idle state machine, the values it hands out, its timer and its save record.
use super::*;
use ::av_lib::sim_grid::{SimGrid, SimGridCity};
use av_testkit::RamSegment;

/// A 32x32-cell city of 16 m cells: a grid of tract size 4 has 8x8 tracts.
struct TestCity;
impl SimGridCity for TestCity {
    fn cell_count_x(&self) -> i32 {
        32
    }
    fn cell_count_z(&self) -> i32 {
        32
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

fn grid_u8() -> Rc<dyn SimGridInterface<u8>> {
    let g = SimGrid::<u8>::new();
    g.set_tract_size_on(4, &TestCity);
    g
}

/// A simulator with its three u8 maps and its tract iterator, as `Init` leaves them (no services).
fn sim() -> Rc<LandValueSimulator> {
    let s = LandValueSimulator::new();
    *s.intrinsic_land_value_map.borrow_mut() = Some(grid_u8());
    *s.total_land_value_map.borrow_mut() = Some(grid_u8());
    *s.work_map.borrow_mut() = Some(grid_u8());
    let mut it = TractIterator::new();
    it.set_extent(8, 8);
    *s.tract_iter.borrow_mut() = Some(it);
    s
}

fn send(s: &LandValueSimulator, t: u32) -> bool {
    s.do_message_typed(t, &|| 5)
}

// ---- messages ----

/// Behaviour: an occupant being added or removed, a zone change, a terrain edit or a changed rectangle each mark the land values as out of date. Why: the original sets its dirty byte for these five message types.
#[test]
fn city_changes_mark_the_values_dirty() {
    for t in [MSG_OCCUPANT_INSERTED, MSG_OCCUPANT_REMOVED, MSG_0X07699455, MSG_0X278E6003, MSG_0X678E6E3A] {
        let s = sim();
        assert!(!s.dirty());
        assert!(send(&s, t), "DoMessage always answers true");
        assert!(s.dirty(), "message {t:#x}");
    }
}

/// Behaviour: other messages change nothing and are still answered with true. Why: the original returns 1 for every type it does not know, including ones with the high bit set.
#[test]
fn unknown_messages_are_ignored() {
    for t in [0, 0x1234_5678, 0x7fff_ffff, 0xffff_0000, 0x8000_0000] {
        let s = sim();
        assert!(send(&s, t));
        assert!(!s.dirty(), "message {t:#x}");
        assert_eq!(s.state(), 0);
    }
}

/// Behaviour: the month tick restarts a finished and out-of-date calculation. Why: on message 0x66956816 the original clears the dirty byte and goes back to state 0, but only when the byte is set and the state is 9.
#[test]
fn month_tick_restarts_a_finished_dirty_calculation() {
    let s = sim();
    s.put_dirty(true);
    s.put_state(9);
    assert!(send(&s, MSG_SIM_0X66956816));
    assert!(!s.dirty());
    assert_eq!(s.state(), 0);
}

/// Behaviour: the month tick leaves an unfinished calculation alone. Why: the restart needs state 9; in any other state the original returns without touching anything.
#[test]
fn month_tick_does_not_interrupt_a_running_calculation() {
    let s = sim();
    s.put_dirty(true);
    s.put_state(8);
    assert!(send(&s, MSG_SIM_0X66956816));
    assert!(s.dirty());
    assert_eq!(s.state(), 8);
}

/// Behaviour: the month tick leaves a finished, clean calculation alone. Why: without the dirty byte the original returns before resetting the state.
#[test]
fn month_tick_keeps_a_clean_result() {
    let s = sim();
    s.put_state(9);
    assert!(send(&s, MSG_SIM_0X66956816));
    assert_eq!(s.state(), 9);
}

/// Behaviour: the daily tick does five milliseconds of work: from state 0 it restarts the iterator and moves to state 1. Why: on message 0x66956814 the original calls `DoIdle(5)`.
#[test]
fn daily_tick_runs_the_idle_step() {
    let s = sim();
    assert!(send(&s, MSG_SIM_0X66956814));
    assert_eq!(s.state(), 1);
}

/// Behaviour: the idle message runs the idle step too, with the time budget from its third data word. Why: the original reads that word and passes it to `DoIdle`.
#[test]
fn idle_message_runs_the_idle_step() {
    let s = sim();
    assert!(send(&s, MSG_SIM_0X6695681A));
    assert_eq!(s.state(), 1);
}

/// Behaviour: a finished calculation does nothing on later idle messages. Why: state 9 falls in the default branch of the switch.
#[test]
fn idle_in_the_final_state_does_nothing() {
    let s = sim();
    s.put_state(9);
    s.do_idle(5);
    assert_eq!(s.state(), 9);
    assert_eq!(s.sum(), 0);
    assert_eq!(s.count(), 0);
}

// ---- the idle state machine ----

/// Behaviour: state 0 restarts the iterator over the tracts and goes to state 1. Why: the original puts the iterator back at (0, 0) in state 0, and sets the state to 1.
#[test]
fn state_zero_restarts_the_iterator() {
    let s = sim();
    {
        let mut it = s.tract_iter.borrow_mut();
        let it = it.as_mut().unwrap();
        it.x = 5;
        it.z = 6;
        it.state = 2;
    }
    s.do_idle(5);
    assert_eq!(s.state(), 1);
    let it = s.tract_iter.borrow().unwrap();
    assert_eq!((it.x, it.z, it.state), (0, 0, 0));
}

/// Behaviour: state 6 copies the intrinsic map into the working map and goes on to the developers in state 7. Why: the original assigns the grid data of the intrinsic map to the working one, when they differ, and points the developer cursor at the first one.
#[test]
fn state_six_copies_intrinsic_into_work() {
    let s = sim();
    s.intrinsic().set_tract_value(1, 2, 77);
    s.intrinsic().set_tract_value(7, 7, 9);
    s.put_state(6);
    s.do_idle(5);
    assert_eq!(s.state(), 7);
    assert_eq!(s.work().get_tract_value(1, 2), 77);
    assert_eq!(s.work().get_tract_value(7, 7), 9);
    assert_eq!(s.developer_cursor(), None, "no developers are registered");
}

/// Behaviour: with no developer left, state 7 makes the total map a copy of the working map, restarts the iterator and zeroes the sums. Why: once the cursor is at the end, the original assigns the working data to the total map, resets the iterator and the sum and count, and moves to state 8.
#[test]
fn state_seven_without_developers_publishes_the_total() {
    let s = sim();
    s.work().set_tract_value(3, 4, 123);
    s.put_sum(55);
    s.put_count(66);
    s.put_state(7);
    s.do_idle(5);
    assert_eq!(s.state(), 8);
    assert_eq!(s.total().get_tract_value(3, 4), 123);
    assert_eq!((s.sum(), s.count()), (0, 0));
    assert_eq!(s.tract_iter.borrow().unwrap().state, 0);
}

/// Behaviour: the copy in state 7 leaves the working map as it was and the two maps independent afterwards. Why: the data is assigned by value, so a later change of the working map does not reach the published total.
#[test]
fn published_total_is_independent_of_the_working_map() {
    let s = sim();
    s.work().set_tract_value(0, 0, 10);
    s.put_state(7);
    s.do_idle(5);
    s.work().set_tract_value(0, 0, 99);
    assert_eq!(s.total().get_tract_value(0, 0), 10);
}

/// Behaviour: with no altitude curve loaded, state 4 skips the altitude effect, restarts the iterator and goes to state 6. Why: the original checks the curve pointer first in every pass and leaves for state 6 when it is null.
/// The pass runs on a frozen virtual clock: with the uncalibrated coefficient of 1.0 the 1000 ms budget is 1000
/// clock units, which on the real clock is 1 µs on Linux and Windows (nanoseconds) and the first check would end it.
#[test]
fn state_four_without_a_curve_goes_to_state_six() {
    let _clock = crate::tests_limit_timer_clock::LimitTimerClock::install();
    let s = sim();
    s.work().set_tract_value(2, 2, 40);
    s.intrinsic().set_tract_value(2, 2, 7);
    s.put_state(4);
    s.tract_iter.borrow_mut().as_mut().unwrap().state = 2;
    s.do_idle(1000);
    assert_eq!(s.state(), 6);
    assert_eq!(s.tract_iter.borrow().unwrap().state, 0);
    assert_eq!(s.intrinsic().get_tract_value(2, 2), 7, "nothing was written");
}

/// Behaviour: when no tract has land and zone, state 3 runs a second pass that counts every tract with land. Why: with a count of 0 and `includeUnzoned` clear, the original restarts the iterator, zeroes the sums and the histogram, sets the flag and stays in state 3.
/// Like the state 4 test, the pass runs on a frozen virtual clock so the 1000 ms budget does not run out on a
/// nanosecond real clock before the walk reaches the end of the rectangle.
#[test]
fn state_three_with_no_counted_tract_starts_the_unzoned_pass() {
    let _clock = crate::tests_limit_timer_clock::LimitTimerClock::install();
    let s = sim();
    s.altitude_histogram.borrow_mut().extend([4, 5, 6]);
    s.put_sum(9);
    s.put_state(3);
    {
        let mut it = s.tract_iter.borrow_mut();
        let it = it.as_mut().unwrap();
        it.rect.x1 = 1; // the origin is outside, so the restart ends the walk at once
        it.state = 2;
    }
    s.do_idle(1000);
    assert_eq!(s.state(), 3);
    assert!(s.include_unzoned());
    assert_eq!((s.sum(), s.count()), (0, 0));
    assert_eq!(*s.altitude_histogram.borrow(), vec![0, 0, 0]);
    assert_eq!(s.average_altitude(), 0.0);
}

// ---- the values it gives out ----

/// Behaviour: the land value of a cell is the total map's value for its tract. Why: `GetLandValue` reads the total map at the cell.
#[test]
fn land_value_reads_the_total_map() {
    let s = sim();
    s.total().set_tract_value(1, 1, 120);
    assert_eq!(s.get_land_value(4, 4), 120);
    assert_eq!(s.get_land_value(7, 7), 120, "same tract");
    assert_eq!(s.get_land_value(8, 4), 0);
}

/// Behaviour: a value below the first limit is type 1, from the first limit up to the second is type 2, and from the second up is type 3. Why: the original compares with `<` against the two tuned limits.
#[test]
fn land_value_type_uses_the_two_limits() {
    let s = sim();
    s.put_type_threshold_low(100);
    s.put_type_threshold_high(200);
    for (v, ty) in [(0u8, 1), (99, 1), (100, 2), (199, 2), (200, 3), (255, 3)] {
        s.total().set_tract_value(0, 0, v);
        assert_eq!(s.get_land_value_type(0, 0), ty, "value {v}");
    }
}

/// Behaviour: the accessors return the maps and the figures the simulation stored. Why: the original getters return the member pointers and values.
#[test]
fn accessors_return_the_stored_maps_and_figures() {
    let s = sim();
    s.put_average_land_value(142);
    s.put_mode_altitude(33.5);
    assert_eq!(s.get_average_land_value(), 142);
    assert_eq!(s.get_mode_altitude(), 33.5);
    assert!(Rc::ptr_eq(&s.get_intrinsic_land_value_map().unwrap(), &s.intrinsic()));
    assert!(Rc::ptr_eq(&s.get_total_land_value_map().unwrap(), &s.total()));
    assert!(s.get_slope_map().is_none());
}

/// Behaviour: the class id is `0xe990c18e`. Why: the saved game finds the simulator again by it; the interface answers it as a signed number.
#[test]
fn class_id_is_the_saved_one() {
    let s = LandValueSimulator::new();
    assert_eq!(LandValueSimulatorInterface::get_gzclsid(&*s), 0xe990_c18eu32.cast_signed());
    assert_eq!(Serializable::get_gzclsid(&*s), 0xe990_c18e);
}

// ---- the dynamic limit timer ----

/// Behaviour: a short run leaves the check cadence alone. Why: below 0x400 steps the original timer's destructor does nothing.
#[test]
fn timer_with_few_steps_changes_nothing() {
    let mut h = [1024u32, 7];
    dynamic_limit_timer_dtor(0x3ff, &mut h);
    assert_eq!(h, [1024, 7]);
}

/// Behaviour: after sixteen long runs the clock is read twice as often. Why: from 0x5400 steps the trend counts up; on reaching 16 it resets and the cadence is halved if it is at least 2.
#[test]
fn timer_checks_the_clock_more_often_after_sixteen_long_runs() {
    let mut h = [1024u32, 14];
    dynamic_limit_timer_dtor(0x5400, &mut h);
    assert_eq!(h, [1024, 15]);
    dynamic_limit_timer_dtor(0x5400, &mut h);
    assert_eq!(h, [512, 0]);
    let mut h = [1u32, 15];
    dynamic_limit_timer_dtor(0x9000, &mut h);
    assert_eq!(h, [1, 0], "a cadence of 1 is not halved");
}

/// Behaviour: after four short runs the clock is read half as often, up to a cadence of 0x400. Why: from 0x400 up to 0x13ff steps the trend counts down; at -4 it resets and the cadence doubles if it is at most 0x3ff.
#[test]
fn timer_checks_the_clock_less_often_after_four_short_runs() {
    let mut h = [512u32, (-3i32).cast_unsigned()];
    dynamic_limit_timer_dtor(0x400, &mut h);
    assert_eq!(h, [1024, 0]);
    let mut h = [1024u32, (-3i32).cast_unsigned()];
    dynamic_limit_timer_dtor(0x13ff, &mut h);
    assert_eq!(h, [1024, 0], "a cadence above 0x3ff is not doubled");
    let mut h = [512u32, (-2i32).cast_unsigned()];
    dynamic_limit_timer_dtor(0x500, &mut h);
    assert_eq!(h, [512, (-3i32).cast_unsigned()]);
}

/// Behaviour: a run of a middle length leaves everything alone. Why: between 0x1400 and 0x53ff steps neither branch of the destructor applies.
#[test]
fn timer_with_a_middle_run_changes_nothing() {
    let mut h = [1024u32, 5];
    dynamic_limit_timer_dtor(0x2000, &mut h);
    assert_eq!(h, [1024, 5]);
}

// ---- the save record ----

const KEY: (u32, u32, u32) = (0xe990_c18e, 0, 1);

fn tail(seg: &RamSegment) -> Vec<u8> {
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    rec[rec.len() - 6..].to_vec()
}

/// Behaviour: a record begins with version 1 and ends with the dirty byte, the average land value and the average altitude. Why: the original writes the version as 16 bits, the three maps, then those three values.
#[test]
fn write_has_the_documented_layout() {
    let seg = RamSegment::new();
    let s = LandValueSimulator::new();
    s.put_state(9);
    s.put_average_land_value(77);
    s.put_average_altitude(12.5);
    assert!(seg.write(&*s, KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[..2], &1u16.to_le_bytes());
    let mut want = vec![0u8, 77];
    want.extend(12.5f32.to_le_bytes());
    assert_eq!(tail(&seg), want);
}

/// Behaviour: the saved dirty byte is 1 when the values are out of date or the calculation has not finished. Why: the original writes 1 when the dirty byte is set, otherwise `state != 9`; so a half-done run is redone after a reload.
#[test]
fn saved_dirty_byte_covers_unfinished_runs() {
    for (dirty, state, want) in [(false, 9, 0u8), (true, 9, 1), (false, 8, 1), (false, 0, 1), (true, 3, 1)] {
        let seg = RamSegment::new();
        let s = LandValueSimulator::new();
        s.put_dirty(dirty);
        s.put_state(state);
        assert!(seg.write(&*s, KEY.0, KEY.1, KEY.2));
        assert_eq!(tail(&seg)[0], want, "dirty {dirty}, state {state}");
    }
}

/// Behaviour: a Write followed by a Read gives back the dirty flag, the average land value and the average altitude. Why: a reloaded city shows the same average land value and recomputes if the saved values were stale.
#[test]
fn write_then_read_restores_the_stored_figures() {
    let seg = RamSegment::new();
    let a = LandValueSimulator::new();
    a.put_state(5);
    a.put_average_land_value(201);
    a.put_average_altitude(-3.25);
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let b = LandValueSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.dirty());
    assert_eq!(b.average_land_value(), 201);
    assert_eq!(b.average_altitude(), -3.25);
}

/// Behaviour: a record of any version but 1 is refused. Why: the original returns false when the version it reads is not 1.
#[test]
fn read_refuses_other_versions() {
    for v in [0u16, 2, 3] {
        let seg = RamSegment::new();
        seg.set_record(KEY.0, KEY.1, KEY.2, v.to_le_bytes().to_vec());
        let b = LandValueSimulator::new();
        b.put_average_land_value(9);
        assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2), "version {v}");
        assert_eq!(b.average_land_value(), 9);
    }
}

/// Behaviour: write, read, write gives the same bytes. Why: the record holds no hidden state.
#[test]
fn write_read_write_is_stable() {
    let seg = RamSegment::new();
    let a = LandValueSimulator::new();
    a.put_average_land_value(3);
    a.put_average_altitude(1.5);
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let b = LandValueSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    let seg2 = RamSegment::new();
    assert!(seg2.write(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(seg2.records(), seg.records());
}
