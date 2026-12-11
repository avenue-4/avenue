//! source/snd/dev/win/sdriver.c: starting a voice on the driver (`SNDDRV_play`: a software
//! voice over the mixer, `sdsarv.c`, or a `DirectSound` voice, `sfdsrv.c`, static or streamed
//! through `sddynrv.c`), stopping it, and the output capabilities and settings.

use crate::Snd;
use crate::cmn::saemsstr::sndi_clipint32;
use crate::cmn::salloc::sndvoicei_free;
use crate::dispatch::{DRV_SET_INT, DRV_SET3DPOS, DRV_STOP};
use crate::globals::{SNDDRV, SNDDS, SNDGS, drvvoice as dv, snddrv, sndgs, voice, voice_ptr};
use crate::mem::{Mem, SndPtr};
use crate::mix::sfilter::sfilter_add;
use crate::mix::smixer::mix_setresamplequality;
use crate::mix::with_local_snd;
use crate::win::sdirectx::{snddrv_lookuptimbre, snddx_caps};
use crate::win::sdsarv::{self as sarv, sfilter_sarvinit, sfilter_sarvplay};
use crate::win::sdvol::sndplatform_setvol;
use crate::win::sfdsrv::{self as dsrv, sfilter_dsrvinit, sfilter_dsrvplay};
use crate::win::sgcpuid::sndi_detectcpu;
use framework::cast::*;

use super::sddynrv::{self as dynrv, sfilter_dynrvinit, sfilter_dynrvstop};

