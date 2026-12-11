use super::*;
fn layout(m: &mut Mem, az: &[u16]) {
    let n = az.len() as u64;
    m.w8(SNDGS + sndgs::NSPEAKERS, n.trunc::<u8>());
    for (k, &a) in az.iter().enumerate() {
        m.w16(SNDGS + sndgs::SPEAKERAZ + 8 * n + 2 * k as u64, a);
    }
}
#[test]
fn equalpower_curve() {
    assert_eq!(sndi_equalpower(0), 0);
    assert_eq!(sndi_equalpower(127), 127);
    assert_eq!(sndi_equalpower(64), 128 - 4096 / 127);
    assert_eq!(sndi_equalpower(-1), -2);
}
#[test]
fn mono_and_stereo() {
    let mut s = crate::Snd::new();
    layout(&mut s, &[0]);
    sndi_precalcaztospkrvol(&mut s);
    assert_eq!(s.r8(SNDAZTOSPKR + 4 * 77), 0x7f);
    // stereo at 0x4000 / 0xc000
    let mut s = crate::Snd::new();
    layout(&mut s, &[0x4000, 0xc000]);
    sndi_precalcaztospkrvol(&mut s);
    let e = |s: &crate::Snd, i: u64| (s.r8(SNDAZTOSPKR + 4 * i), s.r8(SNDAZTOSPKR + 4 * i + 1));
    // az 0x4000 (i = 0x40) is <= first: (r13*127/ebx, r12*127/ebx) with r12 = 0
    let ebx = 0x1_0000 - 0xc000 + 0x4000;
    assert_eq!(e(&s, 0x40), (sndi_equalpower((0x4000 + 0x4000) * 127 / ebx).trunc::<u8>(), 0));
    // between: az 0x8000 is halfway
    let h = sndi_equalpower(0x4000 * 127 / 0x8000).trunc::<u8>();
    assert_eq!(e(&s, 0x80), (h, h));
    // after last: az 0xe000
    let ebx = 0x1_0000 - 0xe000 + 0x4000;
    let r13 = 0xe000 - 0xc000;
    assert_eq!(
        e(&s, 0xe0),
        (
            sndi_equalpower(r13 * 127 / (r13 + ebx)).trunc::<u8>(),
            sndi_equalpower(ebx * 127 / (r13 + ebx)).trunc::<u8>()
        )
    );
    let out = s.alloc(8, "v");
    sndi_aztospkrvol(&mut s, 0x80 << 8, out);
    assert_eq!(s.ri16(out), i16::from(h.cast_signed()).wrapping_mul(258));
    assert_eq!(s.r16(out + 4), 0, "only n entries are written");
}
