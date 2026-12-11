//! Text helpers used by Font: code page conversion, character lengths, Thai clusters and line breaking.
//!
//! # Code pages
//!
//! The values are Windows code page numbers plus the framework's own: 8 is UTF-8, 16 UTF-16 (native order, little endian), 0 single bytes widened to UTF-16, -1 "the system code page" and -2 another name for 8.
//!
//! Which code pages reach the fonts:
//! - Every font is created by the font acquisition path, which sets its code page once to the font system's default. That default is the current framework code page, which is 8.
//! - Setting the default code page on the font system is never called.
//! - Fonts only ever see code page 8 (and 16 internally, while measuring or drawing the UTF-16 they converted to, switching back afterwards). A font created directly through the class factory keeps the constructor's 0; the game never does that.
//! - The `Window` controls call these helpers with their own code page, set from the current framework code page (text edit, line input and ticker), or with -2; the IME converts from 16. The MBCS code pages (874, 932, 936, 949, 950, ...) only appear in language-to-character-set lookup and in string conversions of advisor and tutorial text from 1252, none of which feeds a font.
//!
//! `ConvertStringEncoding` towards UTF-16 handles ASCII-only text (any code page), 0, 8 and 28591 (ISO Latin 1), and returns 0 for any other code page, leaving the output length as the caller set it. `GetCharLength` knows the lead bytes of 932, 936, 949 and 950. This module implements all of that so unsupported code pages behave as they do in the game.

/// Code page 0.
use framework::cast::*;
pub const CP_ANSI: i32 = 0;
/// Code page 8 (UTF-8).
pub const CP_UTF8: i32 = 8;
/// Code page 16 (UTF-16).
pub const CP_UTF16: i32 = 16;
/// Code page 28591 (ISO 8859-1), the one `ConvertStringEncoding` hands to
/// CoreFoundation.
pub const CP_LATIN1: i32 = 28591;
/// The system code page (`GetCurrentSystemCodePage`).
pub const CP_SYSTEM: i32 = -1;
/// Another name for code page 8.
pub const CP_UTF8_ALIAS: i32 = -2;

/// `GetCurrentSystemCodePage`: `atoi` of what follows the '.' in
/// `setlocale(LC_ALL`, NULL) (or `setlocale(LC_ALL`, "") when that is "C"),
/// computed once. macOS locale names never end in a number ("C",
/// "en_US.UTF-8"), so this is 0 on the Mac.
pub fn current_system_code_page() -> i32 {
    0
}

/// `GetCurrentFrameworkCodePage`: `movl $8, %eax`.
pub fn current_framework_code_page() -> i32 {
    CP_UTF8
}

/// The byte `p[i]`, 0 past the end of the slice (the original reads on into
/// whatever memory follows the caller's text).
fn byte(p: &[u8], i: usize) -> u8 {
    p.get(i).copied().unwrap_or(0)
}

/// Code page 16 unit `i` of `p` (little-endian byte pairs), 0 past the end.
fn unit(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([byte(p, 2 * i), byte(p, 2 * i + 1)])
}

