//! The text edit's string helpers: character lengths per code page, glyph counts, the UTF-8 to UTF-16
//! conversion, the Thai cluster tables, and how all of them treat malformed or truncated text.

use av_win::controls::text_edit::string_helpers::*;

const SJIS: i32 = 932;

fn units(s: &[u16]) -> Vec<u8> {
    s.iter().flat_map(|u| u.to_le_bytes()).collect()
}

/// UTF-8 lead bytes are 0xC0..=0xFD for code pages 8 and -2; the double-byte code pages have their
/// own lead ranges; every other code page (the system one, -1, is 0) has none.
#[test]
fn lead_bytes_per_code_page() {
    let lead = |c: u8, cp| is_lead_byte(c.cast_signed(), cp);
    for cp in [CP_UTF8, -2] {
        assert!(lead(0xC0, cp) && lead(0xC2, cp) && lead(0xFD, cp), "{cp}");
        assert!(!lead(0xBF, cp) && !lead(0xFE, cp) && !lead(0xFF, cp) && !lead(b'a', cp), "{cp}");
    }
    for cp in [CP_ANSI, CP_UTF16, -1, 99, 1252, 28591] {
        assert!((0..=255u8).all(|c| !lead(c, cp)), "{cp}");
    }
    let ranges: [(i32, &[(u8, u8)]); 4] =
        [(932, &[(0x81, 0x9F), (0xE0, 0xFC)]), (936, &[(0xA1, 0xFC)]), (949, &[(0xB0, 0xC8)]), (950, &[(0x81, 0xFE)])];
    for (cp, r) in ranges {
        for c in 0..=255u8 {
            let want = r.iter().any(|&(lo, hi)| (lo..=hi).contains(&c));
            assert_eq!(lead(c, cp), want, "{cp} {c:#x}");
            assert_eq!(get_follow_byte_count(c.cast_signed(), cp), u32::from(want), "{cp} {c:#x}");
        }
    }
}

/// The follow-byte count of every UTF-8 lead byte: none for ASCII, continuation bytes and the
/// overlong leads 0xC0/0xC1; 1 to 5 by the lead's pattern; none for 0xFE and 0xFF.
#[test]
fn utf8_follow_byte_counts() {
    for c in 0..=255u8 {
        let want = match c {
            0xC2..=0xDF => 1,
            0xE0..=0xEF => 2,
            0xF0..=0xF7 => 3,
            0xF8..=0xFB => 4,
            0xFC..=0xFD => 5,
            _ => 0,
        };
        assert_eq!(utf8_get_follow_byte_count(c), want, "{c:#x}");
        assert_eq!(get_follow_byte_count(c.cast_signed(), CP_UTF8), want, "{c:#x}");
        assert_eq!(get_follow_byte_count(c.cast_signed(), -2), want, "{c:#x}");
        assert_eq!(get_follow_byte_count(c.cast_signed(), CP_ANSI), 0);
        assert_eq!(get_follow_byte_count(c.cast_signed(), -1), 0);
    }
}

/// Backwards character lengths: single-byte pages step 1; UTF-8 steps over continuation bytes, but
/// only over the `len` bytes before the end (one more when they are all continuation bytes);
/// double-byte pages pair a lead byte with the byte after it, walking from the start.
#[test]
fn previous_character_lengths() {
    let emoji = "a\u{1F600}".as_bytes();
    assert_eq!(get_previous_char_length(emoji, 5, 0, CP_UTF8), 0);
    assert_eq!(get_previous_char_length(emoji, 5, 5, CP_UTF8), 4);
    assert_eq!(get_previous_char_length(emoji, 5, 5, -2), 4);
    assert_eq!(get_previous_char_length(emoji, 5, 2, CP_UTF8), 3, "two continuation bytes allowed: len + 1");
    for cp in [CP_ANSI, CP_UTF16, -1] {
        assert_eq!(get_previous_char_length(emoji, 5, 5, cp), 1, "{cp}");
    }
    let sjis = [b'a', 0x82, 0xA0];
    assert_eq!(get_previous_char_length(&sjis, 3, 3, SJIS), 2);
    assert_eq!(get_previous_char_length(&sjis, 3, 1, SJIS), 1, "the trail byte alone");
    assert_eq!(get_previous_char_length(&sjis, 2, 2, SJIS), 1, "a lead byte at the end");
    assert_eq!(get_previous_char_length(&[0x82, 0x82, 0x82], 3, 3, SJIS), 1, "a lead after a full pair");
    assert_eq!(get_previous_char_length(b"ab", 10, 10, CP_UTF8), 1, "bytes past the end read as 0");
    assert_eq!(get_previous_char_length(&[0x80; 4], 4, 4, CP_UTF8), 5);
}

