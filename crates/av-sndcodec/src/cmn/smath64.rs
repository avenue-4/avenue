//! source/snd/dev/cmn/smath64.c

/// Computes the 64-bit product from 16-bit halves. The middle carry is taken only from the low 16 bits of each cross product, so the high word can differ from the exact product.
use framework::cast::*;
pub fn isnd_mulu64(a: u32, b: u32) -> u64 {
    let alo = u64::from(a & 0xffff);
    let ahi = u64::from(a >> 16);
    let blo = u64::from(b & 0xffff);
    let bhi = u64::from(b >> 16);
    let hl = ahi * blo; // rdx
    let ll = blo * alo; // rax
    let lh = alo * bhi; // r9
    let hh = (bhi.trunc::<u32>()).wrapping_mul(ahi.trunc::<u32>()); // esi
    let carry = (((hl & 0xffff) + ((lh & 0xffff) + (ll >> 16))) >> 16).trunc::<u32>(); // rdi
    let lo = (ll.trunc::<u32>()).wrapping_add((hl.trunc::<u32>()).wrapping_add(lh.trunc::<u32>()) << 16);
    let hi = carry.wrapping_add(((lh >> 16).trunc::<u32>()).wrapping_add(((hl >> 16).trunc::<u32>()).wrapping_add(hh)));
    (u64::from(hi) << 32) | u64::from(lo)
}

/// Divides the 64-bit value by `d` (unsigned) using 32 steps of shift-subtract long division; only the low 32 bits of the quotient are returned.
pub fn isnd_divu64(a: u64, d: u32) -> i32 {
    let mut lo = a.trunc::<u32>();
    let mut hi = (a >> 32) as u32;
    let mut q: i32 = 0;
    for _ in 0..32 {
        let t = (hi << 1) | (lo >> 31);
        lo <<= 1;
        let ge = t >= d;
        hi = t.wrapping_sub(if ge { d } else { 0 });
        q = i32::from(ge).wrapping_add(q.wrapping_mul(2));
    }
    q
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mul_exact_when_no_middle_overflow() {
        assert_eq!(isnd_mulu64(0, 0), 0);
        assert_eq!(isnd_mulu64(3, 5), 15);
        assert_eq!(isnd_mulu64(0x1_0000, 0x1_0000), 1 << 32);
        assert_eq!(isnd_mulu64(0x12345, 0x6789), 0x12345 * 0x6789);
    }
    #[test]
    fn div_quotient_low_word() {
        assert_eq!(isnd_divu64(100, 7), 14);
        assert_eq!(isnd_divu64(1 << 40, 1 << 10), 1 << 30);
        assert_eq!(isnd_divu64(5, 0), -1); // every step subtracts 0
    }
}
