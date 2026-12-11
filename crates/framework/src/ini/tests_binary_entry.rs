use super::*;

#[test]
fn hex_conversions_round_trip_and_flag_bad_digits() {
    assert_eq!(convert_binary_data_to_ascii_array(&[0x00, 0xAB, 0x7f, 0xF0]), b"00AB7FF0");
    assert_eq!(convert_ascii_array_to_binary_data(b"00ab7Ff0"), (vec![0x00, 0xAB, 0x7F, 0xF0], true));
    // 'G', ':', '/' and a high byte are invalid and count as nibble 0.
    assert_eq!(convert_ascii_array_to_binary_data(b"G1"), (vec![0x01], false));
    assert_eq!(convert_ascii_array_to_binary_data(b"1:"), (vec![0x10], false));
    assert_eq!(convert_ascii_array_to_binary_data(b"/1"), (vec![0x01], false));
    assert_eq!(convert_ascii_array_to_binary_data(&[0xC3, b'1']), (vec![0x01], false));
    // Odd length: the missing character is the C string's NUL.
    assert_eq!(convert_ascii_array_to_binary_data(b"123"), (vec![0x12, 0x30], false));
    assert_eq!(convert_ascii_array_to_binary_data(b""), (vec![], true));
}

#[test]
fn binary_entries_write_and_read() {
    let mut ini = IniFile::new();
    assert!(!ini.write_binary_entry("", "k", b"x"));
    assert!(!ini.write_binary_entry("s", "", b"x"));
    assert!(ini.write_binary_entry("S", "k", b"Hi\x00\xff"));
    assert_eq!(ini.read_entry("S", "k"), Some("486900FF"));
    let mut out = Vec::new();
    assert_eq!(ini.read_binary_entry("S", "k", 16384, &mut out), 4);
    assert_eq!(out, b"Hi\x00\xff");
    // A buffer smaller than the data cuts the hex text.
    assert_eq!(ini.read_binary_entry("S", "k", 2, &mut out), 2);
    assert_eq!(out, b"Hi");
    assert_eq!(ini.read_binary_entry("S", "missing", 16, &mut out), 0);
    assert_eq!(ini.read_binary_entry_alloc("S", "k"), (4, Some(b"Hi\x00\xff".to_vec())));
    assert_eq!(ini.read_binary_entry_alloc("S", "missing"), (0, None));
    ini.write_entry("S", "bad", "12zz");
    assert_eq!(ini.read_binary_entry("S", "bad", 16, &mut out), 0);
    assert_eq!(ini.read_binary_entry_alloc("S", "bad"), (0, None));
}
