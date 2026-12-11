//! Unit tests of saems.c part 1 (S09): each evaluator over a component built in `Mem` at the
//! binary's layout, and createinstance / reorder / updatemodule / destroyinstance on a synthetic
//! module. Expected values follow the machine code cited in each function's doc comment.

use super::*;
use crate::globals::{AEMSCOMPINFO, SNDAEMS, sndaems as ga};
use crate::mem::IMAGE_BASE;
use crate::test_util::heap;
use std::cell::RefCell;

const PERIOD: i32 = 10;

/// An instance with the library heap and `_sndaems+4` = 10 ms.
fn snd() -> Snd {
    let mut s = Snd::new();
    heap(&mut s);
    s.wi32(SNDAEMS + ga::PERIOD, PERIOD);
    s
}

/// A component of type `ty` with `nin` inputs, its static params (offset, i32) and an
/// optional private area of `priv_len` bytes. Returns (comp, static).
fn comp(s: &mut Snd, ty: u8, nin: u8, params: &[(u64, i32)], priv_len: usize) -> (SndPtr, SndPtr) {
    let sp = s.alloc(0x40, "static");
    s.w8(sp + st::TYPE, ty);
    s.w8(sp + st::NIN, nin);
    for &(o, v) in params {
        s.wi32(sp + o, v);
    }
    let c = s.alloc(comp::SIZE.wrap::<usize>(), "comp");
    s.w64(c, sp);
    let ip = s.alloc(4 * 20, "inputs");
    s.w64(c + comp::INPUTS, ip);
    if priv_len > 0 {
        let p = s.alloc(priv_len, "private");
        s.w64(c + 0x28, p);
    }
    (c, sp)
}

fn set_in(s: &mut Snd, c: SndPtr, k: u64, v: i32) {
    let ip = s.r64(c + comp::INPUTS);
    s.wi32(ip + 4 * k, v);
}
fn out(s: &Snd, c: SndPtr) -> i32 {
    s.ri32(c + 0x20)
}

fn panics(f: impl FnOnce() + std::panic::UnwindSafe) -> String {
    crate::panic_text(&*std::panic::catch_unwind(f).expect_err("expected a panic"))
}

#[test]
fn compinfo_dispatch_covers_every_type() {
    let s = snd();
    crate::cmn::register();
    for ty in 1..=32u64 {
        let f = s.r64(AEMSCOMPINFO + 16 * ty);
        if f != 0 {
            assert!(AEMS_COMP.find(f).is_some(), "type {ty}: {f:#x}");
        }
    }
    assert_eq!(s.r64(AEMSCOMPINFO + 16 * 26), 0);
    assert_eq!(s.r16(AEMSCOMPINFO + 16 * 10 + 0xc), 2, "demux: array output");
    assert_eq!(s.r16(AEMSCOMPINFO + 16 * 20 + 0xc), 0, "static: the static's value");
    assert!(CLIENT_100HZ.find(ADDR_TIMERUPDATE).is_some());
}

#[test]
fn trigger_is_a_two_update_pulse() {
    let mut s = snd();
    let (c, _) = comp(&mut s, 2, 0, &[], 0);
    aemsi_updatetrigger(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x24)), (0, 0), "no output: nothing");
    s.wi32(c + 0x20, 3);
    aemsi_updatetrigger(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x24)), (3, 1));
    aemsi_updatetrigger(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x24)), (0, 0));
    aemsi_updateinparam(&mut s, c, 0);
    aemsi_updatestatic(&mut s, c, 0);
}

#[test]
fn rangetrig_arms_holds_and_disarms() {
    let mut s = snd();
    let (c, _) = comp(&mut s, 5, 1, &[(0x10, 10), (0x14, 20), (0x18, 0), (0x1c, 5)], 0);
    set_in(&mut s, c, 0, 15);
    aemsi_updaterangetrig(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x24), s.ri32(c + 0x28)), (1, 1, 1));
    aemsi_updaterangetrig(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x24)), (1, 0), "hold counts down");
    aemsi_updaterangetrig(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x28)), (0, 1), "outside the off range: output drops");
    set_in(&mut s, c, 0, 3);
    aemsi_updaterangetrig(&mut s, c, 0);
    assert_eq!(s.ri32(c + 0x28), 0, "inside [p18, p1c] while armed disarms");
}

/// An envelope static: segments (dur, level) at p10, count p18, release p1a, start p1c.
fn envelope(s: &mut Snd, segs: &[(i32, i32)], rel: i16, start: i32) -> SndPtr {
    let (c, sp) = comp(s, 6, 1, &[(0x1c, start)], 0);
    let t = s.alloc(8 * segs.len(), "segs");
    for (k, &(d, l)) in segs.iter().enumerate() {
        s.wi32(t + 8 * k as u64, d);
        s.wi32(t + 8 * k as u64 + 4, l);
    }
    s.w64(sp + 0x10, t);
    s.wi16(sp + 0x18, segs.len().trunc::<i16>());
    s.wi16(sp + 0x1a, rel);
    c
}

#[test]
fn envelope_attack_interpolates_and_advances() {
    let mut s = snd();
    let c = envelope(&mut s, &[(40, 1000), (20, 0)], 2, 100);
    set_in(&mut s, c, 0, 1);
    aemsi_updateenvelope(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x2c), s.r16(c + 0x2a)), (100, 100, 1), "gate on: start level");
    aemsi_updateenvelope(&mut s, c, 0);
    // t = 10 of 40: 100 + ((900 * ((10 << 32) / 40)) >> 32) = 325
    assert_eq!((out(&s, c), s.ri32(c + 0x24)), (325, 10));
    aemsi_updateenvelope(&mut s, c, 0);
    aemsi_updateenvelope(&mut s, c, 0);
    assert_eq!(out(&s, c), 775);
    aemsi_updateenvelope(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri16(c + 0x28), s.ri32(c + 0x2c), s.ri32(c + 0x24)), (1000, 1, 1000, 0), "segment done");
    aemsi_updateenvelope(&mut s, c, 0);
    assert_eq!(out(&s, c), 500);
    aemsi_updateenvelope(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri16(c + 0x28)), (0, 2), "last segment ends at 0");
    aemsi_updateenvelope(&mut s, c, 0);
    assert_eq!(out(&s, c), 0, "past the segments with gate 1: 0");
    set_in(&mut s, c, 0, 2);
    s.wi32(c + 0x20, 77);
    aemsi_updateenvelope(&mut s, c, 0);
    assert_eq!((out(&s, c), s.r16(c + 0x2a)), (77, 2), "hold keeps the level");
    set_in(&mut s, c, 0, 9);
    aemsi_updateenvelope(&mut s, c, 0);
    assert_eq!(out(&s, c), 0, "unknown gate: off");
}

