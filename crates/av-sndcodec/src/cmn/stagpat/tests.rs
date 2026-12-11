use super::*;
use crate::dispatch::BANK_USERDATA;

#[test]
fn findfreekey_skips_zero_and_held_keys() {
    let mut m = Mem::new();
    crate::globals::map_globals(&mut m);
    assert_eq!(sndbanki_findfreekey(&mut m), 1);
    m.w8(FREEKEY, 0xff);
    assert_eq!(sndbanki_findfreekey(&mut m), 1); // 0 is skipped
    let vt = m.alloc(3 * voice::SIZE.wrap::<usize>(), "voices");
    m.w64(SNDGS + sndgs::VOICES, vt);
    m.wi16(SNDGS + sndgs::NVOICES, 3);
    m.w8(vt + voice::STATE, 1);
    m.w8(vt + voice::KEY, 2);
    m.w8(vt + voice::SIZE + voice::STATE, 2);
    m.w8(vt + voice::SIZE + voice::KEY, 3);
    m.w8(vt + 2 * voice::SIZE + voice::KEY, 4); // free voice: its key does not count
    assert_eq!(sndbanki_findfreekey(&mut m), 4);
    assert_eq!(m.r8(FREEKEY), 4);
    m.w8(FREEKEY, 0xfe);
    m.w8(vt + voice::KEY, 0xff);
    m.w8(vt + voice::SIZE + voice::KEY, 1);
    assert_eq!(sndbanki_findfreekey(&mut m), 2); // 0xff held, 0 skipped, 1 held
}

fn cb(s: &mut Snd, b: SndPtr) {
    let n = s.r32(b + 0x10) + s.r32(SNDGS + 0x2f0);
    s.w32(SNDGS + 0x2f0, n);
}

#[test]
fn playpatch_without_a_render_mode_plays_nothing() {
    let mut s = Snd::new();
    s.w8(SNDGS + sndgs::INITED, 1);
    BANK_USERDATA.register(0x7400_0101, cb);
    s.wi8(SNDGS + sndgs::NUSERDATACB, 1);
    s.w64(SNDGS + sndgs::USERDATACB, 0x7400_0101);
    let opts = s.alloc(0x18, "opts");
    crate::cmn::splysdef::snd_playsetdef(&mut s, opts);
    // A patch of one timbre with a user-data entry of 3 bytes.
    let p = s.alloc_bytes(vec![0, 0, 0, 0, 0x14, 0x03, 1, 2, 3, 0xff, 0, 0], "patch");
    assert_eq!(sndbanki_playpatch(&mut s, 0, 0, 0, 0, opts), -8);
    let k0 = s.r8(FREEKEY);
    assert_eq!(sndbanki_playpatch(&mut s, 0, p, 0, 0, opts), -9);
    assert_eq!(s.r8(FREEKEY), k0.wrapping_add(1)); // a key was taken
    assert_eq!(s.r32(SNDGS + 0x2f0), 0); // no timbre played: no user-data callback
    // A key outside the timbre's range: still nothing.
    s.w8(opts + 2, 0x80);
    assert_eq!(sndbanki_playpatch(&mut s, 0, p, 0, 0, opts), -9);
    // playtimbre itself: no render mode at all.
    let hdr = s.alloc(ipatch::SIZE.wrap::<usize>(), "hdr");
    assert_eq!(sndbanki_playtimbre(&mut s, 0, 0, p, opts, hdr, 60, 127, 0), -9);
}
