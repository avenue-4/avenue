//! Travel strategy adjustment, timer units and record layouts of the traffic simulator.
use super::*;

const SHUTTLE: [i32; 9] = [5, -5, 0, 5, 0, -5, 5, -5, 0];

fn strategies() -> [[u8; 3]; 4] {
    [[0, 0, 0], [80, 20, 0], [30, 0, 70], [10, 80, 10]]
}

/// Behaviour: an ordinance's nine numbers are added to the three wealth groups. Why: the original adds each group's three values to the matching strategy percentages.
#[test]
fn ordinance_adds_to_each_group() {
    let mut ts = strategies();
    apply_ordinance_travel_strategy(&mut ts, &SHUTTLE);
    assert_eq!(ts[1], [85, 15, 0]);
    assert_eq!(ts[2], [35, 0, 65]);
    assert_eq!(ts[3], [15, 75, 10]);
}

/// Behaviour: the first row (index 0) is never changed. Why: the ordinance loop only walks the three groups that follow it.
#[test]
fn ordinance_leaves_first_row_alone() {
    let mut ts = [[7, 8, 9], [80, 20, 0], [30, 0, 70], [10, 80, 10]];
    apply_ordinance_travel_strategy(&mut ts, &[50; 9]);
    assert_eq!(ts[0], [7, 8, 9]);
}

/// Behaviour: a sum above 100 stays at 100. Why: the original clamps each result to at most 100.
#[test]
fn ordinance_clamps_at_100() {
    let mut ts = strategies();
    apply_ordinance_travel_strategy(&mut ts, &[50; 9]);
    assert_eq!(ts[1], [100, 70, 50]);
    assert_eq!(ts[2], [80, 50, 100]);
    assert_eq!(ts[3], [60, 100, 60]);
}