/// ConvertStringEncoding(src, len, from, dst, dstLen, 16): converts `len`
/// source units to UTF-16. `dst_len` is the capacity in, the units written
/// out (except where noted); `dst` must hold at least that many units. The
/// return value is the number of source units consumed.
///
/// - `from` -1 is `GetCurrentSystemCodePage()` and -2 is 8. A source other
///   than 16 whose `len` bytes are all below 0x80 is taken as code page 0.
/// - 16 (and anything taken as 16) is copied: min(len, `dst_len`) units.
/// - 0 widens min(len, `dst_len`) bytes.
/// - 8 decodes UTF-8 (see [`utf8_to_utf16`]).
/// - 28591 goes through CoreFoundation (ISO Latin 1 to kCFStringEncodingUnicode):
///   it returns `len`, leaves `dst_len` alone, writes min(2 * len, `dst_len`)
///   bytes' worth of whole units and then a 0 at unit index "bytes
///   written", which is one past the capacity when that was reached.
/// - Any other code page returns 0 and leaves `dst_len` alone.
pub fn convert_to_utf16(src: &[u8], len: u32, from: i32, dst: &mut [u16], dst_len: &mut u32) -> u32 {
    if len == 0 {
        *dst_len = 0;
        return 0;
    }
    let from = match from {
        CP_SYSTEM => current_system_code_page(),
        CP_UTF8_ALIAS => CP_UTF8,
        c => c,
    };
    let eff = if from == CP_UTF16 {
        CP_UTF16
    } else if (0..len as usize).any(|i| byte(src, i) >= 0x80) {
        from
    } else {
        CP_ANSI
    };
    let cap = (*dst_len as usize).min(dst.len());
    match eff {
        CP_UTF16 => {
            // Same encoding: a memcpy of min(len, dstLen) units.
            let n = len.min(*dst_len);
            for (i, d) in dst.iter_mut().enumerate().take((n as usize).min(cap)) {
                *d = unit(src, i);
            }
            *dst_len = n;
            n
        }
        CP_UTF8 => {
            let (consumed, written) = utf8_to_utf16(src, len, &mut dst[..cap]);
            *dst_len = written;
            consumed
        }
        CP_ANSI => {
            let n = len.min(*dst_len);
            for (i, d) in dst.iter_mut().enumerate().take((n as usize).min(cap)) {
                *d = u16::from(byte(src, i));
            }
            *dst_len = n;
            n
        }
        CP_LATIN1 => {
            // CFStringGetBytes(kCFStringEncodingUnicode) needs 2 * len bytes;
            // the original clamps that byte count with the unit capacity.
            let bytes = (2 * u64::from(len)).min(u64::from(*dst_len)).wrap::<usize>();
            let units = bytes / 2;
            for (i, d) in dst.iter_mut().enumerate().take(units) {
                *d = u16::from(byte(src, i));
            }
            // `movw $0, (dst, usedBufLen, 2)`: usedBufLen is in bytes.
            if let Some(d) = dst.get_mut(units * 2) {
                *d = 0;
            }
            len
        }
        _ => 0,
    }
}

/// The UTF-8 branch of `ConvertStringEncoding`: stops at the first invalid
/// or truncated sequence (checked against `len`) or when `dst` is full;
/// returns (bytes consumed, units written). Sequences of 3 to 6 bytes keep
/// the low 16 bits of a value built from the last three bytes (`b << 12 |
/// ...` with the byte before the last two taken whole), so there are no
/// surrogates.
fn utf8_to_utf16(src: &[u8], len: u32, dst: &mut [u16]) -> (u32, u32) {
    if dst.is_empty() {
        return (0, 0);
    }
    let end = len as usize;
    let b = |i: usize| byte(src, i);
    let cont = |c: u8| (0x80..=0xBF).contains(&c);
    let mut i = 0usize;
    let mut o = 0usize;
    loop {
        let c = b(i);
        let left = end - i;
        let (v, n): (u32, usize) = if c < 0x80 {
            (u32::from(c), 1)
        } else if c < 0xC2 {
            break;
        } else if c <= 0xDF {
            if left < 2 || !cont(b(i + 1)) {
                break;
            }
            (u32::from(c & 0x1F) << 6 | u32::from(b(i + 1) ^ 0x80), 2)
        } else if c <= 0xEF {
            if left < 3 || !cont(b(i + 1)) || !cont(b(i + 2)) || (c <= 0xE0 && b(i + 1) < 0xA0) {
                break;
            }
            (u32::from(c) << 12 | u32::from(b(i + 1) ^ 0x80) << 6 | u32::from(b(i + 2) ^ 0x80), 3)
        } else if c <= 0xF7 {
            if left < 4 || !(1..4).all(|k| cont(b(i + k))) || (c <= 0xF0 && b(i + 1) < 0x90) {
                break;
            }
            (u32::from(b(i + 1)) << 12 | u32::from(b(i + 2) ^ 0x80) << 6 | u32::from(b(i + 3) ^ 0x80), 4)
        } else if c <= 0xFB {
            if left < 5 || !(1..5).all(|k| cont(b(i + k))) || (c <= 0xF8 && b(i + 1) < 0x88) {
                break;
            }
            (u32::from(b(i + 2)) << 12 | u32::from(b(i + 3) ^ 0x80) << 6 | u32::from(b(i + 4) ^ 0x80), 5)
        } else if c <= 0xFD {
            if left < 6 || !(1..6).all(|k| cont(b(i + k))) || (c <= 0xFC && b(i + 1) < 0x84) {
                break;
            }
            (u32::from(b(i + 3)) << 12 | u32::from(b(i + 4) ^ 0x80) << 6 | u32::from(b(i + 5) ^ 0x80), 6)
        } else {
            break;
        };
        dst[o] = v.trunc::<u16>();
        o += 1;
        i += n;
        if o >= dst.len() || i >= end {
            break;
        }
    }
    (i.trunc::<u32>(), o.trunc::<u32>())
}

