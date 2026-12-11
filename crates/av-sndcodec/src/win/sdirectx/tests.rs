use super::*;
use crate::dispatch::{DRV_GETFRAME, DRV_OVER, DRV_STOP, FILTER, KS_QUERY_SUPPORT, KS_SET, TIMER_HOOK};
use crate::globals::voice;
use crate::mac::audio_queue;
use crate::panic_text;
use crate::test_util::{heap, snd_mixer};

fn caught<R>(f: impl FnOnce() -> R) -> Option<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).err().map(|e| panic_text(&*e))
}

/// An instance with the heap, the mixer's decoders and the driver offline.
fn offline() -> Snd {
    let mut s = snd_mixer();
    heap(&mut s);
    s.drv_offline = true;
    s
}

/// `_sndgs` for a session: 22050 Hz, `nspk` speakers, `nv` voices (`mixv` of them mixer voices).
fn gs(s: &mut Snd, nspk: u8, per: bool, nv: i16, mixv: u8) {
    s.w16(SNDGS + sndgs::RATE, 22050);
    s.w8(SNDGS + sndgs::NSPEAKERS, nspk);
    s.w8(SNDGS + sndgs::PERSPEAKER, u8::from(per));
    s.w8(SNDGS + sndgs::NMIXVOICES, mixv);
    s.wi16(SNDGS + sndgs::NVOICES, nv);
    let vt = s.alloc((nv.max(1).wrap::<u64>() * voice::SIZE).wrap::<usize>(), "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
}

#[test]
fn timbre_table_add_remove_lookup() {
    let mut s = Snd::new();
    assert_eq!(snddrv_lookuptimbre(&s, 5), 0, "no table");
    assert_eq!(snddrv_addtimbre(&mut s, 5), 0, "capacity 0: nothing");
    s.w16(SNDDRV + snddrv::NTIMBRES, 3);
    assert!(caught(|| snddrv_addtimbre(&mut s.clone(), 5)).is_some(), "a null table with a capacity faults (bug kept)");
    let t = s.alloc(3 * 16, "timbres");
    s.w64(SNDDRV + snddrv::TIMBRES, t);
    assert_eq!(snddrv_addtimbre(&mut s, 0x11), t);
    assert_eq!(snddrv_addtimbre(&mut s, 0x22), t + 16);
    assert_eq!(snddrv_addtimbre(&mut s, 0x33), t + 32);
    assert_eq!(snddrv_addtimbre(&mut s, 0x44), 0, "full");
    assert_eq!(snddrv_lookuptimbre(&s, 0x22), t + 16);
    assert_eq!(snddrv_lookuptimbre(&s, 0x44), 0);
    snddrv_removetimbre(&mut s, 0x22);
    assert_eq!(s.r64(t + 16), 0);
    assert_eq!(snddrv_lookuptimbre(&s, 0x22), 0);
    snddrv_removetimbre(&mut s, 0x99); // absent: no-op
    assert_eq!(snddrv_addtimbre(&mut s, 0x55), t + 16, "the freed entry is reused");
    assert_eq!(snddrv_lookuptimbre(&s, 0), 0, "key 0 matches a free entry only when one exists");
}

#[test]
fn hardware_slots_alloc_create_remove() {
    let mut s = offline();
    for k in 1..=255 {
        assert_eq!(snddrv_allochardwareslot(&s), k);
        s.w64(slot(k), 1);
    }
    assert_eq!(snddrv_allochardwareslot(&s), 0, "all 255 taken");
    s.w64(slot(7), 0);
    assert_eq!(snddrv_allochardwareslot(&s), 7);
    // No device: create3dbuf does nothing; removebuf only clears the slot.
    assert_eq!(snddx_create3dbuf(&mut s, 8, 22050, 100, 0, 0, 0x1234), 0);
    assert_eq!(s.r64(slot(7)), 0);
    s.w64(slot(9), 0x55);
    assert_eq!(snddx_removebuf(&mut s, 9), 0);
    assert_eq!(s.r64(slot(9)), 0);
    // An empty slot is not created.
    assert_eq!(snddx_createslot(&mut s, 7), 0);
}

#[test]
fn create3dbuf_faults_in_convertsample_as_the_original() {
    // With a device, the slot's buffer is created and locked, then SNDDRV_convertsample writes
    // through its null `_VirtualAlloc` block: the original faults there, the port panics.
    let mut s = offline();
    direct_sound_create(&mut s, 0, SNDDS, 0);
    let data = s.alloc_bytes(vec![0; 256], "pcm");
    let e = caught(|| snddx_create3dbuf(&mut s, 8, 22050, 64, 0, 0, data)).expect("faults");
    assert!(e.contains("at 0x0"), "{e}");
}

#[test]
fn convertsample_faults_for_every_type() {
    for ty in [4, 8, 9, 10, 15] {
        let mut s = offline();
        let mp = s.alloc(16, "mixp");
        s.w32(mp, 22050);
        s.w8(mp + 5, 1);
        mix_create(&mut s, mp);
        let data = s.alloc_bytes(vec![0x40; 8192], "sample");
        let dst = s.alloc(4096, "dst");
        let e = caught(|| snddrv_convertsample(&mut s, data, ty, 0, 0, 100, dst, 8)).expect("faults");
        // The null block (and for type 15 the mixer's stored pointer, which creation leaves null).
        assert!(e.contains("at 0x0"), "type {ty}: {e}");
    }
    let mut s = offline();
    let e = caught(|| snddrv_convertsample(&mut s, 0, 3, 0, 0, 100, 0, 8)).expect("faults");
    assert!(e.contains("0x8"), "an unknown type reads the null node's +8: {e}");
}

/// A run filter that writes ramp floats so the conversion tail can be checked. The block is
/// null (`_VirtualAlloc` fails on this platform): the tests map page zero, which the original
/// never has, to reach the code after the unpacker.
fn ramp(s: &mut Snd, _node: u64, n: u32, _a: u64, out: u64, _p: i32) -> u32 {
    let vals = [0.0f32, 40000.0, -40000.0, 1.9, -1.9, f32::NAN, 32767.0, -32768.0];
    for i in 0..u64::from(n) {
        s.wf32(out + 4 * i, vals[i.wrap::<usize>() % 8]);
    }
    n
}
fn init_ramp(s: &mut Snd, node: u64, _p: u64) {
    s.w64(node, 0x7300_0401);
}

#[test]
fn convertsample_clamps_and_frees_with_slot_15() {
    let mut s = offline();
    s.map(0, 0x1_0000, "page zero (test)");
    FILTER.register(0x7300_0401, ramp);
    UNPACK_INIT.register(0x7300_0402, init_ramp);
    s.w64(SNDMIX + 0xa0, 0x7300_0402);
    let dst = s.alloc(64, "dst");
    // Slot 15 asks for min(done, 1152) frames: 0 first, so 3000 frames write only block 2..3.
    assert_eq!(snddrv_convertsample(&mut s, 0, 15, 0, 0, 3000, dst, 0), 0);
    assert_eq!(s.r64(dst), 0, "bits != 8: nothing converted");
    assert!(s.va_region_map.is_empty());
    // A loop: frames start..=end, from the moved pointer (the first block is 0: min(0, 1152)).
    let mut s = offline();
    s.map(0, 0x1_0000, "page zero (test)");
    FILTER.register(0x7300_0401, ramp);
    UNPACK_INIT.register(0x7300_0402, init_ramp);
    s.w64(SNDMIX + 0xa0, 0x7300_0402);
    let dst = s.alloc(64, "dst");
    s.memset(dst, 0xee, 64);
    snddrv_convertsample(&mut s, 0, 15, 1152, 1159, 4000, dst, 8);
    let got: Vec<u16> = (0..8).map(|i| s.r16(dst + 2 * i)).collect();
    assert_eq!(got, vec![0, 0x7fff, 0x8000, 1, 0xffff, 0, 0x7fff, 0x8000]);
    assert_eq!(s.r16(dst + 16), 0xeeee, "exactly end - start + 1 frames");
    assert!(s.va_region_map.is_empty(), "nothing was ever allocated");
}

#[test]
fn checklatency_branches() {
    let mut s = Snd::new();
    let set = |s: &mut Snd, w: u32, p: u32, lat: i32, len: i32| {
        s.w32(SNDDS + sndds::WRITTEN, w);
        s.w32(SNDDS + sndds::PLAYED, p);
        s.wi32(SNDDS + sndds::LATENCY, lat);
        s.wi32(SNDDS + sndds::BUFFRAMES, len);
        s.wi32(SNDDS + sndds::MAXLATENCY, 0x400);
    };
    // Underrun: latency grows by the shortfall rounded to 16, capped.
    set(&mut s, 100, 150, 0x40, 1000);
    s.wi32(SNDDS + sndds::NGOOD, 9);
    snddrv_checklatency(&mut s);
    assert_eq!(s.ri32(SNDDS + sndds::LATENCY), (15 + 50 + 0x40) & 0xffff0);
    assert_eq!(s.ri32(SNDDS + sndds::NGOOD), 0);
    set(&mut s, 100, 2000, 0x40, 1000);
    snddrv_checklatency(&mut s);
    assert_eq!(s.ri32(SNDDS + sndds::LATENCY), 0x400, "capped at the maximum");
    // written == 0 after an underrun: nothing.
    set(&mut s, 0, 10, 0x40, 1000);
    snddrv_checklatency(&mut s);
    assert_eq!(s.ri32(SNDDS + sndds::LATENCY), 0x40);
    // A buffer ahead: written loses a buffer length.
    set(&mut s, 3000, 1000, 0x40, 1000);
    s.wi32(SNDDS + sndds::NGOOD, 0);
    s.wi32(SNDDS + sndds::MINMARGIN, 5000);
    snddrv_checklatency(&mut s);
    assert_eq!(s.r32(SNDDS + sndds::WRITTEN), 2000);
    assert_eq!(s.ri32(SNDDS + sndds::MINMARGIN), 1000);
    assert_eq!(s.ri32(SNDDS + sndds::NGOOD), 1);
    // Rebase past 0x11000000.
    set(&mut s, 0x1100_0010, 0x1100_0000, 0x40, 1000);
    snddrv_checklatency(&mut s);
    assert_eq!((s.r32(SNDDS + sndds::WRITTEN), s.r32(SNDDS + sndds::PLAYED)), (0x0100_0010, 0x0100_0000));
    // 3000 good serves, every 10th lowers the latency by 16 when the margin allows.
    set(&mut s, 1100, 1000, 0x80, 1000);
    s.wi32(SNDDS + sndds::NGOOD, 2999);
    s.wi32(SNDDS + sndds::MINMARGIN, 5000);
    snddrv_checklatency(&mut s);
    assert_eq!(s.ri32(SNDDS + sndds::LATENCY), 0x70);
    assert_eq!(s.ri32(SNDDS + sndds::MINMARGIN), 1000, "the margin restarts at the buffer length");
    set(&mut s, 1010, 1000, 0x80, 1000);
    s.wi32(SNDDS + sndds::NGOOD, 3009);
    s.wi32(SNDDS + sndds::MINMARGIN, 5000);
    snddrv_checklatency(&mut s);
    assert_eq!(s.ri32(SNDDS + sndds::LATENCY), 0x80, "margin 10 < 17: kept");
}

static KS_LOG: Mutex<Vec<(u32, Vec<u8>)>> = Mutex::new(Vec::new());
const KS_VT: u64 = 0x7300_0500;
fn ks_set_fake(s: &mut Snd, t: SndPtr, g: SndPtr, id: u32, _i: SndPtr, _n: u32, d: SndPtr, len: u32) -> i32 {
    assert_eq!(s.bytes(g, 24), s.bytes(DSPROPSETID_EAX_REVERBPROPERTIES, 24));
    KS_LOG.lock().unwrap().push((id, s.bytes(d, len as usize).to_vec()));
    i32::from(s.r32(t + 8) == id)
}
fn ks_qs_fake(s: &mut Snd, _t: SndPtr, _g: SndPtr, _id: u32, out: SndPtr) -> i32 {
    s.w32(out, 3);
    0
}

#[test]
fn fxinit_without_and_with_eax() {
    let mut s = Snd::new();
    assert_eq!(snddx_fxinit(&mut s, 30, 5, 6), -1, "no EAX");
    assert_eq!((s.r32(SNDDS + sndds::FXTYPE), s.r32(SNDDS + sndds::FXA), s.r32(SNDDS + sndds::FXB)), (30, 5, 6));
    KS_SET.register(KS_VT, ks_set_fake);
    let ks = s.alloc(16, "ks");
    s.w64(ks, KS_VT);
    s.w64(SNDDS + sndds::KSPROP, ks);
    s.w8(SNDDS + sndds::EAX, 1);
    let _g = KS_LOG.lock().unwrap().drain(..).count();
    assert_eq!(snddx_fxinit(&mut s, 30, 0x800000, 0x400000), 0);
    assert_eq!(snddx_fxinit(&mut s, 1, 7, 7), 0);
    s.w32(ks + 8, 3); // the decay Set fails
    assert_eq!(snddx_fxinit(&mut s, 110, 100, -1), -1);
    let log = KS_LOG.lock().unwrap().drain(..).collect::<Vec<_>>();
    let f = |v: f32| v.to_bits().to_le_bytes().to_vec();
    assert_eq!(
        log,
        vec![
            (1, 0u64.to_le_bytes().to_vec()),
            (2, f(1.0)),
            (3, f(0x800000_i32.to_f32_lossy() / 167772.16)),
            (4, f(0x400000_i32.to_f32_lossy() / 16777215.0)),
            (1, 1u64.to_le_bytes().to_vec()),
            (2, f(0.0)),
            (1, 10u64.to_le_bytes().to_vec()),
            (2, f(1.0)),
            (3, f(100.0 / 167772.16)),
        ]
    );
    assert_eq!(fx_environment(99), 9);
    assert_eq!(fx_environment(121), 9);
    assert_eq!(fx_environment(u32::MAX), 9);
}

#[test]
fn caps_and_3dcreate_over_the_shim() {
    let mut s = offline();
    let out = s.alloc(8, "out");
    s.wi32(out + 4, 77);
    assert_eq!(snddx_caps(&mut s, out, out + 4), 0);
    assert_eq!(s.ri32(out), 2, "DSCAPS+0x2c of the shim");
    assert_eq!(s.ri32(out + 4), 0, "the shim has no IKsPropertySet: no EAX");
    assert_eq!(s.r8(SNDDS + sndds::CERTIFIED), ((3967u32.trunc::<u8>()) >> 5) & 1, "caps+4 is read as a byte");
    assert_eq!(s.r64(SNDDS), 0);
    assert_eq!((s.r64(SNDDS + sndds::KSPROP), s.r64(SNDDS + sndds::BUF3D)), (0, 0));
    // 3dcreate with a property set that supports EAX (a test double behind a shim buffer's
    // interface query is impossible; set the state 3dcreate would leave and release it).
    KS_QUERY_SUPPORT.register(KS_VT, ks_qs_fake);
    s.w8(SNDDS + sndds::EAX, 1);
    snddx_3drelease(&mut s);
    assert_eq!(s.r8(SNDDS + sndds::EAX), 0);
}

#[test]
fn start_serve_stop_session_interleaved() {
    let mut s = offline();
    gs(&mut s, 2, false, 4, 4);
    s.w8(SNDGS + sndgs::TIMERMS, 5);
    assert_eq!(sndplatform_init(&mut s), 0);
    assert_eq!(s.r16(SNDDRV + snddrv::RUNNING), 0x101, "the timer handshake bytes");
    assert_eq!(s.r8(SNDDRV + snddrv::ATEXIT), 1);
    assert_eq!(s.r32(SNDDS + sndds::BUFBYTES), ((22050 * 1200 / 500) & 0x7ffe0) * 2);
    assert_eq!(s.r32(SNDDS + sndds::BUFFRAMES), ((22050 * 1200 / 500) & 0x7ffe0) / 2);
    assert_eq!(s.r32(SNDDS + sndds::MAXLATENCY), (((22050 * 1200 / 500) & 0x7ffe0) * 4 / 10) & 0x3fff0);
    let b = s.r64(SNDDS + sndds::BUFFERS);
    assert!(b != 0 && s.r64(SNDDS + sndds::PRIMARY) != 0);
    // Keep the session away from SNDSYSI_100hzserver (S11's stub): a huge tick budget.
    s.wi32(SNDDS + sndds::TO100HZ, 0x7fff_ffff);
    let q = s.r64(b + 0x18);
    let mut pcm = vec![];
    for _ in 0..6 {
        snddrv_directserver(&mut s);
        audio_queue::pull(&mut s, q, &mut pcm);
    }
    assert!(s.r32(SNDDS + sndds::WRITTEN) > 0, "the mixer wrote frames");
    assert_eq!(s.ri32(SNDDS + sndds::WRITEPOS) & 15, 0);
    // A stalled cursor: after 101 serves without movement the buffer is restored.
    s.wi32(SERVE_TIMEOUT, 0x65);
    snddrv_directserver(&mut s);
    assert_eq!(s.ri32(SERVE_TIMEOUT), 0);
    // Stop: the timer must have ended (offline: the caller runs it with snddrv[1] cleared).
    let e = caught(|| sndplatform_restore(&mut s.clone())).expect("spins forever in the original");
    assert!(e.contains("never ended"), "{e}");
    s.w8(SNDDRV + snddrv::RUN, 0);
    snddrv_wintimer(&mut s, SNDDS + sndds::THREADID);
    assert_eq!(s.r8(SNDDRV + snddrv::RUNNING), 0);
    assert_eq!(sndplatform_restore(&mut s), 0);
    assert_eq!(s.r64(SNDDS), 0);
}

#[test]
fn start_per_speaker_buffers() {
    let mut s = offline();
    gs(&mut s, 2, true, 2, 2);
    assert_eq!(snddx_start(&mut s), 0);
    let (b0, b1) = (s.r64(SNDDS + sndds::BUFFERS), s.r64(SNDDS + sndds::BUFFERS + 8));
    assert!(b0 != 0 && b1 != 0 && b0 != b1);
    assert_eq!(s.r32(SNDDS + sndds::BUFBYTES), (22050 * 1200 / 500) & 0x7ffe0);
    assert_ne!(s.r64(b0 + 0xc0), 0, "each has its 3D buffer");
    s.wi32(SNDDS + sndds::TO100HZ, 0x7fff_ffff);
    snddrv_directserver(&mut s);
    snddrv_directserver(&mut s);
    snddx_stop(&mut s);
    assert_eq!(s.r64(SNDDS), 0);
}

#[test]
fn mixaudio_ticks_and_advances() {
    let mut s = offline();
    gs(&mut s, 2, false, 1, 1);
    let mp = s.alloc(16, "mixp");
    s.w32(mp, 22050);
    s.w8(mp + 4, 1);
    s.w8(mp + 5, 2);
    s.w8(mp + 6, 1);
    mix_create(&mut s, mp);
    let out = s.alloc(0x1_0000, "out");
    let ptrs = s.alloc(16, "ptrs");
    s.w64(ptrs, out);
    s.wi32(SNDDS + sndds::TO100HZ, 1000);
    snddrv_mixaudio(&mut s, ptrs, 300);
    assert_eq!(s.ri32(SNDDS + sndds::TO100HZ), 700);
    assert_eq!(s.r64(ptrs), out, "the caller's array is copied, not advanced");
    // Reaching the tick calls SNDSYSI_100hzserver (it advances the sndgs clock).
    let c = s.r32(SNDGS + sndgs::CLOCK);
    let mut s2 = s.clone();
    snddrv_mixaudio(&mut s2, ptrs, 701);
    assert!(s2.r32(SNDGS + sndgs::CLOCK) > c, "the 100 Hz server ran");
    // snddrv[5]: static serve after mixing.
    s.w8(SNDDRV + snddrv::STATIC, 1);
    snddrv_mixaudio(&mut s, ptrs, 10);
    assert_eq!(s.r32(STATICSERVE_SKIP), 1);
}

fn over_yes(s: &mut Snd, n: SndPtr) -> i32 {
    s.ri32(n + 8)
}
fn stop_count(s: &mut Snd, n: SndPtr) {
    let c = s.r32(n + 4);
    s.w32(n + 4, c + 1);
}

#[test]
fn staticserve_every_fourth_call() {
    let mut s = Snd::new();
    gs(&mut s, 2, false, 3, 1);
    let t = s.alloc(3 * dv::SIZE.wrap::<usize>(), "drv");
    s.w64(SNDDRV + snddrv::VOICES, t);
    DRV_OVER.register(0x7300_0601, over_yes);
    DRV_STOP.register(0x7300_0602, stop_count);
    let vt = s.r64(SNDGS + sndgs::VOICES);
    for v in 0..3u64 {
        let b = t + v * dv::SIZE;
        s.w64(b + dv::OVER, 0x7300_0601);
        s.w64(b + dv::STOP, 0x7300_0602);
        s.wi32(b + dv::NODE + 8, i32::from(v == 2));
        s.w16(vt + v * voice::SIZE + 0x20, 1);
    }
    for _ in 0..3 {
        snddrv_staticserve(&mut s);
    }
    assert_eq!(s.r32(t + 2 * dv::SIZE + dv::NODE + 4), 0, "skipped 3 times");
    snddrv_staticserve(&mut s);
    assert_eq!(s.r32(t + 2 * dv::SIZE + dv::NODE + 4), 1, "voice 2 is over: stopped");
    assert_eq!(s.r64(t + 2 * dv::SIZE + dv::OVER), 0);
    assert_eq!(s.r32(t + dv::SIZE + dv::NODE + 4), 0, "voice 1 is not over");
    assert_eq!(s.r32(t + dv::NODE + 4), 0, "voice 0 is a mixer voice");
}

fn avail(s: &mut Snd, p: SndPtr) -> i32 {
    s.ri32(p)
}
fn chain_run(s: &mut Snd, node: u64, n: u32, a: u64, _b: u64, _p: i32) -> u32 {
    assert_eq!(a, s.r64(SNDDRV + snddrv::SCRATCH));
    let k = s.r32(node + 0x40);
    s.w32(node + 0x40 + 4 + 4 * u64::from(k), n);
    s.w32(node + 0x40, k + 1);
    let left = s.ri32(node + 0x38) - n.cast_signed();
    s.wi32(node + 0x38, left);
    // the "available" query reads the same counter
    if s.ri32(node + 0x3c) != 0 { u32::MAX } else { n }
}

#[test]
fn dynamicserve_blocks_of_256_and_stop_on_error() {
    let mut s = Snd::new();
    gs(&mut s, 2, false, 2, 0);
    let t = s.alloc(2 * dv::SIZE.wrap::<usize>(), "drv");
    s.w64(SNDDRV + snddrv::VOICES, t);
    DRV_GETFRAME.register(0x7300_0701, avail);
    FILTER.register(0x7300_0702, chain_run);
    DRV_STOP.register(0x7300_0602, stop_count);
    let node = s.alloc(0x80, "chain");
    s.w64(node, 0x7300_0702);
    s.wi32(node + 0x38, 600);
    let b = t + dv::SIZE;
    s.w64(b + dv::CHAIN, node);
    s.w64(b + dv::DYNGETFRAME, 0x7300_0701);
    s.w64(b + dv::DYNGETFRAMEARG, node + 0x38);
    s.w64(b + dv::STOP, 0x7300_0602);
    snddrv_dynamicserve(&mut s);
    let runs: Vec<u32> = (0..u64::from(s.r32(node + 0x40))).map(|i| s.r32(node + 0x44 + 4 * i)).collect();
    assert_eq!(runs, vec![256, 256, 88], "600 available: 256, 344 -> 256, 88");
    s.wi32(node + 0x3c, 1);
    s.wi32(node + 0x38, 1000);
    snddrv_dynamicserve(&mut s);
    assert_eq!(s.r32(b + dv::NODE + 4), 1, "a negative result stops the voice");
    assert_eq!(s.r32(node + 0x40), 4, "and ends its loop");
}

fn hook_count(s: &mut Snd) {
    let c = s.r32(SNDGS + 0x2e8);
    s.w32(SNDGS + 0x2e8, c + 1);
}
fn hook_stop(s: &mut Snd) {
    hook_count(s);
    if s.r32(SNDGS + 0x2e8) >= 6 {
        s.w8(SNDDRV + snddrv::RUN, 0);
    }
}

#[test]
fn wintimer_offline_runs_until_cleared() {
    let mut s = Snd::new();
    s.drv_offline = true;
    TIMER_HOOK.register(0x7300_0801, hook_count);
    TIMER_HOOK.register(0x7300_0802, hook_stop);
    s.w64(SNDGS + sndgs::PREHOOK, 0x7300_0801);
    s.w64(SNDGS + sndgs::POSTHOOK, 0x7300_0802);
    snddrv_createwintimer(&mut s);
    assert_eq!((s.r8(SNDDRV), s.r8(SNDDRV + 1), s.r64(SNDDS + sndds::THREAD)), (1, 1, 0));
    let id = s.alloc(4, "id");
    s.wi32(id, 9);
    assert_eq!(snddrv_wintimer(&mut s, id), 0);
    assert_eq!(s.r32(SNDGS + 0x2e8), 6, "three passes, both hooks each");
    assert_eq!((s.r8(SNDDRV), s.ri32(id)), (0, 0));
    snddrv_destroywintimer(&mut s);
    assert_eq!(s.r8(SNDDRV + 1), 0);
}

#[test]
fn wintimer_thread_start_stop_handshake() {
    TIMER_HOOK.register(0x7300_0803, hook_count);
    crate::state::SND.with(|s| {
        s.w64(SNDGS + sndgs::PREHOOK, 0x7300_0803);
        s.w8(SNDGS + sndgs::TIMERMS, 1);
        snddrv_createwintimer(s);
        assert_eq!(s.r16(SNDDRV), 0x101);
        assert_ne!(s.r64(SNDDS + sndds::THREAD), 0);
    });
    let t0 = Instant::now();
    loop {
        let n = crate::state::SND.with(|s| s.r32(SNDGS + 0x2e8));
        if n >= 3 {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "the thread serves");
        std::thread::sleep(Duration::from_millis(2));
    }
    crate::state::SND.with(|s| {
        assert_ne!(s.ri32(SNDDS + sndds::THREADID), 0, "the thread stored its id");
        snddrv_destroywintimer(s);
        assert_eq!(s.r16(SNDDRV), 0, "both handshake bytes clear");
        let n = s.r32(SNDGS + 0x2e8);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(s.r32(SNDGS + 0x2e8), n, "no pass after destroy");
        s.w64(SNDGS + sndgs::PREHOOK, 0);
    });
}
