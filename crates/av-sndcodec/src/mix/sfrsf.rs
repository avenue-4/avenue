//! Resampler node: the pitch (16.16 fixed point) is a u32, the fraction carried between calls is a
//! u32, the core is [`crate::dispatch::RSF_CORE`], primed is a u16, taps is an i16 giving the
//! number of samples kept before the current one (1 for the cubic core, 0 for the linear one), and
//! the last input samples are an array of four i32 values.

use crate::Snd;
use crate::dispatch::RSF_CORE;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::mix::{call_filter, node, with_local_snd};
use framework::cast::*;

pub const ADDR_RSFCSSE: u64 = IMAGE_BASE + 0x8f_27c4;
pub const ADDR_RSFC3DN: u64 = IMAGE_BASE + 0x8f_27ca;
pub const ADDR_RSF: u64 = IMAGE_BASE + 0x8f_27d9;
pub const ADDR_RSFCC: u64 = IMAGE_BASE + 0x8f_2d00;
pub const ADDR_RSFLC: u64 = IMAGE_BASE + 0x8f_54bc;

const PITCH: u64 = 0x38;
const FRAC: u64 = 0x3c;
const CORE: u64 = 0x40;
const PRIMED: u64 = 0x48;
const TAPS: u64 = 0x4a;
const HIST: u64 = 0x4c;

/// The SSE and 3DNow! kernels are empty on the Mac build. They are only reached with CPU flags that `SNDI_detectcpu` never reports.
pub fn rsfc_empty(_: &mut Mem, _: i32, _: SndPtr, _: SndPtr, _: SndPtr, _: SndPtr, _: i32, _: i32) {}

pub fn sfilter_rsfsetpitch(m: &mut Mem, st: SndPtr, p: i32) {
    m.wi32(st + PITCH, p);
}

/// Initialises the resampler: the run function is set, no restore is kept, the fraction, primed and taps are zeroed, and the history is cleared.
/// The core is linear unless `cubic` is set. Cubic sets one tap and picks the kernel from the CPU flags `cpu`: bit 1 selects the SSE kernel, else bit 2 the 3DNow! kernel, else the plain cubic kernel.
pub fn sfilter_rsfinit(m: &mut Mem, st: SndPtr, cpu: u8, cubic: i32) {
    m.w64(st + node::RUN, ADDR_RSF);
    m.w64(st + node::RESTORE, 0);
    m.w32(st + FRAC, 0);
    m.w32(st + PRIMED, 0);
    let core = if cubic == 0 {
        ADDR_RSFLC
    } else {
        m.w16(st + TAPS, 1);
        if cpu & 2 != 0 {
            ADDR_RSFCSSE
        } else if cpu & 4 != 0 {
            ADDR_RSFC3DN
        } else {
            ADDR_RSFCC
        }
    };
    m.w64(st + CORE, core);
    m.w64(st + HIST + 8, 0);
    m.w64(st + HIST, 0);
}

fn keep_history(m: &mut Mem, st: SndPtr, src: SndPtr, idx: u32) {
    for k in 0..4u32 {
        let v = m.r32(src.wrapping_add(4 * u64::from(idx.wrapping_add(k))));
        m.w32(st + HIST + 4 * u64::from(k), v);
    }
}

fn clear_history(m: &mut Mem, st: SndPtr) {
    m.w64(st + HIST + 8, 0);
    m.w64(st + HIST, 0);
}

