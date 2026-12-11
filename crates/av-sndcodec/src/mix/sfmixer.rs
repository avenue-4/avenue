//! The two-input mixer node.
//! Holds a scratch buffer, and its capacity in frames as a u32.

use super::{call_filter, f32_at, node};
use crate::Snd;
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free};
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::addss;
use framework::cast::*;

pub const ADDR_MIXER: u64 = IMAGE_BASE + 0x8f_3c36;
pub const ADDR_MIXERRESTORE: u64 = IMAGE_BASE + 0x8f_3ce9;

/// Grows the scratch buffer to `n` frames, freeing the old one first.
/// Runs input 1 into `out` (port 1, using `a` as its scratch), runs input 2 into the buffer (port 2), then adds the buffer into `out` sample by sample.
/// Both inputs must exist; they are called without checking.
/// Returns `n`, or 0 when either input produces 0.
pub fn sfilter_mixer(s: &mut Snd, st: SndPtr, n: u32, a: SndPtr, out: SndPtr, _port: i32) -> u32 {
    if s.r32(st + 0x40) < n {
        let old = s.r64(st + 0x38);
        if old != 0 {
            sndmemi_free(s, old);
        }
        s.w32(st + 0x40, n);
        let b = sndmemi_allocz(s, n.wrapping_mul(4).cast_signed());
        s.w64(st + 0x38, b);
    }
    let in1 = s.r64(st + node::IN1);
    if call_filter(s, in1, n, a, out, 1) == 0 {
        return 0;
    }
    let in2 = s.r64(st + node::IN2);
    let buf = s.r64(st + 0x38);
    if call_filter(s, in2, n, a, buf, 2) == 0 {
        return 0;
    }
    let buf = s.r64(st + 0x38);
    for i in 0..(n.cast_signed()).max(0).wrap::<u64>() {
        let v = addss(f32_at(s, buf, i), f32_at(s, out, i));
        s.wf32(out + 4 * i, v);
    }
    n
}

/// Frees the scratch buffer; the pointer itself is left unchanged.
pub fn sfilter_mixerrestore(m: &mut Mem, st: SndPtr) {
    let b = m.r64(st + 0x38);
    if b != 0 {
        sndmemi_free(m, b);
    }
}

/// Sets up the header, run and restore pointers, with no buffer.
/// Returns 0.
pub fn sfilter_createmix(m: &mut Mem, st: SndPtr) -> i32 {
    m.w8(st + node::F33, 0);
    for off in [0x28, 0x20, 0x18, 0x10] {
        m.w64(st + off, 0);
    }
    m.w64(st + node::RESTORE, ADDR_MIXERRESTORE);
    m.w64(st + node::RUN, ADDR_MIXER);
    m.w64(st + 0x38, 0);
    m.w32(st + 0x40, 0);
    0
}

#[cfg(test)]
mod tests;
