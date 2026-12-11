use super::*;

fn asbd(s: &mut Snd, rate: f64, ch: u32, bits: u32) -> SndPtr {
    let a = s.alloc(40, "asbd");
    s.w64(a, rate.to_bits());
    s.w32(a + 8, 0x6c70636d);
    s.w32(a + 12, 12);
    s.w32(a + 16, ch * bits / 8);
    s.w32(a + 20, 1);
    s.w32(a + 24, ch * bits / 8);
    s.w32(a + 28, ch);
    s.w32(a + 32, bits);
    a
}

#[test]
fn queue_calls_are_logged_and_buffers_live_in_mem() {
    let mut s = Snd::new();
    s.aq.log = Some(Vec::new());
    let a = asbd(&mut s, 22050.0, 2, 16);
    let out = s.alloc(16, "out");
    assert_eq!(new_output(&mut s, a, AUDIO_BUFFER_CALLBACK, 0x1234, out), 0);
    let q = s.r64(out);
    assert_eq!(s.aq.queues[&q].format.channels_per_frame, 2);
    assert_eq!(set_property(&mut s, q, 0x715f7470, 1, 4), 0);
    let (r, b) = allocate_buffer(&mut s, q, 8);
    assert_eq!(r, 0);
    assert_eq!((s.r32(b), s.r32(b + 0x10)), (8, 0));
    let d = s.r64(b + 8);
    s.write_bytes(d, &[1, 0, 2, 0]);
    s.w32(b + 0x10, 4);
    enqueue_buffer(&mut s, q, b);
    start(&mut s, q);
    set_parameter(&mut s, q, PARAM_PAN, -0.5);
    set_parameter(&mut s, q, PARAM_VOLUME, 0.25);
    assert_eq!((s.aq.queues[&q].volume, s.aq.queues[&q].pan), (0.25, -0.5));
    dispose(&mut s, q, true);
    assert!(s.aq.queues.is_empty());
    let log = s.aq.log.take().unwrap();
    assert_eq!(
        log[0],
        format!(
            "AudioQueueNewOutput q0 rate=22050.0 id=6c70636d flags=12 bpp=4 fpp=1 bpf=4 ch=2 bits=16 cb={AUDIO_BUFFER_CALLBACK:#x}"
        )
    );
    assert_eq!(log[1], "AudioQueueSetProperty q0 id=715f7470 size=4 v=1");
    assert_eq!(log[2], "AudioQueueAllocateBuffer q0 b0 size=8");
    assert_eq!(log[3], format!("AudioQueueEnqueueBuffer q0 b0 bytes=4 fnv={:016x}", fnv1a(&[1, 0, 2, 0])));
    assert_eq!(
        &log[4..],
        [
            "AudioQueueStart q0",
            "AudioQueueSetParameter q0 id=13 v=bf000000",
            "AudioQueueSetParameter q0 id=1 v=3e800000",
            "AudioQueueDispose q0 immediate=1"
        ]
    );
}

#[test]
fn pull_plays_in_order_and_needs_start() {
    let mut s = Snd::new();
    let a = asbd(&mut s, 100.0, 1, 8);
    let out = s.alloc(16, "out");
    // user 0: AudioBufferCallback returns at once (never re-enqueues).
    new_output(&mut s, a, AUDIO_BUFFER_CALLBACK, 0, out);
    let q = s.r64(out);
    for (i, bytes) in [[0x80u8, 0x7f], [0x01, 0xff]].iter().enumerate() {
        let (_, b) = allocate_buffer(&mut s, q, 2);
        let d = s.r64(b + 8);
        s.write_bytes(d, bytes);
        s.w32(b + 0x10, 2);
        enqueue_buffer(&mut s, q, b);
        assert_eq!(s.aq.buffers[&b], i);
    }
    let mut v = Vec::new();
    assert!(!pull(&mut s, q, &mut v), "not started");
    start(&mut s, q);
    assert!(pull(&mut s, q, &mut v));
    assert_eq!(v, [-128 << 8, 127 << 8], "8-bit read as signed (the ASBD flags)");
    v.clear();
    assert!(pull(&mut s, q, &mut v));
    assert_eq!(v, [1 << 8, -1 << 8]);
    assert!(!pull(&mut s, q, &mut v), "starved");
    assert!(!pull(&mut s, 0x99, &mut v), "unknown queue");
}

#[test]
fn sink_voice_follows_start_parameters_and_dispose() {
    let mut s = Snd::new();
    let mixer = sound::backend::Mixer::new();
    s.aq.sink = Some(Sink {
        mixer: mixer.clone(),
        pull: Arc::new(|_, out| {
            out.extend([16384i16, 16384]);
            true
        }),
    });
    let a = asbd(&mut s, 50.0, 2, 16);
    let out = s.alloc(8, "out");
    new_output(&mut s, a, AUDIO_BUFFER_CALLBACK, 0, out);
    let q = s.r64(out);
    let v = s.aq.queues[&q].voice.unwrap();
    assert!(!mixer.is_playing(v));
    start(&mut s, q);
    assert!(mixer.is_playing(v));
    set_parameter(&mut s, q, PARAM_VOLUME, 0.5);
    set_parameter(&mut s, q, PARAM_PAN, 1.0);
    assert_eq!(mixer.volume_pan(v), Some((0.5, 1.0)));
    let mut buf = vec![0f32; 4];
    mixer.render(&mut buf, 2, 100);
    assert_eq!(buf, [0.0, 0.25, 0.0, 0.25]);
    dispose(&mut s, q, true);
    assert_eq!(mixer.voice_count(), 0);
}

#[test]
fn decode_formats() {
    let f = |bits| Asbd { bits_per_channel: bits, ..Default::default() };
    let mut v = Vec::new();
    decode_lpcm(&[0x34, 0x12, 0xff, 0xff], &f(16), &mut v);
    decode_lpcm(&[0, 0x34, 0x12], &f(24), &mut v);
    decode_lpcm(&[0, 0, 0x34, 0x12], &f(32), &mut v);
    assert_eq!(v, [0x1234, -1, 0x1234, 0x1234]);
}

#[test]
fn zero_byte_buffer_is_not_a_playable_chunk() {
    let mut s = Snd::new();
    let a = asbd(&mut s, 100.0, 1, 8);
    let out = s.alloc(16, "out");
    new_output(&mut s, a, AUDIO_BUFFER_CALLBACK, 0, out);
    let q = s.r64(out);
    let (_, b) = allocate_buffer(&mut s, q, 2);
    s.w32(b + 0x10, 0);
    enqueue_buffer(&mut s, q, b);
    start(&mut s, q);
    let mut v = Vec::new();
    assert!(!pull(&mut s, q, &mut v), "an empty buffer must not report a chunk");
    assert!(v.is_empty());
}
