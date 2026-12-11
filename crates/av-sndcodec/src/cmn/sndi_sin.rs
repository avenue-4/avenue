//! `source/snd/dev/cmn/SNDI_sin.c`

use crate::sse::{addss, mulss};

/// Reduces the input by repeatedly adding -2π while it stays above 2π, then evaluates an odd polynomial x + x^3*K3 + ... + x^13*K13, adding the terms one at a time.
/// Odd powers are built iteratively as x^(n+2) = x^2 * x^n.
/// The operand order of every multiply and add is kept fixed, because it determines which NaN is returned.
pub fn sndi_sin(x: f32) -> f32 {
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
    let x3 = mulss(x, x2);
    let x5 = mulss(x2, x3);
    let x7 = mulss(x2, x5);
    let x9 = mulss(x2, x7);
    let x11 = mulss(x2, x9);
    let x13 = mulss(x2, x11);
    let mut r = addss(mulss(x3, f32::from_bits(0xbe2aaaab)), x);
    r = addss(mulss(x5, f32::from_bits(0x3c088885)), r);
    r = addss(mulss(x7, f32::from_bits(0xb9500d01)), r);
    r = addss(mulss(x9, f32::from_bits(0x3638ef1d)), r);
    r = addss(mulss(x11, f32::from_bits(0xb2d7322b)), r);
    addss(mulss(x13, f32::from_bits(0x2f309211)), r)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn series_and_wrap() {
        assert_eq!(sndi_sin(0.0), 0.0);
        assert!((sndi_sin(1.0) - 1f32.sin()).abs() < 1e-6);
        let tp = f32::from_bits(0x40c90fdb);
        // exactly 2*pi is not wrapped (`>`): the truncated series at 2*pi is far from 0
        assert!(sndi_sin(tp).abs() > 0.01);
        assert_eq!(sndi_sin(tp + 1.0), sndi_sin(tp + 1.0 - tp));
        // far negative: +inf and -inf terms meet, the x86 default NaN
        assert_eq!(sndi_sin(-10000.0).to_bits(), 0xffc0_0000);
    }
}
