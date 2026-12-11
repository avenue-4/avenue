use super::*;

fn coeffs(m: &Mem, f: SndPtr) -> Vec<f32> {
    (0..5).map(|i| m.rf32(f + 0x20 + 4 * i)).collect()
}

#[test]
fn lowpass_has_unity_dc_gain() {
    let mut m = Mem::new();
    let f = m.alloc(0x40, "fir");
    m.wf32(f + 0x38, 0.25);
    calc_fir_coeffs(&mut m, f, 2);
    let c = coeffs(&m, f);
    // 2*(c0+c1+c2+c3) + c4 == 1 (up to rounding): unity gain at DC.
    let dc = 2.0 * (c[0] + c[1] + c[2] + c[3]) + c[4];
    assert!((dc - 1.0).abs() < 1e-5, "{c:?}");
    assert!(c[4] > c[3] && c[3] > 0.0);
    assert_eq!(m.rf32(f + 0x34), 0.0, "kind 2 does not clamp");
}

#[test]
fn highpass_clamps_and_has_zero_dc_gain() {
    let mut m = Mem::new();
    let f = m.alloc(0x40, "fir");
    m.wf32(f + 0x34, 0.9);
    calc_fir_coeffs(&mut m, f, 3);
    assert_eq!(m.r32(f + 0x34), MAX_CUT);
    let c = coeffs(&m, f);
    // Alternating taps, centre tap 1 - cut (positive), small DC gain (the window is applied
    // before the +1 of the centre tap, so it is not exactly 0 in the original either).
    assert!(c[4] > 0.0 && c[3] < 0.0 && c[2] > 0.0 && c[1] < 0.0, "{c:?}");
    let dc = 2.0 * (c[0] + c[1] + c[2] + c[3]) + c[4];
    assert!(dc.abs() < 0.01, "{c:?}");
    // The normalization makes |2*sum - c4| = 1 with the alternating sum of the binary.
    let ny = 2.0 * (c[0] - c[1] + c[2] - c[3]) + c[4];
    assert!((ny.abs() - 1.0).abs() < 1e-5, "{ny}");
}

#[test]
fn bandpass_and_other_kind() {
    let mut m = Mem::new();
    let f = m.alloc(0x40, "fir");
    m.wf32(f + 0x34, 0.2);
    m.wf32(f + 0x38, 0.4);
    calc_fir_coeffs(&mut m, f, 4);
    let c = coeffs(&m, f);
    assert!(c.iter().all(|x| x.is_finite()));
    // Unknown kind: only the normalization runs (|2*0 - c4| = c4).
    let g = m.alloc(0x40, "g");
    for i in 0..5 {
        m.wf32(g + 0x20 + 4 * i, 2.0);
    }
    calc_fir_coeffs(&mut m, g, 7);
    assert_eq!(coeffs(&m, g), vec![1.0; 5]);
}
