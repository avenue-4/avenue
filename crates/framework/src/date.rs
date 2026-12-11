//! A date stored as a single julian day number, converted to and from month/day/year on demand.
//! Game crates use [`SharedDate`] (the COM date object, by value or in an `Rc`) instead of local copies.
//! Tested in `tests/date.rs` and `src/date/tests.rs`.

use crate::Object;
use crate::cast::*;
use crate::string::EngineString;
use crate::time::Time;
use std::cell::Cell;
use std::rc::Rc;

/// Days in each month of a common (non-leap) year.
const DAYS_IN_MONTH: [u8; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
/// Day of the year (1-based) on which each month starts, in a common year.
const FIRST_DAY_OF_EACH_MONTH: [u32; 12] = [1, 32, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335];
/// Three-letter month names. `set_named` matches them case-insensitively on the first three characters.
const ABBREVIATED_3CHAR_MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Leap-year test: divisible by 4 and not by 100, or divisible by 400.
fn is_leap(y: u32) -> bool {
    if y.trailing_zeros() >= 2 && !y.is_multiple_of(100) { true } else { y.is_multiple_of(400) }
}

/// strncasecmp(a, b, 3) == 0 on C strings (a NUL ends either one).
fn eq_ignore_case_3(a: &[u8], b: &[u8]) -> bool {
    for i in 0..3 {
        let x = a.get(i).copied().unwrap_or(0).to_ascii_lowercase();
        let y = b.get(i).copied().unwrap_or(0).to_ascii_lowercase();
        if x != y {
            return false;
        }
        if x == 0 {
            return true;
        }
    }
    true
}

/// The date, stored as a julian day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct JulianDate {
    jday: u32,
}

impl JulianDate {
    /// Builds the date for the given month, day and year, stored as a julian day number.
    pub fn new(month: u32, day: u32, year: u32) -> Self {
        Self { jday: Self::to_jday(month, day, year) }
    }

    /// Today's date from the local system clock, using its calendar fields.
    /// Month and year arithmetic wraps on overflow.
    pub fn today() -> Self {
        Self::today_with(&crate::class_registry::SystemClock)
    }

    /// [`JulianDate::today`] with the `time`/`localtime` pair given (tests fake `time`).
    pub fn today_with(clock: &dyn crate::class_registry::GuidClock) -> Self {
        let tm = clock.local(clock.now());
        Self::new(tm.mon.wrapping_add(1), tm.mday, tm.year.wrapping_add(1900))
    }

    /// Creates a date directly from a julian day number, taken as-is.
    pub fn from_jday(jday: u32) -> Self {
        Self { jday }
    }

    /// Creates a date from a day of the year and a year.
    /// Year 0 counts from julian day 2415386, the reference date used by `Time`.
    /// Otherwise the date is the julian day of 31 December of the previous year plus `day`.
    pub fn from_day_year(day: u32, year: u32) -> Self {
        Self { jday: Self::day_year_to_jday(day, year) }
    }

    fn day_year_to_jday(day: u32, year: u32) -> u32 {
        if year == 0 {
            day.wrapping_add(2415386)
        } else {
            Self::to_jday(12, 31, year.wrapping_sub(1)).wrapping_add(day)
        }
    }

    /// Julian day number for a month, day and year; returns 0 if the date is invalid.
    pub fn to_jday(month: u32, day: u32, year: u32) -> u32 {
        if !Self::day_within_month(month, day, year) {
            return 0;
        }
        let y = year.wrapping_sub(u32::from(month < 3));
        let m = month.wrapping_add(if month > 2 { 3u32.wrapping_neg() } else { 9 });
        let century = y / 100;
        let year_of_century = u64::from(y.wrapping_sub(century.wrapping_mul(100)));
        let c = ((u64::from(century) * 146097) >> 2).trunc::<u32>();
        let ya = ((year_of_century * 1461) >> 2).trunc::<u32>();
        let ma = m.wrapping_mul(153).wrapping_add(2) / 5;
        day.wrapping_add(c).wrapping_add(ma).wrapping_add(ya).wrapping_add(1721119)
    }

