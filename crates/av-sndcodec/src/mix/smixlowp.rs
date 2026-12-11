//! source/snd/dev/mix/smixlowp.c

use crate::Snd;
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free};
use crate::globals::{SNDGS, SNDMIX, sndgs, sndmix};
use crate::mix::sfilter::{sfilter_add, sfilter_remove};
use crate::mix::sflpf::{sfilter_createlpfrc, sfilter_modifylpfrc};
use crate::mix::with_local_snd;
use crate::sse::{cvttss2si, mulss};
use framework::cast::*;

/// Sets the voice's low-pass cutoff, where `x` is a fraction of the output sample rate.
/// Below 1.0, the voice gets one RC low-pass node, added only once, with its parameters set to `(rate * x) as i32 << 7`, `rate << 8`, and `256`.
/// At 1.0 or above, or for NaN, the node is unlinked from the voice's chain and freed.
pub fn mix_setlowpass(s: &mut Snd, v: i32, x: f32) {
    let mv = s.r64(SNDMIX + sndmix::VOICES).wrapping_add((i64::from(v).cast_unsigned()).wrapping_mul(0x70));
    let slot = mv + 0x60;
    if x < 1.0 {
        if s.r64(slot) == 0 {
            let n = sndmemi_allocz(s, 0x48);
            s.w64(slot, n);
            s.w64(n + 8, 0);
            s.w16(n + 0x30, 0x28);
            sfilter_createlpfrc(s, n);
            let n = s.r64(slot);
            sfilter_add(s, mv + 0x30, n);
        }
        let n = s.r64(slot);
        let rate = i32::from(s.r16(SNDGS + sndgs::RATE));
        with_local_snd(s, 0xc, |s, l| {
            s.wi32(l + 4, rate << 8);
            s.wi32(l, cvttss2si(mulss(rate.to_f32_lossy(), x)) << 7);
            s.wi32(l + 8, 0x100);
            sfilter_modifylpfrc(s, n, l);
        });
    } else {
        let n = s.r64(slot);
        if n == 0 {
            return;
        }
        sfilter_remove(s, mv + 0x30, n);
        let n = s.r64(slot);
        sndmemi_free(s, n);
        s.w64(slot, 0);
    }
}

#[cfg(test)]
mod tests;
