//! Helpers the cookie manager relies on: the separated-list splitter and the date-string parsers used to read a cookie's `Expires` value.

/// `isspace` in the C locale (what sscanf's `%s` skips and stops at): space, \t, \n, \v, \f, \r.
use framework::cast::*;
fn is_c_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// The tokens `sscanf(s, "%s%s...")` would store, at most `max` of them (the C string ends at
/// the first NUL).
fn scan_tokens(s: &[u8], max: usize) -> Vec<Vec<u8>> {
    let s = s.split(|&c| c == 0).next().unwrap_or(&[]);
    s.split(|&c| is_c_space(c)).filter(|t| !t.is_empty()).take(max).map(<[u8]>::to_vec).collect()
}

/// `atoi`: optional blanks and sign, then digits (strtol clamped to the `long` range, then
/// truncated to `int`).
fn atoi(s: &[u8]) -> i32 {
    let mut i = 0;
    while i < s.len() && is_c_space(s[i]) {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
        neg = s[i] == b'-';
        i += 1;
    }
    let mut v: i64 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add(i64::from(s[i] - b'0'));
        i += 1;
    }
    (if neg { -v } else { v }).trunc::<i32>()
}

/// The decimal value `atoi` gives, as the unsigned the callers store.
pub fn c_atoi(s: &[u8]) -> i32 {
    atoi(s)
}

fn trim_blanks(s: &mut Vec<u8>) {
    while !s.is_empty() && (s[0] == b' ' || s[0] == b'\t') {
        s.remove(0);
    }
    while !s.is_empty() && (s[s.len() - 1] == b' ' || s[s.len() - 1] == b'\t') {
        s.pop();
    }
}

/// Splits `input` at `sep` into up to `max` strings; all `max` slots are cleared first.
/// With `quotes`, a double quote toggles a quoted stretch: the quote itself is dropped and `sep` does not split inside it.
/// With `trim`, each piece loses its leading and trailing blanks (space, tab).
/// Returns the number of pieces (a trailing empty piece is not counted).
/// When no piece comes out (nothing but quotes), the whole input goes to slot 0 (trimmed when `trim`) and 0 is returned, as is an empty input.
pub fn get_separated_string_list(input: &[u8], max: u32, quotes: bool, sep: u8, trim: bool) -> (u32, Vec<Vec<u8>>) {
    let mut out: Vec<Vec<u8>> = vec![Vec::new(); max as usize];
    if max == 0 {
        return (0, out);
    }
    if !input.is_empty() {
        let mut i = 0usize;
        let mut in_quote = false;
        let mut n = 0;
        'chars: for (pos, &ch) in input.iter().enumerate() {
            if quotes && ch == b'"' {
                in_quote = !in_quote;
            } else if !in_quote && ch == sep {
                if trim {
                    trim_blanks(&mut out[i]);
                }
                if quotes {
                    let s = &mut out[i];
                    if s.len() >= 2 && s[0] == b'"' && s[s.len() - 1] == b'"' {
                        s.remove(0);
                        let l = s.len();
                        s.remove(l - 1);
                    }
                }
                i += 1;
                if i >= max as usize {
                    n = i;
                    break 'chars;
                }
            } else {
                out[i].push(ch);
            }
            if pos + 1 == input.len() {
                if out[i].is_empty() {
                    n = i;
                } else {
                    if trim {
                        trim_blanks(&mut out[i]);
                    }
                    i += 1;
                    n = i;
                }
            }
        }
        if n != 0 {
            return (n.trunc::<u32>(), out);
        }
    }
    if input.is_empty() {
        return (0, out);
    }
    out[0] = input.to_vec();
    if trim {
        trim_blanks(&mut out[0]);
    }
    (0, out)
}

/// Short and long weekday names and short month names; the week starts on Monday.
pub const SZ_SHORT_WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const SZ_LONG_WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
pub const SZ_SHORT_MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/// Days elapsed before each month begins, in a non-leap year.
pub const N_DAYS_AT_BEGINNING_OF_MONTHS: [u32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];

