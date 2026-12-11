//! Time stretcher node (pitch-preserving speed change by dropping or repeating crossfaded blocks,
//! guided by a per-block byte stream of best splice offsets). The node state holds: the next action
//! byte; the packet player handle (-1: none); the ratio (0.5..2); the accumulated timing error; the
//! block size in frames; the input frames left; the frames held in the carry buffer; the frames
//! ready in the output buffer; the read position in it; the carry buffer (one block); and the
//! output buffer.

use super::{call_filter, csize, node};
use crate::Snd;
use crate::cmn::sgetdata::sndi_getb;
use crate::cmn::spktctoh::sndpktplayi_voicetopackethandle;
use crate::cmn::spktplay::sndpktplay_framesoutstanding;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::{addss, divss, mulss, subss};
use crate::win::sdpktply::snddrv_getmastervoice;
use framework::cast::*;

pub const ADDR_TIMESTRETCH: u64 = IMAGE_BASE + 0x8f_23fa;
pub const CURSOR: u64 = 0x38;
pub const PKT: u64 = 0x40;
pub const RATIO: u64 = 0x44;
pub const ERR: u64 = 0x48;
pub const BLOCK: u64 = 0x4c;
pub const LEFT: u64 = 0x50;
pub const CARRY: u64 = 0x54;
pub const AVAIL: u64 = 0x58;
pub const POS: u64 = 0x5c;
pub const CARRYBUF: u64 = 0x60;
pub const OUTBUF: u64 = 0x858;

const MINUS_TWO: f32 = -2.0;

/// cmpltss/andps/andnps/orps: `-x` when `x < 0`, else `x` (NaN and -0 unchanged).
#[inline]
fn fabs_sse(x: f32) -> f32 {
    if x < 0.0 { -x } else { x }
}

/// `stretchframesneeded` reports how many input frames the upstream must supply so that [`stretch`] can produce `n` frames, simulating the block decisions on copies of the cursor and error (the state is not changed). Comparisons are signed.
pub fn stretchframesneeded(m: &Mem, st: SndPtr, n: u32) -> i32 {
    let avail = m.ri32(st + AVAIL);
    if avail >= n.cast_signed() {
        return 0;
    }
    let mut need = (n.cast_signed()).wrapping_sub(avail);
    let mut left = m.ri32(st + LEFT);
    let mut cursor = m.r64(st + CURSOR);
    let mut err = m.rf32(st + ERR);
    let mut total: i32 = 0;
    if need != 0 {
        let mut act: i32 = 0;
        let partial;
        loop {
            let bs = m.ri32(st + BLOCK);
            if left < bs {
                partial = true;
                break;
            }
            let used;
            if left >= bs.wrapping_shl(1) {
                act = determineaction(m, bs, &mut cursor, &mut err, m.rf32(st + RATIO));
                let bs = m.ri32(st + BLOCK);
                used = if act < 0 { bs.wrapping_shl(1) } else { bs };
            } else {
                act = 0;
                used = bs;
            }
            let produced = used.wrapping_add(act);
            total = total.wrapping_add(used);
            left = left.wrapping_sub(used);
            if need <= produced {
                partial = false;
                need = 0;
                break;
            }
            need = need.wrapping_sub(produced);
        }
        if act > 0 {
            total = total.wrapping_add(m.ri32(st + BLOCK));
        }
        if partial {
            total = total.wrapping_add(if need > left { left } else { need });
        }
    }
    let carry = m.ri32(st + CARRY);
    if total > carry { total.wrapping_sub(carry) } else { 0 }
}

