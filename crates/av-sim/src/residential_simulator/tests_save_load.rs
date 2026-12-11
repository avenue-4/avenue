//! Save and load of the residential simulator through an in-memory segment: the record layout,
//! the round trip of the state, the per-version differences and the fix-ups applied on load.
use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_RESIDENTIAL_SIMULATOR, 0, 1);

fn saved(s: &ResidentialSimulator) -> Rc<RamSegment> {
    let seg = RamSegment::new();
    assert!(seg.write(s, KEY.0, KEY.1, KEY.2), "Write answers true");
    seg
}

fn loaded(seg: &RamSegment) -> Rc<ResidentialSimulator> {
    let b = ResidentialSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2), "Read answers true");
    b
}

/// Saves `s`, then rewrites the record's version to `version` and drops `cut` bytes from its end,
/// as an older game version's save would look, and loads it into a fresh simulator.
fn loaded_as_version(s: &ResidentialSimulator, version: u16, cut: usize) -> Rc<ResidentialSimulator> {
    let seg = saved(s);
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    rec[..2].copy_from_slice(&version.to_le_bytes());
    rec.truncate(rec.len() - cut);
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    loaded(&seg)
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

fn busy() -> Rc<ResidentialSimulator> {
    let s = ResidentialSimulator::new();
    s.set_population(54_321);
    s.set_new_population(77);
    s.set_daily_state(7);
    s.set_dirty_flag(0);
    s.set_proximity_tract_size(2);
    s.set_population_tract_size(8);
    s.set_quality_tract_size(16);
    s.set_age_sum(0x0123_4567_89ab);
    s.set_global_auto_budget_for_schools(true);
    s.set_global_auto_budget_for_hospitals(false);
    {
        let mut d = s.health.borrow_mut();
        d.base_efficiency = 0.55;
        d.max_funding = 1.5;
        d.flat_efficiency = 0.125;
        d.strike_max_days = 12;
        d.strike_end_threshold = Percentage(0.75);
        d.on_strike = true;
        d.strike_start_day = 300;
        d.default_funding = 0.3;
        d.value_94 = 80.0;
        d.strike_message_type = 0x077a_ccd2;
    }
    {
        let mut d = s.school.borrow_mut();
        d.base_efficiency = 0.45;
        d.max_funding = 1.25;
        d.flat_efficiency = 0.375;
        d.strike_max_days = 4;
        d.strike_end_threshold = Percentage(0.5);
        d.on_strike = false;
        d.strike_start_day = 0;
        d.default_funding = 0.2;
        d.value_94 = 90.0;
        d.strike_message_type = 0x077a_ccd0;
    }
    s
}

/// Behaviour: the record starts with the version 7 as a 16-bit number, followed by the proximity
/// tract size. Why: the original writes version 7 first, then the first tract size as a signed int.
#[test]
fn the_record_starts_with_version_7() {
    let s = ResidentialSimulator::new();
    let rec = saved(&s).record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[..2], &7u16.to_le_bytes());
    assert_eq!(&rec[2..6], &1i32.to_le_bytes());
}

/// Behaviour: the record ends with the two auto-budget bytes (schools, hospitals) and, before them,
/// the 32-bit new-population counter. Why: the original writes the two flags last.
#[test]
fn the_record_ends_with_the_two_auto_budget_bytes() {
    let s = busy();
    let rec = saved(&s).record(KEY.0, KEY.1, KEY.2).unwrap();
    let n = rec.len();
    assert_eq!(&rec[n - 2..], &[1, 0]);
    assert_eq!(&rec[n - 6..n - 2], &77i32.to_le_bytes());
}

/// Behaviour: the counters and tract sizes survive a save and a load. Why: the original writes and
/// reads each of them in the same order.
#[test]
fn counters_survive_a_round_trip() {
    let b = loaded(&saved(&busy()));
    assert_eq!(b.population(), 54_321);
    assert_eq!(b.new_population(), 77);
    assert_eq!(b.proximity_tract_size(), 2);
    assert_eq!(b.population_tract_size(), 8);
    assert_eq!(b.quality_tract_size(), 16);
    assert_eq!(b.age_sum(), 0x0123_4567_89ab);
    assert_eq!(b.daily_state(), 7);
}

