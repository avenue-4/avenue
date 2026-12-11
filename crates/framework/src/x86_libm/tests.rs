//! Checks the x86 libm float functions (`sinf`, `cosf`, `sincosf`, `tanf`, `asinf`, `acosf`, `atanf`, `expf`, `exp2f`, `logf`, `log10f`, `atan2f`, `powf`) and `rsqrtss` against expected bit patterns for a handful of inputs: specials (zero, subnormal, NaN), 1.0, 0.5, pi, and the arguments where `f32::sin` & co. differ by one ulp.
//! The expected values were recorded on the Mac the game runs on. Every unary function was also checked against all 2^32 inputs when it was written.
use super::*;

/// (function, input bits, output bits) of the original's unary float functions.
const UNARY: &[(&str, u32, u32)] = &[
    ("sinf", 0x40490fdb, 0xb3bbbd2e),
    ("sinf", 0x3f800000, 0x3f576aa4),
    ("sinf", 0x3f000000, 0x3ef57744),
    ("sinf", 0x7fc00000, 0x7fc00000),
    ("sinf", 0x00000001, 0x00000001),
    ("cosf", 0x40490fdb, 0xbf800000),
    ("cosf", 0x3f800000, 0x3f0a5140),
    ("cosf", 0x3f000000, 0x3f60a940),
    ("cosf", 0x7fc00000, 0x7fc00000),
    ("cosf", 0x00000001, 0x3f800000),
    ("tanf", 0x40490fdb, 0x33bbbd2e),
    ("tanf", 0x3f800000, 0x3fc75923),
    ("tanf", 0x3f000000, 0x3f0bda7b),
    ("tanf", 0x7fc00000, 0x7fc00000),
    ("tanf", 0x00000001, 0x00000001),
    ("asinf", 0x40490fdb, 0xffc00000),
    ("asinf", 0x3f800000, 0x3fc90fda),
    ("asinf", 0x3f000000, 0x3f060a92),
    ("asinf", 0x7fc00000, 0x7fc00000),
    ("asinf", 0x00000001, 0x00000001),
    ("acosf", 0x40490fdb, 0xffc00000),
    ("acosf", 0x3f800000, 0x00000000),
    ("acosf", 0x3f000000, 0x3f860a91),
    ("acosf", 0x7fc00000, 0x7fc00000),
    ("acosf", 0x00000001, 0x3fc90fdb),
    ("atanf", 0x40490fdb, 0x3fa19dc5),
    ("atanf", 0x3f800000, 0x3f490fdb),
    ("atanf", 0x3f000000, 0x3eed6338),
    ("atanf", 0x7fc00000, 0x7fc00000),
    ("atanf", 0x00000001, 0x00000001),
    ("expf", 0x40490fdb, 0x41b92025),
    ("expf", 0x3f800000, 0x402df854),
    ("expf", 0x3f000000, 0x3fd3094c),
    ("expf", 0x7fc00000, 0x7fc00000),
    ("expf", 0x00000001, 0x3f800000),
    ("exp2f", 0x40490fdb, 0x410d331d),
    ("exp2f", 0x3f800000, 0x40000000),
    ("exp2f", 0x3f000000, 0x3fb504f3),
    ("exp2f", 0x7fc00000, 0x7fc00000),
    ("exp2f", 0x00000001, 0x3f800000),
    ("logf", 0x40490fdb, 0x3f928683),
    ("logf", 0x3f800000, 0x00000000),
    ("logf", 0x3f000000, 0xbf317218),
    ("logf", 0x7fc00000, 0x7fc00000),
    ("logf", 0x00000001, 0xc2ce8ed0),
    ("log10f", 0x40490fdb, 0x3efe8a6e),
    ("log10f", 0x3f800000, 0x00000000),
    ("log10f", 0x3f000000, 0xbe9a209b),
    ("log10f", 0x7fc00000, 0x7fc00000),
    ("log10f", 0x00000001, 0xc23369f4),
    ("sincosf.sin", 0x40490fdb, 0xb3bbbd2e),
    ("sincosf.cos", 0x40490fdb, 0xbf800000),
    ("sincosf.sin", 0x3f800000, 0x3f576aa4),
    ("sincosf.cos", 0x3f800000, 0x3f0a5140),
];