/// Glyph counts: the length itself for single-byte pages; UTF-8 counts the bytes that are not
/// continuation bytes; double-byte pages count a lead and its trail once (a trailing lead byte
/// counts too). Bytes past the end read as 0 and count as characters.
#[test]
fn glyph_counts_per_code_page() {
    let jp = "日本".as_bytes();
    assert_eq!(get_glyph_count_from_string(jp, 0, CP_UTF8), 0);
    assert_eq!(get_glyph_count_from_string(jp, 6, CP_UTF8), 2);
    assert_eq!(get_glyph_count_from_string(jp, 6, -2), 2);
    assert_eq!(get_glyph_count_from_string(jp, 4, CP_UTF8), 2, "a cut character still counts");
    assert_eq!(get_glyph_count_from_string(jp, 2, CP_UTF8), 1);
    assert_eq!(get_glyph_count_from_string(jp, 6, CP_ANSI), 6);
    assert_eq!(get_glyph_count_from_string(jp, 6, CP_UTF16), 6);
    assert_eq!(get_glyph_count_from_string(&[0x80, 0xBF], 2, CP_UTF8), 0);
    assert_eq!(get_glyph_count_from_string(&[0x82, 0xA0, b'a', 0x82], 4, SJIS), 3);
    assert_eq!(get_glyph_count_from_string(b"ab", 4, CP_UTF8), 4);
}

/// The units `count` characters take: the UTF-8 length of each character (a lead byte without a
/// continuation byte is one byte), one unit each for UTF-16, two bytes for a double-byte lead.
#[test]
fn lengths_from_glyph_counts() {
    let s = "é€a".as_bytes();
    assert_eq!(length_from_glyph_count(s, 0, CP_UTF8), 0);
    assert_eq!(length_from_glyph_count(s, 2, CP_UTF8), 5);
    assert_eq!(length_from_glyph_count(s, 3, -2), 6);
    assert_eq!(length_from_glyph_count(s, 3, CP_ANSI), 3);
    assert_eq!(length_from_glyph_count(&units(&[0x0E01, 0x41, 0x20AC]), 3, CP_UTF16), 3);
    assert_eq!(length_from_glyph_count(&[0x82, 0xA0, b'a'], 2, SJIS), 3);
    assert_eq!(length_from_glyph_count(&[0xE2, b'A'], 2, CP_UTF8), 2, "a lead byte without its continuation");
    assert_eq!(length_from_glyph_count(&[0xF0, 0x9F], 1, CP_UTF8), 4, "the lead decides, even when cut");
    assert_eq!(length_from_glyph_count(b"a", 3, CP_UTF8), 3, "missing characters count one byte each");
}

