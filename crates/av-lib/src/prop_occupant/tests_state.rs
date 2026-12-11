//! Unit tests of the plain prop occupant: position and bounding box, orientation clamp, type list, lot tag, timer bits and the random roll, the simulator date range, and the save record.

use super::*;
use av_testkit::{RamSegment, World};

/// A prop occupant seen as its own most-derived object: not initialized, no exemplar properties, and every state change recorded.
struct FakeProp {
    p: PropOccupant,
    states: RefCell<Vec<u32>>,
}

impl FakeProp {
    fn new() -> Self {
        Self { p: PropOccupant::new(), states: RefCell::new(Vec::new()) }
    }
}

impl PropOccupantVirtuals for FakeProp {
    fn is_initialized(&self) -> bool {
        false
    }
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        None
    }
    fn has_property(&self, _id: u32) -> bool {
        false
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        None
    }
    fn as_prop_face(&self) -> Option<Rc<dyn av_iface::PropOccupantInterface>> {
        None
    }
    fn set_state(&self, state: u32) {
        self.states.borrow_mut().push(state);
        self.p.state.set(state.trunc::<u8>());
    }
    fn get_prop_timer_state(&self, mask: PropOccupantPropTimerMask) -> bool {
        self.p.get_prop_timer_state(mask)
    }
    fn set_prop_timer_state(&self, mask: PropOccupantPropTimerMask, on: bool) {
        self.p.set_prop_timer_state(self, mask, on);
    }
}

const BIT_TIME: PropOccupantPropTimerMask = PropOccupantPropTimerMask(1);
const BIT_DATE: PropOccupantPropTimerMask = PropOccupantPropTimerMask(2);
const BIT_THIRD: PropOccupantPropTimerMask = PropOccupantPropTimerMask(4);
const BIT_FOURTH: PropOccupantPropTimerMask = PropOccupantPropTimerMask(8);

fn date(m: u32, d: u32, y: u32) -> Rc<SharedDate> {
    let g = SharedDate::new_rc(0);
    DateInterface::set_2(&*g, m, d, y);
    g
}

fn sim(g: &Rc<SharedDate>) -> impl FnOnce() -> Rc<dyn DateInterface> + use<> {
    let g = g.clone();
    move || g as Rc<dyn DateInterface>
}

fn with_box(p: &PropOccupant) {
    p.set_bounding_box(&[0.0, 5.0, 0.0], &[4.0, 8.0, 6.0]);
}

/// Whole days from `a` to `b`: dates are stored as julian day numbers, so the difference is the day count.
fn days_between(a: &SharedDate, b: &SharedDate) -> i64 {
    i64::from(b.day_number()) - i64::from(a.day_number())
}

/// Behaviour: a new prop starts with no tag, full random chance, no timers and state 0. Why: the constructor sets the lot tag to -1 and the random chance to 100 and zeroes the rest.
#[test]
fn a_new_prop_has_no_tag_full_chance_and_no_timers() {
    let p = PropOccupant::new();
    let mut tag = 77u32;
    assert!(!p.get_lot_tag(&mut tag));
    assert_eq!(tag, 77);
    assert_eq!(p.get_random_chance(), 100);
    assert_eq!(p.get_prop_timer_bitfield(), 0);
    assert_eq!(p.get_state(), 0);
    assert_eq!(p.get_prop_usage(), 0);
    assert_eq!(p.get_orientation(), 0);
}

/// Behaviour: the position is the bounding box centre in x and z and its floor in y. Why: the original averages the two x and two z corners and returns the minimum y.
#[test]
fn position_is_the_box_centre_over_its_floor() {
    let p = PropOccupant::new();
    with_box(&p);
    let mut out = [0.0f32; 3];
    p.get_position(&mut out);
    assert_eq!(out, [2.0, 5.0, 3.0]);
}

/// Behaviour: moving the prop keeps the size of its box. Why: the original recomputes both corners from the half extents and the height around the new position.
#[test]
fn set_position_moves_the_box_without_resizing_it() {
    let p = PropOccupant::new();
    with_box(&p);
    p.set_position(&[10.0, 1.0, 10.0]);
    let (mut lo, mut hi) = ([0.0f32; 3], [0.0f32; 3]);
    p.get_bounding_box(&mut lo, &mut hi);
    assert_eq!(lo, [8.0, 1.0, 7.0]);
    assert_eq!(hi, [12.0, 4.0, 13.0]);
}

