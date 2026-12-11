use crate::cast::*;

use crate::Object;

/// Interface ID of `StringInterface`, as matched by the interface lookup. An earlier value, 0x89B7DB24, was wrong; nothing requests it.
pub const IID_IGZSTRING: u32 = 0x089B_7DC8;

/// The engine's string type, backed by Rust's `String` while keeping the engine's interface.
/// The engine's own version is a refcounted small-string-optimized type: inline buffer up to ~22 bytes, heap above that.
pub struct EngineString {
    data: String,
}

impl EngineString {
    pub fn new() -> Self {
        Self { data: String::new() }
    }

    // Infallible constructor taking `&str`; the std trait returns a `Result`, which callers do not want.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        Self { data: s.to_string() }
    }

    pub fn copy_from(&mut self, other: &EngineString) {
        self.data = other.data.clone();
    }

    pub fn strncpy(&mut self, s: &str, len: usize) {
        self.data = s[..len.min(s.len())].to_string();
    }

    pub fn strcat(&mut self, s: &str) {
        self.data.push_str(s);
    }

    pub fn begins_with(&self, prefix: &str) -> bool {
        self.data.starts_with(prefix)
    }

    pub fn ends_with(&self, suffix: &str) -> bool {
        self.data.ends_with(suffix)
    }

    pub fn make_lower(&mut self) {
        self.data = self.data.to_lowercase();
    }

    pub fn make_upper(&mut self) {
        self.data = self.data.to_uppercase();
    }

    pub fn trim(&mut self) {
        let trimmed = self.data.trim().to_string();
        self.data = trimmed;
    }

    pub fn to_char(&self) -> &str {
        &self.data
    }

    pub fn strlen(&self) -> usize {
        self.data.len()
    }

    pub fn is_equal(&self, other: &EngineString, case_sensitive: bool) -> bool {
        if case_sensitive { self.data == other.data } else { self.data.eq_ignore_ascii_case(&other.data) }
    }

    pub fn is_equal_str(&self, other: &str, case_sensitive: bool) -> bool {
        if case_sensitive { self.data == other } else { self.data.eq_ignore_ascii_case(other) }
    }

    pub fn compare_to(&self, other: &EngineString, case_sensitive: bool) -> std::cmp::Ordering {
        if case_sensitive {
            self.data.cmp(&other.data)
        } else {
            self.data.to_lowercase().cmp(&other.data.to_lowercase())
        }
    }

    pub fn resize(&mut self, new_len: usize) {
        self.data.truncate(new_len);
        while self.data.len() < new_len {
            self.data.push('\0');
        }
    }

    pub fn append(&mut self, s: &str) {
        self.data.push_str(s);
    }

    pub fn insert(&mut self, pos: usize, s: &str) {
        self.data.insert_str(pos.min(self.data.len()), s);
    }

    pub fn replace(&mut self, pos: usize, s: &str) {
        if pos < self.data.len() {
            let end = (pos + s.len()).min(self.data.len());
            self.data.replace_range(pos..end, s);
        }
    }

    /// `SplitTokenDelimited` — split by delimiter, matching original behavior
    pub fn split_token_delimited(&self, delim: char) -> Vec<EngineString> {
        self.data.split(delim).map(EngineString::from_str).collect()
    }

    pub fn as_str(&self) -> &str {
        &self.data
    }
}

impl Object for EngineString {
    // interface answers IID 1 and the StringInterface IID with `this`. A plain `EngineString` value has no `Rc` identity, so its COM faces come from [`SharedString`].
}

impl std::fmt::Display for EngineString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.data)
    }
}

impl From<&str> for EngineString {
    fn from(s: &str) -> Self {
        Self::from_str(s)
    }
}

