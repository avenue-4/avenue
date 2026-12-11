//! The `DirectSound` driver core. It runs over the `DirectSound` shim (`mac/`), called through the vtables ([`crate::mac::vcall`]): the device, the primary buffer, one interleaved secondary buffer (or one mono 3D buffer per speaker) that the mixer writes into ahead of the write cursor, the hardware sample slots, the 100 Hz clock, and the timer thread that serves them all.
//! Stack locals whose address the callees take (buffer descriptions, formats, the pointers `Lock` returns) are zeroed blocks in [`crate::Mem`] for the call ([`with_local_snd`]); uninitialized stack bytes are never read, except where noted.
//! Threads: the timer thread is a `std::thread` that sleeps until the same absolute deadline every sndgs interval shifted left by one (ms) and reaches the process-wide instance ([`crate::state::SND`]). The loop body and the `snddrv[0]/[1]` handshake are unchanged. With [`Snd::drv_offline`] set, no thread is started and the caller drives [`snddrv_directserver`] (test plumbing for comparison sessions and the S12 render,
//! not a gameplay path).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::Snd;
use crate::cmn::saetoxyz::isnd_aetoxyz;
use crate::cmn::sexithndl::sndreal_exithandler;
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free, virtual_alloc, virtual_free};
use crate::cmn::spktplay::sndpktplayi_flushcallbackdata;
use crate::cmn::sserver::{sndsys_entercritical, sndsys_leavecritical, sndsysi_100hzserver};
use crate::dispatch::{DRV_GETFRAME, DRV_OVER, FILTER, FILTER_RESTORE, TIMER_HOOK, UNPACK_INIT};
use crate::globals::{
    SERVE_TIMEOUT, SNDDRV, SNDDS, SNDGS, SNDMIX, STATICSERVE_SKIP, drvvoice as dv, dsslot, snddrv, sndds, sndgs,
};
use crate::mac::IID_IDIRECTSOUND3DBUFFER;
use crate::mac::dsound_mac::direct_sound_create;
use crate::mac::vcall;
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use crate::mix::smixer::{ADDR_SNDVOICEI_FREE, mix_audio, mix_create, mix_destroy};
use crate::mix::supf::sfilter_unpackfinit;
use crate::mix::supmutf::sfilter_unpackmtfinit;
use crate::mix::supxaf::sfilter_unpackxafinit;
use crate::mix::{uip, with_local_snd};
use crate::sse::cvttss2si;
use crate::win::sdriver::sndplatform_stop;
use crate::win::smutex::{sndi_mutexlock, sndi_mutexunlock};
use framework::cast::*;

/// EAX reverb property-set GUID (a 24-byte constant on this platform).
pub const DSPROPSETID_EAX_REVERBPROPERTIES: SndPtr = IMAGE_BASE + 0xa3_4cf0;
/// EAX buffer reverb property-set GUID.
pub const DSPROPSETID_EAXBUFFER_REVERBPROPERTIES: SndPtr = IMAGE_BASE + 0xa3_4d08;
/// `IKsPropertySet` interface ID.
pub const IID_IKSPROPERTYSET: SndPtr = IMAGE_BASE + 0xa3_4d48;

/// The bytes of the three GUIDs above as the binary has them (read from the image).
pub const GUID_BYTES: [(SndPtr, [u8; 24]); 3] = [
    (
        DSPROPSETID_EAX_REVERBPROPERTIES,
        [
            0xc1, 0x6f, 0x4e, 0x4a, 0, 0, 0, 0, 0x41, 0xc3, 0xd1, 0x11, 0xb7, 0x3a, 0x44, 0x45, 0x53, 0x54, 0, 0, 0, 0,
            0, 0,
        ],
    ),
    (
        DSPROPSETID_EAXBUFFER_REVERBPROPERTIES,
        [
            0xc0, 0x6f, 0x4e, 0x4a, 0, 0, 0, 0, 0x41, 0xc3, 0xd1, 0x11, 0xb7, 0x3a, 0x44, 0x45, 0x53, 0x54, 0, 0, 0, 0,
            0, 0,
        ],
    ),
    (
        IID_IKSPROPERTYSET,
        [
            0x30, 0xac, 0xef, 0x31, 0, 0, 0, 0, 0x5c, 0x51, 0xd0, 0x11, 0xa9, 0xaa, 0x00, 0xaa, 0x00, 0x61, 0xbe, 0x93,
            0, 0, 0, 0,
        ],
    ),
];

/// Maps the GUIDs the driver passes by address. Called by `globals::map_globals`.
pub fn map_guids(m: &mut Mem) {
    for (a, b) in GUID_BYTES {
        m.map_bytes(a, b.to_vec(), "__const:GUID");
    }
}

/// `DSERR_ALLOCATED` / `DSERR_NODRIVER` as `SNDDX_start` / `SNDDX_caps` test them.
const DSERR_ALLOCATED: i32 = 0x8878000a_u32.cast_signed();
const DSERR_NODRIVER: i32 = 0x88780078_u32.cast_signed();

fn ds() -> SndPtr {
    SNDDS
}
fn slot(k: i32) -> SndPtr {
    SNDDS + sndds::SLOTS + (i64::from(k).cast_unsigned()).wrapping_mul(sndds::SLOT_SIZE)
}
fn drv_voice(m: &Mem, v: i64) -> SndPtr {
    m.r64(SNDDRV + snddrv::VOICES).wrapping_add((v.cast_unsigned()).wrapping_mul(dv::SIZE))
}
fn nspk(m: &Mem) -> u32 {
    u32::from(m.r8(SNDGS + sndgs::NSPEAKERS))
}
fn perspeaker(m: &Mem) -> bool {
    m.r8(SNDGS + sndgs::PERSPEAKER) != 0
}

