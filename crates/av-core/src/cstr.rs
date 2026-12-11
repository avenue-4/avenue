//! String-to-number conversion shared by `strtoul`, `strtol`, `atoi` and `strtod`, plus the radix guess used by `rz_convert_to_uint_ptr`, as one safe implementation.
//! This replaces several earlier private copies, some of which called the host's libc.
//! Strings are byte slices. The end of the slice and the first NUL byte both end the C string, so a `EngineString`'s bytes can be passed as they are.
//! Semantics follow the 64-bit (LP64) C library: `unsigned long` and `long` are 64 bits.
//! Leading whitespace is skipped: space, `\t`, `\n`, `\v`, `\f` and `\r`, as in the C locale's `isspace`.
//! One optional `+` or `-` is accepted.
//! Base 0 reads `0x`/`0X` as 16, a leading `0` as 8, and anything else as 10. Base 16 also accepts the `0x` prefix. The prefix counts only when a hex digit follows it, so `"0xg"` converts the `"0"`.
//! Digits stop at the first byte that is not a digit of the base. Letters are digits above 9, case-insensitive, up to base 36.
//! On overflow, digits are still consumed and the result is `ULONG_MAX` for `strtoul`, or `LONG_MAX`/`LONG_MIN` for `strtol`. A `-` on an in-range `strtoul` value negates it in unsigned arithmetic.
//! If nothing converts, the value is 0 and the end index is 0 (`endptr == nptr`).
//! The end index is the position of the first byte not consumed.
//! `strtod` is correctly rounded, as Rust's float parser is. It accepts `inf`/`infinity`, `nan` with an `(n-char-seq)` payload, and hexadecimal floats.
//! The tests check these results against recorded reference outputs.
//! The implementation is fixed to the C locale. Only a comma-decimal locale would behave differently.

/// `isspace()` of the C locale for the ASCII range (`__DefaultRuneLocale` bit 0x4000); bytes
/// >= 0x80 are negative `char`s, never spaces.
use framework::cast::*;
#[inline]
pub fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// The C string a byte buffer holds: up to the first NUL (all of it when there is none).
#[inline]
pub fn c_str(b: &[u8]) -> &[u8] {
    match b.iter().position(|&c| c == 0) {
        Some(n) => &b[..n],
        None => b,
    }
}

/// What the integer scan found: the magnitude, whether it overflowed 64 bits, the sign, and the
/// end index (0 when no digit was converted).
struct IntScan {
    mag: u64,
    overflow: bool,
    neg: bool,
    end: usize,
}

/// The scan both `strtoul` and `strtol` share: space, sign, prefix, digits.
fn scan_int(s: &[u8], base: u32) -> IntScan {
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
    let mut base = base;
    if (base == 0 || base == 16) && at(i) == b'0' && (at(i + 1) | 0x20) == b'x' && at(i + 2).is_ascii_hexdigit() {
        i += 2;
        base = 16;
    }
    if base == 0 {
        base = if at(i) == b'0' { 8 } else { 10 };
    }
    if !(2..=36).contains(&base) {
        // EINVAL: nothing converts.
        return IntScan { mag: 0, overflow: false, neg, end: 0 };
    }
    let start = i;
    let mut mag: u64 = 0;
    let mut overflow = false;
    while let Some(d) = (at(i) as char).to_digit(base) {
        match mag.checked_mul(u64::from(base)).and_then(|x| x.checked_add(u64::from(d))) {
            Some(x) if !overflow => mag = x,
            _ => overflow = true,
        }
        i += 1;
    }
    if i == start {
        return IntScan { mag: 0, overflow: false, neg, end: 0 };
    }
    IntScan { mag, overflow, neg, end: i }
}

/// libc `strtoul(s, &end, base)`: the value and the index where the conversion stopped.
pub fn strtoul(s: &[u8], base: u32) -> (u64, usize) {
    let r = scan_int(s, base);
    let v = if r.overflow {
        u64::MAX
    } else if r.neg {
        r.mag.wrapping_neg()
    } else {
        r.mag
    };
    (v, r.end)
}

/// libc `strtol(s, &end, base)` (64-bit `long`): saturates at `i64::MIN`/`i64::MAX`.
pub fn strtol(s: &[u8], base: u32) -> (i64, usize) {
    let r = scan_int(s, base);
    let v = if r.neg {
        if r.overflow || r.mag > 1 << 63 { i64::MIN } else { (r.mag.cast_signed()).wrapping_neg() }
    } else if r.overflow || r.mag > i64::MAX as u64 {
        i64::MAX
    } else {
        r.mag.cast_signed()
    };
    (v, r.end)
}

