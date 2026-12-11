//! `source/snd/dev/cmn/SNDI_cos.c`

use crate::sse::{addss, mulss, subss};

/// Wraps the input into the range above 2*pi, then evaluates the cosine Taylor series term by term: the x^2 through x^8 terms are added in turn, followed by `- x^10*K10 + x^12*K12` as a packed multiply pair.
/// The operation order is fixed so the floating-point rounding matches the reference exactly.
pub fn sndi_cos(x: f32) -> f32 {
    let two_pi = f32::from_bits(0x40c90fdb);
    let minus_two_pi = f32::from_bits(0xc0c90fdb);
    let mut x = x;
    if x > two_pi {
        loop {
            x = addss(x, minus_two_pi);
            if !(x > two_pi) {
                break;
            }
        }
    }
    let x2 = mulss(x, x);
    let x4 = mulss(x2, x2);
    let x6 = mulss(x2, x4);
    let x8 = mulss(x4, x4);
    // mulps: [x6, x8] * [x6, x2], then * [K12, K10]
    let x12 = mulss(x6, x6);
    let x10 = mulss(x8, x2);
    let t12 = mulss(x12, f32::from_bits(0x310f76c8));
    let t10 = mulss(x10, f32::from_bits(0x3493f27e));
    let mut r = addss(mulss(x2, f32::from_bits(0xbf000000)), f32::from_bits(0x3f800000));
    r = addss(mulss(x4, f32::from_bits(0x3d2aaaab)), r);
    r = addss(mulss(x6, f32::from_bits(0xbab60b61)), r);
    r = addss(mulss(x8, f32::from_bits(0x37d00d01)), r);
    r = subss(r, t10);
    addss(r, t12)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn series_and_wrap() {
        assert_eq!(sndi_cos(0.0), 1.0);
        assert!((sndi_cos(1.0) - 1f32.cos()).abs() < 1e-6);
        let tp = f32::from_bits(0x40c90fdb);
        let x = 1.0 + 2.0 * tp;
        assert_eq!(sndi_cos(x), sndi_cos(x - tp - tp));
        // negative arguments are not wrapped (the series diverges far from 0, as in the original)
        assert!(sndi_cos(-20.0) > 1000.0);
    }
}
