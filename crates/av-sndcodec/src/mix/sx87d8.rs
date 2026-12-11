//! source/snd/dev/mix/sx87d8.c: 8-bit pcm to float (despite the name, SSE code: a table lookup).

use crate::globals::S8TOFTABLE;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use framework::cast::*;

/// The function's address.
pub const DECODE8X87: u64 = IMAGE_BASE + 0x8f_355d;

/// Converts `n` signed 8-bit samples from `src` to `dst` by table lookup, `dst[i] = table[src[i]]`.
/// Does nothing when `n <= 0`; the table's bit patterns are copied as-is.
pub fn decode8x87(m: &mut Mem, n: i32, src: SndPtr, dst: SndPtr) {
    for i in 0..n.max(0).wrap::<u64>() {
        let b = u64::from(m.r8(src + i));
        let v = m.r32(S8TOFTABLE + 4 * b);
        m.w32(dst + 4 * i, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn looks_up_the_table() {
        let mut s = crate::Snd::new();
        super::super::s8toftab::inits8toftable(&mut s);
        let src = s.alloc_bytes(vec![0x01, 0xff, 0x80], "src");
        let dst = s.alloc_bytes(vec![0xee; 16], "dst");
        decode8x87(&mut s, 0, src, dst);
        decode8x87(&mut s, -3, src, dst);
        assert_eq!(s.r32(dst), 0xeeee_eeee, "n <= 0 writes nothing");
        decode8x87(&mut s, 3, src, dst);
        assert_eq!([s.rf32(dst), s.rf32(dst + 4), s.rf32(dst + 8)], [256.0, -256.0, -32768.0]);
        assert_eq!(s.r32(dst + 12), 0xeeee_eeee);
    }
}
