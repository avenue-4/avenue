use super::format_one_f64;

fn f(fmt: &str, v: f64) -> String {
    String::from_utf8(format_one_f64(fmt.as_bytes(), v)).unwrap()
}

/// Behaviour: ties round half to even on the exact binary value, on every host.
/// Why: the original prints through the macOS C library, whose `%f` is exact and rounds a tie to
/// the even digit (0.125 -> "0.12"); the MSVC CRT the port called on Windows gave "0.13".
#[test]
fn ties_round_half_to_even() {
    assert_eq!(f("%.2f", 0.125), "0.12");
    assert_eq!(f("%.2f", 0.375), "0.38");
    assert_eq!(f("%.0f", 2.5), "2");
    assert_eq!(f("%.0f", 3.5), "4");
    assert_eq!(f("%.0f", 0.5), "0");
    assert_eq!(f("%.1f", 0.25), "0.2");
    // 2.675 is 2.67499999... in binary: not a tie.
    assert_eq!(f("%.2f", 2.675), "2.67");
    assert_eq!(f("%.1e", 1.25), "1.2e+00");
    assert_eq!(f("%.2g", 0.125), "0.12");
}

/// Behaviour: the conversions, flags and special values print as the macOS C library prints them.
/// Why: every float the original shows (money, UI percentages, Lua output, `.ini` values) went
/// through that formatter.
#[test]
fn conversions_flags_and_special_values() {
    assert_eq!(f("%f", 1e21), "1000000000000000000000.000000");
    assert_eq!(f("%g", 0.0001), "0.0001");
    assert_eq!(f("%g", 1e-5), "1e-05");
    assert_eq!(f("%g", 0.0), "0");
    assert_eq!(f("%g", 100000.0), "100000");
    assert_eq!(f("%g", 1000000.0), "1e+06");
    assert_eq!(f("%G", 1e20), "1E+20");
    assert_eq!(f("%.3g", 0.00012345), "0.000123");
    assert_eq!(f("%#g", 1.0), "1.00000");
    assert_eq!(f("%#.0f", 2.0), "2.");
    assert_eq!(f("%#.0e", 2.0), "2.e+00");
    assert_eq!(f("%.0g", 25.0), "2e+01");
    assert_eq!(f("%.0g", 35.0), "4e+01");
    assert_eq!(f("%e", 0.0), "0.000000e+00");
    assert_eq!(f("%e", 1e-300), "1.000000e-300");
    assert_eq!(f("%E", 12345.678), "1.234568E+04");
    assert_eq!(f("%f", -0.0), "-0.000000");
    assert_eq!(f("%g", -0.0), "-0");
    assert_eq!(f("%f", f64::INFINITY), "inf");
    assert_eq!(f("%+f", f64::INFINITY), "+inf");
    assert_eq!(f("%F", f64::NEG_INFINITY), "-INF");
    assert_eq!(f("%05f", f64::INFINITY), "  inf");
    assert_eq!(f("%f", f64::NAN), "nan");
    assert_eq!(f("%+f", -f64::NAN), "nan");
    assert_eq!(f("%E", f64::NAN), "NAN");
    assert_eq!(f("%8.3f|", -3.14159), "  -3.142|");
    assert_eq!(f("%-8.3f|", -3.14159), "-3.142  |");
    assert_eq!(f("%08.3f|", -3.14159), "-003.142|");
    assert_eq!(f("[%+.1f][% .1f][%+ .1f]", 1.0), "[+1.0][ 1.0][+1.0]");
    assert_eq!(f("%2.0f%%", 7.0), " 7%");
    assert_eq!(f("+%.1f", 0.05), "+0.1");
    assert_eq!(f("%1.1f", 12.25), "12.2");
    assert_eq!(f("%.f|%lf|%Lf", 1.5), "2|1.500000|1.500000");
    assert_eq!(f("no conversion", 1.0), "no conversion");
}

/// Behaviour: on macOS the formatter matches the host C library byte for byte.
/// Why: the macOS C library is the formatter the original calls; this pins the pure-Rust
/// conversions to it over many values and formats.
#[cfg(target_vendor = "apple")]
#[test]
fn matches_the_macos_c_library() {
    let fixed = "%f,%.0f,%.1f,%.2f,%.3f,%.10f,%#.0f,%+f,%12.4f,%+010.2f";
    let exponent = "%e,%.0e,%.3E,%#.0e,% e,%-12.4e|,%.20e";
    let general = "%g,%.0g,%.1g,%.3g,%.10G,%#g,%012.3g,%.17g";
    let formats: Vec<&str> = [fixed, exponent, general].iter().flat_map(|s| s.split(',')).collect();
    let mut values = vec![
        0.0,
        -0.0,
        0.5,
        1.5,
        2.5,
        0.125,
        0.375,
        2.675,
        99.95,
        1234.5,
        1e-5,
        1e-4,
        9.9999e-5,
        999999.5,
        9999995.0,
        0.1,
        1.0 / 3.0,
        1e20,
        1e21,
        1e300,
        5e-324,
        f64::MAX,
        f64::MIN_POSITIVE,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ];
    let mut x = 0x1234_5678_9abc_def0_u64;
    for _ in 0..400 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let v = f64::from_bits(x);
        if v.is_finite() && v.abs() < 1e40 && v.abs() > 1e-40 {
            values.push(v);
        }
        values.push(f64::from(u32::try_from(x >> 40).unwrap()) / 64.0);
    }
    for fmt in formats {
        let c_fmt = std::ffi::CString::new(fmt).unwrap();
        for &v in &values {
            let mut buf = [0u8; 512];
            // SAFETY: the buffer's length is passed; the format is NUL-terminated and takes one double.
            let n = unsafe { libc::snprintf(buf.as_mut_ptr().cast(), buf.len(), c_fmt.as_ptr(), v) };
            let want = &buf[..usize::try_from(n).unwrap()];
            assert_eq!(format_one_f64(fmt.as_bytes(), v), want, "{fmt} of {v:e} ({:#x})", v.to_bits());
        }
    }
}
