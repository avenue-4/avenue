//! source/snd/dev/mix/smixer.c: the software mixer core. `_sndmix` (offsets in
//! [`crate::globals::sndmix`]) holds the parameters, the scratch buffers, one float bus per output
//! channel, the per channel output chain (optional master low-pass, then FT16) and the voices
//! (`SNDMIXVOICE`, offsets in [`crate::globals::mixvoice`]), each a filter chain (time stretch ->
//! unpacker) with dry gains per channel and one wet gain into the fx bus `_sndfx`.
//!
//! `_MIX_audio` renders in slices of at most 256 frames (`_MIX_audioslice`): residues of stopped
//! voices fade over 16 frames, each playing voice ramps its gains over 16 frames after a change
//! (`SNDMIXI_volramp`) and renders the rest of the slice, the fx add hook runs, and each channel bus
//! goes through its output chain.

use super::{
    call_filter, csize, sfft16, sfilter, sflpf, sinit8, sinit16, sinitut, sinitxa, smixc, stretch, sx87d16, with_local,
    with_local_snd,
};
use crate::Snd;
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free};
use crate::cmn::sserver::{sndsys_entercritical, sndsys_leavecritical};
use crate::coda::coda::{coda_set_delete, coda_set_new};
use crate::dispatch::{FILTER_RESTORE, FX_ADD, MIX_VOICE_END, UNPACK_INIT};
use crate::globals::{SNDFX, SNDGS, SNDMIX, mixvoice as mv, sndmix as sm};
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::mix::smixfx::{FXIDLE, mixadd};
use crate::sse::{addss, cvttss2si, mulss, subss};
use framework::cast::*;

pub const ADDR_SNDI_NEW: u64 = IMAGE_BASE + 0x8f_49a7;
pub const ADDR_SNDI_DELETE: u64 = IMAGE_BASE + 0x8f_49b1;
/// Address of the accumulate function that [`mix_reset`] installs.
pub const ADDR_MIXC: u64 = IMAGE_BASE + 0x8f_5583;
/// Address of the callback invoked when a voice ends, as passed by the start routine.
pub const ADDR_SNDVOICEI_FREE: u64 = IMAGE_BASE + 0x8e_70da;

/// Gain fractions `(16 - k)/17` for k = 0..15, used to fade a signal to zero across 16 frames.
/// The last entry, 1/17, is also the per-frame ramp step of the interpolating mix.
const TO0: [u32; 16] = [
    0x3f70f0f1, 0x3f61e1e2, 0x3f52d2d3, 0x3f43c3c4, 0x3f34b4b5, 0x3f25a5a6, 0x3f169697, 0x3f078788, 0x3ef0f0f1,
    0x3ed2d2d3, 0x3eb4b4b5, 0x3e969697, 0x3e70f0f1, 0x3e34b4b5, 0x3df0f0f1, 0x3d70f0f1,
];

fn voice(m: &Mem, v: i32) -> SndPtr {
    m.r64(SNDMIX + sm::VOICES).wrapping_add((i64::from(v).cast_unsigned()).wrapping_mul(mv::SIZE))
}

fn nch(m: &Mem) -> u64 {
    u64::from(m.r8(SNDMIX + sm::NCHANNELS))
}

/// Coda allocator installed by the mixer: returns `n` zeroed bytes from the sound memory pool.
pub fn sndi_new(s: &mut Snd, n: u64) -> SndPtr {
    sndmemi_allocz(s, n.trunc::<i32>())
}

/// Coda deallocator installed by the mixer: frees a block back to the sound memory pool.
pub fn sndi_delete(s: &mut Snd, p: SndPtr) {
    sndmemi_free(s, p);
}

/// Adds the residue `*r` into the 16 frames of `dst`, weighted by `(16 - k)/17` for frame k, so it fades out across the block.
/// Then clears `*r`.
pub fn mixi_interpolateto0(m: &mut Mem, r: SndPtr, dst: SndPtr) {
    for (k, c) in TO0.iter().enumerate() {
        let d = dst + 4 * k as u64;
        let v = addss(mulss(m.rf32(r), f32::from_bits(*c)), m.rf32(d));
        m.wf32(d, v);
    }
    m.wf32(r, 0.0);
}

