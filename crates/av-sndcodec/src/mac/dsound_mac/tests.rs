use super::*;

fn wfx(s: &mut Snd, ch: u16, rate: u32, bits: u16) -> SndPtr {
    let w = s.alloc(18, "wfx");
    s.w16(w, 1);
    s.w16(w + 2, ch);
    s.w32(w + 4, rate);
    s.w16(w + 12, ch * bits / 8);
    s.w16(w + 14, bits);
    w
}

fn desc(s: &mut Snd, flags: u32, size: u32, w: SndPtr) -> SndPtr {
    let d = s.alloc(0x28, "desc");
    s.w32(d, 0x28);
    s.w32(d + 4, flags);
    s.w32(d + 8, size);
    s.w64(d + 0x10, w);
    d
}

fn setup() -> (Snd, SndPtr, SndPtr) {
    let mut s = Snd::new();
    s.aq.log = Some(Vec::new());
    let t = s.alloc(0x100, "locals");
    assert_eq!(direct_sound_create(&mut s, 0, t, 0), DS_OK);
    let ds = s.r64(t);
    (s, ds, t)
}

#[test]
fn create_refcounts_and_the_singleton() {
    let (mut s, ds, t) = setup();
    assert_eq!((s.r64(ds), s.r64(ds + 8), s.r32(ds + 0x10)), (VT_DS_MAC, VT_DS_MAC_UNK, 1));
    assert_eq!(s.r64(IDIRECTSOUND_MAC), ds);
    assert_eq!(IDirectSoundMac::add_ref(&mut s, ds), 2);
    assert_eq!(IDirectSoundMac::add_ref(&mut s, ds), 3);
    assert_eq!(IDirectSoundMac::release(&mut s, ds), 2);
    // A second create releases the first once (2 -> 1: it survives).
    direct_sound_create(&mut s, 0, t, 0);
    let ds2 = s.r64(t);
    assert_eq!(s.r32(ds + 0x10), 1);
    assert_eq!(s.r64(IDIRECTSOUND_MAC), ds2);
    // Release to zero runs the deleting destructor through the subobject's vtable.
    assert_eq!(IDirectSoundMac::release(&mut s, ds2), 0);
    assert!(!s.is_mapped(ds2, 1));
    assert_eq!(s.r64(IDIRECTSOUND_MAC), 0);
    s.w64(t, 7);
    assert_eq!(IDirectSoundMac::query_interface(&mut s, ds, IID_IDIRECTSOUNDBUFFER8, t), E_NOINTERFACE);
    assert_eq!(s.r64(t), 0);
    s.w64(t, 7);
    assert_eq!(IDirectSoundMac::query_interface(&mut s, ds, IID_IDIRECTSOUNDBUFFER8, t), E_NOINTERFACE);
    assert_eq!(s.r64(t), 0);
    assert_eq!(IDirectSoundMac::mac_get_sound_buffer_max_count(&mut s, ds), 256);
    for r in [
        IDirectSoundMac::set_cooperative_level(&mut s, ds, 0, 2),
        IDirectSoundMac::compact(&mut s, ds),
        IDirectSoundMac::get_speaker_config(&mut s, ds, t),
        IDirectSoundMac::set_speaker_config(&mut s, ds, 1),
        IDirectSoundMac::initialize(&mut s, ds, 0),
    ] {
        assert_eq!(r, DS_OK);
    }
}

#[test]
fn caps_count_free_bank_slots() {
    let (mut s, ds, _) = setup();
    let c = s.alloc(0x60, "caps");
    s.memset(c, 0xee, 0x60);
    s.w64(AUDIO_QUEUE_BANK + 8, 5);
    IDirectSoundMac::get_caps(&mut s, ds, c);
    assert_eq!((s.r32(c + 4), s.r32(c + 0xc), s.r32(c + 0x20), s.r32(c + 0x2c)), (3967, 48000, 31, 2));
    assert_eq!(s.r32(c), 0xeeee_eeee, "dwSize untouched");
    assert_eq!(s.r64(c + 0x58), 0);
}