    /// Whether `day` is valid for the given month and year, taking leap years into account.
    pub fn day_within_month(month: u32, day: u32, year: u32) -> bool {
        if day == 0 {
            return false;
        }
        let idx = month.wrapping_sub(1);
        if idx > 11 {
            return false;
        }
        let days = u32::from(DAYS_IN_MONTH[idx as usize]) + u32::from(month == 2 && is_leap(year));
        days >= day
    }

    /// Returns (month, day, year).
    /// Arithmetic uses 32-bit wrapping with 64-bit intermediate steps.
    pub fn mdy(&self) -> (u32, u32, u32) {
        let t = self.jday.wrapping_mul(4).wrapping_sub(0x690c7d);
        let q = t / 146097;
        let e = q.wrapping_mul(146097u32.wrapping_neg()).wrapping_add(t) | 3;
        let yc = e / 1461;
        let v = (u64::from(e) + 4 - u64::from(yc.wrapping_mul(1461))) >> 2;
        let m0 = ((v * 5).trunc::<u32>()).wrapping_sub(3) / 153;
        let day = ((v * 5 + 2).wrapping_sub(u64::from(m0.wrapping_mul(153))) / 5).trunc::<u32>();
        let year = q.wrapping_mul(100).wrapping_add(yc);
        if m0 <= 9 { (m0 + 3, day, year) } else { (m0 - 9, day, year.wrapping_add(1)) }
    }

    /// The year of this date.
    pub fn year(&self) -> u32 {
        self.mdy().2
    }

    /// The month of this date.
    pub fn month(&self) -> u32 {
        self.mdy().0
    }

    /// The day of the month of this date.
    pub fn day_of_month(&self) -> u32 {
        self.mdy().1
    }

    /// Day of the year: the julian day minus the julian day of 31 December of the previous year.
    pub fn day_of_year(&self) -> u32 {
        let y = self.year();
        self.jday.wrapping_sub(Self::to_jday(12, 31, y.wrapping_sub(1)))
    }

    /// Day of the year on which the given month starts, in this date's year.
    /// Returns 0 for a month outside 1 to 12.
    pub fn first_day_of_month(&self, month: u32) -> u32 {
        let idx = month.wrapping_sub(1);
        if idx > 11 {
            return 0;
        }
        let d = FIRST_DAY_OF_EACH_MONTH[idx as usize];
        if month >= 3 { d + u32::from(is_leap(self.year())) } else { d }
    }

    /// Sets the date from a month, day and year.
    pub fn set(&mut self, month: u32, day: u32, year: u32) {
        self.jday = Self::to_jday(month, day, year);
    }

    /// Sets the date from a julian day number.
    pub fn set_jday(&mut self, jday: u32) {
        self.jday = jday;
    }

    /// Sets the date from a three-letter month name, day and year.
    /// If several names match, the last one wins; if none matches, January is used.
    pub fn set_named(&mut self, month: &str, day: u32, year: u32) {
        let mut m = 1;
        for (i, name) in ABBREVIATED_3CHAR_MONTHS.iter().enumerate() {
            if eq_ignore_case_3(name.as_bytes(), month.as_bytes()) {
                m = i.trunc::<u32>() + 1;
            }
        }
        self.jday = Self::to_jday(m, day, year);
    }

    pub fn jday(&self) -> u32 {
        self.jday
    }

    /// Writes the date into `out` in one of the formats; format 0 is treated as format 1.
    pub fn date_string(&self, out: &mut EngineString, format: u32) {
        let (m, d, y) = self.mdy();
        let s = match if format != 0 { format } else { 1 } {
            1 | 0xffff_ffff => format!("{m}/{d}/{y:>4}"),
            3 | 4 | 10 | 11 => format!("{d}.{m}.{y:>4}"),
            7 | 8 | 14 => format!("{d}-{m}-{y:>4}"),
            9 => format!("{y:>4}.{m}.{d}"),
            15 => format!("{y:>4}/{m}/{d}"),
            _ => format!("{d}/{m}/{y:>4}"),
        };
        *out = EngineString::from_str(&s);
    }

    /// Currently writes nothing.
    pub fn name_of_day_string(&self, _out: &mut EngineString, _day: u32) {}

