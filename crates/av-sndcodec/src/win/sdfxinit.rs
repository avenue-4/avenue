//! source/snd/dev/win/sdfxinit.c

use crate::Snd;
use crate::cmn::sserver::{sndsys_entercritical, sndsys_leavecritical};
use crate::globals::{FXDEFAULT, SNDDRV, SNDGS, snddrv, sndgs};
use crate::mem::IMAGE_BASE;
use crate::mix::sfxrevc::{mix_initreverb, mix_restorereverb};
use crate::win::sdirectx::snddx_fxinit;

pub const ADDR_SNDDRV_SETFX: u64 = IMAGE_BASE + 0x8e_cbd8;

/// Offsets of the fx settings in the sound state: u16 reverb mode (0 off, 1 the caller's preset,
/// otherwise the default preset), the caller's preset, and the EAX preset / decay / damping.
const FXMODE: u64 = 0x288;
const FXPRESET: u64 = 0x290;
const EAXTYPE: u64 = 0x2a8;
const EAXA: u64 = 0x2b0;
const EAXB: u64 = 0x2b8;

/// Applies the reverb setting, run inside the critical section.
/// For `DirectSound` voices (bit 4) it configures EAX reverb from the i16 reverb parameters in the state.
/// For software voices (bit 2) it configures mixer reverb by the stored reverb mode: 0 removes reverb, 1 uses the caller's preset, and any other value uses the default preset, applied at the output sample rate.
pub fn snddrv_setfx(s: &mut Snd, voice_flags: i32) {
    sndsys_entercritical(s);
    if voice_flags & 0x10 != 0 {
        let (t, a, b) = (i32::from(s.ri16(SNDGS + EAXTYPE)).cast_unsigned(), s.r32(SNDGS + EAXA), s.ri32(SNDGS + EAXB));
        snddx_fxinit(s, t, a, b);
    } else if voice_flags & 4 != 0 {
        let rate = i32::from(s.r16(SNDGS + sndgs::RATE));
        match s.r16(SNDGS + FXMODE) {
            1 => {
                let h = s.r64(SNDGS + FXPRESET);
                mix_initreverb(s, rate, h);
            }
            0 => mix_restorereverb(s),
            _ => mix_initreverb(s, rate, FXDEFAULT),
        }
    }
    sndsys_leavecritical(s);
}

/// Installs the fx routine as the driver's effect hook and invokes it for the voices given by `a2`. Returns 0.
pub fn sndplatform_fxinit(s: &mut Snd, _a1: i32, voices: i32) -> i32 {
    s.w64(SNDDRV + snddrv::SETFX, ADDR_SNDDRV_SETFX);
    snddrv_setfx(s, voices);
    0
}

#[cfg(test)]
mod tests;
