//! Shim for `DirectSound` on macOS: `DirectSoundCreate`, `IDirectSound_Mac`, `IDirectSoundBuffer_Mac` and the
//! `AudioQueue` buffer callback. Objects live in [`crate::Mem`] at the binary's layout; every method is
//! `fn(&mut Snd, this, ..)`.
//! Thread discipline: the `AudioQueue` callback ([`audio_buffer_callback`]) runs on `CoreAudio`'s thread with
//! no lock and touches only these buffer fields: the playing flag, the loop flag, the ring, the size, the play
//! position, the next position, the two chunk sizes, the wrapped flag, the stopped flag (and the ring bytes).
//! Here it runs on the cpal thread inside `state::SND.with` (the library lock), so those fields are never torn;
//! the game and driver threads already hold the same lock when they call the shim. Unlike the original game,
//! the callback here takes the library lock: unlocked access would race on those fields.

use crate::Snd;
use crate::mem::{IMAGE_BASE, SndPtr};

use super::audio_queue;
use super::dsound_3d_mac::{IDirectSound3DBufferMac, IDirectSound3DListenerMac};
use super::iunknown_mac::IUnknownMac;
use super::vcall;
use super::{AMBIENT_VOLUME_LIMIT, IID_IDIRECTSOUND3DBUFFER, IID_IDIRECTSOUND3DLISTENER, IID_IDIRECTSOUNDBUFFER8};
use framework::cast::*;

/// `DS_OK`.
pub const DS_OK: i32 = 0;
/// `E_NOINTERFACE` as the Mac shim spells it (0x80000004).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const E_NOINTERFACE: i32 = 0x8000_0004u32 as i32;
/// `DSERR_INVALIDPARAM` as the Mac shim spells it (0x80000003).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const DSERR_INVALIDPARAM: i32 = 0x8000_0003u32 as i32;
/// What `Play` returns when no `AudioQueue` is free (0x80000002).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const DSERR_OUTOFMEMORY: i32 = 0x8000_0002u32 as i32;

/// The bank of 32 `AudioQueueRef` slots.
pub const AUDIO_QUEUE_BANK: SndPtr = IMAGE_BASE + 0xb6_e1b0;
pub const AUDIO_QUEUE_BANK_COUNT: u64 = 32;
/// Static slot holding the current `IDirectSound_Mac` instance.
pub const IDIRECTSOUND_MAC: SndPtr = IMAGE_BASE + 0xb6_e2b0;
/// Table of 256 buffer pointers.
pub const SOUND_BUFFERS: SndPtr = IMAGE_BASE + 0xb6_e2c0;
/// Flag recording whether the primary buffer has been created.
pub const PRIMARY_CREATED: SndPtr = IMAGE_BASE + 0xb6_eac0;
/// Ring storage for each of the 256 buffer slots.
pub const BUFFERS: SndPtr = IMAGE_BASE + 0xb8_bd90;
/// The allocated size of each ring (256 `u32`).
pub const BUFFER_SIZES: SndPtr = IMAGE_BASE + 0xb8_c590;

/// Base vtable pointer that the constructor stores first.
pub const VT_IDIRECTSOUND: SndPtr = IMAGE_BASE + 0xb0_b658;
/// Vtable for `IDirectSound_Mac`, 13 slots.
pub const VT_DS_MAC: SndPtr = IMAGE_BASE + 0xab_4c00;
/// Vtable for the `IUnknown_Mac` subobject at +8 of `IDirectSound_Mac`.
pub const VT_DS_MAC_UNK: SndPtr = IMAGE_BASE + 0xab_4c78;
/// Base vtable pointer for `IDirectSoundBuffer8`.
pub const VT_IDSBUFFER8: SndPtr = IMAGE_BASE + 0xb0_b6c0;
/// Vtable for `IDirectSoundBuffer_Mac`, 26 slots.
pub const VT_BUF_MAC: SndPtr = IMAGE_BASE + 0xab_4cb0;
/// Vtable for the `IUnknown_Mac` subobject at +8 of `IDirectSoundBuffer_Mac`.
pub const VT_BUF_MAC_UNK: SndPtr = IMAGE_BASE + 0xab_4d90;

/// Size in bytes of an `IDirectSound_Mac` object, as allocated by `direct_sound_create`.
pub const DS_SIZE: usize = 0x20;
/// Size in bytes of an `IDirectSoundBuffer_Mac` object, as allocated when a buffer is created.
pub const BUFFER_SIZE: usize = 200;

/// `IDirectSound_Mac` fields.
pub mod ds {
    /// The `IUnknown_Mac` subobject (its count).
    pub const UNK: u64 = 0x08;
    /// The 3D listener (`MacGet3DListener`).
    pub const LISTENER: u64 = 0x18;
}

