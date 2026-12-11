//! The software (mixer) voice of the `DirectSound` driver: one mixer voice per channel of the
//! patch.
//! The node is the voice's block of driver state:
//! a u8 channel count, i16[6] voice indexes into both the global sound state and the mixer,
//! u16[6] the channels' azimuths, and an f32 pitch scale (`rate * 16 / output rate`).
//!
//! The play routine stores the pitch, time multiplier and filter setters through an indirect table,
//! so the call graph of `.tasks/av-sndcodec/README.md` missed them and the mixer setter callees listed
//! there as unreachable; S07 ports them (every software voice reaches them on play).

use crate::Snd;
use crate::cmn::salloc::sndvoicei_free;
use crate::cmn::satospkr::sndi_aztospkrvol;
use crate::globals::{SNDDRV, SNDGS, drvvoice as dv, snddrv, sndgs, voice_ptr};
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::mix::smixer::{PlayInit, mix_play, mix_playinit, mix_stop, sndmix_setwetgain};
use crate::mix::smixfram::mix_getframe;
use crate::mix::smixhip::mix_sethighpass;
use crate::mix::smixlowp::mix_setlowpass;
use crate::mix::smixptch::mix_setpitch;
use crate::mix::smixtmul::mix_settimemult;
use crate::sse::{cvttss2si, divss, mulss};
use crate::win::sdvol::sndplatform_setvol;
use framework::cast::*;

pub const ADDR_SARVSET3DPOS: u64 = IMAGE_BASE + 0x8e_b845;
pub const ADDR_SARVSETFX: u64 = IMAGE_BASE + 0x8e_b8aa;
pub const ADDR_SARVSETPITCH: u64 = IMAGE_BASE + 0x8e_b927;
pub const ADDR_SARVSETTIMEMULT: u64 = IMAGE_BASE + 0x8e_b970;
pub const ADDR_SARVSETLOWPASS: u64 = IMAGE_BASE + 0x8e_b9ad;
pub const ADDR_SARVGETFRAME: u64 = IMAGE_BASE + 0x8e_ba49;
pub const ADDR_SARVSETHIGHPASS: u64 = IMAGE_BASE + 0x8e_ba0c;
pub const ADDR_SARVINIT: u64 = IMAGE_BASE + 0x8e_ba57;
pub const ADDR_SARVPLAY: u64 = IMAGE_BASE + 0x8e_bb64;
pub const ADDR_SARVSTOP: u64 = IMAGE_BASE + 0x8e_bb94;

fn chan(m: &Mem, n: SndPtr, i: u64) -> i32 {
    i32::from(m.ri16(n + 4 + 2 * i))
}

/// Sets each channel's speaker gains from the voice's azimuth (when there is one channel) or from that channel's own azimuth, then sets the volume of the first channel's voice. Elevation is not used.
pub fn sfilter_sarvset3dpos(s: &mut Snd, n: SndPtr, az: i32, _el: i32) {
    let mut i = 0u64;
    while i < u64::from(s.r8(n)) {
        let v = i64::from(chan(s, n, i));
        let st = s.r64(SNDDRV + snddrv::VOICES).wrapping_add((v.cast_unsigned()).wrapping_mul(dv::SIZE));
        let a = if s.r8(n) == 1 { az } else { i32::from(s.r16(n + 0x10 + 2 * i)) };
        sndi_aztospkrvol(s, a, st);
        i += 1;
    }
    let v = chan(s, n, 0);
    sndplatform_setvol(s, v);
}

/// Sets the wet gain of every mixer voice of the first channel's voice to the voice's fx level times its volume, scaled by a fixed factor. The `_level` argument is not used; the voice's own fx level is read instead.
pub fn sfilter_sarvsetfx(s: &mut Snd, n: SndPtr, _level: i32) {
    let v = voice_ptr(s, i64::from(chan(s, n, 0)));
    if s.r8(v + 0x1f) == 0 {
        return;
    }
    let g = mulss(mulss(f32::from(s.ri16(v + 0x56)), f32::from(s.ri8(v + 0x45))), f32::from_bits(0x34810306));
    let mut i = 0u64;
    loop {
        let mv = i32::from(s.ri16(v + 4 + 2 * i));
        sndmix_setwetgain(s, mv, 0, g);
        i += 1;
        if i >= u64::from(s.r8(v + 0x1f)) {
            break;
        }
    }
}

