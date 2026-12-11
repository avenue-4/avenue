//! The dynamic (streamed) driver voice: its unpack node, FT16
//! output node and optional time stretch live in the voice's driver state (the per-voice
//! driver state table, see [`crate::globals::drvvoice`]); the node passed in is the voice's
//! parameter block (a 16-bit voice number, and the unpacker's frames-played query).

use crate::Snd;
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free};
use crate::dispatch::{FILTER_RESTORE, GETFRAME};
use crate::globals::{SNDDRV, drvvoice as dv, snddrv};
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::mix::sfft16::sfilter_ft16init;
use crate::mix::sfhpffir8::{sfilter_createhpffir8, sfilter_modifyhpffir8};
use crate::mix::sfilter::{sfilter_add, sfilter_remove};
use crate::mix::sflpf::{sfilter_createlpfrc, sfilter_modifylpfrc};
use crate::mix::sfupsnd::sndi_unpackallinit;
use crate::mix::stretch::{sfilter_timestretchinit, sfilter_timestretchsetratio};
use crate::mix::with_local_snd;
use crate::sse::{divss, mulss};
use framework::cast::*;

pub const ADDR_DYNRVSETTIMEMULT: u64 = IMAGE_BASE + 0x8e_d0de;
pub const ADDR_DYNRVSETLOWPASS: u64 = IMAGE_BASE + 0x8e_d10b;
pub const ADDR_DYNRVSETHIGHPASS: u64 = IMAGE_BASE + 0x8e_d241;
pub const ADDR_DYNRVGETFRAME: u64 = IMAGE_BASE + 0x8e_d320;
pub const ADDR_DYNRVINIT: u64 = IMAGE_BASE + 0x8e_d353;
pub const ADDR_DYNRVSTOP: u64 = IMAGE_BASE + 0x8e_d48b;

/// The driver state of the voice whose index is the i16 at `node+2` (`movswq; imulq $0x1c0`).
fn state_of(m: &Mem, node: SndPtr) -> SndPtr {
    let v = i64::from(m.ri16(node + 2));
    m.r64(SNDDRV + snddrv::VOICES).wrapping_add((v.cast_unsigned()).wrapping_mul(dv::SIZE))
}

/// Sets the voice's time-stretch ratio, if it has a stretch node.
pub fn sfilter_dynrvsettimemult(s: &mut Snd, node: SndPtr, r: i32) {
    let st = s.r64(state_of(s, node) + dv::STRETCH);
    if st == 0 {
        return;
    }
    sfilter_timestretchsetratio(s, st, r);
}

/// Sets a low-pass cutoff on the voice. A cutoff below half the voice's sample rate (u16 in `rate`) gives the voice, once, an RC low-pass node (order 2, stored in the driver state as `lowpass`) in its chain, set to `{hz << 8, rate << 8, 256}`. At or above that limit, or for NaN, the node is unlinked and
/// freed.
pub fn sfilter_dynrvsetlowpass(s: &mut Snd, node: SndPtr, hz: i32) {
    let v = crate::globals::voice_ptr(s, i64::from(s.ri16(node + 2)));
    let base = state_of(s, node);
    let x = divss(hz.to_f32_lossy(), mulss(f32::from(s.r16(v + 0x1c)), 0.5)); // The cutoff limit is half the voice's sample rate.
    let slot = base + 0x20;
    if x < 1.0 {
        if s.r64(slot) == 0 {
            let n = sndmemi_allocz(s, 0x48);
            s.w64(slot, n);
            sfilter_createlpfrc(s, n);
            let n = s.r64(slot);
            s.w16(n + 0x30, 2);
            sfilter_add(s, base + dv::CHAIN, n);
        }
        let rate = i32::from(s.r16(v + 0x1c));
        let n = s.r64(slot);
        with_local_snd(s, 0xc, |s, l| {
            s.wi32(l, hz << 8);
            s.wi32(l + 4, rate << 8);
            s.wi32(l + 8, 0x100);
            sfilter_modifylpfrc(s, n, l);
        });
    } else {
        let n = s.r64(slot);
        if n == 0 {
            return;
        }
        sfilter_remove(s, base + dv::CHAIN, n);
        let n = s.r64(slot);
        sndmemi_free(s, n);
        s.w64(slot, 0);
    }
}

