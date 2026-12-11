use super::*;
#[test]
fn picks_compatible_modes() {
    let mut s = crate::Snd::new();
    let modes = [0x0004u16, 0x0010 | 0x0001, 0x0080 | 0x0008, 0x0204];
    s.w8(SNDGS + sndgs::NRENDERMODES, modes.len().trunc::<u8>());
    for (k, &md) in modes.iter().enumerate() {
        s.w16(SNDGS + sndgs::RENDERMODES + 2 * k as u64, md);
    }
    let it = s.alloc(4, "it");
    let hdr = s.alloc(0x20, "hdr");
    // no wish: every non-zero mode except the bit-7 one (hdr+3 != 1)
    let mut got = vec![];
    loop {
        let r = sndi_validrendermode(&mut s, it, hdr);
        if r == 0 {
            break;
        }
        got.push((r, s.ri32(it)));
    }
    assert_eq!(got, vec![(0x4, 1), (0x11, 2), (0x204, 4)]);
    assert_eq!(s.ri32(it), 4);
    // hdr+3 == 1 accepts bit 7
    s.wi32(it, 2);
    s.w8(hdr + 3, 1);
    assert_eq!(sndi_validrendermode(&mut s, it, hdr), 0x88);
    // wish 0x200: only the last mode, reduced to the intersection
    s.wi32(it, 0);
    s.w16(hdr + 0x18, 0x200);
    assert_eq!(sndi_validrendermode(&mut s, it, hdr), 0x200);
    assert_eq!(s.ri32(it), 4);
    // wish bit 2 of the 0x3 field: mode 1 has only bit 0 -> rejected
    s.wi32(it, 1);
    s.w16(hdr + 0x18, 0x2);
    assert_eq!(sndi_validrendermode(&mut s, it, hdr), 0x88);
    s.wi32(it, 9);
    assert_eq!(sndi_validrendermode(&mut s, it, hdr), 0);
    assert_eq!(s.ri32(it), 9);
}
