//! source/snd/dev/cmn/stagpat.c

use crate::Snd;
use crate::cmn::salloc::{sndvoicei_alloc, sndvoicei_free, sndvoicei_get};
use crate::cmn::sbadd::{sndbanki_userdatacallback, sndipatchheader_c1};
use crate::cmn::scalcfx::sndi_calcfxlevel;
use crate::cmn::sclcptch::isnd_calcpitch;
use crate::cmn::slib::isnd_calcvol;
use crate::cmn::sover::snd_over;
use crate::cmn::spantoaz::sndi_pantoazimuth;
use crate::cmn::srandom::isnd_random;
use crate::cmn::srender::sndi_validrendermode;
use crate::cmn::srrange::randrange;
use crate::cmn::sstop::snd_stop;
use crate::cmn::stpparse::{ipatch, sndi_parsetimbre};
use crate::globals::{FREEKEY, SNDGS, sndgs, voice};
use crate::mem::{Mem, SndPtr};
use crate::win::sdplay::sndplatform_playtimbre;
use crate::win::sdriver::sndplatform_getvoicerange;
use framework::cast::*;

/// Returns the next patch key after the static `freekey` (a u8, skipping 0) that no active voice (state != 0) currently holds. Each collision bumps the key and rescans from the first voice. The voice count is read once.
pub fn sndbanki_findfreekey(m: &mut Mem) -> i32 {
    let fk = m.r8(FREEKEY);
    let mut al = fk.wrapping_add(1);
    if al == 0 {
        al = fk.wrapping_add(2);
    }
    m.w8(FREEKEY, al);
    let n = i64::from(m.ri16(SNDGS + sndgs::NVOICES));
    if n <= 0 {
        return i32::from(al);
    }
    let vt = m.r64(SNDGS + sndgs::VOICES);
    'scan: loop {
        for i in 0..n.cast_unsigned() {
            let vp = vt + i * voice::SIZE;
            if m.r8(vp + voice::STATE) != 0 && m.r8(vp + voice::KEY) == al {
                let dl = al.wrapping_add(1);
                let dl = if dl == 0 {
                    al = al.wrapping_add(2);
                    al
                } else {
                    al = dl;
                    dl
                };
                m.w8(FREEKEY, dl);
                continue 'scan;
            }
        }
        return i32::from(al);
    }
}

/// Plays a timbre for each render mode it supports (checked by the render-mode validity test). For each mode it allocates voices from the platform's voice range and, on success, configures them from the timbre and the play options:
/// - pan, with its random range clamped to 0..127;
/// - detune the header's base detune + rnd + (root - key) * -100, plus a random range;
/// - volume `clamp(vol + rnd) * velocity / 127`;
/// - envelope, modulation tables and random start phases;
/// - pitch, bank/patch, loop points, channel azimuths, and dry/fx levels.
///   It then plays the voices through the platform. If playback fails, the voices are freed and the next mode is tried. Returns the voice handle, or -9 when no mode played.
///   Known quirks, kept as-is: the second random phase takes its remainder by an unsigned byte of the header, even though it is enabled by the byte after that. The first divides unsigned by a sign-extended signed byte of the header. A zero divisor or a zero envelope
///   length panics with a divide-by-zero.
#[allow(clippy::too_many_arguments)]
pub fn sndbanki_playtimbre(
    s: &mut Snd,
    bank_i: i32,
    patch_i: i32,
    bank: SndPtr,
    opts: SndPtr,
    hdr: SndPtr,
    key: i32,
    vel: i32,
    rnd: i32,
) -> i32 {
    // -0x54 mode iterator, -0x50 / -0x4c voice range, -0x30 the handle.
    let l = s.alloc(16, "SNDBANKI_playtimbre locals");
    let r = playtimbre(s, bank_i, patch_i, bank, opts, hdr, key, vel, rnd, l);
    s.free(l);
    r
}

