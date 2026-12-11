use super::*;
use crate::mix::testutil::*;

// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_truncation)]
const SIZE: usize = OUTBUF as usize + 4 * 2048;

/// A stretcher over `frames` input frames with blocks of `2*half` and the given action bytes.
fn stretcher(s: &mut Snd, half: u8, frames: u32, actions: &[u8]) -> (SndPtr, SndPtr) {
    let mut h = vec![0u8, half];
    h.extend_from_slice(&frames.to_be_bytes());
    h.extend_from_slice(actions);
    let hdr = s.alloc_bytes(h, "hdr");
    let st = s.alloc(SIZE, "ts");
    assert_eq!(sfilter_timestretchinit(s, st, hdr, -1), 0);
    (st, hdr)
}

#[test]
fn init_and_setratio() {
    let (mut s, _) = snd_with_heap();
    let (st, hdr) = stretcher(&mut s, 8, 0x0102_0304, &[0]);
    assert_eq!((s.r64(st), s.r64(st + 8)), (ADDR_TIMESTRETCH, 0));
    assert_eq!((s.ri32(st + PKT), s.r64(st + CURSOR)), (-1, hdr + 6));
    assert_eq!((s.rf32(st + RATIO), s.rf32(st + ERR)), (1.0, 0.0));
    assert_eq!((s.ri32(st + BLOCK), s.ri32(st + LEFT)), (16, 0x0102_0304));
    assert_eq!((s.ri32(st + CARRY), s.ri32(st + AVAIL), s.ri32(st + POS)), (0, 0, 0));
    for (r, want) in [(4096, 1.0), (1024, 0.5), (2048, 0.5), (6144, 1.5), (9000, 2.0), (-5, 0.5)] {
        sfilter_timestretchsetratio(&mut s, st, r);
        assert_eq!(s.rf32(st + RATIO), want, "{r}");
    }
}

#[test]
fn determineaction_choices() {
    let mut m = Mem::new();
    let c = m.alloc_bytes(vec![2, 0, 0], "c");
    // ratio 1: the skip's error (bs+len) is larger than the plain block's (0): plain.
    let (mut cur, mut err) = (c, 0.0f32);
    assert_eq!(determineaction(&m, 16, &mut cur, &mut err, 1.0), 0);
    assert_eq!((cur, err), (c + 1, 0.0));
    // ratio 2: plain leaves -16 of error, a repeat of len 10 leaves -6: repeat.
    let (mut cur, mut err) = (c, 0.0f32);
    assert_eq!(determineaction(&m, 16, &mut cur, &mut err, 2.0), 10);
    assert_eq!((cur, err), (c + 1, -6.0));
    // ratio 0.5: plain +8, cut (len 10): -16 + (32 - 10) = 6: cut, cursor += 2.
    let (mut cur, mut err) = (c, 0.0f32);
    assert_eq!(determineaction(&m, 16, &mut cur, &mut err, 0.5), -10);
    assert_eq!((cur, err), (c + 2, 6.0));
    // ratio 0.9: plain +1.6 beats the cut's |-28.8 + 22|: plain, cursor += 1.
    let (mut cur, mut err) = (c, 0.0f32);
    assert_eq!(determineaction(&m, 16, &mut cur, &mut err, 0.9), 0);
    assert_eq!(cur, c + 1);
    assert_eq!(err, subss(16.0, mulss(16.0, 0.9)));
}

#[test]
fn crossfade_weights_and_tail() {
    let mut m = Mem::new();
    let a = floats_m(&mut m, &[0.0, 0.0, 0.0, 0.0, 4.0, 4.0, 4.0, 4.0]);
    let b = floats_m(&mut m, &[8.0, 8.0, 8.0, 8.0]);
    let d = m.alloc(32, "d");
    // k = 2 (> 0): w 1 -> down by 1/4.
    crossfade(&mut m, a, b, d, 4, 2);
    let y: Vec<f32> = (0..4).map(|i| m.rf32(d + 4 * i)).collect();
    // i<2: a[i+2]*w + (1-w)*a[i] = 0; tail j: (1-w)*a[2+j] + b[j]*w with w = 0.5, 0.25.
    assert_eq!(y, vec![0.0, 0.0, 4.0, 2.0]);
    // k = -1: w 0 up.
    crossfade(&mut m, a + 12, b, d, 4, -1);
    let y: Vec<f32> = (0..4).map(|i| m.rf32(d + 4 * i)).collect();
    // a' = [0,4,4,4]: i<3: a'[i+1]*w + (1-w)*a'[i], w = 0, .25, .5; tail: (1-.75)*a'[3] + 8*.75.
    assert_eq!(y, vec![0.0, 4.0, 4.0, 7.0]);
}

