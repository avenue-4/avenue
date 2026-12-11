//! A message has a numeric level; a back end shows it when `GetOutputLevel(group) > level`. `Output(group, fmt)` uses level 0.
//! Two string scales map names to output levels, shifted by one:
//!
//! | name        | filter scale | log scale |
//! |-------------|--------------|-----------|
//! | `all`       | 0            | `INT_MAX`   |
//! | `none`      | `INT_MAX`      | 0         |
//! | `errors`    | 1            | 2         |
//! | ...         | i            | i + 1     |
//! | `debug`     | 7            | 8         |
//! | `"<n>..."`  | atoi + 1     | atoi + 1  |
//!
//! So `logLevel:warnings` (4) shows messages of level 0..=3, and `filterLevel:warnings` (3) shows 0..=2.

use crate::ids::LEVEL_DEFAULT;
use framework::cast::*;

/// Level names in an anonymous (module-private) constant: seven names followed by NULL.
pub const LOG_LEVEL_NAMES: [&str; 7] =
    ["errors", "errorsPlus", "warnings", "warningsPlus", "info", "infoPlus", "debug"];

pub const INVALID_LEVEL_STRING: &str = "invalid filter level";

fn starts_with_digit(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_digit)
}

/// Mac libc `atoi` (`(int)strtol(s, NULL, 10)`) for a string that starts with
/// a digit: past `LONG_MAX` strtol saturates, and the cast keeps the low 32
/// bits (so 20 nines give -1, and the level `atoi + 1` becomes 0).
fn atoi_digits(s: &str) -> i32 {
    let mut v: u64 = 0;
    for c in s.bytes() {
        if !c.is_ascii_digit() {
            break;
        }
        if let Some(x) =
            v.checked_mul(10).and_then(|x| x.checked_add(u64::from(c - b'0'))).filter(|&x| i64::try_from(x).is_ok())
        {
            v = x;
        } else {
            v = i64::MAX as u64;
            break;
        }
    }
    v.cast_signed().trunc::<i32>()
}

/// Index (0-based) of `s` in [`LOG_LEVEL_NAMES`], compared with `strcasecmp`.
fn name_index(s: &str) -> Option<usize> {
    LOG_LEVEL_NAMES.iter().position(|n| n.eq_ignore_ascii_case(s))
}

/// `FilterLevelFromString`. `None`/empty and unknown names give -1.
pub fn filter_level_from_string(s: Option<&str>) -> i32 {
    let Some(s) = s.filter(|s| !s.is_empty()) else { return -1 };
    if starts_with_digit(s) {
        return atoi_digits(s).wrapping_add(1);
    }
    if s.eq_ignore_ascii_case("none") {
        return LEVEL_DEFAULT;
    }
    if s.eq_ignore_ascii_case("all") {
        return 0;
    }
    name_index(s).map_or(-1, |i| i.trunc::<i32>() + 1)
}

/// `StringFromFilterLevel`.
pub fn string_from_filter_level(n: i32) -> &'static str {
    if n == 0 {
        return "all";
    }
    if n == LEVEL_DEFAULT {
        return "none";
    }
    let i = n.wrapping_sub(1).cast_unsigned();
    if i <= 6 { LOG_LEVEL_NAMES[i as usize] } else { INVALID_LEVEL_STRING }
}

/// `LogLevelFromString`.
pub fn log_level_from_string(s: Option<&str>) -> i32 {
    let Some(s) = s.filter(|s| !s.is_empty()) else { return -1 };
    if starts_with_digit(s) {
        return atoi_digits(s).wrapping_add(1);
    }
    if s.eq_ignore_ascii_case("none") {
        return 0;
    }
    if s.eq_ignore_ascii_case("all") {
        return LEVEL_DEFAULT;
    }
    name_index(s).map_or(-1, |i| i.trunc::<i32>() + 2)
}

/// `StringFromLogLevel` (note: the same "invalid filter level" text).
pub fn string_from_log_level(n: i32) -> &'static str {
    if n == LEVEL_DEFAULT {
        return "all";
    }
    if n == 0 {
        return "none";
    }
    let i = n.wrapping_sub(2).cast_unsigned();
    if i <= 6 { LOG_LEVEL_NAMES[i as usize] } else { INVALID_LEVEL_STRING }
}

/// What `DumpOutputLevels` prints after "showing ": `StringFromLogLevel(n)`,
/// prefixed with `">= "` unless `n` is 0 or `INT_MAX`.
pub fn level_description(n: i32) -> String {
    let s = string_from_log_level(n);
    if n != 0 && n != LEVEL_DEFAULT { format!(">= {s}") } else { s.to_string() }
}

/// Message level -> `tracing` level for the tracing back end. Levels follow
/// the filter scale (`errors` = 1 ... `debug` = 7); 0 is what
/// `Output(group, fmt)` uses for "always".
pub fn tracing_level(level: i32) -> tracing::Level {
    match level {
        i32::MIN..=2 => tracing::Level::ERROR,
        3 | 4 => tracing::Level::WARN,
        5 | 6 => tracing::Level::INFO,
        7 => tracing::Level::DEBUG,
        _ => tracing::Level::TRACE,
    }
}

#[cfg(test)]
mod tests;
