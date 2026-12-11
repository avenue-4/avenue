use super::*;
use crate::dispatch::{KS_QUERY_SUPPORT, KS_SET};
use crate::globals::SNDDS;
use crate::mac::dsound_3d_mac::IDirectSound3DBufferMac;
use crate::mac::dsound_mac::{DSERR_INVALIDPARAM, IDirectSoundBufferMac, buf, direct_sound_create};
use crate::test_util::{heap, snd_mixer};
use std::cell::RefCell;

thread_local! {
    static KS: RefCell<Vec<(u64, u32, f32)>> = const { RefCell::new(Vec::new()) };
}
const KS_VT: u64 = 0x7300_0b01;
const UP: u64 = 0x7300_0b02;

fn ks_set(s: &mut Snd, _this: SndPtr, guid: SndPtr, id: u32, _i: SndPtr, _n: u32, value_ptr: SndPtr, len: u32) -> i32 {
    assert_eq!(len, 4);
    KS.with(|k| k.borrow_mut().push((guid, id, s.rf32(value_ptr))));
    0
}
fn ks_q(_: &mut Snd, _: SndPtr, _: SndPtr, _: u32, _: SndPtr) -> i32 {
    0
}

/// The upstream double: writes `frames` i16 samples `k, k+1, ..` (k = u32 at node + 0x40, then
/// advanced) into `b` and returns the i32 at node + 0x44 when non-zero, else the frames.
fn up_run(s: &mut Snd, n: SndPtr, frames: u32, _a: SndPtr, b: SndPtr, port: i32) -> u32 {
    assert_eq!(port, 3, "the node's port byte");
    let k = s.r32(n + 0x40);
    for i in 0..u64::from(frames) {
        s.w16(b + 2 * i, (u64::from(k) + i).trunc::<u16>());
    }
    s.w32(n + 0x40, k + frames);
    let r = s.ri32(n + 0x44);
    if r != 0 { r.cast_unsigned() } else { frames }
}

/// An instance with the heap, the shim device at `_sndds+0` and a voice node.
fn setup() -> (Snd, SndPtr) {
    KS_SET.register(KS_VT, ks_set);
    KS_QUERY_SUPPORT.register(KS_VT, ks_q);
    FILTER.register(UP, up_run);
    let mut s = snd_mixer();
    heap(&mut s);
    s.drv_offline = true;
    s.aq.log = Some(Vec::new());
    direct_sound_create(&mut s, 0, SNDDS, 0);
    let n = s.alloc(0x70, "node");
    (s, n)
}

fn params(s: &mut Snd, src: SndPtr, rate: u16, looped: i8, eax: u8) -> SndPtr {
    let p = s.alloc(0x20, "params");
    let ds = s.r64(SNDDS);
    s.w64(p, ds);
    s.w64(p + 8, src);
    s.w16(p + 0x10, rate);
    s.wi8(p + 0x12, looped);
    s.w8(p + 0x13, eax);
    p
}

#[test]
fn getcaps_reads_the_secondary_rates() {
    let (mut s, _) = setup();
    let ds = s.r64(SNDDS);
    sfilteri_dsrvgetcaps(&mut s, ds);
    let caps = s.alloc(0x60, "caps");
    s.w32(caps, 0x60);
    vcall::get_caps(&mut s, ds, caps);
    assert_eq!(s.r16(SFDSS), 1);
    assert_eq!(s.r16(SFDSS + 2), s.r16(caps + 8));
    assert_eq!(s.r32(SFDSS + 4), s.r32(caps + 0xc));
}

