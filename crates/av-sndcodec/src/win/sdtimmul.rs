//! source/snd/dev/win/sdtimmul.c

use crate::Snd;
use crate::dispatch::DRV_SET_INT;
use crate::globals::drvvoice as dv;
use crate::win::sdriver::drv_voice;

/// Sets the voice's time multiplier through its setter, if the voice has one. Returns 0.
pub fn sndplatform_timemult(s: &mut Snd, voice_index: i32, multiplier: i32) -> i32 {
    let b = drv_voice(s, voice_index);
    let f = s.r64(b + dv::SETTIMEMULT);
    if f == 0 {
        return 0;
    }
    let node = s.r64(b + dv::SETTIMEMULTARG);
    DRV_SET_INT.get(f)(s, node, multiplier);
    0
}
