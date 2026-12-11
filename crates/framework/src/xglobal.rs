//! Number <-> text helpers used by the variant type.

/// C `sprintf("%.*e", prec, x)`.
use crate::cast::*;
fn c_format_e(x: f64, prec: usize) -> String {
    if x.is_nan() {
        return "nan".into(); // macOS prints "nan" for either sign
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.into();
    }
    let s = format!("{x:.prec$e}");
    let (mant, exp) = s.split_once('e').expect("{:e} has an exponent");
    let exp: i32 = exp.parse().expect("integer exponent");
    format!("{mant}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.unsigned_abs())
}

/// Replacement for libc `fcvt`: formats `x` with `sprintf(buf, "%.*e", ndigit, x)`, sets `sign = x < 0.0`, and sets `decpt` to the index of the first '.' in `buf` (-1 when there is none).
/// The returned digits are the whole `%e` text, sign and exponent included.
fn mac_fcvt(ndigit: usize, x: f64) -> (Vec<u8>, i32, bool) {
    let buf = c_format_e(x, ndigit).into_bytes();
    let decpt = buf.iter().position(|&c| c == b'.').map_or(-1, super::cast::IntCast::trunc::<i32>);
    (buf, decpt, x < 0.0)
}

/// English-locale float-to-text conversion into `buf`. Returns the success flag and the NUL-terminated text left in `buf`.
/// Built on [`mac_fcvt`], so it reproduces that output exactly, e.g. `2.5` -> `"2..50000000000000000000000"`.
pub fn ftoa_english(x: f64, buf_len: i32, max_decimals: i32) -> (bool, String) {
    if buf_len <= 0 {
        return (false, String::new());
    }
    let n = buf_len.wrap::<usize>();
    let mut a1 = vec![0u8; n + 1];
    let (digits, decpt, neg) = mac_fcvt(64, x);
    let d = |i: i32| digits.get(i.wrap::<usize>()).copied().unwrap_or(0);
    let out = |a1: &[u8]| {
        let end = a1.iter().position(|&c| c == 0).unwrap_or(n);
        String::from_utf8_lossy(&a1[..end]).into_owned()
    };
    // `a1[(v6 < 0 ? 0 : v6)] = 0; return 0;`
    let fail = |a1: &mut Vec<u8>, at: i32| {
        a1[at.max(0).wrap::<usize>()] = 0;
        (false, out(a1))
    };

    let mut pos: i32 = 0;
    if neg {
        a1[0] = b'-';
        pos = 1;
    }
    if x.abs() < 1.0 {
        if pos >= buf_len {
            return fail(&mut a1, pos - 1);
        }
        a1[pos.wrap::<usize>()] = b'0';
        pos += 1;
    }
    let int_len = decpt;
    let mut int_count: i32 = 0;
    if int_len > 0 {
        let mut w = pos;
        let mut digit_idx = 0;
        loop {
            int_count = digit_idx;
            pos = w;
            let c = d(digit_idx);
            if c == 0 {
                break;
            }
            if w >= buf_len {
                return fail(&mut a1, pos - 1);
            }
            digit_idx += 1;
            int_count = digit_idx;
            a1[w.wrap::<usize>()] = c;
            w += 1;
            pos = w;
            if int_count >= int_len {
                break;
            }
        }
    }
    let frac_start = int_count;
    let mut digit = d(frac_start);
    if digit != 0 {
        // v19: one past the last non-'0' byte after the integer part.
        let mut scan_idx = frac_start;
        let mut stop_pos = int_count;
        while digit != 0 {
            if digit != b'0' {
                stop_pos = scan_idx + 1;
            }
            scan_idx += 1;
            digit = d(scan_idx);
        }
        if max_decimals > 0 && stop_pos > int_count {
            if pos >= buf_len {
                return fail(&mut a1, pos - 1);
            }
            let zeros = pos;
            a1[zeros.wrap::<usize>()] = b'.';
            if int_len < 0 {
                let mut frac_pos = zeros + 1;
                let mut pad = int_len - 1;
                loop {
                    if frac_pos >= buf_len {
                        return fail(&mut a1, pos);
                    }
                    a1[frac_pos.wrap::<usize>()] = b'0';
                    frac_pos += 1;
                    pos += 1;
                    pad += 1;
                    if pad >= -1 {
                        break;
                    }
                }
            }
            let frac_digits = pos + 1;
            let mut exp = 0;
            let mut exp_val;
            loop {
                exp_val = exp;
                let c = d(frac_start + exp);
                if c == 0 {
                    break;
                }
                if frac_digits + exp >= buf_len {
                    // Out of room: cut, then strip trailing '0's.
                    let k = frac_digits + exp_val;
                    let sign_pos = if k <= 0 { 0 } else { k - 1 };
                    a1[sign_pos.wrap::<usize>()] = 0;
                    if sign_pos >= 2 {
                        let mut tail = k.max(1).wrap::<usize>();
                        loop {
                            if a1[tail - 2] != b'0' {
                                break;
                            }
                            a1[tail - 2] = 0;
                            tail -= 1;
                            if tail < 3 {
                                break;
                            }
                        }
                    }
                    return (false, out(&a1));
                }
                let total = frac_start + exp + 1;
                a1[(frac_digits + exp).wrap::<usize>()] = c;
                exp += 1;
                exp_val = exp;
                if total >= stop_pos || exp_val >= max_decimals {
                    break;
                }
            }
            pos = frac_digits + exp_val;
        }
    }
    if pos < buf_len {
        a1[pos.wrap::<usize>()] = 0;
        return (true, out(&a1));
    }
    fail(&mut a1, pos - 1)
}

/// C `isspace` in the "C" locale (`__runetype & 0x4000`).
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// Parses a decimal integer: skips spaces, accepts one optional sign, then decimal digits with wrapping 64-bit arithmetic.
pub fn atoi64(s: &[u8]) -> i64 {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while is_space(at(i)) {
        i += 1;
    }
    let neg = at(i) == b'-';
    if matches!(at(i), b'+' | b'-') {
        i += 1;
    }
    let mut v: u64 = 0;
    while at(i).is_ascii_digit() {
        v = v.wrapping_mul(10).wrapping_add(u64::from(at(i) - b'0'));
        i += 1;
    }
    (if neg { v.wrapping_neg() } else { v }).cast_signed()
}

/// Parses a 64-bit hex value: skips spaces, accepts an optional "0x", then at most 16 hex digits.
pub fn atou64_hex(s: &[u8]) -> u64 {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while is_space(at(i)) {
        i += 1;
    }
    if at(i) == b'0' && (at(i + 1) | 0x20) == b'x' {
        i += 2;
    }
    let mut v: u64 = 0;
    for k in 0..16 {
        let Some(h) = (at(i + k) as char).to_digit(16) else { break };
        v = (v << 4) | u64::from(h);
    }
    v
}

/// Parses a 32-bit hex value: skips spaces, accepts an optional "0x"/"0X" (only right after them), then at most 8 hex digits (wrapping 32-bit). No digit is 0.
pub fn atou32_hex(s: &[u8]) -> u32 {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while is_space(at(i)) {
        i += 1;
    }
    if at(i) == b'0' && (at(i + 1) | 0x20) == b'x' {
        i += 2;
    }
    let mut v: u32 = 0;
    for k in 0..8 {
        let Some(h) = (at(i + k) as char).to_digit(16) else { break };
        v = (v << 4) | h;
    }
    v
}

/// macOS `__exp10` for the integer exponents `StrtodEnglishA` passes.
fn exp10(e: i32) -> f64 {
    const EXACT: [f64; 23] = [
        1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19,
        1e20, 1e21, 1e22,
    ];
    match usize::try_from(e) {
        Ok(i) if i < EXACT.len() => EXACT[i],
        _ => 10f64.powi(e),
    }
}

/// Locale-free strtod: accumulates digits in doubles (`v*10 + d`, then `+= (scale*0.1)*d` for the fraction) and scales by `__exp10(exp)`, or `1/__exp10(exp)` for a negative exponent.
pub fn parse_float_english(s: &[u8]) -> f64 {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while is_space(at(i)) {
        i += 1;
    }
    let neg = at(i) == b'-';
    if matches!(at(i), b'+' | b'-') {
        i += 1;
    }
    let mut v = 0.0f64;
    while at(i).is_ascii_digit() {
        v = f64::from(at(i) - b'0') + v * 10.0;
        i += 1;
    }
    if at(i) == b'.' {
        i += 1;
        let mut scale = 1.0f64;
        while at(i).is_ascii_digit() {
            v += scale * 0.1 * f64::from(at(i) - b'0');
            scale *= 0.1;
            i += 1;
        }
    }
    if at(i) | 0x20 == b'e' {
        i += 1;
        let eneg = at(i) == b'-';
        if matches!(at(i), b'+' | b'-') {
            i += 1;
        }
        let mut e: i32 = 0;
        while at(i).is_ascii_digit() {
            e = e.wrapping_mul(10).wrapping_add(i32::from(at(i) - b'0'));
            i += 1;
        }
        let p = exp10(e);
        v *= if eneg { 1.0 / p } else { p };
    }
    if neg { -v } else { v }
}

// Code pages and string validation.

/// Returns the system code page: 0 (ASCII) on every platform.
/// The process C locale is neither read nor changed. It must stay "C", because C code linked into the game (Lua
/// number parsing and printing among it) takes its decimal point from it.
pub fn get_current_system_code_page() -> i32 {
    0
}

/// Checks that `len` bytes are valid UTF-8 in the pre-2003 form, with sequences up to 6 bytes.
/// Fails on a lead byte below 0xc2 or above 0xfd, a sequence cut short by the end, a non-continuation byte inside a sequence, or an overlong 3..6-byte form (0xe0 with 0x80..0x9f, 0xf0 with 0x80..0x8f, 0xf8 with 0x80..0x87, 0xfc with 0x80..0x83).
/// Surrogates and code points above 0x10ffff pass.
pub fn utf8_is_string_valid(data: &[u8], len: u32) -> bool {
    let end = len as usize;
    let cont = |b: u8| (b.cast_signed()) <= -65; // 0x80..=0xbf: signed compare `> -0x41` fails
    let mut i = 0usize;
    while i < end {
        let c = data[i];
        let rem = end - i;
        let ok = |n: usize, overlong_lead: u8, overlong_max: u8| {
            rem >= n && (1..n).all(|k| cont(data[i + k])) && !(c <= overlong_lead && data[i + 1] <= overlong_max)
        };
        let n = if (c.cast_signed()) >= 0 {
            1
        } else if c < 0xc2 {
            return i == end;
        } else if c <= 0xdf {
            if rem >= 2 && cont(data[i + 1]) { 2 } else { return i == end }
        } else if c <= 0xef {
            if ok(3, 0xe0, 0x9f) { 3 } else { return i == end }
        } else if c <= 0xf7 {
            if ok(4, 0xf0, 0x8f) { 4 } else { return i == end }
        } else if c <= 0xfb {
            if ok(5, 0xf8, 0x87) { 5 } else { return i == end }
        } else if c > 0xfd {
            return i == end;
        } else if ok(6, 0xfc, 0x83) {
            6
        } else {
            return i == end;
        };
        i += n;
    }
    i == end
}

/// -1 means the system code page ([`get_current_system_code_page`]). -2 and 8 go to [`utf8_is_string_valid`]. 0 (ASCII) rejects any byte >= 0x80 among `len` bytes. 16 (UTF-16) rejects 0xfffe, 0xffff and 0 among `len` native (little-endian) code units (`(u16)(c + 2) < 3`), reading `2 * len` bytes.
/// Any other code page is valid.
pub fn is_string_valid(bytes: &[u8], len: u32, code_page: i32) -> bool {
    let cp = match code_page {
        -2 => return utf8_is_string_valid(bytes, len),
        -1 => get_current_system_code_page(),
        cp => cp,
    };
    match cp {
        0 => bytes[..len as usize].iter().all(|&b| (b.cast_signed()) >= 0),
        16 => bytes[..2 * len as usize]
            .as_chunks::<2>()
            .0
            .iter()
            .all(|w| u16::from_le_bytes([w[0], w[1]]).wrapping_add(2) >= 3),
        8 => utf8_is_string_valid(bytes, len),
        _ => true,
    }
}

/// Lead-byte test for multi-byte code pages: 936 0xA1..=0xFC, 950 0x81..=0xFE, 932 0x81..=0x9F or 0xE0..=0xFC, 949 0xB0..=0xC8. Other code pages return false.
pub fn mbcs_is_lead_byte(c: u8, code_page: i32) -> bool {
    match code_page {
        936 => c.wrapping_add(95) < 92,
        950 => c > 128 && c != 255,
        932 => c.wrapping_add(127) < 31 || c.wrapping_add(32) < 29,
        949 => c.wrapping_add(80) < 25,
        _ => false,
    }
}

/// `p[i]`, 0 past the slice (the original reads the terminator there).
fn byte_at(p: &[u8], i: usize) -> u8 {
    p.get(i).copied().unwrap_or(0)
}

/// Returns the byte length of the character at `p`. 0 when `len` is 0.
/// Code page -2 is UTF-8 without the system lookup; -1 is the system code page; 0 and 16 give 1; other code pages give 1 + [`mbcs_is_lead_byte`].
/// UTF-8: a lead 0xC0..=0xFD followed by a continuation byte gives 2..6 by the lead (the following bytes are not checked), anything else 1.
pub fn get_char_length(p: &[u8], len: u32, code_page: i32) -> u32 {
    if len == 0 {
        return 0;
    }
    let mut cp = code_page;
    if cp != -2 {
        if cp == -1 {
            cp = get_current_system_code_page();
        }
        if (cp | 0x10) == 16 {
            return 1;
        }
        if cp != 8 {
            return 1 + u32::from(mbcs_is_lead_byte(byte_at(p, 0), cp));
        }
    }
    let c = byte_at(p, 0);
    let c1 = byte_at(p, 1);
    if c >= 0x80 && c.wrapping_add(64) <= 61 && (0x80..=191).contains(&c1) {
        if c >= 224 {
            if c >= 240 {
                if c >= 248 {
                    return if c < 252 { 5 } else { 6 };
                }
                return 4;
            }
            return 3;
        }
        return 2;
    }
    1
}

/// Counts glyphs in a string. 0 for `len` 0.
/// UTF-8 (-2, 8): counts the bytes that are not continuation bytes (< 0x80 or > 0xBF). Code pages 0 and 16: `len`. MBCS: a do-while that counts one per character, skipping the byte after a lead byte.
pub fn get_glyph_count_from_string(p: &[u8], len: u32, code_page: i32) -> u32 {
    if len == 0 {
        return 0;
    }
    let mut cp = code_page;
    if cp != -2 {
        if cp == -1 {
            cp = get_current_system_code_page();
        }
        if (cp | 0x10) == 16 {
            return len;
        }
        if cp != 8 {
            let mut i = 0usize;
            let mut n = 0u32;
            loop {
                if mbcs_is_lead_byte(byte_at(p, i), cp) {
                    i += 1;
                }
                i += 1;
                n = n.wrapping_add(1);
                if i >= len as usize {
                    return n;
                }
            }
        }
    }
    let mut n = 0u32;
    for i in 0..len as usize {
        let c = byte_at(p, i);
        n = n.wrapping_add(u32::from(c > 191 || c >> 7 == 0));
    }
    n
}

/// `buf[i] = v`; an index past the buffer is dropped. The original writes past its buffer only
/// in the code page 28591 path (the terminator of `CFStringGetBytes`, see
/// [`convert_string_encoding_via_utf16`]); every other write stays inside the capacity the
/// callers pass.
fn put_byte(buf: &mut [u8], i: usize, v: u8) {
    if let Some(b) = buf.get_mut(i) {
        *b = v;
    }
}

/// The `i`-th UTF-16 unit of a byte buffer, host (little-endian) order as the original's
/// `unsigned short*`; 0 past the slice.
fn unit_at(p: &[u8], i: usize) -> u16 {
    u16::from(byte_at(p, 2 * i)) | u16::from(byte_at(p, 2 * i + 1)) << 8
}

fn put_unit(buf: &mut [u8], i: usize, v: u16) {
    put_byte(buf, 2 * i, v.trunc::<u8>());
    put_byte(buf, 2 * i + 1, (v >> 8) as u8);
}

/// Decodes one UTF-8 sequence starting at `src[i]`, where lead byte `c >= 0x80` and `left` bytes remain to the end. Uses the pre-2003 form of up to 6 bytes, requires every continuation byte to be 0x80..=0xbf, and rejects overlong forms.
/// The value is truncated to 16 bits: 3 bytes keep the low nibble of the lead; 4, 5 and 6 bytes put byte 1, 2 or 3 (not xored) at bit 12 and drop the rest. `None` stops the loop.
fn utf8_unit(src: &[u8], i: usize, left: usize, c: u8) -> Option<(u16, usize)> {
    let b = |k: usize| byte_at(src, i + k);
    let cont = |x: u8| (x.cast_signed()) <= -65;
    let tail = |hi: u8, mid: u8, lo: u8| {
        (u32::from(hi) << 12 | u32::from(mid ^ 0x80) << 6 | u32::from(lo ^ 0x80)).trunc::<u16>()
    };
    if c < 0xc2 {
        None
    } else if c <= 0xdf {
        (left >= 2 && (b(1) ^ 0x80) <= 63).then(|| (u16::from(c & 0x1f) << 6 | u16::from(b(1) ^ 0x80), 2))
    } else if c <= 0xef {
        (left >= 3 && cont(b(1)) && cont(b(2)) && (c > 0xe0 || b(1) >= 0xa0)).then(|| (tail(c, b(1), b(2)), 3))
    } else if c <= 0xf7 {
        (left >= 4 && (1..4).all(|k| cont(b(k))) && (c > 0xf0 || b(1) >= 0x90)).then(|| (tail(b(1), b(2), b(3)), 4))
    } else if c <= 0xfb {
        (left >= 5 && (1..5).all(|k| cont(b(k))) && (c > 0xf8 || b(1) >= 0x88)).then(|| (tail(b(2), b(3), b(4)), 5))
    } else if c <= 0xfd {
        (left >= 6 && (1..6).all(|k| cont(b(k))) && (c > 0xfc || b(1) >= 0x84)).then(|| (tail(b(3), b(4), b(5)), 6))
    } else {
        None
    }
}

/// Converts a buffer between code pages. `len` counts units of the source code page (UTF-16 units for 16, bytes otherwise). `dst_len` is the target capacity in units on entry and the units written on return. The result is the number of source units consumed.
/// Code page -2 is treated as 8 (UTF-8) and -1 as the system code page. A source that is not 16 and has no byte >= 0x80 counts as 0.
/// Same code page, or a pair with no converter (from 0 to anything but 16, or anything but 16 to 0): copies min(len, capacity) units (twice the bytes for 16).
/// 16 -> 0 keeps the low byte of each unit. 8 -> 16 uses the UTF-8 decoder [`utf8_unit`], stopping at a bad sequence or a full target.
/// 16 -> 8 writes 1, 2 or 3 bytes per unit (surrogates encoded one by one). A unit that does not fit stops the loop but is still counted as consumed; the break adds 2 more to the count, a quirk that is kept.
/// 0 -> 16 widens each byte. 28591 -> 16 uses `CFString` (Latin-1 to host UTF-16, see the body). Other code pages that are neither 8 nor 16 go through [`convert_string_encoding_via_utf16`]. Anything else returns 0 without touching `dst_len`.
/// Source and destination are distinct borrows here, so a same-buffer shortcut does not apply.
pub fn convert_string_encoding_buf(src: &[u8], len: u32, from: i32, dst: &mut [u8], dst_len: &mut u32, to: i32) -> u32 {
    let mut len = len;
    if len == 0 {
        *dst_len = 0;
        return 0;
    }
    let mut from = match from {
        -2 => 8,
        -1 => get_current_system_code_page(),
        cp => cp,
    };
    let to = match to {
        -2 => 8,
        -1 => get_current_system_code_page(),
        cp => cp,
    };
    if from != 16 && (0..len as usize).all(|i| byte_at(src, i) < 0x80) {
        from = 0;
    }
    if !(from != to && (to == 16 || from != 0) && (to != 0 || from == 16)) {
        // Copies with memcpy.
        len = len.min(*dst_len);
        let n = if to == 16 { len.wrapping_mul(2) } else { len } as usize;
        for i in 0..n {
            put_byte(dst, i, byte_at(src, i));
        }
        *dst_len = len;
        return len;
    }
    if to == 0 && from == 16 {
        len = len.min(*dst_len);
        for i in 0..len as usize {
            put_byte(dst, i, byte_at(src, 2 * i));
        }
        *dst_len = len;
        return len;
    }
    if to == 16 && from == 8 {
        let (cap, end) = (*dst_len as usize, len as usize);
        let (mut i, mut o) = (0usize, 0usize);
        if cap > 0 {
            loop {
                let c = byte_at(src, i);
                let (u, n) = if c < 0x80 {
                    (u16::from(c), 1)
                } else {
                    match utf8_unit(src, i, end - i, c) {
                        Some(x) => x,
                        None => break,
                    }
                };
                put_unit(dst, o, u);
                i += n;
                o += 1;
                if o >= cap || i >= end {
                    break;
                }
            }
        }
        *dst_len = o.trunc::<u32>();
        return i.trunc::<u32>();
    }
    if to == 8 && from == 16 {
        let (end, cap) = (len as usize, *dst_len as usize);
        let (mut i, mut o) = (0usize, 0usize);
        loop {
            let u = unit_at(src, i);
            let n = if u < 0x80 {
                1
            } else if u < 0x800 {
                2
            } else {
                3
            };
            if o + n > cap {
                break;
            }
            let (mut hi, mut lo) = (u32::from(u), u.trunc::<u8>());
            if n == 3 {
                put_byte(dst, o + 2, lo & 0x3f | 0x80);
                hi = hi >> 6 | 0x800;
            }
            if n >= 2 {
                put_byte(dst, o + 1, hi.trunc::<u8>() & 0x3f | 0x80);
                lo = (hi >> 6 | 0xc0).trunc::<u8>();
            }
            put_byte(dst, o, lo);
            o += n;
            if i + 1 >= end {
                break;
            }
            i += 1;
        }
        *dst_len = o.trunc::<u32>();
        return (i + 1).trunc::<u32>();
    }
    if to == 16 && from == 0 {
        // Each byte is widened to a unit.
        len = len.min(*dst_len);
        for i in 0..len as usize {
            put_unit(dst, i, u16::from(byte_at(src, i)));
        }
        *dst_len = len;
        return len;
    }
    if (to != 8 || from == 16) && (to == 16 || from != 8) {
        if to != 16 || from != 28591 {
            return 0;
        }
        // Convert the bytes from ISO Latin-1 into a string, then write them out in Unicode. The
        // output is measured first (2 bytes per character), then written into dst with the measure
        // cut to the capacity (`dst_len` units compared with a byte count, as the original), and a
        // 0 unit at `dst + 2 * usedBytes`. dst_len is not written. Unlike the original game,
        // Latin-1 maps each byte to the code point of the same value, so the port fills the units
        // itself instead of calling CoreFoundation.
        let measure = (2 * u64::from(len)).min(u64::from(*dst_len));
        let chars = (measure / 2).min(u64::from(len)) as usize;
        for k in 0..chars {
            put_unit(dst, k, u16::from(byte_at(src, k)));
        }
        put_unit(dst, 2 * chars, 0);
        return len;
    }
    convert_string_encoding_via_utf16(src, len, from, dst, dst_len, to)
}

/// Converts via UTF-16. `from` -> 16 goes into a scratch buffer of `2 * len + 4` bytes, passed with capacity `2 * len + 4` units. Then 16 -> `to` runs over as many units as the first step reported.
/// If either step does not consume all its input, sets `dst_len = 0` and returns 0. Otherwise returns `len`.
/// Memory note: the scratch is sized and zero-filled here, so units read past the first `2 * len + 4` bytes (which the 28591 path can reach) read as 0 rather than uninitialized memory.
fn convert_string_encoding_via_utf16(
    src: &[u8],
    len: u32,
    from: i32,
    dst: &mut [u8],
    dst_len: &mut u32,
    to: i32,
) -> u32 {
    let mut mid_len = (len << 1).wrapping_add(4);
    let mut mid = vec![0u8; 2 * mid_len as usize];
    if convert_string_encoding_buf(src, len, from, &mut mid, &mut mid_len, 16) != len {
        *dst_len = 0;
        return 0;
    }
    let n = mid_len;
    if convert_string_encoding_buf(&mid, n, 16, dst, dst_len, to) != n {
        *dst_len = 0;
        return 0;
    }
    len
}

fn convert_string_encoding_str(src: &[u8], from: i32, to: i32, dst: &mut Vec<u8>) -> bool {
    let n = src.len().trunc::<u32>();
    let mut cap = n.wrapping_mul(2).wrapping_mul(3);
    let mut buf = vec![0u8; (cap as usize).max(512)];
    let used = convert_string_encoding_buf(src, n, from, &mut buf, &mut cap, to);
    *dst = buf[..(cap as usize).min(buf.len())].to_vec();
    used == n
}

/// Converts UTF-8 `src` to `code_page` (-1 is the system one) into `dst`. 8 or -2: `dst = src` and returns true. Otherwise uses [`convert_string_encoding_buf`] from 8, and returns true when every byte was consumed.
pub fn convert_string_encoding_from_utf8(src: &[u8], dst: &mut Vec<u8>, code_page: i32) -> bool {
    let cp = if code_page == -1 { get_current_system_code_page() } else { code_page };
    if cp == -2 || cp == 8 {
        *dst = src.to_vec();
        return true;
    }
    convert_string_encoding_str(src, 8, cp, dst)
}

/// Converts `src` in `code_page` (-1 is the system one) to UTF-8 into `dst`. 8 or -2: `dst = src` and returns true. 16: returns false and leaves `dst` untouched, since a string holds no UTF-16 here.
/// Otherwise uses [`convert_string_encoding_buf`] to 8, and returns true when every byte was consumed.
pub fn convert_string_encoding_to_utf8(src: &[u8], code_page: i32, dst: &mut Vec<u8>) -> bool {
    let cp = if code_page == -1 { get_current_system_code_page() } else { code_page };
    if cp == -2 || cp == 8 {
        *dst = src.to_vec();
        return true;
    }
    if cp == 16 {
        return false;
    }
    convert_string_encoding_str(src, cp, 8, dst)
}

#[cfg(test)]
mod tests;
