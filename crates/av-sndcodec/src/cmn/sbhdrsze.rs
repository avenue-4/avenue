//! source/snd/dev/cmn/sbhdrsze.c

use crate::cmn::sballoc::bankver5;
use crate::globals::{SNDGS, sndgs};
use crate::mem::Mem;

/// Header size of bank `b`: the i32 at offset `0xc` plus the i32 at offset `8` in its version-5 header. Returns `-10` before init. No index check, so a free slot reads address `8`.
pub fn snd_bankheadersize(m: &Mem, b: i32) -> i32 {
    if m.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    let bank = m.r64(m.r64(SNDGS + sndgs::BANKS).wrapping_add((i64::from(b) * 16).cast_unsigned()));
    m.ri32(bank + bankver5::SIZE2).wrapping_add(m.ri32(bank + bankver5::SIZE1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_size_is_the_sum() {
        let mut m = Mem::new();
        crate::globals::map_globals(&mut m);
        assert_eq!(snd_bankheadersize(&m, 0), -10);
        m.w8(SNDGS + sndgs::INITED, 1);
        let t = m.alloc(32, "banks");
        let b = m.alloc(0x20, "bank");
        m.w64(SNDGS + sndgs::BANKS, t);
        m.w64(t + 16, b);
        m.wi32(b + 8, 0x100);
        m.wi32(b + 0xc, 0x24);
        assert_eq!(snd_bankheadersize(&m, 1), 0x124);
    }
}