/// Mixes 16 frames of `src` into `dst` with the gain ramping linearly from `from` to `to`.
/// The step is `(to - from)/17`, the gain for frame k is `from + (k+1)*step`, and `dst[k] = gain*src[k] + dst[k]`.
pub fn mixi_interpolatemix(m: &mut Mem, from: f32, to: f32, src: SndPtr, dst: SndPtr) {
    let step = mulss(subss(to, from), f32::from_bits(TO0[15]));
    for k in 0..16u64 {
        let ks = match k {
            0 => step,
            1 => addss(step, step),
            15 => mulss(step, 16.0),
            _ => mulss((k + 1).to_f32_lossy(), step),
        };
        let g = mulss(addss(ks, from), m.rf32(src + 4 * k));
        let v = addss(g, m.rf32(dst + 4 * k));
        m.wf32(dst + 4 * k, v);
    }
}

/// Sets the master low-pass: for `x < 1` (NaN excluded) each channel gets a low-pass node, created once with its input cleared and configured from the sample rate and `x`.
/// Otherwise the nodes are freed.
pub fn sndmix_setmasterlowpass(s: &mut Snd, x: f32) {
    with_local(s, 12, |s, p| {
        let mut i = 0u64;
        while i < nch(s) {
            let slot = SNDMIX + sm::MASTERLP + 8 * i;
            let mut node = s.r64(slot);
            if x < 1.0 {
                if node == 0 {
                    let n = sndmemi_allocz(s, 0x48);
                    s.w64(slot, n);
                    sflpf::sfilter_createlpfrc(s, n);
                    let n = s.r64(slot);
                    s.w64(n + 0x10, 0);
                    node = s.r64(slot);
                }
                let rate = i32::from(s.r16(SNDGS + 0x2a));
                s.wi32(p + 4, rate << 8);
                s.wi32(p, cvttss2si(mulss(rate.to_f32_lossy(), x)).wrapping_shl(7));
                s.wi32(p + 8, 256);
                sflpf::sfilter_modifylpfrc(s, node, p);
            } else if node != 0 {
                sndmemi_free(s, node);
                s.w64(slot, 0);
            }
            i += 1;
        }
    });
}

/// Renders 16 frames of the voice into the scratch buffer.
/// If the chain returns 0, the gains jump straight to their targets and 0 is returned.
/// Otherwise the last sample is kept, the wet gain ramps into the fx buffer (when reverb is on; a steady non-zero gain mixes flat through the accumulate hook), each channel's dry gain ramps into its bus likewise, and 16 is returned.
pub fn sndmixi_volramp(s: &mut Snd, v: SndPtr) -> i32 {
    let chain = s.r64(v + mv::CHAIN);
    let a = s.r64(SNDMIX + sm::SCRATCHA);
    let b = s.r64(SNDMIX + sm::SCRATCHB);
    if call_filter(s, chain, 16, a, b, 0) == 0 {
        let w = s.r32(v + mv::WETTARGET);
        s.w32(v + mv::WET, w);
        for c in 0..nch(s) {
            let t = s.r32(v + mv::DRYTARGET + 4 * c);
            s.w32(v + mv::DRY + 4 * c, t);
        }
        return 0;
    }
    let b = s.r64(SNDMIX + sm::SCRATCHB);
    let last = s.r32(b + 0x3c);
    s.w32(v + mv::LAST, last);
    if s.r8(SNDMIX + sm::FXMODE) != 0 {
        let (from, to) = (s.rf32(v + mv::WET), s.rf32(v + mv::WETTARGET));
        if from == to {
            if to != 0.0 {
                mixadd(s, 16, b, SNDFX, to);
            }
        } else {
            mixi_interpolatemix(s, from, to, b, SNDFX);
            let w = s.r32(v + mv::WETTARGET);
            s.w32(v + mv::WET, w);
        }
    }
    let mut c = 0u64;
    while c < nch(s) {
        let (from, to) = (s.rf32(v + mv::DRY + 4 * c), s.rf32(v + mv::DRYTARGET + 4 * c));
        let b = s.r64(SNDMIX + sm::SCRATCHB);
        let bus = s.r64(SNDMIX + sm::BUS + 8 * c);
        if from == to {
            if to != 0.0 {
                mixadd(s, 16, b, bus, to);
            }
        } else {
            mixi_interpolatemix(s, from, to, b, bus);
            let t = s.r32(v + mv::DRYTARGET + 4 * c);
            s.w32(v + mv::DRY + 4 * c, t);
        }
        c += 1;
    }
    16
}

