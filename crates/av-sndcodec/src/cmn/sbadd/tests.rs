use super::*;
use std::cell::RefCell;

thread_local! { static LOG: RefCell<Vec<(i32, u64, u32, u8)>> = const { RefCell::new(Vec::new()) }; }
fn cb_a(s: &mut Snd, b: SndPtr) {
    LOG.with(|l| l.borrow_mut().push((s.ri32(b), s.r64(b + 8), s.r32(b + 0x10), 0)));
}
fn cb_b(s: &mut Snd, b: SndPtr) {
    LOG.with(|l| l.borrow_mut().push((s.ri32(b), s.r64(b + 8), s.r32(b + 0x10), 1)));
}

#[test]
fn userdata_pops_every_entry_to_every_callback() {
    let mut s = Snd::new();
    BANK_USERDATA.register(0x7400_0001, cb_a);
    BANK_USERDATA.register(0x7400_0002, cb_b);
    let h = s.alloc(ipatch::SIZE.wrap::<usize>(), "hdr");
    s.wi8(h + 0x17, 2);
    s.w64(h + 0x48, 0xaa);
    s.w64(h + 0x50, 0xbb);
    s.w32(h + 0x68, 4);
    s.w32(h + 0x6c, 5);
    // No callbacks: the entries are popped anyway.
    sndbanki_userdatacallback(&mut s, h, 1);
    assert_eq!(s.ri8(h + 0x17), 0);
    assert!(LOG.with(|l| l.borrow().is_empty()));
    s.wi8(h + 0x17, 2);
    s.wi8(SNDGS + sndgs::NUSERDATACB, 2);
    s.w64(SNDGS + sndgs::USERDATACB, 0x7400_0001);
    s.w64(SNDGS + sndgs::USERDATACB + 8, 0x7400_0002);
    sndbanki_userdatacallback(&mut s, h, 2);
    assert_eq!(s.ri8(h + 0x17), 0);
    let log = LOG.with(|l| std::mem::take(&mut *l.borrow_mut()));
    assert_eq!(log, vec![(2, 0xbb, 5, 0), (2, 0xbb, 5, 1), (2, 0xaa, 4, 0), (2, 0xaa, 4, 1)]);
    // Nothing pending: nothing called.
    sndbanki_userdatacallback(&mut s, h, 0);
    assert!(LOG.with(|l| l.borrow().is_empty()));
}

#[test]
fn constructor_zeroes_only_the_user_data() {
    let mut m = Mem::new();
    let h = m.alloc_bytes(vec![0xcc; ipatch::SIZE.wrap::<usize>()], "hdr");
    sndipatchheader_c1(&mut m, h);
    assert!(m.bytes(h + 0x48, 48).iter().all(|&b| b == 0));
    assert_eq!((m.r8(h + 0x47), m.r8(h + 0x78)), (0xcc, 0xcc));
}

#[test]
fn swap_bankver5_is_a_no_op() {
    let mut m = Mem::new();
    let bytes: Vec<u8> = (0..0x20u8).map(|i| i.wrapping_mul(37)).collect();
    let b = m.alloc_bytes(bytes.clone(), "bank");
    m.w16(b + 6, 2);
    let want = m.bytes(b, 0x20).to_vec();
    swap_bankver5(&mut m, b);
    assert_eq!(m.bytes(b, 0x20), &want[..]);
    m.w16(b + 6, 0);
    swap_bankver5(&mut m, b);
}
