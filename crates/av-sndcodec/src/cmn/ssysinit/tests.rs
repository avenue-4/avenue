use super::*;
use crate::dispatch::CLIENT_100HZ;

#[test]
fn inited_before_and_after() {
    let mut s = Snd::new();
    assert_eq!(sndsys_inited(&s), 0);
    s.w8(SNDGS + sndgs::INITED, 1);
    assert_eq!(sndsys_inited(&s), 1);
    s.w8(SNDGS + sndgs::INITED, 0xff);
    assert_eq!(sndsys_inited(&s), -1, "movsbl");
}

#[test]
fn restore_before_init() {
    let mut s = Snd::new();
    assert_eq!(sndsys_restore(&mut s), -14);
}

#[test]
fn init_when_inited_only_writes_the_author() {
    let mut s = Snd::new();
    assert_eq!(s.r8(SNDLIBAUTHOR), b'S');
    s.w8(SNDLIBAUTHOR, 0);
    s.w8(SNDGS + sndgs::INITED, 1);
    let h = s.alloc(0x100, "heap");
    s.memset(h, 0xcc, 0x100);
    assert_eq!(sndsysi_init(&mut s, h, 0x100, 469760), 0);
    assert_eq!(s.r8(SNDLIBAUTHOR), 0x53);
    assert_eq!(s.r8(h), 0xcc, "heap untouched");
}

#[test]
fn getopts_caches_the_caps() {
    let mut s = Snd::new();
    s.drv_offline = true;
    s.w8(GETOPTS_GOTCAPS, 1);
    s.wi32(GETOPTS_RET, -7);
    s.w8(SNDGS + 0x77, 0x42);
    let o = s.alloc(0x100, "opts");
    assert_eq!(sndsys_getopts(&mut s, o), -7);
    assert_eq!(s.r8(o + 0x77), 0x42);
    assert_eq!(s.r16(SNDGS + sndgs::NBANKS), 0, "defaults only on the first call");
}

#[test]
fn setopts_copies_0x20_to_0x100_and_saves() {
    let mut s = Snd::new();
    s.drv_offline = true;
    let o = s.alloc(0x100, "opts");
    for i in 0..0x100u64 {
        s.w8(o + i, i.trunc::<u8>());
    }
    // keep outputset harmless: no voices requested beyond what it clamps
    assert_eq!(sndsys_setopts(&mut s, o), 0);
    assert_eq!(s.r8(SNDGS + 0x1f), 0, "+0x00..+0x20 not taken");
    assert_eq!(s.r8(SNDGS + 0xff), 0xff, "the tail");
    let a = s.bytes(SNDGS + 0x20, 0xb0).to_vec();
    assert_eq!(s.bytes(SNDGS + 0x100, 0xb0), &a[..]);
}

fn hook(s: &mut Snd) {
    let n = s.r8(SNDGS + 0x2ff);
    s.w8(SNDGS + 0x2ff, n + 1);
}

#[test]
fn restore_calls_the_hooks() {
    // no voices, no banks, the platform never started: only the hooks and the bookkeeping
    let mut s = Snd::new();
    crate::test_util::heap(&mut s);
    s.drv_offline = true;
    s.w8(SNDGS + sndgs::INITED, 1);
    RESTORE_HOOK.register(0x7300_1101, hook);
    CLIENT_100HZ.register(0x7300_1101, hook);
    for off in sndgs::RESTOREHOOKS {
        s.w64(SNDGS + off, 0x7300_1101);
    }
    s.w64(SNDGS + 0x268, 0);
    sndi_mutexalloc(&mut s);
    let hw = sndmemi_restore(&s);
    let r = sndsys_restore(&mut s);
    assert_eq!(r, hw, "the heap high-water result");
    assert_eq!(s.r8(SNDGS + 0x2ff), 5, "five of six hooks set");
    assert_eq!((sndsys_inited(&s), s.r8(SNDGS + sndgs::CRITDEPTH)), (0, 0));
}
