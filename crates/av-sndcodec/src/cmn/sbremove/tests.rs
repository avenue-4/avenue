use super::*;
use crate::cmn::sbadd::snd_bankadd;
use crate::cmn::sbplay::snd_bank_play;
use crate::cmn::sbvalid::sndbanki_valid;
use crate::dispatch::BANK_USERDATA;
use crate::mem::SndPtr;
use std::cell::RefCell;

thread_local! { static EV: RefCell<Vec<(i32, u32)>> = const { RefCell::new(Vec::new()) }; }
fn cb(s: &mut Snd, b: SndPtr) {
    let e = (s.ri32(b), s.r32(b + 0x10));
    EV.with(|l| l.borrow_mut().push(e));
}

/// A bank of 3 patch slots: patch 0 has two timbres (user data of 2 and 1 bytes), slot 1 is
/// empty, patch 2 one timbre; a 2-slot bank table; no render modes (nothing resolves).
pub(crate) fn bank() -> (Snd, SndPtr) {
    let mut s = Snd::new();
    s.w8(SNDGS + sndgs::INITED, 1);
    let t = s.alloc(2 * 16, "banks");
    s.w64(SNDGS + sndgs::BANKS, t);
    s.w16(SNDGS + sndgs::NBANKS, 2);
    BANK_USERDATA.register(0x7400_0201, cb);
    s.wi8(SNDGS + sndgs::NUSERDATACB, 1);
    s.w64(SNDGS + sndgs::USERDATACB, 0x7400_0201);
    let mut b = vec![0u8; 0x20];
    b[0..4].copy_from_slice(b"BNKl");
    b[6] = 3;
    b[8] = 0x40;
    let p0 = b.len();
    b.extend([0, 0, 0, 0, 0x14, 2, 1, 2, 0xfe, 0x14, 1, 9, 0xff]);
    let p2 = b.len();
    b.extend([0, 0, 0, 0, 0xff]);
    b.resize(0x40, 0);
    b[0x14..0x18].copy_from_slice(&((p0 - 0x14).trunc::<i32>()).to_le_bytes());
    b[0x1c..0x20].copy_from_slice(&((p2 - 0x1c).trunc::<i32>()).to_le_bytes());
    let bank = s.alloc_bytes(b, "bank");
    (s, bank)
}

#[test]
fn add_then_remove_with_user_data_events() {
    let (mut s, bank) = bank();
    let h = s.alloc(4, "handle");
    assert_eq!(snd_bankadd(&mut s, h, bank), 8);
    assert_eq!(s.ri32(h), 0);
    let t = s.r64(SNDGS + sndgs::BANKS);
    assert_eq!((s.r64(t), s.r8(t + 8)), (bank, 0));
    assert_eq!(s.r64(SNDGS + sndgs::BANKREMOVE), ADDR_BANKREMOVE);
    // Entries are popped last first: event 0 for (2), then (1), patch 2 has none.
    assert_eq!(EV.with(|l| std::mem::take(&mut *l.borrow_mut())), vec![(0, 2), (0, 1)]);
    assert_eq!(sndbanki_valid(&s, 0), 0);
    // A second bank takes slot 1.
    assert_eq!(snd_bankadd(&mut s, h, bank), 8);
    assert_eq!(s.ri32(h), 1);
    EV.with(|l| l.borrow_mut().clear());
    assert_eq!(snd_bankremove(&mut s, 1), 0);
    assert_eq!(EV.with(|l| std::mem::take(&mut *l.borrow_mut())), vec![(2, 2), (2, 1)]);
    assert_eq!(sndbanki_valid(&s, 1), -8);
    assert_eq!(snd_bankremove(&mut s, 1), -8);
    assert_eq!(snd_bankremove(&mut s, -1), 0);
    assert_eq!(s.r64(t), 0);
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(snd_bankadd(&mut s, h, bank), -10);
    assert_eq!(snd_bankremove(&mut s, 0), -10);
}

#[test]
fn remove_stops_the_banks_voices() {
    let (mut s, bank) = bank();
    let h = s.alloc(4, "handle");
    snd_bankadd(&mut s, h, bank);
    // A busy bank (being added) is not removable.
    let t = s.r64(SNDGS + sndgs::BANKS);
    s.w8(t + 8, 1);
    assert_eq!(snd_bankremove(&mut s, 0), -8);
    s.w8(t + 8, 0);
    let mut v = crate::cmn::sstop::tests::voices();
    // Voice 1 (key 0, alone) belongs to bank 0: only it is stopped.
    std::mem::swap(&mut v.mem, &mut s.mem);
    let vt = s.r64(SNDGS + sndgs::VOICES);
    let _ = v;
    for i in 0..3u64 {
        s.wi16(vt + i * voice::SIZE + 0xe, i16::from(i != 1));
    }
    s.w8(SNDGS + sndgs::INITED, 1);
    let tb = s.alloc(2 * 16, "banks");
    s.w64(SNDGS + sndgs::BANKS, tb);
    s.w16(SNDGS + sndgs::NBANKS, 2);
    let bk = s.alloc(0x20, "empty bank");
    s.w64(tb, bk);
    assert_eq!(snd_bankremove(&mut s, 0), 0);
    let stops =
        |s: &Snd, i: u64| s.r32(s.r64(crate::globals::SNDDRV + crate::globals::snddrv::VOICES) + i * 0x1c0 + 0x30 + 4);
    assert_eq!((stops(&s, 0), stops(&s, 1), stops(&s, 2)), (0, 1, 0));
    assert_eq!(s.r64(tb), 0);
}

#[test]
fn bank_play_checks() {
    let (mut s, bank) = bank();
    let h = s.alloc(4, "handle");
    snd_bankadd(&mut s, h, bank);
    let o = s.alloc(0x18, "opts");
    crate::cmn::splysdef::snd_playsetdef(&mut s, o);
    assert_eq!(snd_bank_play(&mut s, 1, 0, o), -8); // free slot
    assert_eq!(snd_bank_play(&mut s, 0, -1, o), -8);
    assert_eq!(snd_bank_play(&mut s, 0, 3, o), -8);
    assert_eq!(snd_bank_play(&mut s, 0, 1, o), -8); // empty patch slot: null patch
    assert_eq!(snd_bank_play(&mut s, 0, 2, o), -9); // no render mode: nothing played
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(snd_bank_play(&mut s, 0, 2, o), -10);
}
