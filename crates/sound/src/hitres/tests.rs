use super::*;

fn key(t: u32, i: u32) -> ResourceKey {
    ResourceKey { type_id: t, group_id: 0, instance_id: i }
}

#[test]
fn dispatch_by_type() {
    install();
    let c = property_set::codec().unwrap();
    let s = PropertySet::new();
    assert!((c.read_track)(&s, &key(TYPE_TRACK_LEGACY, 5), b"TKDT,2,,,0x10,"));
    assert_eq!(s.value_u32(PROP_TRACK_INSTANCE), Some(5));
    assert_eq!(s.value_u32(0xFF5F_15E1), Some(0x10));
    let out = (c.write_track)(&s, &key(TYPE_TRACK_LEGACY, 5)).unwrap();
    assert!(out.starts_with(b"TKDT,2,,,0x00000010,"));
    assert!((c.write_track)(&s, &key(0x1234, 5)).is_none());
    let bin = (c.write_plain)(&s, &key(TYPE_PROPERTY_SET_BINARY, 1)).unwrap();
    let t = PropertySet::new();
    assert!((c.read_plain)(&t, &key(TYPE_PROPERTY_SET_XML, 1), &bin));
    assert_eq!(s.entries(), t.entries());
    assert!(!(c.read_plain)(&t, &key(TYPE_TRACK, 1), &bin));
    assert!(crate::com::has_class(xml_reader::CLSID_PROPERTY_SET_UINT32_XML_READER));
}

#[test]
fn new_track_values() {
    let s = PropertySet::new();
    init_new_track_set(&s);
    assert_eq!(any::value_u32(&s, PROP_PARENT_SET), Some(0xAB90_3A1B));
    assert_eq!(any::value_string(&s, PROP_CLASS_NAME), Some(b"Track".to_vec()));
}
