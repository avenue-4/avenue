use super::*;
#[test]
fn volume_chain() {
    let mut s = crate::Snd::new();
    let vt = s.alloc(0x98, "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    s.wi8(SNDGS + sndgs::MASTERVOL, 127);
    s.wi8(vt + voice::PATCHVOL, 127);
    s.wi32(vt + voice::VOL1, 127 << 16);
    s.wi32(vt + voice::VOL2, 127 << 16);
    isnd_calcvol(&mut s, 0);
    assert_eq!(s.ri8(vt + voice::CALCVOL), (127 * 127 * 127 * 127 / 2048383).trunc::<i8>());
    let t = s.alloc_bytes(vec![0, 64], "t");
    s.w64(vt + voice::F78, t);
    s.w8(vt + voice::F5B, 1);
    isnd_calcvol(&mut s, 0);
    let v = (127 * 127 * 127 * 127 / 2048383) * 64 / 127;
    assert_eq!(s.ri8(vt + voice::CALCVOL), v.trunc::<i8>());
    let curve = s.alloc(256, "c");
    s.w8(curve + v.wrap::<u64>(), 99);
    s.w64(vt + voice::VOLCURVE, curve);
    isnd_calcvol(&mut s, 0);
    assert_eq!(s.r8(vt + voice::CALCVOL), 99);
    // negative volume indexes before the curve
    s.w64(vt + voice::F78, 0);
    s.wi8(vt + voice::PATCHVOL, -127);
    let cv = s.alloc(256, "c2");
    s.w8(cv + 128 - 127, 7); // volume -127 reads curve[-127]
    s.w64(vt + voice::VOLCURVE, cv + 128);
    isnd_calcvol(&mut s, 0);
    assert_eq!(s.r8(vt + voice::CALCVOL), 7);
}
