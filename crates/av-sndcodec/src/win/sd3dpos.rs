//! source/snd/dev/win/sd3dpos.c

use crate::Snd;
use crate::globals::{drvvoice as dv, voice_ptr};
use crate::win::sdriver::drv_voice;

/// Sets the voice's 3D position through its position setter, using the azimuth (`u16`) and elevation (`i16`) fields.
pub fn sndplatform_set3dpos(s: &mut Snd, voice_index: i32) {
    let b = drv_voice(s, voice_index);
    let v = voice_ptr(s, i64::from(voice_index));
    let (az, el) = (i32::from(s.r16(v + 0x18)), i32::from(s.ri16(v + 0x1a)));
    let (f, node) = (s.r64(b + dv::SET3DPOS), s.r64(b + dv::SET3DPOSARG));
    crate::dispatch::DRV_SET3DPOS.get(f)(s, node, az, el);
}