#[test]
fn envelope_release_jumps_to_the_release_segment() {
    let mut s = snd();
    let c = envelope(&mut s, &[(40, 1000), (20, 600), (30, 0)], 3, 0);
    set_in(&mut s, c, 0, 3);
    aemsi_updateenvelope(&mut s, c, 0);
    // release segment p1a - 1 = 2, level of the previous one
    assert_eq!((s.ri16(c + 0x28), out(&s, c), s.ri32(c + 0x2c), s.r16(c + 0x2a)), (2, 600, 600, 3));
    aemsi_updateenvelope(&mut s, c, 0);
    assert_eq!(out(&s, c), 400, "then runs it: 600 + (-600 * 10/30)");
    // a zero-duration segment reached with a negative elapsed time divides by 0: SIGFPE
    let mut s = snd();
    let c = envelope(&mut s, &[(0, 5)], 1, 0);
    set_in(&mut s, c, 0, 1);
    s.w16(c + 0x2a, 1);
    s.wi32(c + 0x24, -100);
    let e = panics(std::panic::AssertUnwindSafe(|| aemsi_updateenvelope(&mut s, c, 0)));
    assert!(e.contains("aemsi_updateenvelope"), "{e}");
}

#[test]
fn counter_loads_steps_and_wraps() {
    let mut s = snd();
    let (c, sp) = comp(&mut s, 7, 2, &[(0x10, 1), (0x14, 3)], 0);
    s.w8(sp + 0x18, 1);
    set_in(&mut s, c, 1, 2);
    aemsi_updatecounter(&mut s, c, 0);
    assert_eq!(out(&s, c), 2, "input 1 in range loads");
    set_in(&mut s, c, 1, 99);
    set_in(&mut s, c, 0, 1);
    aemsi_updatecounter(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x24)), (3, 1));
    aemsi_updatecounter(&mut s, c, 0);
    assert_eq!(out(&s, c), 3, "no edge: no step");
    set_in(&mut s, c, 0, 0);
    aemsi_updatecounter(&mut s, c, 0);
    set_in(&mut s, c, 0, 1);
    aemsi_updatecounter(&mut s, c, 0);
    assert_eq!(out(&s, c), 1, "at the top: wraps to p10");
    s.w8(sp + 0x18, 0);
    s.wi32(c + 0x24, 0);
    aemsi_updatecounter(&mut s, c, 0);
    assert_eq!(out(&s, c), 3, "down at the bottom: wraps to p14");
    s.wi32(c + 0x24, 0);
    aemsi_updatecounter(&mut s, c, 0);
    assert_eq!(out(&s, c), 2);
}

#[test]
fn random_modes_draw_from_isndrandom() {
    let mut s = snd();
    crate::cmn::srandom::sndi_randomseed(&mut s, 1234);
    let mut r = s.clone();
    // mode 1: uniform
    let (c, sp) = comp(&mut s, 8, 1, &[(0x10, 5), (0x14, 9)], 0);
    s.w8(sp + 0x20, 1);
    set_in(&mut s, c, 0, 1);
    aemsi_updaterandom(&mut s, c, 0);
    let x = isnd_random(&mut r);
    assert_eq!((out(&s, c), s.ri32(c + 0x34)), ((x % 5).cast_signed() + 5, 1));
    aemsi_updaterandom(&mut s, c, 0);
    assert_eq!(s.mem.r32(crate::globals::SNDIRANDSEED), r.mem.r32(crate::globals::SNDIRANDSEED), "no edge: no draw");
    // mode 0: weighted
    let (c, sp) = comp(&mut s, 8, 1, &[(0x10, 0), (0x14, 2)], 0);
    let w = s.alloc_bytes(vec![30, 30, 40], "weights");
    s.w64(sp + 0x18, w);
    set_in(&mut s, c, 0, 1);
    aemsi_updaterandom(&mut s, c, 0);
    let x = (isnd_random(&mut r) % 100).cast_signed();
    let want = if x < 30 {
        0
    } else if x < 60 {
        1
    } else {
        2
    };
    assert_eq!(out(&s, c), want);
    // mode 2: no repeat; the first pick from an unused table is the drawn index
    let (c, sp) = comp(&mut s, 8, 1, &[(0x10, 0), (0x14, 3)], 8);
    s.w8(sp + 0x20, 2);
    set_in(&mut s, c, 0, 1);
    s.wi16(c + 0x30, 0);
    let cnt = s.r64(c + 0x28);
    s.memset(cnt, 0, 8); // counts 0 == round 0: every slot used this round
    for k in 0..4 {
        s.w16(cnt + 2 * k, 1);
    }
    let x = u64::from(isnd_random(&mut r) % 4);
    aemsi_updaterandom(&mut s, c, 0);
    assert_eq!(out(&s, c), x.trunc::<i32>());
    assert_eq!(s.r16(cnt + 2 * x), 2, "its count goes up");
    // range 0 (p14 + 1 - p10 == 0) divides by zero
    let (c, sp) = comp(&mut s, 8, 1, &[(0x10, 1), (0x14, 0)], 0);
    s.w8(sp + 0x20, 1);
    set_in(&mut s, c, 0, 1);
    let e = panics(std::panic::AssertUnwindSafe(|| aemsi_updaterandom(&mut s, c, 0)));
    assert!(e.contains("aemsi_updaterandom"), "{e}");
}

