use super::*;
use framework::cast::*;
#[test]
fn seed_adds_to_orig() {
    let mut s = crate::Snd::new();
    sndi_randomseed(&mut s, 10);
    for i in 0..6 {
        assert_eq!(s.r32(SNDIRANDSEED + 4 * i), crate::tables::SNDIRANDSEEDORIG[i.wrap::<usize>()].wrapping_add(10));
    }
}
#[test]
fn step_and_ripple() {
    let mut s = crate::Snd::new();
    // all zero, w5 = 1: w4 = 1, others 0 + carries 0 -> w3 = 1, w2 = 1, w1 = 1, w0 = 1
    s.w32(SNDIRANDSEED + 20, 1);
    assert_eq!(isnd_random(&mut s), 1);
    assert_eq!(s.r32(SNDIRANDSEED + 20), 2);
    // carry: w4 = 0xffffffff + w5 = 1 wraps to 0 with carry 1 into w3
    let mut s = crate::Snd::new();
    s.w32(SNDIRANDSEED + 16, 0xffff_ffff);
    s.w32(SNDIRANDSEED + 20, 1);
    assert_eq!(isnd_random(&mut s), 1);
    assert_eq!(s.r32(SNDIRANDSEED + 16), 0);
    assert_eq!(s.r32(SNDIRANDSEED + 12), 1);
    // ripple: w5 = 0xffffffff wraps; w4 (= w5 + 0 = 0xffffffff) + 1 wraps; w3 (= 0xffffffff) + 1 wraps ...
    let mut s = crate::Snd::new();
    s.w32(SNDIRANDSEED + 20, 0xffff_ffff);
    let r = isnd_random(&mut s);
    assert_eq!(s.r32(SNDIRANDSEED + 20), 0);
    assert_eq!(s.r32(SNDIRANDSEED + 16), 0);
    assert_eq!(s.r32(SNDIRANDSEED + 12), 0);
    assert_eq!(s.r32(SNDIRANDSEED + 8), 0);
    assert_eq!(s.r32(SNDIRANDSEED + 4), 0);
    assert_eq!(r, 0);
    assert_eq!(s.r32(SNDIRANDSEED), 0);
}