    /// Currently writes nothing.
    pub fn name_of_month_string(&self, _out: &mut EngineString, _month: u32) {}
}

impl std::fmt::Display for JulianDate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (m, d, y) = self.mdy();
        write!(f, "{m}/{d}/{y}")
    }
}

/// Slots of the `DateInterface` COM interface, as implemented by [`SharedDate`].
/// Interface ID 0x43378255 (1127711317).
pub const IID_IGZ_DATE: u32 = 0x43378255;
/// DateInterface. Lives here, next to its implementer [`SharedDate`]; av_iface re-exports it.
pub trait DateInterface: Object {
    // Slot 3: set from two u32 arguments; returns u32.
    fn set(&self, day: u32, mut_day_index: u32) -> u32;
    /// Slot 4: set from three u32 arguments.
    fn set_2(&self, month: u32, day: u32, year: u32);
    /// Slot 5: set from an `Time` reference; returns u32.
    fn set_3(&self, time: &Time) -> u32;
    /// Slot 6: set from a single u32; returns nothing.
    fn set_4(&self, julian_day: u32);
    /// Slot 7: set from a three-letter month name, day and year.
    fn set_5(&self, month_name: &str, day: u32, year: u32);
    /// Slot 8: copies another date and returns the copy.
    fn copy(&self, other: &dyn DateInterface) -> &dyn DateInterface;
    /// Slot 9: returns a new date holding the same day.
    fn clone(&self) -> Rc<dyn DateInterface>;
    /// Slot 10: between two other dates; returns u32.
    fn between(&self, start: &dyn DateInterface, end: &dyn DateInterface) -> u32;
    /// Slot 11: compares this date with another; returns u32.
    fn compare_to(&self, other: &dyn DateInterface) -> u32;
    /// Slot 12: day of the week; returns u32.
    fn week_day(&self) -> u32;
    /// Slot 13: the year; returns u32.
    fn year(&self) -> u32;
    /// Slot 14: the day of the year.
    fn day_of_year(&self) -> u32;
    /// Slot 15: the day of the month; returns u32.
    fn day_of_month(&self) -> u32;
    /// Slot 16: the first day of this date's month, taking no argument.
    fn first_day_of_month(&self) -> u32;
    /// Slot 17: the first day of the given month, taking a u32 month.
    fn first_day_of_month_2(&self, month: u32) -> u32;
    /// Slot 18: hash of the date; returns u32.
    fn hash(&self) -> u32;
    fn is_valid(&self) -> bool;
    fn leap(&self) -> u32;
    fn max_date(&self, other: &dyn DateInterface, out: &dyn DateInterface) -> u64;
    fn min_date(&self, other: &dyn DateInterface, out: &dyn DateInterface) -> u64;
    fn month(&self) -> u32;
    fn previous(&self, days: u32, out: &dyn DateInterface) -> u64;
    fn year_last_two_digits(&self) -> u32;
    fn day_number(&self) -> u32;
    fn lt(&self, other: &dyn DateInterface) -> bool;
    fn le(&self, other: &dyn DateInterface) -> bool;
    fn gt(&self, other: &dyn DateInterface) -> bool;
    fn ge(&self, other: &dyn DateInterface) -> bool;
    fn eq(&self, other: &dyn DateInterface) -> bool;
    fn ne(&self, other: &dyn DateInterface) -> bool;
    fn sub_date(&self, other: &dyn DateInterface) -> u32;
    fn add_date(&self, other: &dyn DateInterface) -> u32;
    fn sub_days(&self, days: i32) -> u32;
    fn add_days(&self, days: i32) -> u32;
    fn inc(&self) -> &dyn DateInterface;
    fn dec(&self) -> &dyn DateInterface;
    fn add_assign_days(&self, days: i32) -> &dyn DateInterface;
    fn sub_assign_days(&self, days: i32) -> &dyn DateInterface;
    fn date_string(&self, out: &mut EngineString, format: u32);
    fn day_within_month(&self, month: u32, day: u32, year: u32) -> u32;
    fn days_in_year(&self, year: u32) -> u32;
    fn jday(&self, month: u32, day: u32, year: u32) -> u32;
    fn leap_year(&self, year: u32) -> bool;
}
crate::interface_id!(dyn DateInterface = IID_IGZ_DATE);