/// Valid UTF-8 of every length decodes; 4- to 6-byte sequences keep the low 16 bits of the value
/// the original builds (no surrogate pairs).
#[test]
fn utf8_sequences_of_every_length() {
    let conv = |b: &[u8]| {
        let mut d = [0u16; 4];
        let (used, wrote) = convert_string_encoding_to_utf16(b, b.len() as u32, CP_UTF8, &mut d);
        (used, d[..wrote as usize].to_vec())
    };
    assert_eq!(conv("aé".as_bytes()), (3, vec![0x61, 0xE9]));
    assert_eq!(conv(&[0xDF, 0xBF]), (2, vec![0x07FF]));
    assert_eq!(conv(&[0xE0, 0xA0, 0x80]), (3, vec![0x0800]));
    assert_eq!(conv("€\u{FFFF}".as_bytes()), (6, vec![0x20AC, 0xFFFF]));
    assert_eq!(conv("\u{1F600}".as_bytes()), (4, vec![0xF600]));
    assert_eq!(conv("\u{10000}".as_bytes()), (4, vec![0x0000]));
    assert_eq!(conv(&[0xF8, 0x88, 0x80, 0x81, 0x82]), (5, vec![0x0042]));
    assert_eq!(conv(&[0xFC, 0x84, 0x80, 0x80, 0x81, 0x83]), (6, vec![0x0043]));
    assert_eq!(conv(&[0xED, 0xA0, 0x80]), (3, vec![0xD800]), "a lone surrogate is not rejected");
}

/// Decoding stops at the first invalid, overlong or truncated sequence and reports what it
/// consumed before it.
#[test]
fn utf8_decoding_stops_at_the_first_bad_sequence() {
    let conv = |b: &[u8]| {
        let mut d = [0u16; 8];
        let (used, wrote) = convert_string_encoding_to_utf16(b, b.len() as u32, CP_UTF8, &mut d);
        (used, wrote)
    };
    let bad: [&[u8]; 14] = [
        &[0x80],
        &[0xBF, 0x41],
        &[0xC0, 0x80],
        &[0xC1, 0xBF],
        &[0xC3, 0x41],
        &[0xC3],
        &[0xE0, 0x80, 0x80],
        &[0xE2, 0x82],
        &[0xE2, 0x41, 0x82],
        &[0xF0, 0x80, 0x80, 0x80],
        &[0xF0, 0x9F, 0x98],
        &[0xF8, 0x80, 0x80, 0x80, 0x80],
        &[0xFC, 0x80, 0x80, 0x80, 0x80, 0x80],
        &[0xFE],
    ];
    for b in bad {
        assert_eq!(conv(b), (0, 0), "{b:x?}");
        let mut prefixed = b"ab".to_vec();
        prefixed.extend_from_slice(b);
        prefixed.extend_from_slice("é".as_bytes());
        assert_eq!(conv(&prefixed), (2, 2), "{b:x?}");
    }
    assert_eq!(conv(&[0xFF, b'a']), (0, 0));
    assert_eq!(conv(&[b'a', 0xC3]), (1, 1), "a lead byte at the very end");
}

/// The length and the destination bound the conversion: a shorter length cuts the text, a longer
/// one reads zeros, and a full destination stops it.
#[test]
fn conversion_lengths_and_capacity() {
    let mut d = [0xAAAAu16; 4];
    assert_eq!(convert_string_encoding_to_utf16("é€".as_bytes(), 2, CP_UTF8, &mut d), (2, 1));
    assert_eq!(d, [0xE9, 0xAAAA, 0xAAAA, 0xAAAA]);
    let mut d = [0xAAAAu16; 4];
    assert_eq!(convert_string_encoding_to_utf16("é".as_bytes(), 4, CP_UTF8, &mut d), (4, 3));
    assert_eq!(d, [0xE9, 0, 0, 0xAAAA]);
    let mut d = [0u16; 2];
    assert_eq!(convert_string_encoding_to_utf16("éabc".as_bytes(), 5, CP_UTF8, &mut d), (3, 2));
    assert_eq!(d, [0xE9, 0x61]);
    let mut d = [0u16; 3];
    assert_eq!(convert_string_encoding_to_utf16(b"abcdef", 6, CP_UTF8, &mut d), (3, 3), "ASCII is copied");
    assert_eq!(d, [0x61, 0x62, 0x63]);
    let mut none: [u16; 0] = [];
    for cp in [CP_UTF8, CP_ANSI, CP_UTF16] {
        assert_eq!(convert_string_encoding_to_utf16("é".as_bytes(), 2, cp, &mut none), (0, 0), "{cp}");
    }
    let mut d = [7u16; 2];
    assert_eq!(convert_string_encoding_to_utf16(b"", 0, CP_UTF8, &mut d), (0, 0));
    assert_eq!(convert_string_encoding_to_utf16(b"abc", 0, CP_UTF8, &mut d), (0, 0));
    assert_eq!(d, [7, 7]);
}

