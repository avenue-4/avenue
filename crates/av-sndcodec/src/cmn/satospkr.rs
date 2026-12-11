//! source/snd/dev/cmn/satospkr.c

use crate::globals::{SNDAZTOSPKR, SNDGS, sndgs};
use crate::mem::{Mem, SndPtr};
use framework::cast::*;

/// Equal-power gain curve: returns `2x - (x*x)/127`, computed with unsigned division of the wrapped square.
pub fn sndi_equalpower(x: i32) -> i32 {
    let sq = (x.cast_unsigned()).wrapping_mul(x.cast_unsigned());
    (x.wrapping_shl(1).cast_unsigned()).wrapping_sub(sq / 127).cast_signed()
}

/// Fills the azimuth-to-speaker gain table for each of the 256 azimuths (`az = i << 8`) from the u16 azimuth list of the current `n`-speaker layout.
/// With one speaker the gain is 127. Before the first and after the last speaker, the pair is (last, first) across the wrap at 65536. Otherwise, each adjacent pair `(T[k], T[k+1])` that brackets `az` writes `(entry[k], entry[k+1])`. The scan also reads `T[n]`, one entry past the end of the list.
pub fn sndi_precalcaztospkrvol(m: &mut Mem) {
    let n = u64::from(m.r8(SNDGS + sndgs::NSPEAKERS));
    let t = SNDGS + sndgs::SPEAKERAZ + 8 * n; // T[0]
    let last = SNDGS.wrapping_add(0x86 + 10 * n); // &T[n-1]
    let ep = |m: &mut Mem, a: SndPtr, v: i32| m.w8(a, sndi_equalpower(v).trunc::<u8>());
    for i in 0..256u64 {
        let e = SNDAZTOSPKR + 4 * i;
        if n == 1 {
            m.w8(e, 0x7f);
            continue;
        }
        let az = i << 8;
        if n != 0 {
            m.memset(e, 0, (u64::from((n.trunc::<u32>()).wrapping_sub(1)) + 1).wrap::<usize>());
        }
        let first = u64::from(m.r16(t));
        let nm1 = e.wrapping_add(n.wrapping_sub(1));
        if az <= first {
            let r12 = (first.trunc::<i32>()).wrapping_sub(az.trunc::<i32>());
            let lastv = i32::from(m.r16(last));
            let ebx = 0x1_0000 - lastv;
            let r13 = (az.trunc::<i32>()).wrapping_add(ebx);
            let ebx = ebx.wrapping_add(first.trunc::<i32>());
            ep(m, e, r13.wrapping_mul(127) / ebx);
            ep(m, nm1, r12.wrapping_mul(127) / ebx);
        } else if az >= u64::from(m.r16(last)) {
            let lastv = i32::from(m.r16(last));
            let ebx = (0x1_0000 - az.trunc::<i32>()).wrapping_add(first.trunc::<i32>());
            let r13 = (az.trunc::<i32>()).wrapping_sub(lastv);
            let r12 = r13.wrapping_add(ebx);
            ep(m, e, r13.wrapping_mul(127) / r12);
            ep(m, nm1, ebx.wrapping_mul(127) / r12);
        } else if n != 0 {
            let mut prev = first;
            let mut next = t + 2;
            let mut out = e + 1;
            let mut k = n - 1;
            loop {
                let nv = u64::from(m.r16(next));
                if az >= prev && az <= nv {
                    let below = (az.trunc::<i32>()).wrapping_sub(prev.trunc::<i32>());
                    let above = (nv.trunc::<i32>()).wrapping_sub(az.trunc::<i32>());
                    let sum = above.wrapping_add(below);
                    ep(m, out - 1, above.wrapping_mul(127) / sum);
                    ep(m, out, below.wrapping_mul(127) / sum);
                }
                if k == 0 {
                    break;
                }
                prev = nv;
                next += 2;
                k -= 1;
                out += 1;
            }
        }
    }
}

/// Writes the speaker gains for azimuth `az` into `out[0..n]`. They come from `_sndaztospkr[(az >> 8) & 0xff]` as signed bytes, each multiplied by 258.
pub fn sndi_aztospkrvol(m: &mut Mem, az: i32, out: SndPtr) {
    let n = u64::from(m.r8(SNDGS + sndgs::NSPEAKERS));
    let e = SNDAZTOSPKR + 4 * u64::from(((az.cast_unsigned()) >> 8) & 0xff);
    for k in 0..n {
        let v = i32::from(m.ri8(e + k)).wrapping_mul(0x102);
        m.w16(out + 2 * k, v.trunc::<u16>());
    }
}

#[cfg(test)]
mod tests;
