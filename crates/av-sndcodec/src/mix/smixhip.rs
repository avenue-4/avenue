//! source/snd/dev/mix/smixhip.c

use crate::Snd;
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free};
use crate::globals::{SNDGS, SNDMIX, sndgs, sndmix};
use crate::mix::sfhpffir8::{sfilter_createhpffir8, sfilter_modifyhpffir8};
use crate::mix::sfilter::{sfilter_add, sfilter_remove};
use crate::mix::with_local_snd;

/// Sets a high-pass filter on the mixer voice. A positive cutoff in Hz attaches an 8-tap FIR high-pass node (120 bytes, order 0x50) to the voice's chain, created only once and configured with `{hz << 8, rate << 8}`.
/// A cutoff of 0 or below unlinks the node from the chain and frees it.
pub fn mix_sethighpass(s: &mut Snd, v: i32, hz: i32) {
    let mv = s.r64(SNDMIX + sndmix::VOICES).wrapping_add((i64::from(v).cast_unsigned()).wrapping_mul(0x70));
    let slot = mv + 0x68;
    if hz > 0 {
        if s.r64(slot) == 0 {
            let n = sndmemi_allocz(s, 0x78);
            s.w64(slot, n);
            s.w64(n + 8, 0);
            s.w16(n + 0x30, 0x50);
            sfilter_createhpffir8(s, n);
            let n = s.r64(slot);
            sfilter_add(s, mv + 0x30, n);
        }
        let n = s.r64(slot);
        let rate = i32::from(s.r16(SNDGS + sndgs::RATE));
        with_local_snd(s, 8, |s, l| {
            s.wi32(l, hz << 8);
            s.wi32(l + 4, rate << 8);
            sfilter_modifyhpffir8(s, n, l);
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
mod tests {
    use super::*;
    use crate::globals::mixvoice as mv;
    use crate::mix::testutil::snd_with_heap;

    #[test]
    fn adds_modifies_and_removes_the_high_pass() {
        let (mut s, _) = snd_with_heap();
        let mix = s.alloc(2 * 0x70, "mix");
        s.w64(SNDMIX + sndmix::VOICES, mix);
        s.w16(SNDGS + sndgs::RATE, 22050);
        let v = mix + 0x70;
        mix_sethighpass(&mut s, 1, 300);
        let n = s.r64(v + 0x68);
        assert!(n != 0);
        assert_eq!((s.r64(v + mv::CHAIN), s.r16(n + 0x30)), (n, 0x50));
        let mut e = Snd::new();
        let st = e.alloc(0x78, "st");
        let p = e.alloc(8, "p");
        sfilter_createhpffir8(&mut e, st);
        e.wi32(p, 300 << 8);
        e.wi32(p + 4, 22050 << 8);
        sfilter_modifyhpffir8(&mut e, st, p);
        assert_eq!(s.bytes(n + 0x38, 0x38), e.bytes(st + 0x38, 0x38));
        mix_sethighpass(&mut s, 1, 0);
        assert_eq!((s.r64(v + 0x68), s.r64(v + mv::CHAIN)), (0, 0));
        mix_sethighpass(&mut s, 1, -4);
        assert_eq!(s.r64(v + 0x68), 0);
    }
}