/// Code page 16 copies little-endian units; -1 (the system code page, 0) widens each byte; -2 is
/// UTF-8; other code pages convert pure ASCII only and leave the destination alone otherwise.
#[test]
fn conversion_per_code_page() {
    let mut d = [0u16; 4];
    let wide = units(&[0x41, 0x20AC, 0x0E01]);
    assert_eq!(convert_string_encoding_to_utf16(&wide, 3, CP_UTF16, &mut d), (3, 3));
    assert_eq!(d[..3], [0x41, 0x20AC, 0x0E01]);
    let mut d = [0u16; 2];
    assert_eq!(convert_string_encoding_to_utf16(&wide, 9, CP_UTF16, &mut d), (2, 2), "capacity bound");
    let mut d = [0u16; 4];
    assert_eq!(convert_string_encoding_to_utf16(&[0x41, 0x00], 3, CP_UTF16, &mut d), (3, 3));
    assert_eq!(d[..3], [0x41, 0, 0], "units past the bytes are 0");
    let mut d = [0u16; 2];
    assert_eq!(convert_string_encoding_to_utf16("é".as_bytes(), 2, -1, &mut d), (2, 2));
    assert_eq!(d, [0xC3, 0xA9], "the system code page widens bytes");
    assert_eq!(convert_string_encoding_to_utf16("é".as_bytes(), 2, CP_ANSI, &mut d), (2, 2));
    let mut d = [0u16; 1];
    assert_eq!(convert_string_encoding_to_utf16("é".as_bytes(), 2, -2, &mut d), (2, 1));
    assert_eq!(d, [0xE9]);
    for cp in [SJIS, 1252, 28591, 7, -3] {
        let mut d = [9u16; 2];
        assert_eq!(convert_string_encoding_to_utf16(&[0x82, 0xA0], 2, cp, &mut d), (0, 0), "{cp}");
        assert_eq!(d, [9, 9]);
        assert_eq!(convert_string_encoding_to_utf16(b"ok", 2, cp, &mut d), (2, 2), "{cp}");
        assert_eq!(d, [0x6F, 0x6B]);
    }
}

/// Every assigned character of the Thai block has a type and the unassigned ones have none; the
/// decoration marks are exactly the characters of types 6 to 15.
#[test]
fn thai_character_types_cover_the_block() {
    let assigned = |c: u32| (0x0E01..=0x0E3A).contains(&c) || (0x0E3F..=0x0E5B).contains(&c);
    let mut per_type = [0usize; 18];
    for c in 0x0E00..0x0E80u32 {
        assert!(utf16_is_thai_char(c));
        let t = utf16_get_thai_char_type(c);
        assert_eq!(t != 0, assigned(c), "{c:#x}");
        per_type[t as usize] += 1;
        assert_eq!(utf16_is_thai_decoration_char(c), (6..=15).contains(&t), "{c:#x}");
    }
    assert_eq!(per_type, [41, 44, 5, 3, 1, 2, 1, 1, 1, 4, 2, 1, 1, 1, 2, 2, 10, 6]);
    for c in [0, 0x41, 0x0DFF, 0x0E80, 0x1E01, 0x10E01, 0x0E31 + 0x1_0000, u32::MAX] {
        assert!(!utf16_is_thai_char(c), "{c:#x}");
        assert_eq!(utf16_get_thai_char_type(c), 0, "{c:#x}");
        assert!(!utf16_is_thai_decoration_char(c), "{c:#x}");
    }
}

