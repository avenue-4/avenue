//! Tests of `cstr`: C semantics by hand, the strtod probes measured on the game's libc, and a
//! differential run against the host libc over generated inputs.

use super::*;

#[test]
fn strtoul_basics_and_end_index() {
    assert_eq!(strtoul(b"123abc", 10), (123, 3));
    assert_eq!(strtoul(b"  \t\n+42 ", 10), (42, 7));
    assert_eq!(strtoul(b"abc", 10), (0, 0));
    assert_eq!(strtoul(b"", 10), (0, 0));
    assert_eq!(strtoul(b"   ", 10), (0, 0));
    assert_eq!(strtoul(b"-", 10), (0, 0));
    // a '-' negates in unsigned arithmetic
    assert_eq!(strtoul(b"-1", 10), (u64::MAX, 2));
    assert_eq!(strtoul(b"-0", 10), (0, 2));
    // base detection
    assert_eq!(strtoul(b"0x1F", 0), (0x1f, 4));
    assert_eq!(strtoul(b"0X1f", 16), (0x1f, 4));
    assert_eq!(strtoul(b"1f", 16), (0x1f, 2));
    assert_eq!(strtoul(b"017", 0), (15, 3));
    assert_eq!(strtoul(b"018", 0), (1, 2));
    assert_eq!(strtoul(b"0", 0), (0, 1));
    assert_eq!(strtoul(b"0x", 0), (0, 1)); // the prefix needs a hex digit after it
    assert_eq!(strtoul(b"0xg", 16), (0, 1));
    assert_eq!(strtoul(b"0x10", 10), (0, 1)); // base 10 has no prefix
    assert_eq!(strtoul(b"zz", 36), (35 * 36 + 35, 2));
    // an invalid base converts nothing
    assert_eq!(strtoul(b"12", 1), (0, 0));
    assert_eq!(strtoul(b"12", 37), (0, 0));
    // the NUL ends the string
    assert_eq!(strtoul(b"12\x0034", 10), (12, 2));
}

#[test]
fn strtoul_overflow_saturates_and_keeps_consuming() {
    assert_eq!(strtoul(b"18446744073709551615", 10), (u64::MAX, 20));
    assert_eq!(strtoul(b"18446744073709551616x", 10), (u64::MAX, 20));
    assert_eq!(strtoul(b"0xfffffffffffffffff", 16), (u64::MAX, 19));
    // overflow wins over the sign: ULONG_MAX, not its negation
    assert_eq!(strtoul(b"-99999999999999999999", 10), (u64::MAX, 21));
    assert_eq!(strtoul(b"ffffffffffffffffff", 16).0, u64::MAX);
}

#[test]
fn strtol_saturates_at_long_limits() {
    assert_eq!(strtol(b"-42x", 10), (-42, 3));
    assert_eq!(strtol(b"9223372036854775807", 10).0, i64::MAX);
    assert_eq!(strtol(b"9223372036854775808", 10).0, i64::MAX);
    assert_eq!(strtol(b"-9223372036854775808", 10).0, i64::MIN);
    assert_eq!(strtol(b"-9223372036854775809", 10).0, i64::MIN);
    assert_eq!(strtol(b"99999999999999999999999", 10), (i64::MAX, 23));
    assert_eq!(strtol(b"-0x10", 0), (-16, 5));
    assert_eq!(strtol(b"x", 10), (0, 0));
}

#[test]
fn atoi_is_strtol_truncated_to_int() {
    assert_eq!(atoi(b"  -17abc"), -17);
    assert_eq!(atoi(b"+7"), 7);
    assert_eq!(atoi(b""), 0);
    assert_eq!(atoi(b"abc"), 0);
    assert_eq!(atoi(b"0x10"), 0);
    assert_eq!(atoi(b"2147483648"), i32::MIN); // low 32 bits of the long
    assert_eq!(atoi(b"4294967297"), 1);
    // saturation happens at 64 bits, before the cast
    assert_eq!(atoi(b"99999999999999999999"), -1); // LONG_MAX as int
    assert_eq!(atoi(b"-99999999999999999999"), 0); // LONG_MIN as int
    assert_eq!(atol(b"-5"), -5);
}

#[test]
fn convert_to_uint_ptr_picks_the_radix() {
    assert_eq!(convert_to_uint_ptr(b"123"), 123);
    assert_eq!(convert_to_uint_ptr(b"0x1F"), 0x1f);
    assert_eq!(convert_to_uint_ptr(b"0X1f"), 0x1f);
    assert_eq!(convert_to_uint_ptr(b"1F"), 0x1f); // a hex letter before the first non-digit
    assert_eq!(convert_to_uint_ptr(b"1G"), 1);
    assert_eq!(convert_to_uint_ptr(b"12 AB"), 12); // the space stops the scan
    assert_eq!(convert_to_uint_ptr(b"abc"), 0xabc);
    assert_eq!(convert_to_uint_ptr(b""), 0);
    assert_eq!(convert_to_uint_ptr(b"0x"), 0);
    assert_eq!(convert_to_uint_ptr(b"-1"), u64::MAX); // base 10, strtoul negates
}

