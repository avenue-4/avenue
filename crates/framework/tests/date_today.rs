//! The default constructor reads the current time, converts it to local time, and stores the resulting julian day.
//! This test fakes the clock and sets the times to 12:00 UTC, so the date is the same in any time zone within ±11 hours.

use framework::class_registry::GuidClock;
use framework::class_registry::LocalTime;
use framework::class_registry::SystemClock;
use framework::date::JulianDate;

/// (`time(0)`, julian day the original computes): 1970-01-01, 2000-02-29 (leap day), 2001-09-09,
/// 2038-01-18 and 2100-01-01 (not a leap year).
const CASES: [(i64, u32); 5] = [
    (43_200, 2_440_588),
    (951_825_600, 2_451_604),
    (1_000_036_800, 2_452_162),
    (2_147_428_800, 2_465_442),
    (4_102_488_000, 2_488_070),
];

struct Fixed(i64);

impl GuidClock for Fixed {
    fn now(&self) -> i64 {
        self.0
    }
    fn local(&self, t: i64) -> LocalTime {
        SystemClock.local(t)
    }
}

#[test]
fn date_today_uses_the_julian_day_of_the_local_date() {
    for (t, jday) in CASES {
        assert_eq!(JulianDate::today_with(&Fixed(t)).jday(), jday, "time(0) = {t}");
    }
}