/// MBCSIsLeadByte(char c, int codePage): 932 0x81..=0x9F and 0xE0..=0xFC,
/// 936 0xA1..=0xFC, 949 0xB0..=0xC8, 950 0x81..=0xFE; false for every
/// other code page.
pub fn mbcs_is_lead_byte(c: u8, cp: i32) -> bool {
    match cp {
        932 => (0x81..=0x9F).contains(&c) || (0xE0..=0xFC).contains(&c),
        936 => (0xA1..=0xFC).contains(&c),
        949 => (0xB0..=0xC8).contains(&c),
        950 => (0x81..=0xFE).contains(&c),
        _ => false,
    }
}

/// GetCharLength(p, len, codePage): the units the character at `p` takes.
/// 0 for an empty string; 1 for code pages 0 and 16 (and the system code
/// page, 0); in code page 8 (and -2) the length a lead byte 0xC0..=0xFD
/// announces when it is followed by a continuation byte, otherwise 1 (the
/// following bytes are not checked); 2 for an MBCS lead byte, otherwise 1.
// The UTF-8 length ranges are cumulative upper bounds, so the arms overlap by design.
#[allow(clippy::match_overlapping_arm)]
pub fn char_length(p: &[u8], len: u32, cp: i32) -> u32 {
    if len == 0 {
        return 0;
    }
    let cp = match cp {
        CP_SYSTEM => current_system_code_page(),
        CP_UTF8_ALIAS => CP_UTF8,
        c => c,
    };
    if (cp | 0x10) == 16 {
        return 1;
    }
    let c = byte(p, 0);
    if cp != CP_UTF8 {
        return 1 + u32::from(mbcs_is_lead_byte(c, cp));
    }
    let c1 = byte(p, 1);
    if c < 0x80 || c.wrapping_add(0x40) > 0x3D || !(0x80..=0xBF).contains(&c1) {
        return 1;
    }
    match c {
        ..0xE0 => 2,
        ..0xF0 => 3,
        ..0xF8 => 4,
        ..0xFC => 5,
        _ => 6,
    }
}

/// `UTF16IsThaiChar`: the Thai block, 0x0E00..=0x0E7F.
pub fn utf16_is_thai_char(c: u32) -> bool {
    (c & 0xFFFF_FF80) == 0x0E00
}

/// `UTF16IsThaiDecorationChar`: the set the original builds on first use
/// (MAI HAN-AKAT, the upper and lower vowels 0x0E34..=0x0E3A, MAITAIKHU,
/// the tone marks, THANTHAKHAT, NIKHAHIT, YAMAKKAN).
pub fn utf16_is_thai_decoration_char(c: u32) -> bool {
    matches!(c, 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E)
}

