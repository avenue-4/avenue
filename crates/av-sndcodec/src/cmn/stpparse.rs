//! source/snd/dev/cmn/stpparse.c

use crate::cmn::sgettag::{sndi_gettag, taginfo};
use crate::globals::{SNDDEFAULTENVELOPE, SNDGS, sndgs};
use crate::mem::{Mem, SndPtr};
use framework::cast::*;

/// Offsets in the patch header (0xe0 bytes, filled by `sndi_parsetimbre` from the timbre's tags). The tag number is in brackets, and `[b n]` means the n-th tag of the 0x80.. range.
pub mod ipatch {
    pub const SIZE: u64 = 0xe0;
    /// i16 [36] random range of the patch (`SNDBANKI_playpatch`); u8 [b0]; i8 [b2] channels;
    /// u16 [16] pitch offset; i16 [17] pitch random range.
    pub const F0: u64 = 0x00;
    pub const CHANNELS: u64 = 0x03;
    /// i8 [1..4]: the velocity and key ranges; [6] priority; [7] root key; [8], [9]; [10] pitch
    /// bend; [12] pan, [13] pan random range; [14] volume, [15] volume random range; [b32].
    pub const RANGES: u64 = 0x08;
    /// i8: the number of user-data entries [20] (pointers in `USERDATA`, lengths in `USERDATALEN`).
    pub const NUSERDATA: u64 = 0x17;
    pub const USERDATA: u64 = 0x48;
    pub const USERDATALEN: u64 = 0x68;
    /// u16 [b12] render flags.
    pub const RENDER: u64 = 0x18;
    /// Pointers [18], [23], [25] (the envelope; `_snddefaultenvelope`), [29], [32]: the tag's
    /// data pointer plus its value.
    pub const ENVELOPE: u64 = 0x30;
    /// u16 [b4] rate, i32 [b5] frames, [b6] loop start, [b7] loop end, u64 [b10] data, i32 [b8],
    /// [b9], [b20], [b21], i32 [26].
    pub const RATE: u64 = 0x7a;
    /// The (u64, u16) pairs of tags 152..155 (starting at `EXT`).
    pub const EXT: u64 = 0xa8;
    /// u16[n]: per channel the speaker azimuth (`sndgs + 0x2c8 + 8n`).
    pub const CHANAZ: u64 = 0xd0;
    /// The timbre's start in the bank: the key of the driver's timbre table.
    pub const KEY: u64 = 0xd8;
}