/// `determineaction` chooses the action for a block of `bs` frames at `ratio`. The splice length is `*cursor[0] + bs/2`. Below ratio 1 it compares the error of a plain block (`err + bs - bs*ratio`) with that of a cut over two blocks (`(ratio*-2)*bs + (err + (2bs - len))`). The cut wins when its error is not larger: cursor += 2 and it returns `-len`. Otherwise cursor += 1 and it returns 0. At or above 1 the alternative is a repeat of `len` frames (`(err + (bs + len)) - bs*ratio`), which returns `len` with cursor += 1 either way. The chosen error is stored in `*err`.
pub fn determineaction(m: &Mem, bs: i32, cursor: &mut SndPtr, err: &mut f32, ratio: f32) -> i32 {
    let c = *cursor;
    let len = (bs / 2).wrapping_add(i32::from(m.r8(c)));
    let fbs = bs.to_f32_lossy();
    let e = *err;
    let bsr = mulss(fbs, ratio);
    let plain = subss(addss(e, fbs), bsr);
    if 1.0 > ratio {
        let alt =
            addss(mulss(mulss(ratio, MINUS_TWO), fbs), addss(e, bs.wrapping_shl(1).wrapping_sub(len).to_f32_lossy()));
        if fabs_sse(alt) > fabs_sse(plain) {
            *cursor = c.wrapping_add(1);
            *err = plain;
            0
        } else {
            *cursor = c.wrapping_add(2);
            *err = alt;
            len.wrapping_neg()
        }
    } else {
        let alt = subss(addss(e, bs.wrapping_add(len).to_f32_lossy()), bsr);
        *cursor = c.wrapping_add(1);
        if fabs_sse(alt) > fabs_sse(plain) {
            *err = plain;
            0
        } else {
            *err = alt;
            len
        }
    }
}

/// `stretch` drains the output buffer into `out`, then, while frames are wanted and a whole block is left, decides the action (only when two blocks are left, otherwise a plain block), applies it and drains again. After the last decision a positive action leaves its next block in the carry buffer. When frames are still wanted with less than a block left, it copies the raw remainder. Returns the frames written.
pub fn stretch(m: &mut Mem, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr) -> u32 {
    let mut want = n;
    let mut inp = inp;
    let mut out = out;
    let mut done = transferframes(m, st, &mut want, &mut out);
    let mut rem = want.cast_signed();
    if rem == 0 {
        return done;
    }
    let mut act: i32 = 0;
    let mut finished = false;
    loop {
        let bs = m.ri32(st + BLOCK);
        let left = m.ri32(st + LEFT);
        if left < bs {
            break;
        }
        act = 0;
        if left >= bs.wrapping_shl(1) {
            let mut cursor = m.r64(st + CURSOR);
            let mut err = m.rf32(st + ERR);
            act = determineaction(m, bs, &mut cursor, &mut err, m.rf32(st + RATIO));
            m.w64(st + CURSOR, cursor);
            m.wf32(st + ERR, err);
        }
        applyaction(m, st, &mut inp, act);
        done = done.wrapping_add(transferframes(m, st, &mut want, &mut out));
        rem = want.cast_signed();
        if rem == 0 {
            finished = true;
            break;
        }
    }
    if act > 0 {
        let bs = i64::from(m.ri32(st + BLOCK));
        m.memcpy(st + CARRYBUF, inp, csize((bs.trunc::<i32>()).wrapping_mul(4)));
        m.wi32(st + CARRY, bs.trunc::<i32>());
        inp = inp.wrapping_add((bs * 4).cast_unsigned());
    }
    if finished {
        return done;
    }
    let left = m.ri32(st + LEFT);
    if rem > left {
        rem = left;
    }
    m.memcpy(out, inp, csize(rem.wrapping_mul(4)));
    m.wi32(st + LEFT, left.wrapping_sub(rem));
    rem.wrapping_add(done.cast_signed()).cast_unsigned()
}

/// `transferframes` copies `min(*want, ready)` frames from the output buffer at the read position to `*out`, advancing both and lowering `*want`. Returns the count.
pub fn transferframes(m: &mut Mem, st: SndPtr, want: &mut u32, out: &mut SndPtr) -> u32 {
    let src = st + OUTBUF + (i64::from(m.ri32(st + POS)) * 4).cast_unsigned();
    let avail = m.ri32(st + AVAIL);
    let k = if ((*want).cast_signed()) > avail { avail } else { (*want).cast_signed() };
    m.memcpy(*out, src, csize(k.wrapping_mul(4)));
    m.wi32(st + POS, m.ri32(st + POS).wrapping_add(k));
    m.wi32(st + AVAIL, m.ri32(st + AVAIL).wrapping_sub(k));
    *want = want.wrapping_sub(k.cast_unsigned());
    *out = out.wrapping_add(u64::from(k.cast_unsigned()) * 4);
    k.cast_unsigned()
}

