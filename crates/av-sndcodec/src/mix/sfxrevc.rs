//! The reverb set-up. Two kinds of fx header, told apart by their type:
//! - any type but 10: up to three stages of all-pass/low-pass delay blocks in the delay buffer (the
//!   three stage counts come first, then the low-pass damping, then one 4-byte record per block:
//!   u16 delay in ms read big-endian and byte-swapped, s8 gain, s8 damping), run by the fx-add
//!   routine;
//! - type 10 (the filter fx header, a fixed header followed by records): an SFILTER graph per
//!   output channel count (big-endian u32 module counts at 8 + 4k and connection counts at 0x20 +
//!   4k for k = channels - 1, then for each k its module records (type, output slot, big-endian
//!   params; sizes in the module size table) and 12-byte connection records), run by the modular
//!   fx-add routine.

use super::{csize, sfamplf, sfbpffir8, sfecho, sfhpffir8, sflpf, sflpffir8, sfmixer, sfreson, sfsplit, sfsrc, smixfx};
use crate::Snd;
use crate::cmn::sgetdata::sndi_getb;
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free};
use crate::dispatch::FILTER_RESTORE;
use crate::globals::*;
use crate::mem::{Mem, SndPtr};
use crate::mix::sfilter::sfilter_connect;
use crate::sse::{divss, mulss, subss};
use framework::cast::*;

/// `remap(a, b, c)` returns the phead slot for output `c` of a structure with `a` outputs mixed down to `b` channels, read from `_mapchannel[a - 1][b - 1][c - 1]` (u8).
pub fn remap(m: &Mem, a: i32, b: i32, c: i32) -> i32 {
    let i = i64::from(a.wrapping_sub(1)) * 36 + i64::from(b.wrapping_sub(1)) * 6 + i64::from(c) - 1;
    i32::from(m.r8(MAPCHANNEL.wrapping_add(i.cast_unsigned())))
}

/// Restores and frees every node of `_pfilterlist`, following the pointer at offset 8 of each node. The count is re-read from the header of `_lastoutputchannels`.
/// Then frees the list, clears `_phead[0..6]` (the 7th entry is left as is) and frees it. Finally clears `_modlist`, `_conlist`, the two cursors and `_SNDMIXfxv2inited`.
pub fn sndmixi_restorefx2(s: &mut Snd) {
    let hi = s.r64(PHEADERINFO);
    let last = i64::from(s.ri32(LASTOUTPUTCHANNELS));
    let n = sndi_getb(s, hi.wrapping_add((4 + 4 * last).cast_unsigned()), 4).trunc::<i32>();
    for i in 0..n.max(0).wrap::<u64>() {
        let mut node = s.r64(s.r64(PFILTERLIST) + 8 * i);
        let restore = s.r64(node + 8);
        if restore != 0 {
            FILTER_RESTORE.get(restore)(s, node);
            node = s.r64(s.r64(PFILTERLIST) + 8 * i);
        }
        if node != 0 {
            sndmemi_free(s, node);
            let l = s.r64(PFILTERLIST);
            s.w64(l + 8 * i, 0);
        }
    }
    let l = s.r64(PFILTERLIST);
    if l != 0 {
        sndmemi_free(s, l);
        s.w64(PFILTERLIST, 0);
    }
    let mut ph = s.r64(PHEAD);
    for k in 0..6 {
        if s.r64(ph + 8 * k) != 0 {
            s.w64(ph + 8 * k, 0);
            ph = s.r64(PHEAD);
        }
    }
    if ph != 0 {
        sndmemi_free(s, ph);
        s.w64(PHEAD, 0);
    }
    s.w64(MODLIST, 0);
    s.w64(CONLIST, 0);
    s.w64(PCONHEAD, 0);
    s.w64(PLISTHEAD, 0);
    s.w32(SNDMIXFXV2INITED, 0);
}

