//! source/snd/dev/cmn/sbplay.c

use crate::Snd;
use crate::cmn::sballoc::{bankver5, sndbanki_getppatch};
use crate::cmn::sbvalid::sndbanki_valid;
use crate::cmn::stagpat::sndbanki_playpatch;
use crate::globals::{SNDGS, sndgs};
use crate::mem::SndPtr;

/// Plays patch `patch` of bank `b` using the play options `opts`, with the bank as the sample data base.
/// Returns -8 for an invalid or busy bank, or for a negative or out-of-range patch; returns -10 before initialisation.
pub fn snd_bank_play(s: &mut Snd, b: i32, patch: i32, opts: SndPtr) -> i32 {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    if sndbanki_valid(s, b) < 0 || patch < 0 {
        return -8;
    }
    let bank = s.r64(s.r64(SNDGS + sndgs::BANKS).wrapping_add((i64::from(b) << 4).cast_unsigned()));
    if i32::from(s.r16(bank + bankver5::NPATCHES)) <= patch {
        return -8;
    }
    let p = sndbanki_getppatch(s, bank, patch);
    sndbanki_playpatch(s, bank, p, b, patch, opts)
}
