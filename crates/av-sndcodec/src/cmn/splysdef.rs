//! source/snd/dev/cmn/splysdef.c

use crate::mem::{Mem, SndPtr};

/// Byte offsets of the fields in the play-options block, which is 0x18 bytes long and is read when playing a timbre.
pub mod playopts {
    /// i8 volume, u8 taken from the voice, i8 key, i8 velocity, u8 dry level, u8 fx level, u16 azimuth offset,
    /// another u16 value, u16 base pitch, u16 pitch multiplier, and three u16 values passed to the driver.
    pub const SIZE: u64 = 0x18;
}

/// Fills in the default sound play options (`SNDPLAYOPTS`): bytes 0x7f, 0x40, 0x3c, 0x7f, 0x7f, 0x7f, then at offset 8 the u32 values 0, `0x1000_1000`, 0x1000 and 0xffff. Returns 0.
pub fn snd_playsetdef(m: &mut Mem, o: SndPtr) -> i32 {
    m.w32(o, 0x7f3c407f);
    m.w16(o + 4, 0x7f7f);
    m.w32(o + 8, 0);
    m.w32(o + 0xc, 0x1000_1000);
    m.w32(o + 0x10, 0x1000);
    m.w32(o + 0x14, 0xffff);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let mut m = Mem::new();
        let o = m.alloc_bytes(vec![0xcc; 0x20], "opts");
        assert_eq!(snd_playsetdef(&mut m, o), 0);
        assert_eq!(
            m.bytes(o, 0x18),
            &[
                0x7f, 0x40, 0x3c, 0x7f, 0x7f, 0x7f, 0xcc, 0xcc, 0, 0, 0, 0, 0, 0x10, 0, 0x10, 0, 0x10, 0, 0, 0xff,
                0xff, 0, 0
            ]
        );
        assert_eq!(m.r8(o + 0x18), 0xcc);
    }
}
