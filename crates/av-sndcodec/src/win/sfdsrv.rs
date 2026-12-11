//! The `DirectSound` voice. A voice is one secondary buffer: a duplicate of a hardware sample slot's
//! buffer (static voice) or a 32 KB 22050 Hz mono 16-bit
//! ring the voice's filter chain streams into (dynamic voice, [`sfilter_dsrv`] is its node's run
//! function), with its 3D buffer and, with EAX, its property set.
//!
//! The node is the voice's block of the driver state. It holds: the run function, the upstream
//! node, a u8 port, an f32 pitch scale (rate/4096),
//! an i32 streamed flag, an i32 looped flag, a u32 frequency, the latency in ms, the latency in
//! frames, the write position in frames (ring of 0x4000),
//! an i32 count of frames left after the source ended (-1 while it plays), the `DirectSound` buffer
//! pointer, the 3D buffer pointer, and the property set pointer.
//!
//! C stack locals whose address the callees take are zeroed blocks in [`crate::Mem`] for the call
//! ([`with_local_snd`]).

use crate::Snd;
use crate::cmn::saetoxyz::isnd_aetoxyz;
use crate::dispatch::FILTER;
use crate::globals::SFDSS;
use crate::mac::IID_IDIRECTSOUND3DBUFFER;
use crate::mac::vcall;
use crate::mem::{IMAGE_BASE, SndPtr};
use crate::mix::with_local_snd;
use crate::sse::{cvttss2si, mulss};
use crate::win::sdirectx::{DSPROPSETID_EAXBUFFER_REVERBPROPERTIES, IID_IKSPROPERTYSET};
use framework::cast::*;

pub const ADDR_DSRVGETCAPS: u64 = IMAGE_BASE + 0x8e_bc16;
pub const ADDR_DSRVSETLATENCY: u64 = IMAGE_BASE + 0x8e_bc56;
pub const ADDR_DSRVSET3DPOS: u64 = IMAGE_BASE + 0x8e_bc76;
pub const ADDR_DSRVSETFX: u64 = IMAGE_BASE + 0x8e_bcd8;
pub const ADDR_DSRVSETPITCH: u64 = IMAGE_BASE + 0x8e_bd22;
pub const ADDR_DSRVGETFRAME: u64 = IMAGE_BASE + 0x8e_bd82;
pub const ADDR_DSRVOVER: u64 = IMAGE_BASE + 0x8e_bda6;
pub const ADDR_DSRVBUFFERABLE: u64 = IMAGE_BASE + 0x8e_bdcb;
pub const ADDR_DSRV: u64 = IMAGE_BASE + 0x8e_be1f;
pub const ADDR_DSRVINIT: u64 = IMAGE_BASE + 0x8e_bf6a;
pub const ADDR_DSRVSTOP: u64 = IMAGE_BASE + 0x8e_c0e8;
pub const ADDR_DSRVPLAY: u64 = IMAGE_BASE + 0x8e_c13d;

/// Offsets in the `DirectSound` voice node.
pub mod node {
    pub const RUN: u64 = 0x00;
    pub const UPSTREAM: u64 = 0x10;
    pub const PORT: u64 = 0x32;
    pub const PITCHSCALE: u64 = 0x38;
    pub const STREAMED: u64 = 0x3c;
    pub const LOOPED: u64 = 0x40;
    pub const FREQ: u64 = 0x44;
    pub const LATENCYMS: u64 = 0x48;
    pub const LATENCY: u64 = 0x4c;
    pub const WRITEPOS: u64 = 0x50;
    pub const ENDLEFT: u64 = 0x54;
    pub const BUF: u64 = 0x58;
    pub const BUF3D: u64 = 0x60;
    pub const KSPROP: u64 = 0x68;
}

/// The streamed ring, in frames (`0x8000` bytes of 16-bit mono).
const RING: u32 = 0x4000;

/// Reads the device's capabilities and records its minimum and maximum secondary sample rates (as u16) in the slot, with the first field set to 1.
pub fn sfilteri_dsrvgetcaps(s: &mut Snd, ds: SndPtr) {
    with_local_snd(s, 0x60, |s, caps| {
        s.w32(caps, 0x60);
        vcall::get_caps(s, ds, caps);
        let lo = s.r16(caps + 8);
        s.w16(SFDSS + 2, lo);
        let hi = s.r32(caps + 0xc);
        s.w32(SFDSS + 4, hi);
        s.w16(SFDSS, 1);
    });
}

