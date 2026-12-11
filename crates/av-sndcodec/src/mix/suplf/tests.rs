use super::*;
use crate::test_util::*;

fn node(s: &mut Snd, input_data: SndPtr, start: i32, end: i32, is16: i32) -> (SndPtr, SndPtr) {
    let node = s.alloc_bytes(vec![0xcc; 0x50], "node");
    let p = s.alloc(uip::SIZE, "params");
    s.w64(p + uip::DATA, input_data);
    s.wi32(p + uip::ARG3, start);
    s.wi32(p + uip::ARG4, end);
    s.wi32(p + uip::IS16, is16);
    sfilter_unpacklfinit(s, node, p);
    (node, p)
}

#[test]
fn init_leaves_the_restore_slot() {
    let mut s = snd_mixer();
    let (n, p) = node(&mut s, 0x1234, 2, 5, 1);
    assert_eq!((s.r64(n), s.r64(n + 8)), (UNPACKLF, 0xcccc_cccc_cccc_cccc));
    assert_eq!(s.r64(p + uip::GETFRAME), UNPACKLFGETFRAME);
    assert_eq!(s.r64(n + 0x38), 0x1234);
    assert_eq!((s.ri32(n + 0x40), s.ri32(n + 0x44), s.ri32(n + 0x48), s.ri32(n + 0x4c)), (0, 2, 5, 1));
}

#[test]
fn eight_bit_wraps_to_the_loop_start() {
    let mut s = snd_mixer();
    let data = s.alloc_bytes(vec![0x80, 0x90, 0xa0, 0xb0], "data");
    // Reference: each byte decoded alone.
    let one = s.alloc(4, "one");
    let v: Vec<u32> = (0..4)
        .map(|k| {
            decode8x87(&mut s, 1, data + k, one);
            s.r32(one)
        })
        .collect();
    let (n, _) = node(&mut s, data, 1, 3, 0);
    let out = s.alloc(4 * 10, "out");
    assert_eq!(sfilter_unpacklf(&mut s, n, 10, 0, out, 0), 1);
    let got: Vec<u32> = (0..10).map(|i| s.r32(out + 4 * i)).collect();
    assert_eq!(got, vec![v[0], v[1], v[2], v[3], v[1], v[2], v[3], v[1], v[2], v[3]]);
    assert_eq!(sfilter_unpacklfgetframe(&s, n), 1, "back at the loop start");
    assert_eq!(sfilter_unpacklf(&mut s, n, 2, 0, out, 0), 1);
    assert_eq!(sfilter_unpacklfgetframe(&s, n), 3);
    assert_eq!(sfilter_unpacklf(&mut s, n, 0, 0, 0, 0), 1, "n = 0 touches nothing");
    assert_eq!(sfilter_unpacklfgetframe(&s, n), 3);
}

#[test]
fn sixteen_bit_reads_two_bytes_per_frame() {
    let mut s = snd_mixer();
    let data = s.alloc_bytes(vec![0x00, 0x40, 0x00, 0xc0], "data");
    let one = s.alloc(4, "one");
    let v: Vec<u32> = (0..2)
        .map(|k| {
            decode16(&mut s, 1, data + 2 * k, one);
            s.r32(one)
        })
        .collect();
    let (n, _) = node(&mut s, data, 0, 1, 1);
    let out = s.alloc(4 * 5, "out");
    assert_eq!(sfilter_unpacklf(&mut s, n, 5, 0, out, 0), 1);
    let got: Vec<u32> = (0..5).map(|i| s.r32(out + 4 * i)).collect();
    assert_eq!(got, vec![v[0], v[1], v[0], v[1], v[0]]);
    assert_eq!(sfilter_unpacklfgetframe(&s, n), 1);
}
