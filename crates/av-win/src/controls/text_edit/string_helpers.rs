//! String helpers for the text edit: character lengths in a code page, glyph counts, the UTF-8 to UTF-16 branch of `ConvertStringEncoding`, and the Thai cluster tables (`UTF16IsThaiDecorationChar`, `UTF16GetThaiCharType`, `UTF16GetThaiCharLevel`).
//! Pointer arithmetic is expressed with slices: `text` is the bytes from the pointer onward, and the "previous" helpers take the whole buffer plus the byte offset of the pointer. Bytes past the end of the data, which the length arguments do not guard, read as 0.
//! `GetCharLength`, `MBCSIsLeadByte` and the code page getters live in [`crate::controls::text_ticker`].

pub use crate::controls::text_ticker::{
    get_char_length, get_current_framework_code_page, get_current_system_code_page, mbcs_is_lead_byte,
};
use framework::cast::*;

/// Code page 0 (single bytes).
pub const CP_ANSI: i32 = 0;
/// Code page 8 (UTF-8): what `GetCurrentFrameworkCodePage` returns on the Mac.
pub const CP_UTF8: i32 = 8;
/// Code page 16 (UTF-16, native order).
pub const CP_UTF16: i32 = 16;
/// The length argument `GetComposedCharLength` / `LengthFromGlyphCount` pass to
/// `GetCharLength` (`movl $0x3fffffff, %esi`).
pub const UNBOUNDED_LEN: u32 = 0x3FFF_FFFF;

fn byte(text: &[u8], i: usize) -> u8 {
    text.get(i).copied().unwrap_or(0)
}

fn unit(units: &[u16], i: usize) -> u16 {
    units.get(i).copied().unwrap_or(0)
}

/// IsLeadByte(char, int codePage): UTF-8 lead bytes 0xC0..0xFD for code
/// pages 8 and -2; `MBCSIsLeadByte` for code pages >= 100; false otherwise.
pub fn is_lead_byte(c: i8, code_page: i32) -> bool {
    let mut cp = code_page;
    if cp == -1 {
        cp = get_current_system_code_page();
    } else if cp == -2 {
        return (c.cast_unsigned()).wrapping_add(64) < 62;
    }
    if cp == CP_UTF8 {
        return (c.cast_unsigned()).wrapping_add(64) < 62;
    }
    if cp >= 100 {
        return mbcs_is_lead_byte(c.cast_unsigned(), cp);
    }
    false
}

/// UTF8GetFollowByteCount(unsigned char): 0 for ASCII and stray bytes, 1
/// for 0xC2..0xDF, 2/3/4/5 for 0xE0/0xF0/0xF8/0xFC lead bytes.
pub fn utf8_get_follow_byte_count(c: u8) -> u32 {
    if c < 129 {
        return 0;
    }
    if c.wrapping_add(62) < 30 {
        return 1;
    }
    if c & 0xF0 == 0xE0 {
        return 2;
    }
    if c & 0xF8 == 0xF0 {
        return 3;
    }
    if c & 0xFC == 0xF8 {
        return 4;
    }
    u32::from((c & 0xFE) == 0xFC) * 5
}

/// GetFollowByteCount(char, int codePage)
pub fn get_follow_byte_count(c: i8, code_page: i32) -> u32 {
    let mut cp = code_page;
    if cp == -1 {
        cp = get_current_system_code_page();
    } else if cp == -2 {
        return utf8_get_follow_byte_count(c.cast_unsigned());
    }
    if cp == CP_UTF8 {
        return utf8_get_follow_byte_count(c.cast_unsigned());
    }
    if cp >= 100 {
        return u32::from(mbcs_is_lead_byte(c.cast_unsigned(), cp));
    }
    0
}