#[allow(clippy::too_many_arguments)]
fn playtimbre(
    s: &mut Snd,
    bank_i: i32,
    patch_i: i32,
    bank: SndPtr,
    opts: SndPtr,
    hdr: SndPtr,
    key: i32,
    vel: i32,
    rnd: i32,
    l: SndPtr,
) -> i32 {
    let (it, lo, hi, handle) = (l, l + 4, l + 8, l + 0xc);
    s.wi32(handle, -9);
    let ovol = i32::from(s.ri8(opts));
    let o1 = s.r8(opts + 1);
    let o5 = s.r8(opts + 5);
    s.wi32(it, 0);
    let mut mode = sndi_validrendermode(s, it, hdr);
    if mode == 0 {
        return -9;
    }
    let vol1 = ovol.wrapping_shl(16);
    loop {
        sndplatform_getvoicerange(s, mode, lo, hi);
        let (n, pri, vlo, vhi) = (i32::from(s.ri8(hdr + 3)), i32::from(s.ri8(hdr + 0xc)), s.ri32(lo), s.ri32(hi));
        let v = sndvoicei_alloc(s, n, pri, handle, vlo, vhi);
        if v >= 0 {
            let vp = s
                .r64(SNDGS + sndgs::VOICES)
                .wrapping_add(i64::from(v).wrapping_mul(voice::SIZE.cast_signed()).cast_unsigned());
            let mut pan = i32::from(s.ri8(hdr + 0x11));
            let pr = i32::from(s.ri8(hdr + 0x12));
            if pr != 0 {
                let x = randrange(s, pr).wrapping_add(pan);
                pan = if x < 0 {
                    0
                } else if x >= 0x80 {
                    0x7f
                } else {
                    x
                };
            }
            let az = sndi_pantoazimuth(s, pan);
            s.w16(vp + 0x46, az.trunc::<u16>());
            let det = i32::from(s.r16(hdr + 4))
                .wrapping_add(rnd)
                .wrapping_add(i32::from(s.ri8(hdr + 0xd)).wrapping_sub(key).wrapping_mul(-100));
            s.w16(vp + 0x8c, det.trunc::<u16>());
            let dr = i32::from(s.ri16(hdr + 6));
            if dr != 0 {
                let r = randrange(s, dr);
                s.w16(vp + 0x8c, r.wrapping_add(det).trunc::<u16>());
            }
            s.memcpy(vp + 0x68, hdr + 0x20, 16);
            s.wi32(vp + 0x2c, 0);
            s.wi32(vp + 0x34, vol1);
            let mut vol = i32::from(s.ri8(hdr + 0x14));
            let vr = i32::from(s.ri8(hdr + 0x15));
            if vr != 0 {
                vol = vol.wrapping_add(randrange(s, vr));
            }
            let e = if vol <= 0 {
                0
            } else if vol < 0x80 {
                vol
            } else {
                0x7f
            };
            let e = e.wrapping_mul(vel);
            // `x / 127` by the compiler's multiply: high half of the signed 64-bit product,
            // added, then logical shifts (as compiled).
            let hi32 = (i64::from(e).wrapping_mul(-0x7efdfbf7i64).cast_unsigned() >> 32) as u32;
            let t = (e.cast_unsigned()).wrapping_add(hi32);
            s.w8(vp + 0x44, ((t >> 31).wrapping_add(t >> 6)) as u8);
            let x = i32::from(s.ri8(hdr + 0x10)).wrapping_mul(100);
            s.w16(vp + 0x8a, x.trunc::<u16>());
            s.w8(vp + 0x58, o1);
            let env = s.r64(hdr + ipatch::ENVELOPE);
            s.w64(vp + 0x60, env);
            let edx = i32::from(s.ri8(hdr + 0x1a)).wrapping_shl(16);
            s.wi32(vp + 0x3c, edx);
            s.w8(vp + 0x51, 0);
            let x = s.r8(hdr + 0xf);
            s.w8(vp + 0x50, x);
            let x = s.r8(hdr + 0xe);
            s.w8(vp + 0x52, x);
            let len = s.r32(env).min(0x7fffffff);
            s.w32(vp + 0x40, len);
            let num = s.r32(env + 4).wrapping_shl(16).wrapping_sub(edx.cast_unsigned()).cast_signed();
            s.wi32(vp + 0x38, num / len.cast_signed());
            s.memcpy(vp + 0x78, hdr + 0x38, 16);
            let x = s.r8(hdr + 0x1b);
            s.w8(vp + 0x59, x);
            let x = s.r8(hdr + 0x1d);
            s.w8(vp + 0x5a, x);
            let x = s.r16(hdr + 0x78);
            s.w16(vp + 0x88, x);
            let ph = if s.r8(hdr + 0x1c) != 0 {
                let r = isnd_random(s);
                (r % (i32::from(s.ri8(hdr + 0x1c)).cast_unsigned())).trunc::<u8>()
            } else {
                0
            };
            s.w8(vp + 0x5b, ph);
            let ph = if s.r8(hdr + 0x1e) != 0 {
                let r = isnd_random(s);
                (r % u32::from(s.r8(hdr + 0x1d))).trunc::<u8>()
            } else {
                0
            };
            s.w8(vp + 0x5c, ph);
            let x = s.r16(opts + 0xe);
            s.w16(vp + 0x5e, x);
            let x = s.r16(opts + 0xc);
            s.w16(vp + 0x90, x);
            s.w16(vp + 0x8e, 0);
            isnd_calcpitch(s, v);
            s.w16(vp + 0xe, bank_i.trunc::<u16>());
            s.w16(vp + 0xc, patch_i.trunc::<u16>());
            let x = s.r16(opts + 8).wrapping_add(s.r16(vp + 0x46));
            s.w16(vp + 0x18, x);
            let x = s.r16(opts + 0xa);
            s.w16(vp + 0x1a, x);
            let x = s.r32(hdr + 0x84);
            s.w32(vp + 0x14, x);
            let x = s.r32(hdr + 0x7c);
            s.w32(vp + 0x10, x);
            let x = s.r16(hdr + 0x7a);
            s.w16(vp + 0x1c, x);
            let x = s.r8(hdr + 0x13);
            s.w8(vp + 0x1e, x);
            let nch = s.ri8(hdr + 3);
            s.wi8(vp + 0x1f, nch);
            s.w16(vp + 0x20, mode.trunc::<u16>());
            if nch > 0 {
                for i in 0..nch.wrap::<u64>() {
                    let x = s.r16(hdr + ipatch::CHANAZ + 2 * i);
                    s.w16(vp + 0x48 + 2 * i, x);
                }
            }
            let x = s.r8(opts + 4);
            s.w8(vp + 0x53, x);
            let x = s.r8(hdr + 0x16);
            s.w8(vp + 0x54, x);
            s.w8(vp + 0x55, o5);
            sndi_calcfxlevel(s, 0, v);
            isnd_calcvol(s, v);
            let (a4, a5, a6, a7) = (
                i32::from(s.r16(opts + 0xe)),
                i32::from(s.r16(opts + 0x12)),
                i32::from(s.r16(opts + 0x14)),
                i32::from(s.r16(opts + 0x16)),
            );
            if sndplatform_playtimbre(s, hdr, bank, v, a4, a5, a6, a7) >= 0 {
                return s.ri32(handle);
            }
            if s.ri8(hdr + 3) > 0 {
                let base = (i64::from(v).wrapping_mul(voice::SIZE.cast_signed()).cast_unsigned()) | 4;
                let mut i = 0u64;
                loop {
                    let vt = s.r64(SNDGS + sndgs::VOICES);
                    let k = i32::from(s.ri16(vt.wrapping_add(base) + 2 * i));
                    sndvoicei_free(s, k);
                    i += 1;
                    if i.cast_signed() >= i64::from(s.ri8(hdr + 3)) {
                        break;
                    }
                }
            }
            s.wi32(handle, -9);
        }
        mode = sndi_validrendermode(s, it, hdr);
        if mode == 0 {
            break;
        }
    }
    s.ri32(handle)
}

