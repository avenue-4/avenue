use super::*;
use crate::dispatch::{FILTER, MIX_ADD};
use crate::globals::{SNDFX, sndgs};
use crate::mix::testutil::{floats, read_floats, snd_with_heap};
use crate::mix::{node, supf, supmutf};
use std::cell::RefCell;

thread_local! {
    static RUNS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static ENDS: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
    static INITS: RefCell<Vec<Vec<i32>>> = const { RefCell::new(Vec::new()) };
}
const FAKE_RUN: u64 = 0x7500_0001;
const FAKE_RESTORE: u64 = 0x7500_0002;
const FAKE_END: u64 = 0x7500_0003;
const FAKE_INIT: u64 = 0x7500_0004;

/// A fake chain node: writes `n` frames of the f32 in `st` (starting at the value of `v`...
fn fake_run(s: &mut Snd, st: SndPtr, n: u32, _a: SndPtr, out: SndPtr, _p: i32) -> u32 {
    RUNS.with(|r| r.borrow_mut().push(n));
    let v = s.rf32(st + 0x38);
    for i in 0..u64::from(n) {
        s.wf32(out + 4 * i, v + i.to_f32_lossy());
    }
    let r = s.ri32(st + 0x40);
    if r != 0 { r.cast_unsigned() } else { n }
}
fn fake_restore(s: &mut Snd, st: SndPtr) {
    s.w32(st + 0x44, 0xdead);
    RUNS.with(|r| r.borrow_mut().push(0xdead));
}
fn fake_end(_: &mut Snd, v: i32) {
    ENDS.with(|e| e.borrow_mut().push(v));
}
fn fake_init(s: &mut Snd, node: SndPtr, p: SndPtr) {
    INITS.with(|l| l.borrow_mut().push((0..10).map(|k| s.ri32(p + 4 * k)).collect()));
    s.w64(node, FAKE_RUN);
    s.w64(p + 0x28, supf::UNPACKFGETFRAME);
}
fn runs() -> Vec<u32> {
    RUNS.with(|r| std::mem::take(&mut *r.borrow_mut()))
}
fn ends() -> Vec<i32> {
    ENDS.with(|r| std::mem::take(&mut *r.borrow_mut()))
}

/// A mixer over the 200000-byte heap: `MIX_create` with {rate, voices, channels, interleave,
/// the fake voice-end callback}.
fn mixer(rate: i32, voices: u8, ch: u8, inter: u8) -> Snd {
    FILTER.register(FAKE_RUN, fake_run);
    FILTER_RESTORE.register(FAKE_RESTORE, fake_restore);
    MIX_VOICE_END.register(FAKE_END, fake_end);
    UNPACK_INIT.register(FAKE_INIT, fake_init);
    let (mut s, _) = snd_with_heap();
    s.w16(SNDGS + 0x2a, rate.trunc::<u16>());
    let p = s.alloc(16, "params");
    s.wi32(p, rate);
    s.w8(p + 4, voices);
    s.w8(p + 5, ch);
    s.w8(p + 6, inter);
    s.w64(p + 8, FAKE_END);
    mix_create(&mut s, p);
    runs();
    ends();
    s
}

/// Voice `v` playing a fake node that outputs `val, val+1, ..` and returns `ret` (0 = n).
fn fake_voice(s: &mut Snd, v: i32, val: f32, ret: i32) -> SndPtr {
    let vp = voice(s, v);
    let n = sndmemi_allocz(s, 0x48);
    s.w64(n, FAKE_RUN);
    s.w64(n + 8, FAKE_RESTORE);
    s.w64(n + 0x10, 0);
    s.wf32(n + 0x38, val);
    s.wi32(n + 0x40, ret);
    s.w64(vp + mv::CHAIN, n);
    s.w8(vp + mv::STATE, 2);
    n
}

