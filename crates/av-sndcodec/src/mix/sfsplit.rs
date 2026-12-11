//! The splitter node: one input, two consumers. State:
//! a copy buffer, its capacity (u32), a flag (u16) for whether the copy was handed out,
//! and a flag (u16) for whether the next call pulls fresh input.

use super::{call_filter, csize, node};
use crate::Snd;
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free};
use crate::mem::{IMAGE_BASE, Mem, SndPtr};

pub const ADDR_SPLITTER: u64 = IMAGE_BASE + 0x8f_2f1c;
pub const ADDR_SPLITRESTORE: u64 = IMAGE_BASE + 0x8f_2fe4;

/// When the low flag word is set, it is cleared and the high-half flag is set instead.
/// Grows the copy buffer to hold `n` frames.
/// If the high-half flag is set, pulls `n` frames from input port 1 into `a`, copies them to `out` and into the buffer, and clears the flag.
/// Otherwise hands out the buffer contents by copying them to `out` and sets the low flag word.
/// Returns `n`, or 0 when the input supplies nothing.
pub fn sfilter_splitter(s: &mut Snd, st: SndPtr, n: u32, a: SndPtr, out: SndPtr, _port: i32) -> u32 {
    if s.r16(st + 0x44) != 0 {
        s.w32(st + 0x44, 0x1_0000);
    }
    let bytes = n.wrapping_mul(4).cast_signed();
    if s.r32(st + 0x40) < n {
        let old = s.r64(st + 0x38);
        if old != 0 {
            sndmemi_free(s, old);
        }
        let b = sndmemi_allocz(s, bytes);
        s.w64(st + 0x38, b);
        s.w32(st + 0x40, n);
    }
    if s.r16(st + 0x46) == 0 {
        let b = s.r64(st + 0x38);
        s.memcpy(out, b, csize(bytes));
        s.w16(st + 0x44, 1);
        return n;
    }
    let in1 = s.r64(st + node::IN1);
    if call_filter(s, in1, n, out, a, 1) == 0 {
        return 0;
    }
    s.memcpy(out, a, csize(bytes));
    let b = s.r64(st + 0x38);
    s.memcpy(b, a, csize(bytes));
    s.w16(st + 0x46, 0);
    n
}

/// Frees the copy buffer; the pointer is left in place.
pub fn sfilter_splitrestore(m: &mut Mem, st: SndPtr) {
    let b = m.r64(st + 0x38);
    if b != 0 {
        sndmemi_free(m, b);
    }
}

/// Sets up the header and run/restore hooks, then initialises the state with capacity 0, the low flag word cleared and the high-half flag set, and no buffer allocated.
/// Returns 0.
pub fn sfilter_createsplit(m: &mut Mem, st: SndPtr) -> i32 {
    m.w8(st + node::F33, 0);
    for off in [0x28, 0x20, 0x18, 0x10] {
        m.w64(st + off, 0);
    }
    m.w64(st + node::RESTORE, ADDR_SPLITRESTORE);
    m.w64(st + node::RUN, ADDR_SPLITTER);
    m.w64(st + 0x40, 0x1_0000_0000_0000);
    m.w64(st + 0x38, 0);
    0
}

#[cfg(test)]
mod tests;
