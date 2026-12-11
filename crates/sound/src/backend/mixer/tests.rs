use super::*;

fn ramp(frames: usize) -> Arc<PcmData> {
    let bytes: Vec<u8> = (0..frames).flat_map(|i| ((i.trunc::<i16>()) * 100).to_le_bytes()).collect();
    Arc::new(PcmData::from_pcm_bytes(1, 16, 100, &bytes))
}

#[test]
fn stop_keeps_position_and_end_rewinds() {
    let m = Mixer::new();
    let id = m.create_voice(ramp(10));
    m.play(id);
    let mut out = vec![0.0f32; 8];
    m.render(&mut out, 2, 100); // 4 frames
    assert_eq!(m.position(id), 4.0);
    m.stop(id);
    m.render(&mut out, 2, 100);
    assert_eq!(m.position(id), 4.0);
    m.play(id);
    let mut out = vec![0.0f32; 40];
    m.render(&mut out, 2, 100);
    assert!(!m.is_playing(id));
    assert_eq!(m.position(id), 0.0);
}

#[test]
fn callback_voice_pulls_chunks_in_order_and_starves_to_silence() {
    let m = Mixer::new();
    let calls = Arc::new(AtomicU32::new(0));
    let c2 = calls.clone();
    // Mono at the output rate: each chunk is 3 frames 1000, 2000, 3000 (+ 10000 per call).
    let id = m.create_callback_voice(
        1,
        100.0,
        Box::new(move |out: &mut Vec<i16>| {
            let n = c2.fetch_add(1, Ordering::SeqCst).trunc::<i16>();
            if n >= 2 {
                return false;
            }
            out.extend([1000 + n * 10000, 2000 + n * 10000, 3000 + n * 10000]);
            true
        }),
    );
    let mut out = vec![0.0f32; 8];
    m.render(&mut out, 2, 100);
    assert_eq!(calls.load(Ordering::SeqCst), 0, "a stopped callback voice is never pulled");
    assert!(out.iter().all(|&s| s == 0.0));
    assert!(m.play(id) && m.is_playing(id));
    m.set_volume(id, 0.5);
    m.set_pan(id, 0.5);
    assert_eq!(m.volume_pan(id), Some((0.5, 0.5)));
    let mut out = vec![0.0f32; 16]; // 8 stereo frames: 6 from two chunks, then starved
    m.render(&mut out, 2, 100);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let k = 0.5 / 32768.0;
    let expect = [1000.0, 2000.0, 3000.0, 11000.0, 12000.0, 13000.0];
    for (f, e) in expect.iter().enumerate() {
        assert_eq!(out[f * 2], e * k * 0.5, "left of frame {f}");
        assert_eq!(out[f * 2 + 1], e * k, "right of frame {f}");
    }
    assert!(out[12..].iter().all(|&s| s == 0.0), "starved: silence");
    m.stop(id);
    assert!(!m.is_playing(id));
    assert_eq!(m.voice_count(), 1);
    m.release(id);
    assert_eq!(m.voice_count(), 0);
    assert_eq!(m.volume_pan(id), None);
}

#[test]
fn callback_voice_resamples_and_its_fill_may_take_a_lock_the_controls_hold() {
    // The fill closure takes a lock another thread holds while it calls set_volume: the
    // controls never wait for the render, so this cannot deadlock.
    let m = Mixer::new();
    let lib = Arc::new(Mutex::new(0u32));
    let l2 = lib.clone();
    let id = m.create_callback_voice(
        2,
        50.0,
        Box::new(move |out: &mut Vec<i16>| {
            *l2.lock().unwrap() += 1;
            out.extend([0, 0, 3276, 3276]);
            true
        }),
    );
    m.play(id);
    let g = lib.lock().unwrap();
    let m2 = m.clone();
    let t = std::thread::spawn(move || {
        let mut out = vec![0.0f32; 8];
        m2.render(&mut out, 2, 100);
        out
    });
    std::thread::sleep(std::time::Duration::from_millis(50));
    m.set_volume(id, 1.0); // would deadlock if it waited for the render
    drop(g);
    let out = t.join().unwrap();
    // Half rate: frames at positions 0, 0.5, 1 (clamped to the last frame), then a new chunk.
    let one = 3276.0 / 32768.0;
    assert_eq!(out[0], 0.0);
    assert_eq!(out[2], one * 0.5);
    assert_eq!(out[4], one);
    assert_eq!(out[6], one);
    assert!(*lib.lock().unwrap() >= 1);
}

#[test]
fn infinite_loop_keeps_playing() {
    let m = Mixer::new();
    let id = m.create_voice(ramp(10));
    m.set_loops(id, -1);
    m.play(id);
    let mut out = vec![0.0f32; 200];
    m.render(&mut out, 2, 100);
    assert!(m.is_playing(id));
}

#[test]
fn zero_channel_pcm_renders_without_dividing_by_zero() {
    let m = Mixer::new();
    let id = m.create_voice(Arc::new(PcmData::new(0, 100, vec![100, 200, 300, 400])));
    m.play(id);
    let mut out = vec![0.0f32; 8];
    m.render(&mut out, 2, 100);
    assert!(out.iter().all(|s| s.is_finite()));
}

#[test]
fn loop_wrap_far_past_the_end_stays_in_bounds() {
    let m = Mixer::new();
    let id = m.create_voice(ramp(4));
    m.set_loops(id, -1);
    m.play(id);
    // A huge step (rate ratio) lands several loop lengths past the end in one frame.
    let mut out = vec![0.0f32; 64];
    m.render(&mut out, 2, 10);
    assert!(m.is_playing(id));
    assert!(out.iter().all(|s| s.is_finite()));
}

#[test]
fn poisoned_mixer_lock_does_not_panic_the_callback() {
    let m = Mixer::new();
    let id = m.create_voice(ramp(10));
    let m2 = m.clone();
    let _ = std::thread::spawn(move || {
        let _g = m2.inner.lock().unwrap();
        panic!("poison the mixer lock");
    })
    .join();
    m.play(id);
    let mut out = vec![0.0f32; 8];
    m.render(&mut out, 2, 100);
    assert!(m.is_playing(id));
}
