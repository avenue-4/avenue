//! Range operations: coalescing by month, half-year, year and five-year groups, disposing a range,
//! and the statistics queries (count, trend, point, min/max/average).
use super::tests_support::*;

const K: u32 = 0x4a00_0002;

/// Behaviour: a month coalesce folds the records of each month into the first one, dated the 1st, and leaves the last group untouched. Why: the coalesce keeps each group's first node, dates it to the group start when the next group begins, and never closes the final group.
#[test]
fn coalesce_by_month_keeps_the_first_record_of_each_month() {
    let r = rig(0);
    put(
        &r.wh,
        K,
        &[
            (jd(3, 5, 1990), 10),
            (jd(3, 20, 1990), 11),
            (jd(4, 2, 1990), 12),
            (jd(4, 15, 1990), 13),
            (jd(5, 9, 1990), 14),
        ],
    );
    assert!(r.wh.coalesce_jd(K, jd(1, 1, 1990), jd(12, 31, 1990), 0));
    assert_eq!(recs(&r.wh, K), vec![(jd(3, 1, 1990), 10), (jd(4, 1, 1990), 12), (jd(5, 9, 1990), 14)]);
}

/// Behaviour: a half-year coalesce groups January to June and July to December, dating the groups the 1st of January and the 1st of July. Why: the group key is (month - 1) / 6 + 2 * year, and the group start month is 1 for an even key and 7 for an odd one.
#[test]
fn coalesce_by_half_year() {
    let r = rig(0);
    put(&r.wh, K, &[(jd(2, 1, 1990), 1), (jd(5, 1, 1990), 2), (jd(8, 1, 1990), 3), (jd(1, 15, 1991), 4)]);
    assert!(r.wh.coalesce_jd(K, jd(1, 1, 1990), jd(12, 31, 1992), 1));
    assert_eq!(recs(&r.wh, K), vec![(jd(1, 1, 1990), 1), (jd(7, 1, 1990), 3), (jd(1, 15, 1991), 4)]);
}

/// Behaviour: a year coalesce keeps one record per year dated January 1st, again leaving the last group alone. Why: the group key is the year and the group start is month 1, day 1 of that year.
#[test]
fn coalesce_by_year() {
    let r = rig(0);
    put(&r.wh, K, &[(jd(3, 5, 1910), 1), (jd(8, 1, 1910), 2), (jd(2, 2, 1920), 3), (jd(7, 7, 1930), 4)]);
    assert!(r.wh.coalesce_jd(K, jd(1, 1, 1900), jd(1, 1, 1950), 2));
    assert_eq!(recs(&r.wh, K), vec![(jd(1, 1, 1910), 1), (jd(1, 1, 1920), 3), (jd(7, 7, 1930), 4)]);
}

/// Behaviour: a five-year coalesce groups by year / 5 but dates each group the 1st of January of the first record's own year. Why: the group start is set from the node's year, not rounded down to a multiple of five.
#[test]
fn coalesce_by_five_years_dates_the_group_at_the_first_records_year() {
    let r = rig(0);
    put(&r.wh, K, &[(jd(3, 1, 1981), 1), (jd(4, 1, 1983), 2), (jd(5, 5, 1987), 3), (jd(2, 2, 1996), 4)]);
    assert!(r.wh.coalesce_jd(K, jd(1, 1, 1980), jd(12, 31, 2000), 3));
    assert_eq!(recs(&r.wh, K), vec![(jd(1, 1, 1981), 1), (jd(1, 1, 1987), 3), (jd(2, 2, 1996), 4)]);
}

/// Behaviour: an unknown coalesce kind changes nothing. Why: the switch's default case sets a sentinel key that never starts or closes a group.
#[test]
fn coalesce_with_an_unknown_kind_changes_nothing() {
    let r = rig(0);
    let before = [(jd(3, 5, 1990), 10), (jd(4, 5, 1990), 11), (jd(5, 5, 1990), 12)];
    put(&r.wh, K, &before);
    assert!(r.wh.coalesce_jd(K, jd(1, 1, 1990), jd(12, 31, 1990), 9));
    assert_eq!(recs(&r.wh, K), before.to_vec());
}

/// Behaviour: coalescing an unknown key, or a range with no record in it, reports failure. Why: Coalesce returns false when the key is not in the map or the range's begin is the end of the list.
#[test]
fn coalesce_fails_for_unknown_key_or_empty_range() {
    let r = rig(0);
    assert!(!r.wh.coalesce_jd(K, jd(1, 1, 1990), jd(12, 31, 1990), 0));
    put(&r.wh, K, &[(jd(3, 5, 1990), 10)]);
    assert!(!r.wh.coalesce_jd(K, jd(1, 1, 2010), jd(12, 31, 2010), 0));
    assert_eq!(recs(&r.wh, K), vec![(jd(3, 5, 1990), 10)]);
}

/// Behaviour: disposing a range removes its records except the last one in it, and keeps the records after it. Why: Dispose erases from the range's first node up to the node just before the range's end.
#[test]
fn dispose_range_keeps_the_last_record_of_the_range() {
    let r = rig(0);
    let d = jd(1, 1, 1990);
    put(&r.wh, K, &[(d, 1), (d + 10, 2), (d + 20, 3), (d + 30, 4)]);
    assert!(r.wh.dispose_range_jd(K, d, d + 20));
    assert_eq!(recs(&r.wh, K), vec![(d + 20, 3), (d + 30, 4)]);
}