/// Decodes `frames` of sample `data` of type `ty` (4 MUT, 8 16-bit pcm, 9 8-bit pcm, 10 XA, 15 the slot-15 unpacker of the mixer in 1152-frame blocks) to floats in a virtual allocation block, then with `bits == 8` writes the frames (the loop `start..=end` when `end > 0`) to `dst` as clamped 16-bit samples.
/// Faults kept deliberately: on this platform the virtual allocator always returns 0 (see [`crate::cmn::smemman::virtual_alloc`]), so the unpacker writes through null and faults (here [`Mem`] panics on the access; `tests/driver_orig.rs` compares the fault address). An unknown type dereferences the null node. The slot-15 loop asks for `min(done, 1152)` frames (0 first). The block freed is the one moved by `start`. The init-parameter fields the unpacker leaves as stack garbage are 0 here.
#[allow(clippy::too_many_arguments)]
pub fn snddrv_convertsample(
    s: &mut Snd,
    sample_addr: SndPtr,
    ty: i32,
    start: i32,
    end: i32,
    frames: i32,
    dst: SndPtr,
    bits: i32,
) -> i32 {
    let mut out = virtual_alloc(s, 0, frames.wrapping_mul(4).wrapping_add(20000), 0x3000, 4);
    with_local_snd(s, uip::SIZE, |s, l| {
        s.w64(l + uip::DATA, sample_addr);
        s.wi32(l + uip::FRAMES, frames);
        let f = i32::from(s.r8(SNDGS + sndgs::F1B7));
        s.wi32(l + uip::SNDGS1B7, f);
        s.wi32(l + uip::ARG5, 1);
        let run = |s: &mut Snd, node: SndPtr, n: u32, o: SndPtr| {
            let f = s.r64(node);
            FILTER.get(f)(s, node, n, 0, o, 0);
        };
        let node = match ty {
            4 => {
                sndsys_entercritical(s);
                let n = sndmemi_allocz(s, 0xd90);
                s.w64(n + 8, 0);
                sfilter_unpackmtfinit(s, n, l);
                sndsys_leavecritical(s);
                run(s, n, frames.cast_unsigned(), out);
                n
            }
            8 | 9 => {
                sndsys_entercritical(s);
                let n = sndmemi_allocz(s, 0x50);
                s.wi32(l + uip::IS16, i32::from(ty == 8));
                s.w64(n + 8, 0);
                sfilter_unpackfinit(s, n, l);
                sndsys_leavecritical(s);
                run(s, n, frames.cast_unsigned(), out);
                n
            }
            10 => {
                sndsys_entercritical(s);
                let n = sndmemi_allocz(s, 0x50);
                out = out.wrapping_add(8);
                s.w64(n + 8, 0);
                sfilter_unpackxafinit(s, n, l);
                sndsys_leavecritical(s);
                run(s, n, frames.cast_unsigned(), out);
                n
            }
            15 => {
                sndsys_entercritical(s);
                let n = sndmemi_allocz(s, 0x50);
                s.w64(n + 8, 0);
                s.w8(n + 0x32, 0);
                let init = s.r64(SNDMIX + 0xa0);
                UNPACK_INIT.get(init)(s, n, l);
                sndsys_leavecritical(s);
                let mut done: i64 = 0;
                let mut o = out;
                while done < i64::from(frames) {
                    // `cmpq $0x480; cmovb`: the frames done so far, capped at 1152 (bug kept).
                    let k = if (done.cast_unsigned()) < 0x480 { done.trunc::<u32>() } else { 0x480 };
                    run(s, n, k, o);
                    done += 0x480;
                    o = o.wrapping_add(0x1200);
                }
                n
            }
            _ => 0,
        };
        sndsys_entercritical(s);
        let f = s.r64(node.wrapping_add(8));
        if f != 0 {
            FILTER_RESTORE.get(f)(s, node);
        }
        if node != 0 {
            sndmemi_free(s, node);
        }
        sndsys_leavecritical(s);
    });
    let mut n = frames;
    if end > 0 {
        out = out.wrapping_add(i64::from(start.wrapping_mul(4)).cast_unsigned());
        n = 1i32.wrapping_sub(start).wrapping_add(end);
    }
    if bits == 8 {
        for i in 0..n.max(0).wrap::<u64>() {
            let v = s.rf32(out + 4 * i);
            let w = if v > 32767.0 {
                0x7fff
            } else if -32768.0 > v {
                0x8000
            } else {
                cvttss2si(v).trunc::<u16>()
            };
            s.w16(dst + 2 * i, w);
        }
    }
    virtual_free(s, if ty == 10 { out.wrapping_sub(8) } else { out }, 0, 0x8000);
    0
}

// ---- the timer thread ----

/// The port's stand-in of `pthread_self()` for [`snddrv_wintimer`]: a number per thread.
static NEXT_TID: AtomicU64 = AtomicU64::new(1);
/// Set while a real timer thread runs (the atomic mirror of `snddrv[0]`).
static THREAD_ALIVE: AtomicBool = AtomicBool::new(false);
/// The thread's handle (kept as a plain number).
static THREAD: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

/// Sets `snddrv[0]` and `snddrv[1]` to 1 and starts the timer thread, storing its handle in the instance. Offline, no thread is started and the handle stays 0.
pub fn snddrv_createwintimer(s: &mut Snd) {
    s.w16(SNDDRV + snddrv::RUNNING, 0x101);
    if s.drv_offline {
        s.w64(SNDDS + sndds::THREAD, 0);
        return;
    }
    let tid = NEXT_TID.fetch_add(1, Ordering::Relaxed);
    s.w64(SNDDS + sndds::THREAD, tid);
    THREAD_ALIVE.store(true, Ordering::SeqCst);
    let h = std::thread::Builder::new()
        .name("SNDDRV_wintimer".into())
        .spawn(move || wintimer_thread(tid, SNDDS + sndds::THREADID))
        .expect("SNDDRV_createwintimer: thread");
    *THREAD.lock().unwrap() = Some(h);
}

/// One pass of the timer loop: the pre hook, the driver server pass, the post hook;
/// returns the wait (the sndgs interval shifted left by one, in ms).
fn wintimer_pass(s: &mut Snd) -> u32 {
    let h = s.r64(SNDGS + sndgs::PREHOOK);
    if h != 0 {
        TIMER_HOOK.get(h)(s);
    }
    snddrv_directserver(s);
    let h = s.r64(SNDGS + sndgs::POSTHOOK);
    if h != 0 {
        TIMER_HOOK.get(h)(s);
    }
    u32::from(s.r8(SNDGS + sndgs::TIMERMS)) << 1
}

/// Timer thread body, run on the caller's instance in offline mode: stores the thread id in `*a1`, loops while `snddrv[1]` is set (no waiting, since offline time belongs to the caller), then clears `snddrv[0]`.
pub fn snddrv_wintimer(s: &mut Snd, out_thread: SndPtr) -> i32 {
    if out_thread != 0 {
        s.wi32(out_thread, 0);
    }
    while s.r8(SNDDRV + snddrv::RUN) != 0 {
        wintimer_pass(s);
    }
    s.w8(SNDDRV + snddrv::RUNNING, 0);
    0
}

/// The thread form of [`snddrv_wintimer`] over the process-wide instance. Unlike the original game,
/// which reads `snddrv[1]` and calls the hooks without the mutex, here each pass takes the mutex,
/// and only with a try (a thread blocked on the lock while the game thread waits in
/// [`snddrv_destroywintimer`] holding it would deadlock); the absolute deadline is computed from
/// the uptime plus the duration.
fn wintimer_thread(tid: u64, out_thread: SndPtr) {
    let mut first = true;
    loop {
        let r = crate::state::SND.try_with(|s| {
            if first && out_thread != 0 {
                s.wi32(out_thread, tid.trunc::<i32>());
            }
            if s.r8(SNDDRV + snddrv::RUN) == 0 {
                s.w8(SNDDRV + snddrv::RUNNING, 0);
                return None;
            }
            Some(wintimer_pass(s))
        });
        match r {
            None => {
                // The lock is busy: is the owner waiting for us to end?
                if !THREAD_ALIVE.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::yield_now();
            }
            Some(None) => break,
            Some(Some(ms)) => {
                first = false;
                let deadline = Instant::now() + Duration::from_millis(u64::from(ms));
                while THREAD_ALIVE.load(Ordering::SeqCst) {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    std::thread::sleep((deadline - now).min(Duration::from_millis(5)));
                }
            }
        }
    }
    THREAD_ALIVE.store(false, Ordering::SeqCst);
}

