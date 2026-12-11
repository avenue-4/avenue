//! Tokenizer used by the parser.
//! Only `next_token` is a standalone function; the other helpers are folded into their callers.
//! Character classes use the C locale for every byte: bytes at or above 0x80 have no class, which matches the game's behaviour unless `LC_CTYPE` is changed.

/// End of statement: end of text, `;`, a newline (`NextToken` returns 0).
use framework::cast::*;
pub const TOKEN_END: i32 = 0;
/// Integer (`uint_value`): decimal, octal, `0x` hex.
pub const TOKEN_INT: i32 = 256;
/// Number with a `.` (`float_value`).
pub const TOKEN_FLOAT: i32 = 257;
/// Identifier (`ident`).
pub const TOKEN_IDENT: i32 = 258;

/// (anonymous `namespace)::cParser` (layout from `NextToken`, T3594 in the original).
#[derive(Clone, Debug, Default)]
pub struct CParser {
    /// The text the `pos` and `end` cursors walk (the first bytes of the parser are not read by
    /// `NextToken`).
    pub text: Vec<u8>,
    /// Cursor (index into `text`).
    pub pos: usize,
    /// End (index into `text`).
    pub end: usize,
    /// Pushed-back token, -1 when none.
    pub pushed: i32,
    /// The identifier text (`TOKEN_IDENT`), as a string.
    pub ident: Vec<u8>,
    /// Value of `TOKEN_INT`.
    pub uint_value: u32,
    /// Value of `TOKEN_FLOAT`.
    pub float_value: f32,
}

/// `_DefaultRuneLocale.__runetype[c] & _CTYPE_D` (0x400), C locale.
fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}

/// `& _CTYPE_A` (0x100), C locale (`__maskrune(c, 0x100)` is 0 for c >= 0x80 there).
fn is_alpha(c: u8) -> bool {
    c.is_ascii_alphabetic()
}

/// `& _CTYPE_X` (`0x1_0000`), C locale.
fn is_xdigit(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

/// Like C's `strtoul(s, NULL, 0)` (unsigned long, 64 bits), truncated to the `int` the original
/// stores in `uint_value`. Base 0: `0x` followed by a hex digit is hex, a leading 0 is octal, else
/// decimal; `-` negates modulo 2^64; overflow gives `ULONG_MAX`.
fn strtoul0(s: &[u8]) -> u32 {
    let mut i = 0;
    let mut neg = false;
    if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
        neg = s[i] == b'-';
        i += 1;
    }
    let mut base = 10u64;
    if i + 2 < s.len() && s[i] == b'0' && (s[i + 1] | 0x20) == b'x' && is_xdigit(s[i + 2]) {
        base = 16;
        i += 2;
    } else if i < s.len() && s[i] == b'0' {
        base = 8;
    }
    let mut acc: u64 = 0;
    let mut overflow = false;
    while i < s.len() {
        let d = match s[i] {
            c @ b'0'..=b'9' => u64::from(c - b'0'),
            c @ b'a'..=b'z' => u64::from(c - b'a' + 10),
            c @ b'A'..=b'Z' => u64::from(c - b'A' + 10),
            _ => break,
        };
        if d >= base {
            break;
        }
        match acc.checked_mul(base).and_then(|v| v.checked_add(d)) {
            Some(v) => acc = v,
            None => overflow = true,
        }
        i += 1;
    }
    let v = if overflow {
        u64::MAX
    } else if neg {
        acc.wrapping_neg()
    } else {
        acc
    };
    v.trunc::<u32>()
}

impl CParser {
    /// A parser over `text`, nothing pushed back.
    pub fn new(text: &[u8]) -> Self {
        Self { text: text.to_vec(), pos: 0, end: text.len(), pushed: -1, ..Default::default() }
    }

    /// `next_token` returns the pushed-back token first if there is one. It skips blanks (space, tab) and `#` comments up to the newline. `;` and newlines end the statement and return 0.
    /// `0x` followed by hex digits is parsed as a hex number. A run of digits, `.` and `x` (optionally after `-`) is parsed with `strtoul` when it has no `.`, and as a float otherwise. A letter starts an identifier made of letters, digits and `_`. Any other byte is returned as its own token, as a signed char.
    pub fn next_token(&mut self) -> i32 {
        let p = self.pushed;
        if p >= 0 {
            self.pushed = -1;
            return p;
        }
        if self.pos >= self.end {
            return TOKEN_END;
        }
        loop {
            let idx = self.pos;
            let next = idx + 1;
            self.pos = next;
            let c = self.text[idx];
            let sc = i32::from(c.cast_signed());
            let classify = if sc > 31 {
                if c == b'#' {
                    while self.pos < self.end {
                        if matches!(self.text[self.pos], 10 | 13) {
                            break;
                        }
                        self.pos += 1;
                    }
                    false
                } else if c == b' ' {
                    false
                } else if c == b';' {
                    return TOKEN_END;
                } else if c == b'0' && next < self.end && self.text[next] == b'x' {
                    let start = idx + 2;
                    self.pos = start;
                    while self.pos < self.end && is_xdigit(self.text[self.pos]) {
                        self.pos += 1;
                    }
                    self.uint_value = script::ui::service::ato_uint32_hex(&self.text[start..self.pos]);
                    return TOKEN_INT;
                } else {
                    true
                }
            } else if c == 9 {
                false
            } else if c == 10 || c == 13 {
                return TOKEN_END;
            } else {
                true
            };
            if classify {
                return self.classify(c, sc, idx, next);
            }
            if self.pos >= self.end {
                return TOKEN_END;
            }
        }
    }

    /// Once the first byte is known, reads the rest of the token: a number, an identifier, or the byte itself.
    fn classify(&mut self, c: u8, sc: i32, start_pos: usize, mut end_pos: usize) -> i32 {
        let number = c == b'.'
            || is_digit(c)
            || (c == b'-'
                && end_pos < self.end
                && (self.text[end_pos].cast_signed()) >= 0
                && (self.text[end_pos] == b'.' || is_digit(self.text[end_pos])));
        if !number {
            if !is_alpha(c) {
                return sc;
            }
            let start = self.pos - 1;
            while self.pos < self.end {
                let ch = self.text[self.pos];
                if ch != b'_' && !(is_alpha(ch) || is_digit(ch)) {
                    break;
                }
                self.pos += 1;
            }
            self.ident = self.text[start..self.pos].to_vec();
            return TOKEN_IDENT;
        }
        let mut has_dot = c == b'.';
        while end_pos < self.end {
            let ch = self.text[end_pos];
            if ch == b'.' {
                has_dot = true;
            } else if ch != b'x' && !is_digit(ch) {
                break;
            }
            end_pos += 1;
            self.pos = end_pos;
        }
        let s = &self.text[start_pos..end_pos];
        if has_dot {
            self.float_value = framework::xglobal::parse_float_english(s).to_f32_lossy();
            TOKEN_FLOAT
        } else {
            self.uint_value = strtoul0(s);
            TOKEN_INT
        }
    }
}
