//! Fixed-point helpers of `FreeType` 2.0.4 (src/base/ftcalc.c, `FT_LONG64`
//! branch) as compiled into the game.
//!
//! In the game's build every `FreeType` `long` (`FT_Long`, `FT_Pos`, `FT_Fixed`,
//! `TPos`, ...) is 32-bit while `FT_Int64` is 64-bit: `FT_MulFix` multiplies the
//! sign-stripped 32-bit operands with `imulq` and truncates the result back
//! to 32 bits (machine code of _`FT_MulFix` / _`FT_DivFix` / _`FT_MulDiv`). The
//! negations below wrap like the `negl` instructions do.

/// `FT_MulFix`: `a * b / 0x1_0000`, rounded half away from zero.
use framework::cast::*;
pub fn mul_fix(a: i32, b: i32) -> i32 {
    let negative = (a < 0) != (b < 0);
    let ua = i64::from(a.wrapping_abs());
    let ub = i64::from(b.wrapping_abs());
    let c = (((ua.wrapping_mul(ub)).wrapping_add(0x8000).cast_unsigned() >> 16).trunc::<u32>()).cast_signed();
    if negative { c.wrapping_neg() } else { c }
}

/// `FT_DivFix`: `a * 0x1_0000 / b`, rounded; 0x7FFFFFFF (with the sign of
/// the result) when `b` is 0.
pub fn div_fix(a: i32, b: i32) -> i32 {
    let ub = b.wrapping_abs();
    let q = if ub == 0 {
        0x7FFF_FFFF
    } else {
        let n = (i64::from(a.wrapping_abs()) << 16).wrapping_add(i64::from(ub >> 1));
        (n / i64::from(ub)).trunc::<i32>()
    };
    if (a ^ b) < 0 { q.wrapping_neg() } else { q }
}

/// `FT_MulDiv`: `a * b / c`, rounded; 0x7FFFFFFF (with the sign of the
/// result) when `c` is 0.
pub fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    let negative = ((a < 0) != (b < 0)) != (c < 0);
    let uc = c.wrapping_abs();
    let q = if uc <= 0 {
        0x7FFF_FFFF
    } else {
        let p = i64::from(a.wrapping_abs()).wrapping_mul(i64::from(b.wrapping_abs()));
        (p.wrapping_add(i64::from(uc.cast_unsigned() >> 1)) / i64::from(uc)).trunc::<i32>()
    };
    if negative { q.wrapping_neg() } else { q }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mul_fix_rounds_half_away_from_zero() {
        assert_eq!(mul_fix(3, 0x8000), 2);
        assert_eq!(mul_fix(-3, 0x8000), -2);
        assert_eq!(mul_fix(1, 0x7FFF), 0);
        assert_eq!(mul_fix(1854, div_fix(12 << 6, 2048)), 695);
    }

    #[test]
    fn div_fix_of_pixel_sizes() {
        // FT_Set_Pixel_Sizes(12) on a 2048 units/EM face.
        assert_eq!(div_fix(12 << 6, 2048), 0x6000);
        assert_eq!(div_fix(-1, 2), -0x8000);
        assert_eq!(div_fix(5, 0), 0x7FFF_FFFF);
    }

    #[test]
    fn mul_div_rounds() {
        assert_eq!(mul_div(7, 3, 2), 11);
        assert_eq!(mul_div(-7, 3, 2), -11);
        assert_eq!(mul_div(1, 1, 0), 0x7FFF_FFFF);
    }
}