/// Stops the timer: clears `snddrv[1]`, then yields (`Sleep(0)`) until the thread clears `snddrv[0]`. The caller holds the library lock, so the thread cannot reach memory. It is told through the atomic mirror, and its `snddrv[0] = 0` is written here once it has ended (same final state). Offline, the caller already ran [`snddrv_wintimer`]. If `snddrv[0]` is still set, this would spin forever, so it panics instead.
pub fn snddrv_destroywintimer(s: &mut Snd) {
    s.w8(SNDDRV + snddrv::RUN, 0);
    if s.drv_offline || s.r64(SNDDS + sndds::THREAD) == 0 {
        assert!(
            s.r8(SNDDRV + snddrv::RUNNING) == 0,
            "SNDDRV_destroywintimer: the timer never ended (the original spins forever)"
        );
        return;
    }
    THREAD_ALIVE.store(false, Ordering::SeqCst);
    if let Some(h) = THREAD.lock().unwrap().take() {
        let _ = h.join();
    }
    s.w8(SNDDRV + snddrv::RUNNING, 0);
}

// ---- hardware sample slots ----

/// Creates a mono 16-bit secondary buffer for slot `k`'s sample (0-bit when the sample's bits byte is not 8), with its loop `start..=end` when `end > 0`, filled by [`snddrv_convertsample`]. Returns `k`, or 0 when the slot is empty or the buffer cannot be created or unlocked (a failed Lock returns `k`).
pub fn snddx_createslot(s: &mut Snd, k: i32) -> i32 {
    let sl = slot(k);
    let data = s.r64(sl + dsslot::DATA);
    if data == 0 {
        return 0;
    }
    let frames = s.ri32(sl + dsslot::FRAMES);
    let bits = if s.ri8(sl + dsslot::BITS) == 8 { 16u32 } else { 0 };
    let end = s.ri32(sl + dsslot::END);
    let n = if end > 0 { end.wrapping_add(1).wrapping_sub(s.ri32(sl + dsslot::START)) } else { frames };
    let bpf = bits >> 3;
    let bytes = (n.cast_unsigned()).wrapping_mul(bpf);
    with_local_snd(s, 0x90, |s, l| {
        let (desc, wfx, p, cnt) = (l + 0x30, l, l + 0x20, l + 0x14);
        s.w64(desc, 0x480b000000030);
        s.w32(desc + 8, bytes);
        s.w64(desc + 0x10, wfx);
        s.w32(wfx, 0x1_0001);
        let rate = u32::from(s.r16(sl + dsslot::RATE));
        s.w32(wfx + 4, rate);
        s.w32(wfx + 8, rate.wrapping_mul(bpf));
        s.w16(wfx + 0xc, bpf.trunc::<u16>());
        s.w16(wfx + 0xe, bits.trunc::<u16>());
        s.w16(wfx + 0x10, 0);
        let d = s.r64(ds());
        if vcall::create_sound_buffer(s, d, desc, sl + dsslot::BUF, 0) != 0 {
            return 0;
        }
        let b = s.r64(sl + dsslot::BUF);
        if vcall::lock(s, b, 0, bytes, p, cnt, 0, 0, 0) != 0 {
            return k;
        }
        let ty = i32::from(s.ri8(sl + dsslot::TYPE));
        let (st, en, bt) = (s.ri32(sl + dsslot::START), end, i32::from(s.ri8(sl + dsslot::BITS)));
        let dst = s.r64(p);
        snddrv_convertsample(s, data, ty, st, en, frames, dst, bt);
        let b = s.r64(sl + dsslot::BUF);
        if vcall::unlock(s, b, dst, bytes, 0, 0) != 0 { 0 } else { k }
    })
}

/// Opens the device to read its capabilities: `*a1` receives the caps field at offset 0x2c, the device's flag word bit 5 is stored, and `*a2` receives the 3D buffer's EAX support (checked via [`snddrv_3dcreate`] with query on a primary buffer). Returns 0, -10 (no driver), -18 (allocated) or -1. The device is released and its handle cleared.
pub fn snddx_caps(s: &mut Snd, out_caps_value: SndPtr, out_eax: SndPtr) -> i32 {
    s.wi32(out_eax, 0);
    let r = direct_sound_create(s, 0, ds(), 0);
    let ret = match r {
        DSERR_ALLOCATED => {
            s.w64(ds(), 0);
            -18
        }
        0 => with_local_snd(s, 0x98, |s, l| {
            let caps = l;
            s.w32(caps, 0x60);
            let d = s.r64(ds());
            let mut ret = -1;
            if vcall::get_caps(s, d, caps) == 0 {
                let c = s.ri32(caps + 0x2c);
                s.wi32(out_caps_value, c);
                let f = (s.r8(caps + 4) >> 5) & 1;
                s.w8(SNDDS + sndds::CERTIFIED, f);
                ret = 0;
                let desc = l + 0x60;
                s.w64(desc, 0x1100000030);
                let d = s.r64(ds());
                if vcall::create_sound_buffer(s, d, desc, SNDDS + sndds::PRIMARY, 0) == 0 {
                    snddrv_3dcreate(s, 1);
                    let e = i32::from(s.ri8(SNDDS + sndds::EAX));
                    s.wi32(out_eax, e);
                    snddx_3drelease(s);
                    let p = s.r64(SNDDS + sndds::PRIMARY);
                    vcall::release(s, p);
                }
            }
            let d = s.r64(ds());
            if d != 0 {
                vcall::release(s, d);
            }
            ret
        }),
        DSERR_NODRIVER => {
            s.w64(ds(), 0);
            -10
        }
        _ => {
            s.w64(ds(), 0);
            -1
        }
    };
    s.w64(ds(), 0);
    ret
}

/// Creates a small 3D buffer (11025 Hz mono 16-bit, 128 bytes, flags 0x8014) and its `IKsPropertySet`. With `query`, EAX is supported when `QuerySupport(EAX reverb, 0)` has both bits. Without an `IKsPropertySet` (always the case on this platform's shim), the buffer is released.
pub fn snddrv_3dcreate(s: &mut Snd, query: i32) {
    snddx_3drelease(s);
    with_local_snd(s, 0x58, |s, l| {
        let (wfx, desc, sup) = (l, l + 0x18, l + 0x14);
        s.w64(wfx, 0x2b1100010001);
        s.w64(wfx + 8, 0x10_0002_0000_5622);
        s.w16(wfx + 0x10, 0);
        s.w64(desc, 0x801400000030);
        s.w32(desc + 8, 0x80);
        s.w64(desc + 0x10, wfx);
        let d = s.r64(ds());
        if vcall::create_sound_buffer(s, d, desc, SNDDS + sndds::BUF3D, 0) != 0 {
            return;
        }
        let b = s.r64(SNDDS + sndds::BUF3D);
        if vcall::query_interface(s, b, IID_IKSPROPERTYSET, SNDDS + sndds::KSPROP) != 0 {
            let b = s.r64(SNDDS + sndds::BUF3D);
            vcall::release(s, b);
            s.w64(SNDDS + sndds::BUF3D, 0);
            return;
        }
        if query != 0 {
            let ks = s.r64(SNDDS + sndds::KSPROP);
            if vcall::ks_query_support(s, ks, DSPROPSETID_EAX_REVERBPROPERTIES, 0, sup) == 0 && s.r32(sup) & 3 == 3 {
                s.w8(SNDDS + sndds::EAX, 1);
                return;
            }
        }
        if s.r8(SNDDS + sndds::EAX) != 0 {
            return;
        }
        snddx_3drelease(s);
    });
}

