//! source/snd/dev/cmn/sgetdata.c

use crate::mem::{Mem, SndPtr};

/// Reads `n` big-endian bytes, sign-extending the result when `n` is 1, 2 or 3 and the top bit is set. For `n` = 4 the result stays unsigned.
/// `n` is treated as a 32-bit loop count.
pub fn sndi_getb(m: &Mem, p: SndPtr, n: i32) -> u64 {
    let mut v: u64 = 0;
    if n != 0 {
        let mut i: u32 = 0;
        loop {
            v = (v << 8) | u64::from(m.r8(p.wrapping_add(u64::from(i))));
            i = i.wrapping_add(1);
            if i == n.cast_unsigned() {
                break;
            }
        }
        if n == 1 && v > 0x7f {
            return v.wrapping_sub(0x100);
        }
        if n == 2 && v > 0x7fff {
            return v.wrapping_sub(0x1_0000);
        }
    }
    if n != 3 {
        return v;
    }
    if v <= 0x7f_ffff { v } else { v.wrapping_sub(0x100_0000) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn widths_and_signs() {
        let mut m = Mem::new();
        let p = m.alloc_bytes(vec![0x80, 0x01, 0xff, 0x7f, 0x12], "b");
        assert_eq!(sndi_getb(&m, p, 0), 0);
        assert_eq!(sndi_getb(&m, p, 1), (-128i64).cast_unsigned());
        assert_eq!(sndi_getb(&m, p + 3, 1), 0x7f);
        assert_eq!(sndi_getb(&m, p, 2), (0x8001u64).wrapping_sub(0x1_0000));
        assert_eq!(sndi_getb(&m, p + 3, 2), 0x7f12);
        assert_eq!(sndi_getb(&m, p, 3), (0x8001ffu64).wrapping_sub(0x100_0000));
        assert_eq!(sndi_getb(&m, p + 2, 3), 0xff7f12u64.wrapping_sub(0x100_0000));
        assert_eq!(sndi_getb(&m, p + 3, 2), 0x7f12);
        assert_eq!(sndi_getb(&m, p, 4), 0x8001ff7f);
        assert_eq!(sndi_getb(&m, p, 5), 0x8001ff7f12);
    }
}
