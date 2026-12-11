use super::*;
use framework::cast::*;

#[test]
fn split_token_like_the_original() {
    let mut s = b",2,,0x8a,ETKD".to_vec();
    assert_eq!(split_token(&mut s, b","), b"");
    assert_eq!(split_token(&mut s, b","), b"2");
    assert_eq!(split_token(&mut s, b","), b"");
    assert_eq!(split_token(&mut s, b","), b"0x8a");
    // no separator left: empty token, remainder kept
    assert_eq!(split_token(&mut s, b","), b"");
    assert_eq!(s, b"ETKD");
    assert_eq!(split_token(&mut s, b""), b"ETKD");
}

#[test]
fn number_parsers() {
    assert_eq!(atoi64(b"  -42x"), -42);
    assert_eq!(atoi64(b"+7"), 7);
    assert_eq!(atouint64_hex(b" 0x1F"), 0x1f);
    assert_eq!(atouint64_hex(b"ffffffffffffffffff"), u64::MAX);
    assert_eq!(strtod(b" 1.5abc"), 1.5);
    assert_eq!(strtod(b"-2e3"), -2000.0);
    assert_eq!(strtod(b"1e"), 1.0);
    assert_eq!(strtod(b"abc"), 0.0);
    assert_eq!(strtod(b"0x10"), 16.0);
    assert_eq!(strtod(b"0x1p4"), 16.0);
    assert!(strtod(b"INF").is_infinite());
    assert_eq!(strtod_english(b"12.5e1"), 125.0);
    assert_eq!(strtod_english(b"-3"), -3.0);
    assert_eq!(fmt_f(1.5), "1.500000");
    assert_eq!(fmt_f(-0.0), "-0.000000");
}

/// Expected results of the `x86_64` libc `strtod` and `snprintf`; arm64 produces the same values.
#[test]
fn libc_strtod_probes() {
    let bits = |s: &str| strtod(s.as_bytes()).to_bits();
    for (s, want) in [
        ("nan", 0x7ff8000000000000u64),
        ("nan(123)", 0x7ff800000000007b),
        ("-nan(1)", 0xfff8000000000001),
        ("nan(0x4000000000000)", 0x7ffc000000000000),
        ("nan(0xfffffffffffff)", 0x7fffffffffffffff),
        (concat!("nan(0x1", "0000000000000)"), 0x7ff8000000000000),
        ("nan(18446744073709551616)", 0x7ff8000000000000),
        ("nan(0xFFFFFFFFFFFFFFFFF)", 0x7fffffffffffffff),
        ("nan(010)", 0x7ff8000000000008),
        ("nan(08)", 0x7ff8000000000000),
        ("nan(0X10)", 0x7ff8000000000000),
        ("nan(  5)", 0x7ff8000000000000),
        ("nan(-1)", 0x7ff8000000000000),
        ("nan(123", 0x7ff8000000000000),
        ("nan(1))", 0x7ff8000000000001),
        ("0x1.fffffffffffff8p0", 0x4000000000000000),
        ("0x1.00000000000008p0", 0x3ff0000000000000),
        (concat!("0x1", "0000000000000000"), 0x43f0000000000000),
        ("0x1p-1075", 0x0000000000000000),
        ("0x1p-1074", 0x0000000000000001),
        ("0x1.8p-1074", 0x0000000000000002),
        ("0x0.0000000000001p-1022", 0x0000000000000001),
        ("0x1.8p1024", 0x7ff0000000000000),
        ("0x0p1024", 0x0000000000000000),
        ("-0x0p1024", 0x8000000000000000),
        ("0x.p1", 0),
        ("0x1p", 0x3ff0000000000000),
        ("-0x1.8p1", 0xc008000000000000),
    ] {
        assert_eq!(bits(s), want, "{s}");
    }
    // 16 significant hex digits plus a sticky bit, then f64 -> f32
    assert_eq!((strtod(b"0x1.000001000000081p0").to_f32_lossy()).to_bits(), 0x3F80_0001);
    assert_eq!((strtod(b"nan(0x4000000000000)").to_f32_lossy()).to_bits(), 0x7FE0_0000);
    assert_eq!(fmt_f(f64::from(f32::from_bits(0xFFC0_0000))), "nan");
    assert_eq!(fmt_f(f64::NEG_INFINITY), "-inf");
}

#[test]
fn strtod_english_x86() {
    // __exp10 of the x86_64 libm: one ulp high at 126 and 304
    assert_eq!(strtod_english(b"1e126").to_bits(), 0x5A17_A2EC_C414_A040);
    assert_eq!(strtod_english(b"1e304").to_bits(), 0x7F0D_2A1B_E404_8F91);
    assert_eq!(strtod_english(b"1e125").to_bits(), 1e125f64.to_bits());
    // 0 * inf: the x86 default NaN, sign flipped by a leading '-'
    assert_eq!(strtod_english(b"0e400").to_bits(), X86_DEFAULT_NAN);
    assert_eq!(strtod_english(b"-0e400").to_bits(), 0x7FF8_0000_0000_0000);
    assert_eq!((strtod_english(b"0e400").to_f32_lossy()).to_bits(), 0xFFC0_0000);
}