/// Where a mark may stand: upper vowels sit on consonants (3), lower vowels under them (5); tone
/// marks go above a consonant (3) or above an upper vowel (2); SARA AM follows a consonant or a
/// tone mark; anything else that is not a mark is a base (4). 0 rejects the composition.
#[test]
fn thai_mark_levels() {
    let (ko, sara_aa, sara_am, sara_i, sara_u, mai_ek, thanthakhat, maitaikhu, lead_e) =
        (0x0E01, 0x0E32, 0x0E33, 0x0E34, 0x0E38, 0x0E48, 0x0E4C, 0x0E47, 0x0E40);
    let level = utf16_get_thai_char_level;
    for upper in [0x0E31, 0x0E34, 0x0E35, 0x0E36, 0x0E37, 0x0E4E] {
        assert_eq!(level(upper, ko, 0), 3, "{upper:#x}");
        assert_eq!(level(upper, sara_aa, 0), 0, "{upper:#x}");
        assert_eq!(level(upper, 0x41, 0), 0, "{upper:#x}");
    }
    for lower in [0x0E38, 0x0E39, 0x0E3A] {
        assert_eq!(level(lower, ko, 0), 5, "{lower:#x}");
        assert_eq!(level(lower, sara_i, 0), 0, "{lower:#x}");
    }
    assert_eq!(level(mai_ek, ko, 0), 3);
    assert_eq!(level(mai_ek, sara_i, 0), 2);
    assert_eq!(level(mai_ek, sara_u, 0), 3);
    assert_eq!(level(mai_ek, 0x0E39, 0), 3);
    assert_eq!(level(mai_ek, 0x0E3A, 0), 0, "not under PHINTHU");
    assert_eq!(level(mai_ek, lead_e, 0), 0);
    assert_eq!(level(mai_ek, 0x41, 0), 0);
    assert_eq!(level(mai_ek, ko, sara_am), 2, "a consonant after SARA AM");
    for mark in [thanthakhat, 0x0E4D, maitaikhu] {
        assert_eq!(level(mark, ko, 0), 3, "{mark:#x}");
        assert_eq!(level(mark, sara_u, 0), 3, "{mark:#x}");
        assert_eq!(level(mark, sara_i, 0), 2, "{mark:#x}");
        assert_eq!(level(mark, sara_aa, 0), 0, "{mark:#x}");
    }
    assert_eq!(level(sara_am, ko, 0), 4);
    assert_eq!(level(sara_am, mai_ek, 0), 4);
    assert_eq!(level(sara_am, sara_i, 0), 0);
    for base in [ko, sara_aa, lead_e, 0x0E45, 0x0E24, 0x0E50, 0x0E3F, 0x41, 0] {
        assert_eq!(level(base, 0x41, 0x41), 4, "{base:#x}");
    }
}

/// A Thai cluster is a base, up to two decorations and a trailing SARA AM, limited by the length.
#[test]
fn thai_cluster_lengths() {
    let g = utf16_thai_char_group_length;
    assert_eq!(g(&[0x0E01], 0), 0);
    assert_eq!(g(&[0x0E01, 0x0E48], 1), 1);
    assert_eq!(g(&[0x0E01, 0x0E33], 2), 2);
    assert_eq!(g(&[0x0E01, 0x0E32], 2), 1, "SARA AA is not part of the cluster");
    assert_eq!(g(&[0x0E01, 0x0E48, 0x0E33], 3), 3);
    assert_eq!(g(&[0x0E01, 0x0E48, 0x0E49], 2), 2);
    assert_eq!(g(&[0x0E01, 0x0E34, 0x0E48, 0x0E33], 4), 4);
    assert_eq!(g(&[0x0E01, 0x0E34, 0x0E48, 0x0E49], 4), 3, "at most two decorations");
    assert_eq!(g(&[0x41, 0x0E48], 2), 2, "the base is not checked");
    assert_eq!(g(&[0x0E01, 0x0E48], 9), 2, "units past the slice read as 0");
}