/// `IDirectSoundBuffer_Mac` fields (offsets from the machine code; `tools/sc4skel.py`).
pub mod buf {
    pub const UNK: u64 = 0x08;
    /// u8: the `AudioQueue` is playing (set by `MacPlaySndBuffer`, cleared by the callback).
    pub const PLAYING: u64 = 0x14;
    /// `AudioQueueRef`.
    pub const QUEUE: u64 = 0x18;
    /// i32: 1 primary, 2 static (`DSBCAPS_STATIC`), 3 streaming.
    pub const KIND: u64 = 0x20;
    /// i32: `DirectSound` volume (hundredths of dB).
    pub const VOLUME: u64 = 0x24;
    /// u32: the rate the queue plays at, and its copy.
    pub const FREQ: u64 = 0x28;
    pub const FREQ2: u64 = 0x2c;
    /// i32: `DirectSound` pan (-10000..10000).
    pub const PAN: u64 = 0x30;
    /// f32 x3: left, right, volume multipliers (`SetPan` / the 3D buffer).
    pub const MULT_L: u64 = 0x34;
    pub const MULT_R: u64 = 0x38;
    pub const MULT_VOL: u64 = 0x3c;
    /// u8: looping.
    pub const LOOP: u64 = 0x40;
    pub const F41: u64 = 0x41;
    /// The ring (`sBuffers[slot]`) and its size.
    pub const DATA: u64 = 0x48;
    pub const SIZE: u64 = 0x50;
    /// `AudioStreamBasicDescription` (40 bytes).
    pub const ASBD: u64 = 0x58;
    /// A wave format description: channel count, sample rate, bits per sample.
    pub const WFX: u64 = 0x80;
    /// u64: start of the chunk last handed to the queue (the play cursor).
    pub const PLAYPOS: u64 = 0x98;
    /// u64: where the next chunk starts.
    pub const NEXTPOS: u64 = 0xa0;
    /// u32: chunk size; u32: chunk size to switch to at the next callback.
    pub const CHUNK: u64 = 0xa8;
    pub const NEXTCHUNK: u64 = 0xac;
    /// u8: wrapped to the start (looping); u8: stopped.
    pub const WRAPPED: u64 = 0xb0;
    pub const STOPPED: u64 = 0xb1;
    /// The `IDirectSound_Mac` and the 3D buffer.
    pub const DS: u64 = 0xb8;
    pub const BUF3D: u64 = 0xc0;
}

/// Creates a new `IDirectSound_Mac`, adds a reference through its vtable, and stores it in `*out`.
pub fn direct_sound_create(s: &mut Snd, _guid: SndPtr, out: SndPtr, _outer: SndPtr) -> i32 {
    let v = s.alloc(DS_SIZE, "IDirectSound_Mac");
    IDirectSoundMac::ctor(s, v);
    vcall::add_ref(s, v);
    s.w64(out, v);
    DS_OK
}

/// Called after the queue has played `aqb`: copies the next chunk of buffer `user`'s ring into it and re-enqueues it, wrapping for looping buffers or ending at the ring's end. If the buffer was stopped, it is marked as not playing instead.
pub fn audio_buffer_callback(s: &mut Snd, user: SndPtr, q: u64, aqb: SndPtr) {
    let a = user;
    if a == 0 {
        return;
    }
    let mut pos = s.r64(a + buf::NEXTPOS);
    if pos == 0 && s.r8(a + buf::LOOP) == 0 {
        s.w8(a + buf::PLAYING, 0);
        return;
    }
    let mut n = s.r32(a + buf::NEXTCHUNK);
    if n != 0 {
        s.w32(a + buf::CHUNK, n);
        s.w32(a + buf::NEXTCHUNK, 0);
    } else {
        n = s.r32(a + buf::CHUNK);
    }
    let mut end = pos.wrapping_add(u64::from(n));
    let size = i64::from(s.ri32(a + buf::SIZE));
    if (end.cast_signed()) < size {
        if s.r8(a + buf::WRAPPED) != 0 {
            s.w8(a + buf::WRAPPED, 0);
            pos = 0;
            end = u64::from(n);
        }
        s.w64(a + buf::PLAYPOS, pos);
        s.w64(a + buf::NEXTPOS, end);
    } else {
        s.w64(a + buf::PLAYPOS, pos);
        s.w64(a + buf::NEXTPOS, 0);
        if s.r8(a + buf::LOOP) != 0 {
            s.w8(a + buf::WRAPPED, 1);
        }
        // A play position at or past the end leaves nothing to copy (never a wrapped, huge length).
        let size = u32::try_from(size.max(0)).unwrap_or(0);
        n = size.saturating_sub(u32::try_from(pos).unwrap_or(u32::MAX));
        if n == 0 {
            s.w8(a + buf::PLAYING, 0);
            return;
        }
    }
    s.w32(aqb + 0x10, n);
    if s.r8(a + buf::STOPPED) != 0 {
        s.w8(a + buf::PLAYING, 0);
        return;
    }
    let dst = s.r64(aqb + 8);
    let src = s.r64(a + buf::DATA).wrapping_add(s.r64(a + buf::PLAYPOS));
    s.memcpy(dst, src, n as usize);
    audio_queue::enqueue_buffer(s, q, aqb);
}

/// `IDirectSound_Mac`.
pub struct IDirectSoundMac;

impl IDirectSoundMac {
    /// Constructor: releases any previous instance through its vtable, clears the buffer tables without freeing the rings (they are leaked), and registers this as `s_IDirectSound_Mac`.
    pub fn ctor(s: &mut Snd, this: SndPtr) {
        s.w64(this, VT_IDIRECTSOUND);
        IUnknownMac::ctor(s, this + ds::UNK);
        s.w64(this, VT_DS_MAC);
        s.w64(this + ds::UNK, VT_DS_MAC_UNK);
        let prev = s.r64(IDIRECTSOUND_MAC);
        if prev != 0 {
            vcall::release(s, prev);
        }
        s.memset(SOUND_BUFFERS, 0, 2048);
        s.memset(BUFFERS, 0, 2048);
        s.memset(BUFFER_SIZES, 0, 1024);
        s.w64(this + ds::LISTENER, 0);
        s.w64(IDIRECTSOUND_MAC, this);
    }

