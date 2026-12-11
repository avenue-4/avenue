//! source/snd/dev/cmn/slib.c

use crate::globals::{SNDGS, sndgs, voice, voice_ptr};
use crate::mem::Mem;
use framework::cast::*;

/// Computes voice `v`'s output volume as `patchvol * (vol1 >> 16) * ((vol2 >> 16) * mastervol) / 2048383` (computed in i32, then truncated to i8).
/// The result is scaled by the modulation table (`* t[f5b] / 127`) and mapped through the volume curve, indexed by the signed volume.
pub fn isnd_calcvol(m: &mut Mem, v: i32) {
    let p = voice_ptr(m, i64::from(v));
    let pv = i32::from(m.ri8(p + voice::PATCHVOL));
    let a = (m.ri32(p + voice::VOL1) >> 16).wrapping_mul(pv);
    let b = i32::from(m.ri8(SNDGS + sndgs::MASTERVOL)).wrapping_mul(m.ri32(p + voice::VOL2) >> 16);
    let mut out = (b.wrapping_mul(a) / 2048383).trunc::<i8>();
    m.wi8(p + voice::CALCVOL, out);
    let t = m.r64(p + voice::F78);
    if t != 0 {
        let x = i32::from(m.ri8(t + u64::from(m.r8(p + voice::F5B)))).wrapping_mul(i32::from(out));
        out = (x / 127).trunc::<i8>();
        m.wi8(p + voice::CALCVOL, out);
    }
    let c = m.r64(p + voice::VOLCURVE);
    if c != 0 {
        let r = m.r8(c.wrapping_add(i64::from(out).cast_unsigned()));
        m.w8(p + voice::CALCVOL, r);
    }
}

#[cfg(test)]
mod tests;
