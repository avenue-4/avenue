use super::*;

#[test]
fn utf8_lengths_like_get_char_length() {
    assert_eq!(get_char_length(b"a", 1, 8), 1);
    assert_eq!(get_char_length("é".as_bytes(), 2, 8), 2);
    assert_eq!(get_char_length("€".as_bytes(), 3, 8), 3);
    // Only the first continuation byte is checked.
    assert_eq!(get_char_length(&[0xE2, 0x82, 0x00], 3, 8), 3);
    assert_eq!(get_char_length(&[0xC3], 1, 8), 1);
    assert_eq!(get_char_length(b"a", 0, 8), 0);
    assert_eq!(get_char_length("é".as_bytes(), 2, 0), 1);
    assert_eq!(get_char_length(&[0x82, 0xA0], 2, 932), 2);
    assert_eq!(get_char_length(&[0x41, 0xA0], 2, 932), 1);
}

#[test]
fn previous_lengths_like_get_previous_char_length() {
    assert_eq!(get_previous_char_length("aé".as_bytes(), 3, 8), 2);
    assert_eq!(get_previous_char_length(b"ab", 2, 8), 1);
    // All continuation bytes: count + 1.
    assert_eq!(get_previous_char_length(&[0x80, 0x80], 2, 8), 3);
    assert_eq!(get_previous_char_length(&[0x82, 0xA0], 2, 932), 2);
    assert_eq!(get_previous_char_length(b"ab", 0, 8), 0);
}

#[test]
fn hex_pair_like_sscanf() {
    assert_eq!(scan_hex_pair("{1abc,0x22}"), (2, 0x1ABC, 0x22));
    assert_eq!(scan_hex_pair("{ff, 10}"), (2, 0xFF, 0x10));
    assert_eq!(scan_hex_pair("ff,10"), (0, 0, 0));
    assert_eq!(scan_hex_pair("{ff}"), (1, 0xFF, 0));
}

#[test]
fn float_conversions_like_cvttss2si() {
    assert_eq!(cvttss2si(1.9), 1);
    assert_eq!(cvttss2si(-1.9), -1);
    assert_eq!(cvttss2si(f32::NAN), i32::MIN);
    assert_eq!(cvttss2si(3.0e9), i32::MIN);
    assert_eq!(cvttss2si64(f32::INFINITY), i64::MIN);
}
