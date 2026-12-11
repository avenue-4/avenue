use super::*;

#[test]
fn write_layout() {
    let s = PropertySet::new();
    any::set_value(&s, 0x10, &AnyValue::Uint32(0xFFFF_FFFF));
    any::set_value(&s, 0x20, &AnyValue::Float32(1.5));
    any::set_value(&s, 0x30, &AnyValue::Boolean(true));
    any::set_value(&s, 0x40, &AnyValue::string("a<b"));
    any::set_value(&s, 0x50, &AnyValue::Sint32(-5));
    let (ok, out) = write(&s);
    assert!(ok);
    let expect = concat!(
        "<?xml version=\"1.0\"?>\n<cGZPropertySetUint32>\n",
        "   <AnyUint32 key=\"0x00000010\" type=\"0xeb61e4f7\">-1</AnyUint32>\n",
        "   <AnyFloat32 key=\"0x00000020\" type=\"0xabc78708\">1.500000</AnyFloat32>\n",
        "   <AnyBoolean key=\"0x00000030\" type=\"0xcba908e1\">true</AnyBoolean>\n",
        "   <AnyString key=\"0x00000040\" type=\"0x0b8bea18\">a<b</AnyString>\n",
        "   <AnySint32 key=\"0x00000050\" type=\"0x0c264712\">-5</AnySint32>\n",
        "</cGZPropertySetUint32>\n"
    );
    assert_eq!(String::from_utf8(out).unwrap(), expect);
    assert_eq!(write(&PropertySet::new()), (false, vec![]));
}

#[test]
fn read_fails_without_parser() {
    com::unregister::<dyn ExpatParser>(CLSID_EXPAT_PARSER);
    let s = PropertySet::new();
    any::set_value(&s, 1, &AnyValue::Uint32(1));
    let (_, out) = write(&s);
    assert!(!read(&out, &PropertySet::new()));
}

#[test]
fn round_trip_with_mini_expat() {
    register_mini_expat();
    let s = PropertySet::new();
    any::set_value(&s, 0xFF00_0001, &AnyValue::Uint32(0x8000_0000));
    any::set_value(&s, 0xFF00_0002, &AnyValue::Sint32(-12));
    any::set_value(&s, 0xFF00_0003, &AnyValue::Float32(0.25));
    any::set_value(&s, 0xFF00_0004, &AnyValue::Boolean(false));
    any::set_value(&s, 0xFF00_0005, &AnyValue::string("Track"));
    let (_, out) = write(&s);
    let t = PropertySet::new();
    assert!(read(&out, &t));
    assert_eq!(s.entries(), t.entries());
    com::unregister::<dyn ExpatParser>(CLSID_EXPAT_PARSER);
}

#[test]
fn handlers() {
    let x = XmlSerializer::new();
    assert!(!x.handle_start_element(b"Other", &[]));
    assert!(x.handle_start_element(PROPERTY_SET_TYPE_STRING.as_bytes(), &[]));
    let att = |a: &str, b: &str| (a.as_bytes().to_vec(), b.as_bytes().to_vec());
    assert!(x.handle_start_element(b"Whatever", &[att("key", "10"), att("type", "0xcba908e1")]));
    x.handle_char_data(b"  \n");
    x.handle_char_data(b"tru");
    x.handle_char_data(b"true");
    assert!(x.handle_end_element(b"Whatever"));
    assert_eq!(any::stored(x.target(), 0x10), Some(AnyValue::Boolean(true)));
    // unknown type
    x.handle_start_element(b"E", &[att("type", "0x1234")]);
    assert!(!x.handle_end_element(b"E"));
    assert!(!x.handle_start_cdata_section());
}
