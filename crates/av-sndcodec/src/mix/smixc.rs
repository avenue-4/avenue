//! source/snd/dev/mix/smixc.c

use super::f32_at;
use crate::mem::{Mem, SndPtr};
use crate::sse::{addss, mulss};
use framework::cast::*;

/// Mixes `n` samples from `src` into `dst`, scaling each by `gain`: `dst[i] = src[i] * gain + dst[i]`.
/// `n` is a signed count.
pub fn mixc(m: &mut Mem, n: i32, src: SndPtr, dst: SndPtr, gain: f32) {
    for i in 0..n.max(0).wrap::<u64>() {
        let v = addss(mulss(f32_at(m, src, i), gain), f32_at(m, dst, i));
        m.wf32(dst + 4 * i, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accumulates_scaled() {
        let mut m = Mem::new();
        let s = m.alloc(8, "s");
        let d = m.alloc(8, "d");
        m.wf32(s, 2.0);
        m.wf32(s + 4, -1.0);
        m.wf32(d, 1.0);
        m.wf32(d + 4, 1.0);
        mixc(&mut m, 2, s, d, 0.5);
        assert_eq!((m.rf32(d), m.rf32(d + 4)), (2.0, 0.5));
        mixc(&mut m, 0, s, d, 0.5);
        assert_eq!(m.rf32(d), 2.0);
    }
}
