//! Unit tests of the S08 voice controls (`_SNDfxlevel`, `_SNDCTRL_drylevel`, `_SNDmastervol`,
//! `_SNDover`, `_SNDtimeremaining`, `_SNDfxinitbus` / `_SNDfxmasterlevel`) over the three test
//! voices of `sstop` (handles 0x100..0x102, voices 0 and 2 share patch key 5).

use crate::cmn::sstop::tests::voices;
use crate::cmn::{sctrldry, seffect, sfxlevel, smasterv, sover, stimerem};
use crate::dispatch::{DRV_GETFRAME, DRV_SET_INT};
use crate::globals::{SNDDRV, SNDDS, SNDGS, drvvoice as dv, snddrv, sndgs, voice};
use crate::{Snd, SndPtr};
use framework::cast::*;
use std::cell::RefCell;

thread_local! { static SET: RefCell<Vec<(u64, i32)>> = const { RefCell::new(Vec::new()) }; }
fn setfx(_: &mut Snd, n: SndPtr, a: i32) {
    SET.with(|l| l.borrow_mut().push((n, a)));
}
fn frame(s: &mut Snd, n: SndPtr) -> i32 {
    s.ri32(n)
}

fn setup() -> (Snd, SndPtr, SndPtr) {
    let mut s = voices();
    s.w8(SNDGS + sndgs::INITED, 1);
    DRV_SET_INT.register(0x7400_0301, setfx);
    DRV_GETFRAME.register(0x7400_0302, frame);
    let vt = s.r64(SNDGS + sndgs::VOICES);
    let dt = s.r64(SNDDRV + snddrv::VOICES);
    for i in 0..3u64 {
        let (v, d) = (vt + i * voice::SIZE, dt + i * dv::SIZE);
        s.w16(v + 0x20, 4); // software, fx bus type 4; no mixer voices (+0x1f 0)
        s.w64(d + dv::SETFX, 0x7400_0301);
        s.w64(d + dv::SETFXARG, 0x1000 + i);
        s.w64(d + dv::GETFRAME, 0x7400_0302);
        s.w64(d + dv::GETFRAMEARG, d + 0x100);
    }
    (s, vt, dt)
}

#[test]
fn fxlevel_sets_every_voice_of_the_key() {
    let (mut s, vt, _) = setup();
    s.wi8(SNDGS + 0x28a, 64);
    s.wi8(vt + 0x54, 127);
    s.wi8(vt + 2 * voice::SIZE + 0x54, 2);
    assert_eq!(sfxlevel::snd_fxlevel(&mut s, 0x102, 0, 100), 2);
    assert_eq!((s.r8(vt + 0x55), s.r8(vt + voice::SIZE + 0x55), s.r8(vt + 2 * voice::SIZE + 0x55)), (100, 0, 100));
    assert_eq!(s.r16(vt + 0x56), ((127 * 100 * 64) >> 6).trunc::<u16>());
    let set = SET.with(|l| std::mem::take(&mut *l.borrow_mut()));
    assert_eq!(set, vec![(0x1000, (127 * 100 * 64) >> 6), (0x1002, (2 * 100 * 64) >> 6)]);
    assert_eq!(sfxlevel::snd_fxlevel(&mut s, 0x105, 0, 1), -8);
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(sfxlevel::snd_fxlevel(&mut s, 0x100, 0, 1), -10);
}

#[test]
fn drylevel_and_mastervol() {
    let (mut s, vt, _) = setup();
    assert_eq!(sctrldry::snd_ctrl_drylevel(&mut s, 0x100, 90), 0);
    assert_eq!((s.r8(vt + 0x53), s.r8(vt + voice::SIZE + 0x53), s.r8(vt + 2 * voice::SIZE + 0x53)), (90, 0, 90));
    assert_eq!(sctrldry::snd_ctrl_drylevel(&mut s, 0x7, 1), -8);
    // Master volume: every playing master voice gets its volume recomputed.
    for i in 0..3u64 {
        let v = vt + i * voice::SIZE;
        s.wi8(v + voice::PATCHVOL, 127);
        s.wi32(v + voice::VOL1, 127 << 16);
        s.wi32(v + voice::VOL2, 127 << 16);
    }
    s.w8(vt + voice::SIZE + voice::STATE, 2); // released: skipped
    s.wi32(vt + 2 * voice::SIZE, -5); // a slave: skipped
    assert_eq!(smasterv::snd_mastervol(&mut s, 127), 0);
    assert_eq!(s.ri8(SNDGS + sndgs::MASTERVOL), 127);
    assert_eq!(
        (
            s.ri8(vt + voice::CALCVOL),
            s.ri8(vt + voice::SIZE + voice::CALCVOL),
            s.ri8(vt + 2 * voice::SIZE + voice::CALCVOL)
        ),
        (127, 0, 0)
    );
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(smasterv::snd_mastervol(&mut s, 1), -10);
    assert_eq!(sctrldry::snd_ctrl_drylevel(&mut s, 0x100, 1), -10);
}