/// Releases the `IKsPropertySet` and the 3D buffer, and turns EAX off.
pub fn snddx_3drelease(s: &mut Snd) {
    for off in [sndds::KSPROP, sndds::BUF3D] {
        let p = s.r64(SNDDS + off);
        if p != 0 {
            vcall::release(s, p);
            s.w64(SNDDS + off, 0);
        }
    }
    s.w8(SNDDS + sndds::EAX, 0);
}

/// The EAX reverb environment for preset `a1` in [`snddx_fxinit`]'s switch; 9 for any preset without one.
pub fn fx_environment(preset_id: u32) -> u64 {
    match preset_id {
        0..=2 => 1,
        70 => 24,
        76 => 25,
        3 => 11,
        5 => 4,
        10 => 2,
        13 => 19,
        15 => 15,
        17 => 17,
        20 => 16,
        23 => 20,
        25 => 12,
        27 => 14,
        30 => 0,
        32 => 5,
        33 => 3,
        34 => 18,
        35 => 21,
        36 => 8,
        37 => 13,
        38 => 6,
        40 => 7,
        50 => 9,
        55 => 10,
        60 => 22,
        73 => 23,
        x if x.wrapping_sub(100) <= 20 => 10,
        _ => 9,
    }
}

/// Remembers the arguments. When EAX is available, sets the 3D buffer's reverb properties: 1 the environment (u64, 8 bytes) of preset `a1`; 2 the volume (1.0, or 0 for presets 0 and 1, which also skip 3 and 4); 3 `a2 / 167772.16` (decay, when `a2 != -1`); 4 `a3 / 16777215` (damping, when `a3 != -1`). Returns 0, or -1 without EAX or when a Set fails.
pub fn snddx_fxinit(s: &mut Snd, fx_type: u32, decay_raw: u32, damping_raw: i32) -> i32 {
    s.w32(SNDDS + sndds::FXTYPE, fx_type);
    s.w32(SNDDS + sndds::FXA, decay_raw);
    s.wi32(SNDDS + sndds::FXB, damping_raw);
    if s.r8(SNDDS + sndds::EAX) == 0 {
        return -1;
    }
    let (mut decay_raw, mut damping_raw) = (decay_raw, damping_raw);
    let mut vol = 0x3f80_0000u32;
    if fx_type <= 1 {
        vol = 0;
        decay_raw = 0xffff_ffff;
        damping_raw = -1;
    }
    let env = fx_environment(fx_type);
    with_local_snd(s, 0x20, |s, l| {
        let (l40, l44, l48, l52) = (l + 0x10, l + 0xc, l + 8, l + 4);
        s.w64(l40, env);
        s.w32(l44, vol);
        let g = DSPROPSETID_EAX_REVERBPROPERTIES;
        let ks = s.r64(SNDDS + sndds::KSPROP);
        if vcall::ks_set(s, ks, g, 1, 0, 0, l40, 8) != 0 {
            return -1;
        }
        let ks = s.r64(SNDDS + sndds::KSPROP);
        if vcall::ks_set(s, ks, g, 2, 0, 0, l44, 4) != 0 {
            return -1;
        }
        if decay_raw != 0xffff_ffff {
            // `cvtsi2ss %rax` of the zero-extended u32, then `divss`.
            let v = u64::from(decay_raw).cast_signed().to_f32_lossy() / f32::from_bits(0x4823d70a);
            s.wf32(l52, v);
            let ks = s.r64(SNDDS + sndds::KSPROP);
            if vcall::ks_set(s, ks, g, 3, 0, 0, l52, 4) != 0 {
                return -1;
            }
        }
        if damping_raw != -1 {
            let v = damping_raw.to_f32_lossy() / f32::from_bits(0x4b7fffff);
            s.wf32(l48, v);
            let ks = s.r64(SNDDS + sndds::KSPROP);
            if vcall::ks_set(s, ks, g, 4, 0, 0, l48, 4) != 0 {
                return -1;
            }
        }
        0
    })
}