    /// Destructor: disposes every queue in the bank, leaving stale references in the slots. Clears `s_IDirectSound_Mac`. The listener is not released, so it leaks.
    pub fn dtor(s: &mut Snd, this: SndPtr) {
        s.w64(this, VT_DS_MAC);
        s.w64(this + ds::UNK, VT_DS_MAC_UNK);
        for i in 0..AUDIO_QUEUE_BANK_COUNT {
            let q = s.r64(AUDIO_QUEUE_BANK + 8 * i);
            if q != 0 {
                audio_queue::dispose(s, q, true);
            }
        }
        s.w64(this + ds::LISTENER, 0);
        s.w64(IDIRECTSOUND_MAC, 0);
        IUnknownMac::dtor(s, this + ds::UNK);
    }

    /// Full destructor: same body as the destructor above.
    pub fn dtor_complete(s: &mut Snd, this: SndPtr) {
        Self::dtor(s, this);
    }

    /// Deleting destructor: runs the destructor body, then frees the object.
    pub fn dtor_deleting(s: &mut Snd, this: SndPtr) {
        Self::dtor(s, this);
        s.free(this);
    }

    /// Interface query: no interface is supported, so it always reports none.
    pub fn query_interface(s: &mut Snd, _this: SndPtr, _iid: SndPtr, out: SndPtr) -> i32 {
        s.w64(out, 0);
        E_NOINTERFACE
    }

    /// `AddRef`: adds a reference.
    pub fn add_ref(s: &mut Snd, this: SndPtr) -> i32 {
        IUnknownMac::add_ref(s, this + ds::UNK)
    }

    /// `Release`: drops a reference.
    pub fn release(s: &mut Snd, this: SndPtr) -> i32 {
        IUnknownMac::release(s, this + ds::UNK)
    }

    /// Creates a buffer in the first free of the 256 slots. When none is free the slot index is -1, which
    /// falls before the tables since no bounds check is made. The buffer is built from the description's
    /// flags, size and format.
    pub fn create_sound_buffer(s: &mut Snd, this: SndPtr, desc: SndPtr, out: SndPtr, _outer: SndPtr) -> i32 {
        let idx = (0..256i32).find(|&i| s.r64(SOUND_BUFFERS + 8 * i.wrap::<u64>()) == 0).unwrap_or(-1);
        let v = s.alloc(BUFFER_SIZE, "IDirectSoundBuffer_Mac");
        let flags = s.r32(desc + 4);
        let size = s.ri32(desc + 8);
        let wfx = s.r64(desc + 0x10);
        IDirectSoundBufferMac::ctor(s, v, idx, size, u64::from(flags), wfx);
        vcall::add_ref(s, v);
        s.w64(v + buf::DS, this);
        Self::add_ref(s, this);
        s.w64(SOUND_BUFFERS.wrapping_add((i64::from(idx) * 8).cast_unsigned()), v);
        s.w64(out, v);
        DS_OK
    }

    /// `GetCaps`: fills in fixed caps, with the free hardware buffer count set to the number of free `AudioQueue` bank slots.
    pub fn get_caps(s: &mut Snd, _this: SndPtr, caps: SndPtr) -> i32 {
        for (o, v) in [(4, 3967u32), (8, 8000), (0xc, 48000), (0x10, 1), (0x14, 32), (0x18, 32), (0x1c, 32)] {
            s.w32(caps + o, v);
        }
        let free = (0..AUDIO_QUEUE_BANK_COUNT).filter(|&i| s.r64(AUDIO_QUEUE_BANK + 8 * i) < 1).count().trunc::<u32>();
        s.w32(caps + 0x20, free);
        s.w32(caps + 0x24, free);
        s.w32(caps + 0x28, free);
        s.w32(caps + 0x2c, 2);
        for o in [0x58, 0x50, 0x48, 0x40, 0x38, 0x30] {
            s.w64(caps + o, 0);
        }
        DS_OK
    }

    /// Duplicates only static buffers (kind 2). The copy gets its own ring holding a copy of the source's bytes, in the first free slot. Known quirk: the slot is filled with the caller's previous `*out` value, not with the new buffer.
    pub fn duplicate_sound_buffer(s: &mut Snd, _this: SndPtr, src: SndPtr, out: SndPtr) -> i32 {
        if src == 0 || out == 0 {
            return DSERR_INVALIDPARAM;
        }
        let src_buf = vcall::dynamic_cast_buffer(s, src);
        if s.r32(src_buf + buf::KIND) != 2 {
            return DSERR_INVALIDPARAM;
        }
        let mut slot_idx = 0i32;
        while slot_idx <= 255 {
            let slot = SOUND_BUFFERS + 8 * slot_idx.wrap::<u64>();
            if s.r64(slot) == 0 {
                let prev = s.r64(out);
                s.w64(slot, prev);
                break;
            }
            slot_idx += 1;
        }
        let dup_buf = s.alloc(BUFFER_SIZE, "IDirectSoundBuffer_Mac");
        let src_copy = vcall::dynamic_cast_buffer(s, src);
        IDirectSoundBufferMac::ctor_copy(s, dup_buf, slot_idx, src_copy);
        s.w64(out, dup_buf);
        vcall::add_ref(s, dup_buf);
        vcall::add_ref(s, src);
        DS_OK
    }

    pub fn set_cooperative_level(_s: &mut Snd, _this: SndPtr, _hwnd: SndPtr, _level: u32) -> i32 {
        DS_OK
    }
    pub fn compact(_s: &mut Snd, _this: SndPtr) -> i32 {
        DS_OK
    }
    /// Writes nothing to `out`.
    pub fn get_speaker_config(_s: &mut Snd, _this: SndPtr, _out: SndPtr) -> i32 {
        DS_OK
    }
    pub fn set_speaker_config(_s: &mut Snd, _this: SndPtr, _cfg: u32) -> i32 {
        DS_OK
    }
    pub fn initialize(_s: &mut Snd, _this: SndPtr, _guid: SndPtr) -> i32 {
        DS_OK
    }