/// Behaviour: the two global auto-budget switches survive a save and a load, in every combination.
/// Why: version 7 stores one byte for each.
#[test]
fn auto_budget_switches_survive_a_round_trip() {
    for (sch, hos) in [(false, false), (true, false), (false, true), (true, true)] {
        let s = ResidentialSimulator::new();
        s.set_global_auto_budget_for_schools(sch);
        s.set_global_auto_budget_for_hospitals(hos);
        let b = loaded(&saved(&s));
        assert_eq!(b.get_global_auto_budget_for_schools(), sch);
        assert_eq!(b.get_global_auto_budget_for_hospitals(), hos);
    }
}

/// Behaviour: both department records survive a save and a load with every field, including a
/// strike in progress and its start day. Why: a reloaded city must keep a running strike.
#[test]
fn department_records_survive_a_round_trip() {
    let b = loaded(&saved(&busy()));
    for (got, want) in [(&b.health, &busy().health), (&b.school, &busy().school)] {
        let (g, w) = (got.borrow(), want.borrow());
        assert_eq!(g.base_efficiency, w.base_efficiency);
        assert_eq!(g.max_funding, w.max_funding);
        assert_eq!(g.flat_efficiency, w.flat_efficiency);
        assert_eq!(g.strike_max_days, w.strike_max_days);
        assert_eq!(g.strike_end_threshold.0, w.strike_end_threshold.0);
        assert_eq!(g.on_strike, w.on_strike);
        assert_eq!(g.strike_start_day, w.strike_start_day);
        assert_eq!(g.default_funding, w.default_funding);
        assert_eq!(g.value_94, w.value_94);
        assert_eq!(g.strike_message_type, w.strike_message_type);
    }
    assert!(b.health_is_on_strike());
    assert!(!b.school_is_on_strike());
}

/// Behaviour: the "dirty" byte is written as 1 when the simulator is dirty, and otherwise as 1 only
/// if the daily state is not 10: a clean simulator at state 10 stays clean after a reload, any
/// other state reloads dirty. Why: the original computes that byte this way.
#[test]
fn the_dirty_byte_is_derived_from_the_daily_state() {
    let s = ResidentialSimulator::new();
    s.set_dirty_flag(1);
    s.set_daily_state(10);
    assert_eq!(loaded(&saved(&s)).dirty_flag(), 1);
    s.set_dirty_flag(0);
    assert_eq!(loaded(&saved(&s)).dirty_flag(), 0);
    s.set_daily_state(9);
    assert_eq!(loaded(&saved(&s)).dirty_flag(), 1);
}

/// Behaviour: a daily state of 1, 2 or 3 in the save is moved ahead by 12 on load (13, 14, 15); other
/// states stay. Why: the original restarts those early steps of the daily cycle at later ones.
#[test]
fn early_daily_states_are_moved_ahead_on_load() {
    for (saved_state, expected) in [(0u32, 0u32), (1, 13), (2, 14), (3, 15), (4, 4), (5, 5), (10, 10), (15, 15)] {
        let s = ResidentialSimulator::new();
        s.set_daily_state(saved_state);
        assert_eq!(loaded(&saved(&s)).daily_state(), expected, "saved state {saved_state}");
    }
}

/// Behaviour: loading marks the population tunables as stale and the state as initialised. Why: the
/// original clears the "tunables read" flag so they are read again, and sets the initialised byte.
#[test]
fn loading_marks_the_tunables_stale() {
    let s = ResidentialSimulator::new();
    let b = ResidentialSimulator::new();
    b.set_population_tunables_read(true);
    let seg = saved(&s);
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(!b.population_tunables_read());
    assert_eq!(b.state_initialized(), 1);
}

/// Behaviour: a simulator with no grids loads back with no grids and the fixed-size tables intact.
/// Why: the original writes a null object for each missing grid and the length of each table.
#[test]
fn missing_grids_stay_missing() {
    let b = loaded(&saved(&ResidentialSimulator::new()));
    assert!(b.get_average_age_map().is_none());
    assert!(b.get_school_average_grade_map().is_none());
    assert!(b.population_grids[0].borrow().is_none());
    assert!(b.eq_grids[2].borrow().is_none());
    assert_eq!(b.grids_a8.borrow().len(), 7);
    assert_eq!(b.grids_c0.borrow().len(), 3);
    assert_eq!(b.occupant_lists_318.borrow().len(), 7);
    assert_eq!(b.occupant_lists_330.borrow().len(), 3);
}

