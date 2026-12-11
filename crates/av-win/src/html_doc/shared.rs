//! Character helpers used by every parser step (`HTMLIsSpace`, `HTMLAdvance`, `HTMLBackspace`) and the attribute value helpers.
//! Strings are byte strings, so indices are byte offsets.

use crate::controls::value_support::{
    CODE_PAGE_UTF8, get_char_length, get_current_framework_code_page, get_previous_char_length,
};
use framework::cast::*;

/// Treats a byte as HTML whitespace when it is one of 9, 10, 12, 13 or 32, tested as `(c - 9) < 24` and bit `c - 9` of `0x80001B`. This is the UTF-8 path.
/// Other code pages would decode one character to UTF-16 and accept 0..=32, `0x3600` or U+200B, but the code page is always UTF-8 here, so that branch is unreachable.
pub fn html_is_space_ptr(p: &[u8], remaining: i32) -> bool {
    if remaining <= 0 {
        return false;
    }
    debug_assert_eq!(get_current_framework_code_page(), CODE_PAGE_UTF8);
    let c = p.first().copied().unwrap_or(0);
    let d = c.wrapping_sub(9);
    d < 24 && (0x80001Bu32 >> d) & 1 != 0
}

/// `remaining` is `size - i`, so an index at or past the end is never a space.
pub fn html_is_space(s: &[u8], i: i32) -> bool {
    let rem = s.len().trunc::<i32>() - i;
    if rem <= 0 {
        return false;
    }
    html_is_space_ptr(&s[i.wrap::<usize>()..], rem)
}

/// Returns `i` advanced by the length of the UTF-8 character at `i`; at the end the length is 0.
pub fn html_advance(s: &[u8], i: i32) -> i32 {
    let iu = i.wrap::<usize>();
    if iu >= s.len() {
        return i;
    }
    i + get_char_length(&s[iu..], (s.len() - iu).trunc::<u32>(), -2).cast_signed()
}

/// Returns `i` moved back by the length of the UTF-8 character before `i`.
pub fn html_backspace(s: &[u8], i: i32) -> i32 {
    let iu = (i.max(0).wrap::<usize>()).min(s.len());
    i - get_previous_char_length(&s[..iu], i.cast_unsigned(), -2).cast_signed()
}

/// tLength: a length attribute (WIDTH="50%" / WIDTH="120").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Length {
    /// +0 1 when the value ends in '%'
    pub percent: i32,
    /// +4 the number
    pub value: u32,
}

/// C `strtoul(s, 0, base)` (base 10 or 16): whitespace, sign, the optional 0x for base 16,
/// saturating at `ULONG_MAX`.
fn strtoul(s: &[u8], base: u64) -> u64 {
    av_core::cstr::strtoul(s, base.trunc::<u32>()).0
}

/// Parses a number: a "0x" prefix, or a hex letter before the first non-digit, selects base 16; otherwise base 10. The result is returned as 32 bits.
pub fn convert_to_uint(s: &[u8]) -> u32 {
    av_core::cstr::convert_to_uint_ptr(s).trunc::<u32>()
}

/// Parses a length: a trailing '%' sets `percent` and the rest is converted; otherwise the whole string is converted.
pub fn set_length(s: &[u8], out: &mut Length) {
    out.percent = 0;
    out.value = 0;
    if let Some(&b'%') = s.last() {
        out.percent = 1;
        out.value = convert_to_uint(&s[..s.len() - 1]);
        return;
    }
    out.value = convert_to_uint(s);
}

pub fn set_pixels(s: &[u8], out: &mut u32) {
    *out = convert_to_uint(s);
}

/// Returns false if the string is shorter than `n`; otherwise compares the first `n` bytes with `p`, returning true only if all `n` match. Running out of `p` gives false.
pub fn string_left_equals_n(s: &[u8], n: u32, p: &[u8]) -> bool {
    if (s.len() as u64) < u64::from(n) {
        return false;
    }
    let mut i = 0usize;
    while i < n as usize && i < p.len() && p[i] != 0 && s[i] == p[i] {
        i += 1;
    }
    i == n as usize
}

pub fn string_left_equals(s: &[u8], c: u8) -> bool {
    !s.is_empty() && s[0] == c
}

/// A value not starting with '#' is upper-cased; one of the 16 colour names becomes its "#xxxxxx" string (`NAMED_COLORS`); then one leading '#' is dropped and exactly 6 hex digits set the colour (`strtoul(.., 16) | 0xff000000`). Anything else leaves it untouched ("##3f4967" too).
pub fn set_color(s: &[u8], out: &mut u32) {
    let mut v = s.to_vec();
    if !v.is_empty() && v[0] != b'#' {
        for c in &mut v {
            if *c < 127 {
                *c = c.to_ascii_uppercase();
            }
        }
    }
    if let Some((_, hex)) = NAMED_COLORS.iter().find(|(n, _)| n.as_bytes() == v.as_slice()) {
        v = hex.as_bytes().to_vec();
    }
    if v.first() == Some(&b'#') {
        v.remove(0);
    }
    if v.len() == 6 && v.iter().all(u8::is_ascii_hexdigit) {
        *out = strtoul(&v, 16).trunc::<u32>() | 0xff00_0000;
    }
}

/// The colour names matched, in order, and the "#xxxxxx" string each becomes.
pub static NAMED_COLORS: &[(&str, &str)] = &[
    ("BLACK", "#000000"),
    ("SILVER", "#C0C0C0"),
    ("GRAY", "#808080"),
    ("WHITE", "#FFFFFF"),
    ("MAROON", "#800000"),
    ("RED", "#FF0000"),
    ("PURPLE", "#800080"),
    ("FUCHSIA", "#FF00FF"),
    ("GREEN", "#008000"),
    ("LIME", "#00FF00"),
    ("OLIVE", "#808000"),
    ("YELLOW", "#FFFF00"),
    ("NAVY", "#000080"),
    ("BLUE", "#0000FF"),
    ("TEAL", "#008080"),
    ("AQUA", "#00FFFF"),
];