#[test]
fn buffers_slots_rings_kinds_and_release() {
    let (mut s, ds, t) = setup();
    let w = wfx(&mut s, 2, 22050, 16);
    let d = desc(&mut s, 0, 44101, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d, t, 0);
    let b = s.r64(t);
    assert_eq!((s.r64(b), s.r64(b + 8)), (VT_BUF_MAC, VT_BUF_MAC_UNK));
    assert_eq!(s.r32(b + 0x10), 1, "AddRef'd once");
    assert_eq!(s.r32(ds + 0x10), 2, "the buffer holds the DirectSound");
    assert_eq!(s.r64(SOUND_BUFFERS), b);
    assert_eq!((s.ri32(b + buf::KIND), s.r32(b + buf::SIZE), s.r32(b + buf::CHUNK)), (3, 44101, 11000));
    assert_eq!(s.r32(BUFFER_SIZES), 44102);
    let ring = s.r64(b + buf::DATA);
    assert_eq!(s.r64(BUFFERS), ring);
    assert_eq!(s.r64(b + buf::NEXTPOS), 11000);
    // A static buffer in the next slot; a primary one sets the flag.
    let d2 = desc(&mut s, 2, 100, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d2, t, 0);
    let st = s.r64(t);
    assert_eq!((s.ri32(st + buf::KIND), s.r64(SOUND_BUFFERS + 8)), (2, st));
    let d3 = desc(&mut s, 1, 0, 0);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d3, t, 0);
    let pr = s.r64(t);
    assert_eq!((s.ri32(pr + buf::KIND), s.r8(PRIMARY_CREATED), s.r64(pr + buf::DATA)), (1, 1, 0));
    assert_eq!(IDirectSoundBufferMac::release(&mut s, pr), 0);
    assert_eq!(s.r8(PRIMARY_CREATED), 0);
    assert_eq!(s.r64(SOUND_BUFFERS + 16), 0);
    // Releasing the streaming buffer frees the object and the slot, not the ring.
    assert_eq!(IDirectSoundBufferMac::release(&mut s, b), 0);
    assert!(!s.is_mapped(b, 1) && s.is_mapped(ring, 1));
    assert_eq!(s.r64(SOUND_BUFFERS), 0);
    // The slot's ring is reused by the next buffer when big enough.
    let d4 = desc(&mut s, 0, 1000, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d4, t, 0);
    assert_eq!(s.r64(s.r64(t) + buf::DATA), ring);
    assert_eq!(s.r32(ds + 0x10), 3);
}

#[test]
fn query_interface_by_iid() {
    let (mut s, ds, t) = setup();
    let w = wfx(&mut s, 1, 8000, 16);
    let d = desc(&mut s, 0, 8000, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d, t, 0);
    let b = s.r64(t);
    assert_eq!(IDirectSoundBufferMac::query_interface(&mut s, b, IID_IDIRECTSOUNDBUFFER8, t), DS_OK);
    assert_eq!((s.r64(t), s.r32(b + 0x10)), (b, 2));
    s.wf32(AMBIENT_VOLUME_LIMIT, 0.25);
    assert_eq!(IDirectSoundBufferMac::query_interface(&mut s, b, IID_IDIRECTSOUND3DBUFFER, t), DS_OK);
    let b3 = s.r64(t);
    assert_eq!(
        (s.r64(b3), s.r64(b + buf::BUF3D), s.rf32(AMBIENT_VOLUME_LIMIT)),
        (super::super::dsound_3d_mac::VT_3DBUF, b3, 1.0)
    );
    assert_eq!(s.r64(b3 + 0x50), b);
    assert_eq!(s.r64(b3 + 8), 1, "not AddRef'd (the original's bug)");
    assert_ne!(s.r64(ds + ds::LISTENER), 0, "the 3D buffer creates the listener first");
    assert_eq!(IDirectSoundBufferMac::query_interface(&mut s, b, IID_IDIRECTSOUND3DLISTENER, t), DS_OK);
    assert_eq!(s.r64(t), s.r64(ds + ds::LISTENER));
    assert_eq!(IDirectSoundBufferMac::query_interface(&mut s, b, d, t), E_NOINTERFACE);
    assert_eq!(s.r64(t), 0);
}