/// Aligns a scratch pointer up to 32 bytes in steps of 4 (the `testb $0x1f` loops).
fn align32(mut p: SndPtr) -> SndPtr {
    while p & 0x1f != 0 {
        p += 4;
    }
    p
}

/// Installs the coda allocator and deallocator, sets reverb mode to 0, and copies the 16 parameter bytes (rate, voices, channels, interleave, voice-end callback).
/// Inside a critical section it allocates two 8380-byte scratch blocks (size plus 8, aligned up to 32), a 1024-byte planar output buffer, a 1088-byte bus per channel (aligned up to 32), and cleared voices of 0x70 bytes each.
/// It then sets up the unpack slots (8-bit, 16-bit, XA, MUT), calls [`mix_reset`], and for each channel creates the FT16 output node (order 0) as its output list and clears the bus's first 1024 bytes.
pub fn mix_create(s: &mut Snd, params: SndPtr) {
    coda_set_new(s, ADDR_SNDI_NEW);
    coda_set_delete(s, ADDR_SNDI_DELETE);
    s.w8(SNDMIX + sm::FXMODE, 0);
    s.memcpy(SNDMIX, params, 16);
    sndsys_entercritical(s);
    for i in 0..2u64 {
        let p = sndmemi_allocz(s, 0x20bc);
        s.w64(SNDMIX + sm::SCRATCHRAW + 8 * i, p);
        s.w64(SNDMIX + sm::SCRATCHA + 8 * i, align32(p.wrapping_add(8)));
    }
    if s.r8(SNDMIX + sm::INTERLEAVE) != 0 {
        let p = sndmemi_allocz(s, 0x400);
        s.w64(SNDMIX + sm::PLANAR, p);
    }
    let mut i = 0u64;
    while i < nch(s) {
        let p = sndmemi_allocz(s, 0x440);
        s.w64(SNDMIX + sm::BUSRAW + 8 * i, p);
        s.w64(SNDMIX + sm::BUS + 8 * i, align32(p));
        i += 1;
    }
    let nv = i32::from(s.r8(SNDMIX + sm::NVOICES));
    if nv != 0 {
        let p = sndmemi_allocz(s, nv * 0x70);
        s.w64(SNDMIX + sm::VOICES, p);
        let n = s.r8(SNDMIX + sm::NVOICES) as usize * 0x70;
        s.memset(p, 0, n);
    }
    sndsys_leavecritical(s);
    sinit8::mixi_initunpack8(s);
    sinit16::mixi_initunpack16(s);
    sinitxa::mixi_initunpackxa(s);
    sinitut::mixi_initunpackmt(s);
    mix_reset(s);
    let mut i = 0u64;
    while i < nch(s) {
        let list = SNDMIX + sm::OUTLIST + 8 * i;
        let ft = SNDMIX + sm::FT16 + 0x38 * i;
        s.w64(list, 0);
        sfft16::sfilter_ft16init(s, ft);
        s.w16(ft + 0x30, 0);
        sfilter::sfilter_add(s, list, ft);
        let bus = s.r64(SNDMIX + sm::BUS + 8 * i);
        s.memset(bus, 0, 0x400);
        i += 1;
    }
}

/// Installs the accumulate function and the 16-bit decoder, with a slice advance of 512 bytes, or `channels << 9` (u16) when interleaved.
pub fn mix_reset(s: &mut Snd) {
    s.w64(SNDMIX + sm::MIXFN, ADDR_MIXC);
    s.w64(SNDMIX + sm::DECODE16, sx87d16::DECODE16X87);
    s.w16(SNDMIX + sm::SLICEBYTES, 0x200);
    if s.r8(SNDMIX + sm::INTERLEAVE) == 0 {
        return;
    }
    let v = u32::from(s.r8(SNDMIX + sm::NCHANNELS)) << 9;
    s.w16(SNDMIX + sm::SLICEBYTES, v.trunc::<u16>());
}