#[test]
fn mux_demux_add_subtract_multiply() {
    let mut s = snd();
    let (c, _) = comp(&mut s, 9, 3, &[], 0);
    set_in(&mut s, c, 1, 11);
    set_in(&mut s, c, 2, 22);
    aemsi_updatemux(&mut s, c, 0);
    assert_eq!(out(&s, c), 0, "selector 0");
    set_in(&mut s, c, 0, 2);
    aemsi_updatemux(&mut s, c, 0);
    assert_eq!(out(&s, c), 22);

    let (c, _) = comp(&mut s, 10, 2, &[(0x10, 3)], 0);
    let o = s.alloc(12, "demux out");
    s.w64(c + 0x20, o);
    set_in(&mut s, c, 0, 2);
    set_in(&mut s, c, 1, 7);
    s.wi32(o, 5);
    aemsi_updatedemux(&mut s, c, 0);
    assert_eq!((s.ri32(o), s.ri32(o + 4), s.ri32(o + 8)), (0, 7, 0));
    set_in(&mut s, c, 0, 0);
    aemsi_updatedemux(&mut s, c, 0);
    assert_eq!(s.ri32(o + 4), 0, "selector 0 matches no output (u32 -1)");

    let (c, _) = comp(&mut s, 11, 3, &[(0x10, 3), (0x14, 50)], 0);
    for (k, v) in [10, 20, 5].into_iter().enumerate() {
        set_in(&mut s, c, k as u64, v);
    }
    aemsi_updateadd(&mut s, c, 0);
    assert_eq!(out(&s, c), 35);
    set_in(&mut s, c, 2, 25);
    aemsi_updateadd(&mut s, c, 0);
    assert_eq!(out(&s, c), 50, "capped at p14");

    let (c, _) = comp(&mut s, 12, 2, &[(0x10, -5)], 0);
    set_in(&mut s, c, 0, 3);
    set_in(&mut s, c, 1, 4);
    aemsi_updatesubtract(&mut s, c, 0);
    assert_eq!(out(&s, c), -1);
    set_in(&mut s, c, 1, 40);
    aemsi_updatesubtract(&mut s, c, 0);
    assert_eq!(out(&s, c), -5, "floored at p10");

    let (c, _) = comp(&mut s, 14, 2, &[(0x10, 100)], 0);
    set_in(&mut s, c, 0, 6);
    set_in(&mut s, c, 1, 7);
    aemsi_updatemultiply(&mut s, c, 0);
    assert_eq!(out(&s, c), 42);
    set_in(&mut s, c, 1, 70);
    aemsi_updatemultiply(&mut s, c, 0);
    assert_eq!(out(&s, c), 100);
    set_in(&mut s, c, 0, 0x1_0000);
    set_in(&mut s, c, 1, 0x1_0000);
    aemsi_updatemultiply(&mut s, c, 0);
    assert_eq!(out(&s, c), 0, "32-bit wrap");
}

#[test]
fn scale_divide_modulo() {
    let mut s = snd();
    let (c, _) = comp(&mut s, 13, 3, &[(0x10, 100), (0x14, 3)], 0);
    set_in(&mut s, c, 0, 1000);
    set_in(&mut s, c, 1, 50);
    set_in(&mut s, c, 2, 30);
    aemsi_updatescale(&mut s, c, 0);
    assert_eq!(out(&s, c), 150, "1000 * 50 / 100 * 30 / 100");
    set_in(&mut s, c, 1, -1);
    aemsi_updatescale(&mut s, c, 0);
    // (u32)-1 * 1000 / 100 = 42949672950 -> low 32 bits 0xfffffc18 -> * 30 / 100 (signed 64)
    let v = (0xffff_ffffu64.cast_signed() * 1000 / 100).trunc::<i32>();
    let v = (i64::from(30u32) * i64::from(v) / 100).trunc::<i32>();
    assert_eq!(out(&s, c), v);
    let (c0, _) = comp(&mut s, 13, 2, &[(0x10, 0), (0x14, 2)], 0);
    let e = panics(std::panic::AssertUnwindSafe(|| aemsi_updatescale(&mut s, c0, 0)));
    assert!(e.contains("aemsi_updatescale"), "{e}");

    let (c, _) = comp(&mut s, 15, 2, &[], 0);
    set_in(&mut s, c, 0, -10);
    set_in(&mut s, c, 1, 3);
    aemsi_updatedivide(&mut s, c, 0);
    assert_eq!(s.r32(c + 0x20), 0xffff_fff6 / 3, "unsigned");
    set_in(&mut s, c, 1, 0);
    aemsi_updatedivide(&mut s, c, 0);
    assert_eq!(out(&s, c), 0, "guarded");

    let (c, _) = comp(&mut s, 16, 2, &[], 0);
    set_in(&mut s, c, 0, -10);
    set_in(&mut s, c, 1, 7);
    aemsi_updatemodulo(&mut s, c, 0);
    assert_eq!(s.r32(c + 0x20), 0xffff_fff6 % 7);
    set_in(&mut s, c, 1, 0);
    let e = panics(std::panic::AssertUnwindSafe(|| aemsi_updatemodulo(&mut s, c, 0)));
    assert!(e.contains("aemsi_updatemodulo"), "unguarded: {e}");
}

