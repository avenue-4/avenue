//! source/snd/dev/mix/smixptch.c

use crate::Snd;
use crate::cmn::smemman::sndmemi_allocz;
use crate::globals::{SNDGS, SNDMIX, sndgs, sndmix};
use crate::mix::sfilter::sfilter_add;
use crate::mix::sfrsf::{sfilter_rsfinit, sfilter_rsfsetpitch};

/// Sets the pitch of this voice's resampler, a 0x60-byte node with its byte at offset 8 zeroed, an order of 0xa0, and located at offset 0x50 in the voice's chain.
/// The pitch is a 16.16 fixed-point value capped at 4.0 (0x40000) using a signed `min`.
/// The resampler is cubic when the resample quality is above 49, and the implementation core is chosen from the CPU feature flags stored in `Snd`.
pub fn mix_setpitch(s: &mut Snd, v: i32, p: i32) {
    let p = if p < 0x40001 { p } else { 0x40000 };
    let mv = s.r64(SNDMIX + sndmix::VOICES).wrapping_add((i64::from(v).cast_unsigned()).wrapping_mul(0x70));
    let slot = mv + 0x50;
    if s.r64(slot) == 0 {
        let n = sndmemi_allocz(s, 0x60);
        s.w64(slot, n);
        let cubic = i32::from(s.r8(SNDMIX + sndmix::QUALITY) > 0x31);
        s.w64(n + 8, 0);
        s.w16(n + 0x30, 0xa0);
        let cpu = s.r8(SNDGS + sndgs::F1B7);
        sfilter_rsfinit(s, n, cpu, cubic);
        let n = s.r64(slot);
        sfilter_add(s, mv + 0x30, n);
    }
    let n = s.r64(slot);
    sfilter_rsfsetpitch(s, n, p);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::globals::mixvoice as mv;
    use crate::mix::sfrsf::{ADDR_RSFCC, ADDR_RSFLC};

    #[test]
    fn adds_the_resampler_once_and_clamps() {
        let (mut s, _) = crate::mix::testutil::snd_with_heap();
        let mix = s.alloc(3 * 0x70, "mix");
        s.w64(SNDMIX + sndmix::VOICES, mix);
        s.w8(SNDMIX + sndmix::QUALITY, 25);
        let v = mix + 0x70;
        mix_setpitch(&mut s, 1, 0x50000);
        let n = s.r64(v + 0x50);
        assert_eq!(
            (s.r64(v + mv::CHAIN), s.r16(n + 0x30), s.r64(n + 0x40), s.r32(n + 0x38)),
            (n, 0xa0, ADDR_RSFLC, 0x40000)
        );
        mix_setpitch(&mut s, 1, -5);
        assert_eq!((s.r64(v + 0x50), s.ri32(n + 0x38)), (n, -5));
        s.w8(SNDMIX + sndmix::QUALITY, 50);
        mix_setpitch(&mut s, 2, 0x1_0000);
        assert_eq!(s.r64(s.r64(mix + 2 * 0x70 + 0x50) + 0x40), ADDR_RSFCC);
    }
}
