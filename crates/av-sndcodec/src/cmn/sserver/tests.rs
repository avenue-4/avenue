use super::*;
use crate::state::SNDLOCK;
use crate::win::smutex::{sndi_mutexalloc, sndi_mutexfree};
#[test]
fn depth_and_lock() {
    let mut s = Snd::new();
    // no mutex yet: only the depth counts
    sndsys_entercritical(&mut s);
    assert_eq!((s.r8(SNDGS + sndgs::CRITDEPTH), SNDLOCK.depth_here()), (1, 0));
    sndsys_leavecritical(&mut s);
    sndi_mutexalloc(&mut s);
    sndsys_entercritical(&mut s);
    sndsys_entercritical(&mut s);
    assert_eq!((s.r8(SNDGS + sndgs::CRITDEPTH), SNDLOCK.depth_here()), (2, 2));
    sndsys_leavecritical(&mut s);
    sndsys_leavecritical(&mut s);
    assert_eq!((s.r8(SNDGS + sndgs::CRITDEPTH), SNDLOCK.depth_here()), (0, 0));
    sndi_mutexfree(&mut s);
}

use crate::dispatch::{CLIENT_100HZ, DRV_SET_INT};
use crate::globals::{SNDDRV, drvvoice as dv, snddrv, voice};
use std::cell::RefCell;

thread_local! { static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }
fn log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}
fn c1(s: &mut Snd) {
    LOG.with(|l| l.borrow_mut().push(format!("c1 d={}", s.r8(SNDGS + sndgs::SERVERDEPTH))));
}
fn c2(_: &mut Snd) {
    LOG.with(|l| l.borrow_mut().push("c2".into()));
}
fn pitch(_: &mut Snd, _n: SndPtr, a: i32) {
    LOG.with(|l| l.borrow_mut().push(format!("pitch {a}")));
}

/// `sstop`'s three voices (0 and 2 share a key), initialized; every voice silent for
/// `SNDPLATFORM_setvol` (mixer flag, no channels) and with a logging pitch setter.
fn voices() -> Snd {
    let mut s = crate::cmn::sstop::tests::voices();
    s.w8(SNDGS + sndgs::INITED, 1);
    DRV_SET_INT.register(0x7300_1102, pitch);
    let t = s.r64(SNDDRV + snddrv::VOICES);
    for i in 0..3u64 {
        let v = s.r64(SNDGS + sndgs::VOICES) + i * voice::SIZE;
        s.w16(v + 0x20, 4);
        s.w64(t + i * dv::SIZE + dv::SETPITCH, 0x7300_1102);
        s.w32(v + voice::ENVTICKS, 1000);
    }
    s
}
fn vp(s: &Snd, i: u64) -> SndPtr {
    s.r64(SNDGS + sndgs::VOICES) + i * voice::SIZE
}
fn stops(s: &Snd, i: u64) -> u32 {
    s.r32(s.r64(SNDDRV + snddrv::VOICES) + i * dv::SIZE + dv::NODE + 4)
}

#[test]
fn clients_clock_and_depth() {
    let mut s = voices();
    CLIENT_100HZ.register(0x7300_1103, c1);
    CLIENT_100HZ.register(0x7300_1104, c2);
    crate::cmn::sclnt100::sndsys_add100hzclient(&mut s, 0x7300_1103);
    crate::cmn::sclnt100::sndsys_add100hzclient(&mut s, 0x7300_1104);
    s.w32(SNDGS + sndgs::CLOCK, 41);
    sndsysi_100hzserver(&mut s);
    assert_eq!(log(), vec!["c1 d=1", "c2"]);
    assert_eq!((s.r32(SNDGS + sndgs::CLOCK), s.r8(SNDGS + sndgs::SERVERDEPTH)), (42, 0));
    // idle voices: only the envelope tick count moves
    assert_eq!(s.r32(vp(&s, 0) + voice::ENVTICKS), 999);
}