/// Starts voice `a1` on the driver. Every setter slot of the voice's driver state and the
/// "over" query are reset to the voice's base node. Then, depending on the voice's flags:
/// - Bit 4 clear, bit 2 set: a software voice, initialised with the rate, voice, channel count,
///   codec, the `a2`, `a3`, `a8`, `a9` and `a10` arguments, the integer value, the azimuths, and the `sarv` setters.
/// - Bit 4 clear, bit 2 clear: nothing is set up, so the setters are whatever the slots already held.
/// - Bit 4 set: a `DirectSound` voice of at most one channel (otherwise `-7`). A static voice (bit 0)
///   uses the hardware slot of timbre `a11`, returning `-15` without one and `-9` if it is not resolved.
///   A dynamic voice builds its chain from data `a8[0]` and stretch `a10[0]` and streams it into a fresh
///   buffer. The `DirectSound` voice init follows, returning `-9` on failure and tearing down the dynamic
///   chain, then the `dsrv` setters are applied. A dynamic voice's node joins its chain.
///   Then the pitch, volume, and 3D position (elevation 0) are set. The low pass `a6` and high pass `a7`
///   follow, with a known quirk kept: the high pass takes the low pass's argument. The time multiplier and
///   a 100 ms latency are set too, each only when the voice has that setter. Play is then started; a failure
///   returns its result after tearing down the dynamic chain. Last, the fx level is set and, for a static
///   voice, the "over" query runs. Returns 0. `a4` and `a5` are unused.
#[allow(clippy::too_many_arguments)]
pub fn snddrv_play(
    s: &mut Snd,
    voice: i32,
    arg_two: i32,
    arg_three: i32,
    _a4: SndPtr,
    _a5: SndPtr,
    low_pass: i32,
    high_pass: i32,
    voice_data: SndPtr,
    integer_value: i32,
    stretch_table: SndPtr,
    timbre: u64,
) -> i32 {
    let v = voice_ptr(s, i64::from(voice));
    let b = drv_voice(s, voice);
    let node = b + dv::NODE;
    s.w64(b + dv::OVER, 0);
    for off in (dv::SET3DPOSARG..=dv::SETLATENCYARG).step_by(8) {
        s.w64(b + off, node);
    }
    let flags = |s: &Snd| s.r16(v + 0x20);
    let r = with_local_snd(s, 0xa0, |s, l| -> Result<(), i32> {
        if flags(s) & 0x10 == 0 {
            if flags(s) & 4 != 0 {
                s.wi16(l + 2, voice.trunc::<i16>());
                let (c, k) = (s.r8(v + 0x1e), s.r8(v + 0x1f));
                s.w8(l + 5, c);
                s.w8(l + 4, k);
                let rate = s.r16(v + 0x1c);
                s.w16(l, rate);
                s.wi32(l + 0xc, arg_two);
                s.wi32(l + 0x10, arg_three);
                let fr = s.ri32(v + 0x10);
                s.wi32(l + 0x14, fr);
                s.w64(b + dv::SET3DPOS, sarv::ADDR_SARVSET3DPOS);
                s.w64(b + dv::LOWPASS, sarv::ADDR_SARVSETLOWPASS);
                s.w64(b + dv::HIGHPASS, sarv::ADDR_SARVSETHIGHPASS);
                s.w64(b + dv::SETPITCH, sarv::ADDR_SARVSETPITCH);
                s.w64(b + dv::SETTIMEMULT, sarv::ADDR_SARVSETTIMEMULT);
                s.w64(b + dv::GETFRAME, sarv::ADDR_SARVGETFRAME);
                s.w64(b + dv::DYNGETFRAME, 0);
                s.w64(b + dv::SETLATENCY, 0);
                s.w64(b + dv::STOP, sarv::ADDR_SARVSTOP);
                s.w64(b + dv::SETFX, sarv::ADDR_SARVSETFX);
                s.wi32(l + 0x48, integer_value);
                let mut i = 0u64;
                while i < u64::from(s.r8(v + 0x1f)) {
                    let d = s.r64(voice_data + 8 * i);
                    s.w64(l + 0x18 + 8 * i, d);
                    let h = s.r64(stretch_table + 8 * i);
                    s.w64(l + 0x50 + 8 * i, h);
                    let az = s.r16(v + 0x48 + 2 * i);
                    s.w16(l + 0x80 + 2 * i, az);
                    i += 1;
                }
                sfilter_sarvinit(s, node, l);
            }
            return Ok(());
        }
        if s.r8(v + 0x1f) > 1 {
            return Err(-7);
        }
        if flags(s) & 1 == 0 {
            s.wi16(l + 2, voice.trunc::<i16>());
            let d = s.r64(voice_data);
            s.w64(l + 0x18, d);
            let h = s.r64(stretch_table);
            s.w64(l + 0x20, h);
            let c = s.r8(v + 0x1e);
            s.w8(l + 4, c);
            let rate = s.r16(v + 0x1c);
            s.w16(l, rate);
            s.wi32(l + 8, arg_two);
            s.wi32(l + 0xc, arg_three);
            let k = s.r8(v + 0x1f);
            s.w8(l + 5, k);
            let fr = s.ri32(v + 0x10);
            s.wi32(l + 0x10, fr);
            sfilter_dynrvinit(s, b + dv::DYNRV, l);
            for off in [dv::SETTIMEMULTARG, dv::LOWPASSARG, dv::HIGHPASSARG, dv::GETFRAMEARG] {
                s.w64(b + off, b + dv::DYNRV);
            }
            s.w64(b + dv::LOWPASS, dynrv::ADDR_DYNRVSETLOWPASS);
            s.w64(b + dv::HIGHPASS, dynrv::ADDR_DYNRVSETHIGHPASS);
            s.w64(b + dv::SETTIMEMULT, dynrv::ADDR_DYNRVSETTIMEMULT);
            s.w64(b + dv::GETFRAME, dynrv::ADDR_DYNRVGETFRAME);
            s.w64(l + 8, 0);
        } else {
            if timbre == 0 {
                return Err(-15);
            }
            let e = snddrv_lookuptimbre(s, timbre);
            if e == 0 {
                return Err(-9);
            }
            let k = i64::from(s.ri32(e + 8)).cast_unsigned();
            let buf = s.r64(SNDDS.wrapping_add(0x78).wrapping_add(k.wrapping_mul(0x20)));
            s.w64(l + 8, buf);
            for off in [dv::SETTIMEMULT, dv::HIGHPASS, dv::LOWPASS] {
                s.w64(b + off, 0);
            }
            s.w64(b + dv::GETFRAME, dsrv::ADDR_DSRVGETFRAME);
        }
        let ds = s.r64(SNDDS);
        s.w64(l, ds);
        let rate = s.r16(v + 0x1c);
        s.w16(l + 0x10, rate);
        s.w8(l + 0x12, u8::from(arg_three > 0));
        let eax = s.r8(SNDDS + 0x31);
        s.w8(l + 0x13, eax);
        if sfilter_dsrvinit(s, node, l) == 0 {
            if flags(s) & 2 != 0 {
                sfilter_dynrvstop(s, b + dv::DYNRV);
            }
            return Err(-9);
        }
        s.w64(b + dv::SETPITCH, dsrv::ADDR_DSRVSETPITCH);
        s.w64(b + dv::SET3DPOS, dsrv::ADDR_DSRVSET3DPOS);
        s.w64(b + dv::SETLATENCY, dsrv::ADDR_DSRVSETLATENCY);
        s.w64(b + dv::DYNGETFRAME, dsrv::ADDR_DSRVBUFFERABLE);
        s.w64(b + dv::STOP, dsrv::ADDR_DSRVSTOP);
        s.w64(b + dv::SETFX, dsrv::ADDR_DSRVSETFX);
        if flags(s) & 2 != 0 {
            s.w16(b + 0x60, 0);
            sfilter_add(s, b + dv::CHAIN, node);
        }
        Ok(())
    });
    if let Err(e) = r {
        return e;
    }
    let (f, arg, p) = (s.r64(b + dv::SETPITCH), s.r64(b + dv::SETPITCHARG), i32::from(s.r16(v + 0x92)));
    DRV_SET_INT.get(f)(s, arg, p);
    sndplatform_setvol(s, voice);
    let (f, arg, az) = (s.r64(b + dv::SET3DPOS), s.r64(b + dv::SET3DPOSARG), i32::from(s.r16(v + 0x18)));
    DRV_SET3DPOS.get(f)(s, arg, az, 0);
    let f = s.r64(b + dv::LOWPASS);
    if f != 0 {
        let arg = s.r64(b + dv::LOWPASSARG);
        DRV_SET_INT.get(f)(s, arg, low_pass);
    }
    let f = s.r64(b + dv::HIGHPASS);
    if f != 0 {
        let arg = s.r64(b + dv::LOWPASSARG);
        DRV_SET_INT.get(f)(s, arg, high_pass);
    }
    let f = s.r64(b + dv::SETTIMEMULT);
    if f != 0 {
        let arg = s.r64(b + dv::SETTIMEMULTARG);
        let t = i32::from(s.r16(voice_ptr(s, i64::from(voice)) + 0x5e));
        DRV_SET_INT.get(f)(s, arg, t);
    }
    let f = s.r64(b + dv::SETLATENCY);
    if f != 0 {
        let arg = s.r64(b + dv::SETLATENCYARG);
        DRV_SET_INT.get(f)(s, arg, 100);
    }
    let r = if flags(s) & 0x10 == 0 { sfilter_sarvplay(s, node) } else { sfilter_dsrvplay(s, node) };
    if r < 0 {
        if flags(s) & 2 != 0 {
            sfilter_dynrvstop(s, b + dv::DYNRV);
        }
        return r;
    }
    let (f, arg, lv) = (s.r64(b + dv::SETFX), s.r64(b + dv::SETFXARG), i32::from(s.ri16(v + 0x56)));
    DRV_SET_INT.get(f)(s, arg, lv);
    if flags(s) & 1 != 0 {
        s.w64(b + dv::OVER, dsrv::ADDR_DSRVOVER);
    }
    0
}