/// Behaviour: a range that reaches past the last record leaves only the last record. Why: with no node after the range, the end is the list end and the erase stops before the last node.
#[test]
fn dispose_range_to_the_end_leaves_the_last_record() {
    let r = rig(0);
    let d = jd(1, 1, 1990);
    put(&r.wh, K, &[(d, 1), (d + 10, 2), (d + 20, 3)]);
    assert!(r.wh.dispose_range_jd(K, 0, d + 1000));
    assert_eq!(recs(&r.wh, K), vec![(d + 20, 3)]);
}

/// Behaviour: a range holding one record disposes nothing but still succeeds. Why: when the range's begin and the node before its end are the same, Dispose returns true without erasing.
#[test]
fn dispose_range_with_one_record_is_a_no_op() {
    let r = rig(0);
    let d = jd(1, 1, 1990);
    put(&r.wh, K, &[(d, 1), (d + 10, 2), (d + 20, 3)]);
    assert!(r.wh.dispose_range_jd(K, d + 10, d + 10));
    assert_eq!(recs(&r.wh, K).len(), 3);
}

/// Behaviour: disposing an unknown key or a range with no record fails. Why: Dispose returns false when the key is missing or the range's begin is the list end.
#[test]
fn dispose_range_fails_for_unknown_key_or_empty_range() {
    let r = rig(0);
    assert!(!r.wh.dispose_range_jd(K, 0, 100));
    let d = jd(1, 1, 1990);
    put(&r.wh, K, &[(d, 1)]);
    assert!(!r.wh.dispose_range_jd(K, d + 100, d + 200));
    assert_eq!(recs(&r.wh, K).len(), 1);
}

/// Behaviour: the count of an unknown key is not available. Why: `GetCount` returns false when the key is not in the map.
#[test]
fn count_of_unknown_key_is_none() {
    let r = rig(0);
    assert_eq!(r.wh.count_jd(K, 0, 10), None);
}

/// Behaviour: the point value of an unknown key is not available. Why: `GetPoint` returns false when the key is not in the map.
#[test]
fn point_of_unknown_key_is_none() {
    let r = rig(0);
    assert_eq!(r.wh.point_jd(K, 10), None);
}

/// Behaviour: the point value at a day with a single record is that record's value. Why: with one sample the spread of the days is zero, and `GetPoint` then returns the first value of the range.
#[test]
fn point_of_a_single_record_is_its_value() {
    let r = rig(0);
    let d = jd(7, 1, 1995);
    put(&r.wh, K, &[(d, 321)]);
    assert_eq!(r.wh.point_jd(K, d), Some(321.0));
}

/// Behaviour: the trend of two samples ten days apart is the straight line through them. Why: the slope is correlation times the ratio of the spreads (10 per day for 100 then 200) and the intercept is (sum of values - slope * sum of days) / count, with days counted from the range start.
#[test]
fn trend_of_two_records_is_the_line_through_them() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    put(&r.wh, K, &[(d, 100), (d + 10, 200)]);
    let (slope, icpt) = r.wh.trend_jd(K, d, d + 10).expect("trend");
    assert!((slope - 10.0).abs() < 1e-3, "slope {slope}");
    assert!((icpt - 100.0).abs() < 1e-3, "intercept {icpt}");
}

/// Behaviour: the trend of a single record is flat at its value. Why: when the spread of the days is zero `GetTrend` reports slope 0 and the first value as the intercept.
#[test]
fn trend_of_one_record_is_flat() {
    let r = rig(0);
    let d = jd(1, 1, 2000);
    put(&r.wh, K, &[(d, 55)]);
    assert_eq!(r.wh.trend_jd(K, d, d), Some((0.0, 55.0)));
}

/// Behaviour: the trend of an unknown key is not available. Why: `GetTrend` returns false when the key is not in the map.
#[test]
fn trend_of_unknown_key_is_none() {
    let r = rig(0);
    assert_eq!(r.wh.trend_jd(K, 0, 10), None);
}

/// Behaviour: min, max and average over a range whose ends are records. Why: `GetMinMaxAverage` visits each record of the range; when both end days are records no extra point is added.
#[test]
fn min_max_average_over_the_records() {
    let r = rig(0);
    let d = jd(1, 1, 1990);
    put(&r.wh, K, &[(d, 10), (d + 10, 20), (d + 20, 30)]);
    assert_eq!(r.wh.min_max_average_jd(K, d, d + 20), Some((10.0, 30.0, 20.0)));
}

/// Behaviour: min, max and average of an unknown key, or of a key with no records, are not available. Why: `GetMinMaxAverage` returns false when the key is missing or its list is empty.
#[test]
fn min_max_average_needs_records() {
    let r = rig(0);
    assert_eq!(r.wh.min_max_average_jd(K, 0, 10), None);
    assert!(r.wh.set_size(K, 4));
    assert_eq!(r.wh.min_max_average_jd(K, 0, 10), None);
}
