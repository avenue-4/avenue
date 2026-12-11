//! XA block decoder with float output.
//! Blocks are 15 bytes: a header byte (predictor in the high nibble, shift in the low one), then 28
//! nibbles, high nibble first.
//! Fields in [`xablk`]: the packet decoder (`decodexac`), the number of decoded samples left over
//! in the buffer, the samples still to decode, the fed byte count (`BYTES`), the next leftover
//! sample, the 28-float block buffer, the packet state ([`pkt`]).

use crate::Snd;
use crate::dispatch::{CODA_DELETE, CODA_NEW, XA_PACKET};
use crate::globals::{CODADELETE, CODANEW, XAFILTERF, XATABLEF};
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::{addss, mulss};
use framework::cast::*;

/// `SND::decodexac(SND::MXAPACKETF*)` address (stored at `CEAXABLKDecf+0`).
pub const DECODEXAC: u64 = IMAGE_BASE + 0x8f_55c6;

/// Offsets in the packet state used by [`decodexac`].
pub mod pkt {
    /// i32: samples to decode (lowered by 28 per block; ends <= 0).
    pub const COUNT: u64 = 0x00;
    /// f32: the last sample.
    pub const PREV1: u64 = 0x04;
    /// f32: the sample before it.
    pub const PREV2: u64 = 0x08;
    /// u8*: the input (restored on return).
    pub const SRC: u64 = 0x10;
    /// float*: the output (advanced past what was written).
    pub const DST: u64 = 0x18;
}

/// Offsets in the block decoder struct, as used by its constructor and `Decode`.
pub mod xablk {
    pub const SIZE: u64 = 0xc0;
    /// void (*)(MXAPACKETF*).
    pub const DECODER: u64 = 0x00;
    /// i32: decoded samples left in the block buffer.
    pub const LEFT: u64 = 0x08;
    /// i32: samples still to produce.
    pub const TODO: u64 = 0x0c;
    /// i32: the byte count given to `Feed`.
    pub const BYTES: u64 = 0x10;
    /// float*: the next leftover sample.
    pub const NEXT: u64 = 0x18;
    /// f32[28]: the block buffer (the two floats before it take the history).
    pub const BUF: u64 = 0x30;
    /// The `MXAPACKETF`.
    pub const PKT: u64 = 0xa0;
}

/// Decodes blocks of 28 samples while the count is positive. The history is first stored as the two floats before the output (`dst[-2]` = PREV2, `dst[-1]` = PREV1, written in front of the caller's buffer), and each pair of samples is `k0 * s[-1] + table[shift][nibble] + k1 * s[-2]`.
/// The predictor index is the high nibble unclamped: indices 4..15 read the coefficient pair from past the end of `xafilterf` (into `xatablef`). The input pointer is restored on return; the output pointer is left past the last sample.
pub fn decodexac(m: &mut Mem, p: SndPtr) {
    let src0 = m.r64(p + pkt::SRC);
    let prev2 = m.r32(p + pkt::PREV2);
    let mut dst = m.r64(p + pkt::DST);
    m.w32(dst.wrapping_sub(8), prev2);
    let prev1 = m.r32(p + pkt::PREV1);
    m.w32(dst.wrapping_sub(4), prev1);
    let mut n = m.ri32(p + pkt::COUNT);
    let mut out = prev2;
    if n > 0 {
        let mut x0 = f32::from_bits(prev2);
        let mut s = src0;
        loop {
            let h = u64::from(m.r8(s));
            let idx = (h >> 2) & 0x3c;
            let rest = n.wrapping_sub(28);
            m.wi32(p + pkt::COUNT, rest);
            let k0 = m.rf32(XAFILTERF + idx);
            let k1 = m.rf32(XAFILTERF + 0x10 + idx);
            m.w64(p + pkt::SRC, s.wrapping_add(1));
            let tbl = XATABLEF + (h & 0xf) * 64;
            for k in 1..15u64 {
                let b = u64::from(m.r8(s + k));
                let (lo, hi) = (b & 0xf, b >> 4);
                let x3 = m.rf32(dst.wrapping_sub(4));
                let x4 = addss(mulss(k0, x3), m.rf32(tbl + 4 * hi));
                x0 = addss(mulss(x0, k1), x4);
                m.wf32(dst, x0);
                let x4 = addss(mulss(k0, x0), m.rf32(tbl + 4 * lo));
                let x3 = addss(mulss(x3, k1), x4);
                m.wf32(dst + 4, x3);
                dst += 8;
                m.w64(p + pkt::DST, dst);
            }
            s += 15;
            m.w64(p + pkt::SRC, s);
            if n <= 28 {
                break;
            }
            n = rest;
        }
        out = x0.to_bits();
    }
    m.w32(p + pkt::PREV2, out);
    let last = m.r32(dst.wrapping_sub(4));
    m.w32(p + pkt::PREV1, last);
    m.w64(p + pkt::SRC, src0);
}

/// Allocates via a tail call to the `CODANew` hook.
pub fn operator_new(s: &mut Snd, size: u64) -> SndPtr {
    let f = s.r64(CODANEW);
    CODA_NEW.get(f)(s, size)
}

/// Frees via a tail call to the `CODADelete` hook.
pub fn operator_delete(s: &mut Snd, p: SndPtr) {
    let f = s.r64(CODADELETE);
    CODA_DELETE.get(f)(s, p);
}