/// Layout: an embedded `JulianDate` sits at offset 0 (its Julian day at offset 0x8), the `DateInterface` interface subobject at offset 0x10, and the reference count at offset 0x18; the struct is 0x20 bytes.
/// Querying interface ID 1 or 0x43378255 (`DateInterface`) returns the `DateInterface` subobject.
/// Held by value (on the stack and as members, built with `SharedDate::new`) or shared (`SharedDate::new_rc`, which Clone hands out). Only the shared form can answer the interface lookup, since it needs the `Rc`.
pub struct SharedDate {
    /// The julian day.
    jday: Cell<u32>,
    /// Count of references held to this date. The Rc owns the memory.
    /// Kept as a real count (observable): the date tests read it (`tests/date.rs`).
    refs: Cell<u32>,
}

impl Default for SharedDate {
    /// Defaults to day 0 rather than reading the wall clock; callers that want today's date use [`SharedDate::today`].
    fn default() -> Self {
        Self::new(0)
    }
}

impl std::fmt::Debug for SharedDate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GZDate({})", self.jday.get())
    }
}

impl SharedDate {
    /// Stores the given Julian day as is, with a reference count of 0.
    pub fn new(jday: u32) -> Self {
        Self { jday: Cell::new(jday), refs: Cell::new(0) }
    }

    /// Converts `tm`-style fields (month counted from 0, day of month, year counted from 1900) to a Julian day as `Jday(tm_mon + 1, tm_mday, tm_year + 1900)`.
    pub fn today(tm_mon: i32, tm_mday: i32, tm_year: i32) -> Self {
        Self::from_mdy((tm_mon + 1).cast_unsigned(), tm_mday.cast_unsigned(), (tm_year + 1900).cast_unsigned())
    }

    /// Builds the date from a month, day and year, converting them with the Julian day calculation.
    pub fn from_mdy(month: u32, day: u32, year: u32) -> Self {
        Self::new(JulianDate::to_jday(month, day, year))
    }

    pub fn from_rz(d: &JulianDate) -> Self {
        Self::new(d.jday())
    }

    /// Copies the other date's day number; the copy constructor does the same.
    pub fn from_date(d: &dyn DateInterface) -> Self {
        Self::new(d.day_number())
    }

    /// A shared SharedDate (what `new SharedDate` + the interface lookup give).
    pub fn new_rc(jday: u32) -> Rc<Self> {
        Rc::new(Self::new(jday))
    }

    /// The JulianDate base.
    pub fn rz(&self) -> JulianDate {
        JulianDate::from_jday(self.jday.get())
    }

    /// Returns (month, day, year), decoded from the Julian day by the embedded `JulianDate`.
    pub fn mdy(&self) -> (u32, u32, u32) {
        self.rz().mdy()
    }

    /// Converts a time in seconds to a Julian day: 0 stays 0, otherwise `t / 86400 + 2415386`, computed as an exact u32 division using a multiply-and-shift.
    pub fn set_time_seconds(&self, t: u32) -> u32 {
        let v = if t == 0 { 0 } else { t / 86400 + 2415386 };
        self.jday.set(v);
        v
    }

    /// Post-increment: returns a copy of the old date, then advances this date by one day.
    pub fn post_inc(&self) -> SharedDate {
        let old = SharedDate::new(self.jday.get());
        self.jday.set(self.jday.get().wrapping_add(1));
        old
    }

    /// Post-decrement: returns a copy of the old date, then moves this date back one day.
    pub fn post_dec(&self) -> SharedDate {
        let old = SharedDate::new(self.jday.get());
        self.jday.set(self.jday.get().wrapping_sub(1));
        old
    }

    fn week_day0(&self) -> u32 {
        (self.jday.get().wrapping_add(1) % 7 + 6) % 7
    }
}

impl Object for SharedDate {
    // Answers interface IDs 1 and DateInterface; on success, adds a reference before returning.
    crate::interfaces! { SharedDate {
        dyn crate::Object,
        dyn crate::date::DateInterface,
    } }
}

