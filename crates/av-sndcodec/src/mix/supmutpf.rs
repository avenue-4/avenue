//! Unpacks the MUT data of a packet-streamed voice. A packet starts with a byte: non-zero starts a
//! new MUT stream (`initmut` on the rest), zero continues the current one with only the bit reader
//! restarted on the rest.
//!
//! The node holds: the process function; the current packet; its length in frames (written when the
//! packet is fetched); the packet player (an i32); the frames produced since the last call (an
//! i32); the position in the packet (a u16); the decoded samples left in the frame (a u16); the
//! talk state and its output; and the sample channel (a u8).

use super::sdecmut::{decodemut, initmut, utalk};
use super::{uip, with_local};
use crate::Snd;
use crate::cmn::spktctoh::sndpktplayi_voicetopackethandle;
use crate::cmn::spktplay::{sndpktplayi_freeframes, sndpktplayi_get};
use crate::mem::{IMAGE_BASE, SndPtr};
use crate::win::sdpktply::{snddrv_getmastervoice, snddrv_getsamplechan};
use framework::cast::*;

pub const UNPACKMTPF: u64 = IMAGE_BASE + 0x8e_f657;
pub const UNPACKMTPFINIT: u64 = IMAGE_BASE + 0x8e_f7d8;

/// Returns the frames of the last call to the player first, then `n` frames, a packet at a time, decoding MUT frames on demand.
/// When no packet is left, the rest is zeroed and the count produced is returned (0, with nothing zeroed, when nothing was produced), and the packet length is cleared.
pub fn sfilter_unpackmtpf(s: &mut Snd, node: SndPtr, n: u32, _inp: SndPtr, out: SndPtr, _x: i32) -> i32 {
    let done = s.ri32(node + 0x48);
    if done != 0 {
        let (pl, ch) = (s.ri32(node + 0x44), i32::from(s.r8(node + 0xd98)));
        sndpktplayi_freeframes(s, pl, ch, done);
        s.wi32(node + 0x48, 0);
    }
    let mut n = n.cast_signed();
    if n == 0 {
        return 0;
    }
    let mut out = out;
    let st = node + 0x50;
    loop {
        if s.ri32(node + 0x40) <= i32::from(s.r16(node + 0x4c)) {
            let (pl, ch) = (s.ri32(node + 0x44), i32::from(s.r8(node + 0xd98)));
            let p = with_local(s, 4, |m, l| sndpktplayi_get(m, pl, ch, node + 0x40, l));
            s.w64(node + 0x38, p);
            s.w16(node + 0x4c, 0);
            if p == 0 {
                let r = if s.ri32(node + 0x48) != 0 {
                    s.memset(out, 0, (n.cast_unsigned()).wrapping_shl(2) as usize);
                    s.ri32(node + 0x48)
                } else {
                    0
                };
                s.wi32(node + 0x40, 0);
                return r;
            }
            if s.r8(p) != 0 {
                s.w16(node + 0x4e, 0);
                initmut(s, p + 1, st);
            } else {
                let b = u32::from(s.r8(p + 1));
                s.w32(st + utalk::BITS, b);
                s.wi32(st + utalk::NBITS, 8);
                s.w64(st + utalk::PTR, p + 2);
            }
        }
        let mut avail = s.r16(node + 0x4e);
        if avail == 0 {
            decodemut(s, st);
            s.w16(node + 0x4e, 432);
            avail = 432;
        }
        let mut c = s.ri32(node + 0x40).wrapping_sub(i32::from(s.r16(node + 0x4c)));
        if n <= c {
            c = n;
        }
        let k = if c > i32::from(avail) { i32::from(avail) } else { c };
        let src = node + 0x6d4 + 4 * (432 - u64::from(avail));
        s.memcpy(out, src, i64::from(k.wrapping_mul(4)).wrap::<usize>());
        let pos = (k.cast_unsigned()).wrapping_add(s.r32(node + 0x4c)).trunc::<u16>();
        s.w16(node + 0x4c, pos);
        out = out.wrapping_add((i64::from(k) * 4).cast_unsigned());
        let left = i32::from(s.r16(node + 0x4e)).wrapping_sub(k);
        let r = s.ri32(node + 0x48).wrapping_add(k);
        n = n.wrapping_sub(k);
        s.w16(node + 0x4e, left.trunc::<u16>());
        s.wi32(node + 0x48, r);
        if n == 0 {
            return r;
        }
    }
}

/// Initialises the voice's packet player and sample channel with no packet loaded: one 8-byte store clears the packet-state field, and the two u16 fields are cleared.
pub fn sfilter_unpackmtpfinit(s: &mut Snd, node: SndPtr, p: SndPtr) {
    s.w64(node, UNPACKMTPF);
    let v = s.ri32(p + uip::VOICE);
    let mv = snddrv_getmastervoice(s, v);
    let pl = sndpktplayi_voicetopackethandle(s, mv);
    s.wi32(node + 0x44, pl);
    let v = s.ri32(p + uip::VOICE);
    let ch = snddrv_getsamplechan(s, v);
    s.w8(node + 0xd98, ch.trunc::<u8>());
    s.w64(node + 0x38, 0);
    s.w32(node + 0x40, 0);
    s.w64(node + 0x48, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::*;

    #[test]
    fn new_stream_continue_and_end() {
        let mut s = snd_mixer();
        let mut a = vec![1u8];
        a.extend(vec![0x33; 1500]);
        let mut b = vec![0u8];
        b.extend(vec![0x99; 1500]);
        let pk2 = player(&mut s, &[(a, 500), (b, 100)])[1];
        let (node, _) = init_node(&mut s, 0xda0, 0, 0, 0, sfilter_unpackmtpfinit);
        let out = s.alloc(4 * 700, "out");
        assert_eq!(sfilter_unpackmtpf(&mut s, node, 450, 0, out, 0), 450);
        assert_eq!((s.r16(node + 0x4c), s.r16(node + 0x4e)), (450, 414));
        let pk = s.r64(node + 0x38);
        assert!(s.r64(node + 0x50) > pk + 1, "the reader runs inside the packet");
        // 50 left of packet 1, then packet 2 (continuation: only the reader restarts).
        assert_eq!(sfilter_unpackmtpf(&mut s, node, 200, 0, out, 0), 150);
        assert_eq!(s.r64(node + 0x50 + utalk::PTR), pk2 + 2, "continuation: reader restarted, no frame decoded");
        assert_eq!(s.r32(out + 4 * 150), 0, "padded after the last packet");
        assert_eq!(s.ri32(node + 0x40), 0);
        assert_eq!(sfilter_unpackmtpf(&mut s, node, 5, 0, out, 0), 0);
    }
}