/// libc `atoi(s)` = `(int)strtol(s, NULL, 10)`: saturates as a `long`, then keeps the low 32 bits.
pub fn atoi(s: &[u8]) -> i32 {
    strtol(s, 10).0.trunc::<i32>()
}

/// libc `atol(s)` = `strtol(s, NULL, 10)`.
pub fn atol(s: &[u8]) -> i64 {
    strtol(s, 10).0
}

/// libc `atof(s)` = `strtod(s, NULL)`.
pub fn atof(s: &[u8]) -> f64 {
    strtod(s).0
}

/// Chooses the radix, then converts with `strtoul(s, NULL, base)`.
/// Base 16 when the string starts with `0x`/`0X`, or when an `A-F`/`a-f` byte appears before the first byte that is not a digit. Base 10 otherwise.
/// Callers that keep 32 bits truncate the result.
pub fn convert_to_uint_ptr(s: &[u8]) -> u64 {
    let b = c_str(s);
    let base = if b.first() == Some(&b'0') && b.get(1).is_some_and(|c| c | 0x20 == b'x') {
        16
    } else {
        let mut base = 10;
        for &c in b {
            if c.is_ascii_hexdigit() && !c.is_ascii_digit() {
                base = 16;
                break;
            }
            if !c.is_ascii_digit() {
                break;
            }
        }
        base
    };
    strtoul(b, base).0
}

/// libc `strtod(s, &end)` of the Mac: leading spaces, sign, `inf`/`infinity`, `nan` with an
/// optional `(n-char-seq)` payload, hexadecimal floats (correctly rounded, any number of digits),
/// or the longest decimal prefix (correctly rounded). Returns the value and the end index; when
/// nothing converts, `(0.0, 0)`.
pub fn strtod(s: &[u8]) -> (f64, usize) {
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
    let sign = |v: f64| if neg { -v } else { v };
    let rest = &s[i..];
    let ci = |p: &[u8]| rest.len() >= p.len() && rest[..p.len()].eq_ignore_ascii_case(p);
    if ci(b"inf") {
        let n = if ci(b"infinity") { 8 } else { 3 };
        return (sign(f64::INFINITY), i + n);
    }
    if ci(b"nan") {
        let (bits, n) = nan_bits(&rest[3..]);
        return (sign(f64::from_bits(bits)), i + 3 + n);
    }
    if rest.len() >= 2 && rest[0] == b'0' && (rest[1] | 0x20) == b'x' {
        // "0x" without hex digits converts the "0".
        return match hex_float(&rest[2..]) {
            Some((v, n)) => (sign(v), i + 2 + n),
            None => (sign(0.0), i + 1),
        };
    }
    // Longest decimal prefix: digits [. digits] [e [sign] digits].
    let mut j = 0;
    let mut digits = 0;
    while j < rest.len() && rest[j].is_ascii_digit() {
        j += 1;
        digits += 1;
    }
    if j < rest.len() && rest[j] == b'.' {
        j += 1;
        while j < rest.len() && rest[j].is_ascii_digit() {
            j += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return (0.0, 0);
    }
    if j < rest.len() && (rest[j] | 0x20) == b'e' {
        let mut k = j + 1;
        if k < rest.len() && (rest[k] == b'+' || rest[k] == b'-') {
            k += 1;
        }
        if k < rest.len() && rest[k].is_ascii_digit() {
            while k < rest.len() && rest[k].is_ascii_digit() {
                k += 1;
            }
            j = k;
        }
    }
    let text = std::str::from_utf8(&rest[..j]).unwrap_or("0");
    (sign(text.parse::<f64>().unwrap_or(0.0)), i + j)
}

/// The NaN strtod returns for "nan" followed by `after`, and how many bytes of `after` it
/// consumed: the quiet NaN 0x7FF8000000000000, OR'ed with the low 52 bits of the payload when
/// `after` is "(seq)" (up to the first ')'). The payload is `seq` read as a whole number: "0x" +
/// hex digits, '0' + octal digits, or decimal digits, wrapping on overflow; any other character
/// (sign, space, "0X", '.') makes it 0, and without a ')' there is no payload and nothing is
/// consumed.
fn nan_bits(after: &[u8]) -> (u64, usize) {
    let mut bits = 0x7FF8_0000_0000_0000u64;
    let mut used = 0;
    if after.first() == Some(&b'(')
        && let Some(close) = after.iter().position(|&c| c == b')')
    {
        bits |= nan_payload(&after[1..close]) & 0x000F_FFFF_FFFF_FFFF;
        used = close + 1;
    }
    (bits, used)
}

fn nan_payload(seq: &[u8]) -> u64 {
    let (digits, base) = if seq.len() >= 2 && seq[0] == b'0' && seq[1] == b'x' {
        (&seq[2..], 16)
    } else if seq.first() == Some(&b'0') {
        (&seq[1..], 8)
    } else {
        (seq, 10)
    };
    let mut v: u64 = 0;
    for &c in digits {
        let Some(d) = (c as char).to_digit(base) else { return 0 };
        v = v.wrapping_mul(u64::from(base)).wrapping_add(u64::from(d));
    }
    v
}

/// The hexadecimal float after "0x": digits with an optional '.', then an optional binary
/// exponent `p[sign]digits` (ignored without digits). `None` when there is no hex digit;
/// otherwise the value and the bytes consumed. Up to 16 significant digits are kept exactly, the
/// others only as a sticky bit, then the value is rounded to nearest-even once (subnormals
/// included), as libc does.
fn hex_float(b: &[u8]) -> Option<(f64, usize)> {
    let mut m: u64 = 0;
    let mut nd = 0;
    let mut exp: i64 = 0;
    let mut sticky = false;
    let mut any = false;
    let mut dot = false;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'.' && !dot {
            dot = true;
            i += 1;
            continue;
        }
        let Some(d) = (c as char).to_digit(16) else { break };
        any = true;
        if m == 0 && d == 0 {
            // a leading zero only moves the point
            if dot {
                exp -= 4;
            }
        } else if nd < 16 {
            m = (m << 4) | u64::from(d);
            nd += 1;
            if dot {
                exp -= 4;
            }
        } else {
            sticky |= d != 0;
            if !dot {
                exp += 4;
            }
        }
        i += 1;
    }
    if !any {
        return None;
    }
    if i < b.len() && (b[i] | 0x20) == b'p' {
        let mut k = i + 1;
        let mut eneg = false;
        if k < b.len() && (b[k] == b'+' || b[k] == b'-') {
            eneg = b[k] == b'-';
            k += 1;
        }
        if k < b.len() && b[k].is_ascii_digit() {
            let mut e: i64 = 0;
            while k < b.len() && b[k].is_ascii_digit() {
                e = (e * 10 + i64::from(b[k] - b'0')).min(1 << 30);
                k += 1;
            }
            exp += if eneg { -e } else { e };
            i = k;
        }
    }
    if m == 0 {
        return Some((0.0, i));
    }
    Some((round_binary(m, exp, sticky), i))
}

