//! Covers `framework::date` calendar conversion, month-name parsing, comparisons, `previous`, wrapping increments and date strings. The expected values are the reference results for the same inputs.

use framework::EngineString;
use framework::date::{DateInterface, JulianDate, SharedDate};

/// Checks `mdy`, day of year, week day, leap flag, two-digit year and validity of known Julian days. Day 0 is invalid and decodes to a nonsense date; `DaysInYear` and `LeapYear` feed these.
#[test]
fn date_fields() {
    // (jday, month, day, year, day of year, week day, leap, y2, valid)
    let cases = [
        (0u32, 2, 28, 2_935_093, 3_221_225_531u32, 1, 0, 93, false),
        (1_721_426, 1, 1, 1, 1, 1, 0, 1, true),
        (2_299_161, 10, 15, 1582, 288, 5, 0, 82, true),
        (2_415_020, 12, 31, 1899, 365, 7, 0, 99, true),
        (2_451_545, 1, 1, 2000, 1, 6, 1, 0, true),
        (2_461_358, 11, 13, 2026, 317, 5, 0, 26, true),
    ];
    for (j, m, dd, y, doy, wd, leap, y2, valid) in cases {
        let d = SharedDate::new(j);
        assert_eq!(d.mdy(), (m, dd, y), "mdy of {j}");
        assert_eq!(d.day_of_year(), doy, "day of year of {j}");
        assert_eq!(d.week_day(), wd, "week day of {j}");
        assert_eq!(d.leap(), leap, "leap of {j}");
        assert_eq!(d.year_last_two_digits(), y2, "y2 of {j}");
        assert_eq!(d.is_valid(), valid, "valid of {j}");
        assert_eq!(DateInterface::hash(&d), j);
    }
    // First day of each month (month 0 and 13 are out of range), in a leap and a common year.
    let leap = SharedDate::new(2_451_545);
    let common = SharedDate::new(2_461_358);
    let fd = |d: &SharedDate| (0..=13u32).map(|m| d.first_day_of_month_2(m)).collect::<Vec<_>>();
    assert_eq!(fd(&leap), [0, 1, 32, 61, 92, 122, 153, 183, 214, 245, 275, 306, 336, 0]);
    assert_eq!(fd(&common), [0, 1, 32, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335, 0]);
}

/// `DaysInYear` and `LeapYear`: Gregorian rule, 366 days in leap years.
#[test]
fn days_in_year_and_leap_year() {
    let d = SharedDate::new(0);
    // (year, days, leap); year 0 counts as leap and huge years follow the same rule.
    let cases = [
        (0u32, 366u32, true),
        (1, 365, false),
        (3, 365, false),
        (4, 366, true),
        (100, 365, false),
        (400, 366, true),
        (1600, 366, true),
        (1900, 365, false),
        (2000, 366, true),
        (2001, 365, false),
        (2004, 366, true),
        (2100, 365, false),
        (65535, 365, false),
        (0x7fff_ffff, 365, false),
        (0xffff_ffff, 365, false),
    ];
    for (y, days, leap) in cases {
        assert_eq!(d.days_in_year(y), days, "days in {y}");
        assert_eq!(d.leap_year(y), leap, "leap {y}");
    }
}

/// `jday(m, d, y)` returns 0 for an invalid day of the month; `set_2` stores the same day;
/// `set(day_of_year, y)` counts from the day before January 1st.
#[test]
fn julian_day_from_month_day_year() {
    let d = SharedDate::new(0);
    let days = [0u32, 1, 28, 29, 30, 31, 32];
    let row = |m: u32, y: u32| days.map(|dd| DateInterface::jday(&d, m, dd, y));
    assert_eq!(row(2, 2000), [0, 2_451_576, 2_451_603, 2_451_604, 0, 0, 0]);
    assert_eq!(row(1, 2001), [0, 2_451_911, 2_451_938, 2_451_939, 2_451_940, 2_451_941, 0]);
    assert_eq!(row(3, 2001), [0, 2_451_970, 2_451_997, 2_451_998, 2_451_999, 2_452_000, 0]);
    d.set_2(2, 29, 2000);
    assert_eq!(d.day_number(), 2_451_604);
    let from_doy = |y: u32| {
        [0u32, 50, 100, 400].map(|dd| {
            DateInterface::set(&d, dd, y);
            d.day_number()
        })
    };
    assert_eq!(from_doy(2000)[..3], [2_451_544, 2_451_594, 2_451_644]);
    assert_eq!(from_doy(2001)[..3], [2_451_910, 2_451_960, 2_452_010]);
}

/// `set_5(name, day, year)`: month names match by their first three letters, case-insensitively;
/// an unknown name falls back to January; a day past the month's end gives 0.
#[test]
fn month_name_parsing() {
    let d = SharedDate::new(0);
    // (name, 15th of the month in 2003, 31st in 2004)
    let cases = [
        ("jan", 2_452_655, 2_453_036),
        ("FEB", 2_452_686, 0),
        ("Mar", 2_452_714, 2_453_096),
        ("apr", 2_452_745, 0),
        ("JUL", 2_452_836, 2_453_218),
        ("dec", 2_452_989, 2_453_371),
        ("xyz", 2_452_655, 2_453_036),
        ("", 2_452_655, 2_453_036),
        ("ju", 2_452_655, 2_453_036),
        ("Decimal", 2_452_989, 2_453_371),
        ("SEPTEMBER", 2_452_898, 0),
    ];
    for (name, a, b) in cases {
        d.set_5(name, 15, 2003);
        assert_eq!(d.day_number(), a, "{name} 15 2003");
        d.set_5(name, 31, 2004);
        assert_eq!(d.day_number(), b, "{name} 31 2004");
    }
}

