//! source/snd/dev/cmn/saemsbnk.c: the AEMS bank player (patch numbers 0x4000..0x7fff), linked into
//! the sound system by the bank-link routine.
//!
//! The player component keeps, after the common fields: playing, time remaining (ms), position
//! (ms), the SND handle, the patch number (u16), the last start input (u8), and the last applied
//! controls (u16 pitch, u16 time multiplier, u16 azimuth, i16 elevation, volume, fx, low pass, high
//! pass, dry). Its inputs (i32): pitch, time multiplier, volume, azimuth, elevation, fx, patch
//! index, start (1 play, 0 stop, 2 hold), low pass, high pass, dry.
//!
//! `sndi_clipint32` takes `long`s, but every caller here loads the input with `movl` (zero
//! extension): a negative input is a huge positive `long` and clips to the upper bound (e.g. a
//! negative elevation becomes 0x3fff). The original's behaviour, kept.

use crate::Snd;
use crate::cmn::saemsstr::sndi_clipint32;
use crate::cmn::salloc::sndvoicei_get;
use crate::cmn::sbplay::snd_bank_play;
use crate::cmn::scalcfx::sndi_calcfxlevel;
use crate::cmn::sctrldry::snd_ctrl_drylevel;
use crate::cmn::smath64::{isnd_divu64, isnd_mulu64};
use crate::cmn::splysdef::snd_playsetdef;
use crate::cmn::sstop::snd_stop;
use crate::cmn::stimerem::snd_timeremaining;
use crate::globals::{SNDAEMS, SNDGS, sndaems as ga, sndgs, voice};
use crate::mem::{IMAGE_BASE, SndPtr};
use crate::mix::with_local_snd;
use crate::win::{sd3dpos, sdfxlev, sdgetcf, sdhipass, sdlowpas, sdpitch, sdtimmul, sdvol};
use framework::cast::*;

/// Address of `SNDAEMSI_updateplayerbank`, the value `_SNDAEMS_linkbank` stores.
pub const ADDR_UPDATEPLAYERBANK: u64 = IMAGE_BASE + 0x8e_7422;

/// Returns the patch number: the low 14 bits of the argument.
pub fn sndaemsi_getpatchnumber(a: i32) -> i32 {
    a & 0x3fff
}

/// `SNDI_clipint32` of an i32 input loaded with `movl` (zero-extended to `long`).
fn clipu(v: i32, lo: i64, hi: i64) -> i64 {
    sndi_clipint32(i64::from(v.cast_unsigned()), lo, hi)
}

