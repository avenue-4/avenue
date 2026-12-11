//! source/snd/dev/win/sdlowpas.c

use crate::Snd;
use crate::dispatch::DRV_SET_INT;
use crate::globals::drvvoice as dv;
use crate::win::sdriver::drv_voice;

/// Sets the low-pass filter on the voice, but only when the voice's backend provides a low-pass setter.
pub fn sndplatform_lowpass(s: &mut Snd, voice_index: i32, level: i32) {
    let b = drv_voice(s, voice_index);
    let f = s.r64(b + dv::LOWPASS);
    if f == 0 {
        return;
    }
    let node = s.r64(b + dv::LOWPASSARG);
    DRV_SET_INT.get(f)(s, node, level);
}