#[test]
fn over_and_time_remaining() {
    let (mut s, vt, dt) = setup();
    assert_eq!((sover::snd_over(&s, 0x100), sover::snd_over(&s, 0x103)), (0, 1));
    // Voice 0: end 22050 frames at 22050 Hz from frame 0, pitch 0x1000, multiplier 0x1000: 100.
    for i in [0u64, 2] {
        let v = vt + i * voice::SIZE;
        s.wi32(v + 0x10, 22050);
        s.w16(v + 0x1c, 22050);
        s.w16(v + voice::PITCH, 0x1000);
        s.w16(v + 0x5e, 0x1000);
    }
    s.wi32(dt + 0x100, 0);
    s.wi32(dt + 2 * dv::SIZE + 0x100, 11025);
    assert_eq!(stimerem::snd_timeremaining(&mut s, 0x100), 100);
    // Voice 0 loops: only voice 2 counts (half the time left).
    s.wi32(vt + 0x14, 1);
    assert_eq!(stimerem::snd_timeremaining(&mut s, 0x100), 50);
    // A pitch below 17 reads as "forever"; no frame (< 0) is skipped.
    s.w16(vt + 2 * voice::SIZE + voice::PITCH, 16);
    assert_eq!(stimerem::snd_timeremaining(&mut s, 0x102), 0x7fffffff);
    s.wi32(dt + 2 * dv::SIZE + 0x100, -1);
    assert_eq!(stimerem::snd_timeremaining(&mut s, 0x102), -7);
    assert_eq!(stimerem::snd_timeremaining(&mut s, 0x109), -7);
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!((sover::snd_over(&s, 0x100), stimerem::snd_timeremaining(&mut s, 0x100)), (-10, -10));
}

#[test]
fn fx_buses() {
    assert_eq!(seffect::sndctrli_getfxbus(1, 0x10), SNDGS + 0x2a8 + 32);
    assert_eq!(seffect::sndctrli_getfxbus(0, 0x24 | 0x83), SNDGS + 0x288); // bits 0..1 and 5..7 are not part of the location
    assert_eq!(seffect::sndctrli_getfxbus(0, 0x104), 0);
    assert_eq!(seffect::sndctrli_getfxbus(0, 0x14), 0);
    assert_eq!(seffect::sndctrli_getfxbus(0, 0x8001), 0);
    assert_eq!(
        (
            seffect::sndctrli_fxbustoplayloc(0x10),
            seffect::sndctrli_fxbustoplayloc(0x80),
            seffect::sndctrli_fxbustoplayloc(0x6f)
        ),
        (4, 0x10, 0)
    );
    let (mut s, vt, _) = setup();
    // Bit 7 only: the DirectSound bus (EAX off: SNDDX_fxinit just records), master level 90.
    assert_eq!(seffect::snd_fxinitbus(&mut s, 0x80, 90, 3, 0x55, -2), 0);
    assert_eq!(
        (s.r16(SNDGS + 0x2a8), s.r64(SNDGS + 0x2b0), s.ri32(SNDGS + 0x2b8), s.ri8(SNDGS + 0x2aa)),
        (3, 0x55, -2, 90)
    );
    assert_eq!((s.r32(SNDDS + 0x20b0), s.r32(SNDDS + 0x20b4), s.ri32(SNDDS + 0x20b8)), (3, 0x55, -2));
    assert_eq!(s.r64(SNDDRV + snddrv::SETFX), crate::win::sdfxinit::ADDR_SNDDRV_SETFX);
    // Every voice's own level on bus 0 is applied again, through `_SNDfxlevel` on its handle:
    // the key group of voices 0 and 2 twice, voice 1 once.
    let set = SET.with(|l| std::mem::take(&mut *l.borrow_mut()));
    assert_eq!(set.iter().map(|x| x.0).collect::<Vec<_>>(), vec![0x1000, 0x1002, 0x1001, 0x1000, 0x1002]);
    // Type 0: the master level is 0; bit 8 has no location (only the master level).
    assert_eq!(seffect::snd_fxinitbus(&mut s, 0x100, 90, 0, 0, 0), 0);
    assert_eq!(s.ri8(SNDGS + 0x2aa), 0);
    assert_eq!(seffect::snd_fxmasterlevel(&mut s, 0x10, 33), 0);
    assert_eq!((s.ri8(SNDGS + 0x28a), s.ri8(SNDGS + 0x2aa)), (33, 0));
    let _ = vt;
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(
        (seffect::snd_fxinitbus(&mut s, 0x80, 1, 1, 0, 0), seffect::snd_fxmasterlevel(&mut s, 0x80, 1)),
        (-10, -10)
    );
}