/// Gives the voice index range for a kind of voice. Software voices (bit 2) run from 0 up to the software voice count. Otherwise `DirectSound` voices (bit 4) run from the software count up to the total voice count. With neither flag, the outputs are left untouched.
pub fn sndplatform_getvoicerange(s: &mut Snd, kind: i32, lo: SndPtr, hi: SndPtr) {
    let n = u32::from(s.r8(SNDGS + sndgs::NMIXVOICES));
    if kind & 4 != 0 {
        s.w32(lo, 0);
        s.w32(hi, n);
    } else if kind & 0x10 != 0 {
        s.w32(lo, n);
        let t = i32::from(s.ri16(SNDGS + sndgs::NVOICES));
        s.wi32(hi, t);
    }
}

/// Fills in the device caps, returning any caps error, and sets the driver's defaults: rates 11025..48000, at most 128 software voices, 1..2 speakers (4 with more than 4 hardware voices), 24 software voices and no `DirectSound` voices, 22050 Hz, render mode 0x24 (plus hardware modes 0x91 and 0x92 when there are hardware voices), the speaker azimuth tables, quality 25, a 10 ms timer, and the CPU flags. Returns 0.
pub fn sndplatform_outputcaps(s: &mut Snd) -> i32 {
    let r = with_local_snd(s, 8, |s, l| {
        let r = snddx_caps(s, l, l + 4);
        (r, s.r8(l), s.r8(l + 4))
    });
    let (r, hw, eax) = r;
    if r < 0 {
        return r;
    }
    let g = SNDGS;
    s.w8(g + 0xa, hw);
    s.w8(g + 0xc, eax);
    s.w8(g + 6, 0x80);
    s.w32(g, 0xbb802b11);
    s.w8(g + 4, 1);
    s.w8(g + 5, if hw > 4 { 4 } else { 2 });
    s.w8(g + 0x40, 0);
    s.w8(g + 0x3e, eax);
    s.w8(g + 0x3d, 1);
    s.w8(g + 0x34, 0xa);
    s.w8(g + 0x13, 1);
    s.w16(g + 0x14, 0x24);
    if hw != 0 {
        s.w8(g + 0x13, 3);
        s.w32(g + 0x16, 0x920091);
    }
    s.w8(g + 0x4d, 1);
    s.w16(g + 0x50, 0x24);
    s.w8(g + 0x2e, 0x18);
    s.w8(g + 0x31, 0);
    s.w16(g + 0x47, 0x210);
    s.w16(g + 0x2a, 0x5622);
    s.w8(g + 0x41, 0x19);
    s.w16(g + 0x90, 0);
    s.w32(g + 0x98, 0xc0004000);
    s.w32(g + 0xa0, 0x80002aaa);
    s.w16(g + 0xa4, 0xd555);
    s.w64(g + 0xa8, 0xe000a00060002000);
    s.w16(g + 0xb0, 0);
    s.w32(g + 0xb8, 0xe0002000);
    s.w32(g + 0xc0, 0x80002aaa);
    s.w16(g + 0xc4, 0xd555);
    s.w32(g + 0xc8, 0x6aaa1555);
    s.w32(g + 0xcc, 0xeaaa9555);
    let c = sndi_detectcpu().trunc::<u8>();
    s.w8(g + sndgs::F1B7, c);
    0
}

