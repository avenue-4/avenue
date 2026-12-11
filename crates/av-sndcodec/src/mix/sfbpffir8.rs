//! The FIR8 band-pass node. State: the FIR state ([`super::sfir8`]),
//! low / high cutoffs.

use super::sfir::calc_fir_coeffs;
use super::sfir8::{sndi_fir8, sndi_fir8init};
use super::{clear_header, node, pull};
use crate::Snd;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::sse::divss;
use framework::cast::*;

pub const ADDR_BPFFIR8: u64 = IMAGE_BASE + 0x8f_360d;

/// Pulls upstream samples into `inp`, then filters that frame count into `out` and returns the count.
pub fn sfilter_bpffir8(s: &mut Snd, st: SndPtr, n: u32, inp: SndPtr, out: SndPtr, _port: i32) -> u32 {
    let Some(n) = pull(s, st, n, inp, out) else { return 0 };
    sndi_fir8(s, st + 0x38, n, inp, out);
    n
}

/// Band-pass FIR8 filter creation step; always returns 0.
pub fn sfilter_createbpffir8(m: &mut Mem, st: SndPtr) -> i32 {
    clear_header(m, st);
    m.w64(st + node::RUN, ADDR_BPFFIR8);
    sndi_fir8init(m, st + 0x38);
    0
}

/// Stores `(p[0] >> 7) / (p[2] >> 8)` at offset 0x6c and `(p[1] >> 7) / (p[2] >> 8)` at offset 0x70 of the state, then computes the kind-4 coefficients.
pub fn sfilter_modifybpffir8(m: &mut Mem, st: SndPtr, p: SndPtr) {
    let lo = (m.ri32(p) >> 7).to_f32_lossy();
    let hi = m.ri32(p + 4) >> 7;
    let rate = (m.ri32(p + 8) >> 8).to_f32_lossy();
    m.wf32(st + 0x6c, divss(lo, rate));
    m.wf32(st + 0x70, divss(hi.to_f32_lossy(), rate));
    calc_fir_coeffs(m, st + 0x38, 4);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mix::testutil::*;

    #[test]
    fn create_modify_run() {
        let (mut s, _) = snd_with_heap();
        let st = s.alloc(0x80, "bpf");
        sfilter_createbpffir8(&mut s, st);
        assert_eq!(s.r64(st), ADDR_BPFFIR8);
        let p = s.alloc(12, "p");
        s.wi32(p, 1000 << 8);
        s.wi32(p + 4, 3000 << 8);
        s.wi32(p + 8, 22050 << 8);
        sfilter_modifybpffir8(&mut s, st, p);
        assert_eq!(s.rf32(st + 0x6c), 2000.0 / 22050.0);
        assert_eq!(s.rf32(st + 0x70), 6000.0 / 22050.0);
        source_into(&mut s, st, &[0.5; 8]);
        let inp = s.alloc(32, "in");
        let out = s.alloc(32, "out");
        assert_eq!(sfilter_bpffir8(&mut s, st, 8, inp, out, 0), 8);
        assert!(read_floats(&s, out, 8).iter().all(|v| v.is_finite()));
        assert_eq!(read_floats(&s, inp, 8), vec![0.5; 8]);
    }
}