/// Builds the fx graph of the structure chosen by `sndmixi_initfx2`. `_pheaderinfo` is set to `_filehead`, and `_phead` becomes seven cleared pointers. The cursors are taken from `_modlist` and `_conlist`.
/// For each of the structure's modules, a node of `_filtersizetable[type]` bytes is allocated and built by the type's create and modify functions. They use the record's big-endian, sign-extended params and `rate << 8`; types above 9 get the bare block. The node is stored at `_phead[remap(..)]` when its slot byte is set.
/// Then every connection record (u32 from, u32 to, u8 out, u8 in) is passed to the connect routine.
pub fn sndmixi_initfx(s: &mut Snd, rate: i32) {
    s.w64(PHEADERINFO, FILEHEAD);
    let ph = sndmemi_allocz(s, 0x38);
    s.w64(PHEAD, ph);
    for off in [0x30, 0x28, 0x20, 0x18, 0x10, 0x08, 0x00] {
        s.w64(ph + off, 0);
    }
    let v = i64::from(s.ri32(VALIDSTRUCTOUTPUTS));
    let ml = s.r64(MODLIST);
    s.w64(PLISTHEAD, ml);
    let cl = s.r64(CONLIST);
    s.w64(PCONHEAD, cl);
    let hi = s.r64(PHEADERINFO);
    let vm1 = v.wrapping_sub(1);
    let cnt = sndi_getb(s, hi.wrapping_add((4 + 4 * v).cast_unsigned()), 4).trunc::<i32>();
    let list = sndmemi_allocz(s, cnt.wrapping_mul(8));
    s.w64(PFILTERLIST, list);
    // The 16-byte params block on the stack (-0x40), cleared for every module (`movaps`).
    let p = s.alloc(16, "initfx params");
    if cnt > 0 {
        let mut r = s.r64(PLISTHEAD);
        let rate8 = rate.wrapping_shl(8);
        for i in 0..u64::from(cnt.cast_unsigned()) {
            let t = u64::from(s.r8(r));
            let size = s.ri32(FILTERSIZETABLE + 4 * t);
            let node = sndmemi_allocz(s, size);
            let l = s.r64(PFILTERLIST);
            s.w64(l + 8 * i, node);
            s.memset(p, 0, 16);
            let g = |m: &Mem, off: u64| sndi_getb(m, r + off, 2).trunc::<i32>();
            let node = s.r64(s.r64(PFILTERLIST) + 8 * i);
            match t {
                0 => {
                    sfsrc::sfilter_createsource(s, node);
                }
                1 => {
                    let a = g(s, 4).wrapping_shl(8);
                    s.wi32(p, a);
                    s.wi32(p + 4, rate8);
                    let b = g(s, 6);
                    s.wi32(p + 8, b);
                    sflpf::sfilter_createlpfrc(s, node);
                    sflpf::sfilter_modifylpfrc(s, node, p);
                }
                2 | 3 => {
                    let a = g(s, 2).wrapping_shl(8);
                    s.wi32(p, a);
                    s.wi32(p + 4, rate8);
                    if t == 2 {
                        sflpffir8::sfilter_createlpffir8(s, node);
                        sflpffir8::sfilter_modifylpffir8(s, node, p);
                    } else {
                        sfhpffir8::sfilter_createhpffir8(s, node);
                        sfhpffir8::sfilter_modifyhpffir8(s, node, p);
                    }
                }
                4 => {
                    let a = g(s, 4).wrapping_shl(8);
                    s.wi32(p, a);
                    let b = g(s, 6).wrapping_shl(8);
                    s.wi32(p + 4, b);
                    s.wi32(p + 8, rate8);
                    sfbpffir8::sfilter_createbpffir8(s, node);
                    sfbpffir8::sfilter_modifybpffir8(s, node, p);
                }
                5 => {
                    let a = g(s, 2).wrapping_shl(8);
                    s.wi32(p, a);
                    s.wi32(p + 4, rate8);
                    let b = g(s, 4).wrapping_shl(8);
                    s.wi32(p + 8, b);
                    let c = g(s, 6);
                    s.wi32(p + 12, c);
                    sfreson::sfilter_createreson(s, node);
                    sfreson::sfilter_modifyreson(s, node, p);
                }
                6 => {
                    let a = g(s, 2);
                    s.wi32(p, a);
                    sfamplf::sfilter_createamplf(s, node);
                    sfamplf::sfilter_modifyamplf(s, node, p);
                }
                7 => {
                    let a = g(s, 2);
                    s.wi32(p, a);
                    s.wi32(p + 4, rate8);
                    let b = g(s, 4).wrapping_shl(8);
                    s.wi32(p + 8, b);
                    sfecho::sfilter_createecho(s, node);
                    sfecho::sfilter_modifyecho(s, node, p);
                }
                8 => {
                    sfmixer::sfilter_createmix(s, node);
                }
                9 => {
                    sfsplit::sfilter_createsplit(s, node);
                }
                _ => {}
            }
            let slot = i32::from(s.r8(r + 1));
            if slot != 0 {
                let node = s.r64(s.r64(PFILTERLIST) + 8 * i);
                let ph = s.r64(PHEAD);
                let idx = remap(s, s.ri32(VALIDSTRUCTOUTPUTS), i32::from(s.r8(SNDMIX + sndmix::NCHANNELS)), slot);
                s.w64(ph + 8 * idx.wrap::<u64>(), node);
            }
            let step = i64::from(s.ri32(FILTERMODSIZETABLE + 4 * u64::from(s.r8(r))));
            r = r.wrapping_add(step.cast_unsigned());
        }
    }
    s.free(p);
    let mut c = s.r64(PCONHEAD);
    let ncon =
        |m: &Mem| sndi_getb(m, m.r64(PHEADERINFO).wrapping_add((0x20 + 4 * vm1).cast_unsigned()), 4).trunc::<i32>();
    if ncon(s) <= 0 {
        return;
    }
    let mut k = 0i32;
    loop {
        let from = s.r64(s.r64(PFILTERLIST).wrapping_add(sndi_getb(s, c, 4).wrapping_mul(8)));
        let to = s.r64(s.r64(PFILTERLIST).wrapping_add(sndi_getb(s, c + 4, 4).wrapping_mul(8)));
        let (o, i) = (i32::from(s.r8(c + 8)), i32::from(s.r8(c + 9)));
        sfilter_connect(s, from, to, o, i);
        k += 1;
        let n = ncon(s);
        c += 12;
        if k >= n {
            break;
        }
    }
}

