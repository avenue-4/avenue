use super::*;

#[test]
fn layout_and_round_trip() {
    let s = PropertySet::new();
    any::set_value(&s, 2, &AnyValue::Uint32(0x1122_3344));
    any::set_value(&s, 1, &AnyValue::Boolean(true));
    any::set_value(&s, 3, &AnyValue::Float32(-1.0));
    any::set_value(&s, 4, &AnyValue::string("ab"));
    let (ok, out) = write(&s);
    assert!(ok);
    let mut e = Vec::new();
    e.extend_from_slice(&MAGIC.to_le_bytes());
    e.extend_from_slice(&1u16.to_le_bytes());
    e.extend_from_slice(&4u32.to_le_bytes());
    e.extend_from_slice(&any::TYPE_ID_BOOLEAN.to_le_bytes());
    e.extend_from_slice(&1u32.to_le_bytes());
    e.push(1);
    e.extend_from_slice(&any::TYPE_ID_UINT32.to_le_bytes());
    e.extend_from_slice(&2u32.to_le_bytes());
    e.extend_from_slice(&0x1122_3344u32.to_le_bytes());
    e.extend_from_slice(&any::TYPE_ID_FLOAT32.to_le_bytes());
    e.extend_from_slice(&3u32.to_le_bytes());
    e.extend_from_slice(&(-1.0f32).to_bits().to_le_bytes());
    e.extend_from_slice(&any::TYPE_ID_STRING.to_le_bytes());
    e.extend_from_slice(&4u32.to_le_bytes());
    e.extend_from_slice(&2u32.to_le_bytes());
    e.extend_from_slice(b"ab");
    assert_eq!(out, e);
    let t = PropertySet::new();
    assert!(read(&mut RecordReader::new(&out), &t));
    assert_eq!(s.entries(), t.entries());
}

#[test]
fn quirks() {
    assert_eq!(write(&PropertySet::new()), (false, vec![]));
    let s = PropertySet::new();
    any::set_value(&s, 9, &AnyValue::Sint32(3));
    let (ok, out) = write(&s);
    assert!(!ok);
    assert_eq!(out.len(), 4 + 2 + 4 + 8);
    // An unknown TypeID is skipped without reading its value: the u32
    // 5 that follows is taken as the next TypeID.
    let mut d = Vec::new();
    d.extend_from_slice(&MAGIC.to_le_bytes());
    d.extend_from_slice(&0u16.to_le_bytes());
    d.extend_from_slice(&2u32.to_le_bytes());
    d.extend_from_slice(&any::TYPE_ID_SINT32.to_le_bytes());
    d.extend_from_slice(&7u32.to_le_bytes());
    d.extend_from_slice(&any::TYPE_ID_UINT32.to_le_bytes()); // "value" of the Sint32 = next TypeID
    d.extend_from_slice(&8u32.to_le_bytes());
    d.extend_from_slice(&99u32.to_le_bytes());
    let t = PropertySet::new();
    assert!(read(&mut RecordReader::new(&d), &t));
    assert_eq!(t.num_values(), 1);
    assert_eq!(any::value_u32(&t, 8), Some(99));
    let mut bad_version = d.clone();
    bad_version[4] = 2;
    assert!(!read(&mut RecordReader::new(&bad_version), &PropertySet::new()));
}
