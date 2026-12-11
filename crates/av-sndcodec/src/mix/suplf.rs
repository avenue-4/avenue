//! Looped PCM unpacker for a sample held in memory, installed by the mixer's unpack init routines.
//! 8-bit samples are decoded through `decode8x87`, 16-bit samples through `decode16`.
//!
//! The node holds a process function (it has no restore function: the init leaves that slot as it
//! was), the sample data, the current position, the loop start, the loop end (inclusive), and an
//! i32 flag that marks 16-bit samples.

use super::supf::decode16;
use super::sx87d8::decode8x87;
use super::uip;
use crate::Snd;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};

pub const UNPACKLFGETFRAME: u64 = IMAGE_BASE + 0x8f_42e9;
pub const UNPACKLF: u64 = IMAGE_BASE + 0x8f_42f2;
pub const UNPACKLFINIT: u64 = IMAGE_BASE + 0x8f_4390;

/// Returns the current playback position.
pub fn sfilter_unpacklfgetframe(m: &Mem, node: SndPtr) -> i32 {
    m.ri32(node + 0x40)
}

/// Unpacks `n` frames into `out`, and never finishes. Each run produces at most `end - pos + 1` frames. When the position passes the end, it wraps back to the loop start, using signed comparisons. The byte offset is `pos` for 8-bit data, or `2 * pos` computed in 32 bits and zero-extended. Always returns 1.
pub fn sfilter_unpacklf(s: &mut Snd, node: SndPtr, n: u32, _inp: SndPtr, out: SndPtr, _x: i32) -> i32 {
    let mut n = n.cast_signed();
    let mut out = out;
    while n != 0 {
        let pos = s.ri32(node + 0x40);
        let room = s.ri32(node + 0x48).wrapping_sub(pos).wrapping_add(1);
        let k = if n <= room { n } else { room };
        let data = s.r64(node + 0x38);
        if s.ri32(node + 0x4c) != 0 {
            decode16(s, k, data.wrapping_add(u64::from((pos.cast_unsigned()).wrapping_mul(2))), out);
        } else {
            decode8x87(s, k, data.wrapping_add(u64::from(pos.cast_unsigned())), out);
        }
        let np = s.ri32(node + 0x40).wrapping_add(k);
        s.wi32(node + 0x40, np);
        n = n.wrapping_sub(k);
        if np > s.ri32(node + 0x48) {
            let start = s.r32(node + 0x44);
            s.w32(node + 0x40, start);
        }
        out = out.wrapping_add((i64::from(k) * 4).cast_unsigned());
    }
    1
}

/// Initialises the unpacker from the data and the params. Position starts at 0. The loop start, loop end, 16-bit flag and getframe query are all read from the params.
pub fn sfilter_unpacklfinit(s: &mut Snd, node: SndPtr, p: SndPtr) {
    s.w64(node, UNPACKLF);
    let d = s.r64(p + uip::DATA);
    s.w64(node + 0x38, d);
    s.w32(node + 0x40, 0);
    let a = s.r32(p + uip::ARG3);
    s.w32(node + 0x44, a);
    let b = s.r32(p + uip::ARG4);
    s.w32(node + 0x48, b);
    let f = s.r32(p + uip::IS16);
    s.w32(node + 0x4c, f);
    s.w64(p + uip::GETFRAME, UNPACKLFGETFRAME);
}

#[cfg(test)]
mod tests;