#[test]
fn init_streamed_voice_and_its_setters() {
    let (mut s, n) = setup();
    let p = params(&mut s, 0, 22050, 0, 0);
    assert_eq!(sfilter_dsrvinit(&mut s, n, p), 1);
    assert_eq!(s.r16(SFDSS), 1, "caps read on first init");
    assert_eq!((s.r64(n + node::RUN), s.ri32(n + node::STREAMED), s.ri32(n + node::ENDLEFT)), (ADDR_DSRV, 1, -1));
    let b = s.r64(n + node::BUF);
    assert_eq!(s.r64(b), crate::mac::dsound_mac::VT_BUF_MAC);
    assert_eq!(s.r64(b + buf::SIZE), 0x8000);
    assert_ne!(s.r64(n + node::BUF3D), 0);
    assert_eq!(s.r64(n + node::KSPROP), 0);
    assert_eq!(s.rf32(n + node::PITCHSCALE), 22050.0 / 4096.0);
    // Pitch: clamped to the caps' rates; the latency in frames follows the frequency.
    s.wi16(SFDSS + 2, 100);
    s.wi32(SFDSS + 4, 30000);
    s.wi32(n + node::LATENCYMS, 50);
    for (pitch, f) in [(4096, 22050), (0, 100), (8192, 30000), (-4096, 100), (16, 100), (100, 538)] {
        sfilter_dsrvsetpitch(&mut s, n, pitch);
        assert_eq!(s.ri32(n + node::FREQ), f, "pitch {pitch}");
        assert_eq!(s.r32(n + node::LATENCY), f.cast_unsigned() * 50 / 1000);
    }
    // Latency: frames at the frequency, multiple of 16.
    s.wi32(n + node::FREQ, 22050);
    sfilter_dsrvsetlatency(&mut s, n, 100);
    assert_eq!((s.ri32(n + node::LATENCYMS), s.r32(n + node::LATENCY)), (100, 0x89d & 0x7ffff0));
    sfilter_dsrvsetlatency(&mut s, n, 1_000_000);
    assert_eq!(s.r32(n + node::LATENCY), (1_000_000u32.wrapping_mul(22050) / 1000) & 0x7ffff0);
    // 3D position: the vector of iSNDaetoxyz over 65536.
    sfilter_dsrvset3dpos(&mut s, n, 0x4000_0000, 0);
    let v = s.alloc(12, "v");
    crate::cmn::saetoxyz::isnd_aetoxyz(&mut s, 0x4000_0000, 0, v);
    let k = f32::from_bits(0x37800000);
    let want = [s.rf32(v) * k, s.rf32(v + 4) * k, k * s.rf32(v + 8)];
    let b3 = s.r64(n + node::BUF3D);
    IDirectSound3DBufferMac::get_position(&mut s, b3, v);
    assert_eq!([s.rf32(v), s.rf32(v + 4), s.rf32(v + 8)], want);
    // Fx without an IKsPropertySet: nothing; with one, the reverb mix.
    sfilter_dsrvsetfx(&mut s, n, 1000);
    assert!(KS.with(|k| k.borrow().is_empty()));
    let ks = s.alloc(8, "ks");
    s.w64(ks, KS_VT);
    s.w64(n + node::KSPROP, ks);
    sfilter_dsrvsetfx(&mut s, n, 32767);
    sfilter_dsrvsetfx(&mut s, n, -100);
    let got = KS.with(|k| std::mem::take(&mut *k.borrow_mut()));
    let g = crate::win::sdirectx::DSPROPSETID_EAXBUFFER_REVERBPROPERTIES;
    assert_eq!(got, vec![(g, 1, 32767.0 * f32::from_bits(0x38000100)), (g, 1, -100.0 * f32::from_bits(0x38000100))]);
}

#[test]
fn init_failures_release_everything() {
    let (mut s, n) = setup();
    // EAX asked: the shim has no IKsPropertySet.
    let p = params(&mut s, 0, 22050, 0, 1);
    assert_eq!(sfilter_dsrvinit(&mut s, n, p), 0);
    assert_eq!(s.r64(n + node::KSPROP), 0);
    let b = s.r64(n + node::BUF);
    assert!(b != 0 && !s.is_mapped(b, 1), "the buffer was released");
    // A static voice on a buffer that cannot be duplicated (not a static one).
    let (mut s, n) = setup();
    let p = params(&mut s, 0, 22050, 0, 0);
    assert_eq!(sfilter_dsrvinit(&mut s, n, p), 1);
    let src = s.r64(n + node::BUF);
    let n2 = s.alloc(0x70, "node2");
    let p = params(&mut s, src, 11025, 1, 0);
    let ds = s.r64(SNDDS);
    assert_eq!(vcall::duplicate_sound_buffer(&mut s, ds, src, n2 + node::BUF), DSERR_INVALIDPARAM);
    assert_eq!(sfilter_dsrvinit(&mut s, n2, p), 0);
    assert_eq!((s.ri32(n2 + node::STREAMED), s.ri32(n2 + node::LOOPED), s.r64(n2 + node::BUF)), (0, 1, 0));
}

