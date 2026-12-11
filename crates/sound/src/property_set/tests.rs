use super::*;

#[test]
fn typed_reads_fail_on_another_type() {
    // The copy-from operation compares the TypeIDs.
    let s = PropertySet::new();
    s.set_f32(7, 1.5);
    assert_eq!(s.value_u32(7), None);
    assert_eq!(s.value_f32(7), Some(1.5));
    s.set_i32(8, -3);
    assert_eq!(s.value_u32(8), None);
    assert_eq!(s.value_i32(8), Some(-3));
    s.set_u32(9, 0xFFFF_FFFD);
    assert_eq!(s.value_i32(9), None);
    assert_eq!(s.value_u32(9), Some(0xFFFF_FFFD));
    // raw bytes without a tag read as AnyUint32
    s.set_raw(10, &5u32.to_le_bytes());
    assert_eq!(s.value_u32(10), Some(5));
}

#[test]
fn iterates_in_unsigned_order() {
    let s = PropertySet::new();
    s.set_u32(0xFF00_0000, 1);
    s.set_u32(5, 2);
    s.set_u32(0x8000_0000, 3);
    assert_eq!(s.keys(), vec![5, 0x8000_0000, 0xFF00_0000]);
    let (k0, _) = s.first_key_and_value().unwrap();
    let (k1, _) = s.next_key_and_value().unwrap();
    let (k2, _) = s.next_key_and_value().unwrap();
    assert_eq!((k0, k1, k2), (5, 0x8000_0000, 0xFF00_0000));
    assert!(s.next_key_and_value().is_none());
}
