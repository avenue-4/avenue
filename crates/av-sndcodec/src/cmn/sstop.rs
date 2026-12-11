use crate::Snd;
use crate::cmn::salloc::sndvoicei_get;
use crate::cmn::spatkey::isnd_patchkey;
use crate::globals::{SNDGS, sndgs};
use crate::mix::with_local_snd;
use crate::win::sdriver::sndplatform_stop;

/// Stops every voice that shares the patch key of the voice identified by handle `h`, calling the platform stop on each one.
/// Returns the voice, the negative error from voice lookup, or -10 if the sound system has not been initialised.
pub fn snd_stop(s: &mut Snd, h: i32) -> i32 {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    let v = sndvoicei_get(s, h);
    if v < 0 {
        return v;
    }
    with_local_snd(s, 4, |s, it| {
        s.wi32(it, -1);
        while isnd_patchkey(s, v, it) != 0 {
            let k = s.ri32(it);
            sndplatform_stop(s, k);
        }
    });
    v
}

#[cfg(test)]
pub(crate) mod tests;
