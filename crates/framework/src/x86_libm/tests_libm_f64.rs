//! Checks the x86 libm double functions (`sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `exp`, `log`, `log10`, `floor`, `ceil`, `atan2`, `pow`, `fmod`) against the exact bit patterns the macOS libm returns on the platform the game runs on, for a handful of inputs: zeros, subnormals, NaN, pi, 1.0, 0.1, 10 and the `exp` overflow edge.
//! `floor`/`ceil` (roundsd) and `fmod` are the plain `f64` operations, except for which NaN comes out when both operands are NaN (see `fmod`).
use super::*;

/// (function, input bits, output bits) of the original's unary double functions.
const UNARY: &[(&str, u64, u64)] = &[
    ("sin", 0x400921fb54442d18, 0x3ca1a62633145c07),
    ("sin", 0x3ff0000000000000, 0x3feaed548f090cee),
    ("sin", 0x3fe0000000000000, 0x3fdeaee8744b05f0),
    ("sin", 0x3fd999999999999a, 0x3fd8ec3ae92b676b),
    ("cos", 0x400921fb54442d18, 0xbff0000000000000),
    ("cos", 0x3ff0000000000000, 0x3fe14a280fb5068c),
    ("cos", 0x3fe0000000000000, 0x3fec1528065b7d50),
    ("cos", 0x3fd999999999999a, 0x3fed7954e7dba2f8),
    ("tan", 0x400921fb54442d18, 0xbca1a62633145c07),
    ("tan", 0x3ff0000000000000, 0x3ff8eb245cbee3a5),
    ("tan", 0x3fe0000000000000, 0x3fe17b4f5bf3474a),
    ("tan", 0x3fd999999999999a, 0x3fdb0f0b49dcdcd8),
    ("asin", 0x400921fb54442d18, 0xfff8000000000000),
    ("asin", 0x3ff0000000000000, 0x3ff921fb54442d18),
    ("asin", 0x3fe0000000000000, 0x3fe0c152382d7365),
    ("asin", 0x3fd999999999999a, 0x3fda564ac0e73a34),
    ("acos", 0x400921fb54442d18, 0xfff8000000000000),
    ("acos", 0x3ff0000000000000, 0x0000000000000000),
    ("acos", 0x3fe0000000000000, 0x3ff0c152382d7365),
    ("acos", 0x3fd999999999999a, 0x3ff28c68a40a5e8b),
    ("atan", 0x400921fb54442d18, 0x3ff433b8a322ddd2),
    ("atan", 0x3ff0000000000000, 0x3fe921fb54442d18),
    ("atan", 0x3fe0000000000000, 0x3fddac670561bb50),
    ("atan", 0x3fd999999999999a, 0x3fd85a376b677dc0),
    ("exp", 0x400921fb54442d18, 0x403724046eb09339),
    ("exp", 0x3ff0000000000000, 0x4005bf0a8b145769),
    ("exp", 0x3fe0000000000000, 0x3ffa61298e1e069c),
    ("exp", 0x3fd999999999999a, 0x3ff7de8392fbbfe0),
    ("log", 0x400921fb54442d18, 0x3ff250d048e7a1bd),
    ("log", 0x3ff0000000000000, 0x0000000000000000),
    ("log", 0x3fe0000000000000, 0xbfe62e42fefa39ef),
    ("log", 0x3fd999999999999a, 0xbfed5240f0e0e077),
    ("log10", 0x400921fb54442d18, 0x3fdfd14db31ba3bb),
    ("log10", 0x3ff0000000000000, 0x0000000000000000),
    ("log10", 0x3fe0000000000000, 0xbfd34413509f79ff),
    ("log10", 0x3fd999999999999a, 0xbfd977d95ec10c02),
    ("floor", 0x400921fb54442d18, 0x4008000000000000),
    ("floor", 0x3ff0000000000000, 0x3ff0000000000000),
    ("floor", 0x3fe0000000000000, 0x0000000000000000),
    ("floor", 0x3fd999999999999a, 0x0000000000000000),
    ("ceil", 0x400921fb54442d18, 0x4010000000000000),
    ("ceil", 0x3ff0000000000000, 0x3ff0000000000000),
    ("ceil", 0x3fe0000000000000, 0x3ff0000000000000),
    ("ceil", 0x3fd999999999999a, 0x3ff0000000000000),
];