    /// Allocates a new output queue with the buffer callback and `user` in the first free bank slot, with time-pitch (`q_tp`) enabled. Returns 0 when all 32 slots are taken. The bank is never freed (see the destructor).
    pub fn mac_audio_queue_bank_allocate(s: &mut Snd, asbd: SndPtr, user: SndPtr) -> u64 {
        for i in 0..AUDIO_QUEUE_BANK_COUNT {
            let slot = AUDIO_QUEUE_BANK + 8 * i;
            if s.r64(slot) == 0 && audio_queue::new_output(s, asbd, audio_queue::AUDIO_BUFFER_CALLBACK, user, slot) == 0
            {
                let q = s.r64(slot);
                audio_queue::set_property(s, q, 0x715f_7470, 1, 4);
                return s.r64(slot);
            }
        }
        0
    }

    /// Returns the 3D listener, creating it on first use.
    pub fn mac_get_3d_listener(s: &mut Snd, this: SndPtr) -> SndPtr {
        let l = s.r64(this + ds::LISTENER);
        if l != 0 {
            return l;
        }
        let listener = s.alloc(super::dsound_3d_mac::LISTENER_SIZE, "IDirectSound3DListener_Mac");
        IDirectSound3DListenerMac::ctor(s, listener);
        s.w64(this + ds::LISTENER, listener);
        IDirectSound3DListenerMac::mac_set_direct_sound(s, listener, this);
        s.r64(this + ds::LISTENER)
    }

    /// Returns the maximum number of sound buffers: 256.
    pub fn mac_get_sound_buffer_max_count(_s: &mut Snd, _this: SndPtr) -> i32 {
        256
    }

    /// Returns the `i`-th entry of the sound buffer table.
    pub fn mac_get_sound_buffer(s: &mut Snd, _this: SndPtr, i: i32) -> SndPtr {
        s.r64(SOUND_BUFFERS.wrapping_add((i64::from(i) * 8).cast_unsigned()))
    }
}

/// The ring of slot `idx`, reallocated when smaller than `size`.
fn slot_ring(s: &mut Snd, idx: i32, size: u32) -> SndPtr {
    let pa = BUFFERS.wrapping_add((i64::from(idx) * 8).cast_unsigned());
    let pz = BUFFER_SIZES.wrapping_add((i64::from(idx) * 4).cast_unsigned());
    let cur = s.r64(pa);
    if cur != 0 {
        if s.r32(pz) >= size {
            return cur;
        }
        s.free(cur);
    }
    // calloc(1, (int)size): the size is sign-extended as the original's movslq.
    let v = s.alloc(i64::from(size.cast_signed()).wrap::<usize>(), "sBuffers ring");
    s.w64(pa, v);
    s.w32(pz, size);
    v
}

/// `IDirectSoundBuffer_Mac`.
pub struct IDirectSoundBufferMac;

impl IDirectSoundBufferMac {
    /// Constructor for slot `idx` with `size` bytes, DSBCAPS `flags`, and format `wfx`. A primary buffer (flags & 1) gets no ring and only sets the primary-created flag.
    pub fn ctor(s: &mut Snd, this: SndPtr, idx: i32, size: i32, flags: u64, wfx: SndPtr) {
        s.w64(this, VT_IDSBUFFER8);
        IUnknownMac::ctor(s, this + buf::UNK);
        s.w64(this, VT_BUF_MAC);
        s.w64(this + buf::UNK, VT_BUF_MAC_UNK);
        s.w8(this + buf::PLAYING, 0);
        s.w32(this + buf::SIZE, 0);
        s.w32(this + 0x30, 0);
        s.w64(this + 0x28, 0);
        s.w64(this + 0x20, 0);
        s.w64(this + 0x18, 0);
        s.w16(this + 0x90, 0);
        for o in [0x88, 0x80, 0x78, 0x70, 0x68, 0x60, 0x58] {
            s.w64(this + o, 0);
        }
        s.w64(this + buf::MULT_L, 0x3f80_0000_3f80_0000);
        s.w32(this + buf::MULT_VOL, 0x3f80_0000);
        s.w8(this + buf::LOOP, 0);
        s.w8(this + buf::F41, 0);
        s.w64(this + buf::DATA, 0);
        s.w16(this + 0xb0, 0);
        for o in [0xa8, 0xa0, 0x98, 0xc0, 0xb8] {
            s.w64(this + o, 0);
        }
        if flags & 1 != 0 {
            s.w32(this + buf::KIND, 1);
            s.w8(PRIMARY_CREATED, 1);
            return;
        }
        s.wi32(this + buf::SIZE, size);
        let ring_size = (size.wrapping_add(1).cast_unsigned()) & 0xffff_fffe;
        let ring = slot_ring(s, idx, ring_size);
        s.w64(this + buf::DATA, ring);
        s.memcpy(this + buf::WFX, wfx, 18);
        Self::mac_init_sound_info(s, this);
        s.w64(this + buf::PLAYPOS, 0);
        let chunk = s.r32(this + buf::CHUNK);
        s.w64(this + buf::NEXTPOS, u64::from(chunk));
        s.w32(this + buf::KIND, ((flags.trunc::<u32>()) >> 1 & 1) ^ 3);
    }

