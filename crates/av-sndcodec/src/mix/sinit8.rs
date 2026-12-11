//! source/snd/dev/mix/sinit8.c: installs the 8-bit pcm unpackers.

use super::s8toftab::inits8toftable;
use crate::globals::{SNDMIX, sndmix};
use crate::mem::Mem;

/// Builds the 8-bit unpack lookup table `_s8toftable` and sets up slots 0..3 of `_sndmix`, with sizes 0x50, 0x50 and 0x58.
/// Slots 0 and 1 use the plain unpack filter init, slot 2 uses the looped filter init (see [`super::suplf`]), and slot 3 uses the pitch-unpack filter init.
pub fn mixi_initunpack8(m: &mut Mem) {
    inits8toftable(m);
    m.w64(SNDMIX + sndmix::UNPACKSIZE, 0x50_0000_0050);
    m.w64(SNDMIX + sndmix::UNPACKINIT, super::supf::UNPACKFINIT);
    m.w64(SNDMIX + sndmix::UNPACKINIT + 8, super::suplf::UNPACKLFINIT);
    m.w64(SNDMIX + sndmix::UNPACKINIT + 16, super::suppf::UNPACKPFINIT);
    m.w32(SNDMIX + sndmix::UNPACKSIZE + 8, 0x58);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::IMAGE_BASE;
    #[test]
    fn slots_0_to_2() {
        let mut s = crate::Snd::new();
        mixi_initunpack8(&mut s);
        assert_eq!(s.rf32(crate::globals::S8TOFTABLE + 4), 256.0);
        let i = |s: &crate::Snd, k: u64| s.r64(SNDMIX + 0x28 + 8 * k);
        assert_eq!(
            (i(&s, 0), i(&s, 1), i(&s, 2), i(&s, 3)),
            (IMAGE_BASE + 0x8f_42b4, IMAGE_BASE + 0x8f_4390, IMAGE_BASE + 0x8e_f5fd, 0)
        );
        assert_eq!((s.r32(SNDMIX + 0x130), s.r32(SNDMIX + 0x134), s.r32(SNDMIX + 0x138)), (0x50, 0x50, 0x58));
    }
}
