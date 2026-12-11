use super::*;
use crate::globals::{SNDDRV, SNDGS, snddrv, sndgs, voice};
use crate::win::{
    sd3dpos::sndplatform_set3dpos, sdfxlev::sndplatform_setfxlevel, sdhipass::sndplatform_highpass,
    sdlowpas::sndplatform_lowpass, sdtimmul::sndplatform_timemult,
};
use framework::cast::*;
use std::cell::RefCell;

thread_local! { static CALLS: RefCell<Vec<(u64, i32, i32)>> = const { RefCell::new(Vec::new()) }; }
fn rec(_: &mut Snd, n: u64, a: i32) {
    CALLS.with(|c| c.borrow_mut().push((n, a, 0)));
}
fn rec3(_: &mut Snd, n: u64, a: i32, b: i32) {
    CALLS.with(|c| c.borrow_mut().push((n, a, b)));
}
fn calls() -> Vec<(u64, i32, i32)> {
    CALLS.with(|c| std::mem::take(&mut *c.borrow_mut()))
}
const F: u64 = 0x7300_0a01;
const F3: u64 = 0x7300_0a02;

fn setup() -> (Snd, u64, u64) {
    DRV_SET_INT.register(F, rec);
    crate::dispatch::DRV_SET3DPOS.register(F3, rec3);
    let mut s = Snd::new();
    let vt = s.alloc(3 * voice::SIZE.wrap::<usize>(), "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    let t = s.alloc(3 * dv::SIZE.wrap::<usize>(), "drv");
    s.w64(SNDDRV + snddrv::VOICES, t);
    let b = t + 2 * dv::SIZE;
    for (slot, arg) in [
        (dv::SETPITCH, dv::SETPITCHARG),
        (dv::SETTIMEMULT, dv::SETTIMEMULTARG),
        (dv::HIGHPASS, dv::HIGHPASSARG),
        (dv::LOWPASS, dv::LOWPASSARG),
        (dv::SETFX, dv::SETFXARG),
    ] {
        s.w64(b + slot, F);
        s.w64(b + arg, 0x1000 + arg);
    }
    s.w64(b + dv::SET3DPOS, F3);
    s.w64(b + dv::SET3DPOSARG, 0x1000 + dv::SET3DPOSARG);
    calls();
    (s, vt + 2 * voice::SIZE, b)
}

#[test]
fn setpitch_caps_a_dynamic_voice() {
    let (mut s, v, _) = setup();
    let arg = 0x1000 + dv::SETPITCHARG;
    for (flags, p, want) in [
        (0u16, 0x1000u16, 0x1000),
        (0, 0x2000, 0x2000),
        (0, 0x3000, 0x3000),
        (2, 0x3000, 0x2000),
        (2, 0x1fff, 0x1fff),
        (2, 0xffff, 0x2000),
    ] {
        s.w16(v + 0x20, flags);
        s.w16(v + 0x92, p);
        assert_eq!(sndplatform_setpitch(&mut s, 2), 0);
        assert_eq!(calls(), vec![(arg, want, 0)], "flags {flags} pitch {p:#x}");
    }
}

#[test]
fn optional_setters_skip_a_null_slot() {
    let (mut s, _, b) = setup();
    assert_eq!(sndplatform_timemult(&mut s, 2, 77), 0);
    sndplatform_highpass(&mut s, 2, 300);
    sndplatform_lowpass(&mut s, 2, -5);
    assert_eq!(
        calls(),
        vec![
            (0x1000 + dv::SETTIMEMULTARG, 77, 0),
            (0x1000 + dv::HIGHPASSARG, 300, 0),
            (0x1000 + dv::LOWPASSARG, -5, 0)
        ]
    );
    for slot in [dv::SETTIMEMULT, dv::HIGHPASS, dv::LOWPASS] {
        s.w64(b + slot, 0);
    }
    assert_eq!(sndplatform_timemult(&mut s, 2, 77), 0);
    sndplatform_highpass(&mut s, 2, 300);
    sndplatform_lowpass(&mut s, 2, -5);
    assert_eq!(calls(), [] as [(u64, i32, i32); 0]);
}

#[test]
fn fxlevel_and_3dpos_read_the_voice() {
    let (mut s, v, _) = setup();
    s.wi16(v + 0x56, -3);
    s.wi16(v + 0x58, 0x7fff);
    assert_eq!(sndplatform_setfxlevel(&mut s, 2, 0), 0);
    assert_eq!(sndplatform_setfxlevel(&mut s, 2, 1), 0);
    s.w16(v + 0x18, 0xc000);
    s.wi16(v + 0x1a, -0x100);
    sndplatform_set3dpos(&mut s, 2);
    let a = 0x1000 + dv::SETFXARG;
    assert_eq!(calls(), vec![(a, -3, 0), (a, 0x7fff, 0), (0x1000 + dv::SET3DPOSARG, 0xc000, -0x100)]);
}
