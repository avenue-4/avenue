//! The 9-tap symmetric FIR shared by the LPF/HPF/BPF FIR8 nodes.
//! The filter state holds the last 8 inputs (index 0 is the newest), the 5 coefficients
//! (`c0` pairs the input with x[7], `c4` weighs the centre tap x[3]), and the normalized
//! low and high cutoffs (see [`super::sfir::calc_fir_coeffs`]).

use super::f32_at;
use crate::mem::{Mem, SndPtr};
use crate::sse::{addss, mulss};

/// Clears the 8 history samples.
pub fn sndi_fir8init(m: &mut Mem, f: SndPtr) {
    for off in [0x18, 0x10, 0x08, 0x00] {
        m.w64(f + off, 0);
    }
}

/// Computes `out = (in + x7)*c0 + (x0 + x6)*c1 + (x1 + x5)*c2 + (x2 + x4)*c3 + x3*c4`, summed from `c0` on, then shifts the history by one and sets x0 to `in`.
/// The history is kept in registers and mirrored in memory with the same moves. The same memory accesses are made in the same order: the input is re-read after the output is stored, which matters when the two buffers alias. `n` is compared signed.
pub fn sndi_fir8(m: &mut Mem, f: SndPtr, n: u32, inp: SndPtr, out: SndPtr) {
    if n.cast_signed() <= 0 {
        return;
    }
    let mut x0 = m.rf32(f + 0x1c);
    let mut x6 = m.rf32(f);
    let mut x5 = m.rf32(f + 0x4);
    let mut x2 = m.rf32(f + 0x18);
    let mut x1 = m.rf32(f + 0x14);
    let mut x7 = m.rf32(f + 0x8);
    let mut x3 = m.rf32(f + 0x10);
    let mut x4 = m.rf32(f + 0xc);
    for i in 0..u64::from(n) {
        x3 = addss(x3, x7);
        x1 = addss(x1, x5);
        x2 = addss(x2, x6);
        x0 = addss(x0, f32_at(m, inp, i));
        x0 = mulss(x0, m.rf32(f + 0x20));
        x2 = mulss(x2, m.rf32(f + 0x24));
        x2 = addss(x2, x0);
        x1 = mulss(x1, m.rf32(f + 0x28));
        x1 = addss(x1, x2);
        x3 = mulss(x3, m.rf32(f + 0x2c));
        x3 = addss(x3, x1);
        x4 = mulss(x4, m.rf32(f + 0x30));
        x4 = addss(x4, x3);
        m.wf32(out + 4 * i, x4);
        let esi = m.r32(f + 0x18);
        m.w32(f + 0x1c, esi);
        let r10 = m.r32(f + 0x14);
        m.w32(f + 0x18, r10);
        let r9 = m.r32(f + 0x10);
        m.w32(f + 0x14, r9);
        let v: [u8; 16] = m.bytes(f, 16).try_into().unwrap();
        m.write_bytes(f + 4, &v);
        let eax = m.r32(inp + 4 * i);
        m.w32(f, eax);
        let lane = |k: usize| f32::from_le_bytes(v[4 * k..4 * k + 4].try_into().unwrap());
        x0 = f32::from_bits(esi);
        x6 = f32::from_bits(eax);
        x2 = f32::from_bits(r10);
        x1 = f32::from_bits(r9);
        x5 = lane(0);
        x7 = lane(1);
        x3 = lane(3);
        x4 = lane(2);
    }
}

#[cfg(test)]
mod tests;
