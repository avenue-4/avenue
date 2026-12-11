use super::*;

#[test]
fn alloc_finds_the_first_free_slot() {
    let mut m = Mem::new();
    crate::globals::map_globals(&mut m);
    assert_eq!(sndbanki_alloc(&m), -9); // no table
    let t = m.alloc(3 * 16, "banks");
    m.w64(SNDGS + sndgs::BANKS, t);
    m.w16(SNDGS + sndgs::NBANKS, 3);
    m.w64(t, 0x1234);
    assert_eq!(sndbanki_alloc(&m), 1);
    m.w64(t + 16, 1);
    m.w64(t + 32, 1);
    assert_eq!(sndbanki_alloc(&m), -9);
    m.w64(t + 32, 0);
    assert_eq!(sndbanki_alloc(&m), 2);
}

#[test]
fn getppatch_relative_offsets() {
    let mut m = Mem::new();
    let b = m.alloc(0x40, "bank");
    m.w16(b + 6, 3);
    m.wi32(b + 0x14, 0x20);
    m.wi32(b + 0x18, 0);
    m.wi32(b + 0x1c, -4);
    assert_eq!(sndbanki_getppatch(&m, b, 0), b + 0x34);
    assert_eq!(sndbanki_getppatch(&m, b, 1), 0);
    assert_eq!(sndbanki_getppatch(&m, b, 2), b + 0x18);
    assert_eq!(sndbanki_getppatch(&m, b, 3), 0);
    m.wi32(b + 0x10, 8);
    assert_eq!(sndbanki_getppatch(&m, b, -1), b + 0x18); // negative index reads before the table
}