/// `UTF16GetThaiCharType`: the class of a Thai character, from the
/// `unordered_map`<unsigned short, signed char> the original fills on first
/// use (0 outside the Thai block and for its unassigned code points).
/// 1 consonants, 2 leading vowels, 3 following vowels, 4 LAKKHANGYAO,
/// 5 RU / LU, 6..=8 SARA U, SARA UU, PHINTHU, 9 tone marks, 10 THANTHAKHAT
/// and NIKHAHIT, 11 MAITAIKHU, 12 YAMAKKAN, 13 SARA I, 14 MAI HAN-AKAT and
/// SARA UE, 15 SARA II and SARA UEE, 16 digits, 17 signs.
pub fn utf16_get_thai_char_type(c: u32) -> i32 {
    if !utf16_is_thai_char(c) {
        return 0;
    }
    match c {
        0x0E24 | 0x0E26 => 5,
        0x0E01..=0x0E2E => 1,
        0x0E30 | 0x0E32 | 0x0E33 => 3,
        0x0E31 | 0x0E36 => 14,
        0x0E34 => 13,
        0x0E35 | 0x0E37 => 15,
        0x0E38 => 6,
        0x0E39 => 7,
        0x0E3A => 8,
        0x0E40..=0x0E44 => 2,
        0x0E45 => 4,
        0x0E47 => 11,
        0x0E48..=0x0E4B => 9,
        0x0E4C | 0x0E4D => 10,
        0x0E4E => 12,
        0x0E50..=0x0E59 => 16,
        0x0E2F | 0x0E3F | 0x0E46 | 0x0E4F | 0x0E5A | 0x0E5B => 17,
        _ => 0,
    }
}

/// UTF16ThaiCharGroupLength(p, len): the units of the cluster at `p`: the
/// character, up to two decorations after it, and a SARA AM after those.
/// With `len` 3 and two decorations the original reads `p[3]` (past
/// `len`); `at` answers that read like any other.
pub fn utf16_thai_char_group_length(at: impl Fn(usize) -> u16, len: u32) -> u32 {
    match len {
        0 => return 0,
        1 => return 1,
        _ => {}
    }
    let c1 = u32::from(at(1));
    if c1 == 0x0E33 {
        return 2;
    }
    if !utf16_is_thai_decoration_char(c1) {
        return 1;
    }
    if len < 3 {
        return 2;
    }
    let c2 = u32::from(at(2));
    if c2 == 0x0E33 {
        return 3;
    }
    if !utf16_is_thai_decoration_char(c2) {
        return 2;
    }
    3 + u32::from(at(3) == 0x0E33)
}

/// GetComposedCharLength(p, len, codePage): `GetCharLength`, except that a
/// Thai cluster counts as one character: in code page 16 when the first
/// unit is Thai, in code page 8 when the first (up to) three UTF-16 units
/// of the next `len` bytes start with a Thai character (the cluster length
/// in units is then turned back into bytes with `GetCharLength`).
pub fn composed_char_length(p: &[u8], len: u32, cp: i32) -> u32 {
    if len == 0 {
        return 0;
    }
    if cp == CP_UTF16 {
        if (unit(p, 0) & 0xFF80) != 0x0E00 {
            return 1;
        }
        return utf16_thai_char_group_length(|i| unit(p, i), len);
    }
    if cp == CP_UTF8 {
        if byte(p, 0) < 0x80 {
            return 1;
        }
        let mut u = [0u16; 3];
        let mut n = 3u32;
        if convert_to_utf16(p, len, CP_UTF8, &mut u, &mut n) != 0 && (u[0] & 0xFF80) == 0x0E00 {
            let groups = utf16_thai_char_group_length(|i| u.get(i).copied().unwrap_or(0), n);
            let mut total = 0u32;
            let mut at = 0usize;
            for _ in 0..groups {
                let l = char_length(p.get(at..).unwrap_or(&[]), 0x3FFF_FFFF, CP_UTF8);
                total += l;
                at += l as usize;
            }
            return total;
        }
    }
    char_length(p, len, cp)
}

/// LengthFromGlyphCount(p, count, codePage): the units `count` characters
/// take (`GetCharLength` over and over, with no end check).
pub fn length_from_glyph_count(p: &[u8], count: u32, cp: i32) -> u32 {
    let cp = match cp {
        CP_SYSTEM => current_system_code_page(),
        CP_UTF8_ALIAS => CP_UTF8,
        c => c,
    };
    let unit_size = if cp == CP_UTF16 { 2 } else { 1 };
    let mut total = 0u32;
    let mut at = 0usize;
    for _ in 0..count {
        let l = char_length(p.get(at..).unwrap_or(&[]), 0x3FFF_FFFF, cp);
        total = total.wrapping_add(l);
        at += l as usize * unit_size;
    }
    total
}