/// Constructor: clears the byte count, the leftover and to-do counts (one 8-byte store), and the history (8 bytes), and sets the packet decoder to `decodexac`. Nothing else is initialized.
pub fn ctor_c2(m: &mut Mem, this: SndPtr) {
    m.w32(this + xablk::BYTES, 0);
    m.w64(this + xablk::LEFT, 0);
    m.w64(this + xablk::PKT + pkt::PREV1, 0);
    m.w64(this + xablk::DECODER, DECODEXAC);
}

/// Alternate constructor entry: tail call of [`ctor_c2`].
pub fn ctor_c1(m: &mut Mem, this: SndPtr) {
    ctor_c2(m, this);
}

/// Returns `-1` for a null input or while samples are still to decode. Otherwise takes `samples` to decode from `data` (`bytes` is only stored) and returns 0.
pub fn feed(m: &mut Mem, this: SndPtr, source: SndPtr, bytes: i32, samples: i32) -> i32 {
    if source == 0 || m.ri32(this + xablk::TODO) != 0 {
        return -1;
    }
    m.wi32(this + xablk::TODO, samples);
    m.wi32(this + xablk::BYTES, bytes);
    m.w64(this + xablk::PKT + pkt::SRC, source);
    0
}

/// Decodes up to `n` samples to `out`: first the leftovers of the last partial block, then whole blocks straight into the output (calling `decodexac` directly), then one more block into the object's buffer through the stored decoder pointer, of which the needed head is copied out and the rest kept as leftovers.
/// Returns the samples written. The caller's pointer is not advanced.
/// Takes the output as a `float*` (its value is read once and never written back), not a pointer to a pointer.
pub fn decode(m: &mut Mem, this: SndPtr, out: SndPtr, n: i32) -> i32 {
    let mut o = out;
    m.w64(this + xablk::PKT + pkt::DST, o);
    let mut todo = m.ri32(this + xablk::TODO);
    if todo == 0 {
        return 0;
    }
    let p = this + xablk::PKT;
    let mut want = if todo <= n { todo } else { n };
    let left = m.ri32(this + xablk::LEFT);
    let mut done: i32;
    if left == 0 {
        done = 0;
    } else {
        done = if left > want { want } else { left };
        if done > 0 {
            let mut src = m.r64(this + xablk::NEXT);
            for _ in 0..done {
                let v = m.r32(src);
                m.w32(o, v);
                o += 4;
                src += 4;
            }
            m.w64(this + xablk::PKT + pkt::DST, o);
            m.w64(this + xablk::NEXT, src);
        }
        todo = todo.wrapping_sub(done);
        m.wi32(this + xablk::TODO, todo);
        m.wi32(this + xablk::LEFT, left.wrapping_sub(done));
        want = want.wrapping_sub(done);
    }
    let blocks = want / 28;
    let whole = blocks * 28;
    m.wi32(p + pkt::COUNT, whole);
    let tail = want - whole;
    if want >= 28 {
        decodexac(m, p);
        todo = m.ri32(this + xablk::TODO).wrapping_sub(whole);
        m.wi32(this + xablk::TODO, todo);
        done = done.wrapping_add(whole);
        let s = m.r64(p + pkt::SRC).wrapping_add(i64::from(blocks * 15).cast_unsigned());
        m.w64(p + pkt::SRC, s);
    }
    if tail > 0 {
        let to = m.r64(p + pkt::DST);
        m.w64(p + pkt::DST, this + xablk::BUF);
        m.wi32(p + pkt::COUNT, tail);
        let f = m.r64(this + xablk::DECODER);
        XA_PACKET.get(f)(m, p);
        todo = m.ri32(this + xablk::TODO).wrapping_sub(tail);
        m.wi32(this + xablk::TODO, todo);
        let s = m.r64(p + pkt::SRC).wrapping_add(15);
        m.w64(p + pkt::SRC, s);
        let end = m.r64(p + pkt::DST);
        let c = m.ri32(p + pkt::COUNT);
        m.w64(this + xablk::NEXT, end.wrapping_add((i64::from(c) * 4).cast_unsigned()));
        m.wi32(this + xablk::LEFT, c.wrapping_neg());
        let buf = end.wrapping_sub(0x70);
        m.w64(p + pkt::DST, buf);
        m.memcpy(to, buf, 4 * tail.wrap::<usize>());
        done = done.wrapping_add(tail);
    }
    if todo <= 0 {
        m.wi32(this + xablk::LEFT, 0);
    }
    done
}

/// Returns the history as an `XAFSTATE`: the 8 raw bytes (last sample, then the one before), as the two floats' bits.
pub fn get_state(m: &Mem, this: SndPtr) -> [u32; 2] {
    [m.r32(this + xablk::PKT + pkt::PREV1), m.r32(this + xablk::PKT + pkt::PREV2)]
}

/// Restores the history (two floats: last sample, then the one before) from `state`.
pub fn set_state(m: &mut Mem, this: SndPtr, state: SndPtr) {
    let a = m.r32(state);
    m.w32(this + xablk::PKT + pkt::PREV1, a);
    let b = m.r32(state + 4);
    m.w32(this + xablk::PKT + pkt::PREV2, b);
}

#[cfg(test)]
mod tests;
