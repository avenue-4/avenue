use super::*;

#[test]
fn follow_bytes_and_lead_bytes() {
    assert_eq!(utf8_get_follow_byte_count(b'a'), 0);
    assert_eq!(utf8_get_follow_byte_count(0xC3), 1);
    assert_eq!(utf8_get_follow_byte_count(0xE2), 2);
    assert_eq!(utf8_get_follow_byte_count(0xF0), 3);
    assert_eq!(utf8_get_follow_byte_count(0x80), 0);
    assert!(is_lead_byte(0xC3u8.cast_signed(), CP_UTF8));
    assert!(!is_lead_byte(0x80u8.cast_signed(), CP_UTF8));
    assert!(!is_lead_byte((b'a').cast_signed(), CP_UTF8));
    assert!(is_lead_byte(0x81u8.cast_signed(), 932));
    assert_eq!(get_follow_byte_count(0xE2u8.cast_signed(), CP_UTF8), 2);
}

#[test]
fn previous_char_length_utf8() {
    let s = "aé€".as_bytes();
    assert_eq!(get_previous_char_length(s, s.len(), s.len().trunc::<u32>(), CP_UTF8), 3);
    assert_eq!(get_previous_char_length(s, 3, 3, CP_UTF8), 2);
    assert_eq!(get_previous_char_length(s, 1, 1, CP_UTF8), 1);
    // Only continuation bytes before: len + 1.
    let c = [0x80u8, 0x80];
    assert_eq!(get_previous_char_length(&c, 2, 2, CP_UTF8), 3);
    assert_eq!(get_previous_char_length(s, 3, 3, CP_ANSI), 1);
}

#[test]
fn glyph_counts() {
    let s = "aé€b".as_bytes();
    assert_eq!(get_glyph_count_from_string(s, s.len().trunc::<u32>(), CP_UTF8), 4);
    assert_eq!(get_glyph_count_from_string(s, 3, CP_UTF8), 2);
    assert_eq!(get_glyph_count_from_string(s, 3, CP_ANSI), 3);
    assert_eq!(length_from_glyph_count(s, 3, CP_UTF8), 6);
}

#[test]
fn utf8_conversion() {
    let mut d = [0u16; 4];
    assert_eq!(convert_string_encoding_to_utf16("é€".as_bytes(), 5, CP_UTF8, &mut d), (5, 2));
    assert_eq!(&d[..2], &[0xE9, 0x20AC]);
    let mut one = [0u16; 1];
    assert_eq!(convert_string_encoding_to_utf16(&[0x80, 0x41], 2, CP_UTF8, &mut one), (0, 0));
    let mut len = 5;
    assert_eq!(get_utf16_character("é€".as_bytes(), &mut len, CP_UTF8), 0xE9);
    assert_eq!(len, 2);
    let mut len = 9;
    assert_eq!(get_utf16_character(b"x", &mut len, CP_UTF8), u16::from(b'x'));
    assert_eq!(len, 9);
    let s = "aé".as_bytes();
    let mut len = 3;
    assert_eq!(get_previous_utf16_character(s, 3, &mut len, CP_UTF8), 0xE9);
    assert_eq!(len, 2);
}

#[test]
fn thai_tables() {
    assert_eq!(utf16_get_thai_char_type(0x0E01), 1);
    assert_eq!(utf16_get_thai_char_type(0x0E24), 5);
    assert_eq!(utf16_get_thai_char_type(0x0E48), 9);
    assert_eq!(utf16_get_thai_char_type(0x0E5B), 17);
    assert_eq!(utf16_get_thai_char_type(0x0E00), 0);
    assert_eq!(utf16_get_thai_char_type('a' as u32), 0);
    assert!(utf16_is_thai_decoration_char(0x0E31));
    assert!(utf16_is_thai_decoration_char(0x0E4E));
    assert!(!utf16_is_thai_decoration_char(0x0E33));
    assert!(!utf16_is_thai_decoration_char(0x0E32));
    // A tone mark after a consonant is fine, after a vowel it is not.
    assert_eq!(utf16_get_thai_char_level(0x0E48, 0x0E01, 0), 3);
    assert_eq!(utf16_get_thai_char_level(0x0E48, 0x0E32, 0), 0);
    assert_eq!(utf16_get_thai_char_level('a' as u32, 0, 0), 4);
    assert_eq!(utf16_get_thai_char_level(0x0E33, 0x0E01, 0), 4);
    assert_eq!(utf16_get_thai_char_level(0x0E33, 0x0E32, 0), 0);
    // KO KAI + MAI EK + SARA AM is one cluster (9 bytes in UTF-8).
    let s = "\u{0E01}\u{0E48}\u{0E33}x".as_bytes();
    assert_eq!(get_composed_char_length(s, s.len().trunc::<u32>(), CP_UTF8), 9);
    // Backwards only decoration characters extend the step, and SARA AM
    // is not one: from the end, one character; from after MAI EK, the
    // consonant too.
    assert_eq!(get_previous_composed_char_length(s, 9, 9, CP_UTF8), 3);
    assert_eq!(get_previous_composed_char_length(s, 6, 6, CP_UTF8), 6);
    assert_eq!(get_previous_composed_char_length(b"ab", 2, 2, CP_UTF8), 1);
    assert_eq!(get_composed_char_length(b"ab", 2, CP_UTF8), 1);
}