/// The fields produced by parsing a date string, one per output value, in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParsedDateTime {
    /// 1 = Monday .. 7 = Sunday, 0 when the name is unknown.
    pub weekday: u32,
    pub mday: u32,
    /// 1..12, 0 when the name is unknown.
    pub month: u32,
    pub year: u32,
    /// `mday + (1 or 2 for a leap year) + days before the month` (not `tm_yday`).
    pub yday: u32,
    pub hour: u32,
    pub min: u32,
    pub sec: u32,
}

/// Classifies a date string: 1 = RFC 1123 ("Sun, 06 Nov 1994 08:49:37 GMT"), 2 = RFC 850 with a two-digit year, 3 = RFC 850 with a four-digit year, 4 = asctime ("Sun Nov  6 08:49:37 1994"), 0 = none.
/// Decided from the length (at most 47), the position of the first ',' and the word count.
/// The RFC 850 kinds test byte 9 / 11 of the second word; for a word shorter than 9 characters that byte lies past the word's end, so it is read as NUL and such a word is classed as type 2.
pub fn get_date_type_from_string(s: &[u8]) -> u32 {
    let len = s.len().trunc::<u32>();
    let comma = s.iter().position(|&c| c == b',').map_or(u32::MAX, framework::cast::IntCast::trunc::<u32>);
    if len > 47 {
        return 0;
    }
    if comma < len {
        if comma != 3 {
            if len.wrapping_sub(30) <= 5 {
                let t = scan_tokens(s, 4);
                if t.len() != 4 {
                    return 0;
                }
                let at = |i: usize| t[1].get(i).copied().unwrap_or(0);
                if at(9) == 0 {
                    return 2;
                }
                if at(11) == 0 {
                    return 3;
                }
                return 0;
            }
            return 0;
        }
    } else {
        if len != 24 {
            return 0;
        }
        if scan_tokens(s, 5).len() == 5 {
            return 4;
        }
    }
    if len != 29 {
        return 0;
    }
    if scan_tokens(s, 6).len() != 6 {
        let mut c = s.to_vec();
        c[11] = 32;
        c[7] = 32;
        if scan_tokens(&c, 6).len() != 6 {
            return 0;
        }
    }
    1
}

fn index_of(table: &[&str], tok: &[u8]) -> u32 {
    table
        .iter()
        .position(|n| n.as_bytes().eq_ignore_ascii_case(tok.split(|&c| c == 0).next().unwrap_or(&[])))
        .map_or(0, |i| i.trunc::<u32>() + 1)
}

/// The shared tail of `ParseDateTimeString`: two-digit years pivot at 50 (50..=99 -> 19xx,
/// below 50 -> 20xx), then `yday` from the leap flag (2 for a leap year, else 1) and the
/// month table. Month 0 indexes the table at -1 in the original (a wild read); here 0.
fn finish(d: &mut ParsedDateTime) {
    if d.year >= 50 {
        if d.year <= 99 {
            d.year += 1900;
        }
    } else {
        d.year += 2000;
    }
    let leap = if (d.year.trailing_zeros() >= 2 && d.year % 100 != 0) || d.year % 400 == 0 { 2 } else { 1 };
    let before = if d.month == 0 { 0 } else { N_DAYS_AT_BEGINNING_OF_MONTHS[(d.month - 1) as usize] };
    d.yday = d.mday.wrapping_add(leap + before);
}

