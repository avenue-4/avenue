//! source/snd/dev/cmn/sover.c

use crate::cmn::salloc::sndvoicei_get;
use crate::globals::{SNDGS, sndgs};
use crate::mem::Mem;

/// Returns 1 once handle `h` no longer has a voice, meaning the voice lookup yields a negative value (its sign bit is set). Returns 0 while the handle is still playing, and -10 before initialisation.
pub fn snd_over(m: &Mem, h: i32) -> i32 {
    if m.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    ((sndvoicei_get(m, h).cast_unsigned()) >> 31).cast_signed()
}