/// Behaviour: a sum of exactly 100 stays 100. Why: the clamp applies from 100 up.
#[test]
fn ordinance_exact_100() {
    let mut ts = [[0; 3], [90, 0, 0], [0; 3], [0; 3]];
    apply_ordinance_travel_strategy(&mut ts, &[10, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(ts[1][0], 100);
}

/// Behaviour: a negative sum becomes 0. Why: the original raises negative results to 0 before storing the byte.
#[test]
fn ordinance_clamps_at_zero() {
    let mut ts = strategies();
    apply_ordinance_travel_strategy(&mut ts, &[-100; 9]);
    assert_eq!(ts[1], [0, 0, 0]);
    assert_eq!(ts[2], [0, 0, 0]);
    assert_eq!(ts[3], [0, 0, 0]);
}

/// Behaviour: a very large value cannot overflow the byte. Why: the sum is clamped to 100 before it is stored.
#[test]
fn ordinance_huge_values_clamp() {
    let mut ts = strategies();
    apply_ordinance_travel_strategy(&mut ts, &[i32::MAX - 255; 9]);
    assert_eq!(ts[1], [100, 100, 100]);
}

/// Behaviour: an empty list changes nothing. Why: PORT-ONLY safety divergence. The original reads exactly nine ints from the property with no bounds check (it would read past the end of a short list); the port treats missing values as 0 instead of reading garbage.
#[test]
fn ordinance_empty_list_is_noop() {
    let mut ts = strategies();
    apply_ordinance_travel_strategy(&mut ts, &[]);
    assert_eq!(ts, strategies());
}

/// Behaviour: a short list adjusts only the values it has. Why: PORT-ONLY safety divergence. The original reads nine ints with no bounds check, so a short list is undefined there; the port pads with 0.
#[test]
fn ordinance_short_list_pads_with_zero() {
    let mut ts = strategies();
    apply_ordinance_travel_strategy(&mut ts, &[5, -5]);
    assert_eq!(ts[1], [85, 15, 0]);
    assert_eq!(ts[2], strategies()[2]);
    assert_eq!(ts[3], strategies()[3]);
}

/// Behaviour: values past the ninth are ignored. Why: only three groups of three are read.
#[test]
fn ordinance_extra_values_ignored() {
    let mut ts = strategies();
    let mut l = SHUTTLE.to_vec();
    l.extend([40, 40, 40]);
    apply_ordinance_travel_strategy(&mut ts, &l);
    let mut want = strategies();
    apply_ordinance_travel_strategy(&mut want, &SHUTTLE);
    assert_eq!(ts, want);
}

/// Behaviour: two ordinances add up. Why: each enacted ordinance is applied in turn on the running percentages.
#[test]
fn ordinance_effects_accumulate() {
    let mut ts = strategies();
    apply_ordinance_travel_strategy(&mut ts, &SHUTTLE);
    apply_ordinance_travel_strategy(&mut ts, &SHUTTLE);
    assert_eq!(ts[1], [90, 10, 0]);
    assert_eq!(ts[3], [20, 70, 10]);
}

/// Behaviour: with no rule, no ordinance has a fallback adjustment, Carpool Incentive included. Why: the original's `UpdateTravelStrategies` only adds the ordinance's own 0x8a612fee property, which the Carpool exemplar lacks, so it changes nothing.
#[test]
fn no_rule_no_fallback_adjustment() {
    let _rules = crate::extension::test_support::rules(framework::extension::rules::RuleSet::default());
    assert_eq!(ordinance_travel_fallback_strategy(0), None);
    assert_eq!(ordinance_travel_fallback_strategy(0xa2bf_1de5), None);
    assert_eq!(ordinance_travel_fallback_strategy(ORDINANCE_CARPOOL_INCENTIVE), None);
}

/// Behaviour: a fallback table with two ordinances answers each with its own strategy, and every other ordinance with none. Why: the rule `ordinance_travel_strategy_fallback` is a table over any ordinance.
#[test]
fn a_fallback_table_answers_each_ordinance() {
    use framework::extension::rules::{OrdinanceTravelFallback, RuleSet};
    let table = vec![
        OrdinanceTravelFallback { ordinance: ORDINANCE_CARPOOL_INCENTIVE, strategy: SHUTTLE },
        OrdinanceTravelFallback { ordinance: 7, strategy: [1; 9] },
    ];
    let _rules = crate::extension::test_support::rules(RuleSet {
        ordinance_travel_strategy_fallback: table,
        ..RuleSet::default()
    });
    assert_eq!(ordinance_travel_fallback_strategy(ORDINANCE_CARPOOL_INCENTIVE), Some(SHUTTLE));
    assert_eq!(ordinance_travel_fallback_strategy(7), Some([1; 9]));
    assert_eq!(ordinance_travel_fallback_strategy(0xa2bf_1de5), None);
}

/// Behaviour: a new timer is stopped with nothing accumulated. Why: it starts at tick 0 with no elapsed time.
#[test]
fn timer_new_is_stopped_and_zero() {
    let t = TimerSlot::new(4);
    assert_eq!((t.units, t.start, t.elapsed), (4, 0, 0));
    assert_eq!(t.get_elapsed_time(), 0);
}

/// Behaviour: a stopped timer in milliseconds returns its accumulated time. Why: unit 4 is milliseconds.
#[test]
fn timer_unit_milliseconds() {
    let t = TimerSlot { units: 4, start: 0, elapsed: 120_000 };
    assert_eq!(t.get_elapsed_time(), 120_000);
}

/// Behaviour: unit 3 multiplies the milliseconds by 1000. Why: it counts microseconds.
#[test]
fn timer_unit_microseconds() {
    let t = TimerSlot { units: 3, start: 0, elapsed: 120 };
    assert_eq!(t.get_elapsed_time(), 120_000);
}

/// Behaviour: unit 5 divides by 1000, unit 6 by 60000. Why: they count seconds and minutes, rounding down.
#[test]
fn timer_unit_seconds_and_minutes() {
    let s = TimerSlot { units: 5, start: 0, elapsed: 120_999 };
    assert_eq!(s.get_elapsed_time(), 120);
    let m = TimerSlot { units: 6, start: 0, elapsed: 179_999 };
    assert_eq!(m.get_elapsed_time(), 2);
}

/// Behaviour: an unknown unit reads as 0. Why: the original only knows units 3 to 6.
#[test]
fn timer_unknown_unit_is_zero() {
    for u in [0, 1, 2, 7, 99] {
        let t = TimerSlot { units: u, start: 0, elapsed: 5_000 };
        assert_eq!(t.get_elapsed_time(), 0, "unit {u}");
    }
}

/// Behaviour: the microsecond result is cut to 32 bits. Why: the original returns an unsigned int.
#[test]
fn timer_result_truncates_to_32_bits() {
    let t = TimerSlot { units: 3, start: 0, elapsed: 5_000_000 };
    assert_eq!(t.get_elapsed_time(), 705_032_704);
}

/// Behaviour: changing the unit clears the start and the accumulated time. Why: the original resets both when the unit is set.
#[test]
fn timer_set_units_resets() {
    let mut t = TimerSlot { units: 4, start: 99, elapsed: 500 };
    t.set_units(5);
    assert_eq!((t.units, t.start, t.elapsed), (5, 0, 0));
}

/// Behaviour: a cell path record is 0x2e bytes and the array holds one per cell of the 256 by 256 map. Why: the original allocates 65536 records of 0x2e bytes.
#[test]
fn cell_path_record_layout() {
    assert_eq!(std::mem::size_of::<CellPathRecord>(), 0x2e);
    assert_eq!(CELL_PATH_RECORD_COUNT, 256 * 256);
}

/// Behaviour: a fresh record has no connections, all edge transitions open and clear flags. Why: the original writes 0x12 zero bytes, then 0x12 bytes of 0xff, then zeros.
#[test]
fn cell_path_record_initial_values() {
    let r = CellPathRecord::INIT;
    assert_eq!(r.connection_masks, [0; 9]);
    assert_eq!(r.edge_transitions, [0xffff; 9]);
    assert_eq!(r.prior_bits, [0; 8]);
    assert_eq!((r.flags, r.byte_2d), (0, 0));
}

/// Behaviour: a default boundary iterator is all zeros. Why: it is only filled in on initialisation or load.
#[test]
fn boundary_iterator_default_is_zero() {
    let b = BoundaryIterator::default();
    assert_eq!((b.state, b.byte_1, b.cur_x, b.cur_z, b.step), (0, 0, 0, 0, 0));
}