#[test]
fn tables_clamp_and_index() {
    let mut s = snd();
    let (c, sp) = comp(&mut s, 17, 1, &[], 0);
    let t = s.alloc_bytes([10i16, 20, 30, 40, 50].iter().flat_map(|v| v.to_le_bytes()).collect(), "t");
    s.w64(sp + 0x10, t);
    s.wi16(sp + 0x18, 5);
    s.wi16(sp + 0x1a, 0);
    s.wi16(sp + 0x1c, 100);
    for (v, want) in [(-5, 10), (0, 10), (49, 20), (50, 30), (100, 50), (1000, 50)] {
        set_in(&mut s, c, 0, v);
        aemsi_updatetable(&mut s, c, 0);
        assert_eq!(out(&s, c), want, "in {v}");
    }
    s.wi16(sp + 0x1c, 0);
    let e = panics(std::panic::AssertUnwindSafe(|| aemsi_updatetable(&mut s, c, 0)));
    assert!(e.contains("aemsi_updatetable"), "{e}");

    let (c, sp) = comp(&mut s, 30, 1, &[(0x18, 4), (0x1c, 0), (0x20, 99), (0x24, 1)], 0);
    let t = s.alloc_bytes(vec![1, 0xfe, 3, 4, 5, 6, 7, 8], "t8");
    s.w64(sp + 0x10, t);
    set_in(&mut s, c, 0, 30);
    aemsi_updatetable2(&mut s, c, 0);
    assert_eq!(out(&s, c), -2, "30 * 4 / 100 = 1, i8 0xfe");
    s.wi32(sp + 0x24, 2);
    set_in(&mut s, c, 0, 500);
    aemsi_updatetable2(&mut s, c, 0);
    assert_eq!(out(&s, c), 0x0807, "clamped to 99: 99 * 4 / 100 = 3, the i16 at +6");
    s.wi32(sp + 0x24, 4);
    set_in(&mut s, c, 0, 25);
    aemsi_updatetable2(&mut s, c, 0);
    assert_eq!(out(&s, c), 0x0807_0605, "25 * 4 / 100 = 1: the i32 at +4");
}

#[test]
fn delaytrig_fires_after_the_delay() {
    let mut s = snd();
    let (c, _) = comp(&mut s, 18, 2, &[(0x10, 1000)], 0);
    s.wi32(c + 0x24, -1);
    set_in(&mut s, c, 1, 20);
    aemsi_updatedelaytrig(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x24)), (0, -1), "idle");
    set_in(&mut s, c, 0, 1);
    aemsi_updatedelaytrig(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x24), s.ri32(c + 0x28)), (0, 10, 1), "edge restarts");
    aemsi_updatedelaytrig(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x24)), (0, 20));
    aemsi_updatedelaytrig(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x24)), (1, 30), "reached: fires");
    aemsi_updatedelaytrig(&mut s, c, 0);
    assert_eq!((out(&s, c), s.ri32(c + 0x24)), (0, -1), "past: stops (64-bit store)");
}

#[test]
fn delayline_reads_back_the_delayed_sample() {
    let mut s = snd();
    let (c, _) = comp(&mut s, 19, 2, &[(0x10, 40)], 16);
    let b = s.r64(c + 0x28);
    s.w64(c + 0x30, b);
    s.w64(c + 0x38, b);
    set_in(&mut s, c, 1, 20); // 2 ticks
    let mut outs = vec![];
    for v in 1..=7 {
        set_in(&mut s, c, 0, v * 100);
        aemsi_updatedelayline(&mut s, c, 0);
        outs.push(out(&s, c));
    }
    // ring of 40 / 10 = 4 samples; the first write lands at base + 2
    assert_eq!(s.r64(c + 0x30), b + 6);
    assert_eq!(&outs[3..], &[200, 300, 400, 500]);
    s.wi32(SNDAEMS + ga::PERIOD, 0);
    let e = panics(std::panic::AssertUnwindSafe(|| aemsi_updatedelayline(&mut s, c, 0)));
    assert!(e.contains("aemsi_updatedelayline"), "{e}");
}

#[test]
fn oscillator_waves() {
    let mut s = snd();
    let (c, sp) = comp(&mut s, 21, 2, &[], 0);
    s.w8(c + 8, 2);
    set_in(&mut s, c, 0, 100); // period in ms
    set_in(&mut s, c, 1, 1000); // amplitude
    s.w16(sp + 0x10, 1); // square
    s.w16(sp + 0x12, 1);
    aemsi_updateoscillator(&mut s, c, 0);
    assert_eq!(s.r16(c + 0x24), ((10u32 << 16) / 100).trunc::<u16>(), "phase step");
    assert_eq!((s.r32(c + 0x28), out(&s, c)), (6553, 0));
    s.w32(c + 0x28, 0x8000);
    aemsi_updateoscillator(&mut s, c, 0);
    assert_eq!(out(&s, c), 1000);
    s.w16(sp + 0x12, 0);
    s.w32(c + 0x28, 0);
    aemsi_updateoscillator(&mut s, c, 0);
    assert_eq!(out(&s, c), -1000, "bipolar square low half");
    // saw, unipolar: phase * amp >> 16
    s.w16(sp + 0x10, 2);
    s.w16(sp + 0x12, 1);
    s.w32(c + 0x28, 0);
    aemsi_updateoscillator(&mut s, c, 0);
    assert_eq!(out(&s, c), (6553 * 1000) >> 16);
    s.w16(sp + 0x12, 0);
    s.w32(c + 0x28, 0);
    aemsi_updateoscillator(&mut s, c, 0);
    assert_eq!(out(&s, c), ((6553 * 1000) >> 15) - 1000);
    // triangle
    s.w16(sp + 0x10, 3);
    s.w32(c + 0x28, 0xc000 - 6553);
    aemsi_updateoscillator(&mut s, c, 0);
    assert_eq!(out(&s, c), ((0x4000 * 1000) >> 14) - 1000, "bipolar");
    s.w16(sp + 0x12, 1);
    s.w32(c + 0x28, 0xc000 - 6553);
    aemsi_updateoscillator(&mut s, c, 0);
    assert_eq!(out(&s, c), (0x4000 * 1000) >> 15);
    // sine, phase wraps at 0x1_0000
    s.w16(sp + 0x10, 0);
    s.w16(sp + 0x12, 0);
    s.w32(c + 0x28, 0xffff);
    aemsi_updateoscillator(&mut s, c, 0);
    let ph = 0xffff + 6553 - 0x1_0000;
    assert_eq!(s.r32(c + 0x28), ph);
    let want = ((isnd_sin(&s, ph >> 6).cast_unsigned()).wrapping_mul(1000) >> 16).cast_signed();
    assert_eq!(out(&s, c), want);
    s.w16(sp + 0x12, 1);
    s.w32(c + 0x28, 0xffff);
    aemsi_updateoscillator(&mut s, c, 0);
    assert_eq!(out(&s, c), (want + 1000) >> 1, "unipolar sine");
    // not two inputs connected: the step is kept; unknown wave: output untouched
    s.w8(c + 8, 1);
    set_in(&mut s, c, 0, 1);
    s.w16(sp + 0x10, 7);
    s.wi32(c + 0x20, 55);
    aemsi_updateoscillator(&mut s, c, 0);
    assert_eq!((s.r16(c + 0x24), out(&s, c)), (6553, 55));
    s.w8(c + 8, 2);
    set_in(&mut s, c, 0, 0);
    aemsi_updateoscillator(&mut s, c, 0);
    assert_eq!(s.r16(c + 0x24), 0xffff, "period 0 -> 1: step capped");
}