/// `(m + sticky) * 2^e2` rounded to the nearest f64 (ties to even).
fn round_binary(m: u64, e2: i64, sticky: bool) -> f64 {
    let nbits = 64 - i64::from(m.leading_zeros());
    let top = e2 + nbits - 1; // exponent of the leading bit
    if top > 1023 {
        return f64::INFINITY;
    }
    // significand bits available at this magnitude (53, fewer when subnormal)
    let p = if top >= -1022 { 53 } else { top + 1075 };
    if p < 0 {
        return 0.0;
    }
    if p == 0 {
        // [2^-1075, 2^-1074): exactly half the smallest subnormal ties to 0
        return if m.is_power_of_two() && !sticky { 0.0 } else { f64::from_bits(1) };
    }
    let q = if nbits > p {
        let sh = (nbits - p).trunc::<u32>();
        let q = m >> sh;
        let rem = m & ((1u64 << sh) - 1);
        let half = 1u64 << (sh - 1);
        q + u64::from(rem > half || (rem == half && (sticky || q & 1 == 1)))
    } else {
        m << (p - nbits)
    };
    // the value is q * 2^(top - p + 1), exactly representable (q <= 2^53)
    let lsb = top - p + 1;
    q.to_f64_lossy() * pow2(lsb)
}

/// 2^n as an f64, for -1074 <= n <= 1023.
fn pow2(n: i64) -> f64 {
    if n >= -1022 { f64::from_bits(((n + 1023).cast_unsigned()) << 52) } else { f64::from_bits(1u64 << (n + 1074)) }
}

#[cfg(test)]
mod tests;