/// Behaviour: setting the box and reading it back is lossless. Why: both calls copy the six floats unchanged.
#[test]
fn bounding_box_round_trips() {
    let p = PropOccupant::new();
    p.set_bounding_box(&[-1.5, 2.0, 3.25], &[9.0, 8.5, 7.75]);
    let (mut lo, mut hi) = ([0.0f32; 3], [0.0f32; 3]);
    p.get_bounding_box(&mut lo, &mut hi);
    assert_eq!((lo, hi), ([-1.5, 2.0, 3.25], [9.0, 8.5, 7.75]));
}

/// Behaviour: a negative orientation becomes 0. Why: the original takes the larger of the value and 0.
#[test]
fn negative_orientation_clamps_to_zero() {
    let p = PropOccupant::new();
    assert!(p.set_orientation(-5));
    assert_eq!(p.get_orientation(), 0);
}

/// Behaviour: orientations 0 to 3 are kept. Why: only values from 3 up are cut, so each valid facing is stored as given.
#[test]
fn valid_orientations_are_kept() {
    let p = PropOccupant::new();
    for o in 0..=3 {
        assert!(p.set_orientation(o));
        assert_eq!(p.get_orientation(), u32::try_from(o).unwrap());
    }
}

/// Behaviour: an orientation above 3 becomes 3. Why: the original replaces any value of 3 or more with 3.
#[test]
fn large_orientation_clamps_to_three() {
    let p = PropOccupant::new();
    assert!(p.set_orientation(9));
    assert_eq!(p.get_orientation(), 3);
    assert!(p.set_orientation(i32::MAX));
    assert_eq!(p.get_orientation(), 3);
}

/// Behaviour: the type list starts as just 0, and type 0 has index 0. Why: the list is created with one zero entry, so looking up 0 finds it first.
#[test]
fn type_list_starts_with_zero_and_finds_it() {
    reset_type_list();
    assert_eq!(type_list(), vec![0]);
    assert_eq!(get_prop_type_index(0), 0);
    assert_eq!(type_list(), vec![0]);
}

/// Behaviour: a new prop type is appended and gets the old length as its index; a known type keeps its index. Why: the original searches the list and pushes the type when it is missing.
#[test]
fn unknown_types_are_appended_and_known_types_reused() {
    reset_type_list();
    assert_eq!(get_prop_type_index(0x111), 1);
    assert_eq!(get_prop_type_index(0x222), 2);
    assert_eq!(get_prop_type_index(0x111), 1);
    assert_eq!(type_list(), vec![0, 0x111, 0x222]);
}

/// Behaviour: the prop type reads back through the list. Why: the prop stores only the list index and the getter looks the type up again.
#[test]
fn prop_type_round_trips_through_the_list() {
    reset_type_list();
    let p = PropOccupant::new();
    p.set_prop_type(0xabc);
    assert_eq!(p.get_prop_type(), 0xabc);
    assert_eq!(p.type_index.get(), 1);
    let q = PropOccupant::new();
    q.set_prop_type(0xabc);
    assert_eq!(q.type_index.get(), 1, "two props of one type share an index");
}

/// Behaviour: the lot tag is absent until set, and -1 counts as absent. Why: the getter returns false for the value -1 and the constructor stores -1.
#[test]
fn lot_tag_is_set_get_and_minus_one_means_none() {
    let p = PropOccupant::new();
    let mut tag = 0u32;
    p.set_lot_tag(7);
    assert!(p.get_lot_tag(&mut tag));
    assert_eq!(tag, 7);
    p.set_lot_tag(0);
    assert!(p.get_lot_tag(&mut tag), "0 is a real tag");
    assert_eq!(tag, 0);
    p.set_lot_tag(u32::MAX);
    assert!(!p.get_lot_tag(&mut tag));
}

/// Behaviour: usage and random chance are plain stored bytes. Why: their setters and getters just copy the byte.
#[test]
fn usage_and_random_chance_are_stored() {
    let p = PropOccupant::new();
    p.set_prop_usage(3);
    p.set_random_chance(42);
    assert_eq!(p.get_prop_usage(), 3);
    assert_eq!(p.get_random_chance(), 42);
}

