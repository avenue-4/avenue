use super::*;

#[test]
fn field_reads_are_all_or_nothing() {
    let d = [1u8, 0, 0, 0, 9];
    let mut r = RecordReader::new(&d);
    assert_eq!(r.get_u32(), Some(1));
    assert_eq!(r.get_u32(), None);
    assert_eq!(r.position(), 4);
    assert!(!r.seek_absolute(5));
    assert!(r.seek_absolute(4));
    assert!(!RecordReader::new(&[]).seek_absolute(0));
}

#[test]
fn strings() {
    let mut w = RecordWriter::new();
    w.set_gz_str(b"abc");
    assert_eq!(w.data, [3, 0, 0, 0, b'a', b'b', b'c']);
    let mut r = RecordReader::new(&w.data);
    assert_eq!(r.get_gz_str(), Some(b"abc".to_vec()));
    let wide = [2u8, 0, 0, 0x10, b'h', 0, b'i', 0];
    assert_eq!(RecordReader::new(&wide).get_gz_str(), Some(b"hi".to_vec()));
    // surrogates are encoded one unit at a time, NUL kept
    let sur = [4u8, 0, 0, 0x10, 0x00, 0xD8, 0x00, 0xDC, 0x00, 0x00, 0xE9, 0x00];
    assert_eq!(RecordReader::new(&sur).get_gz_str(), Some(vec![0xED, 0xA0, 0x80, 0xED, 0xB0, 0x80, 0x00, 0xC3, 0xA9]));
    assert_eq!(RecordReader::new(&[0x40, 0x0D, 0x03, 0x00]).get_gz_str(), None);
}