#[test]
fn duplicate_shares_bytes_not_the_ring_and_keeps_the_slot_bug() {
    let (mut s, ds, t) = setup();
    let w = wfx(&mut s, 1, 8000, 8);
    let d = desc(&mut s, 2, 9001, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d, t, 0);
    let st = s.r64(t);
    let ring = s.r64(st + buf::DATA);
    s.write_bytes(ring, &[1, 2, 3, 4]);
    s.w32(st + buf::VOLUME, (-300i32).cast_unsigned());
    s.w64(t + 8, 0xabc0);
    assert_eq!(IDirectSoundMac::duplicate_sound_buffer(&mut s, ds, st, t + 8), DS_OK);
    let dup = s.r64(t + 8);
    assert_ne!(dup, st);
    let r2 = s.r64(dup + buf::DATA);
    assert_ne!(r2, ring);
    assert_eq!(s.bytes(r2, 4), &[1, 2, 3, 4]);
    assert_eq!((s.ri32(dup + buf::VOLUME), s.r64(dup + buf::DS), s.r64(dup + buf::BUF3D)), (-300, ds, 0));
    assert_eq!((s.r32(dup + 0x10), s.r32(st + 0x10)), (1, 2), "both AddRef'd");
    assert_eq!(s.r64(SOUND_BUFFERS + 8), 0xabc0, "the slot gets the caller's old *out (bug kept)");
    // Only a static buffer can be duplicated.
    let d2 = desc(&mut s, 0, 100, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d2, t, 0);
    let sb = s.r64(t);
    assert_eq!(IDirectSoundMac::duplicate_sound_buffer(&mut s, ds, sb, t + 8), DSERR_INVALIDPARAM);
    assert_eq!(IDirectSoundMac::duplicate_sound_buffer(&mut s, ds, 0, t + 8), DSERR_INVALIDPARAM);
    assert_eq!(IDirectSoundMac::duplicate_sound_buffer(&mut s, ds, st, 0), DSERR_INVALIDPARAM);
}

#[test]
fn lock_ranges() {
    let (mut s, ds, t) = setup();
    let w = wfx(&mut s, 2, 22050, 16);
    let d = desc(&mut s, 0, 1000, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d, t, 0);
    let b = s.r64(t);
    let ring = s.r64(b + buf::DATA);
    let lock = |s: &mut Snd, off, n, fl| {
        let r = IDirectSoundBufferMac::lock(s, b, off, n, t, t + 8, t + 16, t + 24, fl);
        (r, s.r64(t).wrapping_sub(ring), s.r32(t + 8), s.r64(t + 16), s.r32(t + 24))
    };
    assert_eq!(lock(&mut s, 900, 300, 0), (0, 900, 100, ring, 200));
    assert_eq!(lock(&mut s, 10, 20, 0), (0, 10, 20, 0, 0));
    assert_eq!(lock(&mut s, 0, 0, 2), (0, 0, 1000, 0, 0));
    s.w64(b + buf::NEXTPOS, 950);
    assert_eq!(lock(&mut s, 3, 100, 1), (0, 950, 50, ring, 50));
    assert_eq!(IDirectSoundBufferMac::lock(&mut s, b, 1000, 1, t, t + 8, 0, 0, 0), DSERR_INVALIDPARAM);
    assert_eq!(IDirectSoundBufferMac::lock(&mut s, b, 0, 1001, t, t + 8, 0, 0, 0), DSERR_INVALIDPARAM);
    assert_eq!(IDirectSoundBufferMac::lock(&mut s, b, 0, 1, 0, t + 8, 0, 0, 0), DSERR_INVALIDPARAM);
    assert_eq!(IDirectSoundBufferMac::unlock(&mut s, b, 0, 0, 0, 0), DS_OK);
}

