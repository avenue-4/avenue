use crate::Snd;
use crate::cmn::salloc::sndvoicei_get;
use crate::cmn::spatkey::isnd_patchkey;
use crate::globals::{SNDGS, sndgs, voice};
use crate::mix::with_local_snd;
use crate::win::sdriver::sndplatform_setdrylevel;
use framework::cast::*;

/// Sets the dry level (a `u8`) on every voice that shares the patch key of the voice behind handle `h`, storing it in each voice record at offset 0x53 and applying it to the platform.
/// Returns the voice, the negative error from the voice lookup, or -10 if called before initialisation.
pub fn snd_ctrl_drylevel(s: &mut Snd, h: i32, level: i32) -> i32 {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    let v = sndvoicei_get(s, h);
    if v < 0 {
        return v;
    }
    with_local_snd(s, 4, |s, it| {
        s.wi32(it, -1);
        if isnd_patchkey(s, v, it) == 0 {
            return;
        }
        loop {
            let k = s.ri32(it);
            let vp =
                s.r64(SNDGS + sndgs::VOICES).wrapping_add((i64::from(k) * voice::SIZE.cast_signed()).cast_unsigned());
            s.w8(vp + 0x53, level.trunc::<u8>());
            sndplatform_setdrylevel(s, k);
            if isnd_patchkey(s, v, it) == 0 {
                break;
            }
        }
    });
    v
}
