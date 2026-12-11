//! Processes the fx bus (`_sndfx`) that the mixer runs once per slice through its add hook:
//! the reverb blocks, or the SFILTER graph of a type-10 header.

use super::{call_filter, csize, sfsrc, sfxrev};
use crate::Snd;
use crate::cmn::sgetdata::sndi_getb;
use crate::dispatch::MIX_ADD;
use crate::globals::*;
use crate::mem::{IMAGE_BASE, SndPtr};
use framework::cast::*;

pub const ADDR_FXINIT: u64 = IMAGE_BASE + 0x8f_3d3c;
pub const ADDR_MODLAPIFXADD: u64 = IMAGE_BASE + 0x8f_3daa;
pub const ADDR_FXADD: u64 = IMAGE_BASE + 0x8f_3f8e;
/// The idle counter: the add functions run while it is at most 2998, and the mixer clears it
/// whenever a voice feeds the bus.
pub const FXIDLE: SndPtr = SNDFX + 0xc00;

/// The mixer's accumulate hook, looked up from the mixer state and called with the frame count,
/// source, destination and gain.
pub(crate) fn mixadd(s: &mut Snd, n: i32, src: SndPtr, dst: SndPtr, gain: f32) {
    let f = MIX_ADD.get(s.r64(SNDMIX + sndmix::MIXFN));
    f(s, n, src, dst, gain);
}

/// Initialises the effects state: sets the idle counter to 3000 before clearing, then clears the first 256 floats of the effects buffer `_sndfx`. For a type-10 header, the filter index is the number of module records before the first SOURCE (type 0) record in the plist head.
/// Known quirk: the walk advances by `_filtermodsizetable[type] * 20` bytes (pointer arithmetic on a 20-byte struct), so it is only correct when the SOURCE record comes first.
pub fn sndmixi_fxinit(s: &mut Snd, hdr: SndPtr) {
    s.wi32(FXIDLE, 3000);
    s.memset(SNDFX, 0, 0x400);
    if s.r8(hdr + 2) != 10 {
        return;
    }
    let mut p = s.r64(PLISTHEAD);
    s.wi32(FXFILTERINDEX, 0);
    let mut t = s.r8(p);
    if t == 0 {
        return;
    }
    let mut c = 0i32;
    while t != 0 {
        let size = i64::from(s.ri32(FILTERMODSIZETABLE + 4 * u64::from(t)));
        p = p.wrapping_add((size * 20).cast_unsigned());
        c += 1;
        t = s.r8(p);
    }
    s.wi32(FXFILTERINDEX, c);
}

/// While the idle counter (post-incremented) is at most 2998: if the structure has modules, points the graph's SOURCE at `_sndfx`. Then, for each mixer channel not yet fed whose head port `ch + 1` exists, renders that output (`n` frames into the "b" scratch buffer, port `ch + 1`), adds it to the channel's bus and to every channel listed for it in the table copy, marking each as fed.
/// Finally clears `n` floats of `_sndfx`.
pub fn sndmixi_modlapifxadd(s: &mut Snd, n: i32) {
    // The binary's int[6] stack local (only 24 bytes are cleared); a `_tablecopyto` entry above 5
    // would write past it there and panics here (the table holds -1..5).
    let mut fed = [0i32; 6];
    let c = s.ri32(FXIDLE);
    s.wi32(FXIDLE, c.wrapping_add(1));
    if c > 2998 {
        return;
    }
    let a = s.r64(SNDMIX + sndmix::SCRATCHA);
    let b = s.r64(SNDMIX + sndmix::SCRATCHB);
    let hi = s.r64(PHEADERINFO);
    let v = i64::from(s.ri32(VALIDSTRUCTOUTPUTS));
    if sndi_getb(s, hi.wrapping_add((4 + 4 * v).cast_unsigned()), 4).trunc::<i32>() != 0 {
        let src =
            s.r64(s.r64(PFILTERLIST).wrapping_add((i64::from(s.ri32(FXFILTERINDEX)).cast_unsigned()).wrapping_mul(8)));
        sfsrc::sfilter_initsource(s, src, SNDFX);
        let mut al = s.r8(SNDMIX + sndmix::NCHANNELS);
        if al != 0 {
            let mut ch: u64 = 0;
            loop {
                let next = ch + 1;
                if fed[ch.wrap::<usize>()] == 0 {
                    let node = s.r64(s.r64(PHEAD) + 8 + 8 * ch);
                    if node != 0 {
                        call_filter(s, node, n.cast_unsigned(), a, b, next.trunc::<i32>());
                        let bus = s.r64(SNDMIX + sndmix::BUS + 8 * ch);
                        mixadd(s, n, b, bus, 1.0);
                        fed[ch.wrap::<usize>()] = 1;
                        let f5 = s.r8(SNDMIX + sndmix::NCHANNELS);
                        al = f5;
                        if f5 != 0 {
                            let v = i64::from(s.ri32(VALIDSTRUCTOUTPUTS));
                            let base = TABLECOPYTO.wrapping_add(
                                (v * 216 + i64::from(f5) * 36 + ch.cast_signed() * 6 - 0xfc).cast_unsigned(),
                            );
                            let mut k = 0u64;
                            loop {
                                let to = i64::from(s.ri8(base + k));
                                if to >= 0 {
                                    let bus = s.r64(SNDMIX + sndmix::BUS + 8 * to.cast_unsigned());
                                    mixadd(s, n, b, bus, 1.0);
                                    fed[to.wrap::<usize>()] = 1;
                                    al = s.r8(SNDMIX + sndmix::NCHANNELS);
                                }
                                k += 1;
                                if k.trunc::<i32>() >= i32::from(al) {
                                    break;
                                }
                            }
                        }
                    }
                }
                if next >= u64::from(al) {
                    break;
                }
                ch = next;
            }
        }
    }
    s.memset(SNDFX, 0, csize(n.wrapping_shl(2)));
}