/// Destroys the mixer: inside a critical section it frees and clears the planar buffer, voices, both scratch blocks and buses.
/// Then calls [`sndmix_setmasterlowpass`] with 2.0 to free the low-pass nodes.
pub fn mix_destroy(s: &mut Snd) {
    sndsys_entercritical(s);
    for off in [sm::PLANAR, sm::VOICES] {
        let p = s.r64(SNDMIX + off);
        if p != 0 {
            sndmemi_free(s, p);
            s.w64(SNDMIX + off, 0);
        }
    }
    for i in 0..2u64 {
        let p = s.r64(SNDMIX + sm::SCRATCHRAW + 8 * i);
        if p != 0 {
            sndmemi_free(s, p);
            s.w64(SNDMIX + sm::SCRATCHRAW + 8 * i, 0);
        }
    }
    let mut i = 0u64;
    while i < nch(s) {
        let p = s.r64(SNDMIX + sm::BUSRAW + 8 * i);
        if p != 0 {
            sndmemi_free(s, p);
            s.w64(SNDMIX + sm::BUSRAW + 8 * i, 0);
        }
        i += 1;
    }
    sndmix_setmasterlowpass(s, 2.0);
    sndsys_leavecritical(s);
}

/// Stores the resample quality `q` in the mixer state.
pub fn mix_setresamplequality(m: &mut Mem, q: u8) {
    m.w8(SNDMIX + sm::QUALITY, q);
}

/// Arguments for [`mix_playinit`], named after the sound filter setup that fills them.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlayInit {
    /// The mixer voice.
    pub voice: i32,
    /// Sample format: 9 8-bit pcm, 7/8 16-bit pcm, 10 XA, 4 MUT, 14/15/16/20/64 other slots,
    /// anything else 16-bit pcm through slot 0.
    pub codec: i32,
    /// 1 = sample in memory (looped when `a10 > 0`), 0 = packet-streamed.
    pub inmem: u32,
    pub data: SndPtr,
    pub a5: i32,
    /// Time stretch header (or 0).
    pub stretch: SndPtr,
    pub a7: i32,
    /// Length in frames.
    pub frames: i32,
    pub a9: i32,
    pub a10: i32,
    pub a11: u64,
    pub a12: u64,
    /// The port byte of the unpack node (the voice's channel in sarvinit).
    pub a13: i32,
}

/// Clears the voice's chain, unpack, stretch, and the fields `fields` and the range of fields from its unpack and stretch slots.
pub fn mix_playinit(s: &mut Snd, a: &PlayInit) {
    let v = voice(s, a.voice);
    for off in [0x30, 0x50, 0x48, 0x40, 0x68, 0x60] {
        s.w64(v + off, 0);
    }
    with_local_snd(s, 0x30, |s, l| {
        s.wi32(l + 0x1c, 1);
        s.w64(l + 0x28, 0);
        let mut slot = match a.codec {
            4 => 9,
            7 | 8 => 3,
            10 => 6,
            14 => 12,
            15 => 15,
            16 => 18,
            20 => 24,
            64 => 21,
            9 => {
                s.wi32(l + 0x1c, 0);
                0
            }
            _ => 0,
        };
        if a.inmem == 0 {
            slot += 2;
        } else if a.inmem == 1 {
            slot += i32::from(a.a10 > 0);
        }
        let chain = v + mv::CHAIN;
        let slot = i64::from(slot).cast_unsigned();
        let init = s.r64(SNDMIX + sm::UNPACKINIT + 8 * slot);
        if init != 0 {
            let size = s.ri32(SNDMIX + sm::UNPACKSIZE + 4 * slot);
            let node = sndmemi_allocz(s, size);
            s.w64(v + mv::UNPACK, node);
            s.w64(l, a.data);
            s.wi32(l + 0x8, a.a5);
            s.wi32(l + 0xc, a.a7);
            s.wi32(l + 0x10, a.frames);
            s.wi32(l + 0x14, a.a9);
            s.wi32(l + 0x18, a.a10);
            s.wi32(l + 0x20, a.voice);
            let g = i32::from(s.r8(SNDGS + 0x1b7));
            s.wi32(l + 0x24, g);
            s.w64(node + 8, 0);
            s.w16(node + 0x30, 0xf0);
            s.w8(node + 0x32, a.a13.trunc::<u8>());
            UNPACK_INIT.get(init)(s, node, l);
            let gf = s.r64(l + 0x28);
            s.w64(v + mv::GETFRAME, gf);
            let n = s.r64(v + mv::UNPACK);
            sfilter::sfilter_add(s, chain, n);
        }
        if a.stretch != 0 {
            let tv = if a.inmem == 0 { a.voice } else { -1 };
            let node = sndmemi_allocz(s, 0x1848);
            s.w64(v + mv::STRETCH, node);
            s.w64(node + 8, 0);
            s.w16(node + 0x30, 0xc8);
            stretch::sfilter_timestretchinit(s, node, a.stretch, tv);
            let n = s.r64(v + mv::STRETCH);
            sfilter::sfilter_add(s, chain, n);
        }
    });
    s.w8(v + mv::STATE, 1);
}