#[test]
fn strtod_basics_and_end_index() {
    assert_eq!(strtod(b" 1.5abc"), (1.5, 4));
    assert_eq!(strtod(b"-2e3"), (-2000.0, 4));
    assert_eq!(strtod(b"1e"), (1.0, 1));
    assert_eq!(strtod(b"1e+"), (1.0, 1));
    assert_eq!(strtod(b"1e+5x"), (1e5, 4));
    assert_eq!(strtod(b".5"), (0.5, 2));
    assert_eq!(strtod(b"5."), (5.0, 2));
    assert_eq!(strtod(b"."), (0.0, 0));
    assert_eq!(strtod(b"abc"), (0.0, 0));
    assert_eq!(strtod(b""), (0.0, 0));
    assert_eq!(strtod(b"0x10"), (16.0, 4));
    assert_eq!(strtod(b"0x1p4"), (16.0, 5));
    assert_eq!(strtod(b"0x1p"), (1.0, 3));
    assert_eq!(strtod(b"0xz"), (0.0, 1));
    assert_eq!(strtod(b"INF"), (f64::INFINITY, 3));
    assert_eq!(strtod(b"-infinity!"), (f64::NEG_INFINITY, 9));
    assert_eq!(strtod(b"infin"), (f64::INFINITY, 3));
    assert_eq!(strtod(b"nan(12)x").1, 7);
    assert_eq!(strtod(b"nan(12").1, 3);
    assert_eq!(atof(b"2.5"), 2.5);
}

/// Expected values match `x86_64` libc `strtod` and `snprintf` output; arm64 produces the same results.
#[test]
fn libc_strtod_probes() {
    let bits = |s: &str| strtod(s.as_bytes()).0.to_bits();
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
    assert_eq!((strtod(b"0x1.000001000000081p0").0.to_f32_lossy()).to_bits(), 0x3F80_0001);
    assert_eq!((strtod(b"nan(0x4000000000000)").0.to_f32_lossy()).to_bits(), 0x7FE0_0000);
}

/// A tiny deterministic generator so the differential run needs no dev-dependency.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn pick<'a>(&mut self, set: &'a [&'a str]) -> &'a str {
        set[self.next().wrap::<usize>() % set.len()]
    }
}