/// While the idle counter (post-incremented) is at most 2998, runs the feedback blocks stage by stage over `n` frames. Each block is processed in pieces that end where its write or read position runs out, then the position resets to the length.
/// Buffers: stage 0 works in place on `_sndfx`. Stage 1's first block reads the current input (`_sndfx`) into the stage 1 buffer and the rest work there. Stage 2's first block reads `_sndfx` into the stage 2 buffer and the rest work there.
/// Output: channel 5 is skipped. Odd channels get the stage 1 buffer when stage 1 has blocks, the others get the stage 2 buffer when stage 2 has blocks, otherwise `_sndfx`. Finally `n` floats of `_sndfx` are cleared.
/// Note: the stage numbers used for the output selection are as written in the code, which does not match the buffers they select.
pub fn sndmixi_fxadd(s: &mut Snd, n: i32) {
    let c = s.ri32(FXIDLE);
    s.wi32(FXIDLE, c.wrapping_add(1));
    if c > 2998 {
        return;
    }
    let (mut cur_in, mut cur_out) = (SNDFX, SNDFX);
    let mut blk: i64 = 0;
    for stage in 0..3u64 {
        let mut count = s.ri32(SNDFXNUMMODULES + 4 * stage);
        if count <= 0 {
            continue;
        }
        let mut j = 0i32;
        loop {
            let (inp, out) = match (stage, j) {
                (2, 0) => (SNDFX, SNDFX + 0x800),
                (1, 0) => (cur_in, SNDFX + 0x400),
                (2, 1) => {
                    cur_in = SNDFX + 0x800;
                    (cur_in, cur_out)
                }
                (1, 1) => {
                    cur_in = SNDFX + 0x400;
                    (cur_in, cur_out)
                }
                _ => (cur_in, cur_out),
            };
            if n > 0 {
                run_block(s, SNDFB.wrapping_add((blk.cast_unsigned()).wrapping_mul(sndfb::SIZE)), n, inp, out);
                count = s.ri32(SNDFXNUMMODULES + 4 * stage);
            }
            blk += 1;
            j += 1;
            cur_out = out;
            cur_in = inp;
            if j >= count {
                break;
            }
        }
    }
    let mut ch = 0u64;
    while ch < u64::from(s.r8(SNDMIX + sndmix::NCHANNELS)) {
        if ch != 5 {
            let bus = s.r64(SNDMIX + sndmix::BUS + 8 * ch);
            let src = if ch & 1 != 0 && s.ri32(SNDFXNUMMODULES + 4) != 0 {
                SNDFX + 0x800
            } else if s.ri32(SNDFXNUMMODULES + 8) != 0 {
                SNDFX + 0x400
            } else {
                SNDFX
            };
            mixadd(s, n, src, bus, 1.0);
        }
        ch += 1;
    }
    s.memset(SNDFX, 0, csize(n.wrapping_shl(2)));
}

/// Inner loop processing one block of [`sndmixi_fxadd`].
fn run_block(s: &mut Snd, fb: SndPtr, n: i32, inp: SndPtr, out: SndPtr) {
    let mut left = n;
    let mut w = s.ri32(fb + sndfb::WPOS);
    loop {
        if w <= 0 {
            w = s.ri32(fb + sndfb::LEN);
            s.wi32(fb + sndfb::WPOS, w);
        }
        let mut k = s.ri32(fb + sndfb::RPOS);
        if k <= 0 {
            k = s.ri32(fb + sndfb::LEN);
            s.wi32(fb + sndfb::RPOS, k);
        }
        if w > left {
            w = left;
        }
        if k > w {
            k = w;
        }
        let off = (i64::from(n.wrapping_sub(left)).cast_unsigned()).wrapping_mul(4);
        sfxrev::mixi_reverbblock(s, fb, k, inp.wrapping_add(off), out.wrapping_add(off));
        w = s.ri32(fb + sndfb::WPOS).wrapping_sub(k);
        s.wi32(fb + sndfb::WPOS, w);
        let r = s.ri32(fb + sndfb::RPOS).wrapping_sub(k);
        s.wi32(fb + sndfb::RPOS, r);
        left = left.wrapping_sub(k);
        if left <= 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
