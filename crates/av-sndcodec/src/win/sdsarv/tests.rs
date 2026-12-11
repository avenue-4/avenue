use super::*;
use crate::globals::{SNDMIX, mixvoice as mv, sndmix, voice};

fn setup(nv: usize) -> (Snd, SndPtr, SndPtr) {
    let mut s = Snd::new();
    let vt = s.alloc(nv * voice::SIZE.wrap::<usize>(), "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    s.wi16(SNDGS + sndgs::NVOICES, nv.trunc::<i16>());
    let t = s.alloc(nv * dv::SIZE.wrap::<usize>(), "drv");
    s.w64(SNDDRV + snddrv::VOICES, t);
    (s, vt, t)
}

#[test]
fn setfx_sets_every_wet_gain_of_the_voice() {
    let (mut s, vt, t) = setup(4);
    let mix = s.alloc(4 * mv::SIZE.wrap::<usize>(), "mixvoices");
    s.w64(SNDMIX + sndmix::VOICES, mix);
    let v = vt + 2 * voice::SIZE;
    s.w8(v + 0x1f, 2);
    s.wi16(v + 4, 1);
    s.wi16(v + 6, 3);
    s.wi8(v + 0x45, 100);
    s.wi16(v + 0x56, 20000);
    let n = t + 2 * dv::SIZE + dv::NODE;
    s.wi16(n + 4, 2);
    sfilter_sarvsetfx(&mut s, n, 0);
    let g = 20000.0f32 * 100.0 * f32::from_bits(0x34810306);
    for k in [1u64, 3] {
        let w = s.rf32(mix + k * mv::SIZE + mv::WETTARGET);
        let mut expect = Snd::new();
        let m2 = expect.alloc(mv::SIZE.wrap::<usize>(), "m");
        expect.w64(SNDMIX + sndmix::VOICES, m2);
        sndmix_setwetgain(&mut expect, 0, 0, g);
        assert_eq!(w, expect.rf32(m2 + mv::WETTARGET), "voice {k}");
    }
    assert_eq!(s.rf32(mix + 2 * mv::SIZE + mv::WETTARGET), 0.0);
    // No mixer voices: nothing.
    s.w8(v + 0x1f, 0);
    s.wf32(mix + mv::SIZE + mv::WETTARGET, 7.0);
    sfilter_sarvsetfx(&mut s, n, 0);
    assert_eq!(s.rf32(mix + mv::SIZE + mv::WETTARGET), 7.0);
}

#[test]
fn set3dpos_uses_the_voice_azimuth_for_one_channel() {
    let (mut s, vt, t) = setup(3);
    s.w8(SNDGS + sndgs::NSPEAKERS, 2);
    let n = t + dv::NODE;
    s.w8(n, 1);
    s.wi16(n + 4, 1);
    s.w16(n + 0x10, 0x1234);
    // Voice 1 software (`flags` bit 2) without mixer voices: setvol returns at once.
    s.w16(vt + voice::SIZE + 0x20, 4);
    sfilter_sarvset3dpos(&mut s, n, 0, 0);
    let st = t + dv::SIZE;
    let mut e = Snd::new();
    let o = e.alloc(16, "o");
    e.w8(SNDGS + sndgs::NSPEAKERS, 2);
    sndi_aztospkrvol(&mut e, 0, o);
    assert_eq!(s.bytes(st, 4), e.bytes(o, 4));
    // Two channels: each its own azimuth.
    s.w8(n, 2);
    s.wi16(n + 6, 2);
    s.w16(n + 0x10, 0x4000);
    s.w16(n + 0x12, 0xc000);
    sfilter_sarvset3dpos(&mut s, n, 0, 0);
    sndi_aztospkrvol(&mut e, 0x4000, o);
    assert_eq!(s.bytes(st, 4), e.bytes(o, 4));
    sndi_aztospkrvol(&mut e, 0xc000, o);
    assert_eq!(s.bytes(st + dv::SIZE, 4), e.bytes(o, 4));
}

fn mixer(s: &mut Snd, voices: u8) {
    crate::dispatch::MIX_VOICE_END.register(0x7300_0901, |_, _| {});
    s.w16(SNDGS + sndgs::RATE, 22050);
    let p = s.alloc(16, "params");
    s.wi32(p, 22050);
    s.w8(p + 4, voices);
    s.w8(p + 5, 2);
    s.w8(p + 6, 1);
    s.w64(p + 8, 0x7300_0901);
    crate::mix::smixer::mix_create(s, p);
}

#[test]
fn init_play_getframe_stop() {
    let (mut s, _) = crate::mix::testutil::snd_with_heap();
    mixer(&mut s, 4);
    let vt = s.alloc(4 * voice::SIZE.wrap::<usize>(), "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    s.wi16(SNDGS + sndgs::NVOICES, 4);
    let t = s.alloc(4 * dv::SIZE.wrap::<usize>(), "drv");
    s.w64(SNDDRV + snddrv::VOICES, t);
    let v = vt + voice::SIZE;
    s.wi16(v + 4, 2);
    s.wi16(v + 6, 3);
    let p = s.alloc(0x90, "params");
    s.w16(p, 11025);
    s.wi16(p + 2, 1);
    s.w8(p + 4, 2);
    s.w8(p + 5, 99); // a codec whose unpack slot has no init: no unpack node
    s.w16(p + 0x80, 0x100);
    s.w16(p + 0x82, 0x200);
    let n = t + dv::NODE;
    assert_eq!(sfilter_sarvinit(&mut s, n, p), 1);
    assert_eq!(s.r8(n), 2);
    assert_eq!(s.rf32(n + 0x1c), 11025.0 * 16.0 / 22050.0);
    assert_eq!((s.ri16(n + 4), s.ri16(n + 6)), (2, 3));
    assert_eq!((s.r16(n + 0x10), s.r16(n + 0x12)), (0x100, 0x200));
    let mix = s.r64(SNDMIX + sndmix::VOICES);
    assert_eq!(s.r8(mix + 2 * mv::SIZE + mv::STATE), 1, "playinit ran on voice 2");
    assert_eq!(s.r8(mix + 3 * mv::SIZE + mv::STATE), 1);
    assert_eq!(s.r8(mix + mv::SIZE + mv::STATE), 0);
    assert_eq!(sfilter_sarvplay(&mut s, n), 0);
    assert_eq!(s.r8(mix + 2 * mv::SIZE + mv::STATE), 2, "MIX_play");
    assert_eq!(s.r8(mix + 3 * mv::SIZE + mv::STATE), 2);
    assert_eq!(sfilter_sarvgetframe(&mut s, n), mix_getframe(&s, 2));
    // MIX_stop reads through the chain: give both voices a plain node.
    for k in [2u64, 3] {
        let nd = crate::cmn::smemman::sndmemi_allocz(&mut s, 0x38);
        s.w64(mix + k * mv::SIZE + mv::CHAIN, nd);
        s.w8(vt + k * voice::SIZE + voice::STATE, 1);
    }
    sfilter_sarvstop(&mut s, n);
    for k in [2u64, 3] {
        assert_eq!(s.r8(mix + k * mv::SIZE + mv::STATE), 0, "MIX_stop {k}");
        assert_eq!(s.r64(mix + k * mv::SIZE + mv::CHAIN), 0);
        assert_eq!(s.r8(vt + k * voice::SIZE + voice::STATE), 0, "SNDVOICEI_free {k}");
    }
    // No channels: init only sets the count and the scale.
    s.w8(p + 4, 0);
    s.w16(p, 22050);
    assert_eq!(sfilter_sarvinit(&mut s, n, p), 1);
    assert_eq!((s.r8(n), s.rf32(n + 0x1c)), (0, 16.0));
}

#[test]
fn filter_and_timemult_setters_reach_every_channel() {
    let (mut s, _) = crate::mix::testutil::snd_with_heap();
    let mix = s.alloc(4 * mv::SIZE.wrap::<usize>(), "mix");
    s.w64(SNDMIX + sndmix::VOICES, mix);
    s.w16(SNDGS + sndgs::RATE, 22050);
    let n = s.alloc(0x70, "node");
    s.w8(n, 2);
    s.wi16(n + 4, 1);
    s.wi16(n + 6, 3);
    sfilter_sarvsetlowpass(&mut s, n, 5512);
    sfilter_sarvsethighpass(&mut s, n, 200);
    for k in [1u64, 3] {
        let v = mix + k * mv::SIZE;
        assert!(s.r64(v + 0x60) != 0 && s.r64(v + 0x68) != 0, "voice {k}");
    }
    assert_eq!(s.r64(mix + 2 * mv::SIZE + 0x60), 0);
    // 11025 Hz is half the rate: x = 1.0 removes; 0 removes the high pass.
    sfilter_sarvsetlowpass(&mut s, n, 11025);
    sfilter_sarvsethighpass(&mut s, n, 0);
    for k in [1u64, 3] {
        let v = mix + k * mv::SIZE;
        assert_eq!((s.r64(v + 0x60), s.r64(v + 0x68), s.r64(v + mv::CHAIN)), (0, 0, 0));
    }
    let st = s.alloc(0x1848, "stretch");
    s.w64(mix + 3 * mv::SIZE + mv::STRETCH, st);
    sfilter_sarvsettimemult(&mut s, n, 3000);
    let mut e = Snd::new();
    let st2 = e.alloc(0x1848, "stretch");
    crate::mix::stretch::sfilter_timestretchsetratio(&mut e, st2, 3000);
    assert_eq!(s.bytes(st, 0x1848), e.bytes(st2, 0x1848));
    // No channels: nothing (and no division).
    s.w8(n, 0);
    sfilter_sarvsetlowpass(&mut s, n, 100);
    assert_eq!(s.r64(mix + mv::SIZE + 0x60), 0);
}