/// Sets the latency in milliseconds and in frames at the voice's frequency (`ms * freq / 1000`, rounded to a multiple of 16, capped at 0x7ffff0).
pub fn sfilter_dsrvsetlatency(s: &mut Snd, n: SndPtr, ms: i32) {
    s.wi32(n + node::LATENCYMS, ms);
    let f = (ms.cast_unsigned()).wrapping_mul(s.r32(n + node::FREQ)) / 1000;
    s.w32(n + node::LATENCY, f & 0x7ffff0);
}

/// Converts the azimuth and elevation to a vector, scales each component by 1/65536, and applies the result to the 3D buffer immediately.
pub fn sfilter_dsrvset3dpos(s: &mut Snd, n: SndPtr, az: i32, el: i32) {
    with_local_snd(s, 0x10, |s, v| {
        isnd_aetoxyz(s, az, el, v);
        let k = f32::from_bits(0x37800000); // 1/65536
        let x = mulss(s.rf32(v), k);
        s.wf32(v, x);
        let y = mulss(s.rf32(v + 4), k);
        s.wf32(v + 4, y);
        let z = mulss(k, s.rf32(v + 8));
        s.wf32(v + 8, z);
        let b = s.r64(n + node::BUF3D);
        vcall::set_position_3d(s, b, x, y, z, 0);
    });
}

/// With a property set, sets the EAX buffer reverb mix to `level / 32767` as a float, via `Set(EAXBUFFER reverb, 1, 0, 0, &f, 4)`.
pub fn sfilter_dsrvsetfx(s: &mut Snd, n: SndPtr, level: i32) {
    let ks = s.r64(n + node::KSPROP);
    if ks == 0 {
        return;
    }
    let f = mulss(level.to_f32_lossy(), f32::from_bits(0x38000100)); // 1/32767
    with_local_snd(s, 8, |s, l| {
        s.wf32(l, f);
        vcall::ks_set(s, ks, DSPROPSETID_EAXBUFFER_REVERBPROPERTIES, 1, 0, 0, l, 4);
    });
}

/// Sets the frequency to `pitch * scale` (truncated), clamped to the device's secondary sample-rate range. On success, the frequency and the latency in frames (`freq * ms / 1000`, not rounded to 16) are kept.
pub fn sfilter_dsrvsetpitch(s: &mut Snd, n: SndPtr, pitch: i32) {
    let v = cvttss2si(mulss(pitch.to_f32_lossy(), s.rf32(n + node::PITCHSCALE)));
    let lo = i32::from(s.ri16(SFDSS + 2));
    let f = if v >= lo { v.min(s.ri32(SFDSS + 4)) } else { lo };
    let b = s.r64(n + node::BUF);
    if vcall::set_frequency(s, b, f.cast_unsigned()) != 0 {
        return;
    }
    s.wi32(n + node::FREQ, f);
    let l = (f.cast_unsigned()).wrapping_mul(s.r32(n + node::LATENCYMS)) / 1000;
    s.w32(n + node::LATENCY, l);
}

/// Returns the play cursor in frames.
pub fn sfilter_dsrvgetframe(s: &mut Snd, n: SndPtr) -> i32 {
    with_local_snd(s, 4, |s, l| {
        let b = s.r64(n + node::BUF);
        vcall::get_current_position(s, b, l, 0);
        (s.r32(l) >> 1).cast_signed()
    })
}

/// Returns 1 once the buffer has stopped playing (the playing status flag is clear).
pub fn sfilter_dsrvover(s: &mut Snd, n: SndPtr) -> i32 {
    with_local_snd(s, 4, |s, l| {
        let b = s.r64(n + node::BUF);
        vcall::get_status(s, b, l);
        (!s.r32(l) & 1).cast_signed()
    })
}

