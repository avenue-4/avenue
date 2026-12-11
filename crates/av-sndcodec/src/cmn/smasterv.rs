//! source/snd/dev/cmn/smasterv.c

use crate::Snd;
use crate::cmn::slib::isnd_calcvol;
use crate::cmn::sserver::{sndsys_entercritical, sndsys_leavecritical};
use crate::globals::{SNDGS, sndgs, voice};
use crate::win::sdvol::sndplatform_setvol;
use framework::cast::*;

/// Within a critical section, stores the master volume in the engine state's u8 field, then recalculates and applies the volume of every playing master voice (handle >= 0).
/// Returns 0, or -10 if called before initialisation.
pub fn snd_mastervol(s: &mut Snd, vol: i32) -> i32 {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    sndsys_entercritical(s);
    s.w8(SNDGS + sndgs::MASTERVOL, vol.trunc::<u8>());
    let mut n = s.ri16(SNDGS + sndgs::NVOICES);
    if n > 0 {
        let mut i = 0i32;
        loop {
            let vp = s.r64(SNDGS + sndgs::VOICES) + i.wrap::<u64>() * voice::SIZE;
            if s.r8(vp + voice::STATE) == 1 && s.ri32(vp + voice::HANDLE) >= 0 {
                isnd_calcvol(s, i);
                sndplatform_setvol(s, i);
                n = s.ri16(SNDGS + sndgs::NVOICES);
            }
            i += 1;
            if i64::from(i) >= i64::from(n) {
                break;
            }
        }
    }
    sndsys_leavecritical(s);
    0
}
