//! Storing records, the size limit, disposing a key and the messages the warehouse listens to.
use super::tests_support::*;
use super::*;

const K: u32 = 0x4a00_0001;

/// Behaviour: the first record of an unknown key creates the key with no size limit. Why: the key lookup inserts an empty history with maximum 0 when the key is absent, and Store then appends.
#[test]
fn store_creates_the_key_with_no_limit() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    assert!(r.wh.store_at(K, 42, d));
    assert_eq!(recs(&r.wh, K), vec![(d, 42)]);
    assert_eq!(max_of(&r.wh, K), 0);
}

/// Behaviour: a later day adds a new record. Why: Store appends whenever the current day is after the day of the last record.
#[test]
fn store_on_a_later_day_appends() {
    let r = rig(0);
    let d = jd(3, 4, 2001);
    put(&r.wh, K, &[(d, 1), (d + 1, 2), (d + 30, 3)]);
    assert_eq!(recs(&r.wh, K), vec![(d, 1), (d + 1, 2), (d + 30, 3)]);
}

/// Behaviour: storing twice on the same day keeps one record holding the newest value. Why: when the day is not after the last record's day, Store overwrites that record's value.
#[test]
fn store_on_the_same_day_overwrites_the_value() {
    let r = rig(0);
    let d = jd(3, 4, 2001);
    put(&r.wh, K, &[(d, 1), (d, 7)]);
    assert_eq!(recs(&r.wh, K), vec![(d, 7)]);
}

/// Behaviour: a day before the last record overwrites the last record's value and keeps its date. Why: Store only compares "today > last date"; anything else rewrites the last value.
#[test]
fn store_on_an_earlier_day_overwrites_the_last_value() {
    let r = rig(0);
    let d = jd(3, 4, 2001);
    put(&r.wh, K, &[(d, 1), (d + 5, 2)]);
    assert!(r.wh.store_at(K, 9, d + 2));
    assert_eq!(recs(&r.wh, K), vec![(d, 1), (d + 5, 9)]);
}

/// Behaviour: with a maximum size, the oldest record leaves when a new one arrives at the limit. Why: Store removes the first node when a maximum is set and the list has reached it, then appends.
#[test]
fn store_at_the_limit_drops_the_oldest_record() {
    let r = rig(0);
    let d = jd(6, 1, 1999);
    assert!(r.wh.set_size(K, 3));
    put(&r.wh, K, &[(d, 1), (d + 1, 2), (d + 2, 3), (d + 3, 4), (d + 4, 5)]);
    assert_eq!(recs(&r.wh, K), vec![(d + 2, 3), (d + 3, 4), (d + 4, 5)]);
}

/// Behaviour: below the limit nothing is dropped. Why: the oldest record is only removed when the size has reached the maximum.
#[test]
fn store_below_the_limit_keeps_every_record() {
    let r = rig(0);
    let d = jd(6, 1, 1999);
    assert!(r.wh.set_size(K, 5));
    put(&r.wh, K, &[(d, 1), (d + 1, 2), (d + 2, 3)]);
    assert_eq!(recs(&r.wh, K).len(), 3);
}

/// Behaviour: Store stamps the record with the simulator's current day number. Why: it reads the simulation date number and uses it as the new record's day.
#[test]
fn store_uses_the_simulation_day() {
    let d = jd(2, 3, 2003);
    let r = rig(d);
    assert!(r.wh.store(K, 11));
    r.sim.today.set(d + 1);
    assert!(r.wh.store(K, 12));
    assert_eq!(recs(&r.wh, K), vec![(d, 11), (d + 1, 12)]);
}

/// Behaviour: keys are independent series. Why: the warehouse keeps one history per key in a map.
#[test]
fn keys_keep_separate_series() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    put(&r.wh, 1, &[(d, 10)]);
    put(&r.wh, 2, &[(d, 20), (d + 1, 21)]);
    assert_eq!(recs(&r.wh, 1), vec![(d, 10)]);
    assert_eq!(recs(&r.wh, 2), vec![(d, 20), (d + 1, 21)]);
}

