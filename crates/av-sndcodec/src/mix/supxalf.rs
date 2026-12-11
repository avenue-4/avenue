//! Looped XA unpacker for a sample held in memory. It is installed in mixer slot 7 at init,
//! and the module banks in the game's data files play their looped XA samples through it.
//! Node fields: the process function, the restore function, the decoder, and the data.
//! The length in frames (stored, never read), the frames done (the position in the sample),
//! the loop state saved flag, the head fed flag, the loop start, and the loop end (inclusive),
//! and the decoder history at the loop start (the two floats' bits).

use super::uip;
use super::with_local_snd;
use crate::Snd;
use crate::coda::eaxadecf::{ctor_c1, decode, feed, get_state, operator_delete, operator_new, set_state, xablk};
use crate::mem::{IMAGE_BASE, Mem, SndPtr};

pub const UNPACKXALF: u64 = IMAGE_BASE + 0x8f_1c50;
pub const UNPACKGETFRAMEXALF: u64 = IMAGE_BASE + 0x8f_1e36;
pub const UNPACKXALFRESTORE: u64 = IMAGE_BASE + 0x8f_1e3f;
pub const UNPACKXALFINIT: u64 = IMAGE_BASE + 0x8f_1e9b;

/// Byte offsets of the node fields used by the init and unpack functions.
pub mod xalf {
    pub const DECODER: u64 = 0x38;
    pub const DATA: u64 = 0x40;
    pub const FRAMES: u64 = 0x48;
    pub const DONE: u64 = 0x4c;
    pub const LOOPED: u64 = 0x50;
    pub const FED: u64 = 0x54;
    pub const LOOP_START: u64 = 0x58;
    pub const LOOP_END: u64 = 0x5c;
    pub const STATE: u64 = 0x60;
    pub const SIZE: usize = 0x68;
}

/// The stack buffer `SFILTER_unpackxalf` decodes the loop's lead-in into (-0xa8..-0x30 of its
/// frame: 30 floats; the lead-in is `loop start % 28` < 28 samples).
const SCRATCH: usize = 0x78;