/// Plays every timbre of the patch whose velocity (a signed byte of the options, within the patch's velocity range) and key (a signed byte of the options, within the patch's key range) ranges contain the given values. The patch's random detune, `randrange` of its signed 16-bit header value, is drawn once, at the first timbre. Sample data is resolved relative to `bank`, or to the patch when `bank` is null. Each played timbre's user data is passed to the callbacks (event 1). If
/// a timbre fails, those already started are stopped and its error is returned.
/// Among the voices still playing (those not yet over): a single voice gets key 0 and flag 0. Several voices share a fresh key, taken from [`sndbanki_findfreekey`] before parsing, with flag 0, and the last one gets flag 1. Returns the last handle, or -9 if none was played. Returns -8 for a null patch.
/// Handles are stored in a fixed-size array of 12 on the stack, so a 13th played timbre panics.
pub fn sndbanki_playpatch(s: &mut Snd, bank: SndPtr, patch: SndPtr, bank_i: i32, patch_i: i32, opts: SndPtr) -> i32 {
    let hdr = s.alloc(ipatch::SIZE.wrap::<usize>(), "SNDIPATCHHEADER");
    let cur = s.alloc(8, "patch cursor");
    s.w64(cur, patch);
    sndipatchheader_c1(s, hdr);
    let r = playpatch(s, bank, patch, bank_i, patch_i, opts, hdr, cur);
    s.free(cur);
    s.free(hdr);
    r
}