/// One variadic argument of [`rz_sprintf`], as the original's `va_arg` reads it.
/// `Int` is the 64-bit register: `%d`/`%c`/`*` take its low 32 bits, `%hd` its low
/// 16, `%ld`/`%lld`/`%I64d` all of it.
#[derive(Clone, Copy, Debug)]
pub enum SprintfArg<'a> {
    Int(u64),
    Double(f64),
    /// `char*` of `%s`: the bytes up to the first NUL (or the slice end) are the string.
    Str(&'a [u8]),
    /// `void*` of `%p`.
    Ptr(u64),
    /// `int*` of `%n`.
    Count(&'a std::cell::Cell<i32>),
}

pub mod c_float;

/// `snprintf(buf, n, fmt, v)` of one double in the "C" locale, whatever locale the process runs in
/// and whatever C runtime the host has: the decimal point is always '.', as on an English install
/// of the game, and the digits are the macOS C library's (see [`c_float`]). Every float `snprintf`
/// of the port goes through here.
pub mod c_locale {
    use std::ffi::{c_char, c_int};

    /// Writes at most `n - 1` bytes of the text and a NUL (nothing when `n` is 0) and returns the
    /// full length of the text, as C99 `snprintf` does.
    ///
    /// # Safety
    /// `buf` has at least `n` writable bytes, `fmt` is NUL-terminated and consumes exactly one double.
    pub unsafe fn snprintf_f64(buf: *mut c_char, n: usize, fmt: *const c_char, v: f64) -> c_int {
        // SAFETY: the caller guarantees `fmt` is NUL-terminated.
        let fmt = unsafe { std::ffi::CStr::from_ptr(fmt) };
        let text = super::c_float::format_one_f64(fmt.to_bytes(), v);
        if n > 0 {
            // SAFETY: the caller guarantees `buf` has at least `n` writable bytes.
            let out = unsafe { std::slice::from_raw_parts_mut(buf.cast::<u8>(), n) };
            let k = text.len().min(n - 1);
            out[..k].copy_from_slice(&text[..k]);
            out[k] = 0;
        }
        c_int::try_from(text.len()).unwrap_or(c_int::MAX)
    }
}

/// `snprintf(buf, cap - 1, fmt, v)` of the float conversions in the "C" locale. Returns the
/// would-be length and the bytes written (without the NUL).
fn c_snprintf_f64(fmt: &[u8], v: f64, cap: usize) -> (usize, Vec<u8>) {
    let mut text = c_float::format_one_f64(fmt, v);
    let r = text.len();
    let n = cap.saturating_sub(1);
    text.truncate(r.min(n.saturating_sub(1)));
    (r, text)
}

/// Formats like printf, on bytes. `prev_len` is the length of the string before the call; all `%n` stores use it, reading the string's old contents, not the output.
/// Per conversion: flags `-` `0` `+` ` ` `#` (a `%` among them prints '%'); width (digits or `*`); precision (`.` then digits or `*`; a bare `.` is -1, "none"); length `h`, `l`, `ll`, `I64`. Then:
/// - `e E f g G`: C's `snprintf` of "%[#][.prec]conv" ([`c_float`], the macOS C library's text) on |v| into a buffer that starts at 64 bytes and doubles while the result does not fit; `snprintf` gets `cap - 1`, so a result of exactly `cap - 1` bytes keeps a NUL as its last byte (kept deliberately). The capacity carries over to the next float of the same call. Sign by `v < 0.0`.
/// - `d i` (signed) and `X o u x`: libc of "%[h|l|ll]conv", a negative signed value negated and printed as 'u'; precision is zeros from the glyph count; `#` puts "0"/"0x"/"0X" (also on 0) after the padding.
/// - `c`: one byte; `p`: "%p"; `s`: up to `prec` characters (`GetCharLength`, UTF-8); `n`: `*arg = prev_len`, then the next conversion.
/// - Anything else (also `C`, `S`, `F`): empty, padded, and the letter is printed as text afterwards.
///   Width counts glyphs (`GetGlyphCountFromString`, UTF-8) and pads with '0' when the `0` flag is set (cleared by `-`), with ' ' otherwise; `-` puts the spaces after. The sign comes before zero padding and after space padding; `+` beats ` `.
///   Arguments are taken in order; one of the wrong kind panics (undefined behaviour in the original).
///   A format that ends inside a conversion reads as if NUL followed it.
pub fn sprintf(prev_len: usize, format: &[u8], args: &[SprintfArg]) -> Vec<u8> {
    use crate::xglobal::{get_char_length, get_glyph_count_from_string};
    let fmt_at = |i: usize| -> u8 { format.get(i).copied().unwrap_or(0) };
    let mut next_arg = 0usize;
    macro_rules! take {
        () => {{
            let a = *args.get(next_arg).expect("cRZString::Sprintf: va_arg past the last argument");
            next_arg += 1;
            a
        }};
    }
    macro_rules! take_int {
        () => {{
            match take!() {
                SprintfArg::Int(v) => v,
                SprintfArg::Ptr(v) => v,
                a => panic!("cRZString::Sprintf: integer va_arg on {a:?}"),
            }
        }};
    }
    let mut out: Vec<u8> = Vec::new();
    // l184: the conversion buffer (64 bytes on the stack, doubled on the heap).
    let mut cap: usize = 64;
    let mut a2 = 0usize;
    loop {
        // L100018af8: literal run.
        let c = fmt_at(a2);
        if c == 0 {
            break;
        }
        if c != b'%' {
            let start = a2;
            let mut e = a2 + 1;
            while fmt_at(e) != 0 && fmt_at(e) != b'%' {
                e += 1;
            }
            out.extend_from_slice(&format[start..e]);
            a2 = e;
            continue;
        }
        a2 += 1;
        let (mut zero, mut left, mut alt, mut plus, mut space) = (false, false, false, false, false);
        let mut spec;
        let mut percent = false;
        loop {
            spec = fmt_at(a2);
            a2 += 1;
            match spec {
                b'-' => left = true,
                b'0' => zero = true,
                b'+' => plus = true,
                b' ' => space = true,
                b'#' => alt = true,
                b'%' => {
                    percent = true;
                    break;
                }
                _ => break,
            }
        }
        if percent {
            out.push(b'%');
            continue;
        }
        // L100018b7f: width.
        let width: i32;
        if spec == b'*' {
            width = (take_int!().trunc::<u32>()).cast_signed();
            spec = fmt_at(a2);
            a2 += 1;
        } else if spec.wrapping_sub(b'0') <= 9 {
            let mut w = 0i32;
            loop {
                w = w.wrapping_mul(10).wrapping_add(i32::from(spec) - 48);
                spec = fmt_at(a2);
                a2 += 1;
                if spec.wrapping_sub(b'0') >= 10 {
                    break;
                }
            }
            width = w;
        } else {
            width = -1;
        }
        // Precision.
        let mut prec: i32 = -1;
        if spec == b'.' {
            spec = fmt_at(a2);
            if spec == b'*' {
                prec = (take_int!().trunc::<u32>()).cast_signed();
                spec = fmt_at(a2 + 1);
                a2 += 2;
            } else {
                a2 += 1;
                if spec.wrapping_sub(b'0') <= 9 {
                    let mut p = 0i32;
                    loop {
                        p = p.wrapping_mul(10).wrapping_add(i32::from(spec) - 48);
                        spec = fmt_at(a2);
                        a2 += 1;
                        if spec.wrapping_sub(b'0') >= 10 {
                            break;
                        }
                    }
                    prec = p;
                }
            }
        }
        // Length: 0 = h, 1 = none, 2 = l, 3 = ll / I64.
        let mut size = 1u8;
        match spec {
            b'h' => {
                spec = fmt_at(a2);
                a2 += 1;
                size = 0;
            }
            b'I' => {
                if fmt_at(a2) == b'6' && fmt_at(a2 + 1) == b'4' {
                    spec = fmt_at(a2 + 2);
                    a2 += 3;
                    size = 3;
                }
            }
            b'l' => {
                spec = fmt_at(a2);
                if spec == b'l' {
                    spec = fmt_at(a2 + 1);
                    a2 += 2;
                    size = 3;
                } else {
                    a2 += 1;
                    size = 2;
                }
            }
            _ => {}
        }
        // `-` clears `0` (every conversion but %n).
        if spec != b'n' && left {
            zero = false;
        }
        let body: Vec<u8>;
        let mut is_int = false; // v52
        let mut signed = false; // v53
        let mut neg = false; // v41
        let mut conv = spec; // l1273
        match spec {
            b'n' => {
                match take!() {
                    SprintfArg::Count(c) => c.set(prev_len.trunc::<i32>()),
                    a => panic!("cRZString::Sprintf: %n on {a:?}"),
                }
                continue;
            }
            b'E' | b'G' | b'e' | b'f' | b'g' => {
                let mut f = vec![b'%'];
                if alt {
                    f.push(b'#');
                }
                if prec >= 0 {
                    f.push(b'.');
                    f.extend_from_slice(prec.to_string().as_bytes());
                }
                f.push(spec);
                let mut v = match take!() {
                    SprintfArg::Double(v) => v,
                    a => panic!("cRZString::Sprintf: double va_arg on {a:?}"),
                };
                neg = v < 0.0;
                if neg {
                    v = -v;
                }
                let (mut r, mut b) = c_snprintf_f64(&f, v, cap);
                while r >= cap {
                    cap *= 2;
                    (r, b) = c_snprintf_f64(&f, v, cap);
                }
                // r bytes of the buffer: the written ones and, when r == cap - 1, the NUL.
                b.resize(r, 0);
                body = b;
                signed = true;
            }
            b'd' | b'i' | b'X' | b'o' | b'u' | b'x' => {
                signed = matches!(spec, b'd' | b'i');
                let raw = take_int!();
                let text = match size {
                    3 | 2 => {
                        let mut x = raw;
                        if signed && (x.cast_signed()) < 0 {
                            x = (x.cast_signed()).wrapping_neg().cast_unsigned();
                            conv = b'u';
                            neg = true;
                        }
                        fmt_radix(x, conv)
                    }
                    1 => {
                        let mut x = raw.trunc::<u32>();
                        if signed && (x.cast_signed()) < 0 {
                            x = (x.cast_signed()).wrapping_neg().cast_unsigned();
                            conv = b'u';
                            neg = true;
                        }
                        fmt_radix(u64::from(x), conv)
                    }
                    _ => {
                        let mut x = raw.trunc::<u32>();
                        if signed && (x.trunc::<u16>().cast_signed()) < 0 {
                            x = i32::from((x.trunc::<u16>()).cast_signed()).wrapping_neg().cast_unsigned();
                            conv = b'u';
                            neg = true;
                        }
                        // "%h<conv>" of (short)x: the low 16 bits.
                        fmt_radix(u64::from(x.trunc::<u16>()), conv)
                    }
                };
                body = text;
                is_int = true;
            }
            b'c' => {
                body = vec![take_int!().trunc::<u8>()];
            }
            b'p' => {
                let p = take_int!();
                body = format!("{p:#x}").into_bytes();
            }
            b's' => {
                let sarg = match take!() {
                    SprintfArg::Str(s) => s,
                    a => panic!("cRZString::Sprintf: %s on {a:?}"),
                };
                let s = match sarg.iter().position(|&b| b == 0) {
                    Some(n) => &sarg[..n],
                    None => sarg,
                };
                let len = s.len();
                let n = if prec < 0 {
                    len
                } else if len == 0 || prec == 0 {
                    0
                } else {
                    let mut n = 0usize;
                    let mut k = 1i32;
                    loop {
                        let l = get_char_length(&s[n..], (len - n).trunc::<u32>(), -2) as usize;
                        n += l;
                        if l == 0 || n >= len {
                            break;
                        }
                        let more = k < prec;
                        k += 1;
                        if !more {
                            break;
                        }
                    }
                    n
                };
                body = s[..n.min(len)].to_vec();
            }
            _ => {
                // C, S and the rest: nothing, and the letter is read again as text.
                a2 -= 1;
                body = Vec::new();
            }
        }
        // L10001942e.
        let mut glyphs = get_glyph_count_from_string(&body, body.len().trunc::<u32>(), -2).cast_signed();
        let mut zeros = 0i32; // v56
        let mut prefix: &[u8] = &[];
        if is_int {
            zeros = if prec <= glyphs { 0 } else { prec - glyphs };
            if alt {
                match conv {
                    b'o' => {
                        glyphs += 1;
                        prefix = b"0";
                    }
                    b'X' => {
                        glyphs += 2;
                        prefix = b"0X";
                    }
                    b'x' => {
                        glyphs += 2;
                        prefix = b"0x";
                    }
                    _ => {}
                }
            }
        }
        let mut sign = 0u8; // l1275
        if signed {
            if neg {
                sign = b'-';
            } else {
                if !plus && space {
                    sign = b' ';
                }
                if plus {
                    sign = b'+';
                }
            }
            glyphs += i32::from(sign != 0);
            if zero && sign != 0 {
                out.push(sign);
            }
        }
        let pad;
        if width > 0 {
            pad = width.wrapping_sub(zeros).wrapping_sub(glyphs);
            if pad > 0 && !left {
                out.extend(std::iter::repeat_n(if zero { b'0' } else { b' ' }, pad.wrap::<usize>()));
            }
        } else {
            pad = 0;
        }
        if !zero && sign != 0 {
            out.push(sign);
        }
        out.extend_from_slice(prefix);
        if zeros != 0 {
            out.extend(std::iter::repeat_n(b'0', zeros.cast_unsigned() as usize));
        }
        out.extend_from_slice(&body);
        if pad > 0 && left {
            out.extend(std::iter::repeat_n(b' ', pad.wrap::<usize>()));
        }
    }
    out
}

/// `sprintf("%<conv>", x)` of the integer conversions (the value is already the
/// unsigned magnitude or the non-negative signed one).
fn fmt_radix(x: u64, conv: u8) -> Vec<u8> {
    match conv {
        b'o' => format!("{x:o}"),
        b'x' => format!("{x:x}"),
        b'X' => format!("{x:X}"),
        _ => format!("{x}"),
    }
    .into_bytes()
}

impl EngineString {
    /// Formats as [`rz_sprintf`] and assigns the result to this string. Because `EngineString` holds UTF-8, bytes that are not valid UTF-8 (a `%c` of 0xFF, a cut multi-byte character) become U+FFFD here; callers that need the raw bytes use [`rz_sprintf`].
    pub fn sprintf(&mut self, format: &[u8], args: &[SprintfArg]) -> &mut Self {
        let out = sprintf(self.data.len(), format, args);
        self.data = String::from_utf8_lossy(&out).into_owned();
        self
    }
}

#[cfg(test)]
mod tests;

impl Default for EngineString {
    /// Same as `EngineString::new()`: the empty string, refcount 0.
    fn default() -> Self {
        Self::new()
    }
}

/// The string interface that persistence, variant and property code reach through the interface lookup with the `StringInterface` IID. Methods take `&self` because COM objects alias; implementors keep the text in a `RefCell`.
/// Structure: `&str` replaces `const char*` (strings are UTF-8). Operations this port never calls (case-folding IsEqual/CompareTo, Insert, Replace, Find, `RFind`, and the varargs Sprintf) are not in the trait and remain on [`EngineString`].
pub trait StringInterface: Object {
    /// Assigns the text.
    // Mirrors the original interface method name; it assigns through `&self` (interior mutability).
    #[allow(clippy::wrong_self_convention)]
    fn from_char(&self, s: &str);
    /// Assigns the first `len` bytes of the text.
    // Mirrors the original interface method name; it assigns through `&self` (interior mutability).
    #[allow(clippy::wrong_self_convention)]
    fn from_char_n(&self, s: &str, len: u32);
    /// Returns the text as an owned String.
    fn to_char(&self) -> String;
    /// Returns the length of the text.
    fn strlen(&self) -> u32;
    /// Compares lengths first, then bytes. When `case_sensitive` is false, the bytes are compared case-folded.
    fn is_equal(&self, other: &dyn StringInterface, case_sensitive: bool) -> bool;
    /// Replaces this string's text with the other string's text.
    fn copy(&self, other: &dyn StringInterface);
    /// Resizes the text to `n` bytes, padding with NUL bytes when growing.
    fn resize(&self, n: u32);
    /// Appends the first `len` bytes of `s`.
    fn append_char(&self, s: &str, len: u32);
    /// Appends the other string's text.
    fn append(&self, other: &dyn StringInterface);
    /// Erases `len` bytes starting at byte `pos`.
    fn erase(&self, pos: u32, len: u32);
}
crate::interface_id!(dyn StringInterface = IID_IGZSTRING);

fn byte_prefix(s: &str, len: u32) -> String {
    let n = (len as usize).min(s.len());
    String::from_utf8_lossy(&s.as_bytes()[..n]).into_owned()
}

/// A counted COM object for [`EngineString`]: the `Rc` identity the interface lookup needs, since `EngineString` itself is a plain value. Faces: Object and `StringInterface`, in the order the interface lookup checks them.
pub struct SharedString {
    text: std::cell::RefCell<EngineString>,
}

impl SharedString {
    pub fn new(s: &str) -> std::rc::Rc<Self> {
        let obj = std::rc::Rc::new(SharedString { text: std::cell::RefCell::new(EngineString::from_str(s)) });
        crate::concrete_slot::publish_role(&(obj.clone() as std::rc::Rc<dyn StringInterface>));
        obj
    }
}

impl Object for SharedString {
    // AddRef/Release: the `Rc` (EngineString's count has no last-release action; nothing reads it).
    crate::interfaces! { SharedString {
        dyn crate::Object,
        dyn StringInterface,
    } }
}

impl StringInterface for SharedString {
    fn from_char(&self, s: &str) {
        self.text.borrow_mut().strncpy(s, s.len());
    }
    fn from_char_n(&self, s: &str, len: u32) {
        let t = byte_prefix(s, len);
        self.text.borrow_mut().strncpy(&t, t.len());
    }
    fn to_char(&self) -> String {
        self.text.borrow().as_str().to_owned()
    }
    fn strlen(&self) -> u32 {
        self.text.borrow().strlen().trunc::<u32>()
    }
    fn is_equal(&self, other: &dyn StringInterface, case_sensitive: bool) -> bool {
        let me = self.text.borrow();
        other.strlen() as usize == me.strlen() && me.is_equal_str(&other.to_char(), case_sensitive)
    }
    fn copy(&self, other: &dyn StringInterface) {
        self.from_char_n(&other.to_char(), other.strlen());
    }
    fn resize(&self, n: u32) {
        self.text.borrow_mut().resize(n as usize);
    }
    fn append_char(&self, s: &str, len: u32) {
        self.text.borrow_mut().append(&byte_prefix(s, len));
    }
    fn append(&self, other: &dyn StringInterface) {
        self.append_char(&other.to_char(), other.strlen());
    }
    fn erase(&self, pos: u32, len: u32) {
        let mut t = self.text.borrow_mut();
        let cur = t.as_str().to_owned();
        let p = (pos as usize).min(cur.len());
        let e = p.saturating_add(len as usize).min(cur.len());
        let mut b = cur.into_bytes();
        b.drain(p..e);
        let out = String::from_utf8_lossy(&b).into_owned();
        t.strncpy(&out, out.len());
    }
}

#[cfg(test)]
mod string_tests;
