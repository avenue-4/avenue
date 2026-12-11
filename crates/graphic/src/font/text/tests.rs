use super::*;

#[test]
fn utf8_conversion_stops_at_invalid_bytes() {
    let mut d = [0u16; 8];
    let mut n = 8;
    assert_eq!(convert_to_utf16("aé€".as_bytes(), 6, CP_UTF8, &mut d, &mut n), 6);
    assert_eq!((n, &d[..3]), (3, &[0x61, 0xE9, 0x20AC][..]));
    let mut n = 8;
    assert_eq!(convert_to_utf16(&[0x41, 0x80, 0x42], 3, CP_UTF8, &mut d, &mut n), 1);
    assert_eq!(n, 1);
}

#[test]
fn unsupported_code_pages_are_not_converted() {
    let mut d = [7u16; 4];
    let mut n = 4;
    assert_eq!(convert_to_utf16(b"caf\xe9", 4, 1252, &mut d, &mut n), 0);
    assert_eq!((n, d), (4, [7; 4]));
    // ASCII-only text is converted whatever the code page.
    assert_eq!(convert_to_utf16(b"ab", 2, 932, &mut d, &mut n), 2);
    assert_eq!((n, &d[..2]), (2, &[0x61, 0x62][..]));
}

#[test]
fn char_lengths() {
    assert_eq!(char_length("é".as_bytes(), 2, CP_UTF8), 2);
    assert_eq!(char_length("€".as_bytes(), 3, CP_UTF8), 3);
    assert_eq!(char_length(b"a", 1, CP_UTF16), 1);
    assert_eq!(char_length(&[0x82, 0xA0], 2, 932), 2);
    assert_eq!(length_from_glyph_count("aé€".as_bytes(), 3, CP_UTF8), 6);
}

#[test]
fn words_keep_their_trailing_spaces() {
    let s: Vec<u16> = "Hello world  foo".encode_utf16().collect();
    let w = |o: usize| utf16_get_word(|i| s.get(o + i).copied().unwrap_or(0), (s.len() - o).trunc::<u32>());
    assert_eq!((w(0), w(6), w(13)), (6, 7, 3));
}
