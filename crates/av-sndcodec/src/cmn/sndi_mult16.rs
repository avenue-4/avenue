//! `source/snd/dev/cmn/SNDI_mult16.c`

use super::sndi_findprime::sndi_findprime;

/// Returns `findprime(a, b / 16) << 4`, i.e. the prime lookup applied to `a` and `b / 16`, shifted left by 4.
/// The division is signed and rounds toward zero.
pub fn sndi_findmult16(a: i32, b: i32) -> i32 {
    sndi_findprime(a, b / 16) << 4
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiple_of_16() {
        assert_eq!(sndi_findmult16(1000, 160), 11 << 4);
        assert_eq!(sndi_findmult16(1000, -15), 3 << 4);
        assert_eq!(sndi_findmult16(1000, 1616), 101 << 4);
    }
}
