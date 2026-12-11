use super::*;

#[test]
fn test_rz_file_basic() {
    let dir = std::env::temp_dir().join("sc4_test_rz_file");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("test.bin");
    let path_str = path.to_str().unwrap();

    let mut f = DiskFile::with_path(path_str);
    assert!(!f.is_open());

    f.open(FileAccess::Write, CreateDisposition::CreateAlways).unwrap();
    assert!(f.is_open());
    f.write_all(b"hello world").unwrap();
    f.close().unwrap();
    assert!(!f.is_open());

    f.open(FileAccess::Read, CreateDisposition::OpenExisting).unwrap();
    let mut buf = [0u8; 11];
    f.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"hello world");
    assert_eq!(f.length().unwrap(), 11);
    assert_eq!(f.position().unwrap(), 11);

    f.seek_to_begin().unwrap();
    assert_eq!(f.position().unwrap(), 0);
    f.close().unwrap();

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn test_rz_text_file_read_write() {
    let dir = std::env::temp_dir().join("sc4_test_rz_text");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("test.txt");
    let path_str = path.to_str().unwrap();

    let mut f = TextFile::with_path(path_str);
    f.open(FileAccess::Write, CreateDisposition::CreateAlways).unwrap();
    f.write_line("line one").unwrap();
    f.write_line("line two").unwrap();
    f.write_line("line three").unwrap();
    f.close().unwrap();

    f.open(FileAccess::Read, CreateDisposition::OpenExisting).unwrap();
    assert_eq!(f.read_line().unwrap(), Some("line one".to_string()));
    assert_eq!(f.read_line().unwrap(), Some("line two".to_string()));
    assert_eq!(f.read_line().unwrap(), Some("line three".to_string()));
    assert_eq!(f.read_line().unwrap(), None);
    f.close().unwrap();

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn test_rz_text_file_crlf() {
    let dir = std::env::temp_dir().join("sc4_test_rz_text_crlf");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("crlf.txt");
    let path_str = path.to_str().unwrap();

    std::fs::write(&path, b"first\r\nsecond\rthird\nfourth").unwrap();

    let mut f = TextFile::with_path(path_str);
    f.open(FileAccess::Read, CreateDisposition::OpenExisting).unwrap();
    assert_eq!(f.read_line().unwrap(), Some("first".to_string()));
    assert_eq!(f.read_line().unwrap(), Some("second".to_string()));
    assert_eq!(f.read_line().unwrap(), Some("third".to_string()));
    assert_eq!(f.read_line().unwrap(), Some("fourth".to_string()));
    assert_eq!(f.read_line().unwrap(), None);
    f.close().unwrap();

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

fn wr1_tmp(name: &str, bytes: &[u8]) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("sc4_test_wr1_{}_{}", name, std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("f.txt");
    std::fs::write(&path, bytes).unwrap();
    let s = path.to_str().unwrap().to_string();
    (dir, s)
}

/// `SetLength` truncates/extends and seeks to the new length.
#[test]
fn test_set_length_seeks_to_new_length() {
    let (dir, p) = wr1_tmp("setlen", b"0123456789");
    let mut f = DiskFile::with_path(&p);
    assert!(f.set_length(3).is_err());
    f.open(FileAccess::ReadWrite, CreateDisposition::OpenExisting).unwrap();
    f.seek_to_position(1).unwrap();
    f.set_length(4).unwrap();
    assert_eq!(f.position().unwrap(), 4);
    assert_eq!(f.length().unwrap(), 4);
    f.set_length(6).unwrap();
    assert_eq!(f.position().unwrap(), 6);
    f.close().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// No BOM rewinds to 0 and stays in byte mode; a 1-byte file skips the probe.
#[test]
fn test_text_open_without_bom_rewinds() {
    let (dir, p) = wr1_tmp("nobom", b"ab\ncd");
    let mut f = TextFile::with_path(&p);
    f.open(FileAccess::Read, CreateDisposition::OpenExisting).unwrap();
    assert!(!f.is_wide());
    assert_eq!(f.fd4(), 0);
    assert_eq!(f.inner_mut().position().unwrap(), 0);
    assert_eq!(f.read_line().unwrap(), Some("ab".into()));
    f.close().unwrap();
    std::fs::write(&p, b"x").unwrap();
    f.open(FileAccess::Read, CreateDisposition::OpenExisting).unwrap();
    assert_eq!(f.inner_mut().position().unwrap(), 0);
    assert!(!f.is_wide());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Both BOM orders switch to UTF-16 (fd0=2, fd4=1) and keep the
/// position after the BOM; lines are read in u16 units and >127 becomes '?'.
#[test]
fn test_text_open_bom_and_wide_read_line() {
    for bom in [[0xFFu8, 0xFE], [0xFE, 0xFF]] {
        let mut bytes = bom.to_vec();
        for u in "hi\u{e9}\r\nyo".encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let (dir, p) = wr1_tmp("bom", &bytes);
        let mut f = TextFile::with_path(&p);
        f.open(FileAccess::Read, CreateDisposition::OpenExisting).unwrap();
        assert!(f.is_wide());
        assert_eq!(f.fd4(), 1);
        assert_eq!(f.inner_mut().position().unwrap(), 2);
        // Bug kept: the original appends the byte index as a u16 count, so the first line
        // also carries the following buffer units: 6 units for the byte index 6.
        let l1 = f.read_line().unwrap().unwrap();
        assert_eq!(l1, "hi?\r\ny");
        assert_eq!(f.inner_mut().position().unwrap(), 2 + 10);
        let l2 = f.read_line().unwrap().unwrap();
        assert_eq!(l2, "yo\0\0");
        assert_eq!(f.read_line().unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A closed file is opened (Open(1, 2, 1)); a missing one gives false.
#[test]
fn test_text_read_line_opens_closed_file() {
    let (dir, p) = wr1_tmp("closed", b"one\ntwo");
    let mut f = TextFile::with_path(&p);
    assert!(!f.is_open());
    assert_eq!(f.read_line().unwrap(), Some("one".into()));
    assert!(f.is_open());
    assert_eq!(f.read_line().unwrap(), Some("two".into()));
    assert_eq!(f.read_line().unwrap(), None);
    let mut g = TextFile::with_path(&format!("{p}.missing"));
    assert_eq!(g.read_line().unwrap(), None);
    assert!(!g.is_open());
    let _ = std::fs::remove_dir_all(&dir);
}

/// "\n\r" is one terminator, "\n\n" and "\r\r" give an empty line, and a line
/// longer than one 128-byte chunk is joined.
#[test]
fn test_text_read_line_terminators_and_chunks() {
    let long = "x".repeat(300);
    let data = format!("a\n\rb\n\nc\r\rd\n{long}\ne");
    let (dir, p) = wr1_tmp("term", data.as_bytes());
    let mut f = TextFile::with_path(&p);
    let mut got = Vec::new();
    while let Some(l) = f.read_line().unwrap() {
        got.push(l);
    }
    assert_eq!(got, vec!["a", "b", "", "c", "", "d", long.as_str(), "e"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_ostream_le() {
    let mut out = OStream::new(true);
    out.set_uint8(0xFF);
    out.set_uint16(0x1234);
    out.set_uint32(0xDEADBEEF);
    out.set_float32(1.0f32);
    let bytes = out.as_bytes();
    assert_eq!(bytes[0], 0xFF);
    assert_eq!(&bytes[1..3], &0x1234u16.to_le_bytes());
    assert_eq!(&bytes[3..7], &0xDEADBEEFu32.to_le_bytes());
    assert_eq!(&bytes[7..11], &1.0f32.to_le_bytes());
}

#[test]
fn test_ostream_be() {
    let mut out = OStream::new(false);
    out.set_uint32(0xDEADBEEF);
    assert_eq!(out.as_bytes(), &0xDEADBEEFu32.to_be_bytes());
}

#[test]
fn test_istream_le() {
    let data = [0xFF, 0x34, 0x12, 0xEF, 0xBE, 0xAD, 0xDE];
    let mut s = IStream::new(&data, true);
    assert_eq!(s.get_uint8(), Some(0xFF));
    assert_eq!(s.get_uint16(), Some(0x1234));
    assert_eq!(s.get_uint32(), Some(0xDEADBEEF));
    assert!(!s.get_error());
    assert_eq!(s.get_uint8(), None);
    assert!(s.get_error());
}

#[test]
fn test_string_length_encoding_roundtrip() {
    for &len in &[0u32, 1, 127, 128, 255, 16383, 16384, 100000, 0x1FFFFF] {
        let mut out = OStream::new(true);
        out.encode_string_length(len);
        let bytes = out.as_bytes();
        let mut s = IStream::new(bytes, true);
        let decoded = s.decode_string_length().unwrap();
        assert_eq!(decoded, len, "roundtrip failed for {len}");
    }
}

#[test]
fn test_string_roundtrip() {
    let mut out = OStream::new(true);
    out.set_string("SimCity 4");
    out.set_string("");
    out.set_string("x".repeat(200).as_str());

    let mut s = IStream::new(out.as_bytes(), true);
    assert_eq!(s.get_string(), Some("SimCity 4".to_string()));
    assert_eq!(s.get_string(), Some(String::new()));
    assert_eq!(s.get_string(), Some("x".repeat(200)));
}

#[test]
fn test_ostream_istream_roundtrip_all_types() {
    let mut out = OStream::new(true);
    out.set_sint8(-42);
    out.set_uint8(255);
    out.set_sint16(-1234);
    out.set_uint16(65000);
    out.set_sint32(-100000);
    out.set_uint32(0xCAFEBABE);
    out.set_sint64(-9999999999i64);
    out.set_uint64(0xDEADBEEFCAFEBABE);
    out.set_float32(3.14f32);
    out.set_float64(2.718281828459045f64);
    out.set_string("test");

    let mut s = IStream::new(out.as_bytes(), true);
    assert_eq!(s.get_sint8(), Some(-42));
    assert_eq!(s.get_uint8(), Some(255));
    assert_eq!(s.get_sint16(), Some(-1234));
    assert_eq!(s.get_uint16(), Some(65000));
    assert_eq!(s.get_sint32(), Some(-100000));
    assert_eq!(s.get_uint32(), Some(0xCAFEBABE));
    assert_eq!(s.get_sint64(), Some(-9999999999i64));
    assert_eq!(s.get_uint64(), Some(0xDEADBEEFCAFEBABE));
    assert_eq!(s.get_float32(), Some(3.14f32));
    assert_eq!(s.get_float64(), Some(2.718281828459045f64));
    assert_eq!(s.get_string(), Some("test".to_string()));
    assert!(!s.get_error());
}
