//! source/snd/dev/cmn/sballoc.c

use crate::globals::{SNDGS, sndgs};
use crate::mem::{Mem, SndPtr};
use framework::cast::*;

/// Offsets in BANKVER5 (the SND bank header, "`BNKl`" version 5).
pub mod bankver5 {
    /// u16: number of patches; two i32 values: the two parts of the header size;
    /// an i32 value; an array of n i32 values, one per patch, each an offset relative to
    /// its own slot (0 = no patch).
    pub const NPATCHES: u64 = 0x06;
    pub const SIZE1: u64 = 0x08;
    pub const SIZE2: u64 = 0x0c;
    pub const F10: u64 = 0x10;
    pub const PATCHES: u64 = 0x14;
}

/// Returns the index of the first free entry in the bank table. Each entry is 16 bytes, and a free entry holds a null bank. The search covers the slot count stored as a u16 in the sound globals. Returns -9 if no slot is free.
pub fn sndbanki_alloc(m: &Mem) -> i32 {
    let n = u64::from(m.r16(SNDGS + sndgs::NBANKS));
    let t = m.r64(SNDGS + sndgs::BANKS);
    for i in 0..n {
        if m.r64(t + 16 * i) == 0 {
            return i.trunc::<i32>();
        }
    }
    -9
}

/// Returns the tagged patch for patch index `i`. Each patch has a 4-byte entry starting 20 bytes into the bank, and the signed 32-bit offset stored there is added to locate the patch. Returns null when the stored offset is 0, or when `i` is at or beyond the patch count.
/// The bounds check compares the unsigned u16 count against the signed index, so negative indices pass the check.
pub fn sndbanki_getppatch(m: &Mem, bank: SndPtr, i: i32) -> SndPtr {
    if i32::from(m.r16(bank + bankver5::NPATCHES)) <= i {
        return 0;
    }
    let slot = bank.wrapping_add(bankver5::PATCHES).wrapping_add((i64::from(i) * 4).cast_unsigned());
    let off = i64::from(m.ri32(slot));
    if off == 0 {
        return 0;
    }
    slot.wrapping_add(off.cast_unsigned())
}

#[cfg(test)]
mod tests;
