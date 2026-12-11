//! Float → integer conversions with the semantics of the x86 instructions
//! the original code was compiled to. Rust's `as` saturates and maps NaN
//! to 0; `cvttss2si`/`cvttsd2si` return 0x80000000 ("integer indefinite")
//! for NaN and out-of-range values, and some results depend on that.

pub use framework::x86::cvttss2si;

pub use framework::x86::cvttsd2si;

pub use framework::x86::cvttsd2si64;

/// `(int)floor(v + 0.5)` on a double, the rounding the original uses for
/// fixed-point conversions (`roundsd $9` then `cvttsd2si`).
#[inline]
pub fn floor_to_int(v: f64) -> i32 {
    cvttsd2si((v + 0.5).floor())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indefinite_integer() {
        assert_eq!(cvttss2si(f32::NAN), i32::MIN);
        assert_eq!(cvttss2si(3.0e9), i32::MIN);
        assert_eq!(cvttss2si(-2.5), -2);
        assert_eq!(cvttsd2si(-2147483648.9), -2147483648);
        assert_eq!(cvttsd2si(2147483647.9), 2147483647);
        assert_eq!(floor_to_int(-0.5), 0);
        assert_eq!(floor_to_int(-0.50001), -1);
    }
}
