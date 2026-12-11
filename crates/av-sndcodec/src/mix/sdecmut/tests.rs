use super::*;

fn state(m: &mut Mem, sample_bytes: &[u8]) -> (SndPtr, SndPtr) {
    let d = m.alloc_bytes(sample_bytes.to_vec(), "data");
    let st = m.alloc(utalk::SIZE.wrap::<usize>(), "utalk");
    (d, st)
}

#[test]
fn bit_reader_refills_below_eight() {
    let mut m = Mem::new();
    let (d, st) = state(&mut m, &[0xb5, 0x3c, 0xff]);
    m.w32(st + utalk::BITS, 0xb5);
    m.wi32(st + utalk::NBITS, 8);
    m.w64(st + utalk::PTR, d + 1);
    assert_eq!(getbits(&mut m, st, 3), 0b101);
    // 5 bits left: refilled with 0x3c above them.
    assert_eq!(m.ri32(st + utalk::NBITS), 13);
    assert_eq!(m.r32(st + utalk::BITS), 0x16 | (0x3c << 5));
    assert_eq!(m.r64(st + utalk::PTR), d + 2);
    discardbits(&mut m, st, 4);
    assert_eq!(m.ri32(st + utalk::NBITS), 9, "9 > 7: no refill");
    assert_eq!(getbits(&mut m, st, 0), 0);
    assert_eq!(getbits(&mut m, st, 8), ((0x16 | (0x3c << 5)) >> 4) & 0xff);
}

#[test]
fn initmut_header_and_gain_table() {
    let mut m = Mem::new();
    // bits (lsb first): skip 1, thresh 4, gain 4, ratio 6.
    let hdr: u32 = 1 | (5 << 1) | (3 << 5) | (10 << 9);
    let (d, st) = state(&mut m, &[hdr.trunc::<u8>(), (hdr >> 8).trunc::<u8>(), 0, 0]);
    m.memset(st, 0xaa, utalk::SIZE.wrap::<usize>());
    initmut(&mut m, d, st);
    assert_eq!(m.ri32(st + utalk::HUFFTHRESH), 27);
    assert_eq!(m.rf32(st + utalk::GAINS), 32.0);
    let r = 10.0f32 * f(0x3a83_126f) + f(0x3f85_1eb8);
    assert_eq!(m.rf32(st + utalk::GAINS + 4), 32.0 * r);
    assert_eq!(m.rf32(st + utalk::GAINS + 8), 32.0 * r * r);
    for o in (utalk::RC..utalk::OUT).step_by(4) {
        assert_eq!(m.r32(st + o), 0, "{o:#x}");
    }
    assert_eq!(m.r32(st + utalk::OUT), 0xaaaa_aaaa, "the output is not cleared");
}

#[test]
fn readsamples_plain_two_level_code() {
    let mut m = Mem::new();
    // 01 (-2), 11 (+2), 0 (0), then zeros.
    let (d, st) = state(&mut m, &[0; 64]);
    m.w32(st + utalk::BITS, 0b0_11_01);
    m.wi32(st + utalk::NBITS, 8);
    m.w64(st + utalk::PTR, d);
    let mut out = [9.0f32; 110];
    readsamples(&mut m, st, 0, &mut out);
    assert_eq!(&out[0..6], &[-2.0, 9.0, 2.0, 9.0, 0.0, 9.0]);
    assert!(out[6..108].iter().step_by(2).all(|&v| v == 0.0));
    assert_eq!(out[107], 9.0, "odd samples untouched");
}

