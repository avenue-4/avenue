use super::*;
use crate::Snd;
use crate::mix::testutil::{floats, read_floats};
use framework::cast::*;

fn block(s: &mut Snd, len: usize, wpos: i32, rpos: i32) -> (SndPtr, SndPtr) {
    let fb = s.alloc(0x30, "fb");
    let buf = floats(s, &(0..len).map(|i| i.to_f32_lossy() * 10.0).collect::<Vec<_>>(), "line");
    s.w64(fb + sndfb::BUF, buf);
    s.wi32(fb + sndfb::WPOS, wpos);
    s.wi32(fb + sndfb::RPOS, rpos);
    s.wf32(fb + sndfb::G, 0.5);
    s.wf32(fb + sndfb::NEGG, -0.5);
    s.wf32(fb + sndfb::LP, 1.0);
    s.wf32(fb + sndfb::LPFB, 0.25);
    s.wf32(fb + sndfb::LPIN, 0.75);
    (fb, buf)
}

#[test]
fn allpass_then_lowpass_with_descending_cursors() {
    let mut s = Snd::new();
    let (fb, buf) = block(&mut s, 5, 5, 3);
    let inp = floats(&mut s, &[2.0, 4.0], "in");
    let out = s.alloc(8, "out");
    mixi_reverbblock(&mut s, fb, 2, inp, out);
    // frame 0: x = 2 (+1e-30 vanishes), y = -1 + buf[2] = 19, w = 9.5 + 2 = 11.5 at buf[4],
    // lp = 1*0.25 + 0.75*11.5 = 8.875 over buf[4].
    // frame 1: x = 4, y = -2 + buf[1] = 8, w = 8 at buf[3], lp = 8.875*0.25 + 6 = 8.21875.
    assert_eq!(read_floats(&s, out, 2), vec![19.0, 8.0]);
    assert_eq!(read_floats(&s, buf, 5), vec![0.0, 10.0, 20.0, 8.21875, 8.875]);
    assert_eq!(s.rf32(fb + sndfb::LP), 8.21875);
    // The positions are the caller's to move: unchanged.
    assert_eq!((s.ri32(fb + sndfb::WPOS), s.ri32(fb + sndfb::RPOS)), (5, 3));
}

#[test]
fn in_place_and_empty_blocks() {
    let mut s = Snd::new();
    let (fb, buf) = block(&mut s, 3, 3, 3);
    let io = floats(&mut s, &[1.0], "io");
    mixi_reverbblock(&mut s, fb, 0, io, io);
    mixi_reverbblock(&mut s, fb, -4, io, io);
    assert_eq!(read_floats(&s, buf, 3), vec![0.0, 10.0, 20.0]);
    assert_eq!(s.rf32(io), 1.0);
    // Same read and write cell: y reads buf[2] before it is written.
    mixi_reverbblock(&mut s, fb, 1, io, io);
    assert_eq!(s.rf32(io), 19.5);
    assert_eq!(s.rf32(buf + 8), mulss(1.0, 0.25) + mulss(0.75, addss(mulss(0.5, 19.5), 1.0)));
}

#[test]
fn the_antidenormal_bias_reaches_silence() {
    let mut s = Snd::new();
    let (fb, buf) = block(&mut s, 2, 2, 2);
    s.memset(buf, 0, 8);
    s.wf32(fb + sndfb::LP, 0.0);
    let io = floats(&mut s, &[0.0], "io");
    mixi_reverbblock(&mut s, fb, 1, io, io);
    assert_eq!(s.rf32(io), -0.5 * ANTIDENORMAL);
    assert!(s.rf32(buf + 4) != 0.0);
}
