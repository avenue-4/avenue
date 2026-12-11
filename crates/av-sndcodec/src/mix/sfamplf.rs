//! The gain stage. State: a float gain.

use super::{clear_header, f32_at, node, pull};
use crate::Snd;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::mulss;
use framework::cast::*;

pub const ADDR_AMPLF: u64 = IMAGE_BASE + 0x8f_303e;
pub const GAIN: u64 = 0x38;

/// Pulls `n` frames into `inp`, then sets `out[i] = gain * inp[i]`, re-reading the gain on every frame.
/// Returns `n`, not the upstream's count, and returns 0 when the upstream yields 0.
pub fn sfilter_amplf(s: &mut Snd, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr, _port: i32) -> u32 {
    if pull(s, st, n, inp, out).is_none() {
        return 0;
    }
    for i in 0..(n.cast_signed()).max(0).wrap::<u64>() {
        let g = s.rf32(st + GAIN);
        let v = mulss(g, f32_at(s, inp, i));
        s.wf32(out + 4 * i, v);
    }
    n
}

/// Clears the header, sets the run pointer, and resets gain to 0.
/// Returns 0.
pub fn sfilter_createamplf(m: &mut Mem, st: SndPtr) -> i32 {
    clear_header(m, st);
    m.w64(st + node::RUN, ADDR_AMPLF);
    m.w32(st + GAIN, 0);
    0
}

/// Sets gain to `p[0] / 256`, converting the integer to float and multiplying by 0.00390625 (1/256).
pub fn sfilter_modifyamplf(m: &mut Mem, st: SndPtr, p: SndPtr) {
    let v = mulss(m.ri32(p).to_f32_lossy(), f32::from_bits(0x3b80_0000));
    m.wf32(st + GAIN, v);
}

#[cfg(test)]
mod tests;