    /// Sets the queue's `AudioStreamBasicDescription` from the WAVEFORMATEX: linear PCM, flags 12 (signed integer | packed), one frame per packet, plus the rate fields. The chunk size is `rate / (bits/8) * channels / 1000 * 500` in u32 arithmetic. Bits below 8 are treated as one byte per sample.
    pub fn mac_init_sound_info(s: &mut Snd, this: SndPtr) {
        let rate = s.r32(this + 0x84);
        let ch = u32::from(s.r16(this + 0x82));
        let bits = u32::from(s.r16(this + 0x8e));
        s.w64(this + 0x58, f64::from(rate).to_bits());
        s.w64(this + 0x60, 0xc_6c70_636d);
        let bps = bits >> 3;
        let bpf = bps.wrapping_mul(ch);
        s.w32(this + 0x68, bpf);
        s.w32(this + 0x6c, 1);
        s.w32(this + 0x70, bpf);
        s.w32(this + 0x74, ch);
        s.w32(this + 0x78, bits);
        s.w32(this + buf::FREQ, rate);
        s.w32(this + buf::FREQ2, rate);
        let chunk = (u64::from((rate / bps.max(1)).wrapping_mul(ch)) / 1000).trunc::<u32>();
        s.w32(this + buf::CHUNK, chunk.wrapping_mul(500).max(bpf.max(1)));
    }

    /// Copy constructor used by `duplicate_sound_buffer`: gives slot `idx` its own ring with the source's
    /// bytes, copies the source's state and `DirectSound`, and leaves the queue and 3D buffer unset. The
    /// playing flag and the stopped flag are left as the allocator returned them.
    pub fn ctor_copy(s: &mut Snd, this: SndPtr, idx: i32, src: SndPtr) {
        s.w64(this, VT_IDSBUFFER8);
        IUnknownMac::ctor(s, this + buf::UNK);
        s.w64(this, VT_BUF_MAC);
        s.w64(this + buf::UNK, VT_BUF_MAC_UNK);
        s.w64(this + buf::QUEUE, 0);
        let size = s.r32(src + buf::SIZE);
        let ring_size = size.wrapping_add(1) & 0xffff_fffe;
        let ring = slot_ring(s, idx, ring_size);
        s.w64(this + buf::DATA, ring);
        let sd = s.r64(src + buf::DATA);
        s.memcpy(ring, sd, size as usize);
        s.w32(this + buf::SIZE, size);
        let k = s.r32(src + buf::KIND);
        s.w32(this + buf::KIND, k);
        for o in [buf::PLAYPOS, buf::NEXTPOS] {
            let v = s.r64(src + o);
            s.w64(this + o, v);
        }
        for o in [buf::CHUNK, buf::NEXTCHUNK] {
            let v = s.r32(src + o);
            s.w32(this + o, v);
        }
        let w = s.r8(src + buf::WRAPPED);
        s.w8(this + buf::WRAPPED, w);
        for o in [0x24, 0x28, 0x2c, 0x30, 0x34, 0x38, 0x3c] {
            let v = s.r32(src + o);
            s.w32(this + o, v);
        }
        s.memcpy(this + buf::ASBD, src + buf::ASBD, 40);
        s.memcpy(this + buf::WFX, src + buf::WFX, 18);
        for o in [buf::LOOP, buf::F41] {
            let v = s.r8(src + o);
            s.w8(this + o, v);
        }
        let d = s.r64(src + buf::DS);
        s.w64(this + buf::DS, d);
        s.w64(this + buf::BUF3D, 0);
    }

    /// Releases the `DirectSound`, frees the slot, and resets `gAmbientVolumeLimit` to 1 when no buffer has a 3D buffer left.
    /// Stops a secondary buffer (through the vtable) or clears `m_PrimaryCreated`.
    /// The ring stays in `sBuffers` for the next buffer of the slot; the 3D buffer is not released.
    pub fn dtor(s: &mut Snd, this: SndPtr) {
        s.w64(this, VT_BUF_MAC);
        s.w64(this + buf::UNK, VT_BUF_MAC_UNK);
        let d = s.r64(this + buf::DS);
        vcall::release(s, d);
        for i in 0..256 {
            let slot = SOUND_BUFFERS + 8 * i;
            if s.r64(slot) == this {
                s.w64(slot, 0);
                break;
            }
        }
        let any3d = (0..256).any(|i| {
            let b = s.r64(SOUND_BUFFERS + 8 * i);
            b != 0 && s.r64(b + buf::BUF3D) != 0
        });
        if !any3d {
            s.wf32(AMBIENT_VOLUME_LIMIT, 1.0);
        }
        let kind = s.r32(this + buf::KIND);
        if kind.wrapping_sub(2) < 2 {
            vcall::stop(s, this);
        } else if kind == 1 {
            s.w8(PRIMARY_CREATED, 0);
        }
        IUnknownMac::dtor(s, this + buf::UNK);
    }

    /// Complete-object destructor: runs the same body as the base-object destructor.
    pub fn dtor_complete(s: &mut Snd, this: SndPtr) {
        Self::dtor(s, this);
    }

    /// Deleting destructor: runs the base destructor body, then frees the object.
    pub fn dtor_deleting(s: &mut Snd, this: SndPtr) {
        Self::dtor(s, this);
        s.free(this);
    }

    /// Returns the 3D buffer (created on demand; sets `gAmbientVolumeLimit` to 1), the `DirectSound`'s listener, or itself for `IDirectSoundBuffer8` (with `AddRef`).
    /// The 3D buffer and the listener are returned without `AddRef`, a known bug kept as-is.
    pub fn query_interface(s: &mut Snd, this: SndPtr, iid: SndPtr, out: SndPtr) -> i32 {
        let is = |s: &Snd, id: SndPtr| s.bytes(iid, 24) == s.bytes(id, 24);
        let result = if is(s, IID_IDIRECTSOUND3DBUFFER) {
            Self::mac_create_3d_buffer(s, this);
            let v = s.r64(this + buf::BUF3D);
            s.wf32(AMBIENT_VOLUME_LIMIT, 1.0);
            v
        } else if is(s, IID_IDIRECTSOUND3DLISTENER) {
            let d = s.r64(this + buf::DS);
            IDirectSoundMac::mac_get_3d_listener(s, d)
        } else if is(s, IID_IDIRECTSOUNDBUFFER8) {
            s.w64(out, this);
            Self::add_ref(s, this);
            return DS_OK;
        } else {
            s.w64(out, 0);
            return E_NOINTERFACE;
        };
        s.w64(out, result);
        DS_OK
    }