/// Starts playback: clears the last sample, applies no ramp, sets the gains to their targets, and sets state 2 (playing).
pub fn mix_play(m: &mut Mem, voice_: i32) {
    let v = voice(m, voice_);
    m.w32(v + mv::LAST, 0);
    m.w8(v + mv::RAMP, 0);
    let w = m.r32(v + mv::WETTARGET);
    m.w32(v + mv::WET, w);
    for c in 0..nch(m) {
        let t = m.r32(v + mv::DRYTARGET + 4 * c);
        m.w32(v + mv::DRY + 4 * c, t);
    }
    m.w8(v + mv::STATE, 2);
}

/// Stops voice `v`; also used as the voice-end callback.
pub fn mixi_stop(s: &mut Snd, v: i32) {
    mix_stop(s, v);
    let cb = s.r64(SNDMIX + sm::STOPCB);
    MIX_VOICE_END.get(cb)(s, v);
}

pub fn mix_stop(s: &mut Snd, voice_: i32) {
    let v = voice(s, voice_);
    let r = addss(mulss(s.rf32(v + mv::WET), s.rf32(v + mv::LAST)), s.rf32(SNDMIX + sm::FXRESIDUE));
    s.wf32(SNDMIX + sm::FXRESIDUE, r);
    for c in 0..nch(s) {
        let d = SNDMIX + sm::RESIDUE + 4 * c;
        let r = addss(mulss(s.rf32(v + mv::DRY + 4 * c), s.rf32(v + mv::LAST)), s.rf32(d));
        s.wf32(d, r);
    }
    let mut node = s.r64(v + mv::CHAIN);
    loop {
        let restore = s.r64(node + 8);
        if restore != 0 {
            FILTER_RESTORE.get(restore)(s, node);
            node = s.r64(v + mv::CHAIN);
        }
        let next = s.r64(node + 0x10);
        sndmemi_free(s, node);
        s.w64(v + mv::CHAIN, next);
        if next == 0 {
            break;
        }
        node = next;
    }
    s.w8(v + mv::STATE, 0);
}

/// Sets the target dry gain of channel `ch` for the voice; the change ramps in.
pub fn sndmix_setdrygain(m: &mut Mem, voice_: i32, ch: i32, g: f32) {
    let v = voice(m, voice_);
    m.wf32(v.wrapping_add(mv::DRYTARGET).wrapping_add((i64::from(ch).cast_unsigned()).wrapping_mul(4)), g);
    m.w8(v + mv::RAMP, 1);
}

/// Sets the target wet gain (index `k`, always 0 from current callers), multiplied by 1.5 when the reverb-block mode is 2; the change ramps in.
pub fn sndmix_setwetgain(m: &mut Mem, voice_: i32, k: i32, mut g: f32) {
    let k = i64::from(k).cast_unsigned();
    if m.r8((SNDMIX + sm::FXMODE).wrapping_add(k)) == 2 {
        g = mulss(g, 1.5);
    }
    let v = voice(m, voice_);
    m.wf32(v.wrapping_add(mv::WETTARGET).wrapping_add(k.wrapping_mul(4)), g);
    m.w8(v + mv::RAMP, 1);
}

