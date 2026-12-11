use super::*;

#[test]
fn roundtrip_primitives() {
    let mut w = PersistWriter::new();
    w.write_bool(true);
    w.write_u8(42);
    w.write_u16(1000);
    w.write_u32(0xDEADBEEF);
    w.write_i32(-123);
    w.write_f32(3.14);
    w.write_string("hello");
    w.write_u64(0x123456789ABCDEF0);

    let data = w.into_bytes();
    let mut r = PersistSerializer::new(&data);
    assert!(r.read_bool().unwrap());
    assert_eq!(r.read_u8().unwrap(), 42);
    assert_eq!(r.read_u16().unwrap(), 1000);
    assert_eq!(r.read_u32().unwrap(), 0xDEADBEEF);
    assert_eq!(r.read_i32().unwrap(), -123);
    assert_eq!(r.read_f32().unwrap().to_bits(), 3.14f32.to_bits());
    assert_eq!(r.read_string().unwrap(), "hello");
    assert_eq!(r.read_u64().unwrap(), 0x123456789ABCDEF0);
    assert!(r.is_empty());
}

#[test]
fn read_past_end() {
    let r_data = [1u8, 2];
    let mut r = PersistSerializer::new(&r_data);
    assert!(r.read_u8().is_ok());
    assert!(r.read_u8().is_ok());
    assert!(r.read_u8().is_err());
}