#[test]
fn warp_max_min_stategen_merge() {
    let mut s = snd();
    let (c, _) = comp(&mut s, 22, 1, &[], 0);
    set_in(&mut s, c, 0, -9);
    aemsi_updatewarp(&mut s, c, 0);
    assert_eq!(out(&s, c), -9);

    let (c, _) = comp(&mut s, 23, 3, &[(0x10, 3)], 0);
    for (k, v) in [-4, -2, -8].into_iter().enumerate() {
        set_in(&mut s, c, k as u64, v);
    }
    aemsi_updatemax(&mut s, c, 0);
    assert_eq!(out(&s, c), 0, "max starts at 0");
    aemsi_updatemin(&mut s, c, 0);
    assert_eq!(out(&s, c), -8);
    let (c0, _) = comp(&mut s, 24, 0, &[(0x10, 0)], 0);
    aemsi_updatemin(&mut s, c0, 0);
    assert_eq!(out(&s, c0), i32::MAX);

    let (c, sp) = comp(&mut s, 25, 2, &[(0x10, 2)], 8);
    let t = s.alloc_bytes([7i16, 9].iter().flat_map(|v| v.to_le_bytes()).collect(), "states");
    s.w64(sp + 0x18, t);
    set_in(&mut s, c, 1, 0x1_0005);
    aemsi_updatestategen(&mut s, c, 0);
    assert_eq!(out(&s, c), 9);
    let prev = s.r64(c + 0x28);
    assert_eq!(s.r16(prev + 2), 5, "low half kept");
    s.wi32(c + 0x20, 0);
    aemsi_updatestategen(&mut s, c, 0);
    assert_eq!(out(&s, c), 0, "no edge");

    let (c, _) = comp(&mut s, 32, 2, &[], 0);
    sndaemsi_updatemerge(&mut s, c, 0);
    assert_eq!(out(&s, c), 0);
    set_in(&mut s, c, 1, 3);
    sndaemsi_updatemerge(&mut s, c, 0);
    assert_eq!(out(&s, c), 1);
    sndaemsi_updatemerge(&mut s, c, 0);
    assert_eq!(out(&s, c), 0, "the update after a pulse clears it");
}

#[test]
fn ramp_reaches_the_target() {
    let mut s = snd();
    let (c, _) = comp(&mut s, 31, 3, &[], 0);
    let a = (c + 0x30 + 7) & !7;
    s.w64(c + 0x48, a);
    s.w64(c + 0x50, a + 8);
    set_in(&mut s, c, 0, 40); // 40 ms
    set_in(&mut s, c, 1, 1 << 12); // rate multiplier (x * step >> 36)
    set_in(&mut s, c, 2, 100);
    sndaemsi_updateramp(&mut s, c, 0);
    assert_eq!((s.ri32(c + 0x28), s.ri32(c + 0x2c), s.ri32(c + 0x24)), (0, 100, 40));
    assert_eq!(s.ri64(a), ((i64::from(PERIOD) * 100) << 24) / 40);
    let mut seen = vec![];
    for _ in 0..6 {
        sndaemsi_updateramp(&mut s, c, 0);
        seen.push(out(&s, c));
    }
    assert_eq!(seen, vec![25, 50, 75, 100, 100, 100]);
    set_in(&mut s, c, 0, 0);
    set_in(&mut s, c, 2, 7);
    sndaemsi_updateramp(&mut s, c, 0);
    assert_eq!(out(&s, c), 7, "time 0 jumps");
}

