//! Expected text for double format strings, covering rounding, padding, exponent notation, inf/nan, and `%%`.

use framework::EngineString;
use framework::language::make_formatted_number_string;
use framework::string::c_locale::snprintf_f64;

/// "format \x1f value \x1f previous content of the out string". Only double formats: the
/// original's variadic call carries nothing but xmm0.
const CASES: &[&str] = &[
    "%.2f\x1f1234.5\x1f",
    "%.2f\x1f-0.005\x1fold text",
    "%.2f\x1f0.125\x1f",
    "%.2f\x1f2.675\x1f",
    "%.0f\x1f2.5\x1f",
    "%.1f%%\x1f99.95\x1f",
    "%g\x1f1e20\x1f",
    "%8.3f|\x1f-3.14159\x1f",
    "%f\x1finf\x1f",
    "%.2f\x1fnan\x1f",
    "%e\x1f0.000123\x1f",
    "no format\x1f5\x1fpre",
    "\x1f1\x1fpre",
];

fn run(case: &str) -> (bool, String) {
    let f: Vec<&str> = case.split('\x1f').collect();
    let mut out = EngineString::from_str(f[2]);
    let r = make_formatted_number_string(f[1].parse::<f64>().unwrap(), &mut out, &EngineString::from_str(f[0]));
    (r, out.to_char().to_string())
}

/// The libc `snprintf` rounding and conversions the original goes through, one line per case:
/// (return value, resulting string), as the original printed them. The previous content of the
/// out string is replaced; a format without conversion is copied as is; an empty format gives an
/// empty string.
#[test]
fn make_formatted_number_matches_the_original_output() {
    let expected = [
        "1234.50",
        "-0.01",
        "0.12",
        "2.67",
        "2",
        "100.0%",
        "1e+20",
        "  -3.142|",
        "inf",
        "nan",
        "1.230000e-04",
        "no format",
        "",
    ];
    assert_eq!(CASES.len(), expected.len());
    for (case, want) in CASES.iter().zip(expected) {
        assert_eq!(run(case), (true, want.to_string()), "case {case:?}");
    }
}

/// Behaviour: ties round half to even, very large and small values, signed zero, inf and nan
/// print the same bytes on every host, both through the number formatter and the C-style
/// `snprintf` the other crates call.
/// Why: the original prints through the macOS C library (exact decimal value, ties to even, "nan"
/// without a sign); the Windows C runtime rounded 0.125 to "0.13".
#[test]
fn float_text_is_the_same_on_every_host() {
    let cases: &[(&str, f64, &str)] = &[
        ("%.2f", 0.125, "0.12"),
        ("%.2f", 0.375, "0.38"),
        ("%.0f", 2.5, "2"),
        ("%f", 1e21, "1000000000000000000000.000000"),
        ("%g", 0.0001, "0.0001"),
        ("%g", 1e-5, "1e-05"),
        ("%e", 0.0, "0.000000e+00"),
        ("%f", -0.0, "-0.000000"),
        ("%f", f64::INFINITY, "inf"),
        ("%f", f64::NEG_INFINITY, "-inf"),
        ("%f", f64::NAN, "nan"),
        ("%.1f%%", 99.95, "100.0%"),
    ];
    for &(fmt, v, want) in cases {
        let mut out = EngineString::new();
        assert!(make_formatted_number_string(v, &mut out, &EngineString::from_str(fmt)));
        assert_eq!(out.to_char().to_string(), want, "{fmt} of {v}");

        let c_fmt = std::ffi::CString::new(fmt).unwrap();
        let mut buf = [0u8; 64];
        // SAFETY: the buffer's length is passed; the format is NUL-terminated and takes one double.
        let n = unsafe { snprintf_f64(buf.as_mut_ptr().cast(), buf.len(), c_fmt.as_ptr(), v) };
        assert_eq!(&buf[..usize::try_from(n).unwrap()], want.as_bytes(), "snprintf {fmt} of {v}");
        assert_eq!(buf[want.len()], 0);
    }
    // Truncation: n - 1 bytes and a NUL, the full length returned.
    let mut buf = [0xffu8; 4];
    // SAFETY: 4 writable bytes; "%f" takes one double.
    let n = unsafe { snprintf_f64(buf.as_mut_ptr().cast(), 4, c"%f".as_ptr(), 1.5) };
    assert_eq!((n, buf), (8, *b"1.5\0"));
}
