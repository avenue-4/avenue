//! The two-pole resonator node. State: an i32 sample rate, a float centre frequency, a float
//! bandwidth, a float pole radius r, a float cos term, a float input gain, and the float values
//! y[n-1] and y[n-2].

use super::{clear_header, f32_at, node, pull};
use crate::Snd;
use crate::cmn::sndi_cos::sndi_cos;
use crate::cmn::sndi_root1x::sndi_rootof1plusx;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::{addss, divss, mulss, subss};
use framework::cast::*;

pub const ADDR_RESON: u64 = IMAGE_BASE + 0x8f_2b9c;
const PI: f32 = f32::from_bits(0x4049_0fdb);
const DENORM: f32 = f32::from_bits(0x1e3c_e508);

/// Runs the resonator in single-precision `f32` arithmetic, despite the name.
/// When `2*rate/pi > bandwidth`, `freq > 0` and `rate/2 > freq`: `y = (2r*c)*y1 + (in + 1e-20)*g - (r*r)*y2`, with the y1/y2 history kept in the state and shifted each sample (y1 is re-read from `out`).
/// Otherwise the input is copied bit-for-bit to `out`.
pub fn resonx87(m: &mut Mem, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr) {
    let rate = m.ri32(st + 0x38);
    let r2 = divss(addss(rate.to_f32_lossy(), rate.to_f32_lossy()), PI);
    let freq = m.rf32(st + 0x3c);
    if r2 > m.rf32(st + 0x40) && freq > 0.0 && ((rate >> 1).to_f32_lossy()) > freq {
        if n.cast_signed() <= 0 {
            return;
        }
        let mut y1 = m.rf32(st + 0x54);
        let mut y2 = m.rf32(st + 0x58);
        for i in 0..u64::from(n) {
            let x = mulss(addss(f32_at(m, inp, i), DENORM), m.rf32(st + 0x4c));
            let r = m.rf32(st + 0x44);
            let mut a = addss(r, r);
            a = mulss(a, m.rf32(st + 0x48));
            a = mulss(a, y1);
            a = addss(a, x);
            let b = mulss(mulss(r, r), y2);
            a = subss(a, b);
            m.wf32(out + 4 * i, a);
            let old = m.r32(st + 0x54);
            m.w32(st + 0x58, old);
            let cur = m.r32(out + 4 * i);
            m.w32(st + 0x54, cur);
            y1 = f32::from_bits(cur);
            y2 = f32::from_bits(old);
        }
    } else {
        for i in 0..(n.cast_signed()).max(0).wrap::<u64>() {
            let v = m.r32(inp + 4 * i);
            m.w32(out + 4 * i, v);
        }
    }
}

/// `sfilter_reson` pulls upstream audio into `inp`, then runs [`resonx87`] over the upstream's frame count and returns that count.
pub fn sfilter_reson(s: &mut Snd, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr, _port: i32) -> u32 {
    let Some(n) = pull(s, st, n, inp, out) else { return 0 };
    resonx87(s, st, n, inp, out);
    n
}

/// Initialises the state: clears the header, the run pointer, the 8 bytes at offset 0x50 and the field at offset 0x58. Returns 0.
pub fn sfilter_createreson(m: &mut Mem, st: SndPtr) -> i32 {
    clear_header(m, st);
    m.w64(st + node::RUN, ADDR_RESON);
    m.w64(st + 0x50, 0);
    m.w32(st + 0x58, 0);
    0
}

/// Recomputes the coefficients from `p`, which holds freq, rate and bandwidth (each 24.8 fixed-point) and gain (divided by 256): r = `bw*(-pi)/rate + 1`, c = `cos(freq*2pi/rate) * 2r/(r*r + 1)`, g = `sqrt(1 - c*c) * ((1 - r*r) * gain)`, with the square root computed via `SNDI_rootof1plusx(-(c*c))`.
pub fn sfilter_modifyreson(m: &mut Mem, st: SndPtr, p: SndPtr) {
    let f = m.ri32(p) >> 8;
    let rate = m.ri32(p + 4) >> 8;
    let bw = m.ri32(p + 8) >> 8;
    let gain = mulss(m.ri32(p + 0xc).to_f32_lossy(), f32::from_bits(0x3b80_0000));
    m.wi32(st + 0x38, rate);
    let fx = f.to_f32_lossy();
    m.wf32(st + 0x3c, fx);
    let bwx = bw.to_f32_lossy();
    m.wf32(st + 0x40, bwx);
    let rx = rate.to_f32_lossy();
    let r = addss(divss(mulss(bwx, f32::from_bits(0xc049_0fdb)), rx), 1.0);
    m.wf32(st + 0x44, r);
    let rr = mulss(r, r);
    let k = divss(addss(r, r), addss(rr, 1.0));
    let c = mulss(sndi_cos(divss(mulss(fx, f32::from_bits(0x40c9_0fdb)), rx)), k);
    m.wf32(st + 0x48, c);
    let g = mulss(subss(1.0, rr), gain);
    let root = sndi_rootof1plusx(-mulss(c, c));
    m.wf32(st + 0x4c, mulss(root, g));
}

#[cfg(test)]
mod tests;
