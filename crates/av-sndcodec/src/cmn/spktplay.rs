//! Packet player state in guest memory: the number of pending callbacks (i32), the callback queue
//! (entries of u16 kind (1 buffer done, 0 frames done), u16 player, u64 value), and the player pointers.
//! A player: voice handle (i32), read index per channel (i16[4]), frames queued per channel (i16[4]),
//! ring size (i16), the channel that drives the callbacks (i8), a "submitting" flag (u8), callback cursor (i16),
//! frames queued (i32), frames out (i32), buffer-done callback, frames-done callback, user data, number of heap buffers (u8) in a u64[] array, and the ring of frames (i32 size with a flag in bit 31, then u64 data per channel).

use super::smemman::sndmemi_free;
use super::sstop::snd_stop;
use crate::Snd;
use crate::dispatch::{PKT_BUFFER, PKT_FRAMES};
use crate::globals::{SNDGS, SNDPPS, sndgs};
use crate::mem::{Mem, SndPtr};
use framework::cast::*;

/// The pointer to player `i` (`sndpps + 0x608 + 8*i`).
pub fn player(m: &Mem, i: i32) -> SndPtr {
    m.r64(SNDPPS.wrapping_add(0x608).wrapping_add((i64::from(i) * 8).cast_unsigned()))
}

fn frame(p: SndPtr, k: i16) -> SndPtr {
    p.wrapping_add(0x74).wrapping_add((i64::from(k) * 40).cast_unsigned())
}

fn push_callback(m: &mut Mem, kind: u16, pl: i32, payload: Option<u64>, payload32: u32) {
    let n = m.ri32(SNDPPS);
    let e = SNDPPS.wrapping_add((i64::from(n) * 16).cast_unsigned());
    m.w16(e + 8, kind);
    m.w16(e + 0xa, pl.trunc::<u16>());
    match payload {
        Some(v) => m.w64(e + 0x10, v),
        // Only the low 32 bits of the value are written.
        None => m.w32(e + 0x10, payload32),
    }
    m.wi32(SNDPPS, n.wrapping_add(1));
}

/// Frames queued plus frames out of player `i`; returns -10 before init.
pub fn sndpktplay_framesoutstanding(m: &Mem, i: i32) -> i32 {
    if m.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    let p = player(m, i);
    m.ri32(p + 0x20).wrapping_add(m.ri32(p + 0x24))
}

/// Stops the player's voice, flushes the pending callbacks, clears the handle and frees its heap buffers. Returns -10 before init, otherwise 0.
pub fn sndpktplay_stop(s: &mut Snd, i: i32) -> i32 {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    let p = player(s, i);
    let h = s.ri32(p);
    snd_stop(s, h);
    sndpktplayi_flushcallbackdata(s);
    s.wi32(p, -1);
    let mut n = s.r8(p + 0x4a);
    if n != 0 {
        let mut k = 0u64;
        loop {
            let b = s.r64(p + 0x50 + 8 * k);
            if b != 0 {
                sndmemi_free(s, b);
                n = s.r8(p + 0x4a);
            }
            k += 1;
            if k >= u64::from(n) {
                break;
            }
        }
    }
    0
}

/// Runs the queued callbacks in order, re-reading the count each time since a callback may queue more, then empties the queue.
/// Kind != 0 calls `player.f30(value, user)`; kind 0 calls `player.f38(player, (int)value, user)`.
pub fn sndpktplayi_flushcallbackdata(s: &mut Snd) {
    let mut k: i64 = 0;
    while k < i64::from(s.ri32(SNDPPS)) {
        let e = SNDPPS + 8 + 16 * k.cast_unsigned();
        let pl = s.r16(e + 2);
        let p = player(s, i32::from(pl));
        let user = s.r64(p + 0x40);
        if s.r16(e) != 0 {
            let f = PKT_BUFFER.get(s.r64(p + 0x30));
            let v = s.r64(e + 8);
            f(s, v, user);
        } else {
            let f = PKT_FRAMES.get(s.r64(p + 0x38));
            let v = s.ri32(e + 8);
            f(s, i32::from(pl), v, user);
        }
        k += 1;
    }
    s.wi32(SNDPPS, 0);
}