/// Comparisons, `sub_date`/`add_date` (wrapping), `max_date`/`min_date`, `between` and
/// `sub_days`/`add_days` with a wrapped operand.
#[test]
fn comparison_and_arithmetic() {
    let (a, b, out) = (SharedDate::new(0), SharedDate::new(1), SharedDate::new(12345));
    assert!(a.lt(&b) && a.le(&b) && !a.gt(&b) && !a.ge(&b));
    assert!(!DateInterface::eq(&a, &b) && DateInterface::ne(&a, &b));
    assert_eq!(a.compare_to(&b), u32::MAX);
    assert_eq!(a.sub_date(&b), u32::MAX);
    assert_eq!(a.add_date(&b), 1);
    a.max_date(&b, &out);
    assert_eq!(out.day_number(), 1);
    a.min_date(&b, &out);
    assert_eq!(out.day_number(), 0);
    assert_eq!(a.sub_days(1), u32::MAX);
    assert_eq!(a.add_days(1), 1);

    let (c, e) = (SharedDate::new(2_451_545), SharedDate::new(2_451_546));
    assert_eq!(c.add_date(&e), 4_903_091);
    assert_eq!(c.sub_date(&e), u32::MAX);
    c.max_date(&e, &out);
    assert_eq!(out.day_number(), 2_451_546);
    // between(e, z): true only for z up to 2451545 (the original prints 1110000).
    let ops = [0u32, 1, 2_451_545, 2_451_546, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff];
    let btw: Vec<u32> = ops.iter().map(|&z| c.between(&e, &SharedDate::new(z))).collect();
    assert_eq!(btw, [1, 1, 1, 0, 0, 0, 0]);
}

/// `previous(weekday, out)` finds the previous such week day.
#[test]
fn previous_week_day() {
    let out = SharedDate::new(7);
    let row = |p: u32| {
        let a = SharedDate::new(p);
        (0..=9u32)
            .map(|w| {
                a.previous(w, &out);
                out.day_number()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        row(2_451_545),
        [2_451_532, 2_451_540, 2_451_541, 2_451_542, 2_451_543, 2_451_544, 2_451_545, 2_451_539, 2_451_540, 2_451_541]
    );
    assert_eq!(
        row(2_451_549),
        [2_451_539, 2_451_547, 2_451_548, 2_451_549, 2_451_543, 2_451_544, 2_451_545, 2_451_546, 2_451_547, 2_451_548]
    );
}

/// `inc`/`dec`/`+=`/`-=` wrap around u32, post-increment returns the old value, copy and clone.
#[test]
fn increments_wrap_and_copy() {
    let a = SharedDate::new(0xffff_fffe);
    let mut seen = Vec::new();
    a.inc();
    seen.push(a.day_number());
    a.inc();
    seen.push(a.day_number());
    a.dec();
    seen.push(a.day_number());
    a.dec();
    seen.push(a.day_number());
    a.add_assign_days(5);
    seen.push(a.day_number());
    a.sub_assign_days(-7);
    seen.push(a.day_number());
    a.sub_assign_days(100);
    seen.push(a.day_number());
    assert_eq!(seen, [4_294_967_295, 0, 4_294_967_295, 4_294_967_294, 3, 10, 4_294_967_206]);
    let t = a.post_inc();
    assert_eq!((t.day_number(), a.day_number()), (4_294_967_206, 4_294_967_207));
    let t = a.post_dec();
    assert_eq!((t.day_number(), a.day_number()), (4_294_967_207, 4_294_967_206));
    let b = SharedDate::new(99);
    b.copy(&a);
    assert_eq!(b.day_number(), 4_294_967_206);
    let cl = DateInterface::clone(&a);
    assert_eq!(cl.day_number(), 4_294_967_206);
    // Cloning stores a count of 1: the clone's `Rc` is the only reference.
    assert_eq!(std::rc::Rc::strong_count(&cl), 1);
}

/// `date_string(out, format)`: each format id picks separator and field order; unknown ids
/// (100, 0xffffffff) behave like the default. JulianDate and SharedDate print the same.
#[test]
fn date_string_formats() {
    let x = SharedDate::new(2_451_545);
    let want = |f: u32| match f {
        3 | 4 | 10 | 11 => "1.1.2000",
        7 | 8 | 14 => "1-1-2000",
        9 => "2000.1.1",
        15 => "2000/1/1",
        _ => "1/1/2000",
    };
    for f in (0..=16u32).chain([100, 0xffff_ffff]) {
        let (mut s1, mut s2) = (EngineString::new(), EngineString::new());
        JulianDate::from_jday(2_451_545).date_string(&mut s1, f);
        x.date_string(&mut s2, f);
        assert_eq!(s1.as_str(), want(f), "format {f}");
        assert_eq!(s2.as_str(), want(f), "format {f}");
    }
}
