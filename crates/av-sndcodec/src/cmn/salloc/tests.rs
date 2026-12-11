use super::*;

fn setup(n: u64) -> Snd {
    let mut s = Snd::new();
    let vt = s.alloc((n * voice::SIZE).wrap::<usize>(), "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    s.wi16(SNDGS + sndgs::NVOICES, n.trunc::<i16>());
    s
}
fn vp(s: &Snd, i: i64) -> u64 {
    voice_ptr(s, i)
}

#[test]
fn isreserved_scans_n() {
    let mut s = Snd::new();
    s.wi16(SNDVOICERESERVED, 3);
    s.wi16(SNDVOICERESERVED + 2, 7);
    assert_eq!(sndvoicei_isreserved(&s, 7, 2), 1);
    assert_eq!(sndvoicei_isreserved(&s, 7, 1), 0);
    assert_eq!(sndvoicei_isreserved(&s, 3, 0), 0);
}

#[test]
fn alloc_free_voices_oldest_first() {
    let mut s = setup(6);
    for (i, age) in [(0, 50u32), (1, 10), (2, 30), (3, 20), (4, 5), (5, 1)] {
        {
            let a = vp(&s, i);
            s.w32(a + voice::AGE, age);
        }
    }
    {
        let a = vp(&s, 4);
        s.w8(a + voice::STATE, 1);
    }
    s.w32(SNDGS + sndgs::CLOCK, 77);
    let h = s.alloc(4, "h");
    // range 0..5: free voices 0..3 (4 busy); the 3 oldest: 1 (10), 3 (20), 2 (30)
    let m = sndvoicei_alloc(&mut s, 3, 40, h, 0, 5);
    assert_eq!(m, 1);
    assert_eq!(s.ri32(h), 0x100 | 1);
    assert_eq!(s.ri32(LASTHANDLE), 0x100);
    let mp = vp(&s, 1);
    assert_eq!((s.ri32(mp), s.ri16(mp + voice::INDEX), s.ri16(mp + voice::MASTER)), (0x101, 1, -1));
    assert_eq!((s.ri16(mp + voice::CHANS), s.ri16(mp + voice::CHANS + 2)), (2, 3));
    for v in [2, 3] {
        assert_eq!((s.ri32(vp(&s, v)), s.ri16(vp(&s, v) + voice::MASTER)), (-1, 1));
    }
    for v in [1, 2, 3] {
        assert_eq!(
            (s.r8(vp(&s, v) + voice::STATE), s.r32(vp(&s, v) + voice::AGE), s.r8(vp(&s, v) + voice::PRIORITY)),
            (1, 77, 40)
        );
    }
    assert_eq!(sndvoicei_get(&s, 0x101), 1);
    assert_eq!(sndvoicei_get(&s, 0x201), -8);
    assert_eq!(sndvoicei_get(&s, 0x102), -8, "slave voice carries -1");
    assert_eq!(sndvoicei_get(&s, -1), -8);
    assert_eq!(sndvoicei_get(&s, 0x106), -8, "index past the voice count");
    // not enough voices
    assert_eq!(sndvoicei_alloc(&mut s, 3, 0, h, 0, 1), -9);
    assert_eq!(s.ri32(LASTHANDLE), 0x200);
}

#[test]
fn steal_calls_sndstop() {
    let mut s = setup(2);
    {
        let a = vp(&s, 0);
        s.w8(a + voice::STATE, 1);
    }
    {
        let a = vp(&s, 1);
        s.w8(a + voice::STATE, 1);
    }
    {
        let a = vp(&s, 0);
        s.w8(a + voice::PRIORITY, 120);
    } // above 100: never stolen
    {
        let a = vp(&s, 1);
        s.w8(a + voice::PRIORITY, 10);
    }
    let h = s.alloc(4, "h");
    // Priority 10 with the sound globals' flag at zero: the bar is 9, nothing below
    assert_eq!(sndvoicei_alloc(&mut s, 1, 10, h, 0, 2), -9);
    s.w8(SNDGS + sndgs::F3C, 1);
    // bar 10 == priority 10: stolen (busy) -> _SNDstop (before init it returns -10 and stops
    // nothing, so the voice is taken over as it is)
    let r = sndvoicei_alloc(&mut s, 1, 10, h, 0, 2);
    assert_eq!(r, 1);
}

#[test]
fn lasthandle_wraps_to_zero() {
    let mut s = setup(1);
    s.wi32(LASTHANDLE, i32::MAX - 0x80);
    let h = s.alloc(4, "h");
    assert_eq!(sndvoicei_alloc(&mut s, 1, 0, h, 0, 1), 0);
    assert_eq!(s.ri32(h), 0);
}

#[test]
fn free_shared_keys() {
    let mut s = setup(4);
    s.w32(SNDGS + sndgs::CLOCK, 9);
    let set = |s: &mut Snd, i: i64, key: u8, st: u8, flag: u8, h: i32| {
        let p = vp(s, i);
        s.w8(p + voice::KEY, key);
        s.w8(p + voice::STATE, st);
        s.w8(p + voice::F23, flag);
        s.wi32(p + voice::HANDLE, h);
    };
    // unkeyed
    set(&mut s, 0, 0, 1, 0, 0x100);
    sndvoicei_free(&mut s, 0);
    assert_eq!((s.r8(vp(&s, 0) + voice::STATE), s.r32(vp(&s, 0) + voice::AGE)), (0, 9));
    // one holder of key 3: freed
    set(&mut s, 1, 3, 1, 1, 0x101);
    sndvoicei_free(&mut s, 1);
    assert_eq!((s.r8(vp(&s, 1) + voice::STATE), s.r8(vp(&s, 1) + voice::KEY)), (0, 0));
    // two holders, v flagged and playing: only marked released
    set(&mut s, 1, 3, 1, 1, 0x101);
    set(&mut s, 2, 3, 1, 0, 0x102);
    sndvoicei_free(&mut s, 1);
    assert_eq!((s.r8(vp(&s, 1) + voice::STATE), s.r8(vp(&s, 1) + voice::KEY)), (2, 3));
    // now voice 2 freed while flagged voice 1 is released with two holders: both freed
    sndvoicei_free(&mut s, 2);
    assert_eq!((s.r8(vp(&s, 1) + voice::STATE), s.r8(vp(&s, 1) + voice::KEY), s.r8(vp(&s, 1) + voice::F23)), (0, 0, 0));
    assert_eq!((s.r8(vp(&s, 2) + voice::STATE), s.r8(vp(&s, 2) + voice::KEY)), (0, 0));
}

#[test]
fn free_without_flag_reads_before_table() {
    // two holders, none flagged: the original reads voice -1 (before the table) -> here a
    // fault unless mapped; map a guard voice before the table.
    let mut s = Snd::new();
    let vt = s.alloc(3 * voice::SIZE.wrap::<usize>(), "voices") + voice::SIZE;
    s.w64(SNDGS + sndgs::VOICES, vt);
    s.wi16(SNDGS + sndgs::NVOICES, 2);
    for i in 0..2 {
        let p = vp(&s, i);
        s.w8(p + voice::KEY, 4);
        s.w8(p + voice::STATE, 1);
        s.wi32(p + voice::HANDLE, 0x100 + i.trunc::<i32>());
    }
    sndvoicei_free(&mut s, 0);
    assert_eq!(s.r8(vp(&s, 0) + voice::STATE), 0);
    assert_eq!(s.r8(vp(&s, 1) + voice::STATE), 1);
}