/// Behaviour: the time-of-day range is stored in tenths of an hour. Why: the original multiplies both ends by 10 and truncates, and the getter divides by 10 again. A range with equal ends never reads the clock.
#[test]
fn time_of_day_range_is_kept_in_tenths_of_an_hour() {
    let f = FakeProp::new();
    f.p.set_time_of_day_range(&f, 2.5, 2.5);
    assert_eq!((f.p.time_start.get(), f.p.time_end.get()), (25, 25));
    let (mut s, mut e) = (0.0f32, 0.0f32);
    f.p.get_time_of_day_range(&mut s, &mut e);
    assert!((s - 2.5).abs() < 1e-5 && (e - 2.5).abs() < 1e-5);
}

/// Behaviour: the tenths are truncated, not rounded. Why: the original converts with a truncating float-to-int conversion, so 2.39 hours is stored as 23.
#[test]
fn time_of_day_range_truncates_the_tenths() {
    let f = FakeProp::new();
    f.p.set_time_of_day_range(&f, 2.39, 2.39);
    assert_eq!(f.p.time_start.get(), 23);
}

/// Behaviour: a range with a negative end only stores the bytes and leaves the timer bit alone. Why: the original updates the time-of-day timer only when both ends are 0 or more and different.
#[test]
fn an_invalid_time_range_does_not_touch_the_timer() {
    let f = FakeProp::new();
    f.p.set_time_of_day_range(&f, 3.0, -1.0);
    assert_eq!(f.p.time_start.get(), 30);
    assert_eq!(f.p.get_prop_timer_bitfield(), 0);
    f.p.set_time_of_day_range(&f, -1.0, 3.0);
    assert_eq!(f.p.get_prop_timer_bitfield(), 0);
}

struct Clock2222;
impl Object for Clock2222 {}
impl av_testkit::api::FakeTwentyFourHourClockInterface for Clock2222 {
    fn get_hour(&self) -> u32 {
        22
    }
    fn get_minute(&self) -> u32 {
        22
    }
}

/// Behaviour: a night prop (18.0-8.0) whose range is set at 22:22 gets its time-of-day bit off, so with the other three
/// bits on its timer bits read 0x0e and its state goes to 1. Why: when the range is set, the original tests only
/// `start <= now <= end` and does not handle a range that crosses midnight (only the prop developer's clock handler does).
/// In the 1y paused round trip the original creates its new night props after the clock reached 22:22, and saves them
/// with state 1 and timer bits 0x0e.
#[test]
fn a_midnight_range_set_at_night_starts_with_its_time_bit_off() {
    let _w = World::builder().hour_clock_24(Rc::new(Clock2222)).build();
    set_s_random(1);
    let f = FakeProp::new();
    for m in [BIT_DATE, BIT_THIRD, BIT_FOURTH] {
        f.p.set_prop_timer_state(&f, m, true);
    }
    f.p.state.set(1);
    f.p.set_time_of_day_range(&f, 18.0, 8.0);
    assert_eq!(f.p.get_prop_timer_bitfield(), 0x0e);
    assert_eq!(f.p.get_state(), 1);
    assert!(f.states.borrow().is_empty());
}

/// Behaviour: setting a timer bit reports back through the mask query. Why: the bits are one byte and the query tests the mask against it.
#[test]
fn timer_bits_set_and_clear_individually() {
    let f = FakeProp::new();
    f.p.set_prop_timer_state(&f, BIT_THIRD, true);
    assert!(f.p.get_prop_timer_state(BIT_THIRD));
    assert!(!f.p.get_prop_timer_state(BIT_TIME));
    assert_eq!(f.p.get_prop_timer_bitfield(), 4);
    f.p.set_prop_timer_state(&f, BIT_THIRD, false);
    assert_eq!(f.p.get_prop_timer_bitfield(), 0);
}

/// Behaviour: while fewer than four timer bits are set the state does not change. Why: the original only acts when the four low bits go from not all set to all set, or back.
#[test]
fn partial_timer_bits_never_change_the_state() {
    let f = FakeProp::new();
    for m in [BIT_TIME, BIT_DATE, BIT_THIRD] {
        f.p.set_prop_timer_state(&f, m, true);
    }
    assert!(f.states.borrow().is_empty());
}

