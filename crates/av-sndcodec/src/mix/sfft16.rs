//! source/snd/dev/mix/sfft16.c: the last stage, float to 16-bit PCM.

use super::{f32_at, pull};
use crate::Snd;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::addss;
use framework::cast::*;

pub const ADDR_FT16: u64 = IMAGE_BASE + 0x8f_3818;
/// 1.5 * 2^23, the round-to-integer bias.
const BIAS: f32 = 12_582_912.0;

/// Pulls `n` float frames into `inp`, then per frame adds 1.5 * 2^23 in place, so the input buffer keeps the biased value. It takes the low 20 bits of the float's bits as the rounded integer and writes it as a 16-bit sample to `out`, clamped to -32768 / 32767 outside that range. Returns `n`.
pub fn sfilter_ft16(s: &mut Snd, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr, _port: i32) -> u32 {
    if pull(s, st, n, inp, out).is_none() {
        return 0;
    }
    let end = inp.wrapping_add(u64::from(n) * 4);
    let (mut i, mut o) = (inp, out);
    while i < end {
        let v = addss(f32_at(s, i, 0), BIAS);
        s.wf32(i, v);
        let bits = v.to_bits();
        let low = bits & 0xfffff;
        i += 4;
        let sh = low.wrapping_sub(0x8000);
        let clamp = 0xffff_8000u32.wrapping_sub(u32::from(low < 0x80000));
        let w = if sh >= 0xf0000 { bits.trunc::<u16>() } else { clamp.trunc::<u16>() };
        s.w16(o, w);
        o += 2;
    }
    n
}

/// Clears only the state's run pointer and the field at offset 0x08 to zero; nothing else is touched.
pub fn sfilter_ft16init(m: &mut Mem, st: SndPtr) {
    m.w64(st, ADDR_FT16);
    m.w64(st + 8, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mix::testutil::*;

    #[test]
    fn rounds_clamps_and_biases_input() {
        let (mut s, _) = snd_with_heap();
        let st = s.alloc(0x38, "ft16");
        s.memset(st, 0x77, 0x38);
        sfilter_ft16init(&mut s, st);
        assert_eq!((s.r64(st), s.r64(st + 8), s.r64(st + 0x10)), (ADDR_FT16, 0, 0x7777_7777_7777_7777));
        s.w64(st + 0x10, 0);
        let v = [0.0f32, 1.4, 1.6, -1.5, 2.5, 32767.0, 32768.0, -32768.0, -32769.0, 1e5, -1e5, 1e6, -1e6];
        let inp = floats(&mut s, &v, "in");
        let out = s.alloc(2 * v.len(), "out");
        assert_eq!(sfilter_ft16(&mut s, st, v.len().trunc::<u32>(), inp, out, 0), v.len().trunc::<u32>());
        let got: Vec<i16> = (0..v.len() as u64).map(|i| s.ri16(out + 2 * i)).collect();
        assert_eq!(got, vec![0, 1, 2, -2, 2, 32767, 32767, -32768, -32768, 32767, -32768, -32768, 32767]);
        // The last two: the 20-bit window wraps past +-2^19, so +1e6 clamps to -32768 (original quirk).
        assert_eq!(s.rf32(inp), BIAS, "input keeps the biased value");
        assert_eq!(sfilter_ft16(&mut s, st, 0, inp, out, 0), 0);
    }
}