fn floats_m(m: &mut Mem, v: &[f32]) -> SndPtr {
    let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    m.alloc_bytes(b, "f")
}

#[test]
fn ratio_one_is_a_copy_and_pads_with_zeros() {
    let (mut s, _) = snd_with_heap();
    let (st, _) = stretcher(&mut s, 4, 40, &[0; 16]);
    let data: Vec<f32> = (0..64).map(framework::cast::ToFloat::to_f32_lossy).collect();
    source_into(&mut s, st, &data);
    // Whole blocks: 3 blocks of 8 for 20 frames.
    assert_eq!(stretchframesneeded(&s, st, 20), 24);
    let inp = s.alloc(4 * 256, "in");
    let out = s.alloc(4 * 256, "out");
    assert_eq!(sfilter_timestretch(&mut s, st, 20, inp, out, 0), 20);
    assert_eq!(read_floats(&s, out, 20), (0..20).map(framework::cast::ToFloat::to_f32_lossy).collect::<Vec<_>>());
    assert_eq!(s.ri32(st + LEFT), 16);
    assert_eq!(s.ri32(st + AVAIL), 4, "the rest of the third block is ready");
    // The next 20: 4 ready + 16 left -> 20 (all), then nothing left.
    assert_eq!(sfilter_timestretch(&mut s, st, 24, inp, out, 0), 24);
    assert_eq!(read_floats(&s, out, 20), (20..40).map(framework::cast::ToFloat::to_f32_lossy).collect::<Vec<_>>());
    assert_eq!(read_floats(&s, out + 80, 4), vec![0.0; 4], "short output zero-filled");
    assert_eq!(s.ri32(st + LEFT), 0);
    // No input left: tail call to the upstream for 200 frames.
    let d = s.alloc(800, "tail");
    let src = s.r64(st + 0x10);
    s.w64(src + 0x38, d);
    assert_eq!(sfilter_timestretch(&mut s, st, 5, inp, out, 0), 200);
    assert_eq!(s.r64(src + 0x38), d + 800);
}

#[test]
fn ratio_above_one_lengthens() {
    let (mut s, _) = snd_with_heap();
    let (st, _) = stretcher(&mut s, 4, 400, &[1; 64]);
    sfilter_timestretchsetratio(&mut s, st, 8192);
    let data: Vec<f32> = (0..512).map(|i| (i % 7).to_f32_lossy()).collect();
    source_into(&mut s, st, &data);
    let inp = s.alloc(4 * 512, "in");
    let out = s.alloc(4 * 512, "out");
    let need = stretchframesneeded(&s, st, 32);
    assert_eq!(need, 32);
    assert_eq!(sfilter_timestretch(&mut s, st, 32, inp, out, 0), 32);
    // Ratio 2 lengthens: 32 output frames from 24 input frames (3 blocks; the skip action
    // repeat keeps the next block in the carry buffer).
    assert_eq!(s.ri32(st + LEFT), 376);
    // A packet player handle with fewer frames outstanding (-10 before init) refuses.
    s.wi32(st + PKT, 0);
    assert_eq!(sfilter_timestretch(&mut s, st, 32, inp, out, 0), 0);
}

#[test]
fn ratio_below_one_shortens() {
    let (mut s, _) = snd_with_heap();
    let (st, _) = stretcher(&mut s, 4, 400, &[0; 64]);
    sfilter_timestretchsetratio(&mut s, st, 2048);
    let data: Vec<f32> = (0..512).map(framework::cast::ToFloat::to_f32_lossy).collect();
    source_into(&mut s, st, &data);
    let inp = s.alloc(4 * 512, "in");
    let out = s.alloc(4 * 512, "out");
    let need = stretchframesneeded(&s, st, 64);
    // Ratio 0.5 shortens: 64 output frames need 96 input frames.
    assert_eq!(need, 96);
    assert_eq!(sfilter_timestretch(&mut s, st, 64, inp, out, 0), 64);
    assert!(s.ri32(st + LEFT) <= 400 - 64);
}