#[test]
fn play_callback_loop_wrap_stop_and_status() {
    let (mut s, ds, t) = setup();
    let w = wfx(&mut s, 1, 2000, 8); // chunk = 2000 / 1 * 1 / 1000 * 500 = 1000
    let d = desc(&mut s, 0, 2500, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d, t, 0);
    let b = s.r64(t);
    let ring = s.r64(b + buf::DATA);
    let pat: Vec<u8> = (0..2500u32).map(|i| (i % 251) as u8).collect();
    s.write_bytes(ring, &pat);
    assert_eq!(IDirectSoundBufferMac::play(&mut s, b, 0, 0, 1), DS_OK);
    let q = s.r64(b + buf::QUEUE);
    assert_eq!(s.r64(AUDIO_QUEUE_BANK), q);
    assert_eq!((s.r8(b + buf::PLAYING), s.r8(b + buf::LOOP)), (1, 1));
    IDirectSoundBufferMac::get_status(&mut s, b, t);
    assert_eq!(s.r32(t), 5, "PLAYING | LOOPING");
    // Chunks the queue plays: 0..1000, then the callback copies 1000..2000, 2000..2500 (the
    // tail, wraps), 0..1000.
    let mut chunks = Vec::new();
    for _ in 0..4 {
        let mut v = Vec::new();
        assert!(audio_queue::pull(&mut s, q, &mut v));
        chunks.push(v.iter().map(|x| u32::from((*x >> 8).trunc::<u8>())).collect::<Vec<_>>());
    }
    assert_eq!(chunks[0].len(), 1000);
    assert_eq!(chunks[1][0], 1000 % 251);
    assert_eq!(chunks[2].len(), 500);
    assert_eq!(chunks[2][0], 2000 % 251);
    assert_eq!((chunks[3].len(), chunks[3][0]), (1000, 0), "wrapped to the start");
    assert_eq!((s.r64(b + buf::PLAYPOS), s.r64(b + buf::NEXTPOS), s.r8(b + buf::WRAPPED)), (0, 1000, 0));
    IDirectSoundBufferMac::get_current_position(&mut s, b, t, t + 4);
    assert_eq!((s.r32(t), s.r32(t + 4)), (0, 2000));
    // Stop: the queue plays out and the callback marks the buffer not playing.
    IDirectSoundBufferMac::stop(&mut s, b);
    assert_eq!((s.r8(b + buf::STOPPED), s.r8(b + buf::LOOP), s.r64(b + buf::QUEUE)), (1, 0, 0));
    let mut v = Vec::new();
    assert!(!audio_queue::pull(&mut s, q, &mut v));
    assert_eq!(s.r8(b + buf::PLAYING), 0);
    IDirectSoundBufferMac::get_status(&mut s, b, t);
    assert_eq!(s.r32(t), 0);
    // Play again takes the next bank slot (the old one stays taken: the original's leak).
    IDirectSoundBufferMac::play(&mut s, b, 0, 0, 0);
    assert_ne!(s.r64(b + buf::QUEUE), q);
    assert_eq!(s.r64(AUDIO_QUEUE_BANK + 8), s.r64(b + buf::QUEUE));
    // A non-looping buffer stops at its end.
    let q2 = s.r64(b + buf::QUEUE);
    let mut n = 0;
    while audio_queue::pull(&mut s, q2, &mut v) {
        n += 1;
        assert!(n < 10);
    }
    assert_eq!(s.r8(b + buf::PLAYING), 0);
}

