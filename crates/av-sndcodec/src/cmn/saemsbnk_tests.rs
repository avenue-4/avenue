//! Unit tests of saemsbnk.c (S09) over the three test voices of `sstop` (handles 0x100..0x102)
//! with recording driver setters.

use super::*;
use crate::cmn::sstop::tests::voices;
use crate::dispatch::{DRV_GETFRAME, DRV_SET_INT, DRV_SET3DPOS};
use crate::globals::{SNDDRV, drvvoice as dv, snddrv};
use std::cell::RefCell;

thread_local! { static SET: RefCell<Vec<(u64, i32)>> = const { RefCell::new(Vec::new()) }; }
fn rec(_: &mut Snd, n: SndPtr, a: i32) {
    SET.with(|l| l.borrow_mut().push((n, a)));
}
fn rec3d(_: &mut Snd, n: SndPtr, a: i32, b: i32) {
    SET.with(|l| l.borrow_mut().push((n, a * 100000 + b)));
}
fn frame(s: &mut Snd, n: SndPtr) -> i32 {
    s.ri32(n)
}
fn taken() -> Vec<(u64, i32)> {
    SET.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// A bank player component: static (patch list {0x4005, 0x4007}, version byte `ver`), inputs.
fn player(s: &mut Snd, ver: i8) -> (SndPtr, SndPtr) {
    let sp = s.alloc(0x28, "static");
    let pl = s.alloc(16, "patches");
    let e = s.alloc_bytes(vec![0x05, 0x40, 0, 0, 0x07, 0x40, 0, 0], "entries");
    s.w64(pl, e);
    s.wi16(pl + 8, 2);
    s.w64(sp + 0x10, pl);
    let bh = s.alloc(0x40, "bank hdr");
    s.wi8(bh + 2, ver);
    let hp = s.alloc_bytes(vec![3, 0, 0, 0], "bank handle");
    s.w64(bh + 0x38, hp);
    s.w64(sp + 0x18, bh);
    let c = s.alloc(0x58, "player");
    s.w64(c, sp);
    let ip = s.alloc(0x30, "inputs");
    s.w64(c + 0x18, ip);
    (c, ip)
}

#[test]
fn patch_number_and_linkbank() {
    assert_eq!(sndaemsi_getpatchnumber(0xc123), 0x0123);
    assert_eq!(sndaemsi_getpatchnumber(-1), 0x3fff);
    let mut s = Snd::new();
    snd_aems_linkbank(&mut s);
    assert_eq!(s.r64(SNDAEMS + ga::PLAYER_BANK), ADDR_UPDATEPLAYERBANK);
    crate::cmn::register();
    assert!(crate::dispatch::AEMS_PLAYER.find(ADDR_UPDATEPLAYERBANK).is_some());
}

#[test]
fn start_clips_controls_and_plays_the_patch() {
    let mut s = voices();
    let (c, ip) = player(&mut s, 9);
    s.wi32(ip, 0x12345); // pitch
    s.wi32(ip + 4, 300); // time multiplier
    s.wi32(ip + 8, 0x4000); // volume
    s.wi32(ip + 0xc, 0x1_0020); // azimuth: the low 16 bits
    s.wi32(ip + 0x10, -5); // elevation: negative clips to +0x3fff (movl zero extension)
    s.wi32(ip + 0x14, 0x1234);
    s.wi32(ip + 0x18, 9); // index clamped to the last patch
    s.wi32(ip + 0x1c, 1);
    s.wi32(ip + 0x20, 0x20000);
    s.wi32(ip + 0x24, 7);
    s.wi32(ip + 0x28, 0x100);
    sndaemsi_updateplayerbank(&mut s, c);
    assert_eq!(s.r16(c + 0x40), 0x4007);
    assert_eq!((s.r16(c + 0x44), s.r16(c + 0x46), s.r16(c + 0x4c)), (0xffff, 300, 0x4000));
    assert_eq!((s.r16(c + 0x48), s.ri16(c + 0x4a), s.r16(c + 0x4e)), (0x20, 0x3fff, 0x1234));
    assert_eq!((s.r16(c + 0x50), s.r16(c + 0x52), s.r16(c + 0x54)), (0xffff, 7, 0x100));
    // not initialized: `_SNDBANK_play` returns -10 -> not playing, no time left
    assert_eq!((s.ri32(c + 0x2c), s.ri32(c + 0x20), s.ri32(c + 0x24), s.ri32(c + 0x28)), (-10, 0, 0, 0));
    assert_eq!(s.r8(c + 0x42), 1, "the start input is latched");
    // still "playing" with a bad handle: SNDVOICEI_get < 0 clears the status
    s.wi32(c + 0x20, 5);
    s.wi32(c + 0x24, 5);
    sndaemsi_updateplayerbank(&mut s, c);
    assert_eq!((s.ri32(c + 0x20), s.ri32(c + 0x24), s.ri32(c + 0x28)), (0, 0, 0));
}

#[test]
fn stop_and_hold_transitions() {
    let mut s = voices();
    let (c, ip) = player(&mut s, 8);
    s.w8(c + 0x42, 1);
    s.wi32(c + 0x2c, 0x7777);
    s.wi32(ip + 0x1c, 0);
    sndaemsi_updateplayerbank(&mut s, c);
    assert_eq!((s.ri32(c + 0x20), s.ri32(c + 0x24), s.ri32(c + 0x28), s.ri32(c + 0x2c)), (0, 0, 0, -1));
    assert_eq!(s.r8(c + 0x42), 0);
    s.wi32(ip + 0x1c, 2);
    sndaemsi_updateplayerbank(&mut s, c);
    assert_eq!((s.ri32(ip + 0x1c), s.r8(c + 0x42)), (0, 0), "hold without playing: back to 0");
    s.w8(c + 0x42, 1);
    s.wi32(ip + 0x1c, 2);
    s.wi32(c + 0x2c, -1);
    sndaemsi_updateplayerbank(&mut s, c);
    assert_eq!((s.ri32(ip + 0x1c), s.r8(c + 0x42)), (2, 2), "hold while playing");
    s.wi32(ip + 0x1c, 1);
    sndaemsi_updateplayerbank(&mut s, c);
    assert_eq!(s.ri32(c + 0x2c), -1, "1 after 2: no new play");
}

#[test]
fn playing_updates_times_and_changed_controls() {
    let mut s = voices();
    s.w8(SNDGS + sndgs::INITED, 1);
    s.wi8(SNDGS + sndgs::MASTERVOL, 100);
    DRV_SET_INT.register(0x7509_0101, rec);
    DRV_SET3DPOS.register(0x7509_0102, rec3d);
    DRV_GETFRAME.register(0x7509_0103, frame);
    let vt = s.r64(SNDGS + sndgs::VOICES);
    let dt = s.r64(SNDDRV + snddrv::VOICES);
    let (v, d) = (vt + voice::SIZE, dt + dv::SIZE);
    s.w16(v + 0x1c, 22050);
    s.w16(v + 0x20, 4); // software voice with no mixer voices: setvol returns early
    for (slot, arg) in [
        (dv::SETPITCH, dv::SETPITCHARG),
        (dv::LOWPASS, dv::LOWPASSARG),
        (dv::HIGHPASS, dv::HIGHPASSARG),
        (dv::SETTIMEMULT, dv::SETTIMEMULTARG),
        (dv::SETFX, dv::SETFXARG),
    ] {
        s.w64(d + slot, 0x7509_0101);
        s.w64(d + arg, slot);
    }
    s.w64(d + dv::SET3DPOS, 0x7509_0102);
    s.w64(d + dv::SET3DPOSARG, dv::SET3DPOS);
    let fr = s.alloc(4, "frame");
    s.wi32(fr, 44100);
    s.w64(d + dv::GETFRAME, 0x7509_0103);
    s.w64(d + dv::GETFRAMEARG, fr);
    let (c, ip) = player(&mut s, 8);
    s.w8(c + 0x42, 1);
    s.wi32(ip + 0x1c, 1);
    s.wi32(c + 0x2c, 0x101);
    taken();
    sndaemsi_updateplayerbank(&mut s, c);
    assert_eq!(s.ri32(c + 0x28), 44100 * 1000 / 22050, "position in ms");
    let want =
        (crate::cmn::stimerem::snd_timeremaining(&mut s, 0x101).wrapping_mul(10).cast_unsigned()).min(0x7fff_ffff);
    assert_eq!(s.r32(c + 0x24), want);
    assert!(taken().is_empty(), "nothing changed (all controls 0)");
    s.wi32(ip, 0x2000);
    s.wi32(ip + 8, 0x7fff);
    s.wi32(ip + 0x10, 0x10);
    s.wi32(ip + 0x20, 500);
    s.wi32(ip + 0x24, 600);
    s.wi32(ip + 4, 700);
    s.wi32(fr, 3_000_000);
    sndaemsi_updateplayerbank(&mut s, c);
    assert_eq!(
        s.ri32(c + 0x28),
        crate::cmn::smath64::isnd_divu64(crate::cmn::smath64::isnd_mulu64(3_000_000, 1000), 22050)
    );
    assert_eq!(s.r16(v + 0x92), 0x2000);
    assert_eq!(s.r32(v + voice::VOL1), 0x7fff << 8);
    // 100 * 0x7fff / 0x7fff (the binary's multiply-shift division)
    assert_eq!(s.r8(v + voice::CALCVOL), 100);
    assert_eq!((s.r16(v + 0x18), s.ri16(v + 0x1a), s.r16(v + 0x5e)), (0, 0x10, 700));
    assert_eq!(
        taken(),
        vec![
            (dv::SETPITCH, 0x2000),
            (dv::SET3DPOS, 0x10),
            (dv::LOWPASS, 500),
            (dv::HIGHPASS, 600),
            (dv::SETTIMEMULT, 700)
        ]
    );
    s.wi32(ip + 0x14, 0x7f00);
    sndaemsi_updateplayerbank(&mut s, c);
    assert_eq!(s.r8(v + 0x55), 0x7f);
    assert_eq!(taken().iter().filter(|e| e.0 == dv::SETFX).count(), 1, "fx level through the platform");
    s.wi32(fr, 1);
    s.w16(v + 0x1c, 0);
    s.w16(v + voice::PITCH, 0); // `_SNDtimeremaining` then skips its own division by the rate
    let e =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sndaemsi_updateplayerbank(&mut s, c))).err().unwrap();
    assert!(crate::panic_text(&*e).contains("sndaemsi_updateplayerbank"), "rate 0: unguarded idiv");
}
