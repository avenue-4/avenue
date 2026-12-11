//! source/snd/dev/cmn/sclcptch.c

use crate::globals::{SNDCENTS, voice, voice_ptr};
use crate::mem::Mem;
use framework::cast::*;

/// Converts a detune value in cents to a 4.12 fixed-point pitch factor. Whole octaves double or halve 4096; the remainder (`* 13981 >> 16`, in 1/256-octave steps, clamped at -255) indexes the cents table, scaling each entry by `(0x100 | cents[i]) * f >> 8`, or `>> 9` for negative steps.
pub fn isnd_detunetolinear(m: &Mem, cents: i32) -> i32 {
    let mut f: i32 = 4096;
    let mut c = cents;
    while c >= 1200 {
        f = f.wrapping_add(f);
        c -= 1200;
    }
    while c <= -1200 {
        f >>= 1;
        c += 1200;
    }
    let s = c.wrapping_mul(13981) >> 16;
    let s = if s > -256 { s } else { -255 };
    let i = if s >= 0 { s } else { s + 256 };
    let sh = ((s.cast_unsigned()) >> 31) | 8;
    let c = i32::from(m.r8(SNDCENTS.wrapping_add(i64::from(i).cast_unsigned())));
    (c | 0x100).wrapping_mul(f) >> sh
}

/// Recomputes the voice's cached linear pitch when it is 0, from the detune plus two modulations (`(table[i] - 64) * depth >> 6`). Then `pitch = linpitch * basepitch >> 12`.
pub fn isnd_calcpitch(m: &mut Mem, v: i32) {
    let p = voice_ptr(m, i64::from(v));
    let mut lin = m.r16(p + voice::LINPITCH);
    if lin == 0 {
        let mut c = i32::from(m.ri16(p + voice::DETUNE));
        let d = i32::from(m.ri16(p + voice::F8A));
        if d != 0 {
            let mut q = p + voice::F58;
            let tab = m.r64(p + voice::F70);
            if tab != 0 {
                q = tab.wrapping_add(i64::from(m.ri8(p + voice::F58)).cast_unsigned());
            }
            c = c.wrapping_add((i32::from(m.ri8(q)) - 64).wrapping_mul(d) >> 6);
        }
        let tab = m.r64(p + voice::F80);
        if tab != 0 {
            let x = i32::from(m.ri8(tab + u64::from(m.r8(p + voice::F5C)))) - 64;
            c = c.wrapping_add(i32::from(m.ri16(p + voice::F88)).wrapping_mul(x) >> 6);
        }
        lin = isnd_detunetolinear(m, c).trunc::<u16>();
        m.w16(p + voice::LINPITCH, lin);
    }
    let r = u32::from(lin).wrapping_mul(u32::from(m.r16(p + voice::BASEPITCH))) >> 12;
    m.w16(p + voice::PITCH, r.trunc::<u16>());
}

#[cfg(test)]
mod tests;