/// Applies the requested output settings.
/// Once initialised, only the resample quality changes: the settings block is restored from its saved copy while keeping the current quality.
/// Otherwise the speakers, rate, voice counts and packet players are clamped to the caps. More than 2 speakers need the per-speaker layout, and EAX and the per-speaker layout need hardware for them. The total voice count is software plus `DirectSound`, capped at 256, with any excess taken from `DirectSound`.
/// Render modes are filtered. Without `DirectSound` voices, the `DirectSound` modes are dropped, and a zero mode is dropped too. Each drop restarts the scan from the first mode. The driver's state bytes 3 to 5 record which kinds of `DirectSound` voice the kept modes use. Without any, there are no `DirectSound` voices.
/// The timer period is clipped to 1..200 ms. The SSE flag is kept only when requested and available. Returns 0.
pub fn sndplatform_outputset(s: &mut Snd) -> i32 {
    let g = SNDGS;
    let q = s.r8(g + 0x41);
    mix_setresamplequality(s, q);
    if s.r8(g + sndgs::INITED) != 0 {
        let q = s.r8(g + 0x41);
        s.memcpy(g + 0x20, g + 0x100, 0xb0);
        s.w8(g + 0x41, q);
        return 0;
    }
    s.w16(SNDDRV + snddrv::HW3D, 0);
    s.w8(SNDDRV + snddrv::STATIC, 0);
    let mut sp = s.r8(g + 0x48);
    if sp < s.r8(g + 4) {
        sp = s.r8(g + 4);
        s.w8(g + 0x48, sp);
    }
    if sp > s.r8(g + 5) {
        sp = s.r8(g + 5);
        s.w8(g + 0x48, sp);
    }
    let per = s.r8(g + 0x40);
    if per == 0 && sp >= 3 {
        s.w8(g + 0x48, 2);
    }
    let mut rate = s.r16(g + 0x2a);
    if rate < s.r16(g) {
        rate = s.r16(g);
        s.w16(g + 0x2a, rate);
    }
    if rate > s.r16(g + 2) {
        let r = s.r16(g + 2);
        s.w16(g + 0x2a, r);
    }
    let mut nmix = s.r8(g + 0x2e);
    if nmix > s.r8(g + 6) {
        nmix = s.r8(g + 6);
        s.w8(g + 0x2e, nmix);
    }
    let hw = s.r8(g + 0xa);
    let mut nds = s.r8(g + 0x31);
    if nds > hw {
        nds = hw;
        s.w8(g + 0x31, nds);
    }
    if s.r8(g + 0x47) >= 0x21 {
        s.w8(g + 0x47, 0x20);
    }
    if s.r8(g + 0x3e) != 0 && s.r8(g + 0xc) == 0 {
        s.w8(g + 0x3e, 0);
    }
    if per != 0 && hw <= 4 {
        s.w8(g + 0x40, 0);
    }
    let tot = u32::from(nmix) + u32::from(nds);
    s.w16(g + sndgs::NVOICES, tot.trunc::<u16>());
    if tot >= 0x101 {
        nds = nds.wrapping_sub(tot.trunc::<u8>());
        s.w8(g + 0x31, nds);
        s.w16(g + sndgs::NVOICES, 0x100);
    }
    let mut cl = s.r8(g + sndgs::NRENDERMODES);
    let mut found = false;
    if cl != 0 {
        let mut last = u64::from(cl.wrapping_sub(1));
        let modes = g + sndgs::RENDERMODES;
        'outer: loop {
            let mut i = 0u64;
            loop {
                let m = s.r16(modes + 2 * i);
                let drop = if nds == 0 && m & 0x10 != 0 {
                    s.w16(modes + 2 * i, 0);
                    true
                } else {
                    if m & 0x10 != 0 {
                        s.w8(SNDDRV + snddrv::HW3D, 1);
                        found = true;
                        if m & 1 != 0 {
                            s.w8(SNDDRV + snddrv::STATIC, 1);
                        } else if m & 2 != 0 {
                            s.w8(SNDDRV + snddrv::DYNAMIC, 1);
                        }
                    }
                    m == 0
                };
                if drop {
                    cl = cl.wrapping_sub(1);
                    s.w8(g + sndgs::NRENDERMODES, cl);
                    if (i.cast_signed()) < i64::from(cl) {
                        for k in i..last {
                            let n = s.r16(modes + 2 * k + 2);
                            s.w16(modes + 2 * k, n);
                        }
                    }
                    last = u64::from((last.trunc::<u8>()).wrapping_sub(1));
                    if cl != 0 {
                        continue 'outer;
                    }
                    break 'outer;
                }
                i += 1;
                if i >= u64::from(cl) {
                    break 'outer;
                }
            }
        }
    }
    if !found {
        s.w8(g + 0x31, 0);
    }
    let t = sndi_clipint32(i64::from(s.r8(g + 0x34)), 1, 200).trunc::<u8>();
    s.w8(g + 0x34, t);
    if s.r8(g + 0x3d) != 0 && sndi_detectcpu() & 2 != 0 {
        let f = s.r8(g + sndgs::F1B7) | 2;
        s.w8(g + sndgs::F1B7, f);
        return 0;
    }
    let f = s.r8(g + sndgs::F1B7) & 0xfd;
    s.w8(g + sndgs::F1B7, f);
    s.w8(g + 0x3d, 0);
    0
}