#[test]
fn callback_null_user_and_next_chunk_switch() {
    let mut s = Snd::new();
    audio_buffer_callback(&mut s, 0, 0, 0);
    let b = s.alloc(BUFFER_SIZE, "buf");
    let ring = s.alloc(100, "ring");
    s.write_bytes(ring, &(0..100).collect::<Vec<u8>>());
    let aqb = s.alloc(audio_queue::AQ_BUFFER_SIZE, "aqb");
    let data = s.alloc(100, "data");
    s.w64(aqb + 8, data);
    s.w64(b + buf::DATA, ring);
    s.w32(b + buf::SIZE, 100);
    s.w64(b + buf::NEXTPOS, 10);
    s.w32(b + buf::CHUNK, 5);
    s.w32(b + buf::NEXTCHUNK, 20);
    s.w8(b + buf::PLAYING, 1);
    // No queue known: the enqueue only logs; the copy and the positions are what matter.
    audio_buffer_callback(&mut s, b, 0, aqb);
    assert_eq!((s.r32(b + buf::CHUNK), s.r32(b + buf::NEXTCHUNK)), (20, 0));
    assert_eq!((s.r64(b + buf::PLAYPOS), s.r64(b + buf::NEXTPOS), s.r32(aqb + 0x10)), (10, 30, 20));
    assert_eq!(s.bytes(data, 3), &[10, 11, 12]);
    // Position 0 without loop: the buffer is done.
    s.w64(b + buf::NEXTPOS, 0);
    audio_buffer_callback(&mut s, b, 0, aqb);
    assert_eq!(s.r8(b + buf::PLAYING), 0);
}

#[test]
fn pan_volume_and_multipliers() {
    let (mut s, ds, t) = setup();
    let w = wfx(&mut s, 1, 8000, 16);
    let d = desc(&mut s, 0, 8000, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d, t, 0);
    let b = s.r64(t);
    assert_eq!(IDirectSoundBufferMac::set_pan(&mut s, b, -2500), DS_OK);
    assert_eq!((s.rf32(b + buf::MULT_L), s.rf32(b + buf::MULT_R)), (1.0, 0.75));
    IDirectSoundBufferMac::set_pan(&mut s, b, 5000);
    assert_eq!((s.rf32(b + buf::MULT_L), s.rf32(b + buf::MULT_R)), (0.5, 1.0));
    IDirectSoundBufferMac::get_pan(&mut s, b, t);
    assert_eq!(s.ri32(t), 5000);
    assert_eq!(IDirectSoundBufferMac::volume_gain(-10000), 0.0);
    assert_eq!(IDirectSoundBufferMac::volume_gain(-99), 1.0);
    assert_eq!(IDirectSoundBufferMac::volume_gain(-100), 0.8912509383736036f64.to_f32_lossy());
    assert_eq!(
        IDirectSoundBufferMac::volume_gain(-250),
        ((f64::from(0.891_250_97_f32) * 0.8912509383736036).to_f32_lossy())
    );
    IDirectSoundBufferMac::set_volume(&mut s, b, -100);
    IDirectSoundBufferMac::get_volume(&mut s, b, t);
    assert_eq!(s.ri32(t), -100);
    IDirectSoundBufferMac::get_frequency(&mut s, b, t);
    assert_eq!(s.r32(t), 8000);
    // With a queue the final values reach it: pan / 10000, gain x gAmbientVolumeLimit.
    IDirectSoundBufferMac::play(&mut s, b, 0, 0, 0);
    let q = s.r64(b + buf::QUEUE);
    s.wf32(AMBIENT_VOLUME_LIMIT, 0.5);
    IDirectSoundBufferMac::mac_set_pan_volume_multipliers(&mut s, b, 0.4, 0.3, 0.2);
    assert_eq!((s.rf32(b + buf::MULT_L), s.rf32(b + buf::MULT_R), s.rf32(b + buf::MULT_VOL)), (0.4, 0.3, 0.2));
    let x = &s.aq.queues[&q];
    assert_eq!((x.pan, x.volume), (0.5, (0.8912509383736036f64.to_f32_lossy()) * 0.5));
    for r in [
        IDirectSoundBufferMac::set_frequency(&mut s, b, 1),
        IDirectSoundBufferMac::restore(&mut s, b),
        IDirectSoundBufferMac::set_fx(&mut s, b, 0, 0, 0),
        IDirectSoundBufferMac::acquire_resources(&mut s, b, 0, 0, 0),
        IDirectSoundBufferMac::get_object_in_path(&mut s, b, 0, 0, 0, 0),
        IDirectSoundBufferMac::initialize(&mut s, b, 0, 0),
    ] {
        assert_eq!(r, DS_OK);
    }
    assert_eq!(IDirectSoundBufferMac::mac_get_direct_sound(&mut s, b), ds);
}