/// Starts output. Creates the mixer (the sample rate from sndgs, the voice count from sndgs, the speakers, planar layout when per-speaker and more than one), resets the bookkeeping, and opens the device and its primary buffer (16-bit stereo at the rate). Opens the EAX 3D buffer when `snddrv[3]`. Then creates the output: one interleaved buffer of `rate * 1200 / 500 & 0x7ffe0` frames, or (when the per-speaker flag in sndgs is set) one mono 3D buffer per speaker placed at the speaker's azimuth. Buffers are
/// cleared and started playing in a loop.
/// When a per-speaker buffer cannot be made, it falls back to the interleaved layout (the per-speaker flag cleared, the speaker count set to 2, at most 2 speakers) and starts over. Returns 0, or the error (-10, -18, -1) after [`snddx_stop`].
pub fn snddx_start(s: &mut Snd) -> i32 {
    with_local_snd(s, 0xc0, |s, l| {
        // The frame: rbp-0xc0 .. rbp; `at(o)` is rbp-o.
        let at = |o: u64| l + 0xc0 - o;
        let (mixp, b3, ks, vec, eaxv, lockp, lockn, wfx, desc) =
            (at(0xa8), at(0xb8), at(0xb0), at(0x90), at(0x94), at(0x80), at(0x98), at(0x78), at(0x60));
        let mut al = !perspeaker(s);
        let mut cl = nspk(s).trunc::<u8>();
        loop {
            // Clears the mixer block.
            s.memset(mixp, 0, 16);
            let nv = s.r8(SNDGS + sndgs::NMIXVOICES);
            s.w8(mixp + 4, nv);
            s.w8(mixp + 5, cl);
            let rate = u32::from(s.r16(SNDGS + sndgs::RATE));
            s.w32(mixp, rate);
            s.w64(mixp + 8, ADDR_SNDVOICEI_FREE);
            s.w8(mixp + 6, u8::from((cl > 1) & al));
            mix_create(s, mixp);
            s.w32(SNDDS + sndds::F50, 0);
            s.w32(SNDDS + sndds::WRITTEN, 0);
            s.w32(SNDDS + sndds::NGOOD, 0);
            s.w64(SNDDS + sndds::WRITEPOS, 0);
            s.w64(SNDDS + sndds::CURSOR, 0);
            let rate = u32::from(s.r16(SNDGS + sndgs::RATE));
            s.w32(SNDDS + sndds::PLAYED, ((rate >> 1).wrapping_mul(0x147b) >> 17) & 0x7f0);
            let r = direct_sound_create(s, 0, ds(), 0);
            if r != 0 {
                let e = match r {
                    DSERR_NODRIVER => -10,
                    DSERR_ALLOCATED => -18,
                    _ => -1,
                };
                s.w64(ds(), 0);
                snddx_stop(s);
                return e;
            }
            // Clears the primary buffer description.
            s.memset(desc, 0, 0x30);
            s.w32(desc, 0x30);
            let f = s.r8(SNDGS + sndgs::PERSPEAKER) | s.r8(SNDDRV + snddrv::HW3D);
            s.w32(desc + 4, if f == 0 { 1 } else { 0x11 });
            let d = s.r64(ds());
            if vcall::create_sound_buffer(s, d, desc, SNDDS + sndds::PRIMARY, 0) != 0 {
                snddx_stop(s);
                return -1;
            }
            s.memset(wfx, 0, 0x14);
            s.w32(wfx, 0x20001);
            let rate = u32::from(s.r16(SNDGS + sndgs::RATE));
            s.w32(wfx + 4, rate);
            s.w32(wfx + 8, rate << 2);
            s.w32(wfx + 0xc, 0x10_0004);
            s.w16(wfx + 0x10, 0);
            let p = s.r64(SNDDS + sndds::PRIMARY);
            vcall::set_format(s, p, wfx);
            if s.r8(SNDDRV + snddrv::HW3D) != 0 {
                let a = i32::from(s.r8(SNDGS + sndgs::F3E));
                snddrv_3dcreate(s, a);
                let (t, a, b) = (s.r32(SNDDS + sndds::FXTYPE), s.r32(SNDDS + sndds::FXA), s.ri32(SNDDS + sndds::FXB));
                snddx_fxinit(s, t, a, b);
            }
            // Clears the output buffer description(s).
            s.memset(desc + 8, 0, 0x28);
            s.w64(desc, 0x1800000000030);
            let rate = u32::from(s.r16(SNDGS + sndgs::RATE));
            let frames = (rate.wrapping_mul(1200) / 500) & 0x7ffe0;
            s.w32(SNDDS + sndds::BUFBYTES, frames);
            let bufs = frames >> 1;
            s.w32(SNDDS + sndds::BUFFRAMES, bufs);
            let per = s.r8(SNDGS + sndgs::PERSPEAKER) != 0;
            let (bytes, align) = if per {
                s.w32(desc + 4, 0x18014);
                s.w16(wfx + 2, 1);
                s.w32(wfx + 8, rate.wrapping_mul(2));
                (frames, 2u16)
            } else {
                let n = nspk(s);
                let b = frames.wrapping_mul(n);
                s.w32(SNDDS + sndds::BUFBYTES, b);
                s.w16(wfx + 2, n.trunc::<u16>());
                s.w32(wfx + 8, rate.wrapping_mul(n).wrapping_mul(2));
                (b, (n.trunc::<u16>()).wrapping_mul(2))
            };
            let maxlat = (frames.wrapping_mul(4) / 10) & 0x3fff0;
            s.w16(wfx + 0xc, align);
            s.w32(SNDDS + sndds::MAXLATENCY, maxlat);
            s.w32(SNDDS + sndds::MINMARGIN, bufs);
            s.w32(SNDDS + sndds::TICKFRAMES, 0);
            s.w64(SNDDS + sndds::TO100HZ, 0);
            s.w32(desc + 8, bytes);
            s.w64(desc + 0x10, wfx);
            s.w16(wfx, 1);
            s.w32(wfx + 4, rate);
            s.w32(wfx + 0xe, 0x10);
            if !per {
                let d = s.r64(ds());
                if vcall::create_sound_buffer(s, d, desc, SNDDS + sndds::BUFFERS, 0) != 0 {
                    snddx_stop(s);
                    return -1;
                }
                let b = s.r64(SNDDS + sndds::BUFFERS);
                let n = s.r32(SNDDS + sndds::BUFBYTES);
                if vcall::lock(s, b, 0, n, lockp, lockn, 0, 0, 0) == 0 {
                    let p = s.r64(lockp);
                    let n = i64::from(s.ri32(SNDDS + sndds::BUFBYTES)).wrap::<usize>();
                    s.memset(p, 0, n);
                    let b = s.r64(SNDDS + sndds::BUFFERS);
                    let n = s.r32(SNDDS + sndds::BUFBYTES);
                    vcall::unlock(s, b, p, n, 0, 0);
                }
                let b = s.r64(SNDDS + sndds::BUFFERS);
                if vcall::play(s, b, 0, 0, 1) != 0 {
                    snddx_stop(s);
                    return -1;
                }
                return 0;
            }
            if nspk(s) == 0 {
                return 0;
            }
            let mut k = 0u64;
            let mut retry = false;
            while k < u64::from(nspk(s)) {
                let bk = SNDDS + sndds::BUFFERS + 8 * k;
                let d = s.r64(ds());
                if vcall::create_sound_buffer(s, d, desc, bk, 0) != 0 {
                    // Falls back to one interleaved buffer.
                    snddx_stop(s);
                    s.w8(SNDGS + sndgs::PERSPEAKER, 0);
                    s.w8(SNDGS + sndgs::F05, 2);
                    cl = s.r8(SNDGS + sndgs::NSPEAKERS);
                    al = true;
                    if cl >= 3 {
                        s.w8(SNDGS + sndgs::NSPEAKERS, 2);
                        cl = 2;
                    }
                    retry = true;
                    break;
                }
                let b = s.r64(bk);
                if vcall::query_interface(s, b, IID_IDIRECTSOUND3DBUFFER, b3) != 0 {
                    snddx_stop(s);
                    return -1;
                }
                let n = u64::from(nspk(s));
                let az = i32::from(s.r16(SNDGS + n * 8 + sndgs::SPKPOS3D + 2 * k));
                isnd_aetoxyz(s, az, 0, vec);
                let sc = f32::from_bits(0x37800000); // 1.5258789e-5 = 1/65536
                let x = s.rf32(vec) * sc;
                s.wf32(vec, x);
                let y = s.rf32(vec + 4) * sc;
                s.wf32(vec + 4, y);
                let z = s.rf32(vec + 8) * sc;
                s.wf32(vec + 8, z);
                let p3 = s.r64(b3);
                // `xorps %xmm1`: the y passed is 0, not the scaled y.
                if vcall::set_position_3d(s, p3, x, 0.0, z, 0) != 0 {
                    snddx_stop(s);
                    return -1;
                }
                if s.r8(SNDDS + sndds::EAX) != 0 {
                    let b = s.r64(bk);
                    let kp = if vcall::query_interface(s, b, IID_IKSPROPERTYSET, ks) == 0 {
                        s.r64(ks)
                    } else {
                        s.w64(ks, 0);
                        0
                    };
                    s.w32(eaxv, 0);
                    // A failed interface query leaves a null object: the call faults, as the original.
                    vcall::ks_set(s, kp, DSPROPSETID_EAXBUFFER_REVERBPROPERTIES, 1, 0, 0, eaxv, 4);
                }
                k += 1;
            }
            if retry {
                continue;
            }
            let n = u64::from(nspk(s));
            if n == 0 {
                return 0;
            }
            for k in 0..u64::from(nspk(s)) {
                let b = s.r64(SNDDS + sndds::BUFFERS + 8 * k);
                let nb = s.r32(SNDDS + sndds::BUFBYTES);
                if vcall::lock(s, b, 0, nb, lockp, lockn, 0, 0, 0) == 0 {
                    let p = s.r64(lockp);
                    let nb = i64::from(s.ri32(SNDDS + sndds::BUFBYTES)).wrap::<usize>();
                    s.memset(p, 0, nb);
                    let b = s.r64(SNDDS + sndds::BUFFERS + 8 * k);
                    let nb = s.r32(SNDDS + sndds::BUFBYTES);
                    vcall::unlock(s, b, p, nb, 0, 0);
                }
            }
            if nspk(s) == 0 {
                return 0;
            }
            for k in 0..u64::from(nspk(s)) {
                let b = s.r64(SNDDS + sndds::BUFFERS + 8 * k);
                if vcall::play(s, b, 0, 0, 1) != 0 {
                    snddx_stop(s);
                    return -1;
                }
            }
            for k in 0..u64::from(nspk(s)) {
                let b = s.r64(SNDDS + sndds::BUFFERS + 8 * k);
                vcall::set_current_position(s, b, 0);
            }
            return 0;
        }
    })
}