/// Behaviour: when the fourth timer bit completes the set and the random chance is 100, the prop switches to state 0. Why: the roll is 0 to 99 and the state changes when it is below the chance, which 100 always satisfies.
#[test]
fn all_timers_on_with_full_chance_sets_state_zero() {
    set_s_random(1);
    let f = FakeProp::new();
    f.p.state.set(1);
    for m in [BIT_TIME, BIT_DATE, BIT_THIRD, BIT_FOURTH] {
        f.p.set_prop_timer_state(&f, m, true);
    }
    assert_eq!(*f.states.borrow(), vec![0]);
    assert_eq!(f.p.get_state(), 0);
}

/// Behaviour: with a random chance of 0 the prop never switches on when its timers complete. Why: the roll is never below 0, so the original returns without changing the state.
#[test]
fn all_timers_on_with_zero_chance_leaves_the_state() {
    set_s_random(1);
    let f = FakeProp::new();
    f.p.set_random_chance(0);
    f.p.state.set(1);
    for m in [BIT_TIME, BIT_DATE, BIT_THIRD, BIT_FOURTH] {
        f.p.set_prop_timer_state(&f, m, true);
    }
    assert!(f.states.borrow().is_empty());
    assert_eq!(f.p.get_state(), 1);
    assert_eq!(f.p.get_prop_timer_bitfield(), 0xf, "the bits are set even when the roll fails");
}

/// Behaviour: when a complete timer set breaks, the prop goes to state 1 whatever the chance. Why: the original makes that transition without a random roll.
#[test]
fn breaking_the_full_timer_set_sets_state_one() {
    set_s_random(1);
    let f = FakeProp::new();
    f.p.set_random_chance(0);
    f.p.timer_bits.set(0xf);
    f.p.set_prop_timer_state(&f, BIT_DATE, false);
    assert_eq!(*f.states.borrow(), vec![1]);
}

/// Behaviour: setting a bit that is already set, or clearing one that is already clear, does nothing. Why: the all-set test is the same before and after, so the original returns early.
#[test]
fn repeating_a_timer_change_is_silent() {
    let f = FakeProp::new();
    f.p.timer_bits.set(0xf);
    f.p.set_prop_timer_state(&f, BIT_TIME, true);
    assert!(f.states.borrow().is_empty());
    f.p.timer_bits.set(0);
    f.p.set_prop_timer_state(&f, BIT_TIME, false);
    assert!(f.states.borrow().is_empty());
}

/// Behaviour: bits above the low four do not count toward the complete set. Why: the original masks the bits with 0xf before comparing.
#[test]
fn high_timer_bits_do_not_complete_the_set() {
    let f = FakeProp::new();
    f.p.timer_bits.set(0xf0);
    f.p.set_prop_timer_state(&f, BIT_TIME, true);
    assert!(f.states.borrow().is_empty());
}

/// Behaviour: setting a new state stores it, and setting the same state again does nothing. Why: the original returns at once when the value is unchanged, and posts nothing for a prop that is not initialized.
#[test]
fn set_state_stores_the_value_when_not_initialized() {
    let f = FakeProp::new();
    f.p.set_state(&f, 5);
    assert_eq!(f.p.get_state(), 5);
    f.p.set_state(&f, 5);
    assert_eq!(f.p.get_state(), 5);
    assert!(f.states.borrow().is_empty(), "set_state itself does not go through the virtual setter");
}

/// Behaviour: the seed is the salt when the date is invalid. Why: the original keeps only the constant when the julian day is 0.
#[test]
fn random_seed_is_the_salt_for_an_invalid_date() {
    let tm = LocalTime { sec: 1, min: 2, hour: 3, mday: 40, mon: 0, year: 100 };
    assert_eq!(prop_occupant_random_seed(&tm, 12345), 0xac09_c2ec);
}

/// Behaviour: the seed counts seconds since the reference day plus the time of day, xored with the salt. Why: the original multiplies the day count by 86400, adds 3600 per hour, 60 per minute and the seconds, then xors.
#[test]
fn random_seed_counts_seconds_since_the_reference_day() {
    let tm = LocalTime { sec: 5, min: 2, hour: 1, mday: 10, mon: 5, year: 105 };
    let jday = JulianDate::to_jday(6, 10, 2005);
    assert_ne!(jday, 0);
    let seed = prop_occupant_random_seed(&tm, jday);
    assert_eq!(seed, (3600 + 120 + 5) ^ 0xac09_c2ec);
    let a_day_later = prop_occupant_random_seed(&tm, jday - 1);
    assert_eq!(a_day_later, (86_400 + 3600 + 120 + 5) ^ 0xac09_c2ec);
}

