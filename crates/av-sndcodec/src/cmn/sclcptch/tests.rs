use super::*;
use crate::globals::{SNDGS, sndgs};
#[test]
fn octaves() {
    let s = crate::Snd::new();
    let c0 = i32::from(crate::tables::SNDCENTS[0]);
    assert_eq!(isnd_detunetolinear(&s, 0), ((c0 | 0x100) * 4096) >> 8);
    assert_eq!(isnd_detunetolinear(&s, 1200), ((c0 | 0x100) * 8192) >> 8);
    assert_eq!(isnd_detunetolinear(&s, -1200), ((c0 | 0x100) * 2048) >> 8);
    let i = ((-600i32 * 13981) >> 16) + 256;
    assert_eq!(
        isnd_detunetolinear(&s, -600),
        ((i32::from(crate::tables::SNDCENTS[i.wrap::<usize>()]) | 0x100) * 4096) >> 9
    );
}
#[test]
fn calcpitch_cached_and_modulated() {
    let mut s = crate::Snd::new();
    let vt = s.alloc(2 * 0x98, "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    let p = vt + 0x98;
    s.w16(p + voice::LINPITCH, 0x2000);
    s.w16(p + voice::BASEPITCH, 0x1800);
    isnd_calcpitch(&mut s, 1);
    assert_eq!(s.r16(p + voice::PITCH), 0x3000);
    // recomputed: detune 100, modulation without table reads the byte itself
    s.w16(p + voice::LINPITCH, 0);
    s.wi16(p + voice::DETUNE, 100);
    s.wi16(p + voice::F8A, 64);
    s.wi8(p + voice::F58, 64 + 10);
    let tab = s.alloc_bytes(vec![64 + 20, 0, 0, 64 - 5], "tab");
    s.w64(p + voice::F80, tab);
    s.w8(p + voice::F5C, 3);
    s.wi16(p + voice::F88, 128);
    isnd_calcpitch(&mut s, 1);
    let lin = isnd_detunetolinear(&s, 100 + 10 + ((-5 * 128) >> 6)).trunc::<u16>();
    assert_eq!(s.r16(p + voice::LINPITCH), lin);
    assert_eq!(s.r16(p + voice::PITCH), ((u32::from(lin) * 0x1800) >> 12).trunc::<u16>());
    // with the table, the i8 at that field indexes it
    s.w16(p + voice::LINPITCH, 0);
    s.w64(p + voice::F80, 0);
    s.wi8(p + voice::F58, 3);
    s.w64(p + voice::F70, tab);
    isnd_calcpitch(&mut s, 1);
    assert_eq!(s.r16(p + voice::LINPITCH), isnd_detunetolinear(&s, 100 + ((-5 * 64) >> 6)).trunc::<u16>());
}