/// Reads one timbre from the tag stream at `*cursor` into the header, using defaults for missing
/// tags, and advances the cursor. Tags 0..37 keep their (value, data) pair. Tag 20 appends a
/// user-data entry. Tags 128..167 keep (i32 value, data), and 152..155 also keep the (data, u16
/// length) pairs at `EXT`. Tag 0xfe ends the timbre and returns 1 (more follow). The end of the
/// stream (0xff) returns 0. Then the per-channel speaker azimuths and the render flags are taken
/// from [b33] when [b12] left them 0.
/// The locals sit in a scratch block laid out so that the channel loop's out-of-bounds reads
/// land on the same locals. The loop reads its 4-entry offset array for up to 127 channels.
/// The 8 bytes and the `SNDTAGINFO` value in the scratch block start zeroed here, where they
/// would otherwise be uninitialised stack. The value is stored for a first tag longer than 4
/// bytes.
/// Bugs kept: more than 4 user-data entries overwrite the lengths and the fields after them.
/// More than 4 channels write their azimuths over `KEY` and past the header.
pub fn sndi_parsetimbre(m: &mut Mem, cursor: SndPtr, hdr: SndPtr) -> i32 {
    let f = m.alloc(0x4b0, "SNDI_parsetimbre frame");
    let at = |o: u64| f + 0x4b0 - o;
    let (l1208, info, bptr, bint, ptr, val) = (at(0x4b0), at(0x498), at(0x470), at(0x330), at(0x290), at(0x160));
    let v = |i: u64| val + 8 * i;
    let bi = |i: u64| bint + 4 * i;
    let c = m.r64(cursor);
    m.w64(info + taginfo::CURSOR, c);
    m.w64(hdr + ipatch::KEY, c);
    let mut rax = -8i64;
    while rax != 0 {
        m.memset((hdr.cast_signed() + 0xc8 + rax * 4).cast_unsigned(), 0, 16);
        m.w32((hdr.cast_signed() + 0xd0 + rax).cast_unsigned(), 0);
        rax += 4;
    }
    for (i, x) in [
        (1, 0),
        (2, 0x7f),
        (3, 0),
        (4, 0x7f),
        (6, 0),
        (7, 0x3c),
        (8, u64::MAX),
        (9, 1),
        (10, 0),
        (12, 0x40),
        (13, 0),
        (14, 0x7f),
    ] {
        m.w64(v(i), x);
    }
    for i in [19, 18, 17, 16, 15] {
        m.w64(v(i), 0);
    }
    m.w8(hdr + ipatch::NUSERDATA, 0);
    m.w64(v(23), 0);
    m.w64(v(25), SNDDEFAULTENVELOPE);
    m.w64(v(26), u64::MAX);
    m.w64(v(28), 0x7f);
    for i in (29..=36).rev() {
        m.w64(v(i), 0);
    }
    m.w64(v(37), 1);
    m.wi32(bi(0), 0);
    m.wi32(bi(2), 1);
    for (i, x) in [(4, 22050), (5, 0), (6, -1), (7, -1)] {
        m.wi32(bi(i), x);
    }
    m.w64(bi(8), 0);
    m.w64(bi(20), 0);
    m.memset(bi(28), 0, 16);
    m.wi32(bi(32), 10);
    m.wi32(bi(12), 0);
    m.wi32(bi(33), 0);

    let (mut p18, mut p23, mut p25, mut p29) = (0u64, 0u64, 0u64, 0u64);
    let mut ret = 0;
    if sndi_gettag(m, info) != 0 {
        loop {
            let tag = i64::from(m.ri32(info + taginfo::TAG));
            if tag <= 0x25 {
                let (x, d) = (m.r64(info + taginfo::VALUE), m.r64(info + taginfo::DATA));
                m.w64((val.cast_signed() + 8 * tag).cast_unsigned(), x);
                m.w64((ptr.cast_signed() + 8 * tag).cast_unsigned(), d);
                if tag == 0x14 {
                    let k = i64::from(m.ri8(hdr + ipatch::NUSERDATA));
                    m.w64((hdr.cast_signed() + 0x48 + 8 * k).cast_unsigned(), d);
                    let l = m.r32(info + taginfo::LEN);
                    m.w32((hdr.cast_signed() + 0x68 + 4 * k).cast_unsigned(), l);
                    m.w8(hdr + ipatch::NUSERDATA, (k.trunc::<u8>()).wrapping_add(1));
                }
            } else {
                let k = (tag.trunc::<i32>()).wrapping_sub(0x80);
                if k.cast_unsigned() <= 0x27 {
                    let k = k.wrap::<u64>();
                    m.w32(bint + 4 * k, m.r32(info + taginfo::VALUE));
                    let d = m.r64(info + taginfo::DATA);
                    m.w64(bptr + 8 * k, d);
                    let e = (tag.trunc::<i32>()).wrapping_add(-0x98).cast_unsigned();
                    if e <= 3 {
                        let (po, lo) = [(0xa8, 0xc8), (0xb0, 0xca), (0xb8, 0xcc), (0xc0, 0xce)][e as usize];
                        m.w64(hdr + po, d);
                        let l = m.r16(info + taginfo::LEN);
                        m.w16(hdr + lo, l);
                    }
                } else if tag == 0xfe {
                    ret = 1;
                    break;
                }
            }
            if sndi_gettag(m, info) == 0 {
                ret = 0;
                break;
            }
        }
        p18 = m.r64(ptr + 8 * 18);
        p23 = m.r64(ptr + 8 * 23);
        p25 = m.r64(ptr + 8 * 25);
        p29 = m.r64(ptr + 8 * 29);
    }
    for (o, i) in [
        (8, 1),
        (9, 2),
        (0xa, 3),
        (0xb, 4),
        (0xc, 6),
        (0xd, 7),
        (0xe, 8),
        (0xf, 9),
        (0x10, 10),
        (0x11, 12),
        (0x12, 13),
        (0x14, 14),
        (0x15, 15),
    ] {
        let x = m.r8(v(i));
        m.w8(hdr + o, x);
    }
    let x = m.r16(v(16));
    m.w16(hdr + 4, x);
    let x = m.r16(v(17));
    m.w16(hdr + 6, x);
    let x = p18.wrapping_add(m.r64(v(18)));
    m.w64(hdr + 0x20, x);
    let x = m.r8(v(19));
    m.w8(hdr + 0x16, x);
    let x = p23.wrapping_add(m.r64(v(23)));
    m.w64(hdr + 0x28, x);
    let x = p25.wrapping_add(m.r64(v(25)));
    m.w64(hdr + 0x30, x);
    let x = m.r32(v(26));
    m.w32(hdr + 0xa0, x);
    let x = m.r8(v(28));
    m.w8(hdr + 0x1a, x);
    let x = p29.wrapping_add(m.r64(v(29)));
    m.w64(hdr + 0x38, x);
    let x = m.r8(v(30));
    m.w8(hdr + 0x1b, x);
    let x = m.r8(v(31));
    m.w8(hdr + 0x1c, x);
    let x = m.r64(ptr + 8 * 32).wrapping_add(m.r64(v(32)));
    m.w64(hdr + 0x40, x);
    let x = m.r8(v(33));
    m.w8(hdr + 0x1d, x);
    let x = m.r16(v(34));
    m.w16(hdr + 0x78, x);
    let x = m.r8(v(35));
    m.w8(hdr + 0x1e, x);
    let x = m.r16(v(36));
    m.w16(hdr, x);
    let x = m.r8(v(37));
    m.w8(hdr + 0x1f, x);
    let x = m.r8(bi(0));
    m.w8(hdr + 2, x);
    let n = m.r8(bi(2));
    m.w8(hdr + 3, n);
    let x = m.r8(bi(32));
    m.w8(hdr + 0x13, x);
    let x = m.r16(bi(4));
    m.w16(hdr + 0x7a, x);
    for (o, i) in [(0x7c, 5), (0x80, 6), (0x84, 7)] {
        let x = m.r32(bi(i));
        m.w32(hdr + o, x);
    }
    let x = m.r16(bi(12));
    m.w16(hdr + 0x18, x);
    let flags = m.r32(bi(33));
    let x = m.r64(bptr + 8 * 10);
    m.w64(hdr + 0x88, x);
    for (o, i) in [(0x90, 8), (0x94, 9), (0x98, 20), (0x9c, 21)] {
        let x = m.r32(bi(i));
        m.w32(hdr + o, x);
    }
    m.memcpy(l1208, bi(28), 16);
    if (n.cast_signed()) > 0 {
        let same = ((m.r8(SNDGS + sndgs::NSPEAKERS) ^ 2) | (n ^ 2)) == 0;
        let az = (SNDGS + 0x2c8).wrapping_add((i64::from(n.cast_signed()) * 8).cast_unsigned());
        for i in 0..u64::from(n) {
            let d = if same {
                m.w32(l1208 + 4 * i, 0);
                0
            } else {
                m.r32(l1208 + 4 * i)
            };
            let x = u32::from(m.r16(az + 2 * i)).wrapping_add(d);
            m.w16(hdr + ipatch::CHANAZ + 2 * i, x.trunc::<u16>());
        }
    }
    if flags != 0 && m.r16(hdr + ipatch::RENDER) == 0 {
        let dx = flags & 3;
        let cx = dx | 0x20;
        let neg = (flags.trunc::<u8>().cast_signed()) < 0;
        m.w16(hdr + ipatch::RENDER, (if neg { cx } else { dx }).trunc::<u16>());
        if flags & 0x40 != 0 {
            m.w16(hdr + ipatch::RENDER, (if neg { cx } else { dx } | 0x40).trunc::<u16>());
        }
    }
    let c = m.r64(info + taginfo::CURSOR);
    m.w64(cursor, c);
    m.free(f);
    ret
}

#[cfg(test)]
mod tests;
