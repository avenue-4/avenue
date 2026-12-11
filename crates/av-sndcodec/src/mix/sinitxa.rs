//! source/snd/dev/mix/sinitxa.c: installs the XA unpackers.

use crate::globals::{SNDMIX, sndmix};
use crate::mem::Mem;

/// Sets up mixer slots 6 through 9 with regions of 0x50, 0x68 and 0x60 bytes, and initialises three XA unpack filters: the base unpack-XA filter, the looped variant (see [`super::supxalf`]), and the P variant.
pub fn mixi_initunpackxa(m: &mut Mem) {
    m.w64(SNDMIX + sndmix::UNPACKSIZE + 24, 0x68_0000_0050);
    m.w64(SNDMIX + sndmix::UNPACKINIT + 48, super::supxaf::UNPACKXAFINIT);
    m.w64(SNDMIX + sndmix::UNPACKINIT + 56, super::supxalf::UNPACKXALFINIT);
    m.w64(SNDMIX + sndmix::UNPACKINIT + 64, super::supxapf::UNPACKXAPFINIT);
    m.w32(SNDMIX + sndmix::UNPACKSIZE + 32, 0x60);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::IMAGE_BASE;
    #[test]
    fn slots_6_to_8() {
        let mut s = crate::Snd::new();
        mixi_initunpackxa(&mut s);
        let i = |s: &crate::Snd, k: u64| s.r64(SNDMIX + 0x28 + 8 * k);
        assert_eq!(
            (i(&s, 6), i(&s, 7), i(&s, 8)),
            (IMAGE_BASE + 0x8f_272b, IMAGE_BASE + 0x8f_1e9b, IMAGE_BASE + 0x8e_f9ab)
        );
        assert_eq!((s.r32(SNDMIX + 0x148), s.r32(SNDMIX + 0x14c), s.r32(SNDMIX + 0x150)), (0x50, 0x68, 0x60));
    }
}