#[test]
fn streams_through_the_ring() {
    let (mut s, n) = setup();
    let p = params(&mut s, 0, 22050, 0, 0);
    assert_eq!(sfilter_dsrvinit(&mut s, n, p), 1);
    s.wi32(n + node::FREQ, 22050);
    sfilter_dsrvsetlatency(&mut s, n, 100); // 2192 frames
    let lat = s.r32(n + node::LATENCY);
    assert_eq!(lat, 2192);
    let up = s.alloc(0x48, "up");
    s.w64(up, UP);
    s.w64(n + node::UPSTREAM, up);
    s.w8(n + node::PORT, 3);
    let b = s.r64(n + node::BUF);
    let data = s.r64(b + buf::DATA);
    s.memset(data, 0x55, 0x8000);
    assert_eq!(sfilter_dsrvplay(&mut s, n), 0);
    assert_eq!(s.r32(n + node::WRITEPOS), lat);
    assert!(s.bytes(data, 2 * lat as usize).iter().all(|&x| x == 0), "the latency silenced");
    assert_eq!(s.r8(data + 2 * u64::from(lat)), 0x55);
    assert_eq!(s.r8(b + buf::PLAYING), 1);
    let (a, bb) = (s.alloc(0x8000, "a"), s.alloc(0x8000, "b"));
    // 0 frames: 1, nothing written.
    assert_eq!(sfilter_dsrv(&mut s, n, 0, a, bb, 0), 1);
    assert_eq!(sfilter_dsrv(&mut s, n, 256, a, bb, 0), 256);
    assert_eq!(s.r32(n + node::WRITEPOS), lat + 256);
    assert_eq!((s.r16(data + 2 * u64::from(lat)), s.r16(data + 2 * (u64::from(lat) + 255))), (0, 255));
    // Across the ring's end: two parts, the position wraps.
    s.w32(n + node::WRITEPOS, 0x4000 - 100);
    assert_eq!(sfilter_dsrv(&mut s, n, 300, a, bb, 0), 300);
    assert_eq!(s.r32(n + node::WRITEPOS), 200);
    assert_eq!(s.r16(data + 2 * (0x4000 - 100)), 256);
    assert_eq!(s.r16(data), 256 + 100, "second part from the upstream's next call");
    assert_eq!(s.r16(data + 2 * 199), 256 + 299);
    // Upstream result 1 (or 0): silence.
    s.wi32(up + 0x44, 1);
    assert_eq!(sfilter_dsrv(&mut s, n, 16, a, bb, 0), 16);
    assert!((200..216u64).all(|i| s.r16(data + 2 * i) == 0));
    // A negative result copies and starts the countdown; then -1 once it runs out.
    s.wi32(up + 0x44, -5);
    assert_eq!(sfilter_dsrv(&mut s, n, 16, a, bb, 0), 16);
    assert_ne!(s.r16(data + 2 * 216), 0);
    assert_eq!(s.r32(n + node::ENDLEFT), lat);
    s.w32(n + node::ENDLEFT, 32);
    assert_eq!(sfilter_dsrv(&mut s, n, 16, a, bb, 0), 16);
    assert_eq!(s.ri32(n + node::ENDLEFT), 16);
    let w = s.r32(n + node::WRITEPOS);
    assert_eq!(sfilter_dsrv(&mut s, n, 16, a, bb, 0), 0xffff_ffff);
    assert_eq!((s.ri32(n + node::ENDLEFT), s.r32(n + node::WRITEPOS)), (0, w), "nothing written");
    // Without an upstream the parts are left as they are.
    s.w32(n + node::ENDLEFT, 0xffff_ffff);
    s.w64(n + node::UPSTREAM, 0);
    s.memset(data, 0x77, 64);
    s.w32(n + node::WRITEPOS, 0);
    assert_eq!(sfilter_dsrv(&mut s, n, 16, a, bb, 0), 16);
    assert_eq!(s.r8(data), 0x77);
}

#[test]
fn queries_over_the_buffer_cursors() {
    let (mut s, n) = setup();
    let p = params(&mut s, 0, 22050, 0, 0);
    assert_eq!(sfilter_dsrvinit(&mut s, n, p), 1);
    let b = s.r64(n + node::BUF);
    let pos = s.alloc(8, "pos");
    for (play, chunk, next, lat, wp) in [
        (0u64, 0u32, 0u64, 0u32, 0u32),
        (0x1000, 0x400, 0x2000, 2192, 100),
        (0x7ffe, 0x400, 0x7c00, 2192, 0x3f00),
        (0, 0, 0, 0, 0x100),
    ] {
        s.w64(b + buf::PLAYPOS, play);
        s.w32(b + buf::CHUNK, chunk);
        s.w64(b + buf::NEXTPOS, next);
        s.w32(n + node::LATENCY, lat);
        s.w32(n + node::WRITEPOS, wp);
        IDirectSoundBufferMac::get_current_position(&mut s, b, pos, pos + 4);
        let (pc, wc) = (s.r32(pos), s.r32(pos + 4));
        assert_eq!(sfilter_dsrvgetframe(&mut s, n), (pc >> 1).cast_signed());
        let d = ((wc >> 1) & 0xffffff0).wrapping_add(lat).wrapping_sub(wp);
        let want = ((if d <= 0x3fff { d } else { d.wrapping_sub(0x4000) }).cast_signed()).max(0);
        assert_eq!(sfilter_dsrvbufferable(&mut s, n), want, "{play:#x} {wp:#x}");
    }
    // Over: 1 while not playing, 0 once playing.
    IDirectSoundBufferMac::get_status(&mut s, b, pos);
    assert_eq!(sfilter_dsrvover(&mut s, n), (!s.r32(pos) & 1).cast_signed());
    assert_eq!(sfilter_dsrvplay(&mut s, n), 0);
    IDirectSoundBufferMac::get_status(&mut s, b, pos);
    assert_eq!(sfilter_dsrvover(&mut s, n), (!s.r32(pos) & 1).cast_signed());
    sfilter_dsrvstop(&mut s, n);
    assert!(!s.is_mapped(b, 1), "stop released the buffer");
}