/// Renders one slice of `n` (at most 256) frames into the 16-bit output buffers `outs[ch]`.
/// Fades the fx residue into the fx buffer (when reverb is on) and each channel's residue into its cleared bus.
/// For each playing voice: if its gain ramp is flagged, runs the ramp first (rendering 16 frames), then renders the rest of the slice through its chain into the scratch buffer.
/// A negative result stops the voice. A positive `r` keeps sample `r - 1` and adds `r` frames (after the ramp) to every bus with a non-zero target dry gain and, with reverb on and a non-zero target wet gain, to the fx buffer (resetting its idle counter).
/// Then runs the fx add hook and, per channel, passes the bus through the master low-pass (into the scratch buffer) when set, and writes the output list into `outs[ch]`.
/// The in-memory PCM unpacker returns 1, so such a voice adds only one frame per slice.
pub fn mix_audioslice(s: &mut Snd, outs: SndPtr, n: i32) {
    if s.r8(SNDMIX + sm::FXMODE) != 0 && s.rf32(SNDMIX + sm::FXRESIDUE) != 0.0 {
        mixi_interpolateto0(s, SNDMIX + sm::FXRESIDUE, SNDFX);
    }
    let mut c = 0u64;
    while c < nch(s) {
        let bus = s.r64(SNDMIX + sm::BUS + 8 * c);
        s.memset(bus, 0, csize(n.wrapping_mul(4)));
        if s.rf32(SNDMIX + sm::RESIDUE + 4 * c) != 0.0 {
            let bus = s.r64(SNDMIX + sm::BUS + 8 * c);
            mixi_interpolateto0(s, SNDMIX + sm::RESIDUE + 4 * c, bus);
        }
        c += 1;
    }
    let mut i = 0i32;
    while (i.cast_unsigned()) < u32::from(s.r8(SNDMIX + sm::NVOICES)) {
        let v = voice(s, i);
        if s.r8(v + mv::STATE) == 2 {
            let (ramp, left);
            if s.r8(v + mv::RAMP) != 0 {
                ramp = sndmixi_volramp(s, v);
                left = n.wrapping_sub(ramp);
                s.w8(v + mv::RAMP, 0);
            } else {
                ramp = 0;
                left = n;
            }
            if left != 0 {
                let chain = s.r64(v + mv::CHAIN);
                let a = s.r64(SNDMIX + sm::SCRATCHA);
                let b = s.r64(SNDMIX + sm::SCRATCHB);
                let r = call_filter(s, chain, left.cast_unsigned(), a, b, 0).cast_signed();
                if r < 0 {
                    mixi_stop(s, i);
                } else if r > 0 {
                    let b = s.r64(SNDMIX + sm::SCRATCHB);
                    let last = s.r32(b + 4 * u64::from((r - 1).cast_unsigned()));
                    s.w32(v + mv::LAST, last);
                    let off = (i64::from(ramp).cast_unsigned()).wrapping_mul(4);
                    let mut c = 0u64;
                    while c < nch(s) {
                        let g = s.rf32(v + mv::DRYTARGET + 4 * c);
                        if g != 0.0 {
                            let b = s.r64(SNDMIX + sm::SCRATCHB);
                            let bus = s.r64(SNDMIX + sm::BUS + 8 * c).wrapping_add(off);
                            mixadd(s, r, b, bus, g);
                        }
                        c += 1;
                    }
                    if s.r8(SNDMIX + sm::FXMODE) != 0 {
                        let g = s.rf32(v + mv::WETTARGET);
                        if g != 0.0 {
                            let b = s.r64(SNDMIX + sm::SCRATCHB);
                            mixadd(s, r, b, SNDFX.wrapping_add(off), g);
                            s.wi32(FXIDLE, 0);
                        }
                    }
                }
            }
        }
        i += 1;
    }
    let fx = s.r64(SNDMIX + sm::FXADD);
    if fx != 0 {
        FX_ADD.get(fx)(s, n);
    }
    let mut c = 0u64;
    while c < nch(s) {
        let lp = s.r64(SNDMIX + sm::MASTERLP + 8 * c);
        let bus = s.r64(SNDMIX + sm::BUS + 8 * c);
        let (head, inp) = if lp != 0 {
            let a = s.r64(SNDMIX + sm::SCRATCHA);
            call_filter(s, lp, n.cast_unsigned(), bus, a, 0);
            (s.r64(SNDMIX + sm::OUTLIST + 8 * c), s.r64(SNDMIX + sm::SCRATCHA))
        } else {
            (s.r64(SNDMIX + sm::OUTLIST + 8 * c), bus)
        };
        let out = s.r64(outs + 8 * c);
        call_filter(s, head, n.cast_unsigned(), inp, out, 0);
        c += 1;
    }
}