/// `UTF16IsAllowedToBeginLine`'s tables (pJapanese..., pSimplifiedChinese...,
/// pTraditionalChinese..., pKorean..., pUniversalUnicodeBeginTable): all
/// five go into one set of characters that may not begin a line.
const BEGIN_JAPANESE: [u16; 73] = [
    0x00b0, 0x2019, 0x201d, 0x2030, 0x2032, 0x2033, 0x2103, 0x3001, 0x3002, 0x3005, 0x3009, 0x300b, 0x300d, 0x300f,
    0x3011, 0x3015, 0x3041, 0x3043, 0x3045, 0x3047, 0x3049, 0x3063, 0x3083, 0x3085, 0x3087, 0x308e, 0x309b, 0x309c,
    0x309d, 0x309e, 0x30a1, 0x30a3, 0x30a5, 0x30a7, 0x30a9, 0x30c3, 0x30e3, 0x30e5, 0x30e7, 0x30ee, 0x30f5, 0x30f6,
    0x30fb, 0x30fc, 0x30fd, 0x30fe, 0xff01, 0xff05, 0xff09, 0xff0c, 0xff0e, 0xff1a, 0xff1b, 0xff1f, 0xff3d, 0xff5d,
    0xff61, 0xff63, 0xff64, 0xff65, 0xff67, 0xff68, 0xff69, 0xff6a, 0xff6b, 0xff6c, 0xff6d, 0xff6e, 0xff6f, 0xff70,
    0xff9e, 0xff9f, 0xffe0,
];
const BEGIN_SIMPLIFIED_CHINESE: [u16; 33] = [
    0x3001, 0x3002, 0x00b7, 0x02c9, 0x02c7, 0x00a8, 0x3003, 0x3005, 0x2016, 0x2026, 0x2019, 0x201d, 0x3015, 0x3009,
    0x300b, 0x300d, 0x300f, 0x3017, 0x3011, 0x2236, 0xff01, 0xff02, 0xff07, 0xff09, 0xff0c, 0xff0e, 0xff1a, 0xff1b,
    0xff1f, 0xff3d, 0xff40, 0xff5c, 0x2015,
];
const BEGIN_TRADITIONAL_CHINESE: [u16; 144] = [
    0xff5e, 0xfe4b, 0xfe34, 0xfe6b, 0xff12, 0xfe5f, 0xff13, 0xff04, 0xfe69, 0x222b, 0xfe6a, 0xff15, 0xfe3f, 0xfe3d,
    0x039b, 0x2566, 0x252c, 0x2565, 0xff16, 0xfe60, 0xff17, 0x203b, 0x2606, 0xff18, 0xff08, 0xfe35, 0x25cb, 0x25cf,
    0xff19, 0xff09, 0xfe36, 0xff10, 0x02cd, 0xfe62, 0x2640, 0x2642, 0x2295, 0x00b1, 0x253c, 0x256a, 0x256c, 0x256a,
    0x256b, 0xfe31, 0xfe33, 0x2502, 0x2551, 0x2595, 0xff01, 0xff20, 0xff03, 0xff04, 0xff05, 0x2191, 0xff06, 0xff0a,
    0xfe59, 0xfe5a, 0xff3f, 0xff0b, 0x2225, 0xff5b, 0xfe37, 0xfe5b, 0xff5d, 0xfe38, 0xfe5c, 0x201c, 0x201d, 0x301d,
    0x3003, 0xff1b, 0xfe54, 0x3124, 0xff0c, 0xfe50, 0x3001, 0xfe51, 0x311d, 0xff1c, 0xfe64, 0x3008, 0x2266, 0x2190,
    0x2220, 0x300a, 0xfe3d, 0xfe3f, 0x2196, 0x25e3, 0x25e4, 0x0394, 0x250c, 0x256d, 0x2554, 0x2552, 0x2553, 0x256d,
    0x221f, 0x2199, 0x2514, 0x2570, 0x255a, 0x2558, 0x2559, 0x2570, 0xff0e, 0x3002, 0xfe52, 0x2027, 0x00b7, 0x3121,
    0x00f7, 0x2252, 0x2235, 0x2234, 0x2299, 0x2026, 0x2025, 0xff1e, 0xfe65, 0x3009, 0x2267, 0x2192, 0x300b, 0xfe3e,
    0x2518, 0x256f, 0x255d, 0x255b, 0x255c, 0x2198, 0x2197, 0xfe40, 0x22bf, 0x2524, 0x2561, 0x2563, 0x2561, 0x2562,
    0x25e2, 0x25e5, 0xff1f, 0xfe56,
];
const BEGIN_KOREAN: [u16; 23] = [
    0x3001, 0x3002, 0x00b7, 0x2025, 0x2026, 0x00a8, 0x3003, 0x2019, 0x201d, 0x3015, 0x3009, 0x300b, 0x300d, 0x300f,
    0x3011, 0xff09, 0xff3d, 0xff5d, 0xbca0, 0xc2a4, 0xc774, 0xd2b8, 0xd3f0,
];
const BEGIN_UNIVERSAL: [u16; 10] = [0x0021, 0x0025, 0x0029, 0x002c, 0x002e, 0x003a, 0x003b, 0x003f, 0x005d, 0x007d];

