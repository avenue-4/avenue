//! Without an effect loaded, the city shows no network cell grid, cell outline or terraform brush ring. The effects manager reads the shipped effects resource through the record's input stream, which it gets via the interface lookup, and these records did not answer that query.
//! Records answer the interface lookup for 0xc51b11cb (output stream), 0x051b11bd (input stream), 0xc56b8f08, 0xe56b8f03 and 1.
use super::*;
use framework::object::RoleLookup;

fn key() -> PersistResourceKey {
    PersistResourceKey { type_id: 0xea51_18b0, group_id: 0xea51_18b1, instance_id: 1 }
}

/// Behaviour: a read record is an input stream whose numbers come out as stored (little endian, opened with no byte swapping) and that fails past the end, as the field read's size check enforces.
/// Why: the effects resource reader gets the stream by the interface lookup and reads the version (`GetUint16`, 3 or 4) and the counts (`GetUint32`).
#[test]
fn a_read_record_is_an_input_stream() {
    let bytes = vec![0x04, 0x00, 0x78, 0x56, 0x34, 0x12, 0x00, 0x00, 0x80, 0x3f, 0xff];
    let r = ReadRecord::new(key(), RecordKind::Ram, Rc::new(RefCell::new(bytes)), Weak::new());
    let s = r.role::<dyn av_iface::IStream>().expect("cGZPersistDBSerialRecord answers cIGZIStream");
    let (mut v, mut n, mut f, mut b) = (0u16, 0u32, 0f32, 0u8);
    assert!(s.get_uint16(&mut v) && s.get_uint32(&mut n) && s.get_float32(&mut f) && s.get_uint8(&mut b));
    assert_eq!((v, n, f, b), (4, 0x1234_5678, 1.0, 0xff));
    assert!(!s.get_uint8(&mut b), "past the end GetFieldVoid fails");
}

/// Behaviour: a write record is an output stream that stores the numbers as given (little endian) at its position.
/// Why: the effects resource writer writes the resource through the interface lookup for 0xc51b11cb (output stream).
#[test]
fn a_write_record_is_an_output_stream() {
    let w = ReadRecord::new_write(key(), Vec::new(), Weak::new());
    let o = w.role::<dyn av_iface::OStream>().expect("cGZPersistDBSerialRecord answers cIGZOStream");
    assert!(o.set_uint16(3) && o.set_uint32(0x0102_0304) && o.set_float32(-2.0));
    assert_eq!(*w.data.borrow(), vec![0x03, 0x00, 0x04, 0x03, 0x02, 0x01, 0x00, 0x00, 0x00, 0xc0]);
}
