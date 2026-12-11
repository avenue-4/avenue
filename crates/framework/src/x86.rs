//! The x86 conversion instructions the original's float-to-integer casts compile to, in one place
//! (docs/MACROS.md F2). `cvttss2si`/`cvttsd2si` truncate toward zero; a NaN or a value outside the
//! destination range gives the "integer indefinite" (the most negative value), where a Rust `as`
//! cast would saturate. The 32-bit forms of the 64-bit conversions (`*_low32`) are the low half of
//! the 64-bit result, what the original reads when it keeps only `eax` of a `cvttss2si rax`.
//!
//! Every private copy the crates had was checked against these on an edge-value table (NaN,
//! infinities, ±2^31, ±2^63, -0.0, halves) before it became a `use` of them.

/// The x86 truncating conversion from `F` (`cvttss2si`/`cvttsd2si` into a register of `Self`).
use crate::cast::*;
pub trait Cvtt<F>: Sized {
    fn cvtt(f: F) -> Self;
}

macro_rules! cvtt_impl {
    ($($f:ty => $i:ty, $lim:expr);* $(;)?) => {
        $(impl Cvtt<$f> for $i {
            #[inline]
            // Generic macro over f32/f64: `as` is the only conversion that covers both.
            #[allow(clippy::cast_possible_truncation, clippy::cast_lossless)]
            fn cvtt(f: $f) -> $i {
                if f.is_nan() || f as f64 >= $lim || (f as f64) < -$lim { <$i>::MIN } else { f as $i }
            }
        })*
    };
}

cvtt_impl! {
    f32 => i32, 2_147_483_648.0;
    f32 => i64, 9_223_372_036_854_775_808.0;
    f64 => i32, 2_147_483_648.0;
    f64 => i64, 9_223_372_036_854_775_808.0;
}

/// `cvttss2si r32, xmm` (f32 to i32).
#[inline]
pub fn cvttss2si(f: f32) -> i32 {
    i32::cvtt(f)
}

/// `cvttss2si r64, xmm` (f32 to i64).
#[inline]
pub fn cvttss2si64(f: f32) -> i64 {
    i64::cvtt(f)
}

/// `cvttsd2si r32, xmm` (f64 to i32).
#[inline]
pub fn cvttsd2si(f: f64) -> i32 {
    i32::cvtt(f)
}

/// `cvttsd2si r64, xmm` (f64 to i64).
#[inline]
pub fn cvttsd2si64(f: f64) -> i64 {
    i64::cvtt(f)
}

/// The low 32 bits of `cvttss2si r64, xmm` (the original keeps `eax`).
#[inline]
pub fn cvttss2si64_low32(f: f32) -> u32 {
    i64::cvtt(f).trunc::<u32>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_indefinite_on_nan_and_overflow() {
        assert_eq!(cvttss2si(f32::NAN), i32::MIN);
        assert_eq!(cvttss2si(2_147_483_648.0), i32::MIN);
        assert_eq!(cvttss2si(-2_147_483_648.0), i32::MIN);
        assert_eq!(cvttss2si(-2_147_483_904.0), i32::MIN);
        assert_eq!(cvttss2si(-1.5), -1);
        assert_eq!(cvttss2si(-0.0), 0);
        assert_eq!(cvttss2si64(9.3e18), i64::MIN);
        assert_eq!(cvttss2si64(3_000_000_000.0), 3_000_000_000);
        assert_eq!(cvttsd2si(2_147_483_647.9), 2_147_483_647);
        assert_eq!(cvttsd2si64(f64::NEG_INFINITY), i64::MIN);
        assert_eq!(cvttss2si64_low32(3_000_000_000.0), 3_000_000_000);
        assert_eq!(cvttss2si64_low32(f32::NAN), 0);
    }
}
