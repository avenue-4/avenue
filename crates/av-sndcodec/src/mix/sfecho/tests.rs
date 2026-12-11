use super::*;
use crate::mix::testutil::*;

fn echo(s: &mut Snd, fb_raw: i32, len_raw: i32) -> SndPtr {
    let st = s.alloc(0x58, "echo");
    assert_eq!(sfilter_createecho(s, st), 0);
    let p = s.alloc(12, "p");
    s.wi32(p, fb_raw);
    s.wi32(p + 4, len_raw << 8);
    s.wi32(p + 8, 0);
    sfilter_modifyecho(s, st, p);
    st
}

#[test]
fn create_modify_restore() {
    let (mut s, heap) = snd_with_heap();
    let st = echo(&mut s, 254, 16);
    assert_eq!((s.r64(st), s.r64(st + 8)), (ADDR_ECHO, ADDR_ECHORESTORE));
    assert_eq!(s.rf32(st + 0x50), mulss(127.0, f32::from_bits(0x3c01_0204)));
    assert_eq!(s.rf32(st + 0x54), -s.rf32(st + 0x50));
    let len = s.ri32(st + 0x4c);
    assert_eq!(len % 16, 0);
    assert!(len >= 16);
    let line = s.r64(st + 0x38);
    assert_eq!(line % 16, 0);
    assert!(line >= s.r64(st + 0x40) && line < s.r64(st + 0x40) + 16);
    assert_eq!(s.ri32(heap + 0x1c), -1, "one heap block");
    // A second modify frees the first block before allocating.
    let p = s.alloc(12, "p2");
    s.wi32(p + 4, 32 << 8);
    sfilter_modifyecho(&mut s, st, p);
    assert_eq!(s.ri32(heap + 0x1c), -1);
    assert_eq!(s.rf32(st + 0x50), 0.0);
    sfilter_echorestore(&mut s, st);
    assert_eq!((s.r64(st + 0x38), s.r64(st + 0x40)), (0, 0));
    assert_eq!(s.ri32(heap + 0x1c), 0);
    sfilter_echorestore(&mut s, st);
}

#[test]
fn delay_line_feeds_back_and_wraps() {
    let (mut s, _) = snd_with_heap();
    let st = echo(&mut s, 254, 16);
    let len = s.ri32(st + 0x4c).wrap::<usize>();
    let fb = s.rf32(st + 0x50);
    let mix = s.rf32(st + 0x54);
    let mut data = vec![0f32; 2 * len];
    data[0] = 1.0;
    source_into(&mut s, st, &data);
    let inp = s.alloc(8 * len, "in");
    let out = s.alloc(8 * len, "out");
    assert_eq!(sfilter_echo(&mut s, st, 2 * len.trunc::<u32>(), inp, out, 0), 2 * len.trunc::<u32>());
    let y = read_floats(&s, out, 2 * len);
    let x0 = addss(1.0, DENORM);
    assert_eq!(y[0], mulss(mix, x0));
    // One line later the stored sample comes back: out = mix*(fb*x0 + eps) + x0.
    let x1 = addss(addss(0.0, mulss(fb, x0)), DENORM);
    assert_eq!(y[len], addss(mulss(mix, x1), x0));
    assert_eq!(s.ri32(st + 0x48), len.trunc::<i32>(), "position at the end, wrapped on the next call");
    assert_eq!(sfilter_echo(&mut s, st, 0, inp, out, 0), 0);
}
