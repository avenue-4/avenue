use super::*;
use std::sync::mpsc;
use std::time::Duration;

/// Runs `f` on a thread and fails (instead of hanging the suite) when it does not finish in time.
fn bounded(f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(5)).expect("render did not terminate");
}

#[test]
fn fill_returning_true_without_samples_terminates() {
    bounded(|| {
        let m = Mixer::new();
        let calls = Arc::new(AtomicU32::new(0));
        let c = calls.clone();
        let id = m.create_callback_voice(
            2,
            100.0,
            Box::new(move |_out: &mut Vec<i16>| {
                c.fetch_add(1, Ordering::SeqCst);
                true
            }),
        );
        m.play(id);
        let mut out = vec![0.0f32; 16];
        m.render(&mut out, 2, 100);
        assert!(out.iter().all(|&s| s == 0.0));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "asked once, then silence until the next render");
        m.render(&mut out, 2, 100);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    });
}

#[test]
fn partial_frame_chunk_counts_as_empty() {
    bounded(|| {
        let m = Mixer::new();
        // Stereo voice whose fill yields one stray sample: not even one whole frame.
        let id = m.create_callback_voice(
            2,
            100.0,
            Box::new(|out: &mut Vec<i16>| {
                out.push(5);
                true
            }),
        );
        m.play(id);
        let mut out = vec![0.0f32; 8];
        m.render(&mut out, 2, 100);
        assert!(out.iter().all(|&s| s == 0.0));
    });
}

#[test]
fn zero_output_channels_is_a_safe_no_op() {
    bounded(|| {
        let m = Mixer::new();
        let id = m.create_callback_voice(
            1,
            100.0,
            Box::new(|out: &mut Vec<i16>| {
                out.push(1000);
                true
            }),
        );
        m.play(id);
        m.create_voice(Arc::new(PcmData::from_pcm_bytes(1, 16, 100, &[0, 1, 0, 2])));
        // The mixer clamps a zero channel count to mono; neither call may panic or hang.
        m.render(&mut vec![0.0f32; 8], 0, 100);
        m.render(&mut [], 2, 100);
        let mut out = vec![0.0f32; 8];
        let v = m.inner.lock().unwrap().callbacks.values().next().unwrap().clone();
        v.render(&mut out, 0, 100);
        assert!(out.iter().all(|&s| s == 0.0));
    });
}

#[test]
fn one_frame_looping_chunk_resampled_up_is_clean() {
    bounded(|| {
        let m = Mixer::new();
        // One frame per chunk at 10 Hz, rendered at 1000 Hz: heavy upsampling of a 1-frame chunk.
        let id = m.create_callback_voice(
            1,
            10.0,
            Box::new(|out: &mut Vec<i16>| {
                out.push(16384);
                true
            }),
        );
        m.play(id);
        let mut out = vec![0.0f32; 500];
        m.render(&mut out, 1, 1000);
        assert!(out.iter().all(|s| s.is_finite() && (*s - 0.5).abs() < 1e-6), "{:?}", &out[..4]);
    });
}

#[test]
fn panicking_fill_does_not_poison_the_mixer() {
    bounded(|| {
        let m = Mixer::new();
        let n = Arc::new(AtomicU32::new(0));
        let n2 = n.clone();
        let id = m.create_callback_voice(
            1,
            100.0,
            Box::new(move |out: &mut Vec<i16>| {
                if n2.fetch_add(1, Ordering::SeqCst) == 0 {
                    panic!("fill failed");
                }
                out.extend([16384, 16384]);
                true
            }),
        );
        m.play(id);
        let mut out = vec![0.0f32; 4];
        m.render(&mut out, 1, 100);
        assert!(out.iter().all(|&s| s == 0.0), "the failed pull is silence");
        let mut out = vec![0.0f32; 2];
        m.render(&mut out, 1, 100);
        assert!(out[0] > 0.4, "the next render recovers: {out:?}");
        m.stop(id);
        m.release(id);
    });
}
