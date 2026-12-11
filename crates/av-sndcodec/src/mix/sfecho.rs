//! The feedback echo node. State: a delay line (16-aligned),
//! the memory block behind it, an i32 position, an i32 length (a multiple of 16),
//! a float feedback, a float output mix (= -feedback).

use super::{f32_at, node, pull};
use crate::Snd;
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free};
use crate::cmn::sndi_mult16::sndi_findmult16;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::{addss, mulss};
use framework::cast::*;

pub const ADDR_ECHO: u64 = IMAGE_BASE + 0x8f_38d6;
pub const ADDR_ECHORESTORE: u64 = IMAGE_BASE + 0x8f_3a28;
/// Four copies of 1e-20, the denormal guard.
const DENORM: f32 = f32::from_bits(0x1e3c_e508);

/// Pulls input into `inp`, then runs [`sndi_echo`] in pieces that stop at the end of the delay line, wrapping the position to 0 when it reaches the length. Returns `n`; returns 0 when `n` is 0 or the upstream gives 0.
pub fn sfilter_echo(s: &mut Snd, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr, _port: i32) -> u32 {
    if pull(s, st, n, inp, out).is_none() || n == 0 {
        return 0;
    }
    let (mut inp, mut out, mut left) = (inp, out, n);
    loop {
        let mut pos = s.ri32(st + 0x48);
        let len = s.ri32(st + 0x4c);
        if pos >= len {
            s.w32(st + 0x48, 0);
            pos = 0;
        }
        let k = (len.wrapping_sub(pos).cast_unsigned()).min(left);
        sndi_echo(s, st, k, inp, out);
        let p = s.ri32(st + 0x48).wrapping_add(k.cast_signed());
        left -= k;
        s.wi32(st + 0x48, p);
        inp = inp.wrapping_add(u64::from(k) * 4);
        out = out.wrapping_add(u64::from(k) * 4);
        if left == 0 {
            return n;
        }
    }
}

/// Processes four frames per step (packed SSE); `n` is rounded up to a multiple of 4. Each frame computes `x = (in + fb*d) + 1e-20`, `out = mix*x + d`, then `d = x`.
/// Lane 0 computes `mix*x`, while lanes 1..3 compute `x*mix` with `d` re-read from memory. The operand order determines which NaN propagates.
pub fn sndi_echo(m: &mut Mem, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr) {
    let end = out.wrapping_add(u64::from(n) * 4);
    if end <= out {
        return;
    }
    let mut d = m.r64(st + 0x38).wrapping_add((i64::from(m.ri32(st + 0x48)) * 4).cast_unsigned());
    let (mut i, mut o) = (inp, out);
    loop {
        let dl: [f32; 4] = std::array::from_fn(|k| f32_at(m, d, k as u64));
        let fb = m.rf32(st + 0x50);
        let x: [f32; 4] = std::array::from_fn(|k| addss(addss(f32_at(m, i, k as u64), mulss(fb, dl[k])), DENORM));
        let v = addss(mulss(m.rf32(st + 0x54), x[0]), dl[0]);
        m.wf32(o, v);
        for k in 1..4u64 {
            let v = addss(mulss(x[k.wrap::<usize>()], m.rf32(st + 0x54)), f32_at(m, d, k));
            m.wf32(o + 4 * k, v);
        }
        for k in 0..4u64 {
            m.wf32(d + 4 * k, x[k.wrap::<usize>()]);
        }
        i += 16;
        o += 16;
        d += 16;
        if o >= end {
            return;
        }
    }
}

/// Frees the delay block and clears the two delay-line state fields.
pub fn sfilter_echorestore(m: &mut Mem, st: SndPtr) {
    let b = m.r64(st + 0x40);
    if b == 0 {
        return;
    }
    sndmemi_free(m, b);
    m.w64(st + 0x40, 0);
    m.w64(st + 0x38, 0);
}

/// Sets up the state header: the restore function slot and the run pointer are set, and no delay line is allocated. Returns 0.
pub fn sfilter_createecho(m: &mut Mem, st: SndPtr) -> i32 {
    m.w8(st + node::F33, 0);
    for off in [0x28, 0x20, 0x18, 0x10] {
        m.w64(st + off, 0);
    }
    m.w64(st + node::RESTORE, ADDR_ECHORESTORE);
    m.w64(st + node::RUN, ADDR_ECHO);
    m.w64(st + 0x40, 0);
    m.w64(st + 0x38, 0);
    0
}

/// Frees the old delay line. Feedback is `(p[0]>>1) / 127`, and mix is `-feedback`. Length is computed from `p[1]>>8` and `p[2]>>8`. Allocates `length*4 + 16` bytes, aligns the line to 16, clears it, and resets the position.
pub fn sfilter_modifyecho(m: &mut Mem, st: SndPtr, p: SndPtr) {
    let a = m.ri32(p) >> 1;
    let b = m.ri32(p + 4) >> 8;
    let c = m.ri32(p + 8) >> 8;
    sfilter_echorestore(m, st);
    let fb = mulss(a.to_f32_lossy(), f32::from_bits(0x3c01_0204));
    m.wf32(st + 0x50, fb);
    m.wf32(st + 0x54, -fb);
    let len = sndi_findmult16(b, c);
    m.wi32(st + 0x4c, len);
    let bytes = len.wrapping_mul(4);
    let blk = sndmemi_allocz(m, len.wrapping_mul(4).wrapping_add(16));
    m.w64(st + 0x40, blk);
    let line = blk.wrapping_add(15) & !0xf;
    m.w64(st + 0x38, line);
    m.memset(line, 0, super::csize(bytes));
    m.w32(st + 0x48, 0);
}

#[cfg(test)]
mod tests;
