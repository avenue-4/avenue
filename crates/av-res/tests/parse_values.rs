//! Checks the value parsers used by the command-file reader: expressions, floats, ints, unsigned ints, bools, colors, colors with alpha, 2D and 3D vectors, the set and array-create commands, and the command dispatcher.
//! Each parser's output is printed and compared against a checked-in expected-results file. Errors are reported through a terminate handler.

use av_iface::EngineString;
use av_res::res_command_parser::*;

/// Expression parsing has two error cases, and the float parser checks that the expression consumed the whole string up to `c_str() + size()`.
/// An embedded NUL ends the C string early, so "1\0" parses as an expression but fails as "Bad real number".
#[test]
fn embedded_nul_is_bad_real_number() {
    let e = parse_float(&EngineString::from_str("1\u{0}2")).unwrap_err();
    assert_eq!(e.what(), "Bad real number");
    let e = parse_int(&EngineString::from_str("\u{0}")).unwrap_err();
    assert_eq!(e.what(), "empty expression");
}
