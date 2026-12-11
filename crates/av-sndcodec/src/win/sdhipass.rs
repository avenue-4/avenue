//! source/snd/dev/win/sdhipass.c

use crate::Snd;
use crate::dispatch::DRV_SET_INT;
use crate::globals::drvvoice as dv;
use crate::win::sdriver::drv_voice;

/// Forwards the high-pass setting to the voice's high-pass setter, but only if the voice provides one.
pub fn sndplatform_highpass(s: &mut Snd, voice: i32, setting: i32) {
    let b = drv_voice(s, voice);
    let f = s.r64(b + dv::HIGHPASS);
    if f == 0 {
        return;
    }
    let node = s.r64(b + dv::HIGHPASSARG);
    DRV_SET_INT.get(f)(s, node, setting);
}