/// Composed lengths: a whole Thai cluster for UTF-8 (in bytes) and UTF-16 (in units), one character
/// otherwise. UTF-8 converts only three units, so a fourth SARA AM is never part of the cluster.
#[test]
fn composed_character_lengths() {
    let utf8 = |s: &str| get_composed_char_length(s.as_bytes(), s.len() as u32, CP_UTF8);
    assert_eq!(get_composed_char_length(b"", 0, CP_UTF8), 0);
    assert_eq!(utf8("ab"), 1);
    assert_eq!(utf8("éa"), 2);
    assert_eq!(utf8("€"), 3);
    assert_eq!(utf8("\u{0E01}\u{0E48}\u{0E33}x"), 9);
    assert_eq!(utf8("\u{0E01}\u{0E34}\u{0E48}\u{0E33}"), 9, "the fourth unit is not read");
    assert_eq!(utf8("\u{0E01}\u{0E32}"), 3);
    assert_eq!(get_composed_char_length(&"\u{0E01}\u{0E48}".as_bytes()[..4], 4, CP_UTF8), 3, "a cut mark");
    assert_eq!(get_composed_char_length(&[0xE0, 0xB8], 2, CP_UTF8), 3, "a cut base: the lead's length");
    let wide = units(&[0x0E01, 0x0E34, 0x0E48, 0x0E33]);
    assert_eq!(get_composed_char_length(&wide, 4, CP_UTF16), 4);
    assert_eq!(get_composed_char_length(&wide, 2, CP_UTF16), 2);
    assert_eq!(get_composed_char_length(&units(&[0x41, 0x0E48]), 2, CP_UTF16), 1);
    assert_eq!(get_composed_char_length(&[0x82, 0xA0], 2, SJIS), 2);
    assert_eq!(get_composed_char_length("é".as_bytes(), 2, CP_ANSI), 1);
}

/// Backwards, a cluster extends over the decorations before the end and the base they sit on.
#[test]
fn previous_composed_character_lengths() {
    let s = "\u{0E01}\u{0E34}\u{0E48}".as_bytes();
    assert_eq!(get_previous_composed_char_length(s, 9, 0, CP_UTF8), 0);
    assert_eq!(get_previous_composed_char_length(s, 9, 9, CP_UTF8), 9);
    assert_eq!(get_previous_composed_char_length(s, 9, 6, CP_UTF8), 6, "limited to the length");
    assert_eq!(get_previous_composed_char_length("aé".as_bytes(), 3, 3, CP_UTF8), 2);
    assert_eq!(get_previous_composed_char_length(&[0x80, 0x80], 2, 2, CP_UTF8), 3, "like the plain length");
    let wide = units(&[0x0E01, 0x0E48, 0x0E49]);
    assert_eq!(get_previous_composed_char_length(&wide, 6, 3, CP_UTF16), 3);
    assert_eq!(get_previous_composed_char_length(&wide, 6, 2, CP_UTF16), 2);
    assert_eq!(get_previous_composed_char_length(&wide, 6, 1, CP_UTF16), 1);
    assert_eq!(get_previous_composed_char_length(&units(&[0x0E01, 0x41]), 4, 2, CP_UTF16), 1);
    assert_eq!(get_previous_composed_char_length(&units(&[0x41, 0x0E01]), 4, 2, CP_UTF16), 1);
    assert_eq!(get_previous_composed_char_length(&[b'a', 0x82, 0xA0], 3, 3, SJIS), 2);
}

/// The UTF-16 value at a position: bytes up to 126 are returned without touching the length;
/// anything else is converted and the length becomes the bytes consumed (0 when invalid).
#[test]
fn utf16_character_at_a_position() {
    let mut len = 0;
    assert_eq!(get_utf16_character(b"a", &mut len, CP_UTF8), 0);
    let mut len = 9;
    assert_eq!(get_utf16_character(b"~", &mut len, CP_UTF8), 0x7E);
    assert_eq!(len, 9);
    let mut len = 9;
    assert_eq!(get_utf16_character(&[0x7F], &mut len, CP_UTF8), 0x7F);
    assert_eq!(len, 1, "DEL goes through the conversion");
    let mut len = 4;
    assert_eq!(get_utf16_character("\u{1F600}".as_bytes(), &mut len, CP_UTF8), 0xF600);
    assert_eq!(len, 4);
    let mut len = 2;
    assert_eq!(get_utf16_character(&[0xFF, 0x41], &mut len, CP_UTF8), 0);
    assert_eq!(len, 0);
    let mut len = 1;
    assert_eq!(get_utf16_character(&units(&[0x41]), &mut len, CP_UTF16), 0x41);
    assert_eq!(len, 1, "UTF-16 always converts");
    let mut len = 2;
    assert_eq!(get_utf16_character(&[0x82, 0xA0], &mut len, SJIS), 0);
    assert_eq!(len, 0, "double-byte pages are not converted");
}