#[test]
fn create_reset_destroy() {
    let mut s = mixer(22050, 3, 2, 1);
    assert_eq!((s.r64(crate::globals::CODANEW), s.r64(crate::globals::CODADELETE)), (ADDR_SNDI_NEW, ADDR_SNDI_DELETE));
    assert_eq!(
        (s.ri32(SNDMIX), s.r8(SNDMIX + 4), s.r8(SNDMIX + 5), s.r8(SNDMIX + 6), s.r64(SNDMIX + 8)),
        (22050, 3, 2, 1, FAKE_END)
    );
    for i in 0..2 {
        let raw = s.r64(SNDMIX + sm::SCRATCHRAW + 8 * i);
        let a = s.r64(SNDMIX + sm::SCRATCHA + 8 * i);
        assert!(raw != 0 && a.is_multiple_of(32) && a >= raw + 8 && a < raw + 8 + 32, "{raw:#x} {a:#x}");
        let raw = s.r64(SNDMIX + sm::BUSRAW + 8 * i);
        let b = s.r64(SNDMIX + sm::BUS + 8 * i);
        assert!(raw != 0 && b.is_multiple_of(32) && b >= raw && b < raw + 32);
        assert!(s.bytes(b, 0x400).iter().all(|&x| x == 0));
        let ft = SNDMIX + sm::FT16 + 0x38 * i;
        assert_eq!(
            (s.r64(SNDMIX + sm::OUTLIST + 8 * i), s.r64(ft), s.r16(ft + 0x30), s.r64(ft + node::IN1)),
            (ft, sfft16::ADDR_FT16, 0, 0)
        );
    }
    assert_eq!(s.r64(SNDMIX + sm::BUSRAW + 16), 0, "two channels only");
    assert!(s.r64(SNDMIX + sm::PLANAR) != 0);
    let vs = s.r64(SNDMIX + sm::VOICES);
    assert!(s.bytes(vs, 3 * 0x70).iter().all(|&x| x == 0));
    assert_eq!(
        (s.r64(SNDMIX + sm::MIXFN), s.r64(SNDMIX + sm::DECODE16), s.r16(SNDMIX + sm::SLICEBYTES)),
        (ADDR_MIXC, sx87d16::DECODE16X87, 1024)
    );
    assert_eq!(s.r64(SNDMIX + sm::UNPACKINIT), supf::UNPACKFINIT);
    assert_eq!(s.r64(SNDMIX + sm::UNPACKINIT + 8 * 9), supmutf::UNPACKMTFINIT);
    s.w8(SNDMIX + sm::INTERLEAVE, 0);
    mix_reset(&mut s);
    assert_eq!(s.r16(SNDMIX + sm::SLICEBYTES), 512);
    mix_setresamplequality(&mut s, 7);
    assert_eq!(s.r8(SNDMIX + sm::QUALITY), 7);
    sndmix_setmasterlowpass(&mut s, 0.25);
    assert!(s.r64(SNDMIX + sm::MASTERLP) != 0);
    mix_destroy(&mut s);
    for off in [
        sm::PLANAR,
        sm::VOICES,
        sm::SCRATCHRAW,
        sm::SCRATCHRAW + 8,
        sm::BUSRAW,
        sm::BUSRAW + 8,
        sm::MASTERLP,
        sm::MASTERLP + 8,
    ] {
        assert_eq!(s.r64(SNDMIX + off), 0, "{off:#x}");
    }
    // The aligned copies are left as they were (the binary only clears the raw pointers).
    assert!(s.r64(SNDMIX + sm::SCRATCHA) != 0);
    assert_eq!(s.r8(SNDGS + sndgs::CRITDEPTH), 0);
    // Mono, not interleaved, no voices: no planar buffer, no voice table.
    let s = mixer(44100, 0, 1, 0);
    assert_eq!((s.r64(SNDMIX + sm::PLANAR), s.r64(SNDMIX + sm::VOICES), s.r16(SNDMIX + sm::SLICEBYTES)), (0, 0, 512));
}

#[test]
fn sndi_new_delete_go_to_the_heap() {
    let mut s = mixer(22050, 1, 1, 0);
    let p = sndi_new(&mut s, 100);
    let q = sndi_new(&mut s, 100);
    assert!(p != 0 && q >= p + 112);
    sndi_delete(&mut s, p);
    assert_eq!(sndi_new(&mut s, 50), p, "the freed block is reused first fit");
}