/// Classifies the string with `get_date_type_from_string`, then turns the separators at the fixed positions for that kind into blanks on a copy and reads back eight (RFC 1123, RFC 850) or seven (asctime) words.
/// Returns None when the type is 0, the word count is wrong or the string is over 47 characters.
pub fn parse_date_time_string(s: &[u8]) -> Option<ParsedDateTime> {
    let ty = get_date_type_from_string(s);
    if s.len() > 47 {
        return None;
    }
    let mut c = s.to_vec();
    let set = |c: &mut Vec<u8>, i: usize| {
        // The original writes at fixed offsets; one past the end lands on the terminator.
        if i < c.len() {
            c[i] = 32;
        }
    };
    let mut d = ParsedDateTime::default();
    if ty == 1 {
        for i in [3usize, 7, 11, 19, 22] {
            set(&mut c, i);
        }
        let t = scan_tokens(&c, 8);
        if t.len() != 8 {
            return None;
        }
        d.weekday = index_of(&SZ_SHORT_WEEKDAYS, &t[0]);
        d.mday = atoi(&t[1]).cast_unsigned();
        d.month = index_of(&SZ_SHORT_MONTHS, &t[2]);
        d.year = atoi(&t[3]).cast_unsigned();
        finish(&mut d);
        d.hour = atoi(&t[4]).cast_unsigned();
        d.min = atoi(&t[5]).cast_unsigned();
        d.sec = atoi(&t[6]).cast_unsigned();
        return Some(d);
    }
    if ty | 1 == 3 {
        let comma = c.iter().position(|&x| x == b',').map_or(u32::MAX, framework::cast::IntCast::trunc::<u32>);
        let len = c.len().trunc::<u32>();
        if !(comma < len && len > comma + 17) {
            return None;
        }
        let comma = comma as usize;
        set(&mut c, comma);
        set(&mut c, comma + 4);
        let mut last = comma + 17;
        set(&mut c, comma + 8);
        if ty == 2 {
            set(&mut c, comma + 14);
        } else {
            set(&mut c, comma + 16);
            last = comma + 19;
        }
        set(&mut c, last);
        let t = scan_tokens(&c, 8);
        if t.len() != 8 {
            return None;
        }
        d.weekday = index_of(&SZ_LONG_WEEKDAYS, &t[0]);
        d.mday = atoi(&t[1]).cast_unsigned();
        d.month = index_of(&SZ_SHORT_MONTHS, &t[2]);
        d.year = atoi(&t[3]).cast_unsigned();
        finish(&mut d);
        d.hour = atoi(&t[4]).cast_unsigned();
        d.min = atoi(&t[5]).cast_unsigned();
        d.sec = atoi(&t[6]).cast_unsigned();
        return Some(d);
    }
    if ty == 4 {
        let colon = c.iter().position(|&x| x == b':').map_or(u32::MAX, framework::cast::IntCast::trunc::<u32>);
        if colon != u32::MAX {
            set(&mut c, colon as usize);
            set(&mut c, colon as usize + 2);
        }
        let len = c.len().trunc::<u32>();
        if !(colon < len && colon.wrapping_add(2) < len) {
            return None;
        }
        let t = scan_tokens(&c, 7);
        if t.len() != 7 {
            return None;
        }
        d.weekday = index_of(&SZ_SHORT_WEEKDAYS, &t[0]);
        d.month = index_of(&SZ_SHORT_MONTHS, &t[1]);
        d.mday = atoi(&t[2]).cast_unsigned();
        d.hour = atoi(&t[3]).cast_unsigned();
        d.min = atoi(&t[4]).cast_unsigned();
        d.sec = atoi(&t[5]).cast_unsigned();
        d.year = atoi(&t[6]).cast_unsigned();
        finish(&mut d);
        return Some(d);
    }
    None
}

/// Timezone offset in seconds; always 0, since nothing sets it.
const TIMEZONE: i32 = 0;

/// Converts a date string to seconds: parses it, builds a local-time `tm` (sec/min/hour/mday as parsed, month - 1, year - 1900, weekday - 1, yday - 1, DST flag set), runs `mktime` and subtracts the timezone offset.
/// Returns the result as an `i32`, or 0 when the string does not parse.
pub fn time_string_to_seconds(s: &[u8]) -> i32 {
    let Some(d) = parse_date_time_string(s) else { return 0 };
    let mut tm = framework::os::Tm {
        sec: d.sec.cast_signed(),
        min: d.min.cast_signed(),
        hour: d.hour.cast_signed(),
        mday: d.mday.cast_signed(),
        mon: (d.month.cast_signed()).wrapping_sub(1),
        year: (d.year.cast_signed()).wrapping_sub(1900),
        wday: (d.weekday.cast_signed()).wrapping_sub(1),
        yday: (d.yday.cast_signed()).wrapping_sub(1),
        isdst: 1,
    };
    // framework::os::mktime: the C library's mktime (the Mac's returns a long).
    let t = framework::os::mktime(&mut tm);
    (t.trunc::<i32>()).wrapping_sub(TIMEZONE)
}

#[cfg(test)]
mod tests;