/// GetPreviousCharLength(const void* p, unsigned len, int codePage): the
/// length of the character that ends at `buf[end]`; `len` bytes are before
/// it. UTF-8: back over continuation bytes; when all `len` bytes are
/// continuation bytes the original returns `len + 1`. MBCS: walks the `len`
/// bytes from the start, 2 when the last pair is lead + trail.
pub fn get_previous_char_length(buf: &[u8], end: usize, len: u32, code_page: i32) -> u32 {
    if len == 0 {
        return 0;
    }
    let mut cp = code_page;
    if cp != -2 {
        if cp == -1 {
            cp = get_current_system_code_page();
        }
        if cp | 0x10 == 0x10 {
            return 1;
        }
    }
    if cp == -2 || cp == CP_UTF8 {
        let mut i: u32 = 0;
        loop {
            let n = i + 1;
            let b = byte(buf, end.wrapping_sub(n as usize));
            if (b.cast_signed()) >= 0 || b > 0xBF {
                return n;
            }
            i += 1;
            if i == len {
                return i + 1;
            }
        }
    }
    let mut state: u32 = 0;
    let start = end.wrapping_sub(len as usize);
    for k in 0..len as usize {
        if state == 1 {
            state = 2;
        } else {
            state = u32::from(mbcs_is_lead_byte(byte(buf, start.wrapping_add(k)), cp));
        }
    }
    if state == 2 { 2 } else { 1 }
}

/// GetGlyphCountFromString(const void*, unsigned len, int codePage): the
/// number of characters in `len` units.
pub fn get_glyph_count_from_string(text: &[u8], len: u32, code_page: i32) -> u32 {
    if len == 0 {
        return 0;
    }
    let mut cp = code_page;
    if cp != -2 {
        if cp == -1 {
            cp = get_current_system_code_page();
        }
        if cp | 0x10 == 0x10 {
            return len;
        }
        if cp != CP_UTF8 {
            let mut i = 0usize;
            let mut n = 0u32;
            loop {
                if mbcs_is_lead_byte(byte(text, i), cp) {
                    i += 1;
                }
                i += 1;
                n += 1;
                if i >= len as usize {
                    return n;
                }
            }
        }
    }
    let mut n = 0u32;
    for i in 0..len as usize {
        let b = byte(text, i);
        n += u32::from(!(128..=191).contains(&b));
    }
    n
}

/// LengthFromGlyphCount(const void*, unsigned count, int codePage): the
/// units `count` characters take (`GetCharLength` with an unbounded length,
/// UTF-16 steps two bytes per unit).
pub fn length_from_glyph_count(text: &[u8], count: u32, code_page: i32) -> u32 {
    let cp = match code_page {
        -2 => CP_UTF8,
        -1 => get_current_system_code_page(),
        c => c,
    };
    if count == 0 {
        return 0;
    }
    let step = if cp == CP_UTF16 { 2 } else { 1 };
    let mut at = 0usize;
    let mut total = 0u32;
    for _ in 0..count {
        let n = get_char_length(text.get(at..).unwrap_or(&[]), UNBOUNDED_LEN, cp);
        total = total.wrapping_add(n);
        at = at.wrapping_add(n as usize * step);
    }
    total
}

/// The UTF-8 to UTF-16 loop of `ConvertStringEncoding`: stops at the first
/// invalid or truncated sequence; 3- to 6-byte sequences keep the low 16
/// bits of the value they build. Returns (bytes consumed, units written).
fn utf8_to_utf16(src: &[u8], len: u32, dst: &mut [u16]) -> (u32, u32) {
    let end = len as usize;
    let cap = dst.len();
    if cap == 0 {
        return (0, 0);
    }
    let b = |i: usize| byte(src, i);
    let cont = |v: u8| (v.cast_signed()) <= -65;
    let mut i = 0usize;
    let mut o = 0usize;
    loop {
        let c = b(i);
        let left = end - i;
        let (v, n): (u32, usize) = if (c.cast_signed()) >= 0 {
            (u32::from(c), 1)
        } else if c < 194 {
            break;
        } else if c <= 223 {
            if left < 2 {
                break;
            }
            let t = b(i + 1) ^ 0x80;
            if t > 63 {
                break;
            }
            (((u32::from(c)) & 0xFF1F) << 6 | u32::from(t), 2)
        } else if c <= 239 {
            if left < 3 || !cont(b(i + 1)) || !cont(b(i + 2)) || !(c > 224 || b(i + 1) >= 160) {
                break;
            }
            ((u32::from(c)) << 12 | (u32::from(b(i + 1) ^ 0x80)) << 6 | u32::from(b(i + 2) ^ 0x80), 3)
        } else if c <= 247 {
            if left < 4 || !cont(b(i + 1)) || !cont(b(i + 2)) || !cont(b(i + 3)) || !(c > 240 || b(i + 1) >= 144) {
                break;
            }
            ((u32::from(b(i + 1))) << 12 | (u32::from(b(i + 2) ^ 0x80)) << 6 | u32::from(b(i + 3) ^ 0x80), 4)
        } else if c <= 251 {
            if left < 5
                || !cont(b(i + 1))
                || !cont(b(i + 2))
                || !cont(b(i + 3))
                || !cont(b(i + 4))
                || !(c > 248 || b(i + 1) >= 136)
            {
                break;
            }
            ((u32::from(b(i + 2))) << 12 | (u32::from(b(i + 3) ^ 0x80)) << 6 | u32::from(b(i + 4) ^ 0x80), 5)
        } else if c <= 253 {
            if left < 6
                || !cont(b(i + 1))
                || !cont(b(i + 2))
                || !cont(b(i + 3))
                || !cont(b(i + 4))
                || !cont(b(i + 5))
                || !(c > 252 || b(i + 1) >= 132)
            {
                break;
            }
            ((u32::from(b(i + 3))) << 12 | (u32::from(b(i + 4) ^ 0x80)) << 6 | u32::from(b(i + 5) ^ 0x80), 6)
        } else {
            break;
        };
        dst[o] = v.trunc::<u16>();
        i += n;
        o += 1;
        if o >= cap || i >= end {
            break;
        }
    }
    (i.trunc::<u32>(), o.trunc::<u32>())
}

