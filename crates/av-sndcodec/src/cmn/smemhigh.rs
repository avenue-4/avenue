use crate::globals::{SNDGS, sndgs};
use crate::mem::Mem;

/// Returns the heap's peak use as a percentage, `(size - lowwater) * 100 / size`; returns -10 when the library is not initialized.
pub fn sndmem_gethighwater(m: &Mem) -> i32 {
    if m.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    let h = m.r64(SNDGS + sndgs::MEMHDR);
    let size = m.ri32(h + 0x10);
    size.wrapping_sub(m.ri32(h + 0x18)).wrapping_mul(100) / size
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn percent() {
        let mut s = crate::Snd::new();
        assert_eq!(sndmem_gethighwater(&s), -10);
        s.w8(SNDGS + sndgs::INITED, 1);
        let h = s.alloc(0x20, "hdr");
        s.w64(SNDGS + sndgs::MEMHDR, h);
        s.wi32(h + 0x10, 1000);
        s.wi32(h + 0x18, 250);
        assert_eq!(sndmem_gethighwater(&s), 75);
    }
}