/// Sets a high-pass cutoff on the voice. A positive cutoff gives the voice, once, an 8-tap FIR high-pass node (order 3, stored in the driver state as `highpass`) in its chain, set to `{hz << 8, voice rate << 8}`. Zero or below unlinks and frees
/// it.
pub fn sfilter_dynrvsethighpass(s: &mut Snd, node: SndPtr, hz: i32) {
    let vi = i64::from(s.ri16(node + 2));
    let base = state_of(s, node);
    let slot = base + 0x28;
    if hz > 0 {
        if s.r64(slot) == 0 {
            let n = sndmemi_allocz(s, 0x78);
            s.w64(slot, n);
            sfilter_createhpffir8(s, n);
            let n = s.r64(slot);
            s.w16(n + 0x30, 3);
            sfilter_add(s, base + dv::CHAIN, n);
        }
        let n = s.r64(slot);
        let rate = i32::from(s.r16(crate::globals::voice_ptr(s, vi) + 0x1c));
        with_local_snd(s, 8, |s, l| {
            s.wi32(l, hz << 8);
            s.wi32(l + 4, rate << 8);
            sfilter_modifyhpffir8(s, n, l);
        });
    } else {
        let n = s.r64(slot);
        if n == 0 {
            return;
        }
        sfilter_remove(s, base + dv::CHAIN, n);
        let n = s.r64(slot);
        sndmemi_free(s, n);
        s.w64(slot, 0);
    }
}

/// Returns the frame count reported by the voice's unpack node, or -1 if there is none.
pub fn sfilter_dynrvgetframe(m: &Mem, node: SndPtr) -> i32 {
    let f = m.r64(node + 8);
    if f == 0 {
        return -1;
    }
    let un = m.r64(state_of(m, node) + dv::UNPACK);
    GETFRAME.get(f)(m, un)
}

/// Builds the voice's node chain from the parameters: voice (a 16-bit value), codec (an 8-bit value),
/// two 32-bit values, frame count (32-bit), data and time-stretch header. It creates the unpack
/// node (order 5), an FT16 node (order 1) and, when a header is present, a time-stretch node (order 4)
/// whose voice is -1 for a sample with frames.
pub fn sfilter_dynrvinit(s: &mut Snd, node: SndPtr, p: SndPtr) -> i32 {
    let v = i32::from(s.ri16(p + 2));
    s.wi16(node + 2, v.trunc::<i16>());
    let base = s.r64(SNDDRV + snddrv::VOICES).wrapping_add((i64::from(v).cast_unsigned()).wrapping_mul(dv::SIZE));
    let chain = base + dv::CHAIN;
    s.w64(chain, 0);
    for off in [0x28, 0x20, dv::STRETCH, dv::FT16, dv::UNPACK] {
        s.w64(base + off, 0);
    }
    let (data, codec, a3, a4, a5, frames) = (
        s.r64(p + 0x18),
        i32::from(s.r8(p + 4)),
        s.ri32(p + 8),
        s.ri32(p + 0xc),
        i32::from(s.r8(p + 5)),
        s.ri32(p + 0x10),
    );
    let un = sndi_unpackallinit(s, data, codec, a3, a4, a5, frames, v, node + 8);
    s.w64(base + dv::UNPACK, un);
    s.w16(un + 0x30, 5);
    sfilter_add(s, chain, un);
    let ft = sndmemi_allocz(s, 0x38);
    s.w64(base + dv::FT16, ft);
    sfilter_ft16init(s, ft);
    let ft = s.r64(base + dv::FT16);
    s.w16(ft + 0x30, 1);
    sfilter_add(s, chain, ft);
    let hdr = s.r64(p + 0x20);
    if hdr == 0 {
        return 1;
    }
    let tv = if s.r32(p + 0x10) >= 1 { -1 } else { v };
    let st = sndmemi_allocz(s, 0x1848);
    s.w64(base + dv::STRETCH, st);
    sfilter_timestretchinit(s, st, hdr, tv);
    let st = s.r64(base + dv::STRETCH);
    s.w16(st + 0x30, 4);
    sfilter_add(s, chain, st);
    1
}

/// Unlinks the voice's whole chain, restoring and freeing every node except the two embedded in the driver state (`unpack` and `ft16`).
pub fn sfilter_dynrvstop(s: &mut Snd, node: SndPtr) {
    let base = state_of(s, node);
    let head = base + dv::CHAIN;
    let mut next = s.r64(head);
    if next == 0 {
        return;
    }
    loop {
        let mut n = next;
        next = s.r64(n + 0x10);
        if n != base + dv::NODE && n != base + dv::DYNRV {
            let f = s.r64(n + 8);
            if f != 0 {
                FILTER_RESTORE.get(f)(s, n);
                n = s.r64(head);
            }
            sndmemi_free(s, n);
        }
        s.w64(head, next);
        if next == 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
