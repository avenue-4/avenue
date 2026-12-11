//! source/snd/dev/win/sdfxlev.c

use crate::Snd;
use crate::dispatch::DRV_SET_INT;
use crate::globals::{drvvoice as dv, voice_ptr};
use crate::win::sdriver::drv_voice;

/// Sets the effects send level on a voice: the index `a2` selects a 16-bit level from a lookup table, and that level is passed to the voice's effects setter. Always returns `0`.
pub fn sndplatform_setfxlevel(s: &mut Snd, voice: i32, send_index: i32) -> i32 {
    let b = drv_voice(s, voice);
    let v = voice_ptr(s, i64::from(voice));
    let lvl =
        i32::from(s.ri16(v.wrapping_add(0x56).wrapping_add((i64::from(send_index).cast_unsigned()).wrapping_mul(2))));
    let (f, node) = (s.r64(b + dv::SETFX), s.r64(b + dv::SETFXARG));
    DRV_SET_INT.get(f)(s, node, lvl);
    0
}
