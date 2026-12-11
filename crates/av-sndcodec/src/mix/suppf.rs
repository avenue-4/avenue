//! Unpacker for the PCM data of a packet-streamed voice. It reads 8-bit or 16-bit frames from the
//! voice's packet player.
//!
//! Holds the current frame's data and its length, the read position within that frame, the packet
//! player the frames come from, the number of frames produced since the last call, a flag for
//! 16-bit samples, and the sample channel.

use super::supf::decode16;
use super::sx87d8::decode8x87;
use super::{uip, with_local};
use crate::Snd;
use crate::cmn::spktctoh::sndpktplayi_voicetopackethandle;
use crate::cmn::spktplay::{sndpktplayi_freeframes, sndpktplayi_get};
use crate::mem::{IMAGE_BASE, SndPtr};
use crate::win::sdpktply::{snddrv_getmastervoice, snddrv_getsamplechan};
use framework::cast::*;

pub const UNPACKPF: u64 = IMAGE_BASE + 0x8e_f4f6;
pub const UNPACKPFINIT: u64 = IMAGE_BASE + 0x8e_f5fd;

/// Returns the frames the packet player produced on its last call first.
/// Then fills `n` frames, taking the next packet whenever the current one is used up. With no packet left, returns 0 if nothing was produced; otherwise zeroes the remainder and returns the count produced.
pub fn sfilter_unpackpf(s: &mut Snd, node: SndPtr, n: u32, _inp: SndPtr, out: SndPtr, _x: i32) -> i32 {
    let done = s.ri32(node + 0x4c);
    if done != 0 {
        let (pl, ch) = (s.ri32(node + 0x48), i32::from(s.r8(node + 0x51)));
        sndpktplayi_freeframes(s, pl, ch, done);
        s.wi32(node + 0x4c, 0);
    }
    let mut n = n.cast_signed();
    let mut out = out;
    if n == 0 {
        return 0;
    }
    let mut r;
    loop {
        let mut pos = s.ri32(node + 0x44);
        let mut len = s.ri32(node + 0x40);
        if pos >= len {
            let (pl, ch) = (s.ri32(node + 0x48), i32::from(s.r8(node + 0x51)));
            let (p, size) = with_local(s, 8, |m, l| {
                let p = sndpktplayi_get(m, pl, ch, l, l + 4);
                (p, m.ri32(l))
            });
            s.w64(node + 0x38, p);
            if p == 0 {
                if s.ri32(node + 0x4c) == 0 {
                    return 0;
                }
                s.memset(out, 0, (n.cast_unsigned()).wrapping_shl(2) as usize);
                return s.ri32(node + 0x4c);
            }
            s.wi32(node + 0x44, 0);
            len = size;
            s.wi32(node + 0x40, len);
            pos = 0;
        }
        let mut c = len.wrapping_sub(pos);
        if n <= c {
            c = n;
        }
        let data = s.r64(node + 0x38);
        if s.r8(node + 0x50) != 0 {
            decode16(s, c, data.wrapping_add(i64::from(pos.wrapping_mul(2)).cast_unsigned()), out);
        } else {
            decode8x87(s, c, data.wrapping_add(i64::from(pos).cast_unsigned()), out);
        }
        let p2 = s.ri32(node + 0x44).wrapping_add(c);
        s.wi32(node + 0x44, p2);
        out = out.wrapping_add((i64::from(c) * 4).cast_unsigned());
        r = s.ri32(node + 0x4c).wrapping_add(c);
        n = n.wrapping_sub(c);
        s.wi32(node + 0x4c, r);
        if n == 0 {
            break;
        }
    }
    r
}

/// Sets the voice's packet player and sample channel, with length -1 and position 0 (set by a single 8-byte store) so the first call takes a packet.
pub fn sfilter_unpackpfinit(s: &mut Snd, node: SndPtr, p: SndPtr) {
    s.w64(node, UNPACKPF);
    let v = s.ri32(p + uip::VOICE);
    let mv = snddrv_getmastervoice(s, v);
    let pl = sndpktplayi_voicetopackethandle(s, mv);
    s.wi32(node + 0x48, pl);
    let v = s.ri32(p + uip::VOICE);
    let ch = snddrv_getsamplechan(s, v);
    s.w8(node + 0x51, ch.trunc::<u8>());
    s.w64(node + 0x38, 0);
    s.w64(node + 0x40, 0xffff_ffff);
    let f = s.r8(p + uip::IS16);
    s.w8(node + 0x50, f);
    s.wi32(node + 0x4c, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::*;

    #[test]
    fn streams_packets_then_pads_after_the_last() {
        let mut s = snd_mixer();
        player(&mut s, &[(vec![1, 2, 3], 3), (vec![4], 1)]);
        let (node, _) = init_node(&mut s, 0x58, 0, 0, 0, sfilter_unpackpfinit);
        assert_eq!((s.ri32(node + 0x48), s.r8(node + 0x51), s.ri32(node + 0x40)), (0, 0, -1));
        let out = s.alloc(64, "out");
        assert_eq!(sfilter_unpackpf(&mut s, node, 2, 0, out, 0), 2);
        assert_eq!((s.rf32(out), s.rf32(out + 4)), (256.0, 512.0));
        assert_eq!(sfilter_unpackpf(&mut s, node, 3, 0, out, 0), 2, "1 + 1 then no packet: padded");
        assert_eq!((s.rf32(out), s.rf32(out + 4), s.r32(out + 8)), (768.0, 1024.0, 0));
        assert_eq!(sfilter_unpackpf(&mut s, node, 3, 0, out, 0), 0, "nothing produced");
        assert_eq!(sfilter_unpackpf(&mut s, node, 0, 0, out, 0), 0);
    }
}