    pub fn mac_create_3d_buffer(s: &mut Snd, this: SndPtr) {
        if s.r64(this + buf::BUF3D) != 0 {
            return;
        }
        let d = s.r64(this + buf::DS);
        IDirectSoundMac::mac_get_3d_listener(s, d);
        let buf3d = s.alloc(super::dsound_3d_mac::BUFFER3D_SIZE, "IDirectSound3DBuffer_Mac");
        IDirectSound3DBufferMac::ctor(s, buf3d);
        s.w64(this + buf::BUF3D, buf3d);
        IDirectSound3DBufferMac::mac_set_buffer(s, buf3d, this);
    }

    pub fn mac_get_3d_buffer(s: &mut Snd, this: SndPtr) -> SndPtr {
        s.r64(this + buf::BUF3D)
    }

    pub fn get_caps(s: &mut Snd, this: SndPtr, caps: SndPtr) -> i32 {
        if caps == 0 {
            return DSERR_INVALIDPARAM;
        }
        s.w32(caps + 0xc, 0);
        s.w32(caps + 0x10, 0);
        s.w32(caps + 4, 0);
        s.w32(caps + 8, 0);
        s.w32(caps, 20);
        let n = s.r32(this + buf::SIZE);
        s.w32(caps + 8, n);
        DS_OK
    }

    pub fn initialize(_s: &mut Snd, _this: SndPtr, _ds: SndPtr, _desc: SndPtr) -> i32 {
        DS_OK
    }

    /// Copies the 18-byte format; the queue format is rebuilt only by `MacAdjustSampleRate`.
    pub fn set_format(s: &mut Snd, this: SndPtr, wfx: SndPtr) -> i32 {
        s.memcpy(this + buf::WFX, wfx, 18);
        DS_OK
    }

    /// Only accepts a size of exactly 18; the written size is never stored.
    pub fn get_format(s: &mut Snd, this: SndPtr, wfx: SndPtr, size: u32, _written: SndPtr) -> i32 {
        if wfx == 0 || size != 18 {
            return DSERR_INVALIDPARAM;
        }
        s.memcpy(wfx, this + buf::WFX, 18);
        DS_OK
    }

    /// Returns pointers into the ring: `DSBLOCK_ENTIREBUFFER` (2) locks the whole ring, `DSBLOCK_FROMWRITECURSOR` (1) locks from the next position.
    /// A range past the end wraps into the second pointer.
    #[allow(clippy::too_many_arguments)]
    pub fn lock(
        s: &mut Snd,
        this: SndPtr,
        mut off: u32,
        bytes: u32,
        p1: SndPtr,
        n1: SndPtr,
        p2: SndPtr,
        n2: SndPtr,
        flags: u32,
    ) -> i32 {
        let ring_base = s.r64(this + buf::DATA);
        let ring_len = s.r32(this + buf::SIZE);
        Self::mac_adjust_sample_rate(s, this);
        if ring_len < bytes || ring_len <= off || p1 == 0 || n1 == 0 {
            return DSERR_INVALIDPARAM;
        }
        if p2 != 0 {
            s.w64(p2, 0);
        }
        let f = flags.trunc::<u8>();
        if n2 != 0 {
            s.w32(n2, 0);
        }
        if f & 2 != 0 {
            s.w64(p1, ring_base);
            s.w32(n1, ring_len);
            return DS_OK;
        }
        if f & 1 != 0 {
            off = s.r64(this + buf::NEXTPOS).trunc::<u32>();
        }
        s.w64(p1, u64::from(off).wrapping_add(ring_base));
        let tail_len = ring_len.wrapping_sub(off);
        if tail_len >= bytes {
            s.w32(n1, bytes);
            return DS_OK;
        }
        s.w32(n1, tail_len);
        if p2 != 0 {
            s.w64(p2, ring_base);
        }
        if n2 == 0 {
            return DS_OK;
        }
        s.w32(n2, bytes.wrapping_sub(tail_len));
        DS_OK
    }

    /// Rebuilds the queue format when the format's rate differs from both rate fields, restarting a playing queue.
    /// `SetFrequency` is a no-op, so only `SetFormat` can trigger this.
    pub fn mac_adjust_sample_rate(s: &mut Snd, this: SndPtr) {
        let f28 = s.r32(this + buf::FREQ);
        if f28 == s.r32(this + 0x84) || f28 == s.r32(this + buf::FREQ2) {
            return;
        }
        if s.r8(this + buf::STOPPED) != 0 || s.r64(this + buf::QUEUE) == 0 || s.r8(this + buf::PLAYING) == 0 {
            Self::mac_init_sound_info(s, this);
            return;
        }
        Self::stop(s, this);
        Self::mac_init_sound_info(s, this);
        let l = u32::from(s.r8(this + buf::LOOP));
        Self::play(s, this, 0, 0, l);
    }

    pub fn unlock(s: &mut Snd, this: SndPtr, _p1: SndPtr, _n1: u32, _p2: SndPtr, _n2: u32) -> i32 {
        Self::mac_adjust_sample_rate(s, this);
        DS_OK
    }

