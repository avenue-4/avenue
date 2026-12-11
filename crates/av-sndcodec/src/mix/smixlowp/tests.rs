use super::*;
use crate::globals::mixvoice as mv;
use crate::mix::testutil::snd_with_heap;

#[test]
fn adds_modifies_and_removes_the_low_pass() {
    let (mut s, _) = snd_with_heap();
    let mix = s.alloc(3 * 0x70, "mix");
    s.w64(SNDMIX + sndmix::VOICES, mix);
    s.w16(SNDGS + sndgs::RATE, 22050);
    let v = mix + 2 * 0x70;
    mix_setlowpass(&mut s, 2, 0.25);
    let n = s.r64(v + 0x60);
    assert!(n != 0);
    assert_eq!((s.r64(v + mv::CHAIN), s.r16(n + 0x30), s.r64(n + 8)), (n, 0x28, 0));
    // The node as SFILTER_modifyLPFRC leaves it for {cvttss2si(22050*0.25) << 7, 22050 << 8, 256}.
    let mut e = Snd::new();
    let st = e.alloc(0x48, "st");
    let p = e.alloc(12, "p");
    crate::mix::sflpf::sfilter_createlpfrc(&mut e, st);
    e.wi32(p, 5512 << 7);
    e.wi32(p + 4, 22050 << 8);
    e.wi32(p + 8, 256);
    sfilter_modifylpfrc(&mut e, st, p);
    assert_eq!(s.bytes(n + 0x38, 0x10), e.bytes(st + 0x38, 0x10));
    // Again: the same node, new values.
    mix_setlowpass(&mut s, 2, 0.5);
    assert_eq!(s.r64(v + 0x60), n);
    // 1.0 or NaN: removed.
    mix_setlowpass(&mut s, 2, f32::NAN);
    assert_eq!((s.r64(v + 0x60), s.r64(v + mv::CHAIN)), (0, 0));
    mix_setlowpass(&mut s, 2, 1.0);
    assert_eq!(s.r64(v + 0x60), 0);
}