#[test]
fn modulation_tables_cycle() {
    let mut s = voices();
    let p = vp(&s, 1);
    let tab = s.alloc_bytes(vec![64; 4], "tab");
    s.w64(p + voice::F80, tab);
    s.w8(p + voice::F5A, 2);
    s.w64(p + voice::F78, tab);
    s.w8(p + voice::F59, 3);
    s.w16(p + voice::BASEPITCH, 0x1000);
    s.w16(p + voice::LINPITCH, 0x1234);
    s.wi8(p + voice::PATCHVOL, 0x7f);
    let mut seen = vec![];
    for _ in 0..3 {
        sndsysi_100hzserver(&mut s);
        seen.push((s.r8(p + voice::F5C), s.r8(p + voice::F5B)));
    }
    assert_eq!(seen, vec![(1, 1), (0, 2), (1, 0)]);
    assert_ne!(s.r16(p + voice::LINPITCH), 0x1234, "pitch recomputed");
    assert_eq!(log().len(), 3, "one pitch set per tick");
}

#[test]
fn volume_ramp_clamps_and_negative_stops() {
    let mut s = voices();
    let p = vp(&s, 1);
    s.wi32(p + voice::VOL1, 100);
    s.wi32(p + voice::RAMPSTEP, -30);
    s.wi32(p + voice::RAMPTARGET, 50);
    sndsysi_100hzserver(&mut s);
    assert_eq!((s.ri32(p + voice::VOL1), s.ri32(p + voice::RAMPSTEP)), (70, -30));
    sndsysi_100hzserver(&mut s);
    assert_eq!((s.ri32(p + voice::VOL1), s.ri32(p + voice::RAMPSTEP)), (50, 0));
    s.wi32(p + voice::RAMPSTEP, 10);
    s.wi32(p + voice::RAMPTARGET, 55);
    sndsysi_100hzserver(&mut s);
    assert_eq!(s.ri32(p + voice::VOL1), 55);
    assert_eq!(stops(&s, 1), 0);
    s.wi32(p + voice::RAMPSTEP, -100);
    s.wi32(p + voice::RAMPTARGET, -60);
    sndsysi_100hzserver(&mut s);
    assert_eq!(stops(&s, 1), 1, "a negative volume stops the voice");
    assert_eq!(s.r32(p + voice::ENVTICKS), 997, "the envelope is skipped on the stop tick");
}

#[test]
fn envelope_segments() {
    let mut s = voices();
    let p = vp(&s, 0);
    let segs = s.alloc(3 * 8, "segs");
    s.w32(segs + 8, 4);
    s.wi32(segs + 12, 10);
    s.w32(segs + 16, 0xffff_ffff);
    s.wi32(segs + 20, 0);
    s.w64(p + voice::ENVSEGS, segs);
    s.wi8(p + voice::ENVNSEG, 3);
    s.w32(p + voice::ENVTICKS, 1);
    s.wi32(p + voice::VOL2, 2 << 16);
    sndsysi_100hzserver(&mut s);
    assert_eq!(s.ri8(p + voice::ENVSEG), 1);
    assert_eq!((s.r32(p + voice::ENVTICKS), s.ri32(p + voice::ENVSTEP)), (4, (8 << 16) / 4));
    for _ in 0..4 {
        sndsysi_100hzserver(&mut s);
    }
    assert_eq!(s.ri32(p + voice::VOL2), 10 << 16);
    assert_eq!(s.r32(p + voice::ENVTICKS), 0x7fff_ffff, "ticks clamped");
    assert_eq!(s.ri32(p + voice::ENVSTEP), (-(10 << 16)) / 0x7fff_ffff);
    s.w32(p + voice::ENVTICKS, 1);
    sndsysi_100hzserver(&mut s);
    assert_eq!((stops(&s, 0), stops(&s, 2)), (1, 1), "past the last segment: the key group stops");
}

#[test]
fn skips_released_and_slave_voices() {
    let mut s = voices();
    let (p0, p1) = (vp(&s, 0), vp(&s, 1));
    s.w8(p0 + voice::STATE, 2);
    s.wi32(p1, -5);
    sndsysi_100hzserver(&mut s);
    assert_eq!(
        (s.r32(vp(&s, 0) + voice::ENVTICKS), s.r32(vp(&s, 1) + voice::ENVTICKS), s.r32(vp(&s, 2) + voice::ENVTICKS)),
        (1000, 1000, 999)
    );
}
