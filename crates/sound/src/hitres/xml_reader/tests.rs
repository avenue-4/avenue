use super::*;

fn att(a: &str, b: &str) -> (Vec<u8>, Vec<u8>) {
    (a.as_bytes().to_vec(), b.as_bytes().to_vec())
}

#[test]
fn stores_under_the_crc24_key() {
    let r = PropertySetUint32XmlReader::new();
    let set = Rc::new(PropertySet::new());
    r.set_target_for_tests(set.clone());
    r.handle_start_element(b"PropertyUint32Uint32", &[att("Name", "Volume"), att("Value", "0x10")]);
    assert!(r.handle_end_element(b"PropertyUint32Uint32"));
    assert_eq!(any::value_u32(&set, name_key(b"Volume")), Some(16));
    // value from the character data, appended across calls
    r.handle_start_element(b"PropertyUint32Float32", &[att("Name", "Pitch")]);
    r.handle_char_data(b"1.");
    r.handle_char_data(b"5");
    assert!(r.handle_end_element(b"PropertyUint32Float32"));
    assert_eq!(any::stored(&set, name_key(b"Pitch")), Some(AnyValue::Float32(1.5)));
    // a value not starting with a digit fails and keeps the attributes
    r.handle_start_element(b"PropertyUint32Uint32", &[att("Name", "X"), att("Value", "x1")]);
    assert!(!r.handle_end_element(b"PropertyUint32Uint32"));
    r.handle_start_element(b"PropertyUint32String", &[att("Value", "hello")]);
    assert!(r.handle_end_element(b"PropertyUint32String"));
    // "Name" = "X" was still in the map
    assert_eq!(any::value_string(&set, name_key(b"X")), Some(b"hello".to_vec()));
    assert!(!r.read_xml(&set, b""));
}

#[test]
fn variant_conversion() {
    assert_eq!(variant_string_to_f32(b"12"), 12.0);
    assert_eq!(variant_string_to_f32(b"0x1F"), 31.0);
    assert_eq!(variant_string_to_f32(b"2.5e2"), 250.0);
    assert_eq!(variant_string_to_f32(b"true"), 1.0);
    assert_eq!(variant_string_to_f32(b"5-3"), 5.0);
    assert_eq!(variant_string_to_f32(b"16777217"), 16777216.0);
}
