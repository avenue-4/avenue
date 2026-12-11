//! The MUT unpacker for a sample in memory.
//! Node: a process function, the length in frames (u32), the frames done so far (u32), the decoded
//! samples left in the frame (i32), and the decoder state with its output.

use super::sdecmut::{decodemut, initmut};
use super::uip;
use crate::Snd;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use framework::cast::*;

pub const UNPACKMTF: u64 = IMAGE_BASE + 0x8e_f352;
pub const UNPACKMTFINIT: u64 = IMAGE_BASE + 0x8e_f464;
pub const UNPACKGETFRAMEMTF: u64 = IMAGE_BASE + 0x8e_f349;

/// Returns the number of frames decoded so far.
pub fn sfilter_unpackgetframemtf(m: &Mem, node: SndPtr) -> i32 {
    m.ri32(node + 0x3c)
}

/// Returns `-1` once decoding is finished. Otherwise fills `n` frames: first the remainder of the current decoded frame, then whole frames decoded on demand, with any part past the end of the data written as zeros. Returns 1.
pub fn sfilter_unpackmtf(s: &mut Snd, node: SndPtr, n: u32, _inp: SndPtr, out: SndPtr, _x: i32) -> i32 {
    let len = s.r32(node + 0x38);
    let pos = s.r32(node + 0x3c);
    if pos >= len {
        return -1;
    }
    let np = pos.wrapping_add(n);
    s.w32(node + 0x3c, np);
    let over = np.wrapping_sub(len).cast_signed();
    let z = if over >= 0 { over } else { 0 };
    let mut k = (n.cast_signed()).wrapping_sub(z);
    let mut out = out;
    if k != 0 {
        let left = s.ri32(node + 0x40);
        let c = if k <= left { k } else { left };
        let src = node + 0x6cc + 4 * u64::from(432u32.wrapping_sub(left.cast_unsigned()));
        s.memcpy(out, src, i64::from(c.wrapping_mul(4)).wrap::<usize>());
        out = out.wrapping_add((i64::from(c) * 4).cast_unsigned());
        let l = s.ri32(node + 0x40).wrapping_sub(c);
        s.wi32(node + 0x40, l);
        k = k.wrapping_sub(c);
        while k != 0 {
            decodemut(s, node + 0x48);
            s.wi32(node + 0x40, 432);
            let c = if k < 433 { k } else { 432 };
            s.memcpy(out, node + 0x6cc, i64::from(c.wrapping_mul(4)).wrap::<usize>());
            out = out.wrapping_add((i64::from(c) * 4).cast_unsigned());
            let l = s.ri32(node + 0x40).wrapping_sub(c);
            s.wi32(node + 0x40, l);
            k = k.wrapping_sub(c);
        }
    }
    if over > 0 {
        s.memset(out, 0, (u64::from(z.wrapping_sub(1).cast_unsigned()) * 4 + 4).wrap::<usize>());
    }
    1
}

/// Initializes the MUT decoder on the input data; no frame has been decoded yet.
pub fn sfilter_unpackmtfinit(s: &mut Snd, node: SndPtr, p: SndPtr) {
    s.w64(node, UNPACKMTF);
    let len = s.r32(p + uip::FRAMES);
    s.w32(node + 0x38, len);
    s.w32(node + 0x3c, 0);
    s.w64(p + uip::GETFRAME, UNPACKGETFRAMEMTF);
    let d = s.r64(p + uip::DATA);
    initmut(s, d, node + 0x48);
    s.w32(node + 0x40, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::*;

    #[test]
    fn decodes_on_demand_and_pads() {
        let mut s = snd_mixer();
        let data = s.alloc_bytes(vec![0x55; 2048], "mut");
        let (node, p) = init_node(&mut s, 0xd90, data, 500, 0, sfilter_unpackmtfinit);
        assert_eq!(s.r64(p + uip::GETFRAME), UNPACKGETFRAMEMTF);
        assert_eq!(s.ri32(node + 0x40), 0);
        let out = s.alloc(4 * 600, "out");
        assert_eq!(sfilter_unpackmtf(&mut s, node, 10, 0, out, 0), 1);
        assert_eq!(s.ri32(node + 0x40), 422);
        assert_eq!(s.r32(out + 36), s.r32(node + 0x6cc + 36));
        let first = s.bytes(node + 0x6cc, 1728).to_vec();
        // 490 left of 500: 422 from this frame, 68 of the next, then 10 zeros.
        assert_eq!(sfilter_unpackmtf(&mut s, node, 500, 0, out, 0), 1);
        assert_eq!(s.bytes(out, 422 * 4), &first[40..]);
        assert_eq!(s.r32(out + 4 * 422), s.r32(node + 0x6cc));
        assert!(s.bytes(out + 4 * 490, 40).iter().all(|&b| b == 0));
        assert_eq!(sfilter_unpackgetframemtf(&s, node), 510);
        assert_eq!(sfilter_unpackmtf(&mut s, node, 1, 0, out, 0), -1);
    }
}
