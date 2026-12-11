//! source/snd/dev/mix/smixfram.c

use crate::dispatch::GETFRAME;
use crate::globals::{SNDMIX, mixvoice, sndmix};
use crate::mem::Mem;

/// Returns the number of frames the voice's unpacker has played, queried through the getframe hook registered at init time, or -1 when there is no such hook.
pub fn mix_getframe(m: &Mem, v: i32) -> i32 {
    let p = m.r64(SNDMIX + sndmix::VOICES).wrapping_add((i64::from(v).cast_unsigned()).wrapping_mul(mixvoice::SIZE));
    let f = m.r64(p + mixvoice::GETFRAME);
    if f == 0 {
        return -1;
    }
    GETFRAME.get(f)(m, m.r64(p + mixvoice::UNPACK))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mix::supf;

    #[test]
    fn query_or_minus_one() {
        let mut s = crate::Snd::new();
        let vs = s.alloc(2 * 0x70, "voices");
        s.w64(SNDMIX + sndmix::VOICES, vs);
        assert_eq!(mix_getframe(&s, 1), -1);
        let node = s.alloc(0x50, "unpack");
        s.wi32(node + 0x40, 77);
        s.w64(vs + 0x70 + mixvoice::GETFRAME, supf::UNPACKFGETFRAME);
        s.w64(vs + 0x70 + mixvoice::UNPACK, node);
        assert_eq!(mix_getframe(&s, 1), 77);
        assert_eq!(mix_getframe(&s, 0), -1);
    }
}
