//! The warehouse queries behind the advice scripts' `trend_value`, `trend_slope` and `trend_count`,
//! over a history that has been coalesced by month. The scripts ask for the point at
//! `today - 30 * months`, the trend over `[today - 30 * months, today]` and the count over
//! `[today - (30 * months - 1), today]`. Expected values worked out by hand from the original's
//! `cVecRange` constructor, `cStatVecRange` and `HistoryWarehouse::GetPoint/GetTrend/GetCount`.
use super::tests_support::*;

const K: u32 = 0x4a00_0003;

/// Two records a month from January to March 1990 and one on 5 April, coalesced by month: the
/// first record of each closed month stays, dated the 1st, and the April record is kept as is.
/// Returns the warehouse rig and today's day number, 5 April 1990.
fn coalesced() -> (Rig, u32) {
    let r = rig(0);
    put(
        &r.wh,
        K,
        &[
            (jd(1, 10, 1990), 100),
            (jd(1, 20, 1990), 110),
            (jd(2, 10, 1990), 200),
            (jd(2, 20, 1990), 210),
            (jd(3, 10, 1990), 300),
            (jd(3, 20, 1990), 310),
            (jd(4, 5, 1990), 400),
        ],
    );
    let today = jd(4, 5, 1990);
    assert_eq!(r.wh.count_jd(K, today - 89, today), Some(7.0), "every record is in the last three months");
    assert!(r.wh.coalesce_jd(K, jd(1, 1, 1990), jd(12, 31, 1990), 0));
    assert_eq!(recs(&r.wh, K), vec![(jd(1, 1, 1990), 100), (jd(2, 1, 1990), 200), (jd(3, 1, 1990), 300), (today, 400)]);
    (r, today)
}

/// Behaviour: the value one month back (6 March) lies between the monthly points of 1 March (300)
/// and 5 April (400) and is read off the line through them: 300 + 5 * 100 / 35 = 314.2857; two
/// months back (4 February) it is 200 + 3 * 100 / 28 = 210.71428 between 1 February and 1 March.
/// Why: with no record on the day, the original's inclusive `cVecRange` takes the record before
/// and the first record after the day, and `GetPoint` returns the regression intercept with the
/// days counted from the asked day, the slope rounded to float first.
#[test]
fn a_value_between_monthly_points_is_interpolated() {
    let (r, today) = coalesced();
    assert_eq!(r.wh.point_jd(K, today - 30).map(f32::to_bits), Some(0x439d_2492));
    assert_eq!(r.wh.point_jd(K, today - 60).map(f32::to_bits), Some(0x4352_b6db));
}

/// Behaviour: the trend over the last two months only sees the points of 1 March and 5 April, so
/// the slope is 100 / 35 = 2.857143 a day and the intercept, at the window start (4 February),
/// 300 - 25 * 100 / 35 = 228.57143.
/// Why: the original's `cVecRange` starts at the first record on or after the window start and
/// runs to the end of the list when no record is after the window end; `GetTrend` returns
/// `(float)(r * sd_y / sd_x)` and `(sum_y - slope * sum_x) / count` with days counted from the
/// window start.
#[test]
fn the_trend_sees_only_the_monthly_points_in_the_window() {
    let (r, today) = coalesced();
    let (slope, intercept) = r.wh.trend_jd(K, today - 60, today).expect("trend");
    assert_eq!((slope.to_bits(), intercept.to_bits()), (0x4036_db6e, 0x4364_9249));
}

/// Behaviour: after the coalesce, the count over the last month (from 7 March) is 1, the April
/// record, and over the last three months (from 6 January) 3, because the January point now sits
/// on 1 January, before the window.
/// Why: `GetCount` returns the number of records in the original's inclusive `cVecRange`, which
/// adds neighbours only when the window ends before a record; here the window ends on the last
/// record, so only the records dated inside the window count.
#[test]
fn the_count_sees_only_the_monthly_points_in_the_window() {
    let (r, today) = coalesced();
    assert_eq!(r.wh.count_jd(K, today - 29, today), Some(1.0));
    assert_eq!(r.wh.count_jd(K, today - 89, today), Some(3.0));
}
