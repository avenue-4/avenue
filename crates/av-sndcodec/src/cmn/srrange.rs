//! source/snd/dev/cmn/srrange.c

use super::srandom::isnd_random;
use crate::mem::Mem;

/// `randrange(r)` returns `((rand & 0x7fff) - 16384) * clamp(r, 0, 65536)` shifted right by `14`, giving a value in about `-r..r`.
pub fn randrange(m: &mut Mem, r: i32) -> i32 {
    let v = r.max(0);
    let v = if v < 0x1_0001 { v } else { 0x1_0000 };
    let x = isnd_random(m);
    (((x & 0x7fff).cast_signed()) - 16384).wrapping_mul(v) >> 14
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::globals::SNDIRANDSEED;
    #[test]
    fn clamps_range() {
        let mut s = crate::Snd::new();
        // w5 = 0x8000 - ... make the result w0 known: all zero but w5 = 0x7fff -> w0 = 0x7fff
        s.w32(SNDIRANDSEED + 20, 0x7fff);
        assert_eq!(randrange(&mut s, 100), (0x3fff * 100) >> 14);
        let mut s = crate::Snd::new();
        s.w32(SNDIRANDSEED + 20, 0x7fff);
        assert_eq!(randrange(&mut s, 1 << 20), (0x3fff * 0x1_0000) >> 14);
        let mut s = crate::Snd::new();
        assert_eq!(randrange(&mut s, -7), 0); // w0 = 0 -> -16384 * 0
        let mut s = crate::Snd::new();
        s.w32(SNDIRANDSEED + 20, 1);
        assert_eq!(randrange(&mut s, 16384), ((1 - 16384) * 16384) >> 14);
    }
}