/// Behaviour: the module statics start with the sizes the game allocates. Why: the original initializer writes these fixed allocation sizes and a type list of one zero.
#[test]
fn statics_hold_the_fixed_allocation_sizes() {
    let tm = LocalTime { sec: 0, min: 0, hour: 0, mday: 40, mon: 0, year: 100 };
    let s = init_prop_occupant_statics(&tm, 0);
    assert_eq!(s.type_list, vec![0]);
    assert_eq!(s.prop_occupant_allocator, 0xa0);
    assert_eq!(s.terrain_decal_allocator, 0xe0);
    assert_eq!(s.visual_effect_allocator, 0xe8);
    assert_eq!(s.burnt_building_allocator, 0x128);
    assert_eq!(s.automata_controller_allocator, 0xe0);
}

/// Behaviour: a date range with period 0 does not exist, and asking for none does not read the simulator. Why: the original frees any range for period 0 and returns before it asks for the simulation date.
#[test]
fn period_zero_removes_the_date_range() {
    let f = FakeProp::new();
    let sim_day = date(6, 10, 2005);
    f.p.set_simulator_date_range_on(&f, 365, 3, 6, 20, sim(&sim_day));
    assert!(f.p.date_range.borrow().is_some());
    f.p.set_simulator_date_range_on(&f, 0, 3, 6, 20, || panic!("the simulation date is not read for period 0"));
    assert!(f.p.date_range.borrow().is_none());
    f.p.set_simulator_date_range_on(&f, 0, 3, 6, 20, || panic!("not read either when there was none"));
}

/// Behaviour: a range later this year starts on that day this year and ends after its duration. Why: the original sets the start from the month and day in the simulation year and only moves it a year ahead when it is before today.
#[test]
fn date_range_later_this_year_starts_this_year() {
    let f = FakeProp::new();
    let today = date(6, 10, 2005);
    f.p.set_simulator_date_range_on(&f, 365, 5, 6, 20, sim(&today));
    let r = f.p.date_range.borrow();
    let r = r.as_ref().unwrap();
    assert_eq!((r.period, r.duration), (365, 5));
    assert_eq!(r.start.mdy(), (6, 20, 2005));
    assert_eq!(days_between(&r.start, &r.end), 5);
    assert!(!f.p.get_prop_timer_state(BIT_DATE), "today is before the start");
}

/// Behaviour: a range whose day has passed starts next year. Why: the original compares the start with the simulation date and adds one to the year when it is earlier.
#[test]
fn date_range_already_past_starts_next_year() {
    let f = FakeProp::new();
    let today = date(6, 10, 2005);
    f.p.set_simulator_date_range_on(&f, 365, 5, 3, 1, sim(&today));
    let r = f.p.date_range.borrow();
    assert_eq!(r.as_ref().unwrap().start.mdy(), (3, 1, 2006));
    assert!(!f.p.get_prop_timer_state(BIT_DATE));
}

/// Behaviour: a duration of 0 is stored as 1. Why: the original replaces a zero duration with one day.
#[test]
fn zero_duration_becomes_one_day() {
    let f = FakeProp::new();
    let today = date(6, 10, 2005);
    f.p.set_simulator_date_range_on(&f, 365, 0, 6, 20, sim(&today));
    let r = f.p.date_range.borrow();
    let r = r.as_ref().unwrap();
    assert_eq!(r.duration, 1);
    assert_eq!(days_between(&r.start, &r.end), 1);
}

/// Behaviour: setting the range on its own start day turns the date timer bit on. Why: the original keeps this year's start when it is not before today, then sets bit 2 to whether today is at or after the start and at or before the end.
#[test]
fn set_on_the_start_day_turns_the_date_timer_on() {
    let f = FakeProp::new();
    let today = date(6, 20, 2005);
    f.p.set_simulator_date_range_on(&f, 365, 5, 6, 20, sim(&today));
    assert!(f.p.get_prop_timer_state(BIT_DATE));
}

