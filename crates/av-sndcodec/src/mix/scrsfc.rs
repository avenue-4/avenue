//! source/snd/dev/mix/scrsfc.c: the cubic resampler core.

use crate::mem::{Mem, SndPtr};
use crate::sse::{addss, mulss, subss};
use framework::cast::*;

fn at(m: &Mem, src: SndPtr, i: u32) -> f32 {
    m.rf32(src.wrapping_add(4 * u64::from(i)))
}

/// Produces `n` frames of 4-point cubic interpolation from `src` at `*index` (u32; the taps are at `index-1 .. index+2`, with 32-bit index wrap) and the 16-bit fraction `*frac >> 16` (scaled by 1.5258e-5), stepping by `(hi << 16) | (lo >> 16 & 0xffff)`. The fraction is left in `*frac << 16`.
#[allow(clippy::too_many_arguments)]
pub fn rsfcc(m: &mut Mem, n: i32, src: SndPtr, dst: SndPtr, index: SndPtr, frac: SndPtr, hi: i32, lo: i32) {
    let mut f = m.r32(frac) >> 16;
    m.w32(frac, f);
    if n > 0 {
        let step = ((hi.cast_unsigned()) << 16) | ((lo.cast_unsigned()) >> 16);
        let k = f32::from_bits(0x377ffc9c); // Fixed-point to float scale for the 16-bit fraction: 1.5258e-5 (1/65536).
        let mut d = dst;
        for _ in 0..n {
            let x = mulss(f.to_f32_lossy(), k);
            let i = m.r32(index);
            let y0 = at(m, src, i);
            let y1 = at(m, src, i.wrapping_add(1));
            let ym = at(m, src, i.wrapping_sub(1));
            let y2 = at(m, src, i.wrapping_add(2));
            let a = mulss(addss(subss(mulss(subss(y0, y1), 3.0), ym), y2), 0.5); // Constants 3.0 and 0.5 used in the cubic coefficient computation below.
            let b = subss(addss(addss(y1, y1), ym), mulss(addss(mulss(y0, 5.0), y2), 0.5)); // Constant 5.0 used in the cubic coefficient computation below.
            let c = mulss(mulss(subss(y1, ym), 0.5), x);
            let x2 = mulss(x, x);
            let x3 = mulss(x, x2);
            let v = addss(addss(c, addss(mulss(x2, b), mulss(x3, a))), y0);
            m.wf32(d, v);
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