#[test]
fn master_lowpass_coefficients_and_free() {
    let mut s = mixer(22050, 1, 2, 1);
    sndmix_setmasterlowpass(&mut s, 0.5);
    let lp = s.r64(SNDMIX + sm::MASTERLP);
    assert_eq!((s.r64(lp), s.r64(lp + node::IN1)), (sflpf::ADDR_LPFRC, 0));
    // modifyLPFRC with {11025 << 7, 22050 << 8, 256}: k = 2*p0/p1 = 0.5, v = 1.
    assert_eq!((s.rf32(lp + 0x40), s.rf32(lp + 0x3c)), (0.5, 0.5));
    sndmix_setmasterlowpass(&mut s, 0.25);
    assert_eq!(s.r64(SNDMIX + sm::MASTERLP), lp, "kept, re-modified");
    // (int)(22050*0.25) = 5512 truncated.
    let a = (5512 << 7).to_f32_lossy();
    assert_eq!(s.rf32(lp + 0x40), (a + a) / (22050 << 8).to_f32_lossy());
    sndmix_setmasterlowpass(&mut s, f32::NAN);
    assert_eq!((s.r64(SNDMIX + sm::MASTERLP), s.r64(SNDMIX + sm::MASTERLP + 8)), (0, 0));
    sndmix_setmasterlowpass(&mut s, 1.0);
    assert_eq!(s.r64(SNDMIX + sm::MASTERLP), 0);
}

#[test]
fn interpolation_helpers() {
    let mut s = Snd::new();
    let r = floats(&mut s, &[17.0], "r");
    let d = floats(&mut s, &[1.0; 16], "d");
    mixi_interpolateto0(&mut s, r, d);
    let got = read_floats(&s, d, 16);
    assert_eq!(s.rf32(r), 0.0);
    for (k, g) in got.iter().enumerate() {
        assert_eq!(*g, addss(mulss(17.0, f32::from_bits(TO0[k])), 1.0));
    }
    assert_eq!(got[0], 17.0);
    let src = floats(&mut s, &[2.0; 16], "src");
    let d = floats(&mut s, &[0.0; 16], "d2");
    mixi_interpolatemix(&mut s, 0.0, 17.0, src, d);
    let got = read_floats(&s, d, 16);
    let step = mulss(17.0, f32::from_bits(TO0[15]));
    assert_eq!(got[0], mulss(step, 2.0));
    assert_eq!(got[1], mulss(addss(step, step), 2.0));
    assert_eq!(got[15], mulss(mulss(step, 16.0), 2.0));
    assert!(got[15] < 34.0 && got[15] > 31.0, "the ramp stops one step short of the target");
}