/// Sets `_SNDMIXfxv2inited` to 1 and copies the 0x38-byte header into `_filehead`.
/// It picks the structure for the mixer's channel count: the first count going down from it whose module count is non-zero. It keeps reading below the header when none is non-zero.
/// The chosen structure is stored in `_validstructoutputs` and `_lastoutputchannels`. The records of the smaller structures are walked to find its modules (`_modlist`), then past them to its connections (`_conlist`). Finally `sndmixi_initfx(rate)` runs.
pub fn sndmixi_initfx2(s: &mut Snd, rate: i32, hdr: SndPtr) {
    s.w32(SNDMIXFXV2INITED, 1);
    s.memcpy(FILEHEAD, hdr, 0x38);
    let ch = i32::from(s.r8(SNDMIX + sndmix::NCHANNELS));
    let mut k = ch;
    let mut at = FILEHEAD.wrapping_add((4 + 4 * i64::from(k)).cast_unsigned());

    let valid = if sndi_getb(s, at, 4) != 0 {
        k -= 1;
        ch
    } else {
        loop {
            let v = sndi_getb(s, at, 4);
            k = k.wrapping_sub(1);
            at = at.wrapping_sub(4);
            if v != 0 {
                break;
            }
        }
        k + 1
    };
    let mut r = hdr + 0x38;
    s.wi32(VALIDSTRUCTOUTPUTS, valid);
    s.wi32(LASTOUTPUTCHANNELS, valid);
    let size = |m: &Mem, r: SndPtr| i64::from(m.ri32(FILTERMODSIZETABLE + 4 * u64::from(m.r8(r)))).cast_unsigned();
    if k > 0 {
        for j in 0..u64::from(k.cast_unsigned()) {
            let n = sndi_getb(s, FILEHEAD + 8 + 4 * j, 4).trunc::<i32>();
            for _ in 0..n.max(0) {
                r = r.wrapping_add(size(s, r));
            }
            let c = sndi_getb(s, FILEHEAD + 0x20 + 4 * j, 4);
            r = r.wrapping_add(c.wrapping_mul(12));
        }
    }
    s.w64(MODLIST, r);
    let n = sndi_getb(s, FILEHEAD.wrapping_add((8 + 4 * i64::from(k)).cast_unsigned()), 4).trunc::<i32>();
    for _ in 0..n.max(0) {
        r = r.wrapping_add(size(s, r));
    }
    s.w64(CONLIST, r);
    sndmixi_initfx(s, rate);
}

/// Returns the root of a perfect square, otherwise the floor of the root. It counts up with wrapping squares.
pub fn cheapsqrt(a: i32) -> i32 {
    let mut r = 0i32;
    if a == 0 {
        return 0;
    }
    let mut sq = 0i32;
    loop {
        if sq > a {
            return r - 1;
        }
        r = r.wrapping_add(1);
        sq = r.wrapping_mul(r);
        if sq == a {
            return r;
        }
    }
}

/// Returns the first prime >= `max(rate*ms/1000, 3)` (C int arithmetic), found by trial division up to `cheapsqrt`.
pub fn findprime(rate: i32, ms: i32) -> i32 {
    let q = rate.wrapping_mul(ms) / 1000;
    let mut v = if q > 2 { q } else { 3 };
    'next: loop {
        let root = cheapsqrt(v);
        // Unlike the original game, this does not hang: the original spins forever here (a jump to
        // itself); this is only reachable once `v` wrapped negative.
        assert!(root > 0, "findprime: the original spins forever at {v}");
        let mut i = 1;
        loop {
            let d = i + 1;
            if v % d == 0 {
                v = v.wrapping_add(1);
                continue 'next;
            }
            if root == i {
                return v;
            }
            if d <= root {
                i = d;
            } else {
                i = 1;
            }
        }
    }
}

