//! source/snd/dev/mix/sfir.c: the windowed-sinc coefficients of the FIR8 filters.

use crate::cmn::sndi_cos::sndi_cos;
use crate::cmn::sndi_sin::sndi_sin;
use crate::mem::{Mem, SndPtr};
use crate::sse::{addss, divss, mulss, subss};
use framework::cast::*;

const PI: f32 = f32::from_bits(0x4049_0fdb);
const HALF: f32 = f32::from_bits(0x3f00_0000);
/// Pi divided by four.
const QUARTER_PI: f32 = f32::from_bits(0x3f49_0fdb);
/// The Hamming window.
const HAM_A: f32 = f32::from_bits(0xbeeb_851f);
const HAM_B: f32 = f32::from_bits(0x3f0a_3d71);
const ONE: f32 = 1.0;
/// Cutoff clamp for the high-pass and band-pass kinds.
const MAX_CUT: u32 = 0x3f4c_cccd;

/// Fills the 5 coefficients for `kind` 2 (low-pass, output stored after the coefficients), 3
/// (high-pass, output stored in the cutoff slot) or 4 (band-pass, cutoff and output slots):
/// sinc taps, Hamming window `0.54 - 0.46 cos(i pi/4)` (high-pass: negated, window sum
/// alternating), then every tap divided by `|2*sum - c4|` (`c4` + 1 for the high-pass).
/// Kinds 3 and 4 clamp the cutoff slot to 0.8 first. Other kinds only renormalize.
/// Operand order of every SSE op is kept as-is.
pub fn calc_fir_coeffs(m: &mut Mem, f: SndPtr, kind: i32) {
    let c = |i: u64| f + 0x20 + 4 * i;
    if (kind.wrapping_sub(3).cast_unsigned()) <= 1 && m.rf32(f + 0x34) > f32::from_bits(MAX_CUT) {
        m.w32(f + 0x34, MAX_CUT);
    }
    match kind {
        4 => {
            let lo = m.rf32(f + 0x34);
            let hi = m.rf32(f + 0x38);
            m.wf32(f + 0x30, subss(hi, lo));
            let mut p = f + 0x2c;
            let mut k: i64 = -3;
            loop {
                let lo = m.rf32(f + 0x34);
                let hi = m.rf32(f + 0x38);
                let d = subss(hi, lo);
                let w = mulss(((k + 4).trunc::<i32>()).to_f32_lossy(), PI);
                let sn = sndi_sin(mulss(mulss(d, HALF), w));
                let sn2 = addss(sn, sn);
                let cs = sndi_cos(mulss(mulss(addss(m.rf32(f + 0x38), m.rf32(f + 0x34)), HALF), w));
                m.wf32(p, divss(mulss(cs, sn2), w));
                if k == 0 {
                    break;
                }
                k += 1;
                p -= 4;
            }
        }
        2 | 3 => {
            let cut_at = if kind == 2 { 0x38 } else { 0x34 };
            let cut = m.r32(f + cut_at);
            m.w32(f + 0x30, cut);
            let v = divss(sndi_sin(mulss(f32::from_bits(cut), PI)), PI);
            m.wf32(f + 0x2c, v);
            let mut p = f + 0x28;
            for k in -3i64..0 {
                let w = mulss(((k + 5).trunc::<i32>()).to_f32_lossy(), PI);
                let v = divss(sndi_sin(mulss(m.rf32(f + cut_at), w)), w);
                m.wf32(p, v);
                p -= 4;
            }
        }
        _ => {}
    }
    let mut sum = 0.0f32;
    for i in 0..5u64 {
        if kind == 4 || kind == 2 {
            let w = addss(mulss(sndi_cos(mulss((i.trunc::<i32>()).to_f32_lossy(), QUARTER_PI)), HAM_A), HAM_B);
            let v = mulss(w, m.rf32(c(i)));
            m.wf32(c(i), v);
            sum = addss(sum, v);
        } else if kind == 3 {
            let w = addss(mulss(sndi_cos(mulss((i.trunc::<i32>()).to_f32_lossy(), QUARTER_PI)), HAM_A), HAM_B);
            let v = mulss(w, m.rf32(c(i)));
            m.wf32(c(i), -v);
            sum = if i & 1 == 0 { subss(sum, v) } else { addss(sum, v) };
        }
    }
    let mut c4 = m.rf32(f + 0x30);
    if kind == 3 {
        c4 = addss(c4, ONE);
        m.wf32(f + 0x30, c4);
        sum = addss(sum, ONE);
    }
    let t = subss(addss(sum, sum), c4);
    // cmpltss/andps/andnps/orps: -t when t < 0, else t (NaN and -0 stay).
    let a = if t < 0.0 { -t } else { t };
    for i in 0..5u64 {
        let v = divss(m.rf32(c(i)), a);
        m.wf32(c(i), v);
    }
}

#[cfg(test)]
mod tests;
