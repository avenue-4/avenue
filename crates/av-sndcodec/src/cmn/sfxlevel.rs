//! source/snd/dev/cmn/sfxlevel.c

use crate::Snd;
use crate::cmn::salloc::sndvoicei_get;
use crate::cmn::scalcfx::sndi_calcfxlevel;
use crate::cmn::spatkey::isnd_patchkey;
use crate::globals::{SNDGS, sndgs, voice};
use crate::mix::with_local_snd;
use crate::win::sdfxlev::sndplatform_setfxlevel;
use framework::cast::*;

/// For every voice sharing the patch key of the voice of handle `h`, stores `level` (u8) as that voice's send level for `bus`, recomputes its bus level, and applies it to the platform.
/// Returns the voice, the negative error from voice lookup, or -10 before init.
pub fn snd_fxlevel(s: &mut Snd, h: i32, bus: i32, level: i32) -> i32 {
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
            s.w8(vp.wrapping_add(i64::from(bus).cast_unsigned()) + 0x55, level.trunc::<u8>());
            sndi_calcfxlevel(s, bus, k);
            let k = s.ri32(it);
            sndplatform_setfxlevel(s, k, bus);
            if isnd_patchkey(s, v, it) == 0 {
                break;
            }
        }
    });
    v
}