/// Sets up reverb. A type-10 header goes to `sndmixi_initfx2` with the modlapi add hook (mode 1).
/// Any other type sets up the `_sndfb` blocks stage by stage. The count is at byte 4 plus the stage, and records start at offset 8. The fx add hook is used only for type 0. The generic fx init then runs (mode 2).
/// Per block: low-pass `lpfb = d/127 * damp` and `lpin = damp * (1 - d/127)`, with `damp = (byte7 + 100)/350`. Gain is `g = gain/127`, and `-g` is also stored with the sign bit flipped. A cleared line buffer of `findprime(rate, delay)` floats is allocated, its length is stored in LEN and RPOS, WPOS is set to 0, and the low-pass state is set to 0 (offsets in [`crate::globals::sndfb`]).
pub fn mix_initreverb(s: &mut Snd, rate: i32, hdr: SndPtr) {
    mix_restorereverb(s);
    s.w64(SNDMIX + sndmix::FXINIT, smixfx::ADDR_FXINIT);
    let ty = s.r8(hdr + 2);

    let mode = if ty == 10 {
        sndmixi_initfx2(s, rate, hdr);
        s.w64(SNDMIX + sndmix::FXADD, smixfx::ADDR_MODLAPIFXADD);
        1
    } else {
        if ty == 0 {
            s.w64(SNDMIX + sndmix::FXADD, smixfx::ADDR_FXADD);
        }
        let mut first: i32 = 0;
        for k in 0..3u64 {
            let c = i32::from(s.r8(hdr + 4 + k));
            s.wi32(SNDFXNUMMODULES + 4 * k, c);
            if c == 0 {
                continue;
            }
            let mut rec = hdr.wrapping_add(8 + 4 * i64::from(first).cast_unsigned());
            let mut fb = SNDFB.wrapping_add((i64::from(first).cast_unsigned()).wrapping_mul(sndfb::SIZE));
            let mut j = 0i32;
            loop {
                let d = divss(i32::from(s.ri8(rec + 3)).to_f32_lossy(), 127.0);
                let one_d = subss(1.0, d);
                let damp = divss((i32::from(s.r8(hdr + 7)) + 100).to_f32_lossy(), 350.0);
                s.wf32(fb + sndfb::LPFB, mulss(d, damp));
                s.wf32(fb + sndfb::LPIN, mulss(damp, one_d));
                let g = divss(i32::from(s.ri8(rec + 2)).to_f32_lossy(), 127.0);
                s.wf32(fb + sndfb::G, g);
                s.w32(fb + sndfb::NEGG, g.to_bits() ^ 0x8000_0000);
                let ms = osswapint16(sndi_getb(s, rec, 2).trunc::<u16>());
                let len = findprime(rate, i32::from(ms));
                let bytes = len.wrapping_mul(4);
                let line = sndmemi_allocz(s, bytes);
                s.w64(fb + sndfb::BUF, line);
                s.memset(line, 0, csize(bytes));
                s.wi32(fb + sndfb::LEN, len);
                s.wi32(fb + sndfb::RPOS, len);
                s.wi32(fb + sndfb::WPOS, 0);
                s.wi32(fb + sndfb::LP, 0);
                j += 1;
                rec += 4;
                fb += sndfb::SIZE;
                if j >= s.ri32(SNDFXNUMMODULES + 4 * k) {
                    break;
                }
            }
            first += j;
        }
        smixfx::sndmixi_fxinit(s, hdr);
        2
    };
    s.w8(SNDMIX + sndmix::FXMODE, mode);
}

/// Clears the fx add and init hooks. Restores the fx graph via `sndmixi_restorefx2` when it is up, frees the 11 `_sndfb` lines, and sets mode 0.
pub fn mix_restorereverb(s: &mut Snd) {
    s.w64(SNDMIX + sndmix::FXADD, 0);
    s.w64(SNDMIX + sndmix::FXINIT, 0);
    if s.ri32(SNDMIXFXV2INITED) != 0 {
        sndmixi_restorefx2(s);
    }
    for i in 0..sndfb::COUNT {
        let a = SNDFB + i * sndfb::SIZE + sndfb::BUF;
        let b = s.r64(a);
        if b != 0 {
            sndmemi_free(s, b);
            s.w64(a, 0);
        }
    }
    s.w8(SNDMIX + sndmix::FXMODE, 0);
}

/// Swaps the two bytes of a u16 by rotating it left by 8 bits.
pub fn osswapint16(v: u16) -> u16 {
    v.rotate_left(8)
}

#[cfg(test)]
pub(crate) mod tests;
