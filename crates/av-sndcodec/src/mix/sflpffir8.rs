//! The FIR8 low-pass node. Its state is the FIR8 state defined in [`super::sfir8`], so the cutoff
//! is stored in that state.

use super::sfir::calc_fir_coeffs;
use super::sfir8::{sndi_fir8, sndi_fir8init};
use super::{clear_header, node, pull};
use crate::Snd;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::{addss, divss};
use framework::cast::*;

pub const ADDR_LPFFIR8: u64 = IMAGE_BASE + 0x8f_05b0;

/// Pulls `n` frames into `inp` and filters them into `out`. Unlike the HPF/BPF nodes it keeps its own `n` (not the upstream's count) for the filter and the result.
pub fn sfilter_lpffir8(s: &mut Snd, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr, _port: i32) -> u32 {
    if pull(s, st, n, inp, out).is_none() {
        return 0;
    }
    sndi_fir8(s, st + 0x38, n, inp, out);
    n
}

/// Returns 0.
pub fn sfilter_createlpffir8(m: &mut Mem, st: SndPtr) -> i32 {
    clear_header(m, st);
    m.w64(st + node::RUN, ADDR_LPFFIR8);
    sndi_fir8init(m, st + 0x38);
    0
}

/// Sets the cutoff to `2*(p[0]>>8) / (p[1]>>8)` (frequency over sample rate, 8.8 fixed point), then computes kind-2 coefficients.
pub fn sfilter_modifylpffir8(m: &mut Mem, st: SndPtr, p: SndPtr) {
    let a = (m.ri32(p) >> 8).to_f32_lossy();
    let b = (m.ri32(p + 4) >> 8).to_f32_lossy();
    m.wf32(st + 0x70, divss(addss(a, a), b));
    calc_fir_coeffs(m, st + 0x38, 2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mix::testutil::*;

    #[test]
    fn create_modify_run() {
        let (mut s, _) = snd_with_heap();
        let st = s.alloc(0x80, "lpf");
        s.memset(st, 0x55, 0x80);
        sfilter_createlpffir8(&mut s, st);
        assert_eq!(s.r64(st), ADDR_LPFFIR8);
        assert_eq!(s.bytes(st + 0x38, 0x20), &[0u8; 0x20][..]);
        let p = s.alloc(12, "p");
        s.wi32(p, 5512 << 8);
        s.wi32(p + 4, 22050 << 8);
        sfilter_modifylpffir8(&mut s, st, p);
        assert_eq!(s.rf32(st + 0x70), 11024.0 / 22050.0);
        let c4 = s.rf32(st + 0x68);
        assert!(c4 > 0.0 && c4 < 1.0);
        // DC passes with unity gain once the history is full.
        source_into(&mut s, st, &[1.0; 16]);
        let inp = s.alloc(64, "in");
        let out = s.alloc(64, "out");
        assert_eq!(sfilter_lpffir8(&mut s, st, 16, inp, out, 0), 16);
        assert!((read_floats(&s, out, 16)[15] - 1.0).abs() < 1e-5);
        assert_eq!(sfilter_lpffir8(&mut s, st, 0, inp, out, 0), 0);
    }
}