#[test]
fn format_caps_and_sample_rate_adjust() {
    let (mut s, ds, t) = setup();
    let w = wfx(&mut s, 2, 11025, 16);
    let d = desc(&mut s, 0, 4000, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d, t, 0);
    let b = s.r64(t);
    assert_eq!(
        (s.r32(b + 0x68), s.r32(b + 0x74), s.r32(b + 0x78), f64::from_bits(s.r64(b + 0x58))),
        (4, 2, 16, 11025.0)
    );
    let c = s.alloc(0x14, "c");
    IDirectSoundBufferMac::get_caps(&mut s, b, c);
    assert_eq!((s.r32(c), s.r32(c + 8)), (20, 4000));
    assert_eq!(IDirectSoundBufferMac::get_caps(&mut s, b, 0), DSERR_INVALIDPARAM);
    let w2 = wfx(&mut s, 1, 44100, 8);
    IDirectSoundBufferMac::set_format(&mut s, b, w2);
    let o = s.alloc(18, "o");
    assert_eq!(IDirectSoundBufferMac::get_format(&mut s, b, o, 17, 0), DSERR_INVALIDPARAM);
    assert_eq!(IDirectSoundBufferMac::get_format(&mut s, b, o, 18, 0), DS_OK);
    assert_eq!(s.r32(o + 4), 44100);
    // f28 still equals f2c: MacAdjustSampleRate keeps the old queue format.
    IDirectSoundBufferMac::mac_adjust_sample_rate(&mut s, b);
    assert_eq!(s.r32(b + buf::FREQ), 11025);
    // Different from both: rebuilt.
    s.w32(b + buf::FREQ2, 1);
    IDirectSoundBufferMac::mac_adjust_sample_rate(&mut s, b);
    assert_eq!((s.r32(b + buf::FREQ), s.r32(b + buf::CHUNK)), (44100, 22000));
}

#[test]
fn destroying_the_direct_sound_disposes_the_bank() {
    let (mut s, ds, t) = setup();
    let w = wfx(&mut s, 1, 8000, 16);
    let d = desc(&mut s, 0, 8000, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d, t, 0);
    let b = s.r64(t);
    IDirectSoundBufferMac::play(&mut s, b, 0, 0, 1);
    let q = s.r64(b + buf::QUEUE);
    IDirectSoundBufferMac::release(&mut s, b);
    assert_eq!(IDirectSoundMac::release(&mut s, ds), 0);
    assert!(!s.aq.queues.contains_key(&q));
    assert_eq!(s.r64(AUDIO_QUEUE_BANK), q, "the slot keeps the stale reference (original)");
    let log = s.aq.log.take().unwrap();
    assert!(log.last().unwrap().starts_with("AudioQueueDispose q0"));
}

#[test]
fn low_sample_rates_keep_a_nonzero_chunk() {
    let (mut s, ds, t) = setup();
    let w = wfx(&mut s, 1, 500, 8);
    let d = desc(&mut s, 0, 100, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d, t, 0);
    let b = s.r64(t);
    assert_ne!(s.r32(b + buf::CHUNK), 0);
    assert_eq!(IDirectSoundBufferMac::play(&mut s, b, 0, 0, 0), DS_OK);
    assert_ne!(s.r32(b + buf::CHUNK), 0);
}

#[test]
fn play_position_at_or_past_the_end_copies_nothing() {
    let (mut s, ds, t) = setup();
    let w = wfx(&mut s, 1, 2000, 8);
    let d = desc(&mut s, 0, 1500, w);
    IDirectSoundMac::create_sound_buffer(&mut s, ds, d, t, 0);
    let b = s.r64(t);
    assert_eq!(IDirectSoundBufferMac::play(&mut s, b, 0, 0, 0), DS_OK);
    let q = s.r64(b + buf::QUEUE);
    // Move the next position far past the 1500-byte ring, then let the callback run.
    s.w64(b + buf::NEXTPOS, 4000);
    let mut v = Vec::new();
    while audio_queue::pull(&mut s, q, &mut v) {
        v.clear();
    }
    assert_eq!(s.r8(b + buf::PLAYING), 0);
}