/// `UTF16IsAllowedToEndLine`'s tables, likewise one set.
const END_JAPANESE: [u16; 15] = [
    0x2018, 0x201c, 0x3008, 0x300a, 0x300c, 0x300e, 0x3010, 0x3014, 0xff04, 0xff08, 0xff3b, 0xff5b, 0xff62, 0xffe1,
    0xffe5,
];
const END_SIMPLIFIED_CHINESE: [u16; 11] =
    [0x2018, 0x201c, 0x3014, 0x3008, 0x300a, 0x300c, 0x300e, 0x3016, 0x3010, 0xff08, 0xff3a];
const END_TRADITIONAL_CHINESE: [u16; 6] = [0xfe5b, 0xfe5d, 0x2018, 0x201c, 0x301d, 0x2035];
const END_KOREAN: [u16; 11] = [0x2018, 0x201c, 0x3014, 0x3008, 0x300a, 0x300c, 0x300e, 0x3010, 0xff08, 0xff3b, 0xff5b];
const END_UNIVERSAL: [u16; 7] = [0x0024, 0x0028, 0x005b, 0x005c, 0x007b, 0x00a3, 0x00a5];

/// UTF16IsAllowedToBeginLine(c): when bits 8..15 of `c` are clear (`testb
/// %bh`), a fixed rule on the whole value (0xA8, 0xB0, 0xB1, 0xB7 and 0xF7
/// may not begin a line); otherwise `c` as 16 bits must not be in the
/// tables' set. The tables' ASCII entries never matter.
pub fn utf16_is_allowed_to_begin_line(c: u32) -> bool {
    if (c >> 8).trailing_zeros() >= 8 {
        return !matches!(c, 0xA8 | 0xB0 | 0xB1 | 0xB7 | 0xF7);
    }
    let c = c.trunc::<u16>();
    ![&BEGIN_JAPANESE[..], &BEGIN_SIMPLIFIED_CHINESE, &BEGIN_TRADITIONAL_CHINESE, &BEGIN_KOREAN, &BEGIN_UNIVERSAL]
        .iter()
        .any(|t| t.contains(&c))
}