#[test]
fn playinit_slots_params_and_stretch_order() {
    let mut s = mixer(22050, 2, 2, 1);
    for k in 0..27 {
        s.w64(SNDMIX + sm::UNPACKINIT + 8 * k, FAKE_INIT);
    }
    s.w8(SNDGS + 0x1b7, 5);
    let data = s.alloc(64, "data");
    let mut a = PlayInit {
        voice: 1,
        codec: 9,
        inmem: 1,
        data,
        a5: 55,
        a7: 7,
        frames: 1000,
        a9: 9,
        a10: 0,
        a13: 3,
        ..Default::default()
    };
    mix_playinit(&mut s, &a);
    let v = voice(&s, 1);
    let l = INITS.with(|l| l.borrow_mut().pop().unwrap());
    assert_eq!(l, vec![data.trunc::<i32>(), (data >> 32) as i32, 55, 7, 1000, 9, 0, 0, 1, 5]);
    let un = s.r64(v + mv::UNPACK);
    assert_eq!((s.r8(v), s.r64(v + mv::CHAIN), s.r64(v + mv::GETFRAME)), (1, un, supf::UNPACKFGETFRAME));
    assert_eq!((s.r64(un + 8), s.r16(un + 0x30), s.r8(un + 0x32)), (0, 0xf0, 3));
    // Slot sizes: slot 0 is 0x50 bytes; the node is a SNDMEMI block.
    assert!(un != 0);
    // Slot choice: read through which size gets allocated is opaque, so check the slot index via
    // a null slot: codec 7 in memory = slot 3; clearing it leaves no unpacker.
    s.w64(SNDMIX + sm::UNPACKINIT + 8 * 3, 0);
    a.codec = 7;
    mix_playinit(&mut s, &a);
    assert_eq!((s.r64(v + mv::CHAIN), s.r64(v + mv::UNPACK), s.r64(v + mv::GETFRAME)), (0, 0, supf::UNPACKFGETFRAME));
    // looped (a10 > 0) -> slot 4; streamed -> slot 5.
    s.w64(SNDMIX + sm::UNPACKINIT + 8 * 3, FAKE_INIT);
    s.w64(SNDMIX + sm::UNPACKINIT + 8 * 4, 0);
    a.a10 = 1;
    mix_playinit(&mut s, &a);
    assert_eq!(s.r64(v + mv::UNPACK), 0);
    a.inmem = 0;
    s.w64(SNDMIX + sm::UNPACKINIT + 8 * 5, 0);
    mix_playinit(&mut s, &a);
    assert_eq!(s.r64(v + mv::UNPACK), 0);
    // any other inmem value: the base slot; is16 is 1 except for codec 9.
    a.inmem = 7;
    a.codec = 64;
    mix_playinit(&mut s, &a);
    let l = INITS.with(|l| l.borrow_mut().pop().unwrap());
    assert_eq!(l[7], 1);
    for (codec, slot) in [(4, 9), (8, 3), (10, 6), (14, 12), (15, 15), (16, 18), (20, 24), (64, 21), (5, 0), (-3, 0)] {
        s.w64(SNDMIX + sm::UNPACKINIT + 8 * slot, 0);
        a.codec = codec;
        mix_playinit(&mut s, &a);
        assert_eq!(s.r64(v + mv::UNPACK), 0, "codec {codec} -> slot {slot}");
        s.w64(SNDMIX + sm::UNPACKINIT + 8 * slot, FAKE_INIT);
    }
    // A stretch header heads the chain (order 0xc8 < 0xf0); in memory its voice is -1.
    let hdr = s.alloc_bytes(vec![0, 4, 0, 0, 1, 0, 1, 2, 3], "ts");
    a = PlayInit { voice: 0, codec: 7, inmem: 1, data, frames: 100, stretch: hdr, ..Default::default() };
    mix_playinit(&mut s, &a);
    let voice_idx = voice(&s, 0);
    let (st, un) = (s.r64(voice_idx + mv::STRETCH), s.r64(voice_idx + mv::UNPACK));
    assert_eq!((s.r64(voice_idx + mv::CHAIN), s.r64(st + node::IN1), s.r16(st + 0x30)), (st, un, 0xc8));
    assert_eq!((s.r64(st), s.ri32(st + stretch::PKT), s.ri32(st + stretch::BLOCK)), (stretch::ADDR_TIMESTRETCH, -1, 8));
}

#[test]
fn play_gains_stop_and_end_callback() {
    let mut s = mixer(22050, 2, 2, 1);
    let n = fake_voice(&mut s, 1, 0.0, 0);
    let v = voice(&s, 1);
    sndmix_setdrygain(&mut s, 1, 0, 0.5);
    sndmix_setdrygain(&mut s, 1, 1, 0.25);
    sndmix_setwetgain(&mut s, 1, 0, 0.5);
    assert_eq!(
        (s.r8(v + mv::RAMP), s.rf32(v + mv::DRYTARGET), s.rf32(v + mv::DRYTARGET + 4), s.rf32(v + mv::WETTARGET)),
        (1, 0.5, 0.25, 0.5)
    );
    s.w8(SNDMIX + sm::FXMODE, 2);
    sndmix_setwetgain(&mut s, 1, 0, 0.5);
    assert_eq!(s.rf32(v + mv::WETTARGET), 0.75, "x1.5 in the reverb-block mode");
    s.wf32(v + mv::LAST, 3.0);
    mix_play(&mut s, 1);
    assert_eq!((s.r8(v), s.r8(v + mv::RAMP), s.rf32(v + mv::LAST)), (2, 0, 0.0));
    assert_eq!((s.rf32(v + mv::DRY), s.rf32(v + mv::DRY + 4), s.rf32(v + mv::WET)), (0.5, 0.25, 0.75));
    s.wf32(v + mv::LAST, 4.0);
    s.wf32(SNDMIX + sm::RESIDUE, 1.0);
    // A two-node chain: both restored and freed.
    let n2 = sndmemi_allocz(&mut s, 0x48);
    s.w64(n2 + 8, 0);
    s.w64(n2 + 0x10, 0);
    s.w64(n + 0x10, n2);
    mix_stop(&mut s, 1);
    assert_eq!(
        (s.rf32(SNDMIX + sm::RESIDUE), s.rf32(SNDMIX + sm::RESIDUE + 4), s.rf32(SNDMIX + sm::FXRESIDUE)),
        (3.0, 1.0, 3.0)
    );
    assert_eq!((s.r8(v), s.r64(v + mv::CHAIN)), (0, 0));
    assert_eq!(runs(), vec![0xdead], "only the first node has a restore");
    fake_voice(&mut s, 0, 0.0, 0);
    mixi_stop(&mut s, 0);
    assert_eq!(ends(), vec![0]);
    assert_eq!(s.r8(voice(&s, 0)), 0);
}

