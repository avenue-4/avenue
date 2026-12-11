//! The source node, a cursor over float frames. Holds the next frame to read.

use super::{csize, node};
use crate::Snd;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};

pub const ADDR_SRC: u64 = IMAGE_BASE + 0x8f_37a7;

/// Copies `n` frames from the cursor into `out` and advances the cursor past them. Returns `n`.
pub fn sfilter_src(s: &mut Snd, st: SndPtr, n: u32, _a: SndPtr, out: SndPtr, _port: i32) -> u32 {
    let p = s.r64(st + 0x38);
    s.memcpy(out, p, csize(n.wrapping_mul(4).cast_signed()));
    s.w64(st + 0x38, p.wrapping_add(u64::from(n) * 4));
    n
}

/// Sets the run-state field at offset 0x08 to zero and points the cursor at `data`.
pub fn sfilter_initsource(m: &mut Mem, st: SndPtr, source_data: SndPtr) {
    m.w64(st + node::RUN, ADDR_SRC);
    m.w64(st + node::RESTORE, 0);
    m.w64(st + 0x38, source_data);
}

/// Marks offset 0x33, clears the cursor and the fields at offsets 0x10 through 0x30. The run and restore pointers are left alone because [`sfilter_initsource`] sets them. Returns 0.
pub fn sfilter_createsource(m: &mut Mem, st: SndPtr) -> i32 {
    m.w8(st + node::F33, 0);
    m.w64(st + 0x38, 0);
    for off in [0x28, 0x20, 0x18, 0x10] {
        m.w64(st + off, 0);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mix::testutil::*;

    #[test]
    fn create_init_and_advance() {
        let (mut s, _) = snd_with_heap();
        let st = s.alloc(0x40, "src");
        s.memset(st, 0x99, 0x40);
        assert_eq!(sfilter_createsource(&mut s, st), 0);
        assert_eq!(s.r64(st), 0x9999_9999_9999_9999, "run pointer untouched");
        assert_eq!(s.r64(st + 8), 0x9999_9999_9999_9999);
        assert_eq!(s.bytes(st + 0x10, 0x20), &[0u8; 0x20][..]);
        assert_eq!((s.r8(st + 0x33), s.r64(st + 0x38)), (0, 0));
        let d = floats(&mut s, &[1.0, 2.0, 3.0], "d");
        sfilter_initsource(&mut s, st, d);
        assert_eq!((s.r64(st), s.r64(st + 8), s.r64(st + 0x38)), (ADDR_SRC, 0, d));
        let out = s.alloc(12, "o");
        assert_eq!(sfilter_src(&mut s, st, 2, 0, out, 0), 2);
        assert_eq!(read_floats(&s, out, 2), vec![1.0, 2.0]);
        assert_eq!(s.r64(st + 0x38), d + 8);
        assert_eq!(sfilter_src(&mut s, st, 0, 0, out, 0), 0);
    }
}