    /// Moves both positions; a playing queue gets a new chunk immediately.
    pub fn set_current_position(s: &mut Snd, this: SndPtr, pos: u32) -> i32 {
        Self::mac_adjust_sample_rate(s, this);
        let next = u64::from(pos).wrapping_add(u64::from(s.r32(this + buf::CHUNK)));
        s.w64(this + buf::PLAYPOS, u64::from(pos));
        s.w64(this + buf::NEXTPOS, next);
        if s.r8(this + buf::STOPPED) != 0 || s.r64(this + buf::QUEUE) == 0 || s.r8(this + buf::PLAYING) == 0 {
            return DS_OK;
        }
        let l = s.r8(this + buf::LOOP) != 0;
        Self::mac_play_snd_buffer(s, this, l);
        DS_OK
    }

    /// Starts the queue and enqueues a new buffer with the chunk at the play position.
    /// Each call allocates one, and nothing frees them.
    /// Returns the first failing `OSStatus`.
    pub fn mac_play_snd_buffer(s: &mut Snd, this: SndPtr, looping: bool) -> u64 {
        let q = s.r64(this + buf::QUEUE);
        if q == 0 {
            return 0;
        }
        let freq = s.r32(this + buf::FREQ);
        let bytes_per_frame = u32::from(s.r16(this + 0x8e)) >> 3;
        let frames_per_ms = freq / bytes_per_frame.max(1);
        let chunk_raw = u32::from(s.r16(this + 0x82)).wrapping_mul(frames_per_ms);
        // Rates below 1 kHz would round the chunk down to zero bytes: keep at least one frame.
        let min_chunk = bytes_per_frame.max(1).wrapping_mul(u32::from(s.r16(this + 0x82)).max(1));
        s.w32(this + buf::CHUNK, (chunk_raw / 1000).wrapping_mul(500).max(min_chunk));
        let r = audio_queue::start(s, q);
        if r != 0 {
            return u64::from(r.cast_unsigned());
        }
        let chunk = s.r32(this + buf::CHUNK);
        let (r, b) = audio_queue::allocate_buffer(s, q, chunk);
        if r != 0 {
            return u64::from(r.cast_unsigned());
        }
        s.w8(this + buf::LOOP, u8::from(looping));
        let dst = s.r64(b + 8);
        let src = s.r64(this + buf::DATA).wrapping_add(s.r64(this + buf::PLAYPOS));
        s.memcpy(dst, src, chunk as usize);
        s.w32(b + 0x10, chunk);
        let r = audio_queue::enqueue_buffer(s, q, b);
        if r != 0 {
            return u64::from(r.cast_unsigned());
        }
        s.w8(this + buf::PLAYING, 1);
        0
    }

    /// Play cursor is the chunk start; write cursor is the next position plus a chunk.
    pub fn get_current_position(s: &mut Snd, this: SndPtr, play: SndPtr, write: SndPtr) -> i32 {
        Self::mac_adjust_sample_rate(s, this);
        if play != 0 {
            let p = s.r64(this + buf::PLAYPOS).trunc::<u32>();
            s.w32(play, p);
        }
        if write == 0 {
            return DS_OK;
        }
        let w = s.r32(this + buf::CHUNK).wrapping_add(s.r64(this + buf::NEXTPOS).trunc::<u32>());
        s.w32(write, w);
        DS_OK
    }

    /// Takes a queue from the bank on first play (or after Stop), then enqueues the first chunk unless already playing.
    /// `DSBPLAY_LOOPING` (1) loops.
    pub fn play(s: &mut Snd, this: SndPtr, _r1: u32, _prio: u32, flags: u32) -> i32 {
        s.w8(this + buf::STOPPED, 0);
        if s.ri32(this + buf::KIND) == 1 {
            return DS_OK;
        }
        Self::mac_adjust_sample_rate(s, this);
        if s.r64(this + buf::QUEUE) == 0 {
            let q = IDirectSoundMac::mac_audio_queue_bank_allocate(s, this + buf::ASBD, this);
            s.w64(this + buf::QUEUE, q);
            if q == 0 {
                return DSERR_OUTOFMEMORY;
            }
        }
        if s.r8(this + buf::STOPPED) == 0 && s.r8(this + buf::PLAYING) != 0 {
            return DS_OK;
        }
        Self::mac_play_snd_buffer(s, this, flags.trunc::<u8>() & 1 != 0);
        DS_OK
    }

    /// Marks the buffer stopped and forgets its queue, which plays out its current chunk and then starves.
    /// The bank slot stays taken, a known leak kept as-is.
    pub fn stop(s: &mut Snd, this: SndPtr) -> i32 {
        if s.r8(this + buf::STOPPED) == 0 && s.r64(this + buf::QUEUE) != 0 && s.r8(this + buf::PLAYING) != 0 {
            s.w8(this + buf::LOOP, 0);
        }
        s.w8(this + buf::STOPPED, 1);
        s.w64(this + buf::QUEUE, 0);
        DS_OK
    }

    /// Ignored.
    pub fn set_frequency(_s: &mut Snd, _this: SndPtr, _hz: u32) -> i32 {
        DS_OK
    }

    /// The side away from the pan gets `(10000 - |pan|) / 10000` (double math, rounded to float).
    pub fn set_pan(s: &mut Snd, this: SndPtr, pan: i32) -> i32 {
        if s.ri32(this + buf::PAN) == pan {
            return DS_OK;
        }
        s.wi32(this + buf::PAN, pan);
        match pan.cmp(&0) {
            std::cmp::Ordering::Equal => {
                s.w64(this + buf::MULT_L, 0x3f80_0000_3f80_0000);
                s.w32(this + buf::MULT_R, 0x3f80_0000);
                s.wf32(this + buf::MULT_L, ((10000.0 - f64::from(pan)) / 10000.0).to_f32_lossy());
            }
            std::cmp::Ordering::Less => {
                s.w32(this + buf::MULT_L, 0x3f80_0000);
                s.wf32(this + buf::MULT_R, ((f64::from(pan) + 10000.0) / 10000.0).to_f32_lossy());
            }
            std::cmp::Ordering::Greater => {
                s.w32(this + buf::MULT_R, 0x3f80_0000);
                s.wf32(this + buf::MULT_L, ((10000.0 - f64::from(pan)) / 10000.0).to_f32_lossy());
            }
        }
        Self::mac_apply_volume_and_pan(s, this);
        DS_OK
    }

