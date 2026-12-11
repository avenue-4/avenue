//! source/snd/dev/mix/sx87d16.c: 16-bit pcm to float (despite the name, SSE `cvtsi2ss`).

use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use framework::cast::*;

/// The address of this function, which the mixer init stores in the mixer table.
pub const DECODE16X87: u64 = IMAGE_BASE + 0x8f_2619;

/// Converts `n` signed 16-bit samples from `src` to `f32` in `dst`, one sample at a time.
/// Does nothing when `n <= 0`.
/// Called through the mixer's function table, which passes an extra argument that this function ignores.
pub fn decode16x87(m: &mut Mem, n: i32, src: SndPtr, dst: SndPtr) {
    for i in 0..n.max(0).wrap::<u64>() {
        let v = i32::from(m.ri16(src + 2 * i)).to_f32_lossy();
        m.wf32(dst + 4 * i, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts_signed_shorts() {
        let mut m = Mem::new();
        let src = m.alloc_bytes([1i16, -1, i16::MIN, i16::MAX].iter().flat_map(|v| v.to_le_bytes()).collect(), "src");
        let dst = m.alloc_bytes(vec![0xee; 20], "dst");
        decode16x87(&mut m, -1, src, dst);
        assert_eq!(m.r32(dst), 0xeeee_eeee);
        decode16x87(&mut m, 4, src, dst);
        assert_eq!([m.rf32(dst), m.rf32(dst + 4), m.rf32(dst + 8), m.rf32(dst + 12)], [1.0, -1.0, -32768.0, 32767.0]);
        assert_eq!(m.r32(dst + 16), 0xeeee_eeee);
    }
}