/// Writes `n` frames of a looped XA sample into `out`. It never finishes on its own.
/// The first call feeds the decoder the blocks before the loop start (`28 * (start / 28)` samples).
/// Whenever the decoder runs dry, the position goes back to the block holding the loop start,
/// and the decoder is fed from there to the loop end (`end - 28 * (start / 28) + 1` samples,
/// starting at `data + 15 * (start / 28)`).
/// On the first pass, the decoder's history at that point is saved, and decoding continues
/// immediately from the block start. On later passes the saved history is restored, and the
/// `start % 28` samples of the block before the loop start are decoded into a stack buffer and
/// discarded. They advance the position but are not written to the result.
/// The first pass does not skip the lead-in: it plays from the block start.
/// The saved history is the one at the end of the whole first pass, not the one at the loop start.
/// Returns the number of frames written.
pub fn sfilter_unpackxalf(s: &mut Snd, node: SndPtr, n: u32, _inp: SndPtr, out: SndPtr, _x: i32) -> i32 {
    let mut n = n.cast_signed();
    let mut out = out;
    if s.ri32(node + xalf::FED) == 0 {
        let q = s.ri32(node + xalf::LOOP_START) / 28;
        let c = q.wrapping_mul(28);
        let (dec, data) = (s.r64(node + xalf::DECODER), s.r64(node + xalf::DATA));
        feed(s, dec, data, c.wrapping_mul(4), c);
        s.wi32(node + xalf::FED, 1);
    }
    let mut total = 0i32;
    while n != 0 {
        let dec = s.r64(node + xalf::DECODER);
        let r = decode(s, dec, out, n);
        out = out.wrapping_add((i64::from(r) * 4).cast_unsigned());
        total = total.wrapping_add(r);
        let d = s.ri32(node + xalf::DONE).wrapping_add(r);
        s.wi32(node + xalf::DONE, d);
        n = n.wrapping_sub(r);
        if n <= 0 {
            continue;
        }
        let start = s.ri32(node + xalf::LOOP_START);
        let q = start / 28;
        let block = q.wrapping_mul(28);
        let left = s.ri32(node + xalf::LOOP_END).wrapping_sub(block);
        s.wi32(node + xalf::DONE, block);
        let dec = s.r64(node + xalf::DECODER);
        let src = s.r64(node + xalf::DATA).wrapping_add(i64::from(q.wrapping_mul(15)).cast_unsigned());
        feed(s, dec, src, left.wrapping_mul(4).wrapping_add(4), left.wrapping_add(1));
        if s.ri32(node + xalf::LOOPED) != 0 {
            let lead = start.wrapping_sub(block);
            let st = [s.r32(node + xalf::STATE), s.r32(node + xalf::STATE + 4)];
            let r = with_local_snd(s, 8, |s, state| {
                s.w32(state, st[0]);
                s.w32(state + 4, st[1]);
                set_state(s, dec, state);
                with_local_snd(s, SCRATCH, |s, buf| decode(s, dec, buf, lead))
            });
            let d = s.ri32(node + xalf::DONE).wrapping_add(r);
            s.wi32(node + xalf::DONE, d);
        } else {
            let st = get_state(s, dec);
            s.w32(node + xalf::STATE, st[0]);
            s.w32(node + xalf::STATE + 4, st[1]);
            let r = decode(s, dec, out, n);
            total = total.wrapping_add(r);
            out = out.wrapping_add((i64::from(r) * 4).cast_unsigned());
            let d = s.ri32(node + xalf::DONE).wrapping_add(r);
            s.wi32(node + xalf::DONE, d);
            n = n.wrapping_sub(r);
            s.wi32(node + xalf::LOOPED, 1);
        }
    }
    total
}

/// Returns the current position in the sample (`DONE`).
pub fn sfilter_unpackgetframexalf(m: &Mem, node: SndPtr) -> i32 {
    m.ri32(node + xalf::DONE)
}

/// Destroys and frees the decoder, if one exists.
pub fn sfilter_unpackxalfrestore(s: &mut Snd, node: SndPtr) {
    let d = s.r64(node + xalf::DECODER);
    if d == 0 {
        return;
    }
    dtor_d1(s, d);
    operator_delete(s, d);
}

/// Sets the run and restore functions, the data, the length, the loop start,
/// and the loop end from the params. Clears the counters and flags, starting with
/// `DONE`. Creates a new decoder, not yet fed. Sets the getframe query in the params.
pub fn sfilter_unpackxalfinit(s: &mut Snd, node: SndPtr, p: SndPtr) {
    s.w64(node, UNPACKXALF);
    s.w64(node + 8, UNPACKXALFRESTORE);
    let d = s.r64(p + uip::DATA);
    s.w64(node + xalf::DATA, d);
    let len = s.r32(p + uip::FRAMES);
    s.w32(node + xalf::FRAMES, len);
    s.w64(node + xalf::DONE, 0);
    s.w32(node + xalf::FED, 0);
    let a = s.r32(p + uip::ARG3);
    s.w32(node + xalf::LOOP_START, a);
    let b = s.r32(p + uip::ARG4);
    s.w32(node + xalf::LOOP_END, b);
    let o = operator_new(s, xablk::SIZE);
    ctor_c1(s, o);
    s.w64(node + xalf::DECODER, o);
    s.w64(p + uip::GETFRAME, UNPACKGETFRAMEXALF);
}

/// Empty: the decoder type has nothing to release.
pub fn dtor_d2(_m: &mut Mem, _this: SndPtr) {}

/// Tail-calls [`dtor_d2`].
pub fn dtor_d1(m: &mut Mem, this: SndPtr) {
    dtor_d2(m, this);
}

#[cfg(test)]
mod tests;
