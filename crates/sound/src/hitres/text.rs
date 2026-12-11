//! String and number helpers used by the serializers. The framework crate's `EngineString` is a simplified String without these, so they operate on byte strings.
//! Locale: the process locale is set from the environment, so under a locale whose decimal separator is a comma, float formatting and parsing would produce or expect a comma. This port is fixed to the "C" locale. Only the XML paths use these two (writing `AnyFloat32`, reading it back).

/// `isspace()` of the C locale for the ASCII range (__`DefaultRuneLocale` bit
/// 0x4000); bytes >= 0x80 are signed-negative chars, never spaces.
pub fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `isdigit()` as the code tests it: `c >= 0 && runetype[c] & 0x400`.
pub fn is_digit(c: u8) -> bool {
    c.is_ascii_digit()
}

/// `isxdigit()`: `c >= 0 && runetype[c] & 0x1_0000`.
pub fn is_xdigit(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

/// The C string a char buffer holds (up to the first NUL), as `strlen` /
/// `std::string(const char*)` see it.
pub fn c_str(b: &[u8]) -> &[u8] {
    match b.iter().position(|&c| c == 0) {
        Some(n) => &b[..n],
        None => b,
    }
}

/// Returns the text before the first occurrence of `sep` and removes it and the separator from `s`. When `sep` is not found the result is empty and `s` is left untouched, so once the separators run out every further call returns an empty result. A null or empty `sep` returns a copy of `s`.
pub fn split_token(s: &mut Vec<u8>, sep: &[u8]) -> Vec<u8> {
    if sep.is_empty() {
        return s.clone();
    }
    let Some(pos) = find(s, sep) else { return Vec::new() };
    let token = s[..pos].to_vec();
    s.drain(..pos + sep.len());
    token
}

/// `std::string::find(sep`, 0).
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

/// `ConvertToUintPtrA` truncated to the 32 bits the callers keep.
pub fn convert_to_u32(s: &[u8]) -> u32 {
    crate::rzutil::convert_to_uint32(&String::from_utf8_lossy(c_str(s)))
}

/// Parses hexadecimal text into a `u32`, using the shared core implementation.
pub fn atouint32_hex(s: &[u8]) -> u32 {
    crate::rzutil::atouint32_hex(&String::from_utf8_lossy(c_str(s)))
}

/// Skips spaces, an optional "0x"/"0X" prefix, then reads at most 16 hex digits, stopping at the first other character.
pub fn atouint64_hex(s: &[u8]) -> u64 {
    let s = c_str(s);
    let mut i = 0;
    while i < s.len() && is_space(s[i]) {
        i += 1;
    }
    if i + 1 < s.len() && s[i] == b'0' && (s[i + 1] | 0x20) == b'x' {
        i += 2;
    }
    let mut v: u64 = 0;
    for k in 0..16 {
        let Some(&c) = s.get(i + k) else { break };
        let d = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => break,
        };
        v = v.wrapping_mul(16).wrapping_add(u64::from(d));
    }
    v
}

/// Skips spaces, one optional sign, then reads decimal digits, accumulating them with wrapping arithmetic (no overflow checks).
pub fn atoi64(s: &[u8]) -> i64 {
    let s = c_str(s);
    let mut i = 0;
    while i < s.len() && is_space(s[i]) {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let mut v: i64 = 0;
    while i < s.len() && is_digit(s[i]) {
        v = v.wrapping_mul(10).wrapping_add(i64::from(s[i] - b'0'));
        i += 1;
    }
    if neg { v.wrapping_neg() } else { v }
}

/// Hand-rolled decimal float parser: skips spaces, reads a sign, integer digits (`v = v*10 + d`), then fraction digits (`m *= 0.1; v += d*m`), then `e`/`E`, an optional sign, and an integer exponent. The scale is `p = exp10(e)` from [`exp10_x86`], inverted when the exponent is negative, and `v *= p`.
/// Not correctly rounded. `0 * inf` (e.g. "0e400") gives the x86 default NaN 0xFFF8000000000000, and a leading '-' then flips its sign.
pub fn strtod_english(s: &[u8]) -> f64 {
    let s = c_str(s);
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while is_space(at(i)) {
        i += 1;
    }
    let mut neg = false;
    if at(i) == b'+' || at(i) == b'-' {
        neg = at(i) == b'-';
        i += 1;
    }
    let mut v = 0.0f64;
    while is_digit(at(i)) {
        v = v * 10.0 + f64::from(at(i) - b'0');
        i += 1;
    }
    if at(i) == b'.' {
        i += 1;
        let mut m = 1.0f64;
        while is_digit(at(i)) {
            m *= 0.1;
            v += f64::from(at(i) - b'0') * m;
            i += 1;
        }
    }
    if at(i) | 0x20 == b'e' {
        i += 1;
        let mut eneg = false;
        if at(i) == b'-' || at(i) == b'+' {
            eneg = at(i) == b'-';
            i += 1;
        }
        let mut e: i32 = 0;
        while is_digit(at(i)) {
            e = e.wrapping_mul(10).wrapping_add(i32::from(at(i) - b'0'));
            i += 1;
        }
        let mut p = exp10_x86(e);
        if eneg {
            p = 1.0 / p;
        }
        v = mul_x86(v, p);
    }
    if neg { -v } else { v }
}

/// The NaN an x86 SSE operation produces from non-NaN operands ("real
/// indefinite"); ARM produces 0x7FF8000000000000 instead.
pub const X86_DEFAULT_NAN: u64 = 0xFFF8_0000_0000_0000;

/// `mulsd` as the x86 game computes it (default NaN for 0 * inf).
fn mul_x86(a: f64, b: f64) -> f64 {
    let r = a * b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f64::from_bits(X86_DEFAULT_NAN) } else { r }
}

/// Computes 10^e for the integer exponents used by the English float parser, matching the `x86_64` libm: correctly rounded, except 10^126 and 10^304, which come out one ulp high. Checked for -400..400 against the `x86_64` system libm; outside that range the result is 0 or inf either way.
pub fn exp10_x86(e: i32) -> f64 {
    match e {
        126 => f64::from_bits(0x5A17_A2EC_C414_A040),
        304 => f64::from_bits(0x7F0D_2A1B_E404_8F91),
        _ => format!("1e{e}").parse::<f64>().unwrap_or(0.0),
    }
}

/// Behaves like libc `strtod` on macOS (see [`av_core::cstr::strtod`]): skips spaces, accepts a sign, "inf"/"infinity", "nan" with its payload, and hexadecimal floats, and parses the longest decimal prefix. Returns 0.0 when nothing converts. Reads the bytes up to the first NUL.
/// Checked against the `x86_64` libc with the probes in `libc_strtod_probes`.
pub fn strtod(s: &[u8]) -> f64 {
    av_core::cstr::strtod(c_str(s)).0
}

/// Formats like `"%f"` on macOS. The sign is decided by `0.0 > v`, so NaN and -0.0 get no minus sign. The digits come from the C `snprintf` with `"%f"`: 6 decimals, correctly rounded, "inf" / "-inf", and "nan" for every NaN whatever its sign.
pub fn fmt_f(v: f64) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf".into() } else { "inf".into() };
    }
    format!("{v:.6}")
}

#[cfg(test)]
mod tests;
