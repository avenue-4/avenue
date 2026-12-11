use super::*;

#[test]
fn impulse_response_is_symmetric_and_history_shifts() {
    let mut m = Mem::new();
    let f = m.alloc(0x40, "fir");
    m.memset(f, 0x11, 0x20);
    sndi_fir8init(&mut m, f);
    assert_eq!(m.bytes(f, 0x20), &[0u8; 0x20][..]);
    for (k, c) in [1.0f32, 2.0, 4.0, 8.0, 16.0].iter().enumerate() {
        m.wf32(f + 0x20 + 4 * k as u64, *c);
    }
    let mut imp = [0f32; 12];
    imp[0] = 1.0;
    let inp = m.alloc(48, "in");
    for (i, v) in imp.iter().enumerate() {
        m.wf32(inp + 4 * i as u64, *v);
    }
    let out = m.alloc(48, "out");
    sndi_fir8(&mut m, f, 12, inp, out);
    let y: Vec<f32> = (0..12).map(|i| m.rf32(out + 4 * i)).collect();
    assert_eq!(y, vec![1.0, 2.0, 4.0, 8.0, 16.0, 8.0, 4.0, 2.0, 1.0, 0.0, 0.0, 0.0]);
    // n <= 0 (signed) does nothing.
    m.wf32(out, 7.0);
    sndi_fir8(&mut m, f, 0x8000_0000, inp, out);
    assert_eq!(m.rf32(out), 7.0);
}

#[test]
fn in_place_reads_back_the_output() {
    // With in == out the binary re-reads the stored output as the new x0.
    let mut m = Mem::new();
    let f = m.alloc(0x40, "fir");
    m.wf32(f + 0x20, 2.0);
    let b = m.alloc(8, "b");
    m.wf32(b, 1.0);
    m.wf32(b + 4, 0.0);
    sndi_fir8(&mut m, f, 1, b, b);
    assert_eq!(m.rf32(b), 2.0);
    assert_eq!(m.rf32(f), 2.0, "history takes the re-read output");
}