    /// Linear gain for a `DirectSound` volume: -10000 is silence, above -100 is unity, and each 100 below that is 1 dB (0.8912509383736036).
    /// The gain is applied `-(vol/100)` times in float through double.
    pub fn volume_gain(vol: i32) -> f32 {
        if vol == -10000 {
            return 0.0;
        }
        if vol > -100 {
            return 1.0;
        }
        let mut e = vol / 100 - 1;
        let mut g = 1.0f32;
        loop {
            g = (f64::from(g) * 0.8912509383736036).to_f32_lossy();
            e += 1;
            if e >= -1 {
                break;
            }
        }
        g
    }

    /// Applies the queue's pan (`pan / 10000`) and volume ([`Self::volume_gain`]), multiplied by `gAmbientVolumeLimit` for a buffer without 3D.
    /// Bug kept: the pan multipliers set by `SetPan` are never applied.
    /// Intentional divergence: a buffer with a 3D buffer multiplies its gain by that buffer's 3D volume multiplier (set from the distance by its position update), clamped 0..1.
    /// Without this, positioned sounds would play at full volume however far away they are, much louder than the Windows `DirectSound3D` build.
    /// The constructor sets the multiplier to 1, so a 3D buffer is not muted before its first position update.
    pub fn mac_apply_volume_and_pan(s: &mut Snd, this: SndPtr) {
        let q = s.r64(this + buf::QUEUE);
        if q == 0 {
            return;
        }
        let pan = (f64::from(s.ri32(this + buf::PAN)) / 10000.0).to_f32_lossy();
        audio_queue::set_parameter(s, q, audio_queue::PARAM_PAN, pan);
        let mut g = Self::volume_gain(s.ri32(this + buf::VOLUME));
        if s.r64(this + buf::BUF3D) == 0 {
            g *= s.rf32(AMBIENT_VOLUME_LIMIT);
        } else {
            let m = s.rf32(this + buf::MULT_VOL);
            g *= if m.is_nan() { 0.0 } else { m.clamp(0.0, 1.0) };
        }
        let q = s.r64(this + buf::QUEUE);
        audio_queue::set_parameter(s, q, audio_queue::PARAM_VOLUME, g);
    }

    pub fn set_volume(s: &mut Snd, this: SndPtr, vol: i32) -> i32 {
        if s.ri32(this + buf::VOLUME) == vol {
            return DS_OK;
        }
        s.wi32(this + buf::VOLUME, vol);
        Self::mac_apply_volume_and_pan(s, this);
        DS_OK
    }

    /// Reports `DSBSTATUS_PLAYING` (1) | LOOPING (4) while the queue plays; BUFFERLOST (2) is added only when the buffer has no ring.
    pub fn get_status(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        s.w32(out, 0);
        let status =
            if s.r8(this + buf::STOPPED) == 0 && s.r64(this + buf::QUEUE) != 0 && s.r8(this + buf::PLAYING) != 0 {
                s.w32(out, 1);
                let loop_flag = u32::from(s.r8(this + buf::LOOP));
                s.w32(out, loop_flag * 4 + 1);
                loop_flag * 4 + 3
            } else {
                2
            };
        if s.r64(this + buf::DATA) != 0 {
            return DS_OK;
        }
        s.w32(out, status);
        DS_OK
    }

    pub fn restore(_s: &mut Snd, _this: SndPtr) -> i32 {
        DS_OK
    }
    pub fn set_fx(_s: &mut Snd, _this: SndPtr, _n: u32, _desc: SndPtr, _res: SndPtr) -> i32 {
        DS_OK
    }
    pub fn acquire_resources(_s: &mut Snd, _this: SndPtr, _f: u32, _n: u32, _res: SndPtr) -> i32 {
        DS_OK
    }
    pub fn get_object_in_path(_s: &mut Snd, _this: SndPtr, _g: SndPtr, _i: u32, _iid: SndPtr, _out: SndPtr) -> i32 {
        DS_OK
    }

    pub fn mac_get_direct_sound(s: &mut Snd, this: SndPtr) -> SndPtr {
        s.r64(this + buf::DS)
    }

    pub fn mac_set_pan_volume_multipliers(s: &mut Snd, this: SndPtr, l: f32, r: f32, v: f32) {
        s.wf32(this + buf::MULT_L, l);
        s.wf32(this + buf::MULT_R, r);
        s.wf32(this + buf::MULT_VOL, v);
        Self::mac_apply_volume_and_pan(s, this);
    }

    pub fn add_ref(s: &mut Snd, this: SndPtr) -> i32 {
        IUnknownMac::add_ref(s, this + buf::UNK)
    }

    pub fn release(s: &mut Snd, this: SndPtr) -> i32 {
        IUnknownMac::release(s, this + buf::UNK)
    }

    pub fn get_volume(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        let v = s.r32(this + buf::VOLUME);
        s.w32(out, v);
        DS_OK
    }

    pub fn get_pan(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        let v = s.r32(this + buf::PAN);
        s.w32(out, v);
        DS_OK
    }

    pub fn get_frequency(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        let v = s.r32(this + buf::FREQ);
        s.w32(out, v);
        DS_OK
    }
}

#[cfg(test)]
mod tests;
