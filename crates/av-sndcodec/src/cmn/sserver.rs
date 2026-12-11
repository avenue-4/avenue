//! Critical-section helpers and the 100 Hz server tick.

use crate::Snd;
use crate::SndPtr;
use crate::cmn::sclcptch::isnd_calcpitch;
use crate::cmn::slib::isnd_calcvol;
use crate::cmn::sstop::snd_stop;
use crate::dispatch::CLIENT_100HZ;
use crate::globals::{SNDGS, sndgs, voice};
use crate::win::sdpitch::sndplatform_setpitch;
use crate::win::sdriver::isnd_serve;
use crate::win::sdvol::sndplatform_setvol;
use crate::win::smutex::{sndi_mutexlock, sndi_mutexunlock};
use framework::cast::*;

/// Locks the library mutex and counts nesting depth in the shared state, so critical sections can nest.
pub fn sndsys_entercritical(s: &mut Snd) {
    sndi_mutexlock(s);
    let d = s.r8(SNDGS + sndgs::CRITDEPTH).wrapping_add(1);
    s.w8(SNDGS + sndgs::CRITDEPTH, d);
}

/// Releases one level of the library mutex taken by [`sndsys_entercritical`].
pub fn sndsys_leavecritical(s: &mut Snd) {
    let d = s.r8(SNDGS + sndgs::CRITDEPTH).wrapping_sub(1);
    s.w8(SNDGS + sndgs::CRITDEPTH, d);
    sndi_mutexunlock(s);
}

/// One 1/100 s tick, called from the mixer. Tracks the nesting count and the clock, services the platform, then calls every 100 Hz client.
/// For each playing (state 1) master voice: steps the pitch modulation table and applies the recomputed pitch; steps the volume modulation table; ramps the volume toward its target (a negative volume stops the voice); and advances the envelope. At the end of a segment the next one starts, with ticks clamped to 0x7fffffff and step `((level << 16) - value) / ticks`. Past the last segment the voice stops.
/// If the volume changed, it is recomputed and, if the voice is still a master, applied.
pub fn sndsysi_100hzserver(s: &mut Snd) {
    let d = s.r8(SNDGS + sndgs::SERVERDEPTH).wrapping_add(1);
    s.w8(SNDGS + sndgs::SERVERDEPTH, d);
    let c = s.r32(SNDGS + sndgs::CLOCK).wrapping_add(1);
    s.w32(SNDGS + sndgs::CLOCK, c);
    isnd_serve();
    if s.ri8(SNDGS + sndgs::NCLIENTS) > 0 {
        let mut i = 0i64;
        loop {
            let f = s.r64(SNDGS + sndgs::CLIENTS + 8 * i.cast_unsigned());
            CLIENT_100HZ.get(f)(s);
            i += 1;
            if i >= i64::from(s.ri8(SNDGS + sndgs::NCLIENTS)) {
                break;
            }
        }
    }
    if s.ri16(SNDGS + sndgs::NVOICES) > 0 {
        let mut v = 0i64;
        loop {
            let p = s.r64(SNDGS + sndgs::VOICES).wrapping_add(v.cast_unsigned() * voice::SIZE);
            if s.r8(p + voice::STATE) == 1 && s.ri32(p + voice::HANDLE) >= 0 {
                server_voice(s, p, v.trunc::<i32>());
            }
            v += 1;
            if v >= i64::from(s.ri16(SNDGS + sndgs::NVOICES)) {
                break;
            }
        }
    }
    let d = s.r8(SNDGS + sndgs::SERVERDEPTH).wrapping_sub(1);
    s.w8(SNDGS + sndgs::SERVERDEPTH, d);
}

/// Per-voice body of [`sndsysi_100hzserver`], run for voice `v` at `p`.
fn server_voice(s: &mut Snd, p: SndPtr, v: i32) {
    if s.r64(p + voice::F80) != 0 {
        let mut x = s.r8(p + voice::F5C).wrapping_add(1);
        if x >= s.r8(p + voice::F5A) {
            x = 0;
        }
        s.w8(p + voice::F5C, x);
        s.w16(p + voice::LINPITCH, 0);
        isnd_calcpitch(s, v);
        sndplatform_setpitch(s, v);
    }
    let mut changed = false;
    if s.r64(p + voice::F78) != 0 {
        let mut x = s.r8(p + voice::F5B).wrapping_add(1);
        if x >= s.r8(p + voice::F59) {
            x = 0;
        }
        s.w8(p + voice::F5B, x);
        changed = true;
    }
    let step = s.ri32(p + voice::RAMPSTEP);
    if step != 0 {
        let mut cur = s.ri32(p + voice::VOL1).wrapping_add(step);
        s.wi32(p + voice::VOL1, cur);
        let target = s.ri32(p + voice::RAMPTARGET);
        let reached = if step < 0 { cur <= target } else { cur >= target };
        if reached {
            s.wi32(p + voice::VOL1, target);
            s.wi32(p + voice::RAMPSTEP, 0);
            cur = target;
        }
        changed = true;
        if cur < 0 {
            let h = s.ri32(p + voice::HANDLE);
            snd_stop(s, h);
            return;
        }
    }
    let es = s.ri32(p + voice::ENVSTEP);
    let ticks = s.r32(p + voice::ENVTICKS).wrapping_sub(1);
    s.w32(p + voice::ENVTICKS, ticks);
    if es != 0 {
        let e = s.ri32(p + voice::VOL2).wrapping_add(es);
        s.wi32(p + voice::VOL2, e);
        changed = true;
    }
    if ticks == 0 {
        let seg = s.ri8(p + voice::ENVSEG).wrapping_add(1);
        s.wi8(p + voice::ENVSEG, seg);
        if seg >= s.ri8(p + voice::ENVNSEG) {
            let h = s.ri32(p + voice::HANDLE);
            snd_stop(s, h);
            return;
        }
        let t = s.r64(p + voice::ENVSEGS).wrapping_add((i64::from(seg) * 8).cast_unsigned());
        let n = s.r32(t).min(0x7fff_ffff);
        s.w32(p + voice::ENVTICKS, n);
        let num = s.ri32(t + 4).wrapping_shl(16).wrapping_sub(s.ri32(p + voice::VOL2));
        // `idivl`: a 0-tick segment faults (#DE) in the original; Rust's `/` panics there too.
        s.wi32(p + voice::ENVSTEP, num / n.cast_signed());
    }
    if changed {
        isnd_calcvol(s, v);
        if s.ri32(p + voice::HANDLE) >= 0 {
            sndplatform_setvol(s, v);
        }
    }
}

#[cfg(test)]
mod tests;