/// Stops the 3D buffer, clears the device, and tears down the mixer. Returns 0.
pub fn snddx_stop(s: &mut Snd) -> i32 {
    snddx_3drelease(s);
    let d = s.r64(ds());
    if d != 0 {
        vcall::release(s, d);
        s.w64(ds(), 0);
    }
    mix_destroy(s);
    0
}

/// Finds a free hardware slot for the sample (type, rate, frames, loop start/end, data) and creates its buffer. Returns the slot, or 0 (the slot is released again when its buffer fails).
pub fn snddx_create3dbuf(
    s: &mut Snd,
    ty: i32,
    rate: i32,
    frames: i32,
    start: i32,
    end: i32,
    sample_addr: SndPtr,
) -> i32 {
    if s.r64(ds()) == 0 {
        return 0;
    }
    let k = snddrv_allochardwareslot(s);
    if k <= 0 {
        return 0;
    }
    let sl = slot(k);
    s.w8(sl + dsslot::TYPE, ty.trunc::<u8>());
    s.w8(sl + dsslot::BITS, 8);
    s.w16(sl + dsslot::RATE, rate.trunc::<u16>());
    s.wi32(sl + dsslot::FRAMES, frames);
    s.wi32(sl + dsslot::START, start);
    s.wi32(sl + dsslot::END, end);
    s.w64(sl + dsslot::DATA, sample_addr);
    let r = snddx_createslot(s, k);
    if r > 0 {
        return r;
    }
    s.w64(sl + dsslot::DATA, 0);
    r
}

/// Returns the first slot in 1..=255 whose data is null, or 0.
pub fn snddrv_allochardwareslot(m: &Mem) -> i32 {
    (0..255u64).find(|&i| m.r64(SNDDS + 0x90 + 0x20 * i) == 0).map_or(0, |i| i.trunc::<i32>() + 1)
}

/// Releases the slot's buffer (when the device is open) and frees the slot. Returns 0.
pub fn snddx_removebuf(s: &mut Snd, k: i32) -> i32 {
    let sl = slot(k);
    if s.r64(ds()) != 0 {
        let b = s.r64(sl + dsslot::BUF);
        vcall::release(s, b);
    }
    s.w64(sl + dsslot::DATA, 0);
    0
}

// ---- create / destroy ----

unsafe extern "C" {
    fn atexit(f: extern "C" fn()) -> i32;
}

extern "C" fn exit_hook() {
    crate::state::SND.with(sndreal_exithandler);
}

/// Registers the library's exit handler with atexit once, starts `DirectSound` and, when that worked, the timer. Offline, the atexit registration is only recorded in the flag: a test process must not run the library's exit handler on the global instance.
pub fn snddrv_directcreate(s: &mut Snd) -> i32 {
    if s.r8(SNDDRV + snddrv::ATEXIT) == 0 {
        if !s.drv_offline {
            // SAFETY: registering a plain extern "C" fn with the C runtime.
            unsafe { atexit(exit_hook) };
        }
        s.w8(SNDDRV + snddrv::ATEXIT, 1);
    }
    let r = snddx_start(s);
    if r < 0 {
        return r;
    }
    snddrv_createwintimer(s);
    r
}

/// Tears down the timer, then `DirectSound`.
pub fn snddrv_directdestroy(s: &mut Snd) -> i32 {
    snddrv_destroywintimer(s);
    snddx_stop(s);
    0
}

// ---- serving ----

/// Every 4th call, stops each `DirectSound` voice (counted from the voice count) whose over query answers non-zero.
pub fn snddrv_staticserve(s: &mut Snd) {
    let k = s.r32(STATICSERVE_SKIP).wrapping_add(1);
    s.w32(STATICSERVE_SKIP, k);
    if k & 3 != 0 {
        return;
    }
    let mut v = i64::from(s.r8(SNDGS + sndgs::NMIXVOICES));
    while v < i64::from(s.ri16(SNDGS + sndgs::NVOICES)) {
        let b = drv_voice(s, v);
        let f = s.r64(b + dv::OVER);
        if f != 0 && DRV_OVER.get(f)(s, b + dv::NODE) != 0 {
            sndplatform_stop(s, v.trunc::<i32>());
        }
        v += 1;
    }
}

/// Renders, for each `DirectSound` voice that has a chain, blocks of at most 256 frames of what the voice's available query says is available, into the two scratch blocks. A negative result stops the voice.
pub fn snddrv_dynamicserve(s: &mut Snd) {
    let mut v = i64::from(s.r8(SNDGS + sndgs::NMIXVOICES));
    while v < i64::from(s.ri16(SNDGS + sndgs::NVOICES)) {
        let b = drv_voice(s, v);
        if s.r64(b + dv::CHAIN) != 0 {
            loop {
                let g = s.r64(b + dv::DYNGETFRAME);
                let arg = s.r64(b + dv::DYNGETFRAMEARG);
                let n = DRV_GETFRAME.get(g)(s, arg);
                let head = s.r64(b + dv::CHAIN);
                let (a, c) = (s.r64(SNDDRV + snddrv::SCRATCH), s.r64(SNDDRV + snddrv::SCRATCH + 8));
                let f = s.r64(head);
                let r = FILTER.get(f)(s, head, if n < 0x101 { n.cast_unsigned() } else { 0x100 }, a, c, 0);
                if (r.cast_signed()) < 0 {
                    sndplatform_stop(s, v.trunc::<i32>());
                    break;
                }
                sndpktplayi_flushcallbackdata(s);
                if n <= 0x100 {
                    break;
                }
            }
        }
        v += 1;
    }
}

/// Puts `key` in the first free entry of the timbre table and returns it, or 0 when the table is full. Kept as-is: a null table with non-zero capacity is dereferenced.
pub fn snddrv_addtimbre(m: &mut Mem, key: u64) -> SndPtr {
    let n = u64::from(m.r16(SNDDRV + snddrv::NTIMBRES));
    if n == 0 {
        return 0;
    }
    let t = m.r64(SNDDRV + snddrv::TIMBRES);
    for i in 0..n {
        let e = t.wrapping_add(16 * i);
        if m.r64(e) == 0 {
            m.w64(e, key);
            return e;
        }
    }
    0
}

/// Clears the first entry holding `key`.
pub fn snddrv_removetimbre(m: &mut Mem, key: u64) {
    let n = u64::from(m.r16(SNDDRV + snddrv::NTIMBRES));
    if n == 0 {
        return;
    }
    let t = m.r64(SNDDRV + snddrv::TIMBRES);
    for i in 0..n {
        let e = t.wrapping_add(16 * i);
        if m.r64(e) == key {
            m.w64(e, 0);
            return;
        }
    }
}

/// Returns the entry holding `key`, or 0 (also when there is no table).
pub fn snddrv_lookuptimbre(m: &Mem, key: u64) -> SndPtr {
    let t = m.r64(SNDDRV + snddrv::TIMBRES);
    if t == 0 {
        return 0;
    }
    let n = u64::from(m.r16(SNDDRV + snddrv::NTIMBRES));
    (0..n).map(|i| t + 16 * i).find(|&e| m.r64(e) == key).unwrap_or(0)
}