/// Sets every channel's mixer pitch to the pitch multiplied by the pitch scale, converted to 16.16 fixed point.
pub fn sfilter_sarvsetpitch(s: &mut Snd, n: SndPtr, pitch: i32) {
    if s.r8(n) == 0 {
        return;
    }
    let p = cvttss2si(mulss(pitch.to_f32_lossy(), s.rf32(n + 0x1c)));
    let mut i = 0u64;
    while i < u64::from(s.r8(n)) {
        let v = chan(s, n, i);
        mix_setpitch(s, v, p);
        i += 1;
    }
}

/// Sets every channel's mixer time multiplier.
pub fn sfilter_sarvsettimemult(s: &mut Snd, n: SndPtr, r: i32) {
    let mut i = 0u64;
    while i < u64::from(s.r8(n)) {
        let v = chan(s, n, i);
        mix_settimemult(s, v, r);
        i += 1;
    }
}

/// Sets every channel's mixer low-pass cutoff to `hz` divided by half the output sample rate.
pub fn sfilter_sarvsetlowpass(s: &mut Snd, n: SndPtr, hz: i32) {
    if s.r8(n) == 0 {
        return;
    }
    let x = divss(hz.to_f32_lossy(), mulss(f32::from(s.r16(SNDGS + sndgs::RATE)), 0.5));
    let mut i = 0u64;
    while i < u64::from(s.r8(n)) {
        let v = chan(s, n, i);
        mix_setlowpass(s, v, x);
        i += 1;
    }
}

/// Sets every channel's mixer high-pass cutoff.
pub fn sfilter_sarvsethighpass(s: &mut Snd, n: SndPtr, hz: i32) {
    let mut i = 0u64;
    while i < u64::from(s.r8(n)) {
        let v = chan(s, n, i);
        mix_sethighpass(s, v, hz);
        i += 1;
    }
}

/// Returns the first channel's mixer frame.
pub fn sfilter_sarvgetframe(s: &mut Snd, n: SndPtr) -> i32 {
    mix_getframe(s, chan(s, n, 0))
}

/// Initialises the voice from the parameter block: reads the sample rate, voice, channel count, codec, frame count, data, time-stretch headers and per-channel azimuths. Computes the pitch scale. For each channel, stores its azimuth, its voice (taken from the voice's table entry) and a mixer play-init, which is kept in memory when the channel has frames. The channel is the unpack node's port. Returns 1.
pub fn sfilter_sarvinit(s: &mut Snd, n: SndPtr, p: SndPtr) -> i32 {
    let c = s.r8(p + 4);
    s.w8(n, c);
    let k = divss(mulss(f32::from(s.r16(p)), 16.0), f32::from(s.r16(SNDGS + sndgs::RATE)));
    s.wf32(n + 0x1c, k);
    if c == 0 {
        return 1;
    }
    let mut i = 0u64;
    loop {
        let az = s.r16(p + 0x80 + 2 * i);
        s.w16(n + 0x10 + 2 * i, az);
        let v = voice_ptr(s, i64::from(s.ri16(p + 2)));
        let mv = s.ri16(v + 4 + 2 * i);
        s.wi16(n + 4 + 2 * i, mv);
        let frames = s.ri32(p + 0x14);
        let a = PlayInit {
            voice: i32::from(mv),
            codec: i32::from(s.r8(p + 5)),
            inmem: u32::from(frames != 0),
            data: s.r64(p + 0x18 + 8 * i),
            a5: s.ri32(p + 0x48),
            stretch: s.r64(p + 0x50 + 8 * i),
            a7: i32::from(s.r8(p + 4)),
            frames,
            a9: s.ri32(p + 0xc),
            a10: s.ri32(p + 0x10),
            a11: 0,
            a12: 0,
            a13: i.trunc::<i32>(),
        };
        mix_playinit(s, &a);
        if i + 1 >= u64::from(s.r8(n)) {
            return 1;
        }
        i += 1;
    }
}

/// Starts every channel's mixer voice. Returns 0.
pub fn sfilter_sarvplay(s: &mut Snd, n: SndPtr) -> i32 {
    let mut i = 0u64;
    while i < u64::from(s.r8(n)) {
        let v = chan(s, n, i);
        mix_play(s, v);
        i += 1;
    }
    0
}

/// Stops every channel's mixer voice and frees the voice.
pub fn sfilter_sarvstop(s: &mut Snd, n: SndPtr) {
    let mut i = 0u64;
    while i < u64::from(s.r8(n)) {
        let v = chan(s, n, i);
        mix_stop(s, v);
        let v = chan(s, n, i);
        sndvoicei_free(s, v);
        i += 1;
    }
}

#[cfg(test)]
mod tests;
