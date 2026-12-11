use super::*;

#[test]
fn filter_scale() {
    assert_eq!(filter_level_from_string(None), -1);
    assert_eq!(filter_level_from_string(Some("")), -1);
    assert_eq!(filter_level_from_string(Some("all")), 0);
    assert_eq!(filter_level_from_string(Some("NONE")), i32::MAX);
    assert_eq!(filter_level_from_string(Some("errors")), 1);
    assert_eq!(filter_level_from_string(Some("WarningsPlus")), 4);
    assert_eq!(filter_level_from_string(Some("debug")), 7);
    assert_eq!(filter_level_from_string(Some("3")), 4);
    assert_eq!(filter_level_from_string(Some("12abc")), 13);
    assert_eq!(filter_level_from_string(Some("-1")), -1);
    assert_eq!(filter_level_from_string(Some("verbose")), -1);
    assert_eq!(string_from_filter_level(0), "all");
    assert_eq!(string_from_filter_level(i32::MAX), "none");
    assert_eq!(string_from_filter_level(1), "errors");
    assert_eq!(string_from_filter_level(7), "debug");
    assert_eq!(string_from_filter_level(8), INVALID_LEVEL_STRING);
    assert_eq!(string_from_filter_level(-1), INVALID_LEVEL_STRING);
}

/// `atoi` is `(int)strtol`: inside `long` the low 32 bits, past it
/// `LONG_MAX` (-> -1); `+ 1` then wraps like the original `int` add.
#[test]
fn numeric_levels_follow_strtol() {
    assert_eq!(filter_level_from_string(Some("4294967296")), 1);
    assert_eq!(filter_level_from_string(Some("2147483647")), i32::MIN);
    assert_eq!(filter_level_from_string(Some("99999999999999999999")), 0);
    assert_eq!(log_level_from_string(Some("18446744073709551619x")), 0);
    assert_eq!(log_level_from_string(Some("9223372036854775807")), 0);
}

#[test]
fn log_scale() {
    assert_eq!(log_level_from_string(Some("none")), 0);
    assert_eq!(log_level_from_string(Some("all")), i32::MAX);
    assert_eq!(log_level_from_string(Some("errors")), 2);
    assert_eq!(log_level_from_string(Some("debug")), 8);
    assert_eq!(log_level_from_string(Some("5")), 6);
    assert_eq!(string_from_log_level(2), "errors");
    assert_eq!(string_from_log_level(8), "debug");
    assert_eq!(string_from_log_level(1), INVALID_LEVEL_STRING);
    assert_eq!(string_from_log_level(9), INVALID_LEVEL_STRING);
}

#[test]
fn round_trips() {
    for (i, name) in LOG_LEVEL_NAMES.iter().enumerate() {
        assert_eq!(string_from_filter_level(filter_level_from_string(Some(name))), *name);
        assert_eq!(string_from_log_level(log_level_from_string(Some(name))), *name);
        assert_eq!(log_level_from_string(Some(name)), filter_level_from_string(Some(name)) + 1, "{i}");
    }
}

#[test]
fn descriptions() {
    assert_eq!(level_description(i32::MAX), "all");
    assert_eq!(level_description(0), "none");
    assert_eq!(level_description(4), ">= warnings");
    assert_eq!(level_description(-1), ">= invalid filter level");
}
