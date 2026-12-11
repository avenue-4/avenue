//! The printf float conversions (`%f %F %e %E %g %G`) in pure Rust, byte for byte as the macOS C
//! library prints them in the "C" locale. No C runtime or locale is involved, so every host prints
//! the same text: the decimal point is always '.', and the digits are the exact decimal value of the
//! double rounded half to even (Rust's fixed-precision formatting is exact with that tie rule, as
//! the macOS and glibc formatters are; the MSVC CRT rounds some ties away from zero instead).

/// Flags, width and precision of one conversion.
#[derive(Clone, Copy, Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    prec: Option<usize>,
}

/// Formats `fmt` with `v` as its one double argument, as `sprintf` in the "C" locale does.
/// Bytes outside conversions are copied, `%%` prints '%', and every float conversion
/// `%[flags][width][.precision][h|l|L]conv` prints `v` (flags `- + space # 0`; a bare `.` is
/// precision 0). A '%' followed by anything else is copied as written (it would read an argument
/// the caller never passes).
pub fn format_one_f64(fmt: &[u8], v: f64) -> Vec<u8> {
    let mut out = Vec::with_capacity(fmt.len() + 16);
    let mut i = 0;
    while i < fmt.len() {
        if fmt[i] != b'%' {
            out.push(fmt[i]);
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        if fmt.get(i) == Some(&b'%') {
            out.push(b'%');
            i += 1;
            continue;
        }
        let mut spec = Spec::default();
        while let Some(&f) = fmt.get(i) {
            match f {
                b'-' => spec.left = true,
                b'+' => spec.plus = true,
                b' ' => spec.space = true,
                b'#' => spec.alt = true,
                b'0' => spec.zero = true,
                _ => break,
            }
            i += 1;
        }
        spec.width = read_number(fmt, &mut i);
        if fmt.get(i) == Some(&b'.') {
            i += 1;
            spec.prec = Some(read_number(fmt, &mut i));
        }
        while matches!(fmt.get(i), Some(b'h' | b'l' | b'L')) {
            i += 1;
        }
        match fmt.get(i) {
            Some(&conv @ (b'f' | b'F' | b'e' | b'E' | b'g' | b'G')) => {
                i += 1;
                out.extend_from_slice(&convert(spec, conv, v));
            }
            _ => out.extend_from_slice(&fmt[start..i]),
        }
    }
    out
}

/// Reads a run of decimal digits at `*i` (0 when there is none) and moves past it.
fn read_number(fmt: &[u8], i: &mut usize) -> usize {
    let mut n = 0usize;
    while let Some(&d) = fmt.get(*i).filter(|d| d.is_ascii_digit()) {
        n = n.saturating_mul(10).saturating_add(usize::from(d - b'0'));
        *i += 1;
    }
    n
}

/// One float conversion with its sign and padding. A negative value (also -0.0) gets '-', a
/// positive one '+' with the `+` flag or ' ' with the space flag. NaN prints "nan" with no sign at
/// all and infinity "inf" (upper case for `F E G`); both are padded with spaces, never zeros.
fn convert(spec: Spec, conv: u8, v: f64) -> Vec<u8> {
    let upper = conv.is_ascii_uppercase();
    let sign = if v.is_nan() {
        None
    } else if v.is_sign_negative() {
        Some(b'-')
    } else if spec.plus {
        Some(b'+')
    } else if spec.space {
        Some(b' ')
    } else {
        None
    };
    let finite = v.is_finite();
    let body: Vec<u8> = if v.is_nan() {
        if upper { b"NAN".to_vec() } else { b"nan".to_vec() }
    } else if v.is_infinite() {
        if upper { b"INF".to_vec() } else { b"inf".to_vec() }
    } else {
        let a = v.abs();
        let p = spec.prec.unwrap_or(6);
        match conv.to_ascii_lowercase() {
            b'f' => fixed(a, p, spec.alt),
            b'e' => exponent(a, p, spec.alt, upper),
            _ => general(a, p, spec.alt, upper),
        }
    };
    let zero = spec.zero && !spec.left && finite;
    let pad = spec.width.saturating_sub(body.len() + usize::from(sign.is_some()));
    let mut out = Vec::with_capacity(body.len() + pad + 1);
    if !spec.left && !zero {
        out.resize(pad, b' ');
    }
    out.extend(sign);
    if zero {
        out.resize(out.len() + pad, b'0');
    }
    out.extend_from_slice(&body);
    if spec.left {
        out.resize(out.len() + pad, b' ');
    }
    out
}

/// `%f` of a non-negative finite value: `p` decimals; `#` keeps the point when `p` is 0.
fn fixed(a: f64, p: usize, alt: bool) -> Vec<u8> {
    let mut s = format!("{a:.p$}").into_bytes();
    if alt && p == 0 {
        s.push(b'.');
    }
    s
}

/// The decimal exponent of `a` written with `p` decimals in exponent form (after rounding).
fn rounded_exponent(a: f64, p: usize) -> (String, i64) {
    let s = format!("{a:.p$e}");
    let e = s.rfind('e').expect("exponent form has an 'e'");
    let x = s[e + 1..].parse::<i64>().expect("the exponent is an integer");
    (s[..e].to_string(), x)
}

/// `%e` of a non-negative finite value: one digit, `p` decimals, and an exponent of at least two
/// digits with its sign ("1.500000e+00"); `#` keeps the point when `p` is 0.
fn exponent(a: f64, p: usize, alt: bool, upper: bool) -> Vec<u8> {
    let (mantissa, x) = rounded_exponent(a, p);
    let mut s = mantissa.into_bytes();
    if alt && p == 0 {
        s.push(b'.');
    }
    s.push(if upper { b'E' } else { b'e' });
    s.push(if x < 0 { b'-' } else { b'+' });
    s.extend_from_slice(format!("{:02}", x.unsigned_abs()).as_bytes());
    s
}

/// `%g` of a non-negative finite value: `p` significant digits (0 counts as 1). With X the
/// exponent the `%e` form would have, `%f` with `p - 1 - X` decimals when `-4 <= X < p`, else `%e`
/// with `p - 1` decimals; without `#`, trailing zeros of the fraction and a bare point go.
fn general(a: f64, p: usize, alt: bool, upper: bool) -> Vec<u8> {
    let p = p.max(1);
    let (_, x) = rounded_exponent(a, p - 1);
    let p_signed = i64::try_from(p).unwrap_or(i64::MAX);
    let mut s = if (-4..p_signed).contains(&x) {
        let decimals = usize::try_from(p_signed - 1 - x).expect("X < p");
        fixed(a, decimals, alt)
    } else {
        exponent(a, p - 1, alt, upper)
    };
    if !alt {
        let mantissa_end = s.iter().position(|&c| c == b'e' || c == b'E').unwrap_or(s.len());
        if s[..mantissa_end].contains(&b'.') {
            let mut end = mantissa_end;
            while s[end - 1] == b'0' {
                end -= 1;
            }
            if s[end - 1] == b'.' {
                end -= 1;
            }
            s.drain(end..mantissa_end);
        }
    }
    s
}

#[cfg(test)]
mod tests;
