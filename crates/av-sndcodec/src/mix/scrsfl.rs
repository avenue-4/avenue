//! source/snd/dev/mix/scrsfl.c: the linear resampler core.

use crate::mem::{Mem, SndPtr};
use crate::sse::{addss, mulss, subss};
use framework::cast::*;

/// Resamples `n` frames by linear interpolation between `src[i]` and `src[i+1]`, stepping a u32 `*index` that wraps at 32 bits. The 16-bit fraction is scaled by 1.5258e-5. Stepping and fraction handling match [`super::scrsfc::rsfcc`].
#[allow(clippy::too_many_arguments)]
pub fn rsflc(m: &mut Mem, n: i32, src: SndPtr, dst: SndPtr, index: SndPtr, frac: SndPtr, hi: i32, lo: i32) {
    let mut f = m.r32(frac) >> 16;
    m.w32(frac, f);
    if n > 0 {
        let step = ((hi.cast_unsigned()) << 16) | ((lo.cast_unsigned()) >> 16);
        let k = f32::from_bits(0x377ffc9c); // Scale factor of about 1.5258e-5, just under 2^-16, that converts the 16-bit fraction to a float.
        let mut d = dst;
        for _ in 0..n {
            let x = mulss(f.to_f32_lossy(), k);
            let i = m.r32(index);
            let y1 = m.rf32(src.wrapping_add(4 * u64::from(i.wrapping_add(1))));
            let y0 = m.rf32(src.wrapping_add(4 * u64::from(i)));
            m.wf32(d, addss(mulss(subss(y1, y0), x), y0));
            let t = f.wrapping_add(step);
            m.w32(frac, t);
            let ni = m.r32(index).wrapping_add(t >> 16);
            m.w32(index, ni);
            f = u32::from(m.r16(frac));
            m.w32(frac, f);
            d += 4;
        }
    }
    m.w32(frac, f << 16);
}
