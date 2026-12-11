//! source/snd/dev/cmn/srender.c

use crate::globals::{SNDGS, sndgs};
use crate::mem::{Mem, SndPtr};
use framework::cast::*;

/// Finds the first mode, from render-mode index `*it` onward in `sndgs`, that is compatible with the patch's wanted mode (the 16-bit value in the patch header).
/// Each field mask (`0x71c`, `0xe0` and, when the mode has bit `0x10`, `0x3`) is intersected only when the patch requests it; an empty
/// intersection rejects the mode.
/// A mode with bit `0x80` set is also rejected unless the patch header's flag byte is 1.
/// Stores the next index in `*it` and returns the mode, or 0 if none is compatible.
pub fn sndi_validrendermode(m: &mut Mem, it: SndPtr, hdr: SndPtr) -> i32 {
    let mut i = i64::from(m.ri32(it));
    let n = i64::from(m.r8(SNDGS + sndgs::NRENDERMODES));
    if i >= n {
        return 0;
    }
    let want = m.r16(hdr + 0x18);
    let mut next = (i.trunc::<i32>()).wrapping_add(1);
    loop {
        'reject: {
            let mode = m.r16(SNDGS + sndgs::RENDERMODES + 2 * i.cast_unsigned());
            let bx = mode & 0x71c;
            let mut r = u32::from(bx);
            if want & 0x71c != 0 {
                let x = want & bx;
                if x == 0 {
                    break 'reject;
                }
                r = u32::from(x);
            }
            let mut dx = mode & 0xe0;
            if want.trunc::<u8>() & 0xe0 != 0 {
                dx &= want;
                if dx == 0 {
                    break 'reject;
                }
            }
            r |= u32::from(dx);
            if bx & 0x10 != 0 {
                let c = mode & 3;
                if want & 3 != 0 {
                    let x = want & c;
                    if x == 0 {
                        break 'reject;
                    }
                    r |= u32::from(x);
                } else {
                    r |= u32::from(c);
                }
            }
            let not_one = m.r8(hdr + 3) != 1;
            let neg = (r.trunc::<u8>().cast_signed()) < 0;
            if r != 0 && !(not_one && neg) {
                m.wi32(it, next);
                return r.cast_signed();
            }
        }
        i += 1;
        m.wi32(it, next);
        next = next.wrapping_add(1);
        if i >= n {
            return 0;
        }
    }
}

#[cfg(test)]
mod tests;