/// Behaviour: the key lookup inserts an empty history with maximum 0 for an unknown key. Why: `GetKeyVector` inserts a default entry when the search fails.
#[test]
fn key_vector_inserts_an_empty_history() {
    let mut map = BTreeMap::new();
    let h = HistoryWarehouse::get_key_vector(&mut map, 77).expect("inserted");
    assert!(h.list.is_empty());
    assert_eq!(h.max_len, 0);
    assert_eq!(map.len(), 1);
}

/// Behaviour: setting the size of an unknown key creates it and keeps the maximum. Why: `SetSize` goes through the same key lookup and then stores the maximum.
#[test]
fn set_size_creates_a_missing_key() {
    let r = rig(0);
    assert!(r.wh.set_size(K, 12));
    assert_eq!(max_of(&r.wh, K), 12);
    assert!(recs(&r.wh, K).is_empty());
}

/// Behaviour: lowering the maximum below the current size removes the oldest records. Why: `SetSize` walks forward from the first node until the remaining count equals the maximum and erases what it passed.
#[test]
fn set_size_trims_the_oldest_records() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    put(&r.wh, K, &[(d, 1), (d + 1, 2), (d + 2, 3), (d + 3, 4), (d + 4, 5)]);
    assert!(r.wh.set_size(K, 3));
    assert_eq!(recs(&r.wh, K), vec![(d + 2, 3), (d + 3, 4), (d + 4, 5)]);
}

/// Behaviour: a maximum equal to or above the size changes nothing but the limit. Why: `SetSize` returns right after storing the maximum when the size does not exceed it.
#[test]
fn set_size_at_or_above_the_size_keeps_everything() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    put(&r.wh, K, &[(d, 1), (d + 1, 2)]);
    assert!(r.wh.set_size(K, 2));
    assert!(r.wh.set_size(K, 10));
    assert_eq!(recs(&r.wh, K).len(), 2);
    assert_eq!(max_of(&r.wh, K), 10);
}

/// Behaviour: a zero or negative maximum is stored and removes nothing. Why: `SetSize` returns before trimming when the maximum is not positive.
#[test]
fn set_size_zero_or_negative_does_not_trim() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    put(&r.wh, K, &[(d, 1), (d + 1, 2), (d + 2, 3)]);
    assert!(r.wh.set_size(K, 0));
    assert_eq!(recs(&r.wh, K).len(), 3);
    assert!(r.wh.set_size(K, -4));
    assert_eq!(max_of(&r.wh, K), -4);
    assert_eq!(recs(&r.wh, K).len(), 3);
}

/// Behaviour: the interface's queue-length call is the same as setting the size. Why: `SetHistoryDataQueueLength` just calls `SetSize` and returns its result.
#[test]
fn queue_length_call_trims_like_set_size() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    put(&r.wh, K, &[(d, 1), (d + 1, 2), (d + 2, 3)]);
    assert!(HistoryWarehouseInterface::set_history_data_queue_length(&*r.wh, K, 1));
    assert_eq!(recs(&r.wh, K), vec![(d + 2, 3)]);
    assert_eq!(max_of(&r.wh, K), 1);
}

/// Behaviour: disposing a key empties its series but the key and its maximum stay. Why: Dispose(key) clears the list only; the map entry is not erased.
#[test]
fn dispose_clears_the_records_and_keeps_the_key() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    assert!(r.wh.set_size(K, 8));
    put(&r.wh, K, &[(d, 1), (d + 1, 2)]);
    assert!(HistoryWarehouseInterface::dispose(&*r.wh, K));
    assert!(recs(&r.wh, K).is_empty());
    assert_eq!(max_of(&r.wh, K), 8);
    assert!(r.wh.store_at(K, 3, d + 5));
    assert_eq!(recs(&r.wh, K), vec![(d + 5, 3)]);
}

/// Behaviour: disposing an unknown key fails and does not create it. Why: Dispose uses a plain lookup and returns false when the key is not in the map.
#[test]
fn dispose_unknown_key_fails() {
    let r = rig(0);
    assert!(!HistoryWarehouseInterface::dispose(&*r.wh, K));
    assert!(r.wh.inner.borrow().map.is_empty());
}