/// Advances the player's start-input state machine when the start input changes. A change from 0 to 1 picks the patch (index clamped to the static's list), fills a `SNDPLAYOPTS` from the clipped controls and plays it through the bank handle. A change to 0 stops playback and resets the playing flag, times and handle to {0, 0, 0, -1}. A change to 2 from any value other than 1 resets the input to 0.
/// While playing, the voice's time remaining (x10, capped at `INT_MAX`, unsigned) and its position in ms (64-bit math above 2000000 frames) are updated. Each control that changed is sent to the voice and its platform setter: pitch, volume scaled by master volume, 3D position, fx level, low/high pass and time multiplier. The dry level is set only for bank version >= 9.
pub fn sndaemsi_updateplayerbank(s: &mut Snd, c: SndPtr) {
    const AT: &str = "sndaemsi_updateplayerbank";
    let stp = s.r64(c);
    let ip = s.r64(c + 0x18);
    let cl = s.r8(c + 0x42);
    let start = s.ri32(ip + 0x1c);
    if start != i32::from(cl) {
        match start {
            1 if cl == 0 => {
                let idx = s.ri32(ip + 0x18);
                let pl = s.r64(stp + 0x10);
                let n = i32::from(s.ri16(pl + 8));
                let k = if idx < n { idx } else { n - 1 };
                let pn = s.r16(s.r64(pl) + 4 * u64::from(k.cast_unsigned()));
                s.w16(c + 0x40, pn);
                with_local_snd(s, 0x18, |s, o| {
                    snd_playsetdef(s, o);
                    let ip = s.r64(c + 0x18);
                    let v = clipu(s.ri32(ip), 0, 0xffff).trunc::<u16>();
                    s.w16(c + 0x44, v);
                    s.w16(o + 0xc, v);
                    let v = clipu(s.ri32(ip + 8), 0, 0x7fff).trunc::<u16>();
                    s.w16(c + 0x4c, v);
                    s.w8(o, (v >> 8) as u8);
                    let az = s.r16(ip + 0xc);
                    s.w16(c + 0x48, az);
                    s.w16(o + 8, az);
                    let v = clipu(s.ri32(ip + 0x10), -0x4000, 0x3fff).trunc::<u16>();
                    s.w16(c + 0x4a, v);
                    s.w16(o + 0xa, v);
                    let v = clipu(s.ri32(ip + 0x14), 0, 0x7fff).trunc::<u16>();
                    s.w16(c + 0x4e, v);
                    s.w8(o + 5, (v >> 8) as u8);
                    let v = clipu(s.ri32(ip + 0x20), 0, 0xffff).trunc::<u16>();
                    s.w16(c + 0x50, v);
                    s.w16(o + 0x14, v);
                    let v = clipu(s.ri32(ip + 0x24), 0, 0xffff).trunc::<u16>();
                    s.w16(c + 0x52, v);
                    s.w16(o + 0x16, v);
                    let v = clipu(s.ri32(ip + 4), 0, 0xffff).trunc::<u16>();
                    s.w16(c + 0x46, v);
                    s.w16(o + 0xe, v);
                    if s.ri8(s.r64(stp + 0x18) + 2) >= 9 {
                        let v = clipu(s.ri32(ip + 0x28), 0, 0x7fff).trunc::<u16>();
                        s.w16(c + 0x54, v);
                        s.w8(o + 4, (v >> 8) as u8);
                    }
                    let bank = s.ri32(s.r64(s.r64(stp + 0x18) + 0x38));
                    let patch = sndaemsi_getpatchnumber(i32::from(s.r16(c + 0x40)));
                    let h = snd_bank_play(s, bank, patch, o);
                    s.wi32(c + 0x2c, h);
                    s.w32(c + 0x20, ((h.cast_unsigned()) >> 31) ^ 1);
                    s.w32(c + 0x24, ((h >> 31).cast_unsigned() & 0x8000_0001).wrapping_add(0x7fff_ffff));
                    s.wi32(c + 0x28, 0);
                });
            }
            0 => {
                let h = s.ri32(c + 0x2c);
                snd_stop(s, h);
                // The 16-byte constant {0, 0, 0, -1}.
                s.w64(c + 0x20, 0);
                s.w64(c + 0x28, 0xffff_ffff_0000_0000);
            }
            2 if cl != 1 => s.wi32(ip + 0x1c, 0),
            _ => {}
        }
        let v = s.r8(s.r64(c + 0x18) + 0x1c);
        s.w8(c + 0x42, v);
    }
    if s.r8(c + 0x42) != 1 {
        return;
    }
    let h = s.ri32(c + 0x2c);
    let vi = sndvoicei_get(s, h);
    if vi < 0 {
        s.w64(c + 0x20, 0);
        s.wi32(c + 0x28, 0);
        return;
    }
    let vt = s.r64(SNDGS + sndgs::VOICES);
    let vp = vt.wrapping_add((i64::from(vi) * voice::SIZE.cast_signed()).cast_unsigned());
    let t = snd_timeremaining(s, h).wrapping_mul(10).cast_unsigned();
    s.w32(c + 0x24, if t < 0x7fff_ffff { t } else { 0x7fff_ffff });
    let fr = sdgetcf::sndplatform_getcurframe(s, vi);
    s.wi32(c + 0x28, fr);
    let ms = if fr >= 2_000_001 {
        isnd_divu64(isnd_mulu64(fr.cast_unsigned(), 1000), u32::from(s.r16(vp + 0x1c)))
    } else if fr < 0 {
        0
    } else {
        let r = i32::from(s.r16(vp + 0x1c));
        fr.wrapping_mul(1000)
            .checked_div(r)
            .unwrap_or_else(|| panic!("{AT}: integer division fault (SIGFPE in the original)"))
    };
    s.wi32(c + 0x28, ms);
    let ip = s.r64(c + 0x18);
    if s.ri32(ip) != i32::from(s.r16(c + 0x44)) {
        let v = clipu(s.ri32(ip), 0, 0xffff).trunc::<u16>();
        s.w16(c + 0x44, v);
        s.w16(vp + 0x92, v);
        sdpitch::sndplatform_setpitch(s, vi);
    }
    let ip = s.r64(c + 0x18);
    if s.ri32(ip + 8) != i32::from(s.r16(c + 0x4c)) {
        let r = clipu(s.ri32(ip + 8), 0, 0x7fff);
        s.w16(c + 0x4c, r.trunc::<u16>());
        s.w32(vp + voice::VOL1, ((r.trunc::<u32>()) << 8) & 0xffff00);
        let x = i32::from(s.ri8(SNDGS + sndgs::MASTERVOL)).wrapping_mul(i32::from(r.trunc::<u16>()));
        let hi = (i64::from(x).wrapping_mul(-0x7ffefffd).cast_unsigned() >> 32) as u32;
        let e = (x.cast_unsigned()).wrapping_add(hi);
        s.w8(vp + voice::CALCVOL, ((e >> 14).wrapping_add(e >> 31)).trunc::<u8>());
        sdvol::sndplatform_setvol(s, vi);
    }
    let ip = s.r64(c + 0x18);
    let az = s.ri32(ip + 0xc);
    let el = s.ri32(ip + 0x10);
    if az != i32::from(s.r16(c + 0x48)) || el != i32::from(s.ri16(c + 0x4a)) {
        s.w16(c + 0x48, az.trunc::<u16>());
        let v = clipu(el, -0x4000, 0x3fff).trunc::<u16>();
        s.w16(c + 0x4a, v);
        let a = s.r16(c + 0x48);
        s.w16(vp + 0x18, a);
        s.w16(vp + 0x1a, v);
        sd3dpos::sndplatform_set3dpos(s, vi);
    }
    let ip = s.r64(c + 0x18);
    if s.ri32(ip + 0x14) != i32::from(s.r16(c + 0x4e)) {
        let v = clipu(s.ri32(ip + 0x14), 0, 0x7fff).trunc::<u16>();
        s.w16(c + 0x4e, v);
        s.w8(vp + 0x55, (v >> 8) as u8);
        sndi_calcfxlevel(s, 0, vi);
        sdfxlev::sndplatform_setfxlevel(s, vi, 0);
    }
    let ip = s.r64(c + 0x18);
    if s.ri32(ip + 0x20) != i32::from(s.r16(c + 0x50)) {
        let v = clipu(s.ri32(ip + 0x20), 0, 0xffff).trunc::<u16>();
        s.w16(c + 0x50, v);
        sdlowpas::sndplatform_lowpass(s, vi, i32::from(v));
    }
    let ip = s.r64(c + 0x18);
    if s.ri32(ip + 0x24) != i32::from(s.r16(c + 0x52)) {
        let v = clipu(s.ri32(ip + 0x24), 0, 0xffff).trunc::<u16>();
        s.w16(c + 0x52, v);
        sdhipass::sndplatform_highpass(s, vi, i32::from(v));
    }
    let ip = s.r64(c + 0x18);
    if s.ri32(ip + 4) != i32::from(s.r16(c + 0x46)) {
        let v = clipu(s.ri32(ip + 4), 0, 0xffff).trunc::<u16>();
        s.w16(c + 0x46, v);
        s.w16(vp + 0x5e, v);
        sdtimmul::sndplatform_timemult(s, vi, i32::from(v));
    }
    if s.ri8(s.r64(stp + 0x18) + 2) >= 9 {
        let ip = s.r64(c + 0x18);
        if s.ri32(ip + 0x28) != i32::from(s.r16(c + 0x54)) {
            let v = clipu(s.ri32(ip + 0x28), 0, 0x7fff).trunc::<u32>();
            s.w16(c + 0x54, v.trunc::<u16>());
            let h = s.ri32(c + 0x2c);
            snd_ctrl_drylevel(s, h, i32::from(((v >> 8).trunc::<u8>()).cast_signed()));
        }
    }
}

/// Installs the bank player by pointing the sound system's player slot at `sndaemsi_updateplayerbank`.
pub fn snd_aems_linkbank(s: &mut Snd) {
    s.w64(SNDAEMS + ga::PLAYER_BANK, ADDR_UPDATEPLAYERBANK);
}

#[cfg(test)]
#[path = "saemsbnk_tests.rs"]
mod tests;