/// Converts `len` units of `src` from code page `from` into `dst`, which holds `dst.len()` units. Returns the status value and the number of units written.
/// Code page -2 means 8 and -1 means the system code page. Text with no byte >= 0x80 is treated as code page 0. Code page 16 is copied, 0 is widened, and 8 is decoded.
/// Of the other code pages only 28591 is converted, via CoreFoundation, which is not implemented in this crate. All other code pages return 0 and leave `dst` untouched. The text edit only passes 0, 8 and 16, since the framework code page is 8.
pub fn convert_string_encoding_to_utf16(src: &[u8], len: u32, from: i32, dst: &mut [u16]) -> (u32, u32) {
    if len == 0 {
        return (0, 0);
    }
    let mut from = match from {
        -2 => CP_UTF8,
        -1 => get_current_system_code_page(),
        c => c,
    };
    if from != CP_UTF16 && (0..len as usize).all(|i| (byte(src, i).cast_signed()) >= 0) {
        from = CP_ANSI;
    }
    let cap = dst.len().trunc::<u32>();
    if from == CP_UTF16 {
        let n = len.min(cap);
        for (i, d) in dst.iter_mut().enumerate().take(n as usize) {
            *d = u16::from_le_bytes([byte(src, 2 * i), byte(src, 2 * i + 1)]);
        }
        return (n, n);
    }
    if from == CP_UTF8 {
        return utf8_to_utf16(src, len, dst);
    }
    if from != CP_ANSI {
        // Only code page 28591 is converted (via CoreFoundation); every other code page returns 0.
        return (0, 0);
    }
    let n = len.min(cap);
    for (i, d) in dst.iter_mut().enumerate().take(n as usize) {
        *d = u16::from(byte(src, i));
    }
    (n, n)
}

/// UTF16IsThaiChar(unsigned)
pub fn utf16_is_thai_char(c: u32) -> bool {
    c & 0xFFFF_FF80 == 0x0E00
}

/// UTF16IsThaiDecorationChar(unsigned): 0x0E31, 0x0E34..0x0E3A,
/// 0x0E47..0x0E4E (the function-static `unordered_set` the binary builds:
/// E38 E39 E3A, E48..E4B, E4C E4D E47 E4E E34 E31 E36 E35 E37), with the
/// range check `c - 0xE31 <= 0x1D` first.
pub fn utf16_is_thai_decoration_char(c: u32) -> bool {
    if c.wrapping_sub(0x0E31) > 0x1D {
        return false;
    }
    matches!(c, 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E)
}

/// UTF16ThaiCharGroupLength(const unsigned short*, unsigned len): how many
/// units form the cluster at `units[0]` (a base, up to two decorations, and
/// a trailing SARA AM 0x0E33).
pub fn utf16_thai_char_group_length(units: &[u16], len: u32) -> u32 {
    if len == 0 {
        return 0;
    }
    if len == 1 {
        return 1;
    }
    let u1 = u32::from(unit(units, 1));
    if u1 == 0x0E33 {
        return 2;
    }
    if !utf16_is_thai_decoration_char(u1) {
        return 1;
    }
    if len < 3 {
        return 2;
    }
    let u2 = u32::from(unit(units, 2));
    if u2 == 0x0E33 {
        return 3;
    }
    if !utf16_is_thai_decoration_char(u2) {
        return 2;
    }
    if u32::from(unit(units, 3)) == 0x0E33 { 4 } else { 3 }
}

