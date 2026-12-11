//! source/snd/dev/cmn/sgettag.c

use super::sgetdata::sndi_getb;
use crate::mem::{Mem, SndPtr};
use framework::cast::*;

/// Offsets in SNDTAGINFO: the cursor, the tag, the value (when the length is <= 4), the data
/// pointer and the length.
pub mod taginfo {
    pub const CURSOR: u64 = 0x00;
    pub const TAG: u64 = 0x08;
    pub const VALUE: u64 = 0x10;
    pub const DATA: u64 = 0x18;
    pub const LEN: u64 = 0x20;
    pub const SIZE: usize = 0x28;
}

/// Reads the next tag, skipping 0xfc padding. 0xff ends the stream (returns 0); 0xfd and 0xfe have no length. Otherwise reads a length byte (0xff means a 4-byte big-endian length follows), the data pointer, and the value when the length is <= 4, then advances past the data. Returns 1.
pub fn sndi_gettag(m: &mut Mem, info: SndPtr) -> i32 {
    use taginfo::*;
    let mut p = m.r64(info + CURSOR);
    let mut t = m.r8(p);
    if t == 0xfc {
        p += 1;
        loop {
            m.w64(info + CURSOR, p);
            t = m.r8(p);
            p += 1;
            if t != 0xfc {
                break;
            }
        }
        p -= 1;
    }
    m.w32(info + TAG, u32::from(t));
    if t == 0xff {
        return 0;
    }
    let mut cur = p + 1;
    m.w64(info + CURSOR, cur);
    if u32::from(t).wrapping_sub(0xfd) < 2 {
        return 1;
    }
    let mut len = u32::from(m.r8(cur));
    m.w32(info + LEN, len);
    if len == 0xff {
        len = sndi_getb(m, p + 2, 4).trunc::<u32>();
        m.w32(info + LEN, len);
        cur = m.r64(info + CURSOR) + 4;
        m.w64(info + CURSOR, cur);
    }
    cur += 1;
    m.w64(info + CURSOR, cur);
    m.w64(info + DATA, cur);
    if len <= 4 {
        let v = sndi_getb(m, cur, len.cast_signed());
        m.w64(info + VALUE, v);
        len = m.r32(info + LEN);
        cur = m.r64(info + CURSOR);
    }
    m.w64(info + CURSOR, cur + u64::from(len));
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use taginfo::*;
    #[test]
    fn walk_tags() {
        let mut m = Mem::new();
        let data =
            vec![0xfc, 0xfc, 0x05, 0x02, 0x12, 0x34, 0xfd, 0x07, 0xff, 0, 0, 0, 6, 1, 2, 3, 4, 5, 6, 0x09, 0x00, 0xff];
        let p = m.alloc_bytes(data, "tags");
        let info = m.alloc(SIZE, "info");
        m.w64(info, p);
        assert_eq!(sndi_gettag(&mut m, info), 1);
        assert_eq!((m.r32(info + TAG), m.r32(info + LEN), m.r64(info + VALUE)), (5, 2, 0x1234));
        assert_eq!((m.r64(info + DATA), m.r64(info + CURSOR)), (p + 4, p + 6));
        assert_eq!(sndi_gettag(&mut m, info), 1); // 0xfd: no length
        assert_eq!((m.r32(info + TAG), m.r64(info + CURSOR)), (0xfd, p + 7));
        m.w64(info + VALUE, 0xdead);
        assert_eq!(sndi_gettag(&mut m, info), 1); // tag 7, long length 6: no value
        assert_eq!((m.r32(info + TAG), m.r32(info + LEN), m.r64(info + VALUE)), (7, 6, 0xdead));
        assert_eq!((m.r64(info + DATA), m.r64(info + CURSOR)), (p + 13, p + 19));
        assert_eq!(sndi_gettag(&mut m, info), 1); // tag 9 length 0: value 0
        assert_eq!((m.r32(info + LEN), m.r64(info + VALUE), m.r64(info + CURSOR)), (0, 0, p + 21));
        assert_eq!(sndi_gettag(&mut m, info), 0);
        assert_eq!((m.r32(info + TAG), m.r64(info + CURSOR)), (0xff, p + 21));
    }
}