/// Returns the number of frames that can be written: the write cursor (in frames, a multiple of 16) plus the latency, minus the write position. The result is wrapped once into the ring using an unsigned comparison, so a negative distance wraps too, and is never below 0.
pub fn sfilter_dsrvbufferable(s: &mut Snd, n: SndPtr) -> i32 {
    with_local_snd(s, 4, |s, l| {
        let b = s.r64(n + node::BUF);
        vcall::get_current_position(s, b, 0, l);
        let d = ((s.r32(l) >> 1) & 0xffffff0)
            .wrapping_add(s.r32(n + node::LATENCY))
            .wrapping_sub(s.r32(n + node::WRITEPOS));
        let r = (if d <= 0x3fff { d } else { d.wrapping_sub(RING) }).cast_signed();
        r.max(0)
    })
}

/// The streamed voice's run function. Locks `n` frames from the write position, in two parts when they wrap at the ring's end. Each part with an upstream node is filled from it (`b` holds the upstream's output): a result above 1 (unsigned, so negatives too) copies `b`, otherwise the part is silenced. A negative result starts the end countdown (the latency). Once the countdown runs out, the voice returns -1. Returns `n` (1 for 0 frames).
pub fn sfilter_dsrv(s: &mut Snd, nd: SndPtr, n: u32, a: SndPtr, b: SndPtr, _port: i32) -> u32 {
    if n == 0 {
        return 1;
    }
    let left = s.ri32(nd + node::ENDLEFT);
    if left >= 0 {
        let l = left.wrapping_sub(n.cast_signed());
        s.wi32(nd + node::ENDLEFT, l);
        if l == 0 {
            return 0xffff_ffff;
        }
    }
    with_local_snd(s, 0x18, |s, l| {
        let (pp, pn) = (l, l + 0x10);
        let buf = s.r64(nd + node::BUF);
        let off = s.r32(nd + node::WRITEPOS).wrapping_mul(2);
        vcall::lock(s, buf, off, n.wrapping_mul(2), pp, pn, pp + 8, pn + 4, 0);
        for i in 0..2u64 {
            let p = s.r64(pp + 8 * i);
            let up = s.r64(nd + node::UPSTREAM);
            if p == 0 || up == 0 {
                continue;
            }
            let len = s.r32(pn + 4 * i);
            let f = s.r64(up);
            let port = i32::from(s.r8(nd + node::PORT));
            let r = FILTER.get(f)(s, up, len >> 1, a, b, port);
            let (p, len) = (s.r64(pp + 8 * i), s.r32(pn + 4 * i) as usize);
            if r > 1 {
                s.memcpy(p, b, len);
                if (r.cast_signed()) < 0 && s.ri32(nd + node::ENDLEFT) < 0 {
                    let lat = s.r32(nd + node::LATENCY);
                    s.w32(nd + node::ENDLEFT, lat);
                }
            } else {
                s.memset(p, 0, len);
            }
        }
        let buf = s.r64(nd + node::BUF);
        let (p0, p1, n0, n1) = (s.r64(pp), s.r64(pp + 8), s.r32(pn), s.r32(pn + 4));
        vcall::unlock(s, buf, p0, n0, p1, n1);
    });
    let w = s.r32(nd + node::WRITEPOS);
    let t = w.wrapping_add(n);
    s.w32(nd + node::WRITEPOS, if t <= 0x3fff { t } else { w.wrapping_add(n).wrapping_sub(RING) });
    n
}

