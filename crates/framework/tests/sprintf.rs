//! Tests printf-style formatting via [`rz_sprintf`], one format per case, including its quirks: `%#x` of 0 prints `0x0`, `%hd` truncates to 16 bits, `%.0d` of 0 prints `0`, `%s` widths count UTF-8 glyphs, and `%n` stores the length of the old string.

use framework::string::{SprintfArg, sprintf};
use std::cell::Cell;

use SprintfArg::{Double, Int, Ptr, Str};

fn i(v: i64) -> SprintfArg<'static> {
    Int(v.cast_unsigned())
}

fn fmt(format: &str, args: &[SprintfArg]) -> Vec<u8> {
    sprintf(0, format.as_bytes(), args)
}

#[test]
fn integer_flags_width_and_precision() {
    assert_eq!(fmt("%d|%i|%u|%d", &[i(0), i(-5), i(123), i(-2147483648)]), b"0|-5|123|-2147483648");
    assert_eq!(
        fmt("[%5d][%-5d][%05d][%+d][% d][%+ d]", &[i(42), i(42), i(-7), i(7), i(7), i(7)]),
        b"[   42][42   ][-0007][+7][ 7][+7]"
    );
    assert_eq!(
        fmt("[%.3d][%8.3d][%-08d][%08.3d][%.0d]", &[i(7), i(-7), i(-7), i(7), i(0)]),
        b"[007][    -007][-7      ][00000007][0]"
    );
    assert_eq!(
        fmt("[%x][%X][%o][%#x][%#X][%#o][%#08x][%#.4x]", &[i(255), i(255), i(8), i(0), i(171), i(8), i(255), i(1)]),
        b"[ff][FF][10][0x0][0XAB][010][00000xff][0x0001]"
    );
    assert_eq!(
        fmt("[%hd][%hu][%hx][%hd][%hi]", &[i(98304), i(70000), i(-1), i(5), i(-32768)]),
        b"[-32768][4464][ffff][5][-32768]"
    );
}

#[test]
fn characters_strings_and_pointers() {
    assert_eq!(fmt("[%c][%3c][%-3c][%c]", &[i(65), i(66), i(67), i(233)]), b"[A][  B][C  ][\xe9]");
    assert_eq!(
        fmt(
            "[%s][%.2s][%5s][%-5s][%05s][%.0s][%.s][%s]",
            &[
                Str(b"abc"),
                Str("h\u{e9}llo".as_bytes()),
                Str("\u{e9}".as_bytes()),
                Str("\u{e9}a".as_bytes()),
                Str(b"ab"),
                Str(b"xyz"),
                Str(b"all"),
                Str(b""),
            ]
        ),
        "[abc][h\u{e9}][    \u{e9}][\u{e9}a   ][000ab][][all][]".as_bytes()
    );
    assert_eq!(fmt("[%p][%p]", &[Ptr(0x1234), Ptr(0)]), b"[0x1234][0x0]");
}

/// Behaviour: floats print with '.' even when the process locale uses a decimal comma.
/// Why: the original's visible numbers on an English install come from the "C" locale; the port
/// queries the system code page with `setlocale(LC_ALL, "")`, which adopts the host's locale, and a
/// Portuguese or German PC then printed "1234,50" in money strings, UI text and Lua output.
#[test]
fn floats_ignore_a_decimal_comma_process_locale() {
    let names: [&std::ffi::CStr; 6] =
        [c"pt_BR.UTF-8", c"de_DE.UTF-8", c"pt-BR", c"de-DE", c"Portuguese_Brazil.1252", c"de_DE"];
    // SAFETY: a null locale only queries; the returned string is copied before the next call.
    let before = unsafe { std::ffi::CStr::from_ptr(libc::setlocale(libc::LC_ALL, std::ptr::null())) }.to_owned();
    // SAFETY: valid NUL-terminated locale names; the first one the host has is kept.
    let comma = names.iter().any(|n| !unsafe { libc::setlocale(libc::LC_ALL, n.as_ptr()) }.is_null());
    let out = fmt("[%.2f][%f][%e][%g]", &[Double(1234.5), Double(1.5), Double(-2.5e-10), Double(0.25)]);
    // SAFETY: `before` is the NUL-terminated name the process had.
    unsafe { libc::setlocale(libc::LC_ALL, before.as_ptr()) };
    if !comma {
        eprintln!("no decimal-comma locale on this host; the case only checks the C locale");
    }
    assert_eq!(out, b"[1234.50][1.500000][-2.500000e-10][0.25]");
}

#[test]
fn floats_and_unknown_conversions() {
    assert_eq!(
        fmt("[%f][%e][%g][%G][%E]", &[Double(1.5), Double(-2.5e-10), Double(0.0001), Double(1e20), Double(12345.678)]),
        b"[1.500000][-2.500000e-10][0.0001][1E+20][1.234568E+04]"
    );
    assert_eq!(
        fmt("[%g][%g][%.3g][%g]", &[Double(100000.0), Double(1000000.0), Double(0.00012345), Double(1e-5)]),
        b"[100000][1e+06][0.000123][1e-05]"
    );
    assert_eq!(
        fmt(
            "[%f][%f][%f][%+f]",
            &[Double(f64::INFINITY), Double(f64::NEG_INFINITY), Double(f64::NAN), Double(f64::INFINITY)]
        ),
        b"[inf][-inf][nan][+inf]"
    );
    // Unknown conversions are echoed without their flags; `%S`/`%C` are plain `s`/`c` letters.
    assert_eq!(fmt("[%S][%C][%z][%5z][%-%][%5%]", &[i(1)]), b"[S][C][z][     z][%][     ]");
    assert_eq!(fmt("end%", &[]), b"end");
    assert_eq!(fmt("a%%b%%%%c", &[]), b"a%b%%c");
}

#[test]
fn percent_n_stores_the_old_string_length() {
    let (a, b) = (Cell::new(-999), Cell::new(-999));
    let out = sprintf(5, b"ab%nc%n", &[SprintfArg::Count(&a), SprintfArg::Count(&b)]);
    assert_eq!(out, b"abc");
    assert_eq!((a.get(), b.get()), (5, 5));
}

#[test]
fn output_grows_past_the_initial_1024_bytes() {
    let out = fmt("%2000d|%s", &[i(1), Str(b"tail")]);
    assert_eq!(out.len(), 2005);
    assert!(out.ends_with(b"1|tail"));
}