/// Behaviour: write, read and write again gives the same bytes. Why: the save must be stable
/// across a reload.
#[test]
fn write_read_write_is_stable() {
    let a = busy();
    let seg1 = saved(&a);
    let b = loaded(&seg1);
    let seg2 = saved(&b);
    assert_eq!(seg2.records(), seg1.records());
}

/// Behaviour: the scanning iterator position is saved and restored. Why: from version 3 on, the
/// original stores the iterator so the daily scan continues where it stopped.
#[test]
fn the_scanning_iterator_is_restored() {
    let a = ResidentialSimulator::new();
    let mut it = a.scan();
    it.byte_0 = 1;
    it.value_4 = 5;
    it.value_8 = 9;
    a.set_scan(it);
    let b = loaded(&saved(&a));
    let got = b.scan();
    assert_eq!((got.byte_0, got.value_4, got.value_8, got.value_c), (1, 5, 9, 1));
}

/// Behaviour: in a version 6 save the two auto-budget switches do not exist: they load as off. Why:
/// the original reads them only from version 7 on and otherwise clears them.
#[test]
fn version_6_has_no_auto_budget_switches() {
    let a = busy();
    a.set_global_auto_budget_for_hospitals(true);
    let b = loaded_as_version(&a, 6, 2);
    assert!(!b.get_global_auto_budget_for_schools());
    assert!(!b.get_global_auto_budget_for_hospitals());
    assert_eq!(b.new_population(), 77, "the new-population counter exists from version 4");
    assert_eq!(b.age_sum(), 0x0123_4567_89ab);
}

/// Behaviour: version 6 department values are stored as fractions already, like version 7's. Why:
/// the original scales by 0.01 only below version 5 (and the end threshold below version 6).
#[test]
fn version_6_keeps_fractions_as_stored() {
    let b = loaded_as_version(&busy(), 6, 2);
    let h = b.health.borrow();
    assert_eq!(h.base_efficiency, 0.55);
    assert_eq!(h.max_funding, 1.5);
    assert_eq!(h.strike_end_threshold.0, 0.75);
    assert_eq!(h.default_funding, 0.3);
}

/// Behaviour: in a version 5 save the strike end threshold is a percentage (scaled by 0.01 on load)
/// while the other values are already fractions. Why: the original stores the threshold as a
/// fraction only from version 6.
#[test]
fn version_5_threshold_is_a_percentage() {
    let a = busy();
    a.health.borrow_mut().strike_end_threshold = Percentage(90.0);
    let b = loaded_as_version(&a, 5, 2);
    let h = b.health.borrow();
    assert!(close(h.strike_end_threshold.0, 0.9));
    assert_eq!(h.base_efficiency, 0.55);
    assert_eq!(h.default_funding, 0.3);
}

/// Behaviour: in a version 4 save the efficiency, funding and threshold values are percentages and
/// are scaled by 0.01 on load; the strike length, flag and day, and the 94 value are not. Why: the
/// original scales those values for versions below 5 (and the threshold below 6).
#[test]
fn version_4_department_values_are_percentages() {
    let a = busy();
    {
        let mut d = a.health.borrow_mut();
        d.base_efficiency = 60.0;
        d.max_funding = 120.0;
        d.flat_efficiency = 20.0;
        d.strike_end_threshold = Percentage(90.0);
        d.default_funding = 25.0;
    }
    let b = loaded_as_version(&a, 4, 2);
    let h = b.health.borrow();
    assert!(close(h.base_efficiency, 0.6));
    assert!(close(h.max_funding, 1.2));
    assert!(close(h.flat_efficiency, 0.2));
    assert!(close(h.strike_end_threshold.0, 0.9));
    assert!(close(h.default_funding, 0.25));
    assert_eq!(h.strike_max_days, 12);
    assert!(h.on_strike);
    assert_eq!(h.strike_start_day, 300);
    assert_eq!(h.value_94, 80.0);
    assert!(!b.get_global_auto_budget_for_schools());
}

