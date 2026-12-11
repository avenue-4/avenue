//! source/snd/dev/mix/sinitut.c: installs the MUT unpackers.

use crate::globals::{SNDMIX, sndmix};
use crate::mem::Mem;

/// Sets up the unpack filter in slot 9 (3472 bytes) and the unpack pre-filter in slot 11 (3488 bytes).
/// Slot 10 (looped) is left empty.
pub fn mixi_initunpackmt(m: &mut Mem) {
    m.w64(SNDMIX + sndmix::UNPACKINIT + 72, super::supmutf::UNPACKMTFINIT);
    m.w32(SNDMIX + sndmix::UNPACKSIZE + 36, 0xd90);
    m.w64(SNDMIX + sndmix::UNPACKINIT + 88, super::supmutpf::UNPACKMTPFINIT);
    m.w32(SNDMIX + sndmix::UNPACKSIZE + 44, 0xda0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::IMAGE_BASE;
    #[test]
    fn slots_9_and_11() {
        let mut s = crate::Snd::new();
        mixi_initunpackmt(&mut s);
        assert_eq!(
            (s.r64(SNDMIX + 0x70), s.r64(SNDMIX + 0x78), s.r64(SNDMIX + 0x80)),
            (IMAGE_BASE + 0x8e_f464, 0, IMAGE_BASE + 0x8e_f7d8)
        );
        assert_eq!((s.r32(SNDMIX + 0x154), s.r32(SNDMIX + 0x158), s.r32(SNDMIX + 0x15c)), (0xd90, 0, 0xda0));
    }
}
