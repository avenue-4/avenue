//! source/snd/dev/cmn/sbvalid.c

use crate::globals::{SNDGS, sndgs};
use crate::mem::Mem;
use framework::cast::*;

/// Returns -8 for an index outside `0..count`, where `count` is the bank count stored in the sound globals, or for a free slot. Returns -18 while the bank is still being added (the slot's byte at offset 8 is set). Otherwise returns 0.
pub fn sndbanki_valid(m: &Mem, b: i32) -> i32 {
    if b < 0 || i32::from(m.r16(SNDGS + sndgs::NBANKS)) <= b {
        return -8;
    }
    let e = m.r64(SNDGS + sndgs::BANKS) + 16 * b.wrap::<u64>();
    if m.r64(e) == 0 {
        return -8;
    }
    if m.r8(e + 8) == 0 { 0 } else { -18 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_states() {
        let mut m = Mem::new();
        crate::globals::map_globals(&mut m);
        let t = m.alloc(2 * 16, "banks");
        m.w64(SNDGS + sndgs::BANKS, t);
        m.w16(SNDGS + sndgs::NBANKS, 2);
        assert_eq!(sndbanki_valid(&m, -1), -8);
        assert_eq!(sndbanki_valid(&m, 2), -8);
        assert_eq!(sndbanki_valid(&m, 0), -8);
        m.w64(t + 16, 0x99);
        assert_eq!(sndbanki_valid(&m, 1), 0);
        m.w8(t + 24, 1);
        assert_eq!(sndbanki_valid(&m, 1), -18);
    }
}
