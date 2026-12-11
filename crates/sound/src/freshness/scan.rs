//! The string behaviour the score parser and the cell player depend on:
//! the EngineString methods they call (ported from the binary, framework
//! `EngineString`) and a `sscanf` for the `%d` / `%s` formats they use, with the
//! C semantics that matter for malformed lines (conversions stop at the
//! first failure and leave the remaining targets untouched).
//!
//! Strings are handled as bytes: the scores are 8-bit text and the
//! original never decodes them.

/// C `isspace` in the "C" locale.
use framework::cast::*;
pub fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// Returns the text before the first occurrence of the whole string `delim`, and removes that text plus the delimiter from `s`.
/// Matching is a substring search on the whole `delim`, not a single-character match.
/// If `delim` does not occur, returns an empty result and leaves `s` unchanged. An empty `delim` returns a copy of `s` and leaves `s` unchanged.
pub fn split_token(s: &mut Vec<u8>, delim: &[u8]) -> Vec<u8> {
    if delim.is_empty() {
        return s.clone();
    }
    match find(s, delim) {
        Some(pos) => {
            let tok = s[..pos].to_vec();
            s.drain(..pos + delim.len());
            tok
        }
        None => Vec::new(),
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

/// Case-sensitive comparison of the leading bytes against `prefix`.
pub fn begins_with(s: &[u8], prefix: &[u8]) -> bool {
    s.len() >= prefix.len() && &s[..prefix.len()] == prefix
}

/// Returns the last `n` bytes, or the whole string if it is shorter than `n`.
pub fn right(s: &[u8], n: usize) -> &[u8] {
    if s.len() < n { s } else { &s[s.len() - n..] }
}

/// Returns the bytes up to the first NUL byte.
pub fn from_char(buf: &[u8]) -> &[u8] {
    match buf.iter().position(|&c| c == 0) {
        Some(n) => &buf[..n],
        None => buf,
    }
}

/// One `sscanf` target.
pub enum Conv<'a> {
    /// `%d` into an `int`.
    Int(&'a mut i32),
    /// `%s` into a char buffer (the bytes of the token, no terminator).
    Str(&'a mut Vec<u8>),
}

/// `sscanf(input, fmt, ...)` for formats made of literal characters,
/// white space, `%d` and `%s` (all the Freshness formats). Returns the number
/// of conversions stored (libc returns EOF = −1 when the input ends before
/// the first conversion, 0 here; no caller uses the value); targets after
/// the first failure are not written.
///
/// - white space in the format skips any amount (also none) of input white
///   space; other literal characters must match;
/// - `%d` skips white space, takes an optional sign and decimal digits;
///   like BSD libc it converts with `strtoimax` (clamped to 64 bits) and
///   stores the low 32 bits;
/// - `%s` skips white space and takes the following non-white-space bytes.
///   (The original's `%s` target is a 256-byte stack buffer with no width:
///   longer names overflow it; here the token is kept whole.)
pub fn sscanf(input: &[u8], fmt: &[u8], out: &mut [Conv<'_>]) -> i32 {
    let mut i = 0usize;
    let mut f = 0usize;
    let mut n = 0usize;
    let mut stored = 0i32;
    while f < fmt.len() {
        let c = fmt[f];
        if is_space(c) {
            while i < input.len() && is_space(input[i]) {
                i += 1;
            }
            f += 1;
            continue;
        }
        if c != b'%' {
            if i < input.len() && input[i] == c {
                i += 1;
                f += 1;
                continue;
            }
            return stored;
        }
        let spec = fmt.get(f + 1).copied().unwrap_or(0);
        f += 2;
        while i < input.len() && is_space(input[i]) {
            i += 1;
        }
        if i >= input.len() {
            return stored;
        }
        let Some(target) = out.get_mut(n) else { return stored };
        match (spec, target) {
            (b'd', Conv::Int(dst)) => {
                let mut j = i;
                let neg = match input[j] {
                    b'-' => {
                        j += 1;
                        true
                    }
                    b'+' => {
                        j += 1;
                        false
                    }
                    _ => false,
                };
                let start = j;
                let mut v: i128 = 0;
                while j < input.len() && input[j].is_ascii_digit() {
                    if v <= i128::from(i64::MAX) + 1 {
                        v = v * 10 + i128::from(input[j] - b'0');
                    }
                    j += 1;
                }
                if j == start {
                    return stored;
                }
                let v = if neg { -v } else { v };
                let v = v.clamp(i128::from(i64::MIN), i128::from(i64::MAX)).trunc::<i64>();
                **dst = v.trunc::<i32>();
                i = j;
            }
            (b's', Conv::Str(dst)) => {
                let start = i;
                while i < input.len() && !is_space(input[i]) {
                    i += 1;
                }
                dst.clear();
                dst.extend_from_slice(&input[start..i]);
            }
            _ => return stored,
        }
        n += 1;
        stored += 1;
    }
    stored
}

#[cfg(test)]
mod tests;
