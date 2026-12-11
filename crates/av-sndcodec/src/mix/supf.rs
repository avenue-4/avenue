//! Unpacks the PCM audio for a sample held in memory: 8-bit samples go through `decode8x87`,
//! 16-bit samples go through the mixer's 16-bit decoder (see `decode16`), zero-padded past the end.
//!
//! The node holds a process function, the sample data, the number of frames done, the length, and a
//! flag set for 16-bit samples.

use super::sx87d8::decode8x87;
use super::uip;
use crate::Snd;
use crate::dispatch::DECODE;
use crate::globals::{SNDMIX, sndmix};
use crate::mem::{IMAGE_BASE, Mem, SndPtr};

pub const UNPACKF: u64 = IMAGE_BASE + 0x8f_41ee;
pub const UNPACKFINIT: u64 = IMAGE_BASE + 0x8f_42b4;
pub const UNPACKFGETFRAME: u64 = IMAGE_BASE + 0x8f_41e5;

/// Returns the number of frames already unpacked.
pub fn sfilter_unpackfgetframe(m: &Mem, node: SndPtr) -> i32 {
    m.ri32(node + 0x40)
}

/// Calls the 16-bit decoder held by the mixer.
pub(crate) fn decode16(m: &mut Mem, n: i32, src: SndPtr, dst: SndPtr) {
    let f = m.r64(SNDMIX + sndmix::DECODE16);
    DECODE.get(f)(m, n, src, dst);
}

/// Returns -1 once the whole sample has been output. Otherwise writes the next `n` frames to `out`, comparing positions as unsigned values and writing zeros for any part past the end, and returns 1.
pub fn sfilter_unpackf(s: &mut Snd, node: SndPtr, n: u32, _inp: SndPtr, out: SndPtr, _x: i32) -> i32 {
    let pos = s.r32(node + 0x40);
    let len = s.r32(node + 0x44);
    if len <= pos {
        return -1;
    }
    let np = pos.wrapping_add(n);
    s.w32(node + 0x40, np);
    let data = s.r64(node + 0x38);
    let is16 = s.ri32(node + 0x48) != 0;
    let at = |k: u32| -> SndPtr {
        if is16 {
            data.wrapping_add(i64::from(k.wrapping_mul(2).cast_signed()).cast_unsigned())
        } else {
            data.wrapping_add(i64::from(k.cast_signed()).cast_unsigned())
        }
    };
    if np < len {
        if is16 {
            decode16(s, n.cast_signed(), at(pos), out);
        } else {
            decode8x87(s, n.cast_signed(), at(pos), out);
        }
        return 1;
    }
    let k = len.wrapping_sub(pos);
    if is16 {
        decode16(s, k.cast_signed(), at(pos), out);
    } else {
        decode8x87(s, k.cast_signed(), at(pos), out);
    }
    let o = out.wrapping_add(i64::from(k.wrapping_mul(4).cast_signed()).cast_unsigned());
    s.memset(o, 0, n.wrapping_sub(k).wrapping_shl(2) as usize);
    1
}

pub fn sfilter_unpackfinit(s: &mut Snd, node: SndPtr, p: SndPtr) {
    s.w64(node, UNPACKF);
    let d = s.r64(p + uip::DATA);
    s.w64(node + 0x38, d);
    s.w32(node + 0x40, 0);
    let len = s.r32(p + uip::FRAMES);
    s.w32(node + 0x44, len);
    let f = s.r32(p + uip::IS16);
    s.w32(node + 0x48, f);
    s.w64(p + uip::GETFRAME, UNPACKFGETFRAME);
}

#[cfg(test)]
mod tests;
