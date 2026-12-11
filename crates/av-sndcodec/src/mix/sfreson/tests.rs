use super::*;
use crate::mix::testutil::*;

fn reson(s: &mut Snd, f: i32, rate: i32, bw: i32, g: i32) -> SndPtr {
    let st = s.alloc(0x60, "reson");
    s.memset(st, 0x33, 0x60);
    assert_eq!(sfilter_createreson(s, st), 0);
    let p = s.alloc(16, "p");
    for (k, v) in [f << 8, rate << 8, bw << 8, g].iter().enumerate() {
        s.wi32(p + 4 * k as u64, *v);
    }
    sfilter_modifyreson(s, st, p);
    st
}

#[test]
fn create_and_modify_fields() {
    let (mut s, _) = snd_with_heap();
    let st = reson(&mut s, 1000, 22050, 100, 256);
    assert_eq!(s.r64(st), ADDR_RESON);
    assert_eq!((s.r64(st + 0x50), s.r32(st + 0x58)), (0, 0));
    assert_eq!(s.ri32(st + 0x38), 22050);
    assert_eq!((s.rf32(st + 0x3c), s.rf32(st + 0x40)), (1000.0, 100.0));
    let r = s.rf32(st + 0x44);
    assert!(r > 0.98 && r < 1.0);
    assert!(s.rf32(st + 0x4c) > 0.0);
}

#[test]
fn rings_when_active_copies_when_not() {
    let (mut s, _) = snd_with_heap();
    let st = reson(&mut s, 1000, 22050, 100, 256);
    let mut v = vec![0f32; 8];
    v[0] = 1.0;
    source_into(&mut s, st, &v);
    let inp = s.alloc(32, "in");
    let out = s.alloc(32, "out");
    assert_eq!(sfilter_reson(&mut s, st, 8, inp, out, 0), 8);
    let y = read_floats(&s, out, 8);
    let g = s.rf32(st + 0x4c);
    assert_eq!(y[0], mulss(addss(1.0, DENORM), g));
    assert!(y[1] > 0.0);
    assert_eq!(s.rf32(st + 0x54), y[7]);
    assert_eq!(s.rf32(st + 0x58), y[6]);
    // freq above rate/2: plain bit copy.
    let st2 = reson(&mut s, 20000, 22050, 100, 256);
    let inp2 = floats(&mut s, &[f32::from_bits(0x7fc0_1234), 2.0], "in2");
    let out2 = s.alloc(8, "out2");
    s.w64(st2 + 0x10, 0);
    assert_eq!(sfilter_reson(&mut s, st2, 2, inp2, out2, 0), 2);
    assert_eq!(s.r32(out2), 0x7fc0_1234);
    assert_eq!(s.rf32(out2 + 4), 2.0);
}