/// UTF16GetThaiCharType(unsigned): the function-static
/// `unordered_map`<unsigned short, char> the binary builds (insertion order,
/// first insertion of a key wins); 0 outside 0x0E00..0x0E7F or for codes
/// not in the map.
pub fn utf16_get_thai_char_type(c: u32) -> i32 {
    if c & 0xFFFF_FF80 != 0x0E00 {
        return 0;
    }
    match c {
        0x0E01..=0x0E23 | 0x0E25 | 0x0E27..=0x0E2E => 1,
        0x0E40..=0x0E44 => 2,
        0x0E30 | 0x0E32 | 0x0E33 => 3,
        0x0E45 => 4,
        0x0E24 | 0x0E26 => 5,
        0x0E38 => 6,
        0x0E39 => 7,
        0x0E3A => 8,
        0x0E48..=0x0E4B => 9,
        0x0E4C | 0x0E4D => 10,
        0x0E47 => 11,
        0x0E4E => 12,
        0x0E34 => 13,
        0x0E31 | 0x0E36 => 14,
        0x0E35 | 0x0E37 => 15,
        0x0E50..=0x0E59 => 16,
        0x0E2F | 0x0E3F | 0x0E46 | 0x0E4F | 0x0E5A | 0x0E5B => 17,
        _ => 0,
    }
}

/// Returns the level the mark `c` takes after `prev` in a Thai cluster. Returns 0 when `c` cannot follow `prev`, meaning the composition is invalid. Otherwise returns the level, which is 1 for types above 17. The type-9 lookup table is {3, 0, 0, 0, 0, 3, 3}.
pub fn utf16_get_thai_char_level(c: u32, prev: u32, prevprev: u32) -> i32 {
    const TYPE9: [i32; 7] = [3, 0, 0, 0, 0, 3, 3];
    let t = utf16_get_thai_char_type(c);
    match t {
        0..=5 | 16 | 17 => {
            if c != 0x0E33 {
                return 4;
            }
            let t2 = utf16_get_thai_char_type(prev);
            if (t2 | 8) == 9 { 4 } else { 0 }
        }
        12..=15 => {
            if utf16_get_thai_char_type(prev) == 1 {
                3
            } else {
                0
            }
        }
        6..=8 => {
            if utf16_get_thai_char_type(prev) == 1 {
                5
            } else {
                0
            }
        }
        9..=11 => {
            let t2 = utf16_get_thai_char_type(prev);
            if t == 9 {
                if (t2.cast_unsigned()).wrapping_sub(13) < 3 {
                    return 2;
                }
                if prevprev == 0x0E33 && t2 == 1 {
                    return 2;
                }
                let k = t2.wrapping_sub(1).cast_unsigned();
                if k >= 7 {
                    return 0;
                }
                return TYPE9[k as usize];
            }
            if (t | 1) != 11 {
                return 3;
            }
            if (t2.cast_unsigned()) <= 7 && (0xC2u32 >> t2) & 1 != 0 {
                return 3;
            }
            if (t2.cast_unsigned()).wrapping_sub(13) < 3 { 2 } else { 0 }
        }
        _ => 1,
    }
}

/// GetComposedCharLength(const void*, unsigned len, int codePage): a whole
/// Thai cluster for code pages 8 and 16, else `GetCharLength`. Code page 8
/// converts up to 3 UTF-16 units; `UTF16ThaiCharGroupLength` then reads a
/// fourth unit from the stack slot after the buffer, which holds the unit
/// count (3 or less, never 0x0E33).
pub fn get_composed_char_length(text: &[u8], len: u32, code_page: i32) -> u32 {
    if len == 0 {
        return 0;
    }
    if code_page == CP_UTF16 {
        let u0 = u16::from_le_bytes([byte(text, 0), byte(text, 1)]);
        if u0 & 0xFF80 != 0x0E00 {
            return 1;
        }
        let units: Vec<u16> = (0..4).map(|i| u16::from_le_bytes([byte(text, 2 * i), byte(text, 2 * i + 1)])).collect();
        return utf16_thai_char_group_length(&units, len);
    }
    if code_page == CP_UTF8 {
        if (byte(text, 0).cast_signed()) >= 0 {
            return 1;
        }
        let mut buf = [0u16; 3];
        let (consumed, written) = convert_string_encoding_to_utf16(text, len, CP_UTF8, &mut buf);
        if consumed != 0 && buf[0] & 0xFF80 == 0x0E00 {
            let units = [buf[0], buf[1], buf[2], written.trunc::<u16>()];
            let n = utf16_thai_char_group_length(&units, written);
            let mut total = 0u32;
            let mut at = 0usize;
            for _ in 0..n {
                let l = get_char_length(text.get(at..).unwrap_or(&[]), UNBOUNDED_LEN, CP_UTF8);
                total = total.wrapping_add(l);
                at += l as usize;
            }
            return total;
        }
    }
    get_char_length(text, len, code_page)
}