/// Behaviour: setting the range a day after its start leaves the bit off, even though today is within the duration. Why: the original moves a start that is before today to next year before it tests the window, so today is never inside it.
#[test]
fn set_after_the_start_day_waits_for_next_year() {
    let f = FakeProp::new();
    let today = date(6, 21, 2005);
    f.p.set_simulator_date_range_on(&f, 365, 5, 6, 20, sim(&today));
    assert!(!f.p.get_prop_timer_state(BIT_DATE));
    assert_eq!(f.p.date_range.borrow().as_ref().unwrap().start.mdy(), (6, 20, 2006));
}

/// Behaviour: a tick with no date range does nothing. Why: the original returns when the range block is missing.
#[test]
fn tick_without_a_range_does_nothing() {
    let f = FakeProp::new();
    f.p.tick_simulator_date(&f, &*date(6, 20, 2005));
    assert_eq!(f.p.get_prop_timer_bitfield(), 0);
}

/// Behaviour: before the start day a tick changes nothing. Why: the original turns the bit on only when the date has reached the start.
#[test]
fn tick_before_the_start_changes_nothing() {
    let f = FakeProp::new();
    f.p.set_simulator_date_range_on(&f, 365, 3, 6, 20, sim(&date(6, 10, 2005)));
    f.p.tick_simulator_date(&f, &*date(6, 19, 2005));
    assert!(!f.p.get_prop_timer_state(BIT_DATE));
    assert_eq!(f.p.date_range.borrow().as_ref().unwrap().start.mdy(), (6, 20, 2005));
}

/// Behaviour: on the start day the timer turns on and a yearly range moves its start one year ahead. Why: the original adds one to the year for a 365 day period so the same month and day recurs.
#[test]
fn tick_on_the_start_day_turns_the_timer_on_and_moves_a_year() {
    let f = FakeProp::new();
    f.p.set_simulator_date_range_on(&f, 365, 3, 6, 20, sim(&date(6, 10, 2005)));
    f.p.tick_simulator_date(&f, &*date(6, 20, 2005));
    assert!(f.p.get_prop_timer_state(BIT_DATE));
    assert_eq!(f.p.date_range.borrow().as_ref().unwrap().start.mdy(), (6, 20, 2006));
}

/// Behaviour: a range with another period moves its start by that many days. Why: the original adds the period in days unless the period is exactly 365.
#[test]
fn tick_on_the_start_day_advances_other_periods_by_days() {
    let f = FakeProp::new();
    f.p.set_simulator_date_range_on(&f, 30, 3, 6, 20, sim(&date(6, 10, 2005)));
    let before = f.p.date_range.borrow().as_ref().unwrap().start.day_number();
    f.p.tick_simulator_date(&f, &*date(6, 20, 2005));
    let after = f.p.date_range.borrow().as_ref().unwrap().start.day_number();
    assert_eq!(after, before + 30);
}

/// Behaviour: while the window is open and its end is not reached, a tick keeps the timer on. Why: the original turns the bit off only when the date reaches the end.
#[test]
fn tick_inside_the_window_keeps_the_timer_on() {
    let f = FakeProp::new();
    f.p.set_simulator_date_range_on(&f, 365, 3, 6, 20, sim(&date(6, 10, 2005)));
    f.p.tick_simulator_date(&f, &*date(6, 20, 2005));
    f.p.tick_simulator_date(&f, &*date(6, 22, 2005));
    assert!(f.p.get_prop_timer_state(BIT_DATE));
}

/// Behaviour: on the end day the timer turns off and the end is set to the already advanced start plus the duration. Why: the original rebuilds the end from the start field, which the start-day tick already moved ahead.
#[test]
fn tick_on_the_end_day_turns_the_timer_off_and_rebuilds_the_end() {
    let f = FakeProp::new();
    f.p.set_simulator_date_range_on(&f, 365, 3, 6, 20, sim(&date(6, 10, 2005)));
    f.p.tick_simulator_date(&f, &*date(6, 20, 2005));
    f.p.tick_simulator_date(&f, &*date(6, 23, 2005));
    assert!(!f.p.get_prop_timer_state(BIT_DATE));
    let r = f.p.date_range.borrow();
    let r = r.as_ref().unwrap();
    assert_eq!(r.start.mdy(), (6, 20, 2006));
    assert_eq!(days_between(&r.start, &r.end), 3);
}