/// `applyaction` takes the block `a` (the carry buffer when it holds one, otherwise the input) and the next block `b`. Action 0 copies `a` (one block consumed). `k > 0` (repeat: `bs + k` frames out) copies `k` frames of `a` and crossfades `a` into `b` (one block consumed, `b` kept for the carry). `k < 0` (cut: `2bs - |k|` frames out) crossfades `a` into `b` and appends the tail of `b` (two blocks consumed). It sets the ready count, rewinds the read position, empties the carry and moves `*inp` past what was used.
pub fn applyaction(m: &mut Mem, st: SndPtr, inp: &mut SndPtr, act: i32) {
    let (a, mut b);
    if m.ri32(st + CARRY) > 0 {
        a = st + CARRYBUF;
        b = *inp;
    } else {
        a = *inp;
        b = a.wrapping_add((i64::from(m.ri32(st + BLOCK)) * 4).cast_unsigned());
    }
    let ob = st + OUTBUF;
    // Three-way split on the sign of `act`; the explicit chain keeps the original branch order.
    #[allow(clippy::comparison_chain)]
    if act == 0 {
        let bs = m.ri32(st + BLOCK);
        m.memcpy(ob, a, csize(bs.wrapping_mul(4)));
        m.wi32(st + LEFT, m.ri32(st + LEFT).wrapping_sub(bs));
        m.wi32(st + AVAIL, bs);
    } else if act > 0 {
        m.memcpy(ob, a, csize(act.wrapping_mul(4)));
        let bs = m.ri32(st + BLOCK);
        crossfade(m, a, b, ob.wrapping_add((i64::from(act) * 4).cast_unsigned()), bs, act);
        let bs = m.ri32(st + BLOCK);
        m.wi32(st + LEFT, m.ri32(st + LEFT).wrapping_sub(bs));
        m.wi32(st + AVAIL, bs.wrapping_add(act));
    } else {
        let bs = m.ri32(st + BLOCK);
        crossfade(m, a, b, ob, bs, act);
        let bs = i64::from(m.ri32(st + BLOCK));
        let dst = ob.wrapping_add((bs * 4).cast_unsigned());
        let src = b.wrapping_sub((i64::from(act) << 2).cast_unsigned());
        m.memcpy(dst, src, csize((bs.trunc::<i32>()).wrapping_add(act).wrapping_shl(2)));
        let bs = m.ri32(st + BLOCK);
        m.wi32(st + LEFT, m.ri32(st + LEFT).wrapping_sub(bs.wrapping_mul(2)));
        m.wi32(st + AVAIL, act.wrapping_add(bs.wrapping_mul(2)));
        b = b.wrapping_add((i64::from(bs) * 4).cast_unsigned());
    }
    *inp = b;
    m.w32(st + CARRY, 0);
    m.w32(st + POS, 0);
}

/// `sfilter_timestretchsetratio` sets ratio = `r / 4096`, clamped to 0.5..2. NaN is impossible.
pub fn sfilter_timestretchsetratio(m: &mut Mem, st: SndPtr, r: i32) {
    let v = mulss(r.to_f32_lossy(), f32::from_bits(0x3980_0000));
    m.wf32(st + RATIO, v);
    if 0.5 > v {
        m.wf32(st + RATIO, 0.5);
    } else if v > 2.0 {
        m.wf32(st + RATIO, 2.0);
    }
}