/// GetPreviousComposedCharLength(const void* p, unsigned len, int codePage):
/// the length of the cluster that ends at `buf[end]`. Code page 8 steps back
/// one character at a time while the character stepped over is a Thai
/// decoration (the UTF-16 slot keeps its previous value when a conversion
/// writes nothing, as the stack slot does).
pub fn get_previous_composed_char_length(buf: &[u8], end: usize, len: u32, code_page: i32) -> u32 {
    if len == 0 {
        return 0;
    }
    if code_page == CP_UTF16 {
        let u = |k: usize| -> u16 {
            let at = end.wrapping_sub(2 * k);
            u16::from_le_bytes([byte(buf, at), byte(buf, at.wrapping_add(1))])
        };
        if (u32::from(u(1))) < 0x80 {
            return 1;
        }
        let mut r14: u32 = 1u32.wrapping_sub(len);
        let mut k = 0usize;
        loop {
            k += 1;
            let deco = utf16_is_thai_decoration_char(u32::from(u(k)));
            if r14 == 0 {
                break;
            }
            r14 = r14.wrapping_add(1);
            if !deco {
                break;
            }
        }
        return k.trunc::<u32>();
    }
    if code_page == CP_UTF8 {
        if (byte(buf, end.wrapping_sub(1)).cast_signed()) >= 0 {
            return 1;
        }
        let mut pos = end;
        let mut remaining = len;
        let mut slot = [0u16; 1];
        loop {
            let n = get_previous_char_length(buf, pos, remaining, CP_UTF8);
            pos = pos.wrapping_sub(n as usize);
            let src = buf.get(pos..).unwrap_or(&[]);
            let _ = convert_string_encoding_to_utf16(src, n, CP_UTF8, &mut slot);
            let deco = utf16_is_thai_decoration_char(u32::from(slot[0]));
            remaining = remaining.wrapping_sub(n);
            if remaining == 0 || !deco {
                break;
            }
        }
        return (end.trunc::<u32>()).wrapping_sub(pos.trunc::<u32>());
    }
    get_previous_char_length(buf, end, len, code_page)
}

/// GetUTF16Character(const void*, unsigned& len, int codePage): the UTF-16
/// value of the character at `text`. Bytes up to 126 are returned as is and
/// leave `len` untouched; otherwise one unit is converted and `len` becomes
/// the bytes the conversion consumed (0 for an invalid sequence, value 0).
pub fn get_utf16_character(text: &[u8], len: &mut u32, code_page: i32) -> u16 {
    if *len == 0 {
        return 0;
    }
    if code_page != CP_UTF16 {
        let b = byte(text, 0);
        if b <= 126 {
            return u16::from(b);
        }
    }
    let mut out = [0u16; 1];
    let (consumed, _) = convert_string_encoding_to_utf16(text, *len, code_page, &mut out);
    *len = consumed;
    out[0]
}

/// GetPreviousUTF16Character(const void* p, unsigned& len, int codePage):
/// the UTF-16 value of the character that ends at `buf[end]`.
pub fn get_previous_utf16_character(buf: &[u8], end: usize, len: &mut u32, code_page: i32) -> u16 {
    if *len == 0 {
        return 0;
    }
    if code_page != CP_UTF16 {
        let b = byte(buf, end.wrapping_sub(1));
        if b < 127 {
            return u16::from(b);
        }
    }
    let n = get_previous_char_length(buf, end, *len, code_page);
    *len = n;
    let start = end.wrapping_sub(n as usize);
    let mut out = [0u16; 1];
    let (consumed, _) = convert_string_encoding_to_utf16(buf.get(start..).unwrap_or(&[]), n, code_page, &mut out);
    *len = consumed;
    out[0]
}

#[cfg(test)]
mod tests;
