use super::*;

#[test]
fn image_keeps_value_first_for_the_core_reads() {
    let s = PropertySet::new();
    set_value(&s, 1, &AnyValue::Uint32(0xDEAD_BEEF));
    set_value(&s, 2, &AnyValue::Float32(1.5));
    set_value(&s, 3, &AnyValue::Sint32(-7));
    assert_eq!(s.value_u32(1), Some(0xDEAD_BEEF));
    assert_eq!(s.value_f32(2), Some(1.5));
    assert_eq!(s.value_i32(3), Some(-7));
    assert_eq!(s.value_raw(1).unwrap().len(), 16);
    assert_eq!(&s.value_raw(1).unwrap()[8..], &VTBL_UINT32.to_le_bytes());
}

#[test]
fn copy_from_checks_the_type_id() {
    let s = PropertySet::new();
    set_value(&s, 7, &AnyValue::Float32(2.0));
    assert_eq!(value_u32(&s, 7), None);
    assert_eq!(value(&s, 7, TYPE_ID_FLOAT32), Some(AnyValue::Float32(2.0)));
    // the core setter writes a tagged AnyUint32 image
    s.set_u32(8, 5);
    assert_eq!(value_u32(&s, 8), Some(5));
    assert_eq!(stored(&s, 8), Some(AnyValue::Uint32(5)));
    assert_eq!(s.value_raw(8).unwrap(), AnyValue::Uint32(5).image());
    // raw bytes without a tag read as an AnyUint32
    s.set_raw(11, &7u32.to_le_bytes());
    assert_eq!(value_u32(&s, 11), Some(7));
}

#[test]
fn strings_round_trip() {
    let s = PropertySet::new();
    set_value(&s, 9, &AnyValue::string("Track"));
    assert_eq!(value_string(&s, 9), Some(b"Track".to_vec()));
    assert_eq!(value_u32(&s, 9), None);
    set_value(&s, 10, &AnyValue::string(""));
    assert_eq!(value_string(&s, 10), Some(vec![]));
}

#[test]
fn compare_to_is_bytewise_signed() {
    // 1 = 01 00.., 256 = 00 01..: first byte decides.
    assert_eq!(AnyValue::Uint32(1).compare_to(&AnyValue::Uint32(256)), 1);
    // 0x80 is negative as a signed char.
    assert_eq!(AnyValue::Uint32(0x80).compare_to(&AnyValue::Uint32(0x7F)), -1);
    assert_eq!(AnyValue::Uint32(3).compare_to(&AnyValue::Uint32(3)), 0);
    assert_eq!(AnyValue::string("ab").compare_to(&AnyValue::string("abc")), -1);
    assert_eq!(AnyValue::string("b").compare_to(&AnyValue::string("a")), 1);
    // strncmp stops at the NUL, then the lengths decide (game: -2)
    assert_eq!(compare_to(b"tr\0ue", b"tr\0xyz!"), -2);
    assert_eq!(compare_to(b"T", b"t"), -32);
    assert_eq!(compare_to(b"\xff", b"\x7f"), 128);
}