#[test]
fn volramp_ramps_or_jumps() {
    let mut s = mixer(22050, 1, 2, 1);
    let n = fake_voice(&mut s, 0, 1.0, 0);
    let v = voice(&s, 0);
    s.wf32(v + mv::DRY, 0.0);
    s.wf32(v + mv::DRYTARGET, 1.0);
    s.wf32(v + mv::DRY + 4, 0.5);
    s.wf32(v + mv::DRYTARGET + 4, 0.5);
    s.wf32(v + mv::WET, 0.0);
    s.wf32(v + mv::WETTARGET, 1.0);
    assert_eq!(sndmixi_volramp(&mut s, v), 16);
    assert_eq!(runs(), vec![16]);
    assert_eq!(s.rf32(v + mv::LAST), 16.0);
    assert_eq!((s.rf32(v + mv::DRY), s.rf32(v + mv::WET)), (1.0, 0.0), "reverb off: the wet gain does not move");
    let b0 = s.r64(SNDMIX + sm::BUS);
    let b1 = s.r64(SNDMIX + sm::BUS + 8);
    let step = mulss(1.0, f32::from_bits(TO0[15]));
    assert_eq!(s.rf32(b0), step);
    assert_eq!(s.rf32(b1 + 4 * 3), mulss(4.0, 0.5), "steady 0.5 mixed flat");
    // reverb on: the wet gain ramps into _sndfx.
    s.w8(SNDMIX + sm::FXMODE, 1);
    s.w8(v + mv::RAMP, 1);
    assert_eq!(sndmixi_volramp(&mut s, v), 16);
    assert_eq!((s.rf32(v + mv::WET), s.rf32(SNDFX)), (1.0, step));
    // The chain gives 0: the gains jump to the targets, nothing is mixed.
    s.wf32(v + mv::DRYTARGET, 0.0);
    s.wf32(v + mv::WETTARGET, 0.0);
    let fx = s.rf32(SNDFX);
    FILTER.register(0x7500_0010, |_, _, _, _, _, _| 0);
    s.w64(n, 0x7500_0010);
    assert_eq!(sndmixi_volramp(&mut s, v), 0);
    assert_eq!((s.rf32(v + mv::DRY), s.rf32(v + mv::WET), s.rf32(SNDFX)), (0.0, 0.0, fx));
}