/// `sfilter_timestretch` with no input left tail-calls the upstream for 200 frames and returns its result. Otherwise it computes the frames needed, refuses (returns 0) when a packet player is attached and has fewer outstanding, pulls them into `inp`, stretches into `out` and zero-fills what is short. Returns `n`.
pub fn sfilter_timestretch(s: &mut Snd, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr, _port: i32) -> u32 {
    let up = s.r64(st + node::IN1);
    let port = i32::from(s.r8(st + node::PORT));
    if s.ri32(st + LEFT) == 0 {
        return call_filter(s, up, 200, out, inp, port);
    }
    let need = stretchframesneeded(s, st, n);
    let pkt = s.ri32(st + PKT);
    if pkt >= 0 && need > sndpktplay_framesoutstanding(s, pkt) {
        return 0;
    }
    if need != 0 && call_filter(s, up, need.cast_unsigned(), out, inp, port) == 0 {
        return 0;
    }
    let got = stretch(s, st, n, inp, out);
    if got < n {
        let at = out.wrapping_add(u64::from(got) * 4);
        s.memset(at, 0, (n.wrapping_sub(got) << 2) as usize);
    }
    n
}

/// `sfilter_timestretchinit` sets the run pointer and clears the restore pointer (`node::RESTORE`),
/// the packet player of `voice`'s master (-1 for a negative voice), the action stream at `hdr + 6`,
/// ratio 1 and error 0, block = `hdr[1]*2`, and input frames = big-endian u32 at `hdr + 2`, with
/// empty buffers. The input link is not touched. Returns 0.
pub fn sfilter_timestretchinit(m: &mut Mem, st: SndPtr, hdr: SndPtr, voice: i32) -> i32 {
    m.w64(st + node::RUN, ADDR_TIMESTRETCH);
    m.w64(st + node::RESTORE, 0);
    let pkt = if voice < 0 { -1 } else { sndpktplayi_voicetopackethandle(m, snddrv_getmastervoice(m, voice)) };
    m.wi32(st + PKT, pkt);
    m.w64(st + CURSOR, hdr.wrapping_add(6));
    m.w64(st + RATIO, 0x3f80_0000);
    m.wi32(st + BLOCK, i32::from(m.r8(hdr + 1)) << 1);
    let total = sndi_getb(m, hdr + 2, 4).trunc::<i32>();
    m.wi32(st + LEFT, total);
    m.w64(st + CARRY, 0);
    m.w32(st + POS, 0);
    0
}

/// `crossfade` writes `n` frames to `dst`. For `i < n - |k|` it writes `a[i + |k|]*w + (1 - w)*a[i]`. For the last `|k|` frames it writes `(1 - w)*a[n - |k| + j] + b[j]*w`. `w` runs from 1 down (`k > 0`) or from 0 up (`k <= 0`) in steps of `1/n`, using the sign table {1, -1}. When `|k| >= n` the second loop starts before `a`/`dst` (index `n - |k|`); this out-of-range start is kept deliberately to reproduce the behaviour exactly.
pub fn crossfade(m: &mut Mem, a: SndPtr, b: SndPtr, dst: SndPtr, n: i32, k: i32) {
    // negl/cmovl: |k| (i32::MIN stays i32::MIN).
    let ak = if k > 0 { k } else { k.wrapping_neg() };
    let fn_ = n.to_f32_lossy();
    let mut w: f32 = if k > 0 { 1.0 } else { 0.0 };
    let step = divss(if k > 0 { -1.0 } else { 1.0 }, fn_);
    let rd = |m: &Mem, p: SndPtr, i: i64| m.rf32(p.wrapping_add((i * 4).cast_unsigned()));
    if ak < n {
        let akl = i64::from(ak);
        for i in 0..(i64::from(n) - akl) {
            let x3 = mulss(rd(m, a, i + akl), w);
            let x4 = addss(mulss(subss(1.0, w), rd(m, a, i)), x3);
            m.wf32(dst.wrapping_add((i * 4).cast_unsigned()), x4);
            w = addss(w, step);
        }
    }
    if ak > 0 {
        let off = i64::from(n.wrapping_sub(ak));
        for j in 0..i64::from(ak) {
            let x3 = mulss(rd(m, b, j), w);
            let x4 = addss(mulss(subss(1.0, w), rd(m, a, off + j)), x3);
            m.wf32(dst.wrapping_add(((off + j) * 4).cast_unsigned()), x4);
            w = addss(w, step);
        }
    }
}

#[cfg(test)]
mod tests;
