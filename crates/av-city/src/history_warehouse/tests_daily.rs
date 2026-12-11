//! The coalesce pass driven by the daily tick, and what a variable coalesce does to old records.
use super::tests_support::*;
use super::*;

const K: u32 = 0x4a00_0003;

/// Three records far older than 500 years before the simulation date.
fn ancient() -> [Rec; 3] {
    [(jd(3, 1, 1000), 1), (jd(4, 1, 1001), 2), (jd(5, 1, 1002), 3)]
}

fn start_pass(wh: &HistoryWarehouse) {
    assert!(wh.do_message_impl(&msg(MSG_START_COALESCE, 0, 0)));
}

fn daily(wh: &HistoryWarehouse) -> bool {
    wh.do_message_impl(&msg(MSG_DAILY, 0, 0))
}

/// Behaviour: records older than 500 years are removed except the newest of them. Why: `VariableCoalesce` first disposes the range from day 0 to January 1st of (year - 500), which keeps its last record.
#[test]
fn variable_coalesce_disposes_records_older_than_500_years() {
    let r = rig(jd(6, 15, 2000));
    let mut all = ancient().to_vec();
    all.push((jd(6, 1, 1999), 9));
    put(&r.wh, K, &all);
    r.wh.variable_coalesce(K);
    assert_eq!(recs(&r.wh, K), vec![(jd(5, 1, 1002), 3), (jd(6, 1, 1999), 9)]);
}

/// Behaviour: records between 100 and 50 years old are folded into one per year. Why: the second step coalesces from (year - 100) to (year - 50) by year.
#[test]
fn variable_coalesce_folds_records_50_to_100_years_old_by_year() {
    let r = rig(jd(6, 15, 2000));
    put(&r.wh, K, &[(jd(3, 5, 1910), 1), (jd(8, 1, 1910), 2), (jd(2, 2, 1920), 3), (jd(7, 7, 1930), 4)]);
    r.wh.variable_coalesce(K);
    assert_eq!(recs(&r.wh, K), vec![(jd(1, 1, 1910), 1), (jd(1, 1, 1920), 3), (jd(7, 7, 1930), 4)]);
}

/// Behaviour: the monthly range stops at the first of last month, which in January is December of the previous year. Why: `VariableCoalesce` builds the end date as month - 1 of the same year, or December of year - 1 when the month is 1; a record after that day is outside the range and so closes no group.
#[test]
fn variable_coalesce_in_january_ends_at_december_of_the_previous_year() {
    let r = rig(jd(1, 20, 2000));
    put(&r.wh, K, &[(jd(9, 5, 1999), 1), (jd(10, 5, 1999), 2), (jd(10, 20, 1999), 3), (jd(12, 15, 1999), 4)]);
    r.wh.variable_coalesce(K);
    assert_eq!(
        recs(&r.wh, K),
        vec![(jd(9, 1, 1999), 1), (jd(10, 5, 1999), 2), (jd(10, 20, 1999), 3), (jd(12, 15, 1999), 4)]
    );
}

/// Behaviour: with no pass requested the daily tick does nothing and reports success. Why: `DoDailySimulation` returns true at once when the phase is neither 1 nor 2.
#[test]
fn daily_tick_does_nothing_when_idle() {
    let r = rig(jd(6, 15, 2000));
    put(&r.wh, K, &ancient());
    assert!(daily(&r.wh));
    assert_eq!(recs(&r.wh, K).len(), 3);
    assert_eq!(r.wh.inner.borrow().state, 0);
}

/// Behaviour: a pass over one key coalesces it on the first tick, then ends on the next tick returning false. Why: each tick handles size / 365 + 1 keys and keeps the phase at 2; the tick that finds the map exhausted resets the phase to 0 and returns false.
#[test]
fn a_pass_over_one_key_takes_two_ticks() {
    let r = rig(jd(6, 15, 2000));
    put(&r.wh, K, &ancient());
    start_pass(&r.wh);
    assert!(daily(&r.wh));
    assert_eq!(recs(&r.wh, K), vec![(jd(5, 1, 1002), 3)]);
    assert_eq!(r.wh.inner.borrow().state, 2);
    assert!(!daily(&r.wh));
    assert_eq!(r.wh.inner.borrow().state, 0);
}

/// Behaviour: a key with a size limit is skipped by the pass. Why: only keys whose maximum is 0 are coalesced; limited queues are trimmed by Store instead.
#[test]
fn the_pass_skips_keys_with_a_size_limit() {
    let r = rig(jd(6, 15, 2000));
    put(&r.wh, K, &ancient());
    assert!(r.wh.set_size(K, 50));
    start_pass(&r.wh);
    assert!(!daily(&r.wh));
    assert_eq!(recs(&r.wh, K).len(), 3);
    assert_eq!(r.wh.inner.borrow().state, 0);
}

/// Behaviour: a pass over an empty warehouse ends at once and reports success. Why: `DoDailySimulation` resets the phase and returns true when the map has no keys.
#[test]
fn a_pass_over_an_empty_warehouse_ends_at_once() {
    let r = rig(jd(6, 15, 2000));
    start_pass(&r.wh);
    assert!(daily(&r.wh));
    assert_eq!(r.wh.inner.borrow().state, 0);
}

/// Behaviour: with 365 keys each tick coalesces two keys, in key order. Why: the per-tick budget is size / 365 + 1 keys, counted after the limit check, so size 365 allows two.
#[test]
fn a_big_warehouse_coalesces_two_keys_per_tick() {
    let r = rig(jd(6, 15, 2000));
    for k in 1..=365 {
        put(&r.wh, k, &ancient());
    }
    start_pass(&r.wh);
    assert!(daily(&r.wh));
    assert_eq!(recs(&r.wh, 1).len(), 1);
    assert_eq!(recs(&r.wh, 2).len(), 1);
    assert_eq!(recs(&r.wh, 3).len(), 3);
    assert!(daily(&r.wh));
    assert_eq!(recs(&r.wh, 3).len(), 1);
    assert_eq!(recs(&r.wh, 4).len(), 1);
    assert_eq!(recs(&r.wh, 5).len(), 3);
    assert_eq!(recs(&r.wh, 365).len(), 3);
}

/// Behaviour: the pass's 5 ms budget is measured in whole milliseconds of the tick counter: started
/// 0.1 ms into tick 1000, with the clock moving 0.1 ms per read, it stops after the iteration whose
/// read lands on tick 1005, so 49 of 100 size-limited keys are passed over, not 50.
/// Why: `HistoryWarehouse::DoDailySimulation` times the pass with a `Timer` in milliseconds,
/// whose `Start` and `GetElapsedTime` read `SDL_GetTicks` (milliseconds already truncated), and leaves
/// the loop once `GetElapsedTime` reaches 5 (B0488).
#[test]
fn the_pass_budget_counts_whole_ticks() {
    let r = rig(jd(6, 15, 2000));
    for key in 1..=100u32 {
        put(&r.wh, key, &[(jd(1, 1, 2000), 1)]);
        assert!(r.wh.set_size(key, 50));
    }
    start_pass(&r.wh);
    framework::clock::install_virtual(1000);
    let finished = {
        let _step = framework::clock::begin_step();
        daily(&r.wh)
    };
    framework::clock::uninstall_virtual();
    assert!(!finished);
    assert_eq!(r.wh.inner.borrow().iter, Some(50));
}
