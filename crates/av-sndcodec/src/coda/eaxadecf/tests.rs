use super::*;

fn obj(s: &mut Snd) -> SndPtr {
    let o = s.alloc_bytes(vec![0xcc; xablk::SIZE.wrap::<usize>()], "xa");
    ctor_c1(s, o);
    o
}

#[test]
fn ctor_feed_set_state() {
    let mut s = Snd::new();
    let o = obj(&mut s);
    assert_eq!(s.r64(o), DECODEXAC);
    assert_eq!((s.r64(o + 8), s.r32(o + 0x10), s.r64(o + 0xa4)), (0, 0, 0));
    assert_eq!(s.r32(o + 0x14), 0xcccc_cccc, "not initialized");
    assert_eq!(feed(&mut s, o, 0, 4, 1), -1);
    assert_eq!(feed(&mut s, o, 0x1234, 30, 56), 0);
    assert_eq!((s.ri32(o + 0xc), s.ri32(o + 0x10), s.r64(o + 0xb0)), (56, 30, 0x1234));
    assert_eq!(feed(&mut s, o, 0x5678, 1, 1), -1, "still decoding");
    let st = s.alloc_bytes([1.5f32, -2.0].iter().flat_map(|v| v.to_le_bytes()).collect(), "st");
    set_state(&mut s, o, st);
    assert_eq!((s.rf32(o + 0xa4), s.rf32(o + 0xa8)), (1.5, -2.0));
}

#[test]
fn decodexac_block_with_filter_zero() {
    let mut s = Snd::new();
    let p = s.alloc(0x20, "pkt");
    let src = s.alloc_bytes([&[0x0cu8][..], &[0x12; 14]].concat(), "src");
    let dst = s.alloc(4 * 30, "dst") + 8;
    s.wi32(p, 28);
    s.wf32(p + 4, 7.0);
    s.wf32(p + 8, 9.0);
    s.w64(p + pkt::SRC, src);
    s.w64(p + pkt::DST, dst);
    decodexac(&mut s, p);
    // filter 0: k0 = k1 = 0, so each sample is the table value of its nibble at shift 12.
    let tb: Vec<f32> = (0..16).map(|nib| s.rf32(XATABLEF + 12 * 64 + 4 * nib)).collect();
    let t = |nib: usize| tb[nib];
    assert_eq!((s.rf32(dst - 8), s.rf32(dst - 4)), (9.0, 7.0), "history before the output");
    assert_eq!((s.rf32(dst), s.rf32(dst + 4)), (t(1), t(2)));
    assert_eq!(s.rf32(dst + 27 * 4), t(2));
    assert_eq!(s.ri32(p), 0);
    assert_eq!(s.r64(p + pkt::SRC), src, "input restored");
    assert_eq!(s.r64(p + pkt::DST), dst + 112);
    assert_eq!((s.rf32(p + 4), s.rf32(p + 8)), (t(2), t(1)));
    // count <= 0: only the history moves through the output's two floats.
    s.wi32(p, 0);
    decodexac(&mut s, p);
    assert_eq!(s.r64(p + pkt::DST), dst + 112);
    assert_eq!((s.rf32(p + 4), s.rf32(p + 8)), (t(2), t(1)));
}

#[test]
fn decode_whole_blocks_then_partial_with_leftovers() {
    let mut s = Snd::new();
    let o = obj(&mut s);
    let data: Vec<u8> = (0..4u8).flat_map(|b| [&[0x1cu8 + b][..], &[0x37; 14]].concat()).collect();
    let src = s.alloc_bytes(data, "src");
    feed(&mut s, o, src, 60, 100);
    let out = s.alloc(4 * 120, "out") + 8;
    assert_eq!(decode(&mut s, o, out, 40), 40);
    assert_eq!(s.ri32(o + xablk::TODO), 60);
    assert_eq!(s.ri32(o + xablk::LEFT), 16);
    assert_eq!(s.r64(o + 0xb0), src + 30);
    assert_eq!(s.r64(o + xablk::NEXT), o + xablk::BUF + 12 * 4);
    assert_eq!(s.r32(out + 39 * 4), s.r32(o + xablk::BUF + 11 * 4));
    // the leftovers first, then a block.
    let left: Vec<u8> = s.bytes(o + xablk::BUF + 12 * 4, 64).to_vec();
    assert_eq!(decode(&mut s, o, out + 160, 30), 30);
    assert_eq!(s.bytes(out + 160, 64), &left[..]);
    assert_eq!(s.r32(out + 160 + 16 * 4), s.r32(o + xablk::BUF), "then the new block's head");
    assert_eq!(s.ri32(o + xablk::TODO), 30);
    // ask for more than is left: stops at the to-do count and clears the leftovers.
    assert_eq!(decode(&mut s, o, out + 280, 50), 30);
    assert_eq!((s.ri32(o + xablk::TODO), s.ri32(o + xablk::LEFT)), (0, 0));
    assert_eq!(decode(&mut s, o, out, 5), 0);
}

#[test]
fn new_and_delete_go_through_the_hooks() {
    fn new(s: &mut Snd, n: u64) -> SndPtr {
        s.alloc(n.wrap::<usize>(), "coda")
    }
    fn del(s: &mut Snd, p: SndPtr) {
        assert!(s.free(p));
    }
    CODA_NEW.register(0x7100_0001, new);
    CODA_DELETE.register(0x7100_0002, del);
    let mut s = Snd::new();
    super::super::coda::coda_set_new(&mut s, 0x7100_0001);
    super::super::coda::coda_set_delete(&mut s, 0x7100_0002);
    let p = operator_new(&mut s, 0xc0);
    assert!(s.is_mapped(p, 0xc0));
    operator_delete(&mut s, p);
    assert!(!s.is_mapped(p, 1));
}