thread_local! { static CALLS: RefCell<Vec<(&'static str, i64)>> = const { RefCell::new(Vec::new()) }; }
fn ev(s: &mut Snd, e: SndPtr) -> i32 {
    let v = i64::from(s.ri32(e)) * 1000 + i64::from(s.ri32(e + 4));
    CALLS.with(|l| l.borrow_mut().push(("event", v)));
    0
}
fn send(s: &mut Snd, id: i32, e: SndPtr) {
    let v = i64::from(id) * 1000 + i64::from(s.ri32(e + 8));
    CALLS.with(|l| l.borrow_mut().push(("send", v)));
}
fn hook_a(_: &mut Snd, c: SndPtr) {
    CALLS.with(|l| l.borrow_mut().push(("a", c.cast_signed())));
}
fn hook_b(_: &mut Snd, c: SndPtr) {
    CALLS.with(|l| l.borrow_mut().push(("b", c.cast_signed())));
}
fn hook_c(_: &mut Snd, c: SndPtr) {
    CALLS.with(|l| l.borrow_mut().push(("c", c.cast_signed())));
}
fn calls() -> Vec<(&'static str, i64)> {
    CALLS.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

#[test]
fn send_fires_the_event_and_the_callbacks_on_change() {
    let mut s = snd();
    AEMS_EVENT.register(0x7509_0001, ev);
    AEMS_SEND.register(0x7509_0002, send);
    let real = s.r64(SNDAEMS_BEGINEVENT);
    assert_eq!(real, IMAGE_BASE + 0x8e_a4fd);
    s.w64(SNDAEMS_BEGINEVENT, 0x7509_0001);
    s.w8(SNDAEMS + ga::NSENDS, 2);
    s.w64(SNDAEMS + ga::SENDS, 0x7509_0002);
    s.w64(SNDAEMS + ga::SENDS + 8, 0x7509_0002);
    let (c, _) = comp(&mut s, 29, 2, &[(0x10, 2), (0x14, 42)], 8);
    s.wi32(c + 0x24, 3);
    calls();
    sndaemsi_updatesend(&mut s, c, 0);
    assert!(calls().is_empty(), "unchanged inputs: nothing");
    set_in(&mut s, c, 0, 5);
    set_in(&mut s, c, 1, 6);
    sndaemsi_updatesend(&mut s, c, 0);
    assert_eq!(calls(), vec![("event", 42005), ("send", 3006), ("send", 3006)]);
    sndaemsi_updatesend(&mut s, c, 0);
    assert_eq!(calls(), [] as [(&str, i64); 0]);
}

#[test]
fn player_dispatches_by_patch_range_and_clamps() {
    let mut s = snd();
    AEMS_PLAYER.register(0x7509_0011, hook_a);
    AEMS_PLAYER.register(0x7509_0012, hook_b);
    AEMS_PLAYER.register(0x7509_0013, hook_c);
    s.w64(SNDAEMS + ga::PLAYER_8000, 0x7509_0011);
    s.w64(SNDAEMS + ga::PLAYER_BANK, 0x7509_0012);
    s.w64(SNDAEMS + ga::PLAYER_STREAM, 0x7509_0013);
    let (c, sp) = comp(&mut s, 4, 11, &[], 0);
    let pl = s.alloc(16, "patches");
    let e = s.alloc_bytes(vec![0x01, 0x40, 0, 0, 0x02, 0xc0, 0, 0, 0x03, 0x80, 0, 0], "entries");
    s.w64(pl, e);
    s.wi16(pl + 8, 3);
    s.w64(sp + 0x10, pl);
    set_in(&mut s, c, 0, 0x12345);
    set_in(&mut s, c, 2, 0x9000);
    set_in(&mut s, c, 7, 1);
    set_in(&mut s, c, 6, 1);
    calls();
    sndaemsi_updateplayer(&mut s, c, 0);
    assert_eq!((inp(&s, c, 0), inp(&s, c, 2)), (0xffff, 0x7fff));
    assert_eq!((s.r16(c + 0x40), calls()), (0xc002, vec![("c", c.cast_signed())]));
    set_in(&mut s, c, 6, 99);
    s.w16(c + 0x40, 0);
    sndaemsi_updateplayer(&mut s, c, 0);
    assert_eq!((s.r16(c + 0x40), calls()), (0x8003, vec![("a", c.cast_signed())]), "index clamped to the last");
    s.w8(c + 0x42, 1);
    s.w16(c + 0x40, 0x4001);
    sndaemsi_updateplayer(&mut s, c, 0);
    assert_eq!(calls(), vec![("b", c.cast_signed())], "running: keeps +0x40");
    s.w16(c + 0x40, 0x3fff);
    sndaemsi_updateplayer(&mut s, c, 0);
    assert!(calls().is_empty(), "below 0x4000: no player");
}

#[test]
fn component_value_and_address_by_kind() {
    let mut s = snd();
    let (c, sp) = comp(&mut s, 20, 0, &[(0x10, 77)], 0);
    assert_eq!((aemsi_getcomponentvalue(&mut s, c, 3), aemsi_getcomponentvaladdr(&s, c, 3)), (77, sp + 0x10));
    let (c, _) = comp(&mut s, 11, 0, &[], 0);
    s.wi32(c + 0x20, 5);
    s.wi32(c + 0x28, 6);
    assert_eq!(aemsi_getcomponentvalue(&mut s, c, -1), 5);
    assert_eq!(aemsi_getcomponentvalue(&mut s, c, 2), 6);
    assert_eq!((aemsi_getcomponentvaladdr(&s, c, 0), aemsi_getcomponentvaladdr(&s, c, 2)), (c + 0x20, c + 0x28));
    let (c, _) = comp(&mut s, 10, 0, &[], 0);
    let o = s.alloc_bytes(vec![1, 0, 0, 0, 2, 0, 0, 0], "arr");
    s.w64(c + 0x20, o);
    assert_eq!((aemsi_getcomponentvalue(&mut s, c, 1), aemsi_getcomponentvaladdr(&s, c, 1)), (2, o + 4));
    // type 26 has an all-zero entry: kind 0, the static's value
    let (c, _) = comp(&mut s, 26, 0, &[(0x10, 9)], 0);
    assert_eq!(aemsi_getcomponentvalue(&mut s, c, 0), 9);
}

/// One module slot: (type, input count, targets).
type SpecRow<'a> = (u8, u8, &'a [(u16, u16)]);

/// The test module (6 components):
/// 0 static (p10 5) -> 2.in0; 1 inparam -> 2.in1; 2 add (2 in, cap 1000) -> 4.in0;
/// 3 inparam -> 5.in0; 4 warp (1 in); 5 destroy (1 in).
fn module(s: &mut Snd, maxinst: i16) -> (SndPtr, SndPtr) {
    let n = 6u64;
    let statics = s.alloc((n * st::SIZE).wrap::<usize>(), "statics");
    let spec: [SpecRow; 6] =
        [(20, 0, &[(2, 0)]), (1, 0, &[(2, 1)]), (11, 2, &[(4, 0)]), (1, 0, &[(5, 0)]), (22, 1, &[]), (28, 1, &[])];
    for (k, (ty, nin, tg)) in spec.iter().enumerate() {
        let sp = statics + k as u64 * st::SIZE;
        s.w8(sp + st::TYPE, *ty);
        s.w8(sp + st::NIN, *nin);
        if !tg.is_empty() {
            s.w8(sp + st::NOUT, 1);
            let ol = s.alloc(16, "outs");
            let t = s.alloc(4 * tg.len(), "targets");
            for (j, &(cc, ii)) in tg.iter().enumerate() {
                s.w16(t + 4 * j as u64, cc);
                s.w16(t + 4 * j as u64 + 2, ii);
            }
            s.w64(ol, t);
            s.wi16(ol + 8, tg.len().trunc::<i16>());
            s.w64(sp + st::OUTS, ol);
        }
    }
    s.wi32(statics + 0x10, 5);
    s.wi32(statics + 2 * st::SIZE + 0x10, 2);
    s.wi32(statics + 2 * st::SIZE + 0x14, 1000);
    let bank = s.alloc(0x10 + module::SIZE.wrap::<usize>(), "bank");
    s.wi32(bank + 0xc, 1);
    let md = s.alloc(module::SIZE.wrap::<usize>(), "module");
    s.w64(bank + 0x10, md);
    s.wi16(md + module::MAXINST, maxinst);
    s.wi16(md + module::NCOMP, n.trunc::<i16>());
    s.wi16(md + module::KIND, 0);
    s.w64(md + module::STATICS, statics);
    let t = s.alloc(16, "insttab");
    let arr = s.alloc(8 * maxinst.max(1).wrap::<usize>(), "slots");
    s.w64(t, arr);
    s.w64(md + module::INSTTAB, t);
    s.wi32(md + module::NLINKS, 3);
    s.wi32(md + module::NORDER, 5);
    let banks = s.alloc(16 * 8, "banks");
    s.w64(banks, bank);
    s.w64(SNDAEMS + ga::BANKS, banks);
    (bank, md)
}

fn sys(s: &mut Snd, ver: i8) -> SndPtr {
    let p = s.alloc(8, "sys");
    s.wi8(p + 2, ver);
    p
}

fn order(s: &Snd, p: SndPtr) -> Vec<u64> {
    let cs = s.r64(p + inst::COMPS);
    (0..s.ri32(p + inst::NORDER).wrap::<u64>())
        .map(|k| (s.r64(s.r64(p + inst::ORDER) + 8 * k) - cs) / comp::SIZE)
        .collect()
}

fn run_module(ver: i8, want_order: &[u64], destroy: u64) {
    let mut s = snd();
    crate::cmn::register();
    let (_, md) = module(&mut s, 2);
    let sy = sys(&mut s, ver);
    let memhdr = s.r64(crate::globals::SNDGS + crate::globals::sndgs::MEMHDR);
    let nblocks = s.ri32(memhdr + 0x1c);
    assert_eq!(sndaemsi_createinstance(&mut s, sy, md, 77), 0);
    let t = s.r64(md + module::INSTTAB);
    assert_eq!(s.r16(t + 8), 1);
    let p = s.r64(s.r64(t));
    let cs = s.r64(p + inst::COMPS);
    assert_eq!((s.ri32(p), s.r8(p + inst::ACTIVE), cs), (77, 1, p + 0x30));
    // inputs follow the 6 components: c2 (2), c4 (1), c5 (1)
    let data = p + 0x30 + 6 * 0x58;
    assert_eq!(s.r64(cs + 2 * 0x58 + comp::INPUTS), data);
    assert_eq!(s.r64(cs + 4 * 0x58 + comp::INPUTS), data + 8);
    assert_eq!(s.r64(cs + 5 * 0x58 + comp::INPUTS), data + 12);
    assert_eq!(s.r64(cs + comp::INPUTS), 0);
    assert_eq!(s.ri32(cs + 5 * 0x58 + 0x24), 77, "destroy keeps the id");
    assert_eq!(order(&s, p), want_order);
    assert_eq!((s.r64(p + inst::DESTROY) - cs) / 0x58, destroy);
    assert_eq!(s.ri32(data), 5, "the static's value is stuffed into its target");
    for (k, nl) in [(0u64, 0u16), (1, 1), (2, 1), (3, 1), (4, 0), (5, 0)] {
        assert_eq!(s.r16(cs + k * 0x58 + comp::NLINKS), nl, "comp {k}");
    }
    let l = s.r64(cs + 0x58 + comp::LINKS);
    assert_eq!((s.r64(l), s.r64(l + 8)), (cs + 0x58 + 0x20, data + 4));
    // update: inparam 7 -> add 12 -> warp 12
    s.wi32(cs + 0x58 + 0x20, 7);
    sndaemsi_updatemodules(&mut s, 1);
    assert_eq!(s.ri32(cs + 2 * 0x58 + 0x20), 0, "other kind: not updated");
    aemsi_timerupdate(&mut s);
    assert_eq!(s.ri32(cs + 2 * 0x58 + 0x20), 12);
    assert_eq!(s.ri32(cs + 4 * 0x58 + 0x20), 12);
    // a second instance in the next slot, then the first destroys itself through its input
    assert_eq!(sndaemsi_createinstance(&mut s, sy, md, 78), 0);
    assert_eq!(sndaemsi_createinstance(&mut s, sy, md, 79), -9, "full");
    s.wi32(cs + 3 * 0x58 + 0x20, 1);
    sndaemsi_updatemodule(&mut s, 0, 0, 0);
    let t = s.r64(md + module::INSTTAB);
    assert_eq!((s.r64(s.r64(t)), s.r16(t + 8)), (0, 1), "destroyed by its destroy input");
    assert_eq!(sndaemsi_destroyinstance(&mut s, md, 77), -13);
    assert_eq!(sndaemsi_destroyinstance(&mut s, md, 78), 0);
    assert_eq!(sndaemsi_destroyinstance(&mut s, md, 78), -1, "no instances left");
    assert_eq!(s.ri32(memhdr + 0x1c), nblocks, "every block freed");
}

#[test]
fn create_order_update_destroy_old_module() {
    // pass 1: sourceless 1, 3 (the static is not ordered); pass 2: 2, then the warp (it starts at
    // NCONN 1 and gets 2 from the add); the destroy component is never ordered.
    run_module(7, &[1, 3, 2, 4], 5);
}

#[test]
fn create_order_update_destroy_v8_module() {
    run_module(8, &[1, 2, 3, 4, 5], 5);
}

#[test]
fn createinstance_private_arrays() {
    let mut s = snd();
    // 0 demux (p10 3), 1 delay line (p10 30 -> 3 samples), 2 state gen (p10 3), 3 send (p10 2),
    // 4 ramp; 5 random no-repeat (range 0..2), 6 counter down from p14, 7 delaytrig
    let types: [(u8, i32, i32); 8] =
        [(10, 3, 0), (19, 30, 0), (25, 3, 0), (29, 2, 0), (31, 0, 0), (8, 0, 2), (7, 1, 9), (18, 0, 0)];
    let statics = s.alloc(types.len() * 0x28, "statics");
    for (k, &(ty, p10, p14)) in types.iter().enumerate() {
        let sp = statics + 0x28 * k as u64;
        s.w8(sp + 4, ty);
        s.wi32(sp + 0x10, p10);
        s.wi32(sp + 0x14, p14);
    }
    s.w8(statics + 5 * 0x28 + 0x20, 2);
    let md = s.alloc(0x28, "module");
    s.wi16(md + module::MAXINST, 1);
    s.wi16(md + module::NCOMP, types.len().trunc::<i16>());
    s.w64(md + module::STATICS, statics);
    let t = s.alloc(16, "tab");
    let arr = s.alloc(8, "slots");
    s.w64(t, arr);
    s.w64(md + module::INSTTAB, t);
    let sy = sys(&mut s, 7);
    assert_eq!(sndaemsi_createinstance(&mut s, sy, md, 5), 0);
    let p = s.r64(arr);
    let cs = p + 0x30;
    let c = |k: u64| cs + k * 0x58;
    let d0 = cs + 8 * 0x58;
    assert_eq!(s.r64(c(0) + 0x20), d0);
    assert_eq!(s.r64(c(1) + 0x28), d0 + 12);
    assert_eq!((s.r64(c(1) + 0x30), s.r64(c(1) + 0x38)), (d0 + 12, d0 + 12));
    // delay line: 2 + 3*2 = 8 bytes from d0 + 12 (end 4-aligned relative to the block)
    let d2 = s.r64(c(2) + 0x28);
    let e1 = d0 + 12 + 8;
    assert_eq!(d2, if e1 & 2 == 0 { e1 } else { e1 + 2 });
    let e2 = d2 + 6;
    let d3 = s.r64(c(3) + 0x28);
    assert_eq!(d3, if e2 & 2 == 0 { e2 } else { e2 + 2 });
    assert_eq!(s.ri32(c(3) + 0x24), 5);
    let a = (c(4) + 0x30 + 7) & !7;
    assert_eq!((s.r64(c(4) + 0x48), s.r64(c(4) + 0x50)), (a, a + 8));
    assert_eq!(s.r64(c(5) + 0x28), d3 + 8);
    assert_eq!(s.ri32(c(6) + 0x20), 9, "counting down: starts at p14");
    assert_eq!(s.ri32(c(7) + 0x24), -1);
    s.wi32(SNDAEMS + ga::PERIOD, 0);
    let e = panics(std::panic::AssertUnwindSafe(|| {
        sndaemsi_destroyinstance(&mut s, md, 5);
        sndaemsi_createinstance(&mut s, sy, md, 6);
    }));
    assert!(e.contains("sndaemsi_createinstance"), "{e}");
}

#[test]
fn destroyinstance_stops_playing_players() {
    let mut s = snd();
    AEMS_PLAYER.register(0x7509_0021, hook_a);
    AEMS_PLAYER.register(0x7509_0022, hook_b);
    s.w64(SNDAEMS + ga::STOP_8000, 0x7509_0021);
    s.w64(SNDAEMS + ga::PLAYER_STREAM, 0x7509_0022);
    let streams = s.alloc(0x20, "streams");
    s.w64(SNDAEMS + ga::STREAMS, streams);
    let statics = s.alloc(3 * 0x28, "statics");
    for k in 0..3 {
        s.w8(statics + 0x28 * k + 4, 4);
        s.w8(statics + 0x28 * k + 5, 8);
    }
    let md = s.alloc(0x28, "module");
    s.wi16(md + module::MAXINST, 1);
    s.wi16(md + module::NCOMP, 3);
    s.wi32(md + module::NORDER, 3); // a v8 module: the bank's order count
    s.w64(md + module::STATICS, statics);
    let t = s.alloc(16, "tab");
    let arr = s.alloc(8, "slots");
    s.w64(t, arr);
    s.w64(md + module::INSTTAB, t);
    let sy = sys(&mut s, 8);
    assert_eq!(sndaemsi_createinstance(&mut s, sy, md, 1), 0);
    let cs = s.r64(s.r64(arr) + inst::COMPS);
    let c = |k: u64| cs + k * 0x58;
    for (k, pn) in [(0u64, 0xc001u16), (1, 0x8001), (2, 0x4001)] {
        s.wi32(c(k) + 0x20, 1);
        s.w16(c(k) + 0x40, pn);
    }
    s.wi32(c(0) + 0x34, -1);
    s.w8(c(0) + 0x42, 1);
    let ip = s.r64(c(0) + comp::INPUTS);
    s.wi32(ip + 0x1c, 1);
    calls();
    assert_eq!(sndaemsi_destroyinstance(&mut s, md, 1), 0);
    assert_eq!(calls(), vec![("b", c(0).cast_signed()), ("a", c(1).cast_signed())]);
    assert_eq!((s.ri32(ip + 0x1c), s.r8(c(0) + 0x42)), (0, 0));
    assert_eq!(s.r64(arr), 0);
}