/// Runs [`snddx_serve`] under the library mutex.
pub fn snddrv_directserver(s: &mut Snd) {
    sndi_mutexlock(s);
    snddx_serve(s);
    sndi_mutexunlock(s);
}

/// Restarts a lost or stalled buffer: status bit 2 or 101 serves without the cursor moving (`Restore`), and a buffer that is not playing is started (`Play`). Otherwise reads the write cursor (bytes / 2, per speaker when interleaved, a multiple of 16), counts the frames played, and fills the buffer from the last write position up to `latency` frames ahead of the cursor. The latency grows by 16 until there is room. Writes wrap in two segments, each `Lock`ed, mixed by [`snddrv_mixaudio`], and `Unlock`ed. Then runs the latency check ([`snddrv_checklatency`], for an uncertified device) and the dynamic voices.
pub fn snddx_serve(s: &mut Snd) {
    if s.r64(ds()) == 0 {
        return;
    }
    with_local_snd(s, 0x80, |s, l| {
        let at = |o: u64| l + 0x80 - o;
        let (status, n1, ptrs, segs) = (at(0x7c), at(0x64), at(0x50), at(0x58));
        let b0 = s.r64(SNDDS + sndds::BUFFERS);
        vcall::get_status(s, b0, status);
        let st = s.r32(status);
        if st & 2 != 0 || s.ri32(SERVE_TIMEOUT) >= 0x65 {
            let b0 = s.r64(SNDDS + sndds::BUFFERS);
            vcall::restore(s, b0);
            s.wi32(SERVE_TIMEOUT, 0);
            return;
        }
        let b0 = s.r64(SNDDS + sndds::BUFFERS);
        if st & 1 == 0 {
            vcall::play(s, b0, 0, 0, 1);
            s.wi32(SERVE_TIMEOUT, 0);
            return;
        }
        if vcall::get_current_position(s, b0, 0, SNDDS + sndds::CURSOR) != 0 {
            return;
        }
        let mut cur = s.r32(SNDDS + sndds::CURSOR) >> 1;
        s.w32(SNDDS + sndds::CURSOR, cur);
        if !perspeaker(s) {
            cur /= nspk(s);
            s.w32(SNDDS + sndds::CURSOR, cur);
        }
        let cur = cur & 0xfffff0;
        s.w32(SNDDS + sndds::CURSOR, cur);
        let len = s.ri32(SNDDS + sndds::BUFFRAMES);
        let t = s.ri32(SERVE_TIMEOUT).wrapping_add(1);
        let last = s.r32(SNDDS + sndds::LASTCURSOR);
        let moved = cur.wrapping_sub(last);
        let wrap = if cur < last { len } else { 0 };
        let played = s.r32(SNDDS + sndds::PLAYED).wrapping_add((wrap.cast_unsigned()).wrapping_add(moved));
        s.w32(SNDDS + sndds::PLAYED, played);
        s.wi32(SERVE_TIMEOUT, if moved != 0 { 0 } else { t });
        let wp = s.ri32(SNDDS + sndds::WRITEPOS);
        let lim = len.wrapping_sub(16);
        let mut lat = s.r32(SNDDS + sndds::LATENCY);
        let seg = |lat: u32| -> (i32, i32, i32) {
            let mut e = (lat.wrapping_add(cur) & 0xffff0).cast_signed();
            e = e.wrapping_sub(if e < len { 0 } else { len });
            let (a, b) = if e < wp { (len, e) } else { (e, 0) };
            (e, a.wrapping_sub(wp), b)
        };
        let (mut end, mut s1, mut s2) = seg(lat);
        if s1.wrapping_add(s2) >= lim {
            loop {
                let r = seg(lat.wrapping_add(16));
                lat = lat.wrapping_add(16);
                (end, s1, s2) = r;
                if s1.wrapping_add(s2) < lim {
                    break;
                }
            }
            s.w32(SNDDS + sndds::LATENCY, lat);
        }
        s.wi32(segs, s1);
        s.wi32(segs + 4, s2);
        if s.r8(SNDDS + sndds::CERTIFIED) == 0 {
            snddrv_checklatency(s);
        }
        let c = s.r32(SNDDS + sndds::CURSOR);
        s.w32(SNDDS + sndds::LASTCURSOR, c);
        let mut wend = end;
        let mut k = 0u64;
        let mut n = s1;
        loop {
            if n != 0 {
                let w = s.r32(SNDDS + sndds::WRITTEN).wrapping_add(n.cast_unsigned());
                s.w32(SNDDS + sndds::WRITTEN, w);
                let sp = nspk(s);
                let off = s.r32(SNDDS + sndds::WRITEPOS);
                if perspeaker(s) {
                    for j in 0..u64::from(sp) {
                        let b = s.r64(SNDDS + sndds::BUFFERS + 8 * j);
                        let off = s.r32(SNDDS + sndds::WRITEPOS).wrapping_mul(2);
                        vcall::lock(s, b, off, (n.cast_unsigned()).wrapping_mul(2), ptrs + 8 * j, n1, 0, 0, 0);
                    }
                } else {
                    let b0 = s.r64(SNDDS + sndds::BUFFERS);
                    vcall::lock(s, b0, off.wrapping_shl(sp), (n.cast_unsigned()).wrapping_shl(sp), ptrs, n1, 0, 0, 0);
                }
                snddrv_mixaudio(s, ptrs, n);
                if perspeaker(s) {
                    for j in 0..u64::from(nspk(s)) {
                        let b = s.r64(SNDDS + sndds::BUFFERS + 8 * j);
                        let p = s.r64(ptrs + 8 * j);
                        vcall::unlock(s, b, p, (n.cast_unsigned()).wrapping_mul(2), 0, 0);
                    }
                } else {
                    let b0 = s.r64(SNDDS + sndds::BUFFERS);
                    let p = s.r64(ptrs);
                    let sp = nspk(s);
                    vcall::unlock(s, b0, p, (n.cast_unsigned()).wrapping_shl(sp), 0, 0);
                }
                s.w32(SNDDS + sndds::WRITEPOS, 0);
                wend = end;
            }
            k += 1;
            if k == 2 {
                break;
            }
            n = s.ri32(segs + 4 * k);
        }
        s.wi32(SNDDS + sndds::WRITEPOS, wend);
        if s.r8(SNDDRV + snddrv::DYNAMIC) == 0 {
            return;
        }
        snddrv_dynamicserve(s);
    });
}

