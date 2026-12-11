//! Unpacker node for an XA sample held in memory. Layout: process fn at offset 0, restore fn at 8, the decoder at 0x38, the data at 0x40, an i32 length in frames at 0x48, and an i32 count of frames done at 0x4c. The node is 0x50 bytes.

use super::supxalf::dtor_d1;
use super::uip;
use crate::Snd;
use crate::coda::eaxadecf::{ctor_c1, decode, feed, operator_delete, operator_new, xablk};
use crate::mem::{IMAGE_BASE, Mem, SndPtr};

pub const UNPACKXAF: u64 = IMAGE_BASE + 0x8f_2670;
pub const UNPACKXAFINIT: u64 = IMAGE_BASE + 0x8f_272b;
pub const UNPACKXAFRESTORE: u64 = IMAGE_BASE + 0x8f_26e1;
pub const UNPACKGETFRAMEXAF: u64 = IMAGE_BASE + 0x8f_26d8;

/// Returns `-1` once done. Otherwise produces `n` frames from the decoder, filling any shortfall with zeros. Returns the count the decoder produced when it supplied all of them, otherwise `n`.
pub fn sfilter_unpackxaf(s: &mut Snd, node: SndPtr, n: u32, _inp: SndPtr, out: SndPtr, _x: i32) -> i32 {
    let n = n.cast_signed();
    if s.ri32(node + 0x4c) >= s.ri32(node + 0x48) {
        return -1;
    }
    let dec = s.r64(node + 0x38);
    let r = decode(s, dec, out, n);
    let d = s.ri32(node + 0x4c).wrapping_add(r);
    s.wi32(node + 0x4c, d);
    let o = out.wrapping_add((i64::from(r) * 4).cast_unsigned());
    if r >= n {
        return r;
    }
    s.memset(o, 0, (n.wrapping_sub(r).cast_unsigned()).wrapping_shl(2) as usize);
    n
}

/// Returns the number of frames done.
pub fn sfilter_unpackgetframexaf(m: &Mem, node: SndPtr) -> i32 {
    m.ri32(node + 0x4c)
}

/// Destroys and frees the decoder if there is one.
pub fn sfilter_unpackxafrestore(s: &mut Snd, node: SndPtr) {
    let d = s.r64(node + 0x38);
    if d == 0 {
        return;
    }
    dtor_d1(s, d);
    operator_delete(s, d);
}

/// Creates a new decoder of 0xc0 bytes, fed with the whole sample: `4 * frames` bytes, `frames` samples.
pub fn sfilter_unpackxafinit(s: &mut Snd, node: SndPtr, p: SndPtr) {
    s.w64(node, UNPACKXAF);
    s.w64(node + 8, UNPACKXAFRESTORE);
    let d = s.r64(p + uip::DATA);
    s.w64(node + 0x40, d);
    let len = s.r32(p + uip::FRAMES);
    s.w32(node + 0x48, len);
    s.w32(node + 0x4c, 0);
    let o = operator_new(s, xablk::SIZE);
    ctor_c1(s, o);
    s.w64(node + 0x38, o);
    s.w64(p + uip::GETFRAME, UNPACKGETFRAMEXAF);
    let d = s.r64(node + 0x40);
    let len = s.ri32(node + 0x48);
    feed(s, o, d, len.wrapping_mul(4), len);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::*;

    #[test]
    fn decodes_pads_and_frees() {
        let mut s = snd_mixer();
        let data = s.alloc_bytes(
            vec![0x2c, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee],
            "xa",
        );
        let (node, p) = init_node(&mut s, 0x50, data, 20, 0, sfilter_unpackxafinit);
        assert_eq!(s.r64(p + uip::GETFRAME), UNPACKGETFRAMEXAF);
        let dec = s.r64(node + 0x38);
        assert_eq!((s.r64(dec), s.ri32(dec + 0xc), s.ri32(dec + 0x10)), (crate::coda::eaxadecf::DECODEXAC, 20, 80));
        let out = s.alloc(4 * 40, "out") + 8;
        assert_eq!(sfilter_unpackxaf(&mut s, node, 30, 0, out, 0), 30);
        assert_eq!(sfilter_unpackgetframexaf(&s, node), 20);
        assert!(s.bytes(out + 80, 40).iter().all(|&b| b == 0));
        assert_eq!(sfilter_unpackxaf(&mut s, node, 1, 0, out, 0), -1);
        sfilter_unpackxafrestore(&mut s, node);
        assert!(!s.is_mapped(dec, 1), "freed through CODADelete");
        s.w64(node + 0x38, 0);
        sfilter_unpackxafrestore(&mut s, node);
    }
}