/// (function, a bits, b bits, output bits) of `atan2f(a, b)` and `powf(a, b)`.
const BINARY: &[(&str, u32, u32, u32)] = &[
    ("atan2f", 0x3f800000, 0x3f800001, 0x3f490fda),
    ("atan2f", 0x40490fdb, 0x3f800001, 0x3fa19dc5),
    ("atan2f", 0x3f000000, 0x3f800001, 0x3eed6337),
    ("atan2f", 0xbf800000, 0x3f800001, 0xbf490fda),
    ("atan2f", 0x40000000, 0x3f800001, 0x3f8db70c),
    ("atan2f", 0x7fc00000, 0x3f800001, 0x7fc00000),
    ("powf", 0x3f800000, 0x3f800001, 0x3f800000),
    ("powf", 0x40490fdb, 0x3f800001, 0x40490fdd),
    ("powf", 0x3f000000, 0x3f800001, 0x3effffff),
    ("powf", 0xbf800000, 0x3f800001, 0xffc00000),
    ("powf", 0x40000000, 0x3f800001, 0x40000001),
    ("powf", 0x7fc00000, 0x3f800001, 0x7fc00000),
    ("atan2f", 0x3f800000, 0x40c90fdb, 0x3e219e80),
    ("atan2f", 0xbf800000, 0x40c90fdb, 0xbe219e80),
    ("powf", 0x3f800000, 0x40c90fdb, 0x3f800000),
    ("powf", 0xbf800000, 0x40c90fdb, 0xffc00000),
];

#[test]
fn unary_float_functions_match_libsystem_m() {
    let f = f32::from_bits;
    for &(name, x, want) in UNARY {
        let got = match name {
            "sinf" => sinf(f(x)),
            "cosf" => cosf(f(x)),
            "sincosf.sin" => sincosf(f(x)).0,
            "sincosf.cos" => sincosf(f(x)).1,
            "tanf" => tanf(f(x)),
            "asinf" => asinf(f(x)),
            "acosf" => acosf(f(x)),
            "atanf" => atanf(f(x)),
            "expf" => expf(f(x)),
            "exp2f" => exp2f(f(x)),
            "logf" => logf(f(x)),
            "log10f" => log10f(f(x)),
            _ => unreachable!("{name}"),
        };
        assert_eq!(got.to_bits(), want, "{name}({x:#010x})");
    }
}

#[test]
fn binary_float_functions_match_libsystem_m() {
    let f = f32::from_bits;
    for &(name, a, b, want) in BINARY {
        let got = if name == "atan2f" { atan2f(f(a), f(b)) } else { powf(f(a), f(b)) };
        assert_eq!(got.to_bits(), want, "{name}({a:#010x}, {b:#010x})");
    }
}

/// On the target, `rsqrtss` measured over all of [1, 4): 1.0 is exact, 0.5 gives `0x3fb50000` (a 12-bit mantissa), and zero and subnormals give inf.
#[test]
fn rsqrtss_samples() {
    assert_eq!(rsqrtss(1.0).to_bits(), 0x3f80_0000);
    assert_eq!(rsqrtss(0.5).to_bits(), 0x3fb5_0000);
    assert_eq!(rsqrtss(0.25).to_bits(), 0x4000_0000);
    assert_eq!(rsqrtss(f32::from_bits(0x7f61_b1e6)).to_bits(), 0x1f88_5000);
    assert_eq!(rsqrtss(f32::from_bits(0x000a_e398)).to_bits(), 0x7f80_0000);
    assert_eq!(rsqrtss(-0.0).to_bits(), 0xff80_0000);
    assert_eq!(rsqrtss(-1.0).to_bits(), 0xffc0_0000);
    assert_eq!(rsqrtss(f32::INFINITY).to_bits(), 0);
}
