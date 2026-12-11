//! source/snd/dev/mix/sinit16.c: installs the 16-bit pcm unpackers.

use crate::globals::{SNDMIX, sndmix};
use crate::mem::Mem;

/// Fills slots 3..6 of the mixer table with the same three functions and sizes as [`super::sinit8::mixi_initunpack8`]. The unpackers read the 16-bit flag from the init parameters.
pub fn mixi_initunpack16(m: &mut Mem) {
    m.w64(SNDMIX + sndmix::UNPACKSIZE + 12, 0x50_0000_0050);
    m.w64(SNDMIX + sndmix::UNPACKINIT + 24, super::supf::UNPACKFINIT);
    m.w64(SNDMIX + sndmix::UNPACKINIT + 32, super::suplf::UNPACKLFINIT);
    m.w64(SNDMIX + sndmix::UNPACKINIT + 40, super::suppf::UNPACKPFINIT);
    m.w32(SNDMIX + sndmix::UNPACKSIZE + 20, 0x58);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::IMAGE_BASE;
    #[test]
    fn slots_3_to_5() {
        let mut s = crate::Snd::new();
        mixi_initunpack16(&mut s);
        let i = |s: &crate::Snd, k: u64| s.r64(SNDMIX + 0x28 + 8 * k);
        assert_eq!(
            (i(&s, 2), i(&s, 3), i(&s, 4), i(&s, 5), i(&s, 6)),
            (0, IMAGE_BASE + 0x8f_42b4, IMAGE_BASE + 0x8f_4390, IMAGE_BASE + 0x8e_f5fd, 0)
        );
        assert_eq!((s.r32(SNDMIX + 0x13c), s.r32(SNDMIX + 0x140), s.r32(SNDMIX + 0x144)), (0x50, 0x50, 0x58));
        assert_eq!(s.rf32(crate::globals::S8TOFTABLE + 4), 0.0, "no table here");
    }
}
