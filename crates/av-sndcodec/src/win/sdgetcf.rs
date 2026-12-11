//! source/snd/dev/win/sdgetcf.c

use crate::Snd;
use crate::dispatch::DRV_GETFRAME;
use crate::globals::{SNDDRV, drvvoice as dv, snddrv};

/// Returns the current frame by delegating directly to the voice's frame query on the given argument, with no extra processing.
pub fn sndplatform_getcurframe(s: &mut Snd, v: i32) -> i32 {
    let b = s.r64(SNDDRV + snddrv::VOICES).wrapping_add((i64::from(v).cast_unsigned()).wrapping_mul(dv::SIZE));
    let (f, arg) = (s.r64(b + dv::GETFRAME), s.r64(b + dv::GETFRAMEARG));
    DRV_GETFRAME.get(f)(s, arg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use framework::cast::*;
    fn q(s: &mut Snd, p: crate::SndPtr) -> i32 {
        s.ri32(p) * 2
    }
    #[test]
    fn calls_the_voice_query() {
        let mut s = crate::Snd::new();
        let t = s.alloc(3 * dv::SIZE.wrap::<usize>(), "drv");
        s.w64(SNDDRV + snddrv::VOICES, t);
        let arg = s.alloc(4, "arg");
        s.wi32(arg, 21);
        DRV_GETFRAME.register(0x7300_0101, q);
        s.w64(t + 2 * dv::SIZE + dv::GETFRAME, 0x7300_0101);
        s.w64(t + 2 * dv::SIZE + dv::GETFRAMEARG, arg);
        assert_eq!(sndplatform_getcurframe(&mut s, 2), 42);
    }
}
