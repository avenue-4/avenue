use super::*;

#[test]
fn regions_accessors_and_bounds() {
    let mut m = Mem::new();
    m.map(0x1000, 0x10, "a");
    m.w32(0x1004, 0x8000_0001);
    assert_eq!(m.r32(0x1004), 0x8000_0001);
    assert_eq!(m.ri32(0x1004), -0x7fff_ffff);
    assert_eq!(m.r8(0x1004), 1);
    assert_eq!(m.r16(0x1006), 0x8000);
    assert_eq!(m.ri16(0x1006), -0x8000);
    m.w64(0x1008, 0x0102_0304_0506_0708);
    assert_eq!(m.bytes(0x1008, 2), &[8, 7]);
    m.wf32(0x1000, -1.5);
    assert_eq!(m.rf32(0x1000), -1.5);
    assert!(m.is_mapped(0x1000, 0x10) && !m.is_mapped(0x1001, 0x10) && !m.is_mapped(0xfff, 1));
    assert!(std::panic::catch_unwind(|| m.r32(0x100e)).is_err(), "straddling the end must fault");
    assert!(std::panic::catch_unwind(|| m.r8(0x2000)).is_err(), "unmapped must fault");
}

#[test]
fn alloc_is_aligned_and_apart_free_unmaps() {
    let mut m = Mem::new();
    let a = m.alloc(100, "a");
    let b = m.alloc(0x1000, "b");
    let c = m.alloc(1, "c");
    assert_eq!(a, HEAP_BASE);
    assert_eq!(a % 16, 0);
    assert!(b >= a + 100 + 0x1000 && b.is_multiple_of(0x1000));
    assert!(c >= b + 0x2000);
    assert_eq!(m.r64(b + 8), 0);
    assert!(m.free(b) && !m.free(b));
    assert!(!m.is_mapped(b, 1));
    assert!(
        std::panic::catch_unwind(|| {
            let mut m = Mem::new();
            m.map(0x10, 0x10, "x");
            m.map(0x18, 4, "y");
        })
        .is_err()
    );
}

#[test]
fn memcpy_overlapping_memset_and_prot_none() {
    let mut m = Mem::new();
    let a = m.alloc_bytes((0u8..16).collect(), "a");
    m.memcpy(a + 2, a, 8);
    assert_eq!(m.bytes(a, 12), &[0, 1, 0, 1, 2, 3, 4, 5, 6, 7, 10, 11]);
    m.memset(a, 0xff, 3);
    assert_eq!(m.bytes(a, 4), &[0xff, 0xff, 0xff, 1]);
    m.memcpy(a, a, 0);
    m.protect_none(a, true);
    assert!(!m.is_mapped(a, 1));
    assert!(std::panic::catch_unwind(|| m.r8(a)).is_err());
    let (b, r) = m.region(a + 5).unwrap();
    assert_eq!((b, r.name.as_str()), (a, "a"));
}