fn with_nul(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

/// Compares the integer functions with the host libc (the same C semantics) over generated
/// strings: spaces, signs, prefixes, digits, overflowing lengths and trailing junk.
/// The host's C `long` has the original's width (64 bits on the Mac build the port follows).
const LONG_IS_64_BITS: bool = std::mem::size_of::<libc::c_ulong>() == 8;

/// Behaviour: the port's strtoul/strtol give the 64-bit `long` results on every host.
/// Why: the original is an LP64 Mac program, so "-0XFFFF" negates in 64-bit unsigned arithmetic
/// and values above 32 bits keep their digits; a Windows host's 32-bit `long` must not leak in.
#[test]
fn integers_are_64_bit_long_on_every_host() {
    assert_eq!(strtoul(b"\x0b\x0c\r-0XFFFF", 0), (18_446_744_073_709_486_081, 10));
    assert_eq!(strtoul(b"100000001", 16), (0x1_0000_0001, 9));
    assert_eq!(strtol(b"-80000001", 16), (-0x8000_0001, 9));
    assert_eq!(strtol(b"9223372036854775808", 10), (i64::MAX, 19));
}

#[test]
fn integers_agree_with_the_host_libc() {
    let mut g = Lcg(0x5eed);
    let ws = ["", " ", "\t", " \n", "\x0b\x0c\r"];
    let sg = ["", "", "+", "-"];
    let pre = ["", "", "0", "0x", "0X", "00", "0x0", "0b"];
    let dg = [
        "",
        "7",
        "42",
        "ff",
        "FFFF",
        "123456789",
        "9223372036854775807",
        "9223372036854775808",
        "18446744073709551615",
        "18446744073709551616",
        "ffffffffffffffff",
        "10000000000000000",
        "zz",
        "8",
        "0777",
    ];
    let tail = ["", "x", " 5", ".5", "g", "-"];
    for _ in 0..20_000 {
        let (w, sign, p, d, t) = (g.pick(&ws), g.pick(&sg), g.pick(&pre), g.pick(&dg), g.pick(&tail));
        let s = format!("{w}{sign}{p}{d}{t}");
        let z = with_nul(&s);
        // A "0x" prefix (after the white space and the sign) with no hex digit after it: C (and the
        // Mac libc the original uses) reads the "0" and stops at the 'x'; the MSVC CRT reports no
        // conversion at all. The class is judged on the whole string, since a "0" prefix followed
        // by an "x" tail spells the same "0x". On Windows the port's own result is pinned to the
        // standard instead of being compared with the host.
        let digits = &s.as_bytes()[w.len() + sign.len()..];
        let hex_prefix_alone = digits.len() >= 2
            && digits[0] == b'0'
            && matches!(digits[1], b'x' | b'X')
            && !digits.get(2).is_some_and(u8::is_ascii_hexdigit);
        for base in [0u32, 2, 8, 10, 16, 36] {
            if cfg!(windows) && hex_prefix_alone && (base == 0 || base == 16) {
                let stop = w.len() + sign.len() + 1;
                assert_eq!(strtoul(s.as_bytes(), base), (0, stop), "strtoul({s:?}, {base})");
                assert_eq!(strtol(s.as_bytes(), base), (0, stop), "strtol({s:?}, {base})");
                continue;
            }
            let mut end: *mut libc::c_char = std::ptr::null_mut();
            // SAFETY: `z` is NUL-terminated and outlives the call; `end` is a valid out pointer.
            let u = unsafe { libc::strtoul(z.as_ptr().cast(), &raw mut end, base.cast_signed()) };
            // SAFETY: strtoul just set `end` to a position inside `z` (same allocation).
            let eu = unsafe { end.cast::<u8>().offset_from(z.as_ptr()) }.cast_unsigned();
            // SAFETY: `z` is NUL-terminated and outlives the call; `end` is a valid out pointer.
            let l = unsafe { libc::strtol(z.as_ptr().cast(), &raw mut end, base.cast_signed()) };
            // SAFETY: strtol just set `end` to a position inside `z` (same allocation).
            let el = unsafe { end.cast::<u8>().offset_from(z.as_ptr()) }.cast_unsigned();
            let (want_u, want_l, end_u, end_l) = (u as u64, l as i64, eu, el);
            // The original's `long` is 64 bits; a host with a 32-bit `long` (Windows) saturates
            // elsewhere, so only its stop index is the original's.
            if LONG_IS_64_BITS {
                assert_eq!(strtoul(s.as_bytes(), base), (want_u, end_u), "strtoul({s:?}, {base})");
                assert_eq!(strtol(s.as_bytes(), base), (want_l, end_l), "strtol({s:?}, {base})");
            } else {
                assert_eq!(strtoul(s.as_bytes(), base).1, end_u, "end of strtoul({s:?}, {base})");
                assert_eq!(strtol(s.as_bytes(), base).1, end_l, "end of strtol({s:?}, {base})");
            }
        }
        // SAFETY: as above.
        let want_atoi = unsafe { libc::atoi(z.as_ptr().cast()) };
        // atoi is `(int)strtol`: a 32-bit `long` saturates before the truncation.
        if LONG_IS_64_BITS {
            assert_eq!(atoi(s.as_bytes()), want_atoi, "atoi({s:?})");
        }
    }
}

/// The decimal part of strtod against the host libc (hex floats and NaN payloads are the Mac's
/// and are covered by the probes above).
#[test]
fn decimal_strtod_agrees_with_the_host_libc() {
    let mut g = Lcg(0xf10a7);
    let ws = ["", " ", "\t"];
    let sg = ["", "+", "-"];
    let ip = ["", "0", "7", "123", "00012", "9007199254740993", "123456789012345678901234567890"];
    let fp = ["", ".", ".5", ".000001", ".1234567890123456789"];
    let ex = ["", "e", "e5", "E-3", "e+", "e400", "e-400", "e-", "e+12"];
    let tail = ["", "x", " 1", "f"];
    for _ in 0..20_000 {
        let s = format!("{}{}{}{}{}{}", g.pick(&ws), g.pick(&sg), g.pick(&ip), g.pick(&fp), g.pick(&ex), g.pick(&tail));
        let z = with_nul(&s);
        let mut end: *mut libc::c_char = std::ptr::null_mut();
        // SAFETY: `z` is NUL-terminated and outlives the call; `end` is a valid out pointer.
        let want = unsafe { libc::strtod(z.as_ptr().cast(), &raw mut end) };
        // SAFETY: strtod just set `end` to a position inside `z` (same allocation).
        let want_end = unsafe { end.cast::<u8>().offset_from(z.as_ptr()) }.cast_unsigned();
        let (got, got_end) = strtod(s.as_bytes());
        assert_eq!(got.to_bits(), want.to_bits(), "strtod({s:?})");
        assert_eq!(got_end, want_end, "end of strtod({s:?})");
    }
}