impl DateInterface for SharedDate {
    /// Sets the date from a day number and a year, delegating to [`JulianDate::from_day_year`]. Returns the stored day.
    fn set(&self, day_of_year: u32, full_year: u32) -> u32 {
        let v = JulianDate::day_year_to_jday(day_of_year, full_year);
        self.jday.set(v);
        v
    }
    /// Sets the date from month, day and year, computing the Julian day as `Jday(m, d, y)`.
    fn set_2(&self, month_num: u32, day_of_month: u32, year_num: u32) {
        self.jday.set(JulianDate::to_jday(month_num, day_of_month, year_num));
    }
    /// Sets the date from a time value, using the time's leading field (offset 0) through [`SharedDate::set_time_seconds`].
    fn set_3(&self, rz_time: &Time) -> u32 {
        self.set_time_seconds(rz_time.seconds)
    }
    fn set_4(&self, julian_day: u32) {
        self.jday.set(julian_day);
    }
    /// Sets the date from a string and two numbers, delegating to the `JulianDate` setter.
    fn set_5(&self, month_name: &str, day: u32, year: u32) {
        let mut d = self.rz();
        d.set_named(month_name, day, year);
        self.jday.set(d.jday());
    }
    /// Copies the other date by setting this date's day to the other's day number.
    fn copy(&self, source: &dyn DateInterface) -> &dyn DateInterface {
        self.set_4(source.day_number());
        self
    }
    /// Clones this date into a new shared handle holding the same day, with a reference count of 1.
    fn clone(&self) -> Rc<dyn DateInterface> {
        let d = SharedDate::new_rc(self.jday.get());
        d.refs.set(1);
        d
    }
    /// Returns true when this date lies within the closed range between the two given dates, in either order.
    fn between(&self, first: &dyn DateInterface, second: &dyn DateInterface) -> u32 {
        let a = first.day_number();
        let b = second.day_number();
        let (lo, hi) = if a > b { (b, a) } else { (a, b) };
        let v = self.jday.get();
        u32::from(v >= lo && v <= hi)
    }
    /// Compares with another date, returning -1, 0 or 1 as an unsigned value.
    fn compare_to(&self, rhs: &dyn DateInterface) -> u32 {
        let o = rhs.day_number();
        let v = self.jday.get();
        if v >= o { u32::from(v > o) } else { u32::MAX }
    }
    /// Returns the day of the week from the Julian day, using `((jday + 1) % 7 + 6) % 7 + 1`.
    fn week_day(&self) -> u32 {
        self.week_day0() + 1
    }
    crate::delegate! { to self.rz();
        fn year(&self) -> u32;
        fn day_of_year(&self) -> u32;
        fn day_of_month(&self) -> u32;
    }
    /// Returns the first day of this date's month.
    fn first_day_of_month(&self) -> u32 {
        let d = self.rz();
        d.first_day_of_month(d.month())
    }
    /// Returns the first day of the month given by the argument.
    fn first_day_of_month_2(&self, month_index: u32) -> u32 {
        self.rz().first_day_of_month(month_index)
    }
    /// The hash value is the day.
    fn hash(&self) -> u32 {
        self.jday.get()
    }
    /// A date is valid when its Julian day is non-zero.
    fn is_valid(&self) -> bool {
        self.jday.get() != 0
    }
    /// Whether this date falls in a leap year.
    fn leap(&self) -> u32 {
        u32::from(is_leap(self.rz().year()))
    }
    /// Writes the later of this date and `other` into `out`; `other` is chosen only if strictly later. Always returns 0, which callers do not use.
    fn max_date(&self, other_date: &dyn DateInterface, out_date: &dyn DateInterface) -> u64 {
        let o = other_date.day_number();
        let v = if o > self.jday.get() { o } else { self.jday.get() };
        out_date.copy(&SharedDate::new(v));
        0
    }
    /// Like the max variant, but writes the earlier of the two dates into `out`; `other` is chosen only if strictly earlier.
    fn min_date(&self, other_date: &dyn DateInterface, out_date: &dyn DateInterface) -> u64 {
        let o = other_date.day_number();
        let v = if o < self.jday.get() { o } else { self.jday.get() };
        out_date.copy(&SharedDate::new(v));
        0
    }
    fn month(&self) -> u32 {
        self.rz().month()
    }
    /// Writes into `out` the date of weekday `wd` relative to this date, using `jday + wd - weekday0 + (weekday0 < wd - 1 ? -8 : -1)` in unsigned 32-bit arithmetic.
    fn previous(&self, target_day: u32, out_date: &dyn DateInterface) -> u64 {
        let w = self.week_day0();
        let adj = if w < target_day.wrapping_sub(1) { 0xffff_fff8u32 } else { 0xffff_ffff };
        let v = self.jday.get().wrapping_add(target_day).wrapping_sub(w).wrapping_add(adj);
        out_date.copy(&SharedDate::new(v));
        0
    }
    /// Returns the last two digits of the year, as `Year() % 100`.
    fn year_last_two_digits(&self) -> u32 {
        self.rz().year() % 100
    }
    /// Returns the day number.
    fn day_number(&self) -> u32 {
        self.jday.get()
    }
    /// Less-than, comparing day numbers as unsigned values.
    fn lt(&self, other_date: &dyn DateInterface) -> bool {
        self.jday.get() < other_date.day_number()
    }
    fn le(&self, other_date: &dyn DateInterface) -> bool {
        self.jday.get() <= other_date.day_number()
    }
    fn gt(&self, other_date: &dyn DateInterface) -> bool {
        self.jday.get() > other_date.day_number()
    }
    fn ge(&self, other_date: &dyn DateInterface) -> bool {
        self.jday.get() >= other_date.day_number()
    }
    fn eq(&self, other_date: &dyn DateInterface) -> bool {
        self.jday.get() == other_date.day_number()
    }
    fn ne(&self, other_date: &dyn DateInterface) -> bool {
        self.jday.get() != other_date.day_number()
    }
    /// Returns the difference in days, `jday - other`, wrapping on underflow.
    fn sub_date(&self, rhs_date: &dyn DateInterface) -> u32 {
        self.jday.get().wrapping_sub(rhs_date.day_number())
    }
    fn add_date(&self, delta_date: &dyn DateInterface) -> u32 {
        self.jday.get().wrapping_add(delta_date.day_number())
    }
    fn sub_days(&self, day_count: i32) -> u32 {
        self.jday.get().wrapping_sub(day_count.cast_unsigned())
    }
    fn add_days(&self, day_count: i32) -> u32 {
        self.jday.get().wrapping_add(day_count.cast_unsigned())
    }
    fn inc(&self) -> &dyn DateInterface {
        self.jday.set(self.jday.get().wrapping_add(1));
        self
    }
    fn dec(&self) -> &dyn DateInterface {
        self.jday.set(self.jday.get().wrapping_sub(1));
        self
    }
    fn add_assign_days(&self, day_count: i32) -> &dyn DateInterface {
        self.jday.set(self.jday.get().wrapping_add(day_count.cast_unsigned()));
        self
    }
    fn sub_assign_days(&self, day_count: i32) -> &dyn DateInterface {
        self.jday.set(self.jday.get().wrapping_sub(day_count.cast_unsigned()));
        self
    }
    /// Formats the date into `out` using the second argument, building the text in a temporary string first and then copying it across.
    fn date_string(&self, out_string: &mut EngineString, format_code: u32) {
        let mut s = EngineString::new();
        self.rz().date_string(&mut s, format_code);
        out_string.copy_from(&s);
    }
    /// Returns the day within the month for the given date components.
    fn day_within_month(&self, month: u32, day: u32, year: u32) -> u32 {
        u32::from(JulianDate::day_within_month(month, day, year))
    }
    /// Returns the number of days in the given year: 366 or 365.
    fn days_in_year(&self, year: u32) -> u32 {
        if is_leap(year) { 366 } else { 365 }
    }
    /// Returns the Julian day number for the given date components.
    fn jday(&self, year: u32, month: u32, day_of_month: u32) -> u32 {
        JulianDate::to_jday(year, month, day_of_month)
    }
    /// Returns whether the given year is a leap year.
    fn leap_year(&self, year: u32) -> bool {
        is_leap(year)
    }
}

#[cfg(test)]
mod tests;