/// Run function for the resampler: produces `n` frames into `b` and returns `n`.
/// At pitch 1.0 (`0x1_0000`) the upstream writes straight into `b`. The first call asks for `n + 4 - taps` frames. Later calls get the history from tap `taps` onward in front and ask for `n`. The last 4 input samples become the history.
/// Otherwise `(pitch * n + frac) >> 16` input frames (u32) are pulled into `a` after the history. The first call uses `taps` zeros and `4 - taps` more frames. The core then interpolates `n` frames into `b` from `a`, moved back so the current sample sits after `taps` history samples. It keeps the last 4 input samples it reached and the fraction.
/// An upstream answer of 0 ends the stream: the state is primed, the history is cleared, and 0 is returned.
/// Bug kept: at pitch 1.0, a primed node asked for fewer than 4 frames reads its history at the 32-bit index `n - 4` (zero-extended), far past the buffer, and faults.
pub fn sfilter_rsf(s: &mut Snd, st: SndPtr, n: u32, a: SndPtr, b: SndPtr, _port: i32) -> u32 {
    let pitch = s.r32(st + PITCH);
    let up = s.r64(st + node::IN1);
    let port = i32::from(s.r8(st + node::PORT));
    if pitch == 0x1_0000 {
        let primed = s.r16(st + PRIMED);
        let taps = i32::from(s.ri16(st + TAPS));
        let mut bb = b;
        let cnt = if primed == 0 {
            n.wrapping_add(4).wrapping_sub(taps.cast_unsigned())
        } else {
            if taps <= 3 {
                let k = 4 - taps;
                let h = st + HIST + 4 * i64::from(taps).cast_unsigned();
                for i in 0..k.wrap::<u64>() {
                    let v = s.r32(h + 4 * i);
                    s.w32(bb, v);
                    bb += 4;
                }
            }
            n
        };
        let mut r = n;
        let mut primed = primed;
        if up != 0 {
            r = call_filter(s, up, cnt, a, bb, port);
            primed = s.r16(st + PRIMED);
        }
        if r == 0 {
            if primed == 0 {
                s.w16(st + PRIMED, 1);
            }
            clear_history(s, st);
            return 0;
        }
        let idx = if primed == 0 {
            s.w16(st + PRIMED, 1);
            n.wrapping_sub(i32::from(s.ri16(st + TAPS)).cast_unsigned())
        } else {
            n.wrapping_sub(4)
        };
        keep_history(s, st, bb, idx);
        return n;
    }
    let mut want = pitch.wrapping_mul(n).wrapping_add(s.r32(st + FRAC)) >> 16;
    let mut src = a;
    if s.r16(st + PRIMED) == 0 {
        let taps = i32::from(s.ri16(st + TAPS));
        want = want.wrapping_add(4).wrapping_sub(taps.cast_unsigned());
        if taps > 0 {
            let len = 4 + 4 * u64::from(taps.cast_unsigned() - 1);
            s.memset(src, 0, len.wrap::<usize>());
            src += len;
        }
    } else {
        for k in 0..4u64 {
            let v = s.r32(st + HIST + 4 * k);
            s.w32(src + 4 * k, v);
        }
        src += 16;
    }
    if want != 0 && up != 0 && call_filter(s, up, want, b, src, port) == 0 {
        if s.r16(st + PRIMED) == 0 {
            s.w16(st + PRIMED, 1);
        }
        clear_history(s, st);
        return 0;
    }
    if s.r16(st + PRIMED) != 0 {
        src = src.wrapping_add((i64::from(s.ri16(st + TAPS)).cast_unsigned()).wrapping_mul(4)).wrapping_sub(16);
    } else {
        s.w16(st + PRIMED, 1);
    }
    let pitch = s.r32(st + PITCH);
    let frac = s.r32(st + FRAC);
    let core = s.r64(st + CORE);
    with_local_snd(s, 8, |s, l| {
        let (fp, ip) = (l, l + 4);
        s.w32(fp, frac << 16);
        s.w32(ip, 0);
        RSF_CORE.get(core)(
            s,
            n.cast_signed(),
            src,
            b,
            ip,
            fp,
            (pitch >> 16).cast_signed(),
            (pitch << 16).cast_signed(),
        );
        let i = u32::from(s.r16(ip));
        let f = u32::from(s.r16(fp + 2));
        let idx = i.wrapping_sub(i32::from(s.ri16(st + TAPS)).cast_unsigned());
        keep_history(s, st, src, idx);
        s.w32(st + FRAC, f);
    });
    n
}

#[cfg(test)]
mod tests;
