use super::*;
use crate::mix::sfilter::sfilter_connect;
use crate::mix::sfsrc::{sfilter_createsource, sfilter_initsource};
use crate::mix::testutil::*;

#[test]
fn mixes_two_sources_and_grows_buffer() {
    let (mut s, heap) = snd_with_heap();
    let st = s.alloc(0x48, "mix");
    assert_eq!(sfilter_createmix(&mut s, st), 0);
    assert_eq!((s.r64(st), s.r64(st + 8)), (ADDR_MIXER, ADDR_MIXERRESTORE));
    let src = |s: &mut Snd, v: &[f32], port| {
        let d = floats(s, v, "d");
        let n = s.alloc(0x40, "src");
        sfilter_createsource(s, n);
        sfilter_initsource(s, n, d);
        assert_eq!(sfilter_connect(s, n, st, 1, port), 0);
    };
    src(&mut s, &[1.0, 2.0, 3.0, 4.0, 5.0], 1);
    src(&mut s, &[0.5, 0.25, 0.125, 1.0, 1.0], 2);
    let a = s.alloc(20, "a");
    let out = s.alloc(20, "out");
    assert_eq!(sfilter_mixer(&mut s, st, 2, a, out, 0), 2);
    assert_eq!(read_floats(&s, out, 2), vec![1.5, 2.25]);
    assert_eq!(s.r32(st + 0x40), 2);
    let b1 = s.r64(st + 0x38);
    assert_ne!(b1, 0);
    assert_eq!(sfilter_mixer(&mut s, st, 1, a, out, 0), 1, "smaller request keeps the buffer");
    assert_eq!(s.r64(st + 0x38), b1);
    assert_eq!(sfilter_mixer(&mut s, st, 2, a, out, 0), 2);
    assert_eq!(s.r32(st + 0x40), 2);
    assert_eq!(read_floats(&s, out, 2), vec![5.0, 6.0]);
    assert_eq!(s.ri32(heap + 0x1c), -1);
    sfilter_mixerrestore(&mut s, st);
    assert_eq!(s.ri32(heap + 0x1c), 0);
    assert_eq!(s.r64(st + 0x38), b1, "restore leaves the pointer");
}

#[test]
fn zero_from_an_input_stops() {
    let (mut s, _) = snd_with_heap();
    let st = s.alloc(0x48, "mix");
    sfilter_createmix(&mut s, st);
    let d = floats(&mut s, &[1.0], "d");
    let n = s.alloc(0x40, "src");
    sfilter_initsource(&mut s, n, d);
    sfilter_connect(&mut s, n, st, 1, 1);
    sfilter_connect(&mut s, n, st, 1, 2);
    let a = s.alloc(4, "a");
    assert_eq!(sfilter_mixer(&mut s, st, 0, a, a, 0), 0);
}