/// Behaviour: an old save (version 2) restarts the scan, has no age sum or new-population counter,
/// and moves daily state 4 to 11. Why: the original resets the iterator to the origin, zeroes those
/// fields and maps state 4 to state 11 when loading a version below 3.
#[test]
fn version_2_restarts_the_scan_and_the_daily_state() {
    let a = busy();
    a.set_daily_state(4);
    let b = ResidentialSimulator::new();
    let mut it = b.scan();
    it.byte_0 = 3;
    it.value_4 = 6;
    it.value_8 = 8;
    b.set_scan(it);
    b.set_age_sum(99);
    b.set_new_population(99);
    let seg = saved(&a);
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    rec[..2].copy_from_slice(&2u16.to_le_bytes());
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    let got = b.scan();
    assert_eq!((got.byte_0, got.value_4, got.value_8), (0, 0, 0));
    assert_eq!(b.age_sum(), 0);
    assert_eq!(b.new_population(), 0);
    assert_eq!(b.daily_state(), 11);
    assert_eq!(b.population(), 54_321);
}

fn load_record(rec: Vec<u8>) -> (bool, Rc<ResidentialSimulator>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = ResidentialSimulator::new();
    let ok = seg.read(&*b, KEY.0, KEY.1, KEY.2);
    (ok, b)
}

/// A fresh simulator's record cut at the vector count that `grow` increments, followed by `count` and nothing else.
fn cut_at_count(grow: impl Fn(&ResidentialSimulator), count: u32) -> Vec<u8> {
    let plain = saved(&ResidentialSimulator::new()).record(KEY.0, KEY.1, KEY.2).unwrap();
    let s = ResidentialSimulator::new();
    grow(&s);
    let grown = saved(&s).record(KEY.0, KEY.1, KEY.2).unwrap();
    let at = plain.iter().zip(&grown).position(|(a, b)| a != b).expect("the count differs");
    let mut rec = plain[..at].to_vec();
    rec.extend_from_slice(&count.to_le_bytes());
    rec
}

/// Behaviour: a grade-map count the record cannot supply fails the load without sizing the vector from it. Why: the original writes one map per counted element, so such a count is a broken record.
#[test]
fn grade_map_count_past_the_record_fails_without_allocating() {
    let rec = cut_at_count(|s| s.grids_a8.borrow_mut().push(None), 100_000);
    let (ok, b) = load_record(rec);
    assert!(!ok);
    assert!(b.grids_a8.borrow().len() < 100);
}

/// Behaviour: a count of occupant lists the record cannot supply fails the load without sizing the vector from it. Why: the original writes one list per counted element, so such a count is a broken record.
#[test]
fn occupant_list_vector_count_past_the_record_fails_without_allocating() {
    let rec = cut_at_count(|s| s.occupant_lists_318.borrow_mut().push(Vec::new()), 100_000);
    let (ok, b) = load_record(rec);
    assert!(!ok);
    assert!(b.occupant_lists_318.borrow().len() < 100);
}

/// Behaviour: an occupant list count above 9,999,999 fails the load. Why: no save holds such a list, so the record is broken.
#[test]
fn refused_occupant_list_count_fails_the_load() {
    let mut rec = saved(&ResidentialSimulator::new()).record(KEY.0, KEY.1, KEY.2).unwrap();
    // The last list's count is followed by the scanning iterator (29 bytes), the age sum, the new population and two flags.
    let at = rec.len() - 47;
    rec[at..at + 4].copy_from_slice(&10_000_000u32.to_le_bytes());
    assert!(!load_record(rec).0);
}

/// Behaviour: a record cut short in its last field fails the load. Why: the original writes the hospital auto-budget byte last, so a record without it is broken.
#[test]
fn record_cut_in_the_last_field_fails_the_load() {
    let mut rec = saved(&busy()).record(KEY.0, KEY.1, KEY.2).unwrap();
    rec.pop();
    let (ok, b) = load_record(rec);
    assert!(!ok);
    assert_ne!(b.state_initialized(), 1);
}

/// Behaviour: loading an old save leaves the global auto-budget switches off even when the simulator
/// had them on. Why: the original clears them for every version below 7.
#[test]
fn old_saves_turn_the_switches_off() {
    let a = busy();
    let seg = saved(&a);
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    rec[..2].copy_from_slice(&2u16.to_le_bytes());
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = ResidentialSimulator::new();
    b.set_global_auto_budget_for_schools(true);
    b.set_global_auto_budget_for_hospitals(true);
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(!b.get_global_auto_budget_for_schools());
    assert!(!b.get_global_auto_budget_for_hospitals());
}
