use super::*;
use crate::globals::{SNDDS, SNDMIX, sndds, sndmix};
use crate::mix::testutil::snd_with_heap;

#[test]
fn software_reverb_by_mode() {
    let (mut s, _) = snd_with_heap();
    s.w16(SNDGS + sndgs::RATE, 22050);
    s.w16(SNDGS + FXMODE, 2);
    assert_eq!(sndplatform_fxinit(&mut s, 0, 4), 0);
    assert_eq!(s.r64(SNDDRV + snddrv::SETFX), ADDR_SNDDRV_SETFX);
    assert_eq!(s.r8(SNDMIX + sndmix::FXMODE), 2, "_fxdefault: 4 blocks");
    assert_eq!(s.ri32(crate::globals::SNDFXNUMMODULES), 4);
    s.w16(SNDGS + FXMODE, 0);
    snddrv_setfx(&mut s, 4);
    assert_eq!(s.r8(SNDMIX + sndmix::FXMODE), 0, "restored");
    // Mode 1: the caller's preset (one block).
    let mut d = crate::tables::FXDEFAULT;
    d[4] = 1;
    let h = s.alloc_bytes(d.to_vec(), "preset");
    s.w64(SNDGS + FXPRESET, h);
    s.w16(SNDGS + FXMODE, 1);
    snddrv_setfx(&mut s, 4);
    assert_eq!(s.ri32(crate::globals::SNDFXNUMMODULES), 1);
    // Neither bit: nothing.
    s.w16(SNDGS + FXMODE, 0);
    snddrv_setfx(&mut s, 1);
    assert_eq!(s.ri32(crate::globals::SNDFXNUMMODULES), 1);
    assert_eq!(s.r8(SNDGS + sndgs::CRITDEPTH), 0, "left the critical section");
}

#[test]
fn directsound_voices_take_the_eax_preset() {
    let mut s = Snd::new();
    s.wi16(SNDGS + EAXTYPE, -2);
    s.w32(SNDGS + EAXA, 1234);
    s.wi32(SNDGS + EAXB, -1);
    s.w16(SNDGS + FXMODE, 2);
    snddrv_setfx(&mut s, 0x14);
    assert_eq!(s.r32(SNDDS + sndds::FXTYPE), 0xffff_fffe, "sign-extended i16");
    assert_eq!((s.r32(SNDDS + sndds::FXA), s.ri32(SNDDS + sndds::FXB)), (1234, -1));
    assert_eq!(s.r8(SNDMIX + sndmix::FXMODE), 0, "bit 4 wins over bit 2");
}
