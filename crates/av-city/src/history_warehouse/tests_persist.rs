//! The saved form of the warehouse: the exact bytes written, the round trip, and how the reader
//! treats old versions, repeated keys and out-of-order dates.
use super::tests_support::*;
use super::*;

const K: u32 = 0x4a00_0004;

/// Behaviour: an empty warehouse saves the format version 2 and a key count of zero. Why: Write puts the 16-bit version 2 first, then the number of keys.
#[test]
fn write_of_an_empty_warehouse() {
    let r = rig(0);
    assert_eq!(written(&r.wh), record(2, &[0]));
}

/// Behaviour: a key is saved as key, maximum, record count, then each record's day and value. Why: Write emits those 32-bit words per key and per node in order.
#[test]
fn write_of_one_key() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    assert!(r.wh.set_size(K, 30));
    put(&r.wh, K, &[(d, 5), (d + 10, -3)]);
    let want = record(2, &[1, K, 30, 2, d, 5, d + 10, (-3i32).cast_unsigned()]);
    assert_eq!(written(&r.wh), want);
}

/// Behaviour: keys are saved in ascending order whatever order they were created in. Why: the map is ordered by key and Write walks it from the start.
#[test]
fn write_orders_keys_ascending() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    put(&r.wh, 9, &[(d, 1)]);
    put(&r.wh, 3, &[(d, 2)]);
    assert_eq!(written(&r.wh), record(2, &[2, 3, 0, 1, d, 2, 9, 0, 1, d, 1]));
}

/// Behaviour: a node whose day was never set is saved as the previous day plus one. Why: Write replaces the "uninitialised" day pattern 0xcdcdcdcd with the previous written day + 1.
#[test]
fn write_replaces_an_unset_day_with_the_previous_plus_one() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    {
        let mut st = r.wh.inner.borrow_mut();
        let h = st.map.entry(K).or_default();
        h.list.push_back(HistoryNode { value: 1, date: d });
        h.list.push_back(HistoryNode { value: 2, date: 0xcdcd_cdcd });
    }
    assert_eq!(written(&r.wh), record(2, &[1, K, 0, 2, d, 1, d + 1, 2]));
}

/// Behaviour: a saved warehouse loads back with the same keys, limits and records, and saves to the same bytes. Why: Read is the inverse of Write for ordered days.
#[test]
fn round_trip_keeps_everything() {
    let a = rig(0);
    let d = jd(4, 4, 1998);
    assert!(a.wh.set_size(7, 20));
    put(&a.wh, 7, &[(d, 1), (d + 1, 2), (d + 400, -9)]);
    put(&a.wh, 2, &[(d + 5, 100)]);
    let bytes = written(&a.wh);
    let b = HistoryWarehouse::new();
    assert!(read_bytes(&b, bytes.clone()));
    assert_eq!(recs(&b, 7), vec![(d, 1), (d + 1, 2), (d + 400, -9)]);
    assert_eq!(recs(&b, 2), vec![(d + 5, 100)]);
    assert_eq!(max_of(&b, 7), 20);
    assert_eq!(max_of(&b, 2), 0);
    assert_eq!(written(&b), bytes);
}

/// Behaviour: a key with no records loads as an empty series with its maximum. Why: Read builds the list from the count and inserts the key even when the count is 0.
#[test]
fn read_of_a_key_without_records() {
    let r = rig(0);
    assert!(read_bytes(&r.wh, record(2, &[1, K, 14, 0])));
    assert!(recs(&r.wh, K).is_empty());
    assert_eq!(max_of(&r.wh, K), 14);
}

/// Behaviour: in a version 1 save a maximum of 100 means "no limit". Why: Read turns a stored maximum of 100 into 0 for version 1 only.
#[test]
fn read_version_1_turns_a_maximum_of_100_into_unlimited() {
    let r = rig(0);
    let d = jd(1, 1, 1990);
    assert!(read_bytes(&r.wh, record(1, &[2, 1, 100, 1, d, 5, 2, 50, 0])));
    assert_eq!(max_of(&r.wh, 1), 0);
    assert_eq!(max_of(&r.wh, 2), 50);
    assert_eq!(recs(&r.wh, 1), vec![(d, 5)]);
}