/// Rebases the counters past 0x11000000, and takes a buffer length off "written" when it runs a buffer ahead. Adapts the latency: an underrun (written behind played) raises it by the shortfall, up to the maximum. After 3000 serves in a row without an underrun, every 10th serve lowers it by 16 when the smallest margin seen was at least 17.
pub fn snddrv_checklatency(m: &mut Mem) {
    let mut w = m.r32(SNDDS + sndds::WRITTEN);
    let p = if w > 0x1100_0000 {
        w = w.wrapping_add(0xf000_0000);
        m.w32(SNDDS + sndds::WRITTEN, w);
        let p = m.r32(SNDDS + sndds::PLAYED).wrapping_add(0xf000_0000);
        m.w32(SNDDS + sndds::PLAYED, p);
        p
    } else {
        m.r32(SNDDS + sndds::PLAYED)
    };
    let d = w.wrapping_sub(p).cast_signed();
    let len = m.ri32(SNDDS + sndds::BUFFRAMES);
    let d = if d >= len {
        w = w.wrapping_sub(len.cast_unsigned());
        m.w32(SNDDS + sndds::WRITTEN, w);
        d.wrapping_sub(len)
    } else {
        d
    };
    if d < 0 {
        if w == 0 {
            return;
        }
        let v = (15i32.wrapping_sub(d).wrapping_add(m.ri32(SNDDS + sndds::LATENCY))) & 0xffff0;
        let mx = m.ri32(SNDDS + sndds::MAXLATENCY);
        m.wi32(SNDDS + sndds::LATENCY, if v > mx { mx } else { v });
        m.w32(SNDDS + sndds::NGOOD, 0);
    } else {
        let g = m.ri32(SNDDS + sndds::NGOOD);
        let g1 = g.wrapping_add(1);
        m.wi32(SNDDS + sndds::NGOOD, g1);
        let mut mn = m.ri32(SNDDS + sndds::MINMARGIN);
        if d < mn {
            m.wi32(SNDDS + sndds::MINMARGIN, d);
            mn = d;
        }
        if g >= 0xbb7 && g1 % 10 == 0 {
            if mn >= 0x11 {
                let v = m.ri32(SNDDS + sndds::LATENCY).wrapping_add(0xfffff) & 0xffff0;
                m.wi32(SNDDS + sndds::LATENCY, v);
            }
            m.wi32(SNDDS + sndds::MINMARGIN, len);
        }
    }
}

/// Mixes `n` frames into the locked pointers (copied to a local array of 5), cut at every 1/100 s of output. At each cut the 100 Hz system server runs and the next tick's frames are computed (`rate * ticks / 100 - done & ~15`; both counters restart after 30000 ticks). Each piece is mixed, the packet callbacks are flushed, and the pointers advance (2 bytes per frame per speaker buffer, or `<< speakers` interleaved). Then [`snddrv_staticserve`] runs when `snddrv[5]` is set.
/// Kept as-is: with 0 speakers the local array is not copied, so it stays zero here.
pub fn snddrv_mixaudio(s: &mut Snd, outs: SndPtr, n: i32) {
    with_local_snd(s, 0x28, |s, l88| {
        let sp = nspk(s);
        if sp != 0 {
            let k = (sp.max(1) - 1) as usize * 8 + 8;
            s.memcpy(l88, outs, k);
        }
        let mut n = n;
        while n > 0 {
            let mut left = s.ri32(SNDDS + sndds::TO100HZ);
            if left <= 0 {
                let t = s.r32(SNDDS + sndds::TICKS).wrapping_add(1);
                s.w32(SNDDS + sndds::TICKS, t);
                sndsysi_100hzserver(s);
                let t = s.ri32(SNDDS + sndds::TICKS);
                let rate = i32::from(s.r16(SNDGS + sndgs::RATE));
                let due = rate.wrapping_mul(t) / 100;
                let done = s.ri32(SNDDS + sndds::TICKFRAMES);
                left = due.wrapping_sub(done) & 0xffffff0;
                s.wi32(SNDDS + sndds::TO100HZ, left);
                s.wi32(SNDDS + sndds::TICKFRAMES, done.wrapping_add(left));
                if t >= 0x7531 {
                    s.w64(SNDDS + sndds::TICKS, 0);
                }
            }
            let k = if left <= n { left } else { n };
            n -= k;
            s.wi32(SNDDS + sndds::TO100HZ, left.wrapping_sub(k));
            mix_audio(s, l88, k);
            sndpktplayi_flushcallbackdata(s);
            if perspeaker(s) {
                let sp = u64::from(nspk(s));
                let d = i64::from(k.wrapping_mul(2)).cast_unsigned();
                for j in 0..sp {
                    let p = s.r64(l88 + 8 * j).wrapping_add(d);
                    s.w64(l88 + 8 * j, p);
                }
            } else {
                let d = i64::from(k.wrapping_shl(nspk(s))).cast_unsigned();
                let p = s.r64(l88).wrapping_add(d);
                s.w64(l88, p);
            }
        }
    });
    if s.r8(SNDDRV + snddrv::STATIC) == 0 {
        return;
    }
    snddrv_staticserve(s);
}

/// Creates the timbre table (256 entries, only when a render mode has both 0x10 and 1), and the per-voice driver states (`nvoices * 0x1c0`, cleared). With dynamic voices, also creates the two scratch blocks (aligned to 32 in steps of 4). Then runs [`snddrv_directcreate`].
pub fn sndplatform_init(s: &mut Snd) -> i32 {
    s.w16(SNDDRV + snddrv::NTIMBRES, 0x100);
    sndsys_entercritical(s);
    let n = u64::from(s.r8(SNDGS + sndgs::NRENDERMODES));
    for i in 0..n {
        if s.r16(SNDGS + sndgs::RENDERMODES + 2 * i) & 0x11 == 0x11 {
            let c = i32::from(s.r16(SNDDRV + snddrv::NTIMBRES)) << 4;
            let t = sndmemi_allocz(s, c);
            s.w64(SNDDRV + snddrv::TIMBRES, t);
            break;
        }
        s.w64(SNDDRV + snddrv::TIMBRES, 0);
    }
    let nv = i32::from(s.ri16(SNDGS + sndgs::NVOICES));
    let t = sndmemi_allocz(s, nv.wrapping_mul(0x1c0));
    s.w64(SNDDRV + snddrv::VOICES, t);
    let nv = i64::from(s.ri16(SNDGS + sndgs::NVOICES));
    s.memset(t, 0, (nv.cast_unsigned()).wrapping_mul(0x1c0).wrap::<usize>());
    if s.r8(SNDDRV + snddrv::DYNAMIC) != 0 {
        for i in 0..2u64 {
            let b = sndmemi_allocz(s, 0x2020);
            s.w64(SNDDRV + snddrv::SCRATCHRAW + 8 * i, b);
            let mut a = b.wrapping_add(8);
            s.w64(SNDDRV + snddrv::SCRATCH + 8 * i, a);
            if a & 0x1f != 0 {
                while a & 0x1f != 0 {
                    a = a.wrapping_add(4);
                }
                s.w64(SNDDRV + snddrv::SCRATCH + 8 * i, a);
            }
        }
    }
    sndsys_leavecritical(s);
    snddrv_directcreate(s)
}

/// Shuts `DirectSound` down, then frees the per-voice states, the timbre table and the scratch blocks (the pointers are left as they were).
pub fn sndplatform_restore(s: &mut Snd) -> i32 {
    snddrv_directdestroy(s);
    sndsys_entercritical(s);
    let v = s.r64(SNDDRV + snddrv::VOICES);
    sndmemi_free(s, v);
    let t = s.r64(SNDDRV + snddrv::TIMBRES);
    if t != 0 {
        sndmemi_free(s, t);
    }
    if s.r8(SNDDRV + snddrv::DYNAMIC) != 0 {
        for i in 0..2u64 {
            let b = s.r64(SNDDRV + snddrv::SCRATCHRAW + 8 * i);
            if b != 0 {
                sndmemi_free(s, b);
            }
        }
    }
    sndsys_leavecritical(s);
    0
}

#[cfg(test)]
mod tests;
