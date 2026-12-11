//! source/snd/dev/cmn/stimerem.c

use crate::Snd;
use crate::cmn::salloc::sndvoicei_get;
use crate::cmn::spatkey::isnd_patchkey;
use crate::globals::{SNDGS, sndgs, voice};
use crate::mix::with_local_snd;
use crate::win::sdgetcf::sndplatform_getcurframe;

/// Returns the longest time remaining, in 1/100 s, among voices that share the patch key of handle `h`, do not loop (loop counter <= 0), and report a current frame (>= 0).
/// Each voice's remaining time is the frames left (end minus current frame) times 100, divided by its 16-bit rate, shifted left by 12 bits, divided by pitch, shifted left by 12 bits again, then divided by a second 16-bit voice field, using signed division.
/// A pitch below 17 yields `0x7fffffff`.
/// Returns -7 when no such voice exists or the handle is invalid, and -10 before initialisation.
pub fn snd_timeremaining(s: &mut Snd, h: i32) -> i32 {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    let v = sndvoicei_get(s, h);
    if v < 0 {
        return -7;
    }
    with_local_snd(s, 4, |s, it| {
        s.wi32(it, -1);
        if isnd_patchkey(s, v, it) == 0 {
            return -7;
        }
        let mut best = -7i32;
        loop {
            let k = s.ri32(it);
            let vp =
                s.r64(SNDGS + sndgs::VOICES).wrapping_add((i64::from(k) * voice::SIZE.cast_signed()).cast_unsigned());
            if s.ri32(vp + 0x14) <= 0 {
                let f = sndplatform_getcurframe(s, k);
                if f >= 0 {
                    let pitch = i32::from(s.r16(vp + voice::PITCH));
                    let c = if pitch < 0x11 {
                        0x7fffffff
                    } else {
                        let n = s.ri32(vp + 0x10).wrapping_sub(f).wrapping_mul(100).cast_unsigned();
                        let a = ((n / u32::from(s.r16(vp + 0x1c))) << 12).cast_signed();
                        let a = (a / pitch) << 12;
                        a / i32::from(s.r16(vp + 0x5e))
                    };
                    if c >= best {
                        best = c;
                    }
                }
            }
            if isnd_patchkey(s, v, it) == 0 {
                break;
            }
        }
        best
    })
}