/// Buffer-done step shared by both paths of [`sndpktplayi_get`]: queues `f30(frame[cursor].data[0])` when there is a callback, and advances the cursor in the ring.
fn advance_cursor(m: &mut Mem, p: SndPtr, pl: i32) {
    let c = m.ri16(p + 0x1c);
    if m.r64(p + 0x30) != 0 {
        let v = m.r64(frame(p, c) + 4);
        push_callback(m, 1, pl, Some(v), 0);
    }
    let c = m.ri16(p + 0x1c).wrapping_add(1);
    m.wi16(p + 0x1c, c);
    if c >= m.ri16(p + 0x18) {
        m.wi16(p + 0x1c, 0);
    }
}

/// The next frame of channel `ch` of player `pl`: its size (low 31 bits, sign-extended) to `*size`, the flag (bit 31 as 0/-1) to `*flag`, advances the channel's ring and returns the channel's data pointer (0xffffffff for a null one). With nothing queued returns 0, after (on the driving channel, when not submitting) completing the buffer under the callback cursor.
pub fn sndpktplayi_get(m: &mut Mem, pl: i32, ch: i32, size: SndPtr, sign: SndPtr) -> u64 {
    let p = player(m, pl);
    let chx = i64::from(ch).cast_unsigned();
    let rd = p + 8 + 2 * chx;
    let queued = p + 0x10 + 2 * chx;
    if m.ri16(queued) == 0 {
        if i32::from(m.ri8(p + 0x1a)) == ch && m.r8(p + 0x1b) == 0 && m.r16(rd) != m.r16(p + 0x1c) {
            advance_cursor(m, p, pl);
        }
        return 0;
    }
    let k = m.ri16(rd);
    let f = frame(p, k);
    let w = m.ri32(f);
    m.wi32(size, w.wrapping_shl(1) >> 1);
    m.wi32(sign, w >> 31);
    if i32::from(m.ri8(p + 0x1a)) == ch {
        if m.r16(rd) != m.r16(p + 0x1c) {
            advance_cursor(m, p, pl);
        }
        let n = m.ri32(f).wrapping_shl(1) >> 1;
        let a = m.ri32(p + 0x20).wrapping_sub(n);
        m.wi32(p + 0x20, a);
        let b = m.ri32(p + 0x24).wrapping_add(n);
        m.wi32(p + 0x24, b);
    }
    let r = m.ri16(rd).wrapping_add(1);
    m.wi16(rd, r);
    if r >= m.ri16(p + 0x18) {
        m.wi16(rd, 0);
    }
    let q = m.ri16(queued).wrapping_sub(1);
    m.wi16(queued, q);
    if q == 0 && i32::from(m.ri8(p + 0x1a)) == ch {
        m.w8(p + 0x1b, 0);
    }
    let d = m.r64(f + 4 + 8 * chx);
    if d != 0 { d } else { 0xffff_ffff }
}

/// On the driving channel, `n` frames are no longer out; queues the frames-done callback when the player has one (only the low 32 bits of the entry's value are written).
pub fn sndpktplayi_freeframes(m: &mut Mem, pl: i32, ch: i32, n: i32) {
    let p = player(m, pl);
    if i32::from(m.ri8(p + 0x1a)) != ch {
        return;
    }
    let v = m.ri32(p + 0x24).wrapping_sub(n);
    m.wi32(p + 0x24, v);
    if m.r64(p + 0x38) == 0 {
        return;
    }
    push_callback(m, 0, pl, None, n.cast_unsigned());
}

#[cfg(test)]
mod tests;