/// UTF16IsAllowedToEndLine(c): as [`utf16_is_allowed_to_begin_line`] with
/// the end tables; the fixed rule rejects '$', '(', '[', '\\', '{', '£'
/// and '¥'.
pub fn utf16_is_allowed_to_end_line(c: u32) -> bool {
    if (c >> 8).trailing_zeros() >= 8 {
        return !matches!(c, 0x24 | 0x28 | 0x5B | 0x5C | 0x7B | 0xA3 | 0xA5);
    }
    let c = c.trunc::<u16>();
    ![&END_JAPANESE[..], &END_SIMPLIFIED_CHINESE, &END_TRADITIONAL_CHINESE, &END_KOREAN, &END_UNIVERSAL]
        .iter()
        .any(|t| t.contains(&c))
}

/// `IsCharWordBreaking` (static in XGlobal): below 0x100, space, '-' and
/// the control characters other than LF and CR (the set's 0x82 never
/// matters); otherwise the set the original builds on first use: the
/// spaces 0x2002..=0x200B, the dashes 0x2010 and 0x2012..=0x2015,
/// OVERLINE, IDEOGRAPHIC SPACE, WAVE DASH and three small-form dashes.
pub fn is_char_word_breaking(c: u16) -> bool {
    if c < 0x100 {
        return c == 0x20 || c == 0x2D || (c < 0x20 && c != 0x0A && c != 0x0D);
    }
    matches!(c, 0x2002..=0x200B | 0x2010 | 0x2012..=0x2015 | 0x203E | 0x3000 | 0x301C | 0xFE31 | 0xFE32 | 0xFE58)
}

/// The line break characters `UTF16GetWord` stops at: LF, CR, NEL and the
/// line / paragraph separators (the 0x2028 test is a signed one on the
/// sign-extended unit, which comes to the same).
fn is_newline(c: u16) -> bool {
    matches!(c, 0x0A | 0x0D | 0x85 | 0x2028 | 0x2029)
}

/// The ranges `UTF16GetWord` treats as ideographic (every character a word):
/// 0xFE30..=0xFE4F, 0x2E80..=0xE000, 0xF900..=0xFAFF, 0xFF10..=0xFFEE.
fn is_cjk(c: u16) -> bool {
    let c = u32::from(c);
    c.wrapping_sub(0xFE30) < 0x20
        || c.wrapping_sub(0x2E80) < 0xB181
        || c.wrapping_sub(0xF900) < 0x200
        || c.wrapping_sub(0xFF10) < 0xDF
}

/// UTF16GetWord(p, len): the units of the word at `p`: at least one; it
/// stops before a line break (or after one that starts it), and, where a
/// line may break between two characters (`UTF16IsAllowedToEndLine` of the
/// first and `UTF16IsAllowedToBeginLine` of the second), after a run of
/// breaking characters (so a word keeps its trailing spaces) or around
/// an ideographic character. MAIYAMOK (0x0E46) ends a word.
pub fn utf16_get_word(at: impl Fn(usize) -> u16, len: u32) -> u32 {
    if len == 0 {
        return 0;
    }
    let c0 = at(0);
    let mut end_ok_prev = utf16_is_allowed_to_end_line(u32::from(c0));
    let mut newline_prev = is_newline(c0);
    let mut breaking_prev = is_char_word_breaking(c0);
    let mut cjk_prev = is_cjk(c0);
    if c0 == 0x0E46 || len < 2 {
        return 1;
    }
    let mut n = 1u32;
    for i in 1..len as usize {
        let c = at(i);
        let begin_ok = utf16_is_allowed_to_begin_line(u32::from(c));
        let end_ok = utf16_is_allowed_to_end_line(u32::from(c));
        let newline = is_newline(c);
        let breaking = is_char_word_breaking(c);
        let cjk = is_cjk(c);
        if newline_prev || newline {
            return n;
        }
        if end_ok_prev && begin_ok && ((breaking_prev && !breaking) || cjk_prev || cjk) {
            return n;
        }
        n += 1;
        if c == 0x0E46 {
            return n;
        }
        newline_prev = false;
        end_ok_prev = end_ok;
        breaking_prev = breaking;
        cjk_prev = cjk;
    }
    n
}

/// UTF-16 text as the little-endian bytes the FontInterface methods take for
/// code page 16.
pub fn utf16_bytes(s: &[u16]) -> Vec<u8> {
    s.iter().flat_map(|u| u.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests;
