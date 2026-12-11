//! source/snd/dev/mix/sfxrev.c: one block of a reverb all-pass/low-pass delay (`_sndfb`, offsets
//! in [`crate::globals::sndfb`]).

use super::f32_at;
use crate::globals::sndfb;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::{addss, mulss};

pub const ADDR_REVERBBLOCK: u64 = IMAGE_BASE + 0x8f_3584;
/// Tiny offset (1e-30) added to every input frame to keep the feedback out of denormals.
const ANTIDENORMAL: f32 = f32::from_bits(0x0da2_4260);

/// Processes `n` frames (signed; nothing when <= 0) of the delay `fb`. The read cursor starts at `buf[RPOS - 1]` and the write cursor at `buf[WPOS - 1]`, both moving DOWN one float per frame (the caller keeps them inside the line by splitting the block where a position counter reaches 0). Per frame, evaluated in this order: `x = in + 1e-30`, `y = -g*x + *rd`, `*wr = g*y + x`, `out = y`, then the low-pass `lp = lp*lpfb + lpin*(*wr)` is stored in the state and over `*wr`. `in` and `out` may be the same buffer (stage 0 of `_SNDMIXI_fxadd` runs in place).
pub fn mixi_reverbblock(m: &mut Mem, fb: SndPtr, n: i32, inp: SndPtr, out: SndPtr) {
    if n <= 0 {
        return;
    }
    let buf = m.r64(fb + sndfb::BUF);
    let at = |pos: i32| buf.wrapping_add((i64::from(pos).cast_unsigned()).wrapping_mul(4)).wrapping_sub(4);
    let mut rd = at(m.ri32(fb + sndfb::RPOS));
    let mut wr = at(m.ri32(fb + sndfb::WPOS));
    for i in 0..u64::from(n.cast_unsigned()) {
        let x = addss(f32_at(m, inp, i), ANTIDENORMAL);
        let y = addss(mulss(m.rf32(fb + sndfb::NEGG), x), m.rf32(rd));
        let w = addss(mulss(m.rf32(fb + sndfb::G), y), x);
        m.wf32(wr, w);
        m.wf32(out.wrapping_add(4 * i), y);
        let fed = mulss(m.rf32(fb + sndfb::LPIN), m.rf32(wr));
        let lp = addss(mulss(m.rf32(fb + sndfb::LP), m.rf32(fb + sndfb::LPFB)), fed);
        m.wf32(fb + sndfb::LP, lp);
        m.wf32(wr, lp);
        rd = rd.wrapping_sub(4);
        wr = wr.wrapping_sub(4);
    }
}

#[cfg(test)]
mod tests;
