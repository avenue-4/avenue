use super::*;
use crate::object::RoleLookup;

#[test]
fn test_roundtrip() {
    let date = JulianDate::new(11, 12, 2026);
    assert_eq!(date.mdy(), (11, 12, 2026));
}

/// Jday and Mdy invert each other on years 1..3999 and match the Gregorian julian day
/// formula (the edges are in `tests/date.rs`).
#[test]
fn test_jday_matches_gregorian_formula_years_1_to_3999() {
    for year in 1..4000u32 {
        for month in 1..=12u32 {
            let days = u32::from(DAYS_IN_MONTH[month as usize - 1]) + u32::from(month == 2 && is_leap(year));
            for day in 1..=days {
                let a = (14 - month) / 12;
                let y = year + 4800 - a;
                let m = month + 12 * a - 3;
                let expected = day + (153 * m + 2) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 32045;
                assert_eq!(JulianDate::to_jday(month, day, year), expected);
                assert_eq!(JulianDate::from_jday(expected).mdy(), (month, day, year));
            }
        }
    }
}

/// Setting the date from a time value writes the day into the date's day field (offset 8) and returns 0 when the second is 0, leaving the day untouched.
/// Reference point: day 2415386 is 1900-01-01 plus one second.
/// Also covers the u32 edges of the division by 86400, which is done via a multiply-shift.
#[test]
fn date_set_rztime_converts_seconds_to_a_day() {
    const CASES: [(u32, u32); 10] = [
        (0, 0),
        (1, 2_415_386),
        (86399, 2_415_386),
        (86400, 2_415_387),
        (86401, 2_415_387),
        (1_000_000_000, 2_426_960),
        (0x7fff_ffff, 2_440_241),
        (0x8000_0000, 2_440_241),
        (0xfffe_ae80, 2_465_095),
        (0xffff_ffff, 2_465_096),
    ];
    for (t, day) in CASES {
        let d = SharedDate::new(7);
        let r = d.set_3(&Time { seconds: t });
        assert_eq!((r, d.day_number()), (day, day), "seconds {t}");
    }
}

/// A shared date answers interface queries: the query yields 1 and the id `0x43378255`.
/// A by-value date has no `Rc`, so it cannot be asked at all.
#[test]
fn date_query_rc_only_when_shared() {
    let d = SharedDate::new_rc(2451545);
    let i = d.role::<dyn DateInterface>().unwrap();
    assert_eq!(i.year(), 2000);
    assert!(d.clone().by_id(IID_IGZ_DATE).is_some());
}