/// Behaviour: the record message stores the value at the simulator's day. Why: the message handler reads data1 as the key and data2 as the value and calls Store.
#[test]
fn record_message_stores_at_the_simulation_day() {
    let d = jd(5, 5, 2005);
    let r = rig(d);
    assert!(r.wh.do_message_impl(&msg(MSG_RECORD_HISTORY_DATA, u64::from(K), u64::from((-6i32).cast_unsigned()))));
    assert_eq!(recs(&r.wh, K), vec![(d, -6)]);
}

/// Behaviour: the queue-length message sets the size of the key in data1 to data2. Why: the handler forwards data1 and data2 to `SetSize`.
#[test]
fn queue_length_message_sets_the_size() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    put(&r.wh, K, &[(d, 1), (d + 1, 2), (d + 2, 3)]);
    assert!(r.wh.do_message_impl(&msg(MSG_SET_QUEUE_LENGTH, u64::from(K), 2)));
    assert_eq!(max_of(&r.wh, K), 2);
    assert_eq!(recs(&r.wh, K), vec![(d + 1, 2), (d + 2, 3)]);
}

/// Behaviour: a message of another type is accepted and ignored. Why: the handler's default case returns true without touching anything.
#[test]
fn unknown_message_is_ignored() {
    let r = rig(0);
    assert!(r.wh.do_message_impl(&msg(0x1234_5678, 1, 2)));
    assert!(r.wh.inner.borrow().map.is_empty());
    assert_eq!(r.wh.inner.borrow().state, 0);
}

/// Behaviour: the start-coalesce message moves an idle warehouse to the requested state. Why: the handler sets the phase to 1 only when it is 0.
#[test]
fn start_coalesce_requests_a_pass_when_idle() {
    let r = rig(0);
    assert!(r.wh.do_message_impl(&msg(MSG_START_COALESCE, 0, 0)));
    assert_eq!(r.wh.inner.borrow().state, 1);
}

/// Behaviour: the start-coalesce message does nothing while a pass is running. Why: the handler leaves a non-zero phase alone.
#[test]
fn start_coalesce_is_ignored_while_running() {
    let r = rig(0);
    r.wh.inner.borrow_mut().state = 2;
    assert!(r.wh.do_message_impl(&msg(MSG_START_COALESCE, 0, 0)));
    assert_eq!(r.wh.inner.borrow().state, 2);
}

/// Behaviour: the dump's view of the warehouse lists every key in key order with its record count
/// and its last record, and an emptied key with no record. Why: the original's histories are a map
/// by key of lists of (day, value) records; the last one is the list's back, the value a history
/// graph shows for today, and a disposed key stays in the map with an empty list.
#[test]
fn last_records_give_each_keys_count_and_last_record() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    put(&r.wh, 9, &[(d, 5)]);
    put(&r.wh, 2, &[(d, 20), (d + 1, 21), (d + 2, -3)]);
    put(&r.wh, 4, &[(d, 7)]);
    assert!(r.wh.dispose(4));
    assert_eq!(r.wh.last_records(), vec![(2, 3, Some((d + 2, -3))), (4, 0, None), (9, 1, Some((d, 5)))]);
}

/// Behaviour: `history_values` answers the exact values of a key's records dated in the range, both ends included,
/// oldest first, and nothing for an unknown key; monthly records of the current year keep their values after the
/// variable coalesce of a later month. Why: exists only in Avenue (community fix B0601 sums the budget's monthly
/// income and expense records of the year with it); the original's coalesce of the last ten years groups by month and
/// keeps each month's first record, so one record a month stays as it was.
#[test]
fn history_values_reads_a_date_range() {
    let r = rig(0);
    let months: Vec<Rec> = (1..=5u32).map(|m| (jd(m, 1, 2005), 100 * m.cast_signed())).collect();
    put(&r.wh, K, &months);
    assert_eq!(r.wh.history_values(K, jd(2, 1, 2005), jd(4, 1, 2005)), vec![200, 300, 400]);
    assert_eq!(r.wh.history_values(K, jd(2, 2, 2005), jd(5, 15, 2005)), vec![300, 400, 500]);
    assert!(r.wh.history_values(K + 1, 0, u32::MAX).is_empty());
    r.wh.variable_coalesce_at(K, 6, 2005);
    assert_eq!(r.wh.history_values(K, jd(2, 1, 2005), jd(6, 1, 2005)), vec![200, 300, 400, 500]);
}
