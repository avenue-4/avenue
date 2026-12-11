use super::*;
use crate::test_util::*;

#[test]
fn eight_bit_then_padding_then_done() {
    let mut s = snd_mixer();
    let data = s.alloc_bytes(vec![1, 2, 0xff], "data");
    let (node, p) = init_node(&mut s, 0x50, data, 3, 0, sfilter_unpackfinit);
    assert_eq!(s.r64(node), UNPACKF);
    assert_eq!(s.r64(p + uip::GETFRAME), UNPACKFGETFRAME);
    let out = s.alloc_bytes(vec![0xee; 32], "out");
    assert_eq!(sfilter_unpackf(&mut s, node, 2, 0, out, 0), 1);
    assert_eq!((s.rf32(out), s.rf32(out + 4)), (256.0, 512.0));
    assert_eq!(sfilter_unpackfgetframe(&s, node), 2);
    assert_eq!(sfilter_unpackf(&mut s, node, 4, 0, out, 0), 1);
    assert_eq!(s.rf32(out), -256.0);
    assert_eq!(&s.bytes(out + 4, 12), &[0; 12]);
    assert_eq!(s.r32(out + 16), 0xeeee_eeee);
    assert_eq!(sfilter_unpackf(&mut s, node, 1, 0, out, 0), -1);
    assert_eq!(sfilter_unpackfgetframe(&s, node), 6);
}

#[test]
fn sixteen_bit_through_the_mixer_pointer() {
    let mut s = snd_mixer();
    let data = s.alloc_bytes([100i16, -100, 7].iter().flat_map(|v| v.to_le_bytes()).collect(), "data");
    let (node, _) = init_node(&mut s, 0x50, data, 3, 1, sfilter_unpackfinit);
    let out = s.alloc(32, "out");
    assert_eq!(sfilter_unpackf(&mut s, node, 1, 0, out, 0), 1);
    assert_eq!(sfilter_unpackf(&mut s, node, 2, 0, out, 0), 1);
    assert_eq!((s.rf32(out), s.rf32(out + 4)), (-100.0, 7.0));
}