/// Creates the voice's buffers from the params: the `IDirectSound` pointer, the slot buffer to duplicate (or 0), a u16 rate, an i8 looped flag, and a u8 EAX flag.
/// Without a slot buffer the node streams: [`sfilter_dsrv`] is its run function, the countdown is off, and a 0x8000-byte buffer (flags 0x80b4, 22050 Hz mono 16-bit) is created.
/// Then creates its 3D buffer and, when EAX is enabled, its property set. The pitch scale is `rate/4096`. Returns 1, or 0 after releasing everything via [`sfilter_dsrvstop`].
pub fn sfilter_dsrvinit(s: &mut Snd, n: SndPtr, p: SndPtr) -> i32 {
    for off in [node::KSPROP, node::BUF3D, node::BUF] {
        s.w64(n + off, 0);
    }
    if s.r16(SFDSS) == 0 {
        let ds = s.r64(p);
        sfilteri_dsrvgetcaps(s, ds);
    }
    let bufp = n + node::BUF;
    let src = s.r64(p + 8);
    let r = if src != 0 {
        s.wi32(n + node::STREAMED, 0);
        let lp = i32::from(s.ri8(p + 0x12));
        s.wi32(n + node::LOOPED, lp);
        let ds = s.r64(p);
        vcall::duplicate_sound_buffer(s, ds, src, bufp)
    } else {
        s.wi32(n + node::STREAMED, 1);
        s.w64(n + node::RUN, ADDR_DSRV);
        s.wi32(n + node::ENDLEFT, -1);
        with_local_snd(s, 0x48, |s, l| {
            // The buffer description at l and its wave format at l + 0x30.
            let (desc, wfx) = (l, l + 0x30);
            s.w64(desc, 0x80b400000030);
            s.w32(desc + 8, 0x8000);
            s.w64(desc + 0x10, wfx);
            s.w64(wfx, 0x562200010001);
            s.w64(wfx + 8, 0x10_0002_0000_ac44);
            s.w16(wfx + 0x10, 0);
            let ds = s.r64(p);
            vcall::create_sound_buffer(s, ds, desc, bufp, 0)
        })
    };
    if r != 0 {
        s.w64(bufp, 0);
        sfilter_dsrvstop(s, n);
        return 0;
    }
    let b = s.r64(bufp);
    if vcall::query_interface(s, b, IID_IDIRECTSOUND3DBUFFER, n + node::BUF3D) != 0 {
        s.w64(n + node::BUF3D, 0);
        sfilter_dsrvstop(s, n);
        return 0;
    }
    if s.r8(p + 0x13) != 0 {
        let b = s.r64(bufp);
        if vcall::query_interface(s, b, IID_IKSPROPERTYSET, n + node::KSPROP) != 0 {
            s.w64(n + node::KSPROP, 0);
            sfilter_dsrvstop(s, n);
            return 0;
        }
    }
    let k = mulss(f32::from(s.r16(p + 0x10)), f32::from_bits(0x39800000)); // 1/4096
    s.wf32(n + node::PITCHSCALE, k);
    1
}

/// Stops the buffer, then releases the property set, the 3D buffer and the buffer. The pointers are left as they were.
pub fn sfilter_dsrvstop(s: &mut Snd, n: SndPtr) {
    let b = s.r64(n + node::BUF);
    if b != 0 {
        vcall::stop(s, b);
    }
    let ks = s.r64(n + node::KSPROP);
    if ks != 0 {
        vcall::release(s, ks);
    }
    let b3 = s.r64(n + node::BUF3D);
    if b3 != 0 {
        vcall::release(s, b3);
    }
    let b = s.r64(n + node::BUF);
    if b != 0 {
        vcall::release(s, b);
    }
}

/// Silences the latency (`latency*2` bytes from 0) and moves the write position there. Then plays with looping for a streamed or looped voice. The flags are `looped | (streamed ? 1 : 2)`; a static voice passes 2, which the wrapper ignores. Returns 0, or -1 with the voice stopped.
pub fn sfilter_dsrvplay(s: &mut Snd, n: SndPtr) -> i32 {
    let fl = if s.ri32(n + node::STREAMED) != 0 {
        with_local_snd(s, 0x10, |s, l| {
            let (pp, pn) = (l, l + 0xc);
            let b = s.r64(n + node::BUF);
            let bytes = s.r32(n + node::LATENCY).wrapping_mul(2);
            vcall::lock(s, b, 0, bytes, pp, pn, 0, 0, 0);
            let (p, len) = (s.r64(pp), s.r32(pn));
            s.memset(p, 0, len as usize);
            let lat = s.r32(n + node::LATENCY);
            s.w32(n + node::WRITEPOS, lat);
            let b = s.r64(n + node::BUF);
            vcall::unlock(s, b, p, len, 0, 0);
        });
        1
    } else {
        2
    };
    let f = u32::from(s.ri32(n + node::LOOPED) != 0) | fl;
    let b = s.r64(n + node::BUF);
    if vcall::play(s, b, 0, 0, f) == 0 {
        return 0;
    }
    sfilter_dsrvstop(s, n);
    -1
}

#[cfg(test)]
#[path = "sfdsrv_tests.rs"]
mod tests;
