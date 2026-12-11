use super::*;

/// Checks the float-to-English-string conversion in `FtoaEnglishA`, using the `fcvt` stand-in and the same arguments `ConvertToString` uses (64, 24).
/// The expected strings are what the algorithm produces, quirks included (the doubled '.', the '-' repeated per leading zero).
#[test]
fn ftoa_english_matches_the_original_algorithm() {
    for (x, s) in [
        (0.0, "00..00000000000000000000000"),
        (1.0, "1..00000000000000000000000"),
        (2.5, "2..50000000000000000000000"),
        (-2.5, "--2..50000000000000000000000"),
        (0.5, "05..00000000000000000000000"),
        (-0.5, "-0-5..00000000000000000000000"),
        (3.14, "3..14000000000000012434497"),
        (100.0, "1..00000000000000000000000"),
        (1e30, "1..00000000000000001988462"),
        (1e-5, "01..00000000000000008180305"),
        (-1e-300, "-0-1..00000000000000002505909"),
        (123456.789, "1..23456789000000004307366"),
        (0.1, "01..00000000000000005551115"),
        (42.0, "4..20000000000000000000000"),
        (f64::INFINITY, ".0inf"),
        (f64::NAN, ".0nan"),
    ] {
        assert_eq!(ftoa_english(x, 64, 24), (true, s.to_string()), "{x}");
    }
}

#[test]
fn fcvt_is_the_mac_sprintf_shim() {
    // `decpt` is the index of '.', and the sign counts.
    let (buf, decpt, neg) = mac_fcvt(3, -2.5);
    assert_eq!((buf.as_slice(), decpt, neg), (&b"-2.500e+00"[..], 2, true));
    assert_eq!(mac_fcvt(2, f64::INFINITY).1, -1);
}

#[test]
fn atoi64_parses_signed_decimal() {
    assert_eq!(atoi64(b"  -42x"), -42);
    assert_eq!(atoi64(b"+7"), 7);
    assert_eq!(atoi64(b""), 0);
    assert_eq!(atoi64(b"abc"), 0);
    assert_eq!(atoi64(b"18446744073709551615"), -1); // wraps
}

#[test]
fn atou64_hex_reads_up_to_16_digits() {
    assert_eq!(atou64_hex(b"0x1F"), 0x1f);
    assert_eq!(atou64_hex(b"ffffffffffffffff0"), u64::MAX); // 16 digits max
    assert_eq!(atou64_hex(b"zz"), 0);
}

#[test]
fn atof_english() {
    assert_eq!(parse_float_english(b"2.5"), 2.5);
    assert_eq!(parse_float_english(b"-1e3"), -1000.0);
    assert_eq!(parse_float_english(b"5e-1"), 0.5);
    // stops at the second '.': the shape FtoaEnglish produces.
    assert_eq!(parse_float_english(b"2..5"), 2.0);
    assert_eq!(parse_float_english(b"x"), 0.0);
}