#[allow(clippy::too_many_arguments)]
fn playpatch(
    s: &mut Snd,
    bank: SndPtr,
    patch: SndPtr,
    bank_i: i32,
    patch_i: i32,
    opts: SndPtr,
    hdr: SndPtr,
    cur: SndPtr,
) -> i32 {
    if patch == 0 {
        return -8;
    }
    let base = if bank == 0 { patch } else { bank };
    let key = i32::from(s.ri8(opts + 2));
    let vel = i32::from(s.ri8(opts + 3));
    s.w64(cur, patch + 4);
    let mut last = -9i32;
    let mut rnd = 0i32;
    let fkey = sndbanki_findfreekey(s);
    let mut first = false;
    let mut h = [0i32; 12];
    let mut n = 0usize;
    loop {
        let more = sndi_parsetimbre(s, cur, hdr);
        if !first {
            let r = i32::from(s.ri16(hdr + ipatch::F0));
            first = true;
            if r != 0 {
                rnd = randrange(s, r);
            }
        }
        let r8 = |s: &Snd, o: u64| i32::from(s.ri8(hdr + o));
        if vel >= r8(s, 8) && vel <= r8(s, 9) && key >= r8(s, 0xa) && key <= r8(s, 0xb) {
            let r = sndbanki_playtimbre(s, bank_i, patch_i, base, opts, hdr, key, vel, rnd);
            if r < 0 {
                for &x in &h[..n] {
                    snd_stop(s, x);
                }
                return r;
            }
            last = r;
            assert!(n < 12, "SNDBANKI_playpatch: more than 12 timbres played (the original smashes its stack guard)");
            h[n] = r;
            n += 1;
            sndbanki_userdatacallback(s, hdr, 1);
        }
        if more == 0 {
            break;
        }
    }
    if n == 0 {
        return last;
    }
    let mut alive = 0usize;
    for i in 0..n {
        let x = h[i];
        if snd_over(s, x) == 0 {
            h[alive] = x;
            alive += 1;
        }
    }
    if alive == 0 {
        return last;
    }
    let vt = |s: &Snd, v: i32| {
        s.r64(SNDGS + sndgs::VOICES).wrapping_add(i64::from(v).wrapping_mul(voice::SIZE.cast_signed()).cast_unsigned())
    };
    let (vp, flag) = if alive == 1 {
        let v = sndvoicei_get(s, h[0]);
        if v < 0 {
            return last;
        }
        let vp = vt(s, v);
        s.w8(vp + voice::KEY, 0);
        (vp, 0)
    } else {
        let mut vp = 0;
        for &x in &h[..alive] {
            let v = sndvoicei_get(s, x);
            if v >= 0 {
                vp = vt(s, v);
                s.w8(vp + voice::KEY, fkey.trunc::<u8>());
                s.w8(vp + voice::F23, 0);
            }
        }
        (vp, 1)
    };
    s.w8(vp + voice::F23, flag);
    last
}

#[cfg(test)]
mod tests;