/// Sets a software voice's volume again through the volume setter. Does nothing for a `DirectSound` voice.
pub fn sndplatform_setdrylevel(s: &mut Snd, voice: i32) {
    if s.r16(voice_ptr(s, i64::from(voice)) + 0x20) & 4 == 0 {
        return;
    }
    sndplatform_setvol(s, voice);
}

/// Empty on this driver, because the timer thread does the serving.
pub fn isnd_serve() {}

/// The driver state of voice `v`, found at `v * 0x1c0` past the start of the voices.
pub fn drv_voice(m: &Mem, v: i32) -> SndPtr {
    m.r64(SNDDRV + snddrv::VOICES).wrapping_add((i64::from(v).cast_unsigned()).wrapping_mul(dv::SIZE))
}

/// Stops the voice by calling its stop function on its node. Then, by the voice's flags: a static voice (bit 0) has its "over" query cleared; otherwise a dynamic voice (bit 1) has its chain torn down. Bit 4 frees the voice. Returns 0.
pub fn sndplatform_stop(s: &mut Snd, v: i32) -> i32 {
    let voices = s.r64(SNDGS + sndgs::VOICES);
    let base = s.r64(SNDDRV + snddrv::VOICES).wrapping_add((i64::from(v).cast_unsigned()).wrapping_mul(dv::SIZE));
    let f = s.r64(base + dv::STOP);
    DRV_STOP.get(f)(s, base + dv::NODE);
    let fl = voices.wrapping_add((i64::from(v).cast_unsigned()).wrapping_mul(voice::SIZE)) + 0x20;
    let mut flags = s.r16(fl);
    if flags & 1 != 0 {
        s.w64(base + dv::OVER, 0);
    } else if flags & 2 != 0 {
        sfilter_dynrvstop(s, base + dv::DYNRV);
        flags = s.r16(fl);
    }
    if flags & 0x10 != 0 {
        sndvoicei_free(s, v);
    }
    0
}

#[cfg(test)]
mod tests;