/// Behaviour: a date range and every other field survive a save and load. Why: the record holds the type, box, orientation, state, time range, date range, chance, usage, tag and timer bits, and reading maps them back.
#[test]
fn a_prop_survives_a_save_round_trip() {
    let _w = World::builder().bus().build();
    reset_type_list();
    let a = PropOccupantObject::new();
    a.prop.set_prop_type(0x5151);
    a.prop.set_bounding_box(&[1.0, 2.0, 3.0], &[4.0, 6.0, 9.0]);
    a.prop.set_orientation(2);
    a.prop.state.set(4);
    a.prop.set_time_of_day_range(&*a, 2.5, 2.5);
    a.prop.set_random_chance(40);
    a.prop.set_prop_usage(3);
    a.prop.set_lot_tag(9);
    a.prop.set_simulator_date_range_on(&*a, 365, 4, 6, 20, sim(&date(6, 10, 2005)));
    let seg = RamSegment::new();
    assert!(seg.write(&*a, 1, 2, 3));
    let rec = seg.record(1, 2, 3).unwrap();
    assert_eq!(&rec[..2], &[6, 0], "version 6");
    let b = PropOccupantObject::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert_eq!(b.prop.get_prop_type(), 0x5151);
    let (mut lo, mut hi) = ([0.0f32; 3], [0.0f32; 3]);
    b.prop.get_bounding_box(&mut lo, &mut hi);
    assert_eq!((lo, hi), ([1.0, 2.0, 3.0], [4.0, 6.0, 9.0]));
    assert_eq!(b.prop.get_orientation(), 2);
    assert_eq!(b.prop.get_state(), 4);
    assert_eq!((b.prop.time_start.get(), b.prop.time_end.get()), (25, 25));
    assert_eq!(b.prop.get_random_chance(), 40);
    assert_eq!(b.prop.get_prop_usage(), 3);
    let mut tag = 0u32;
    assert!(b.prop.get_lot_tag(&mut tag));
    assert_eq!(tag, 9);
    assert_eq!(b.prop.get_prop_timer_bitfield(), a.prop.get_prop_timer_bitfield());
    let guard = b.prop.date_range.borrow();
    let r = guard.as_ref().expect("the date range is read back");
    assert_eq!((r.period, r.duration), (365, 4));
    assert_eq!(r.start.mdy(), (6, 20, 2005));
    assert_eq!(days_between(&r.start, &r.end), 4);
    drop(guard);
    let seg2 = RamSegment::new();
    assert!(seg2.write(&*b, 1, 2, 3));
    assert_eq!(seg2.record(1, 2, 3).unwrap(), rec, "a second save is byte-identical");
}

/// Behaviour: a prop without a date range reads back without one, and the record ends with the lot tag and the timer bits. Why: the date flag is one byte and the range fields follow only when it is set.
#[test]
fn a_prop_without_a_date_range_round_trips_without_one() {
    let _w = World::builder().bus().build();
    let a = PropOccupantObject::new();
    a.prop.set_lot_tag(0x0102_0304);
    a.prop.timer_bits.set(0x5);
    let seg = RamSegment::new();
    assert!(seg.write(&*a, 1, 2, 3));
    let rec = seg.record(1, 2, 3).unwrap();
    assert_eq!(&rec[rec.len() - 5..], &[0x04, 0x03, 0x02, 0x01, 0x05]);
    let b = PropOccupantObject::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert!(b.prop.date_range.borrow().is_none());
    assert_eq!(b.prop.get_prop_timer_bitfield(), 5);
}

/// Behaviour: a record older than version 6 has no timer byte, and the prop loads with all four low timer bits on. Why: the original reads the timer bits only from version 6 on and otherwise stores 15.
#[test]
fn an_old_record_loads_with_all_timers_on() {
    let _w = World::builder().bus().build();
    let a = PropOccupantObject::new();
    a.prop.timer_bits.set(0x1);
    let seg = RamSegment::new();
    assert!(seg.write(&*a, 1, 2, 3));
    let mut rec = seg.record(1, 2, 3).unwrap();
    rec[0] = 5;
    rec.pop();
    seg.set_record(1, 2, 4, rec);
    let b = PropOccupantObject::new();
    assert!(seg.read(&*b, 1, 2, 4));
    assert_eq!(b.prop.get_prop_timer_bitfield(), 15);
}
