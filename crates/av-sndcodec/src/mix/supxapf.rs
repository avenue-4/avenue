//! XA unpacker for a packet-streamed voice. A packet is the decoder history (two i16: the last sample, then the one before it) followed by the XA blocks.
//! Node fields: the process and restore callbacks, the decoder, the current packet, its length in frames (set when the packet is fetched), frames already consumed from it, the packet player, frames produced since the last call, and the sample channel.

use super::supxalf::dtor_d1;
use super::{uip, with_local};
use crate::Snd;
use crate::cmn::spktctoh::sndpktplayi_voicetopackethandle;
use crate::cmn::spktplay::{sndpktplayi_freeframes, sndpktplayi_get};
use crate::coda::eaxadecf::{ctor_c1, decode, feed, operator_delete, operator_new, set_state, xablk};
use crate::mem::{IMAGE_BASE, SndPtr};
use crate::win::sdpktply::{snddrv_getmastervoice, snddrv_getsamplechan};
use framework::cast::*;

pub const UNPACKXAPF: u64 = IMAGE_BASE + 0x8e_f830;
pub const UNPACKXAPFINIT: u64 = IMAGE_BASE + 0x8e_f9ab;
pub const UNPACKXAPFRESTORE: u64 = IMAGE_BASE + 0x8e_f961;

/// Returns the frames left over from the last call to the player first, then decodes `n` frames.
/// Whenever the decoder runs dry, takes the next packet: its history is loaded into the decoder state, then its blocks are fed in.
/// If no packet remains, zeroes the rest of the output when anything was produced, and returns the request.
pub fn sfilter_unpackxapf(s: &mut Snd, node: SndPtr, n: u32, _inp: SndPtr, out: SndPtr, _x: i32) -> i32 {
    let done = s.ri32(node + 0x54);
    if done != 0 {
        let (pl, ch) = (s.ri32(node + 0x50), i32::from(s.r8(node + 0x58)));
        sndpktplayi_freeframes(s, pl, ch, done);
        s.wi32(node + 0x54, 0);
    }
    let mut want = n.cast_signed();
    if want == 0 {
        return 0;
    }
    let mut out = out;
    let mut acc: i32 = 0;
    loop {
        let dec = s.r64(node + 0x38);
        let r = decode(s, dec, out, want);
        let v = s.ri32(node + 0x4c).wrapping_add(r);
        s.wi32(node + 0x4c, v);
        out = out.wrapping_add((i64::from(r) * 4).cast_unsigned());
        let v = s.ri32(node + 0x54).wrapping_add(r);
        s.wi32(node + 0x54, v);
        let total = r.wrapping_add(acc);
        let rem = want.wrapping_sub(r);
        if rem > 0 {
            let (pl, ch) = (s.ri32(node + 0x50), i32::from(s.r8(node + 0x58)));
            let p = with_local(s, 4, |m, l| sndpktplayi_get(m, pl, ch, node + 0x48, l));
            s.w64(node + 0x40, p);
            if p == 0 {
                if rem == 0 || s.ri32(node + 0x54) == 0 {
                    return total;
                }
                s.memset(out, 0, (rem.cast_unsigned()).wrapping_shl(2) as usize);
                return acc.wrapping_add(want);
            }
            let h = [i32::from(s.ri16(p)).to_f32_lossy(), i32::from(s.ri16(p + 2)).to_f32_lossy()];
            with_local(s, 8, |m, st| {
                m.wf32(st, h[0]);
                m.wf32(st + 4, h[1]);
                set_state(m, dec, st);
            });
            let dec = s.r64(node + 0x38);
            let blocks = s.r64(node + 0x40) + 4;
            s.w64(node + 0x40, blocks);
            s.wi32(node + 0x4c, 0);
            let len = s.ri32(node + 0x48);
            feed(s, dec, blocks, len.wrapping_mul(4), len);
        }
        if rem == 0 {
            return total;
        }
        acc = total;
        want = rem;
    }
}

/// Destroys and frees the decoder, if there is one.
pub fn sfilter_unpackxapfrestore(s: &mut Snd, node: SndPtr) {
    let d = s.r64(node + 0x38);
    if d == 0 {
        return;
    }
    dtor_d1(s, d);
    operator_delete(s, d);
}

/// Sets the voice's packet player and sample channel, starts with no packet, and creates a new 0xc0-byte decoder that has not been fed yet.
pub fn sfilter_unpackxapfinit(s: &mut Snd, node: SndPtr, p: SndPtr) {
    s.w64(node, UNPACKXAPF);
    s.w64(node + 8, UNPACKXAPFRESTORE);
    let v = s.ri32(p + uip::VOICE);
    let mv = snddrv_getmastervoice(s, v);
    let pl = sndpktplayi_voicetopackethandle(s, mv);
    s.wi32(node + 0x50, pl);
    let v = s.ri32(p + uip::VOICE);
    let ch = snddrv_getsamplechan(s, v);
    s.w8(node + 0x58, ch.trunc::<u8>());
    s.w64(node + 0x40, 0);
    let len = s.r32(p + uip::FRAMES);
    s.w32(node + 0x48, len);
    s.w32(node + 0x4c, 0);
    s.w32(node + 0x54, 0);
    let o = operator_new(s, xablk::SIZE);
    ctor_c1(s, o);
    s.w64(node + 0x38, o);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::*;

    #[test]
    fn packets_set_state_and_feed() {
        let mut s = snd_mixer();
        let mut a: Vec<u8> = [100i16, -50].iter().flat_map(|v| v.to_le_bytes()).collect();
        a.extend([0x1cu8].iter().chain([0x12u8; 14].iter()));
        let pk = player(&mut s, &[(a, 28)]);
        let (node, _) = init_node(&mut s, 0x60, 0, 0, 0, sfilter_unpackxapfinit);
        let dec = s.r64(node + 0x38);
        assert_eq!(s.ri32(dec + xablk::TODO), 0);
        let out = s.alloc(4 * 64, "out") + 8;
        // nothing fed: decode gives 0, takes the packet, then decodes it.
        assert_eq!(sfilter_unpackxapf(&mut s, node, 20, 0, out, 0), 20);
        // filter 1 (k0 0.9375, k1 0) from the packet's history (100, -50), shift 12, nibble 1.
        let t = s.rf32(crate::globals::XATABLEF + 12 * 64 + 4);
        assert_eq!(s.rf32(out), (0.9375f32 * 100.0 + t) + -50.0 * 0.0);
        assert_eq!(s.r64(node + 0x40), pk[0] + 4);
        assert_eq!((s.ri32(node + 0x4c), s.ri32(node + 0x54)), (20, 20));
        // 8 left, then no packet: zero padded, the request returned.
        assert_eq!(sfilter_unpackxapf(&mut s, node, 20, 0, out, 0), 20);
        assert!(s.bytes(out + 32, 48).iter().all(|&b| b == 0));
        assert_eq!(s.ri32(node + 0x54), 8, "the 8 leftovers produced");
        assert_eq!(sfilter_unpackxapf(&mut s, node, 20, 0, out, 0), 0, "nothing produced: no padding");
        sfilter_unpackxapfrestore(&mut s, node);
        assert!(!s.is_mapped(dec, 1));
    }
}