/// (function, a bits, b bits, output bits) of `atan2(a, b)`, `pow(a, b)` and `fmod(a, b)`.
const BINARY: &[(&str, u64, u64, u64)] = &[
    ("atan2", 0x400921fb54442d18, 0x3fe3333333333333, 0x3ff61d03090f6048),
    ("atan2", 0x400921fb54442d18, 0xc008000000000000, 0x4002aa47541d7bad),
    ("atan2", 0x3ff0000000000000, 0xbfe0000000000000, 0x4000468a8ace4df6),
    ("atan2", 0x4000000000000000, 0x3fe3333333333333, 0x3ff4782cbabc8157),
    ("atan2", 0x4000000000000000, 0xc008000000000000, 0x40046dc09ec29433),
    ("atan2", 0x4024000000000000, 0xbfe0000000000000, 0x3ff9ee9c8100c211),
    ("atan2", 0x3fe0000000000000, 0x3fe3333333333333, 0x3fe63b4bc3f16a8b),
    ("atan2", 0x3fe0000000000000, 0xc008000000000000, 0x4007cfc1dc00636a),
    ("pow", 0x400921fb54442d18, 0x3fe3333333333333, 0x3fffcc7a32c7c638),
    ("pow", 0x400921fb54442d18, 0xc008000000000000, 0x3fa08345eb45d77f),
    ("pow", 0x3ff0000000000000, 0xbfe0000000000000, 0x3ff0000000000000),
    ("pow", 0x4000000000000000, 0x3fe3333333333333, 0x3ff8406003b2ae5c),
    ("pow", 0x4000000000000000, 0xc008000000000000, 0x3fc0000000000000),
    ("pow", 0x4024000000000000, 0xbfe0000000000000, 0x3fd43d136248490f),
    ("pow", 0x3fe0000000000000, 0x3fe3333333333333, 0x3fe51cb453b9536c),
    ("pow", 0x3fe0000000000000, 0xc008000000000000, 0x4020000000000000),
    ("fmod", 0x400921fb54442d18, 0x3fe3333333333333, 0x3fc21fb54442d184),
    ("fmod", 0x400921fb54442d18, 0xbfe0000000000000, 0x3fc21fb54442d180),
    ("fmod", 0x400921fb54442d18, 0xc008000000000000, 0x3fc21fb54442d180),
    ("fmod", 0x3ff0000000000000, 0xbfe0000000000000, 0x0000000000000000),
    ("fmod", 0x4000000000000000, 0x3fe3333333333333, 0x3fc999999999999c),
    ("fmod", 0x4000000000000000, 0xbfe0000000000000, 0x0000000000000000),
    ("fmod", 0x4000000000000000, 0xc008000000000000, 0x4000000000000000),
    ("fmod", 0x4024000000000000, 0xbfe0000000000000, 0x0000000000000000),
    ("fmod", 0x3fe0000000000000, 0x3fe3333333333333, 0x3fe0000000000000),
    ("fmod", 0x3fe0000000000000, 0xbfe0000000000000, 0x0000000000000000),
    ("fmod", 0x3fe0000000000000, 0xc008000000000000, 0x3fe0000000000000),
];

#[test]
fn unary_double_functions_match_libsystem_m() {
    let f = f64::from_bits;
    for &(name, x, want) in UNARY {
        let got = match name {
            "sin" => sin(f(x)),
            "cos" => cos(f(x)),
            "tan" => tan(f(x)),
            "asin" => asin(f(x)),
            "acos" => acos(f(x)),
            "atan" => atan(f(x)),
            "exp" => exp(f(x)),
            "log" => log(f(x)),
            "log10" => log10(f(x)),
            "floor" => f64::floor(f(x)),
            "ceil" => f64::ceil(f(x)),
            _ => unreachable!("{name}"),
        };
        assert_eq!(got.to_bits(), want, "{name}({x:#018x})");
    }
}

#[test]
fn binary_double_functions_match_libsystem_m() {
    let f = f64::from_bits;
    for &(name, a, b, want) in BINARY {
        let got = match name {
            "atan2" => atan2(f(a), f(b)),
            "pow" => pow(f(a), f(b)),
            "fmod" => fmod(f(a), f(b)),
            _ => unreachable!("{name}"),
        };
        assert_eq!(got.to_bits(), want, "{name}({a:#018x}, {b:#018x})");
    }
}