/// Renders `n` frames into `outs`, an array of 16-bit buffers with one per channel; a copy of `max(channels, 1)` pointers is taken.
/// Interleaved: renders slices of at most 256 frames into the planar buffer (channel 1 starting `n_slice` samples in) and interleaves them into `outs[0]`, advancing it by `n_slice << channels` bytes.
/// Otherwise renders slices of at most 256 frames straight into the buffers, advancing each by the slice byte count (512 bytes even for a short last slice).
pub fn mix_audio(s: &mut Snd, outs: SndPtr, n: i32) {
    with_local_snd(s, 0x20, |s, l88| {
        let ch = u32::from(s.r8(SNDMIX + sm::NCHANNELS));
        if ch != 0 {
            s.memcpy(l88, outs, 8 * ch.max(1) as usize);
        }
        if s.r8(SNDMIX + sm::INTERLEAVE) != 0 {
            let planar = s.r64(SNDMIX + sm::PLANAR);
            with_local_snd(s, 0x10, |s, l104| {
                s.w64(l104, planar);
                if n <= 0 {
                    return;
                }
                let mut out = s.r64(l88);
                let k = n.min(256);
                s.w64(l104 + 8, planar + 2 * k.wrap::<u64>());
                mix_audioslice(s, l104, k);
                super::sinterl::mixi_interleave(s, k, planar, out);
                let sh = u32::from(s.r8(SNDMIX + sm::NCHANNELS));
                out = out.wrapping_add(i64::from(k.wrapping_shl(sh)).cast_unsigned());
                if n >= 257 {
                    let mut r = n + 256;
                    loop {
                        let k = (r - 512).min(256);
                        let p = s.r64(SNDMIX + sm::PLANAR) + 2 * k.wrap::<u64>();
                        s.w64(l104 + 8, p);
                        mix_audioslice(s, l104, k);
                        super::sinterl::mixi_interleave(s, k, planar, out);
                        let sh = u32::from(s.r8(SNDMIX + sm::NCHANNELS));
                        out = out.wrapping_add(i64::from(k.wrapping_shl(sh)).cast_unsigned());
                        r -= 256;
                        if r <= 512 {
                            break;
                        }
                    }
                }
                s.w64(l88, out);
            });
            return;
        }
        let mut n = n;
        while n > 0 {
            mix_audioslice(s, l88, n.min(256));
            let ch = u64::from(s.r8(SNDMIX + sm::NCHANNELS));
            let adv = u64::from(s.r16(SNDMIX + sm::SLICEBYTES));
            for c in 0..ch {
                let p = s.r64(l88 + 8 * c).wrapping_add(adv);
                s.w64(l88 + 8 * c, p);
            }
            let more = n > 256;
            n -= 256;
            if !more {
                break;
            }
        }
    });
}

/// Registers the mixer's stored function pointers (`mix::register`).
pub(crate) fn register() {
    use crate::dispatch::{CODA_DELETE, CODA_NEW, MIX_ADD};
    CODA_NEW.register(ADDR_SNDI_NEW, sndi_new);
    CODA_DELETE.register(ADDR_SNDI_DELETE, sndi_delete);
    MIX_ADD.register(ADDR_MIXC, smixc::mixc);
    MIX_VOICE_END.register(ADDR_SNDVOICEI_FREE, |s, v| crate::cmn::salloc::sndvoicei_free(s, v));
}

#[cfg(test)]
mod tests;
