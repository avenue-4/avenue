use super::*;
use crate::coda::eaxadecf::pkt;
use crate::test_util::*;
use framework::cast::*;

#[test]
fn destructor_touches_nothing() {
    let mut m = crate::Mem::new();
    let o = m.alloc_bytes(vec![0x5a; 0xc0], "xa");
    super::dtor_d1(&mut m, o);
    assert!(m.bytes(o, 0xc0).iter().all(|&b| b == 0x5a));
}

/// `blocks` XA blocks; block k has header 0x0c (predictor 0, shift 12) and every nibble
/// k + 1, so each block decodes to one constant value (predictor 0 ignores the history).
fn sample(s: &mut Snd, blocks: usize) -> SndPtr {
    let mut v = Vec::new();
    for k in 0..blocks {
        v.push(0x0c);
        let b = (k.trunc::<u8>() + 1) & 0xf;
        v.extend(std::iter::repeat_n(b << 4 | b, 14));
    }
    s.alloc_bytes(v, "xa")
}

/// The value block `k` decodes to (`xatablef[12][k + 1]`, as the decoder reads it).
fn block_value(s: &mut Snd, block_src: SndPtr, k: u64) -> u32 {
    let o = s.alloc(4 * 32, "ref") + 8;
    let dec = s.alloc(xablk::SIZE.wrap::<usize>(), "ref dec");
    ctor_c1(s, dec);
    feed(s, dec, block_src + 15 * k, 28 * 4, 28);
    assert_eq!(decode(s, dec, o, 28), 28);
    s.r32(o)
}

fn node(s: &mut Snd, sample_data: SndPtr, frames: i32, start: i32, end: i32) -> (SndPtr, SndPtr) {
    let node = s.alloc_bytes(vec![0xcc; xalf::SIZE], "node");
    let p = s.alloc(uip::SIZE, "params");
    s.w64(p + uip::DATA, sample_data);
    s.wi32(p + uip::FRAMES, frames);
    s.wi32(p + uip::ARG3, start);
    s.wi32(p + uip::ARG4, end);
    sfilter_unpackxalfinit(s, node, p);
    (node, p)
}

#[test]
fn get_state_reads_the_history() {
    let mut s = snd_mixer();
    let d = s.alloc(xablk::SIZE.wrap::<usize>(), "d");
    s.w32(d + xablk::PKT + pkt::PREV1, 0x1111_1111);
    s.w32(d + xablk::PKT + pkt::PREV2, 0x2222_2222);
    assert_eq!(get_state(&s, d), [0x1111_1111, 0x2222_2222]);
}

#[test]
fn init_fills_the_node_and_does_not_feed() {
    let mut s = snd_mixer();
    let data = sample(&mut s, 4);
    let (n, p) = node(&mut s, data, 112, 40, 99);
    assert_eq!((s.r64(n), s.r64(n + 8)), (UNPACKXALF, UNPACKXALFRESTORE));
    assert_eq!(s.r64(p + uip::GETFRAME), UNPACKGETFRAMEXALF);
    assert_eq!((s.r64(n + xalf::DATA), s.ri32(n + xalf::FRAMES)), (data, 112));
    assert_eq!((s.ri32(n + xalf::DONE), s.ri32(n + xalf::LOOPED), s.ri32(n + xalf::FED)), (0, 0, 0));
    assert_eq!((s.ri32(n + xalf::LOOP_START), s.ri32(n + xalf::LOOP_END)), (40, 99));
    let dec = s.r64(n + xalf::DECODER);
    assert_eq!((s.r64(dec), s.ri32(dec + xablk::TODO)), (crate::coda::eaxadecf::DECODEXAC, 0));
    assert_eq!(s.r32(n + xalf::STATE), 0xcccc_cccc);
}

#[test]
fn loops_back_to_the_block_of_the_loop_start() {
    let mut s = snd_mixer();
    let data = sample(&mut s, 4);
    let v: Vec<u32> = (0..4).map(|k| block_value(&mut s, data, k)).collect();
    assert!(v.windows(2).all(|w| w[0] != w[1]));
    // Loop start 40 (block 1, lead-in 12), loop end 111 (the last sample).
    let (n, _) = node(&mut s, data, 112, 40, 111);
    let out = s.alloc(4 * 400, "out") + 8;
    // First call: the head (block 0, 28 samples), then the loop region from block 1.
    assert_eq!(sfilter_unpackxalf(&mut s, n, 100, 0, out, 0), 100);
    assert_eq!(s.ri32(n + xalf::FED), 1);
    assert_eq!(s.ri32(n + xalf::LOOPED), 1);
    assert_eq!(sfilter_unpackgetframexalf(&s, n), 28 + 72);
    let got = |s: &Snd, i: u64| s.r32(out + 4 * i);
    assert_eq!((got(&s, 0), got(&s, 27)), (v[0], v[0]));
    assert_eq!((got(&s, 28), got(&s, 55), got(&s, 56), got(&s, 99)), (v[1], v[1], v[2], v[3]));
    let dec = s.r64(n + xalf::DECODER);
    let saved = [s.r32(n + xalf::STATE), s.r32(n + xalf::STATE + 4)];
    // Second call: 12 more samples of block 3 (the end), then the loop again: the history is
    // restored, the 12-sample lead-in decoded aside (counted in the position only), then
    // the rest of block 1 and on.
    let out2 = s.alloc(4 * 400, "out2") + 8;
    assert_eq!(sfilter_unpackxalf(&mut s, n, 40, 0, out2, 0), 40);
    let got2 = |s: &Snd, i: u64| s.r32(out2 + 4 * i);
    assert_eq!((got2(&s, 0), got2(&s, 11)), (v[3], v[3]));
    assert_eq!((got2(&s, 12), got2(&s, 27)), (v[1], v[1]));
    assert_eq!((got2(&s, 28), got2(&s, 39)), (v[2], v[2]));
    // Position: back to 28 (the block), + the 12 of the lead-in, + the 28 written after it.
    assert_eq!(sfilter_unpackgetframexalf(&s, n), 28 + 12 + 28);
    assert_eq!([s.r32(n + xalf::STATE), s.r32(n + xalf::STATE + 4)], saved, "saved once");
    // Fed 84 (111 - 28 + 1), minus the lead-in and the 28 decoded since.
    assert_eq!(s.ri32(dec + xablk::TODO), 84 - 12 - 28);
    sfilter_unpackxalfrestore(&mut s, n);
    assert!(!s.is_mapped(dec, 1), "freed through CODADelete");
    s.w64(n + xalf::DECODER, 0);
    sfilter_unpackxalfrestore(&mut s, n);
}

#[test]
fn zero_frames_feeds_the_head_only() {
    let mut s = snd_mixer();
    let data = sample(&mut s, 2);
    let (n, _) = node(&mut s, data, 56, 30, 55);
    assert_eq!(sfilter_unpackxalf(&mut s, n, 0, 0, 0, 0), 0);
    let dec = s.r64(n + xalf::DECODER);
    assert_eq!((s.ri32(dec + xablk::TODO), s.ri32(dec + xablk::BYTES)), (28, 112));
    assert_eq!(s.r64(dec + xablk::PKT + pkt::SRC), data);
    assert_eq!(s.ri32(n + xalf::LOOPED), 0);
}
