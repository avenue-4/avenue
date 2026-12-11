//! The FIR8 high-pass node. State: a FIR state ([`super::sfir8`]), and the cutoff.

use super::sfir::calc_fir_coeffs;
use super::sfir8::{sndi_fir8, sndi_fir8init};
use super::{clear_header, node, pull};
use crate::Snd;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::divss;
use framework::cast::*;

pub const ADDR_HPFFIR8: u64 = IMAGE_BASE + 0x8f_36e5;

/// Pulls input into `inp`, then filters the upstream's frame count into `out` and returns that count.
pub fn sfilter_hpffir8(s: &mut Snd, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr, _port: i32) -> u32 {
    let Some(n) = pull(s, st, n, inp, out) else { return 0 };
    sndi_fir8(s, st + 0x38, n, inp, out);
    n
}

/// Returns 0.
pub fn sfilter_createhpffir8(m: &mut Mem, st: SndPtr) -> i32 {
    clear_header(m, st);
    m.w64(st + node::RUN, ADDR_HPFFIR8);
    sndi_fir8init(m, st + 0x38);
    0
}

/// Sets the cutoff to `(p[0]>>7) / (p[1]>>8)`, then computes the kind-3 coefficients.
pub fn sfilter_modifyhpffir8(m: &mut Mem, st: SndPtr, p: SndPtr) {
    let a = (m.ri32(p) >> 7).to_f32_lossy();
    let b = (m.ri32(p + 4) >> 8).to_f32_lossy();
    m.wf32(st + 0x6c, divss(a, b));
    calc_fir_coeffs(m, st + 0x38, 3);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mix::testutil::*;

    #[test]
    fn create_modify_run_attenuates_dc() {
        let (mut s, _) = snd_with_heap();
        let st = s.alloc(0x80, "hpf");
        sfilter_createhpffir8(&mut s, st);
        assert_eq!(s.r64(st), ADDR_HPFFIR8);
        let p = s.alloc(12, "p");
        s.wi32(p, 2000 << 8);
        s.wi32(p + 4, 22050 << 8);
        sfilter_modifyhpffir8(&mut s, st, p);
        assert_eq!(s.rf32(st + 0x6c), 4000.0 / 22050.0);
        source_into(&mut s, st, &[1.0; 16]);
        let inp = s.alloc(64, "in");
        let out = s.alloc(64, "out");
        assert_eq!(sfilter_hpffir8(&mut s, st, 16, inp, out, 0), 16);
        let y = read_floats(&s, out, 16);
        // Steady state once the 9-tap history is full, DC attenuated (to ~0.31 at this cutoff:
        // the original's design, checked bit-exact by tests/filters_orig.rs).
        assert_eq!(y[15], y[8]);
        assert!(y[15] > 0.0 && y[15] < 0.5, "{y:?}");
        assert_eq!(sfilter_hpffir8(&mut s, st, 0, inp, out, 0), 0);
    }
}
