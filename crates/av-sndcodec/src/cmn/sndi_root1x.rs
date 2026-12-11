//! `source/snd/dev/cmn/SNDI_root1x.c`

use crate::sse::{addss, mulss};

/// Approximates sqrt(1+x) with its binomial series.
/// Each term is the previous term multiplied by a fixed coefficient and by x, and the terms are summed onto 1.0 in order.
pub fn sndi_rootof1plusx(x: f32) -> f32 {
    let t1 = mulss(f32::from_bits(0x3f000000), x);
    let t2 = mulss(mulss(f32::from_bits(0xbe800000), t1), x);
    let t3 = mulss(mulss(f32::from_bits(0xbf000000), t2), x);
    let t4 = mulss(mulss(f32::from_bits(0xbf200000), t3), x);
    let t5 = mulss(mulss(f32::from_bits(0xbf333333), t4), x);
    let t6 = mulss(mulss(f32::from_bits(0xbf400000), t5), x);
    let t7 = mulss(mulss(f32::from_bits(0xbf4923a3), t6), x);
    let mut r = addss(t1, 1.0);
    for t in [t2, t3, t4, t5, t6, t7] {
        r = addss(r, t);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn near_sqrt_for_small_x() {
        assert_eq!(sndi_rootof1plusx(0.0), 1.0);
        assert!((sndi_rootof1plusx(0.1) - 1.1f32.sqrt()).abs() < 1e-6);
        assert!((sndi_rootof1plusx(-0.2) - 0.8f32.sqrt()).abs() < 1e-4);
    }
}