#[test]
fn readsamples_huffman_run_escape_and_clip() {
    let mut m = Mem::new();
    // A zero run code is a symbol 2 or 3; the escape code a symbol 0 or 1. Use the tables:
    // table 0, byte 0x7f -> symbol 0 (escape), byte 0xff -> 2 (run).
    let sym = |t: usize, b: usize| MUT_INDEX_TABLE[t * 256 + b];
    assert_eq!((sym(0, 0x7f), sym(0, 0xff)), (0, 2));
    let (d, st) = state(&mut m, &[0xff; 64]);
    m.w32(st + utalk::BITS, 0xff);
    m.wi32(st + utalk::NBITS, 8);
    m.w64(st + utalk::PTR, d);
    let mut out = [9.0f32; 110];
    // All ones: symbol 2 (run of getbits(6)+7 = 70 > the 54 left: clipped to 54).
    readsamples(&mut m, st, 1, &mut out);
    assert!(out[0..108].iter().step_by(2).all(|&v| v == 0.0));
    // Escape: 0x7f = symbol 0 (8 bits), then ones counting up from 7, a 0, the sign.
    let (d, st) = state(&mut m, &[0b1110_0111, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    m.w32(st + utalk::BITS, 0x7f);
    m.wi32(st + utalk::NBITS, 8);
    m.w64(st + utalk::PTR, d);
    readsamples(&mut m, st, 1, &mut out);
    // after symbol 0: bits 1,1,1 (mag 10), 0 -> stop, then sign bit 0 -> -10.
    assert_eq!(out[0], -10.0);
}

#[test]
fn interpolate_and_reftolpc() {
    let mut buf = [0.0f32; 120];
    for (i, v) in buf.iter_mut().enumerate() {
        *v = if i % 2 == 1 { i.to_f32_lossy() } else { 0.0 };
    }
    interpolate(&mut buf, 6);
    let e = |j: usize| ((buf[j + 3] + buf[j - 3]) * f(0xbdea_aefb), buf[j + 1] + buf[j - 1], buf[j - 5] + buf[j + 5]);
    let (a, b, c) = e(6);
    assert_eq!(buf[6], c * f(0x3c93_b945) + (b * f(0x3f18_ee49) + a));
    assert_eq!(buf[7], 7.0);
    let mut lpc = [0.0f32; 12];
    let mut rc = [0.0f32; 12];
    rc[0] = 0.5;
    reftolpc(&rc, &mut lpc);
    assert_eq!(lpc[0], -0.5);
    assert!(lpc[1..].iter().all(|&v| v == 0.0));
    rc[1] = 0.25;
    reftolpc(&rc, &mut lpc);
    // the lattice of two stages: a1 = -(k0 + k0*k1), a2 = -k1.
    assert_eq!(lpc[0], -(0.5 + 0.5 * 0.25));
    assert_eq!(lpc[1], -0.25);
}

#[test]
fn filter_zero_coefficients_is_identity_and_keeps_memory() {
    let mut m = Mem::new();
    let st = m.alloc(utalk::SIZE.wrap::<usize>(), "utalk");
    for i in 0..432u64 {
        m.wf32(st + utalk::OUT + 4 * i, i.to_f32_lossy());
    }
    filter(&mut m, st, 12, 2);
    for i in 0..432u64 {
        assert_eq!(m.rf32(st + utalk::OUT + 4 * i), i.to_f32_lossy());
    }
    // the last block's sample n is in mem[11 - n].
    assert_eq!(m.rf32(st + utalk::MEM), 35.0);
    assert_eq!(m.rf32(st + utalk::MEM + 44), 24.0);
}

#[test]
fn decodemut_silence_frame() {
    let mut m = Mem::new();
    let (d, st) = state(&mut m, &[0; 256]);
    initmut(&mut m, d, st);
    decodemut(&mut m, st);
    // index 0 coefficients: coeff_table[0] = 0 and coeff_table[16] (5-bit + 16).
    assert_eq!(m.rf32(st + utalk::RC), 0.0);
    let c16 = f(MUT_COEFF_TABLE[16]);
    let rc4 = (((c16 * 0.25) + c16 * 0.25 + c16 * 0.25) + c16 * 0.25, c16);
    assert!((m.rf32(st + utalk::RC + 16) - rc4.1).abs() < 1e-6);
    for i in 0..432u64 {
        assert_eq!(m.rf32(st + utalk::OUT + 4 * i), 0.0);
    }
    // 4 sub-frames x 27 bytes-ish consumed: the reader moved.
    assert!(m.r64(st + utalk::PTR) > d + 20);
}
