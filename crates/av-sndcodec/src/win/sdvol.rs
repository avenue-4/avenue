//! source/snd/dev/win/sdvol.c

use crate::Snd;
use crate::globals::{DSVOLTAB, SNDDRV, SNDGS, drvvoice as dv, snddrv, sndgs, voice_ptr};
use crate::mac::vcall;
use crate::mix::smixer::sndmix_setdrygain;
use crate::sse::mulss;
use framework::cast::*;

/// Sets the volume of a voice. A `DirectSound` voice (bit 2 of its flags clear) sets its buffer volume
/// to the volume table entry for the signed index byte (sign-extended).
/// A software voice sets, for each of its mixer voices (listed in the voice's mixer table, with a count of
/// them) and each speaker, the dry gain: speaker gain (i16 from the mixer voice's driver state) *
/// (the signed secondary byte * the signed index byte * 1.8921513e-9).
pub fn sndplatform_setvol(s: &mut Snd, voice_index: i32) {
    let v = voice_ptr(s, i64::from(voice_index));
    let drv = |s: &Snd, i: i64| s.r64(SNDDRV + snddrv::VOICES).wrapping_add((i.cast_unsigned()).wrapping_mul(dv::SIZE));
    if s.r16(v + 0x20) & 4 == 0 {
        let node = s.r64(drv(s, i64::from(voice_index)) + dv::VOLARG);
        let buf = s.r64(node + 0x58);
        let k = i64::from(s.ri8(v + 0x45)).cast_unsigned();
        let vol = i32::from(s.ri16(DSVOLTAB.wrapping_add(k.wrapping_mul(2))));
        vcall::set_volume(s, buf, vol);
        return;
    }
    let mut al = s.r8(v + 0x1f);
    if al == 0 {
        return;
    }
    let g = mulss(mulss(f32::from(s.ri8(v + 0x53)), f32::from(s.ri8(v + 0x45))), f32::from_bits(0x31020714));
    let mut i = 0u64;
    loop {
        if s.r8(SNDGS + sndgs::NSPEAKERS) != 0 {
            let mv = i32::from(s.ri16(v + 4 + 2 * i));
            let st = drv(s, i64::from(mv));
            let d = mulss(f32::from(s.ri16(st)), g);
            sndmix_setdrygain(s, mv, 0, d);
            let mut ch = 1u64;
            while ch < u64::from(s.r8(SNDGS + sndgs::NSPEAKERS)) {
                let mv = i32::from(s.ri16(v + 4 + 2 * i));
                let d = mulss(f32::from(s.ri16(st + 2 * ch)), g);
                sndmix_setdrygain(s, mv, ch.trunc::<i32>(), d);
                ch += 1;
            }
            al = s.r8(v + 0x1f);
        }
        i += 1;
        if i >= u64::from(al) {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
