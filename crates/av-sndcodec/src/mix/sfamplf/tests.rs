use super::*;
use crate::mix::testutil::*;

#[test]
fn create_modify_run_with_and_without_upstream() {
    let (mut s, _) = snd_with_heap();
    let st = s.alloc(0x40, "amplf");
    s.memset(st, 0xaa, 0x40);
    assert_eq!(sfilter_createamplf(&mut s, st), 0);
    assert_eq!(s.r64(st), ADDR_AMPLF);
    assert_eq!(s.bytes(st + 8, 0x28), &[0u8; 0x28][..]);
    assert_eq!(s.r8(st + 0x30), 0xaa, "+0x30..0x32 untouched");
    assert_eq!(s.r8(st + 0x33), 0);
    assert_eq!(s.rf32(st + GAIN), 0.0);
    let p = floats(&mut s, &[0.0], "p");
    s.wi32(p, 512);
    sfilter_modifyamplf(&mut s, st, p);
    assert_eq!(s.rf32(st + GAIN), 2.0);
    // No upstream: filters `inp` in place.
    s.w64(st + 0x10, 0);
    let inp = floats(&mut s, &[1.0, -0.25, 3.0], "in");
    let out = floats(&mut s, &[9.0; 3], "out");
    assert_eq!(sfilter_amplf(&mut s, st, 3, inp, out, 0), 3);
    assert_eq!(read_floats(&s, out, 3), vec![2.0, -0.5, 6.0]);
    // Upstream source: frames land in `inp` first.
    source_into(&mut s, st, &[0.5, 1.5]);
    assert_eq!(sfilter_amplf(&mut s, st, 2, inp, out, 0), 2);
    assert_eq!(read_floats(&s, inp, 2), vec![0.5, 1.5]);
    assert_eq!(read_floats(&s, out, 2), vec![1.0, 3.0]);
    // Zero frames: the source returns 0 and the filter stops.
    assert_eq!(sfilter_amplf(&mut s, st, 0, inp, out, 0), 0);
}