#[test]
fn audioslice_mixes_voices_ramps_stops_and_outputs() {
    let mut s = mixer(22050, 3, 1, 0);
    MIX_ADD.register(ADDR_MIXC, smixc::mixc);
    let out = s.alloc(512, "out");
    let outs = s.alloc(8, "outs");
    s.w64(outs, out);
    fake_voice(&mut s, 0, 100.0, 0);
    let voice0 = voice(&s, 0);
    s.wf32(voice0 + mv::DRYTARGET, 1.0);
    s.wf32(voice0 + mv::DRY, 1.0);
    // voice 1: ramping from 0 to 2.
    fake_voice(&mut s, 1, 0.0, 0);
    let voice1 = voice(&s, 1);
    s.wf32(voice1 + mv::DRYTARGET, 2.0);
    s.w8(voice1 + mv::RAMP, 1);
    // voice 2: ends (-1) -> MIXI_stop -> callback.
    fake_voice(&mut s, 2, 0.0, -1);
    // a residue of 17 fading in.
    s.wf32(SNDMIX + sm::RESIDUE, 17.0);
    mix_audioslice(&mut s, outs, 20);
    assert_eq!(runs(), vec![20, 16, 4, 20, 0xdead]);
    assert_eq!(ends(), vec![2]);
    assert_eq!((s.r8(voice(&s, 2)), s.r8(voice1 + mv::RAMP), s.rf32(voice1 + mv::DRY)), (0, 0, 2.0));
    assert_eq!(s.rf32(voice0 + mv::LAST), 119.0);
    assert_eq!(s.rf32(voice1 + mv::LAST), 3.0);
    assert_eq!(s.rf32(SNDMIX + sm::RESIDUE), 0.0);
    // frame 0: residue 16 + voice 0 100 + voice 1 ramp (0 + 2/17) * 0 = 116.
    let o: Vec<i16> = (0..20).map(|i| s.ri16(out + 2 * i)).collect();
    assert_eq!(o[0], 116);
    // frame 17 (past the residue and the ramp): 117 + 2 * (1 + 0) from voice 1's second render.
    assert_eq!(o[17], 117 + 2);
    assert_eq!(o[19], 119 + 2 * 3);
    // reverb: voice 0 wet into _sndfx clears the idle counter, the add hook runs.
    s.w8(SNDMIX + sm::FXMODE, 2);
    s.wf32(voice0 + mv::WETTARGET, 0.5);
    s.wi32(FXIDLE, 2500);
    FX_ADD.register(0x7500_0020, |_, n| RUNS.with(|r| r.borrow_mut().push(1000 + n.cast_unsigned())));
    s.w64(SNDMIX + sm::FXADD, 0x7500_0020);
    s.memset(SNDFX, 0, 64);
    mix_audioslice(&mut s, outs, 8);
    assert_eq!(runs(), vec![8, 8, 1008]);
    assert_eq!((s.ri32(FXIDLE), s.rf32(SNDFX)), (0, 50.0));
    // master low-pass: the bus goes through it into the "a" scratch first.
    sndmix_setmasterlowpass(&mut s, 0.5);
    s.w64(SNDMIX + sm::FXADD, 0);
    mix_audioslice(&mut s, outs, 4);
    runs();
    assert!(s.ri16(out) < 100 && s.ri16(out) > 0, "{}", s.ri16(out));
}

#[test]
fn audio_slices_interleaved_and_planar() {
    let mut s = mixer(22050, 1, 2, 1);
    let out = s.alloc(4 * 700, "out");
    let outs = s.alloc(16, "outs");
    s.w64(outs, out);
    fake_voice(&mut s, 0, 1.0, 0);
    let v = voice(&s, 0);
    s.wf32(v + mv::DRYTARGET, 1.0);
    s.wf32(v + mv::DRYTARGET + 4, 2.0);
    mix_audio(&mut s, outs, 600);
    assert_eq!(runs(), vec![256, 256, 88]);
    // stereo pairs: the second channel first.
    assert_eq!((s.ri16(out), s.ri16(out + 2), s.ri16(out + 4), s.ri16(out + 6)), (2, 1, 4, 2));
    assert_eq!((s.ri16(out + 4 * 256), s.ri16(out + 4 * 256 + 2)), (2, 1));
    assert_eq!(s.ri16(out + 4 * 599 + 2), 88);
    assert_eq!(s.r64(outs), out, "the caller's pointers are not advanced");
    mix_audio(&mut s, outs, 0);
    assert_eq!(runs(), [] as [u32; 0]);
    mix_audio(&mut s, outs, 257);
    assert_eq!(runs(), vec![256, 1]);
    // Not interleaved: each channel's own buffer, 512 bytes per slice (even a short one).
    let mut s = mixer(22050, 1, 2, 0);
    let o0 = s.alloc(2048, "o0");
    let o1 = s.alloc(2048, "o1");
    let outs = s.alloc(16, "outs");
    s.w64(outs, o0);
    s.w64(outs + 8, o1);
    fake_voice(&mut s, 0, 1.0, 0);
    let v = voice(&s, 0);
    s.wf32(v + mv::DRYTARGET, 1.0);
    s.wf32(v + mv::DRYTARGET + 4, 2.0);
    mix_audio(&mut s, outs, 300);
    assert_eq!(runs(), vec![256, 44]);
    assert_eq!((s.ri16(o0), s.ri16(o0 + 510), s.ri16(o0 + 512), s.ri16(o0 + 512 + 86)), (1, 256, 1, 44));
    assert_eq!((s.ri16(o1), s.ri16(o1 + 512)), (2, 2));
}
