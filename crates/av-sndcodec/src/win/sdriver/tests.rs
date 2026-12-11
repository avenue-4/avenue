use super::*;
use crate::globals::{sndgs, voice};

fn mark(s: &mut Snd, n: crate::SndPtr) {
    let c = s.r32(n + 4);
    s.w32(n + 4, c + 1);
}

fn setup(flags: u16) -> (Snd, u64, u64) {
    let mut s = Snd::new();
    let vt = s.alloc(2 * voice::SIZE.wrap::<usize>(), "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    s.wi16(SNDGS + sndgs::NVOICES, 2);
    let t = s.alloc(2 * dv::SIZE.wrap::<usize>(), "drv");
    s.w64(SNDDRV + snddrv::VOICES, t);
    DRV_STOP.register(0x7300_0201, mark);
    let b = t + dv::SIZE;
    s.w64(b + dv::STOP, 0x7300_0201);
    s.w64(b + dv::OVER, 0x1234);
    s.w16(vt + voice::SIZE + 0x20, flags);
    s.wi16(b + dv::DYNRV + 2, 1);
    (s, vt + voice::SIZE, b)
}

#[test]
fn static_voice_clears_its_query() {
    let (mut s, _v, b) = setup(1);
    assert_eq!(sndplatform_stop(&mut s, 1), 0);
    assert_eq!(s.r32(b + dv::NODE + 4), 1, "stop ran on +0x30");
    assert_eq!(s.r64(b + dv::OVER), 0);
}

#[test]
fn dynamic_voice_tears_down_its_chain() {
    let (mut s, _v, b) = setup(2);
    s.w64(b + dv::CHAIN, b + dv::NODE); // only the embedded node: unlinked, not freed
    s.w64(b + dv::NODE + 0x10, 0);
    sndplatform_stop(&mut s, 1);
    assert_eq!(s.r64(b + dv::CHAIN), 0);
    assert_eq!(s.r64(b + dv::OVER), 0x1234, "only a static voice loses its query");
}

#[test]
fn flag_0x10_frees_the_voice() {
    let (mut s, v, _b) = setup(0x10);
    s.w8(v + voice::STATE, 1);
    s.wi32(v + voice::HANDLE, 0x55);
    sndplatform_stop(&mut s, 1);
    assert_eq!(s.r8(v + voice::STATE), 0, "SNDVOICEI_free ran");
}

// ---- S07: SNDDRV_play and the output settings ----

use crate::dispatch::UNPACK_INIT;
use crate::globals::{SNDMIX, sndmix};
use crate::mac::dsound_mac::{VT_BUF_MAC, buf, direct_sound_create};
use crate::mac::vcall;
use crate::win::sddynrv;
use crate::win::sfdsrv::node as dn;

const FAKE_UNPACK_INIT: u64 = 0x7300_0c01;
const FAKE_UNPACK_RUN: u64 = 0x7300_0c02;
fn fake_unpack_init(s: &mut Snd, n: crate::SndPtr, p: crate::SndPtr) {
    s.w64(n, FAKE_UNPACK_RUN);
    let d = s.r64(p + crate::mix::uip::DATA);
    s.w64(n + 0x38, d);
    s.w64(p + 0x28, 0);
}
fn fake_unpack_run(_: &mut Snd, _: u64, n: u32, _: u64, _: u64, _: i32) -> u32 {
    n
}

/// Voices, driver states, the heap, the shim device at `_sndds+0` and a fake unpack init.
fn session(nv: usize) -> (Snd, u64, u64) {
    UNPACK_INIT.register(FAKE_UNPACK_INIT, fake_unpack_init);
    crate::dispatch::FILTER.register(FAKE_UNPACK_RUN, fake_unpack_run);
    let (mut s, _) = crate::mix::testutil::snd_with_heap();
    s.drv_offline = true;
    s.aq.log = Some(Vec::new());
    s.w16(SNDGS + sndgs::RATE, 22050);
    let vt = s.alloc(nv * voice::SIZE.wrap::<usize>(), "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    s.wi16(SNDGS + sndgs::NVOICES, nv.trunc::<i16>());
    let t = s.alloc(nv * dv::SIZE.wrap::<usize>(), "drv");
    s.w64(SNDDRV + snddrv::VOICES, t);
    // The unpack slot of a 16-bit in-memory sample (codec 7, not looped).
    s.w64(SNDMIX + sndmix::UNPACKINIT + 8 * 3, FAKE_UNPACK_INIT);
    s.wi32(SNDMIX + sndmix::UNPACKSIZE + 4 * 3, 0x48);
    direct_sound_create(&mut s, 0, SNDDS, 0);
    (s, vt, t)
}

fn arrays(s: &mut Snd, first_value: u64) -> (u64, u64) {
    let a8 = s.alloc(48, "data[]");
    s.w64(a8, first_value);
    let a10 = s.alloc(48, "stretch[]");
    (a8, a10)
}

#[test]
fn play_rejects_what_it_cannot_start() {
    let (mut s, vt, t) = session(2);
    let (a8, a10) = arrays(&mut s, 0);
    let v = vt + voice::SIZE;
    s.w16(v + 0x20, 0x10);
    s.w8(v + 0x1f, 2);
    assert_eq!(snddrv_play(&mut s, 1, 0, 0, 0, 0, 0, 0, a8, 0, a10, 0), -7, "more than one channel");
    let b = t + dv::SIZE;
    assert_eq!(s.r64(b + dv::SETPITCHARG), b + dv::NODE, "the arguments were reset first");
    s.w8(v + 0x1f, 1);
    s.w16(v + 0x20, 0x11);
    assert_eq!(snddrv_play(&mut s, 1, 0, 0, 0, 0, 0, 0, a8, 0, a10, 0), -15, "static without a timbre");
    let tt = s.alloc(32, "timbres");
    s.w64(SNDDRV + snddrv::TIMBRES, tt);
    s.w16(SNDDRV + snddrv::NTIMBRES, 2);
    assert_eq!(snddrv_play(&mut s, 1, 0, 0, 0, 0, 0, 0, a8, 0, a10, 0x5555), -9, "unresolved timbre");
}

#[test]
fn play_static_directsound_voice() {
    let (mut s, vt, t) = session(2);
    let (a8, a10) = arrays(&mut s, 0);
    // A static (DSBCAPS_STATIC) buffer in hardware slot 3, timbre 0x5555 on it.
    let wfx = s.alloc(0x14, "wfx");
    s.w64(wfx, 0x562200010001);
    s.w64(wfx + 8, 0x10_0002_0000_ac44);
    let desc = s.alloc(0x30, "desc");
    s.w32(desc, 0x30);
    s.w32(desc + 4, 2);
    s.w32(desc + 8, 0x4000);
    s.w64(desc + 0x10, wfx);
    let ds = s.r64(SNDDS);
    assert_eq!(vcall::create_sound_buffer(&mut s, ds, desc, SNDDS + 0x78 + 3 * 0x20, 0), 0);
    let tt = s.alloc(32, "timbres");
    s.w64(SNDDRV + snddrv::TIMBRES, tt);
    s.w16(SNDDRV + snddrv::NTIMBRES, 2);
    s.w64(tt + 16, 0x5555);
    s.wi32(tt + 16 + 8, 3);
    let v = vt + voice::SIZE;
    s.w16(v + 0x20, 0x11);
    s.w8(v + 0x1f, 1);
    s.w16(v + 0x1c, 22050);
    s.w16(v + 0x92, 4096);
    s.wi8(v + 0x45, 127);
    let b = t + dv::SIZE;
    for off in [dv::SETTIMEMULT, dv::LOWPASS, dv::HIGHPASS, dv::SETLATENCY] {
        s.w64(b + off, 0x7777);
    }
    assert_eq!(snddrv_play(&mut s, 1, 0, 1, 0, 0, 0, 0, a8, 0, a10, 0x5555), 0);
    let n = b + dv::NODE;
    let nb = s.r64(n + dn::BUF);
    assert_eq!(s.r64(nb), VT_BUF_MAC, "a duplicate of the slot's buffer");
    assert_ne!(nb, s.r64(SNDDS + 0x78 + 3 * 0x20));
    assert_eq!((s.ri32(n + dn::STREAMED), s.ri32(n + dn::LOOPED)), (0, 1), "a3 > 0: looped");
    assert_eq!(s.ri32(n + dn::FREQ), 22050, "the pitch setter ran (4096 * 22050/4096)");
    assert_eq!(s.ri32(nb + buf::VOLUME), i32::from(crate::tables::DSVOLTAB[127]));
    assert_eq!(s.r8(nb + buf::PLAYING), 1);
    assert_eq!((s.r64(b + dv::SETTIMEMULT), s.r64(b + dv::LOWPASS), s.r64(b + dv::HIGHPASS)), (0, 0, 0));
    assert_eq!(s.r64(b + dv::SETLATENCY), dsrv::ADDR_DSRVSETLATENCY);
    assert_eq!(s.r32(n + dn::LATENCYMS), 100);
    assert_eq!(
        (s.r64(b + dv::GETFRAME), s.r64(b + dv::DYNGETFRAME), s.r64(b + dv::OVER)),
        (dsrv::ADDR_DSRVGETFRAME, dsrv::ADDR_DSRVBUFFERABLE, dsrv::ADDR_DSRVOVER)
    );
    assert_eq!(
        (s.r64(b + dv::STOP), s.r64(b + dv::SETFX), s.r64(b + dv::SET3DPOS)),
        (dsrv::ADDR_DSRVSTOP, dsrv::ADDR_DSRVSETFX, dsrv::ADDR_DSRVSET3DPOS)
    );
    assert_eq!(s.r64(b + dv::CHAIN), 0, "a static voice has no chain");
    // The voice ends through SNDPLATFORM_stop.
    sndplatform_stop(&mut s, 1);
    assert!(!s.is_mapped(nb, 1));
}

#[test]
fn play_dynamic_directsound_voice() {
    let (mut s, vt, t) = session(2);
    let data = s.alloc(0x100, "pcm");
    let (a8, a10) = arrays(&mut s, data);
    let v = vt + voice::SIZE;
    s.w16(v + 0x20, 0x12);
    s.w8(v + 0x1f, 1);
    s.w8(v + 0x1e, 7);
    s.w16(v + 0x1c, 22050);
    s.w16(v + 0x92, 4096);
    assert_eq!(snddrv_play(&mut s, 1, 0, 0, 0, 0, 5000, 300, a8, 0, a10, 0), 0);
    let b = t + dv::SIZE;
    let n = b + dv::NODE;
    assert_eq!(s.ri32(n + dn::STREAMED), 1);
    assert_eq!(s.r64(n + dn::RUN), dsrv::ADDR_DSRV);
    for off in [dv::SETTIMEMULTARG, dv::LOWPASSARG, dv::HIGHPASSARG, dv::GETFRAMEARG] {
        assert_eq!(s.r64(b + off), b + dv::DYNRV);
    }
    assert_eq!(s.r64(b + dv::SETPITCHARG), n);
    assert_eq!(s.r64(b + dv::GETFRAME), sddynrv::ADDR_DYNRVGETFRAME);
    assert_eq!(s.r64(b + dv::OVER), 0, "only a static voice gets the over query");
    // Chain: the dsrv node (order 0), the low pass (order 2, cutoff 5000 < 11025), the
    // high pass (order 3: the high pass got the low pass's argument, the dynrv node), the
    // FT16 (1) and unpack (5) nodes.
    let lp = s.r64(b + 0x20);
    let hp = s.r64(b + 0x28);
    assert!(lp != 0 && hp != 0);
    let mut order = vec![];
    let mut c = s.r64(b + dv::CHAIN);
    while c != 0 {
        order.push(s.r16(c + 0x30));
        c = s.r64(c + 0x10);
    }
    assert_eq!(order, vec![0, 1, 2, 3, 5]);
    assert_eq!(s.r64(b + dv::CHAIN), n);
    // Latency 100 ms at the frequency; the latency silenced and playing.
    assert_eq!(s.r32(n + dn::LATENCY), 2192);
    assert_eq!(s.r32(n + dn::WRITEPOS), 2192);
    assert_eq!(s.r8(s.r64(n + dn::BUF) + buf::PLAYING), 1);
    // The low pass removed again at or above half the rate.
    sddynrv::sfilter_dynrvsetlowpass(&mut s, b + dv::DYNRV, 11025);
    assert_eq!(s.r64(b + 0x20), 0);
    sddynrv::sfilter_dynrvsethighpass(&mut s, b + dv::DYNRV, 0);
    assert_eq!(s.r64(b + 0x28), 0);
    let mut c = s.r64(b + dv::CHAIN);
    order.clear();
    while c != 0 {
        order.push(s.r16(c + 0x30));
        c = s.r64(c + 0x10);
    }
    assert_eq!(order, vec![0, 1, 5]);
    sndplatform_stop(&mut s, 1);
    assert_eq!(s.r64(b + dv::CHAIN), 0);
}

#[test]
fn play_software_voice() {
    let (mut s, vt, t) = session(4);
    let (a8, a10) = arrays(&mut s, 0);
    let mp = s.alloc(16, "mixp");
    crate::dispatch::MIX_VOICE_END.register(0x7300_0c03, |_, _| {});
    s.wi32(mp, 22050);
    s.w8(mp + 4, 4);
    s.w8(mp + 5, 2);
    s.w8(mp + 6, 1);
    s.w64(mp + 8, 0x7300_0c03);
    crate::mix::smixer::mix_create(&mut s, mp);
    s.w8(SNDGS + sndgs::NSPEAKERS, 2);
    let v = vt + voice::SIZE;
    s.w16(v + 0x20, 4);
    s.w8(v + 0x1f, 1);
    s.w8(v + 0x1e, 99);
    s.w16(v + 0x1c, 11025);
    s.wi16(v + 4, 1);
    s.w16(v + 0x48, 0x40);
    s.w16(v + 0x92, 0x1000);
    s.wi8(v + 0x45, 100);
    s.wi8(v + 0x53, 127);
    s.wi16(v + 0x56, 1000);
    assert_eq!(snddrv_play(&mut s, 1, 0, 0, 0, 0, 3000, 200, a8, 7, a10, 0), 0);
    let b = t + dv::SIZE;
    let n = b + dv::NODE;
    assert_eq!((s.r8(n), s.ri16(n + 4), s.r16(n + 0x10)), (1, 1, 0x40), "sarvinit ran");
    assert_eq!(s.rf32(n + 0x1c), 8.0);
    assert_eq!(
        (s.r64(b + dv::SETPITCH), s.r64(b + dv::SETTIMEMULT)),
        (sarv::ADDR_SARVSETPITCH, sarv::ADDR_SARVSETTIMEMULT)
    );
    assert_eq!(
        (s.r64(b + dv::LOWPASS), s.r64(b + dv::HIGHPASS)),
        (sarv::ADDR_SARVSETLOWPASS, sarv::ADDR_SARVSETHIGHPASS)
    );
    assert_eq!(
        (s.r64(b + dv::SET3DPOS), s.r64(b + dv::SETFX), s.r64(b + dv::STOP)),
        (sarv::ADDR_SARVSET3DPOS, sarv::ADDR_SARVSETFX, sarv::ADDR_SARVSTOP)
    );
    assert_eq!(
        (s.r64(b + dv::GETFRAME), s.r64(b + dv::DYNGETFRAME), s.r64(b + dv::SETLATENCY), s.r64(b + dv::OVER)),
        (sarv::ADDR_SARVGETFRAME, 0, 0, 0)
    );
    let mix = s.r64(SNDMIX + sndmix::VOICES);
    let m = mix + 0x70;
    assert_eq!(s.r8(m), 2, "playing");
    // The pitch 0x1000 * 8 = 0x8000 on the mixer voice's resampler; the low pass (3000 Hz
    // of 11025) and the high pass (the low pass's node argument, same voice) in its chain.
    let rs = s.r64(m + 0x50);
    assert_eq!((s.r32(rs + 0x38), s.r16(rs + 0x30)), (0x8000, 0xa0));
    assert!(s.r64(m + 0x60) != 0 && s.r64(m + 0x68) != 0);
    assert_ne!(s.rf32(m + 0x28), 0.0, "fx level set the wet gain");
}

#[test]
fn voice_ranges() {
    let mut s = Snd::new();
    s.w8(SNDGS + sndgs::NMIXVOICES, 24);
    s.wi16(SNDGS + sndgs::NVOICES, 40);
    let o = s.alloc(8, "o");
    sndplatform_getvoicerange(&mut s, 4, o, o + 4);
    assert_eq!((s.ri32(o), s.ri32(o + 4)), (0, 24));
    sndplatform_getvoicerange(&mut s, 0x10, o, o + 4);
    assert_eq!((s.ri32(o), s.ri32(o + 4)), (24, 40));
    sndplatform_getvoicerange(&mut s, 0x14, o, o + 4);
    assert_eq!((s.ri32(o), s.ri32(o + 4)), (0, 24), "bit 2 first");
    s.w64(o, 0x1234_5678_9abc);
    sndplatform_getvoicerange(&mut s, 1, o, o + 4);
    assert_eq!(s.r64(o), 0x1234_5678_9abc);
}

#[test]
fn outputcaps_defaults() {
    let mut s = Snd::new();
    s.aq.log = Some(Vec::new());
    assert_eq!(sndplatform_outputcaps(&mut s), 0);
    let g = SNDGS;
    let c = s.alloc(8, "caps");
    crate::win::sdirectx::snddx_caps(&mut s, c, c + 4);
    let hw = s.r8(c);
    assert_eq!((s.r8(g + 0xa), s.r8(g + 0xc)), (hw, s.r8(c + 4)));
    assert_eq!(
        (s.r16(g), s.r16(g + 2), s.r8(g + 4), s.r8(g + 5), s.r8(g + 6)),
        (11025, 48000, 1, if hw > 4 { 4 } else { 2 }, 128)
    );
    assert_eq!(
        (s.r8(g + 0x2e), s.r8(g + 0x31), s.r8(g + 0x47), s.r8(g + 0x48), s.r16(g + 0x2a), s.r8(g + 0x41)),
        (24, 0, 0x10, 2, 22050, 25)
    );
    assert_eq!((s.r8(g + 0x4d), s.r16(g + 0x50), s.r8(g + 0x34), s.r8(g + 0x3d), s.r8(g + 0x40)), (1, 0x24, 10, 1, 0));
    assert_eq!(s.r8(g + 0x13), if hw != 0 { 3 } else { 1 });
    assert_eq!((s.r32(g + 0x98), s.r64(g + 0xa8), s.r32(g + 0xcc)), (0xc0004000, 0xe000a00060002000, 0xeaaa9555));
    assert_eq!(s.r8(g + sndgs::F1B7), 0);
}

#[test]
fn outputset_clamps_and_filters_render_modes() {
    let mut s = Snd::new();
    let g = SNDGS;
    let caps = |s: &mut Snd| {
        s.w16(g, 11025);
        s.w16(g + 2, 48000);
        s.w8(g + 4, 1);
        s.w8(g + 5, 4);
        s.w8(g + 6, 128);
        s.w8(g + 0xa, 8);
        s.w8(g + 0xc, 0);
    };
    caps(&mut s);
    s.w8(g + 0x48, 6);
    s.w16(g + 0x2a, 60000);
    s.w8(g + 0x2e, 200);
    s.w8(g + 0x31, 100);
    s.w8(g + 0x47, 40);
    s.w8(g + 0x3e, 1);
    s.w8(g + 0x34, 0);
    s.w8(g + 0x3d, 1);
    s.w8(g + sndgs::F1B7, 0xff);
    // Modes: 0x24 software, 0 (dropped), 0x91 static DS, 0x92 dynamic DS.
    s.w8(g + sndgs::NRENDERMODES, 4);
    for (i, m) in [0x24u16, 0, 0x91, 0x92].iter().enumerate() {
        s.w16(g + sndgs::RENDERMODES + 2 * i as u64, *m);
    }
    assert_eq!(sndplatform_outputset(&mut s), 0);
    assert_eq!(s.r8(g + 0x48), 2, "no per-speaker layout: at most 2");
    assert_eq!((s.r16(g + 0x2a), s.r8(g + 0x2e), s.r8(g + 0x31), s.r8(g + 0x47)), (48000, 128, 8, 0x20));
    assert_eq!(s.r16(g + sndgs::NVOICES), 136);
    assert_eq!(s.r8(g + 0x3e), 0, "no EAX without the hardware");
    assert_eq!(s.r8(g + sndgs::NRENDERMODES), 3);
    assert_eq!((s.r16(g + 0x50), s.r16(g + 0x52), s.r16(g + 0x54)), (0x24, 0x91, 0x92));
    assert_eq!((s.r8(SNDDRV + snddrv::HW3D), s.r8(SNDDRV + snddrv::DYNAMIC), s.r8(SNDDRV + snddrv::STATIC)), (1, 1, 1));
    assert_eq!(s.r8(g + 0x34), 1, "timer clipped to 1..200");
    assert_eq!((s.r8(g + sndgs::F1B7), s.r8(g + 0x3d)), (0xfd, 0), "no SSE on this CPU");
    // No DirectSound voices: the DS modes are dropped and the count stays 0.
    caps(&mut s);
    s.w8(g + 0x31, 0);
    s.w8(g + 0x2e, 24);
    s.w8(g + 0x40, 1);
    s.w8(g + 0x48, 4);
    for (i, m) in [0x91u16, 0x24, 0x92].iter().enumerate() {
        s.w16(g + sndgs::RENDERMODES + 2 * i as u64, *m);
    }
    s.w8(g + sndgs::NRENDERMODES, 3);
    sndplatform_outputset(&mut s);
    assert_eq!(s.r8(g + 0x48), 4, "per-speaker with more than 4 hardware voices");
    assert_eq!((s.r8(g + sndgs::NRENDERMODES), s.r16(g + 0x50)), (1, 0x24));
    assert_eq!(s.r8(SNDDRV + snddrv::HW3D), 0);
    assert_eq!(s.r16(g + sndgs::NVOICES), 24);
    // Total above 256: the excess comes off the DirectSound voices.
    caps(&mut s);
    s.w8(g + 6, 255);
    s.w8(g + 0xa, 255);
    s.w8(g + 0x2e, 200);
    s.w8(g + 0x31, 100);
    s.w8(g + sndgs::NRENDERMODES, 1);
    s.w16(g + 0x50, 0x92);
    sndplatform_outputset(&mut s);
    assert_eq!((s.r16(g + sndgs::NVOICES), s.r8(g + 0x31)), (256, 100u8.wrapping_sub(300u32.trunc::<u8>())));
    // Once initialized only the quality is kept from the request.
    s.w8(g + sndgs::INITED, 1);
    let saved: Vec<u8> = (0..0xb0u64).map(|i| (i * 7).trunc::<u8>()).collect();
    s.write_bytes(g + 0x100, &saved);
    s.w8(g + 0x41, 3);
    sndplatform_outputset(&mut s);
    let mut want = saved.clone();
    want[0x21] = 3;
    assert_eq!(s.bytes(g + 0x20, 0xb0), &want[..]);
    assert_eq!(s.r8(SNDMIX + sndmix::QUALITY), 3);
}

/// Behaviour: re-applying the dry level writes the mixer's dry target only for a software voice and
/// leaves a DirectSound voice completely alone. Why: a DirectSound voice has no mixer voices and a
/// null driver state, so touching it would fault; a software voice must get its gain re-pushed.
#[test]
fn setdrylevel_only_for_software_voices() {
    use crate::globals::{SNDMIX, mixvoice as mv, sndmix};
    let mut s = Snd::new();
    let vt = s.alloc(2 * voice::SIZE.wrap::<usize>(), "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    let t = s.alloc(3 * dv::SIZE.wrap::<usize>(), "drv");
    s.w64(SNDDRV + snddrv::VOICES, t);
    let mix = s.alloc(3 * mv::SIZE.wrap::<usize>(), "mix");
    s.w64(SNDMIX + sndmix::VOICES, mix);
    s.w8(SNDGS + sndgs::NSPEAKERS, 1);
    // Both voices carry the same volume data; only voice 1 is a software voice (flag 4) mapped to
    // mixer voice 2, whose per-speaker level is 0x4000.
    for k in 0..2u64 {
        let v = vt + k * voice::SIZE;
        s.w8(v + 0x1f, 1);
        s.wi16(v + 4, 2);
        s.wi8(v + 0x45, 127);
        s.wi8(v + 0x53, 100);
    }
    s.wi16(t + 2 * dv::SIZE, 0x4000);
    let voice0_before = s.bytes(vt, voice::SIZE.wrap::<usize>()).to_vec();
    let mix_before = s.bytes(mix, 3 * mv::SIZE.wrap::<usize>()).to_vec();

    // A DirectSound voice: no SetVolume (its null driver state would fault) and no mixer write.
    sndplatform_setdrylevel(&mut s, 0);
    assert_eq!(s.bytes(vt, voice::SIZE.wrap::<usize>()), &voice0_before[..]);
    assert_eq!(s.bytes(mix, 3 * mv::SIZE.wrap::<usize>()), &mix_before[..], "voice 0 must not reach the mixer");
    sndplatform_setdrylevel(&mut s, 1);
    assert_eq!(s.bytes(mix, 3 * mv::SIZE.wrap::<usize>()), &mix_before[..], "voice 1 is not a software voice yet");

    // Voice 1 as a software voice: its dry target is written for mixer voice 2 only.
    s.w16(vt + voice::SIZE + 0x20, 4);
    sndplatform_setdrylevel(&mut s, 1);
    let g = 100.0f32 * 127.0 * f32::from_bits(0x31020714);
    assert_eq!(s.rf32(mix + 2 * mv::SIZE + mv::DRYTARGET).to_bits(), (f32::from(0x4000i16) * g).to_bits());
    assert_eq!(s.r8(mix + 2 * mv::SIZE + mv::RAMP), 1);
    assert_eq!(s.bytes(mix, 2 * mv::SIZE.wrap::<usize>()), &mix_before[..2 * mv::SIZE.wrap::<usize>()]);
    // Voice 0 is still not a software voice: calling it again changes nothing further.
    let after = s.bytes(mix, 3 * mv::SIZE.wrap::<usize>()).to_vec();
    sndplatform_setdrylevel(&mut s, 0);
    assert_eq!(s.bytes(mix, 3 * mv::SIZE.wrap::<usize>()), &after[..]);
    isnd_serve();
}

#[test]
fn playtimbre_passes_the_patch_to_play() {
    let (mut s, vt, t) = session(2);
    let bank = s.alloc(0x400, "bank");
    let h = s.alloc(0xe0, "hdr");
    s.wi8(h + 3, 1);
    s.wi32(h + 0x90, 0x123);
    s.wi32(h + 0x80, 0);
    s.wi32(h + 0x84, 0);
    let v = vt + voice::SIZE;
    s.w16(v + 0x20, 0x12);
    s.w8(v + 0x1f, 1);
    s.w8(v + 0x1e, 7);
    s.w16(v + 0x1c, 22050);
    s.w16(v + 0x92, 4096);
    assert_eq!(crate::win::sdplay::sndplatform_playtimbre(&mut s, h, bank, 1, 9, 9, 20000, 0,), 0);
    let un = s.r64(t + dv::SIZE + dv::UNPACK);
    assert_eq!(s.r64(un + 0x38), bank + 0x123, "data = bank + hdr+0x90[0]");
    assert_eq!(s.r64(t + dv::SIZE + 0x20), 0, "cutoff 20000 >= 11025: no low pass");
    // Static voice of an unresolved patch: play returns -15 because the key header's field is 0.
    s.w16(v + 0x20, 0x11);
    assert_eq!(crate::win::sdplay::sndplatform_playtimbre(&mut s, h, bank, 1, 0, 0, 0, 0), -15);
}
