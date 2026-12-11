//! source/snd/dev/win/sdpitch.c

use crate::Snd;
use crate::dispatch::DRV_SET_INT;
use crate::globals::{drvvoice as dv, voice_ptr};
use crate::win::sdriver::drv_voice;

/// Sets the voice's pitch using the computed pitch value, stored as a u16. For a dynamic voice (flag bit 1 set), the pitch is capped at 0x2000. Always returns 0.
pub fn sndplatform_setpitch(s: &mut Snd, voice_index: i32) -> i32 {
    let v = voice_ptr(s, i64::from(voice_index));
    let p = u32::from(s.r16(v + 0x92));
    let capped = if s.r16(v + 0x20) & 2 != 0 { 0x2000 } else { p };
    let arg = if p <= 0x2000 { p } else { capped };
    let b = drv_voice(s, voice_index);
    let (f, node) = (s.r64(b + dv::SETPITCH), s.r64(b + dv::SETPITCHARG));
    DRV_SET_INT.get(f)(s, node, arg.cast_signed());
    0
}

#[cfg(test)]
mod tests;
