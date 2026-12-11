//! `source/snd/dev/cmn/SNDI_findprime.c`

/// Returns the `k` with `k*(k+1) == a`, otherwise the last `k` with `k*(k+1) < a`. Products wrap on overflow, as 32-bit integer multiplication does.
pub fn sndi_cheapsqrt(a: i32) -> i32 {
    if a == 0 {
        return 0;
    }
    let mut k: i32 = 0;
    let mut p: i32 = 0;
    loop {
        if p > a {
            return k.wrapping_sub(1);
        }
        let k1 = k.wrapping_add(1);
        p = k.wrapping_add(2).wrapping_mul(k1);
        k = k1;
        if p == a {
            return k1;
        }
    }
}

/// Returns the first `n >= max(a*b/1000, 3)` that has no divisor in `2..=cheapsqrt(n)+1`.
pub fn sndi_findprime(a: i32, b: i32) -> i32 {
    let v = a.wrapping_mul(b) / 1000;
    let mut n = if v > 2 { v } else { 3 };
    'next: loop {
        let r = sndi_cheapsqrt(n);
        // A non-positive bound makes this loop forever. That cannot happen for `n >= 3`, where `cheapsqrt(n) >= 1`.
        #[allow(clippy::empty_loop)]
        if r <= 0 {
            loop {}
        }
        let mut i = 1;
        loop {
            let d = i + 1;
            if n.wrapping_rem(d) == 0 {
                n = n.wrapping_add(1);
                continue 'next;
            }
            if r == i {
                return n;
            }
            i = d;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cheapsqrt_branches() {
        assert_eq!(sndi_cheapsqrt(0), 0);
        assert_eq!(sndi_cheapsqrt(-5), -1);
        assert_eq!(sndi_cheapsqrt(2), 1);
        assert_eq!(sndi_cheapsqrt(6), 2);
        assert_eq!(sndi_cheapsqrt(7), 2);
        assert_eq!(sndi_cheapsqrt(5), 1);
    }
    #[test]
    fn findprime_branches() {
        assert_eq!(sndi_findprime(0, 0), 3);
        assert_eq!(sndi_findprime(1000, 8), 11);
        assert_eq!(sndi_findprime(1000, 100), 101);
        assert_eq!(sndi_findprime(-1000, 5), 3);
        // cheapsqrt is not a square root: 4 has no divisor in 2..=2? 4 % 2 == 0 -> 5
        assert_eq!(sndi_findprime(4000, 1), 5);
    }
}
