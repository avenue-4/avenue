//! Trims a printed float in place.

/// Trims trailing zeros from the mantissa of a printed float in place. Zeros after the last '.' and before the last 'e'/'E' (or the end) are removed, and a '.' left dangling at the end is removed too. If only '0' and '.' remain, or nothing, the first byte is overwritten with '0'.
/// Each removed zero shifts the tail left, terminator included, so `s` needs `len + 1` bytes, because `s[len]` is read.
/// Preserved quirks: without a '.', the trailing zeros of an integer are also removed ("100" -> "1"), and a '.' before an exponent is kept ("1.000e+05" -> "1.e+05").
use framework::cast::*;
pub fn remove_unnecessary_floating_point_digits(s: &mut [u8], len: i32) {
    let mut len = len;
    if len == 0 {
        return;
    }
    let mut i = 0i32;
    if len > 0 {
        let mut exp = -1i32;
        let mut dot = -1i32;
        for k in 0..len {
            let c = s[k.wrap::<usize>()];
            if c == b'.' {
                dot = k;
            }
            if c == b'E' || c == b'e' {
                exp = k;
            }
        }
        let first = if dot >= 0 { dot + 1 } else { 0 };
        let mut end = if exp < 0 { len } else { exp };
        let mut n = i64::from(len);
        while end > first {
            if s[(end - 1).wrap::<usize>()] != b'0' {
                break;
            }
            end -= 1;
            let mut k = i64::from(end);
            while k < n {
                s[k.wrap::<usize>()] = s[(k + 1).wrap::<usize>()];
                k += 1;
            }
            n -= 1;
        }
        len = n.trunc::<i32>();
        if dot >= 0 && dot == len - 1 {
            s[dot.wrap::<usize>()] = 0;
            len = dot;
        }
        while i < len {
            match s[i.wrap::<usize>()] {
                b'0' | b'.' => i += 1,
                _ => break,
            }
        }
    }
    if i != len {
        return;
    }
    s[0] = b'0';
}