/// The UTF-16 value of the character before a position.
#[test]
fn utf16_character_before_a_position() {
    let s = "a€".as_bytes();
    let mut len = 0;
    assert_eq!(get_previous_utf16_character(s, 4, &mut len, CP_UTF8), 0);
    let mut len = 4;
    assert_eq!(get_previous_utf16_character(s, 1, &mut len, CP_UTF8), 0x61);
    assert_eq!(len, 4, "ASCII leaves the length");
    assert_eq!(get_previous_utf16_character(s, 4, &mut len, CP_UTF8), 0x20AC);
    assert_eq!(len, 3);
    let mut len = 2;
    assert_eq!(get_previous_utf16_character(&[0x80, 0x80], 2, &mut len, CP_UTF8), 0);
    assert_eq!(len, 1, "stray continuation bytes read as a zero");
    let mut len = 3;
    assert_eq!(get_previous_utf16_character(&[b'a', 0x82, 0xA0], 3, &mut len, SJIS), 0);
    assert_eq!(len, 0, "double-byte pages are not converted");
}

/// Every helper on every short byte sequence, in every code page and with lengths past the data,
/// returns without panicking and keeps its bounds.
#[test]
fn malformed_input_never_panics() {
    const ALPHABET: [u8; 18] =
        [0x00, 0x41, 0x7E, 0x7F, 0x80, 0x82, 0xA0, 0xB8, 0xBF, 0xC2, 0xDF, 0xE0, 0xE2, 0xF0, 0xF8, 0xFC, 0xFE, 0xFF];
    let code_pages = [-2, -1, CP_ANSI, CP_UTF8, CP_UTF16, 932, 936, 949, 950, 28591];
    let mut texts: Vec<Vec<u8>> = vec![Vec::new()];
    for n in 1..=3 {
        let mut idx = vec![0usize; n];
        loop {
            texts.push(idx.iter().map(|&i| ALPHABET[i]).collect());
            let mut k = 0;
            while k < n {
                idx[k] += 1;
                if idx[k] < ALPHABET.len() {
                    break;
                }
                idx[k] = 0;
                k += 1;
            }
            if k == n {
                break;
            }
        }
    }
    for t in &texts {
        let n = t.len() as u32;
        for &cp in &code_pages {
            for len in [0, 1, n, n + 2] {
                let mut d = [0u16; 2];
                let (used, wrote) = convert_string_encoding_to_utf16(t, len, cp, &mut d);
                assert!(used <= len && wrote <= 2, "{t:x?} {cp} {len}");
                assert!(get_glyph_count_from_string(t, len, cp) <= len, "{t:x?} {cp} {len}");
                assert!(get_previous_char_length(t, t.len(), len, cp) <= len + 1, "{t:x?} {cp} {len}");
                let c = get_composed_char_length(t, len, cp);
                assert_eq!(c == 0, len == 0, "{t:x?} {cp} {len}");
                let _ = get_previous_composed_char_length(t, t.len(), len, cp);
                let _ = length_from_glyph_count(t, len, cp);
                let mut l = len;
                let _ = get_utf16_character(t, &mut l, cp);
                assert!(l <= len, "{t:x?} {cp} {len}");
                let mut l = len;
                let _ = get_previous_utf16_character(t, t.len(), &mut l, cp);
            }
        }
        let wide: Vec<u16> = t.iter().map(|&b| 0x0E00 | u16::from(b & 0x7F)).collect();
        for len in 0..=wide.len() as u32 + 2 {
            assert!(utf16_thai_char_group_length(&wide, len) <= len.min(4));
        }
    }
}
