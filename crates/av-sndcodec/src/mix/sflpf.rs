//! One-pole (RC) low-pass node. Its state is the last output sample, the feedback amount,
//! and the input gain, each stored as a float.

use super::{clear_header, f32_at, node, pull};
use crate::Snd;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::{addss, divss, mulss, subss};
use framework::cast::*;

pub const ADDR_LPFRC: u64 = IMAGE_BASE + 0x8f_1b52;

/// Pulls input into `inp`, then computes `y = in*g + y*fb` per frame, storing the result as the filter's running state and writing it to `out`.
/// Returns `n`.
pub fn sfilter_lpfrc(s: &mut Snd, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr, _port: i32) -> u32 {
    if pull(s, st, n, inp, out).is_none() {
        return 0;
    }
    for i in 0..(n.cast_signed()).max(0).wrap::<u64>() {
        let a = mulss(s.rf32(st + 0x38), s.rf32(st + 0x3c));
        let b = mulss(s.rf32(st + 0x40), f32_at(s, inp, i));
        let y = addss(b, a);
        s.wf32(st + 0x38, y);
        s.wf32(out + 4 * i, y);
    }
    n
}

/// Initialises the LPF RC state: sets the header and run pointer, and zeroes `y`.
pub fn sfilter_createlpfrc(m: &mut Mem, st: SndPtr) -> i32 {
    clear_header(m, st);
    m.w64(st + node::RUN, ADDR_LPFRC);
    m.w32(st + 0x38, 0);
    0
}

/// Recomputes the filter coefficients from the parameter array: `k = 2*p[0] / p[1]` and `v = p[2] / 256`.
/// Gain is set to `k*v` and feedback to `v*(1 - k)`.
pub fn sfilter_modifylpfrc(m: &mut Mem, st: SndPtr, p: SndPtr) {
    let a = m.ri32(p).to_f32_lossy();
    let k = divss(addss(a, a), m.ri32(p + 4).to_f32_lossy());
    let one_k = subss(1.0, k);
    let v = mulss(m.ri32(p + 8).to_f32_lossy(), f32::from_bits(0x3b80_0000));
    m.wf32(st + 0x40, mulss(k, v));
    m.wf32(st + 0x3c, mulss(v, one_k));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mix::testutil::*;

    #[test]
    fn create_modify_run() {
        let (mut s, _) = snd_with_heap();
        let st = s.alloc(0x48, "lpfrc");
        s.wf32(st + 0x38, 5.0);
        sfilter_createlpfrc(&mut s, st);
        assert_eq!((s.r64(st), s.rf32(st + 0x38)), (ADDR_LPFRC, 0.0));
        let p = s.alloc(12, "p");
        s.wi32(p, 1);
        s.wi32(p + 4, 4);
        s.wi32(p + 8, 256);
        sfilter_modifylpfrc(&mut s, st, p);
        assert_eq!((s.rf32(st + 0x40), s.rf32(st + 0x3c)), (0.5, 0.5));
        source_into(&mut s, st, &[1.0, 1.0, 0.0]);
        let inp = s.alloc(12, "in");
        let out = s.alloc(12, "out");
        assert_eq!(sfilter_lpfrc(&mut s, st, 3, inp, out, 0), 3);
        assert_eq!(read_floats(&s, out, 3), vec![0.5, 0.75, 0.375]);
        assert_eq!(s.rf32(st + 0x38), 0.375);
    }
}