/// Behaviour: in a version 2 save a maximum of 100 is kept. Why: the 100 to 0 conversion applies only to version 1.
#[test]
fn read_version_2_keeps_a_maximum_of_100() {
    let r = rig(0);
    assert!(read_bytes(&r.wh, record(2, &[1, K, 100, 0])));
    assert_eq!(max_of(&r.wh, K), 100);
}

/// Behaviour: a save from a newer format version is refused and nothing is loaded. Why: Read returns false at once when the version is above 2.
#[test]
fn read_refuses_a_newer_version() {
    let r = rig(0);
    assert!(!read_bytes(&r.wh, record(3, &[1, K, 0, 0])));
    assert!(r.wh.inner.borrow().map.is_empty());
}

/// Behaviour: two records on the same day load as one holding the second value. Why: Read appends a node only when its day is after the previous day; otherwise it overwrites the last node's value.
#[test]
fn read_merges_records_on_the_same_day() {
    let r = rig(0);
    let d = jd(1, 1, 1990);
    assert!(read_bytes(&r.wh, record(2, &[1, K, 0, 2, d, 1, d, 2])));
    assert_eq!(recs(&r.wh, K), vec![(d, 2)]);
}

/// Behaviour: a record dated before the previous one overwrites the previous record's value and keeps its day. Why: only a later day appends; any other day rewrites the last node's value.
#[test]
fn read_out_of_order_day_overwrites_the_last_value() {
    let r = rig(0);
    let d = jd(1, 1, 1990);
    assert!(read_bytes(&r.wh, record(2, &[1, K, 0, 3, d, 1, d - 5, 2, d + 3, 3])));
    assert_eq!(recs(&r.wh, K), vec![(d, 2), (d + 3, 3)]);
}

/// Behaviour: a stored "unset day" pattern loads as the previous day plus one, starting from day 1. Why: Read replaces 0xcdcdcdcd by the last loaded day + 1, and the last day starts at 0.
#[test]
fn read_replaces_an_unset_day_with_the_previous_plus_one() {
    let r = rig(0);
    assert!(read_bytes(&r.wh, record(2, &[1, K, 0, 2, 0xcdcd_cdcd, 5, 0xcdcd_cdcd, 6])));
    assert_eq!(recs(&r.wh, K), vec![(1, 5), (2, 6)]);
    let d = jd(1, 1, 1990);
    let r2 = HistoryWarehouse::new();
    assert!(read_bytes(&r2, record(2, &[1, K, 0, 2, d, 5, 0xcdcd_cdcd, 6])));
    assert_eq!(recs(&r2, K), vec![(d, 5), (d + 1, 6)]);
}

/// Behaviour: a key repeated in the stream fails the read and the first copy stays. Why: Read returns false when the key is already in the map, after the earlier keys were inserted.
#[test]
fn read_with_a_repeated_key_fails() {
    let r = rig(0);
    let d = jd(1, 1, 1990);
    assert!(!read_bytes(&r.wh, record(2, &[2, K, 0, 1, d, 1, K, 0, 1, d, 2])));
    assert_eq!(recs(&r.wh, K), vec![(d, 1)]);
}

/// Behaviour: reading adds to what the warehouse already holds, and a key it already holds fails the read. Why: Read does not clear the map first and refuses to replace a key.
#[test]
fn read_does_not_clear_existing_keys() {
    let r = rig(0);
    let d = jd(1, 1, 1990);
    put(&r.wh, 1, &[(d, 10)]);
    assert!(read_bytes(&r.wh, record(2, &[1, 2, 0, 1, d, 20])));
    assert_eq!(recs(&r.wh, 1), vec![(d, 10)]);
    assert_eq!(recs(&r.wh, 2), vec![(d, 20)]);
    assert!(!read_bytes(&r.wh, record(2, &[1, 1, 0, 1, d, 30])));
    assert_eq!(recs(&r.wh, 1), vec![(d, 10)]);
}
