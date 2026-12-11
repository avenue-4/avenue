//! source/snd/dev/cmn/sbhdrcpy.c

use crate::cmn::sbhdrsze::snd_bankheadersize;
use crate::globals::{SNDGS, sndgs};
use crate::mem::{Mem, SndPtr};
use framework::cast::*;

/// Copies bank `b`'s header to `dst` with an overlap-safe move of the header's size in bytes, then repoints the bank slot at the copy.
/// Returns 0, the negative size, or -10 if called before initialisation.
pub fn snd_bankheadercopy(m: &mut Mem, dst: SndPtr, b: i32) -> i32 {
    if m.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    let n = snd_bankheadersize(m, b);
    if n < 0 {
        return n;
    }
    let e = m.r64(SNDGS + sndgs::BANKS).wrapping_add((i64::from(b) * 16).cast_unsigned());
    let src = m.r64(e);
    // memmove: `Mem::memcpy` copies through a temporary, so overlap is handled as memmove.
    m.memcpy(dst, src, n.wrap::<usize>());
    let e = m.r64(SNDGS + sndgs::BANKS).wrapping_add((i64::from(b) * 16).cast_unsigned());
    m.w64(e, dst);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_and_repoints() {
        let mut m = Mem::new();
        crate::globals::map_globals(&mut m);
        let t = m.alloc(16, "banks");
        let b = m.alloc_bytes((0..0x20u8).collect(), "bank");
        let d = m.alloc(0x40, "dst");
        m.w64(SNDGS + sndgs::BANKS, t);
        m.w64(t, b);
        assert_eq!(snd_bankheadercopy(&mut m, d, 0), -10);
        m.w8(SNDGS + sndgs::INITED, 1);
        m.wi32(b + 8, 0x10);
        m.wi32(b + 0xc, 0x8);
        assert_eq!(snd_bankheadercopy(&mut m, d, 0), 0);
        assert_eq!(m.r64(t), d);
        assert_eq!(m.bytes(d, 0x18), m.bytes(b, 0x18));
        assert_eq!(m.r8(d + 0x18), 0);
        // A negative size is returned as is and the slot keeps its bank.
        m.wi32(d + 8, -0x20);
        assert_eq!(snd_bankheadercopy(&mut m, b, 0), -0x18);
        assert_eq!(m.r64(t), d);
    }
}
