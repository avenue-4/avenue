use super::*;

#[test]
fn test_write_then_read() {
    let mut w = SerialRecord::new_writer();
    w.set_u8(42);
    w.set_u16(1000);
    w.set_u32(0xDEADBEEF);
    w.set_i32(-12345);
    w.set_f32(3.14);
    w.set_bool(true);
    w.set_string("hello");

    let data = w.into_data();
    let mut r = SerialRecord::from_data(data);
    assert_eq!(r.get_u8().unwrap(), 42);
    assert_eq!(r.get_u16().unwrap(), 1000);
    assert_eq!(r.get_u32().unwrap(), 0xDEADBEEF);
    assert_eq!(r.get_i32().unwrap(), -12345);
    assert_eq!(r.get_f32().unwrap().to_bits(), 3.14f32.to_bits());
    assert!(r.get_bool().unwrap());
    assert_eq!(r.get_string().unwrap(), "hello");
    assert_eq!(r.remaining(), 0);
}

#[test]
fn test_read_past_end() {
    let r_data = vec![1u8, 2];
    let mut r = SerialRecord::from_data(r_data);
    assert!(r.get_u8().is_ok());
    assert!(r.get_u16().is_err());
}

#[test]
fn test_seek() {
    let data = vec![10, 20, 30, 40, 50];
    let mut r = SerialRecord::from_data(data);
    r.get_u8().unwrap();
    assert_eq!(r.position(), 1);
    r.seek(3).unwrap();
    assert_eq!(r.position(), 3);
    assert_eq!(r.get_u8().unwrap(), 40);
}

#[test]
fn test_bytes() {
    let mut w = SerialRecord::new_writer();
    w.set_bytes(&[1, 2, 3, 4, 5]);
    let data = w.into_data();
    let mut r = SerialRecord::from_data(data);
    let bytes = r.get_bytes(5).unwrap();
    assert_eq!(bytes, vec![1, 2, 3, 4, 5]);
}

#[test]
fn test_u64_f64() {
    let mut w = SerialRecord::new_writer();
    w.set_u64(0x0102030405060708);
    w.set_f64(2.718281828);
    let data = w.into_data();
    let mut r = SerialRecord::from_data(data);
    assert_eq!(r.get_u64().unwrap(), 0x0102030405060708);
    assert!((r.get_f64().unwrap() - 2.718281828).abs() < 1e-9);
}

#[test]
fn test_empty_string() {
    let mut w = SerialRecord::new_writer();
    w.set_string("");
    let data = w.into_data();
    let mut r = SerialRecord::from_data(data);
    assert_eq!(r.get_string().unwrap(), "");
}

#[test]
fn test_get_string_latin1_and_utf16() {
    let mut r = SerialRecord::new_writer();
    r.set_u32(4);
    r.set_bytes(&[b'S', 0xE3, b'o', b'!']);
    r.set_u32(0x1000_0002);
    r.set_bytes(&[b'h', 0, b'i', 0]);
    r.set_u32(2);
    r.set_bytes(&[b'A', 0]);
    let mut rd = SerialRecord::from_data(r.data.clone());
    assert_eq!(rd.get_string().unwrap(), "S\u{e3}o!");
    assert_eq!(rd.get_string_raw().unwrap(), FieldString::Utf16(vec![u16::from(b'h'), u16::from(b'i')]));
    assert_eq!(rd.get_string_raw().unwrap(), FieldString::Utf16(vec![u16::from(b'A')]));
}

#[test]
fn test_get_string_rejects_over_200000() {
    let mut r = SerialRecord::new_writer();
    r.set_u32(200_001);
    let mut rd = SerialRecord::from_data(r.data.clone());
    assert!(rd.get_string().is_err());
}

/// Behaviour: an f32 written to a record reads back with identical bits, including values
/// that have no short decimal form. Why: saves must be byte-identical, so any rounding
/// (for example to 3 decimals) would silently corrupt stored floats.
#[test]
fn f32_round_trip_is_bit_exact() {
    for v in [-2.7f32, 1.234_567_8, f32::MIN_POSITIVE, -0.0, f32::MAX] {
        let mut w = SerialRecord::new_writer();
        w.set_f32(v);
        let mut r = SerialRecord::from_data(w.into_data());
        assert_eq!(r.get_f32().unwrap().to_bits(), v.to_bits());
    }
}
