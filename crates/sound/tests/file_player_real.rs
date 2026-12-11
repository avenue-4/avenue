//! Snd in file mode (`SetSoundFile` → `CQTRemotePlayer`, the Mac's
//! AVAudioPlayer-on-a-URL path used by the radio) on a real radio MP3.

use framework::cast::*;
use sound::interfaces::*;
use sound::mac::snd::Snd;
use sound::{backend, testdata};

#[test]
fn radio_mp3_plays_through_the_file_player() {
    let Some(dir) = testdata::game_file("Radio/Stations/Region/Music") else {
        testdata::skip("radio music");
        return;
    };
    let mut mp3s: Vec<_> =
        std::fs::read_dir(&dir).unwrap().filter_map(std::result::Result::ok).map(|e| e.path()).collect();
    mp3s.sort();
    let path = mp3s.iter().find(|p| p.extension().is_some_and(|e| e == "mp3")).unwrap();
    // Decoder: the whole file.
    let data = backend::decode::decode_file(path).expect("decodes");
    let frames = data.frames();
    let secs = frames.to_f64_lossy() / f64::from(data.rate);
    eprintln!("{}: {} ch, {} Hz, {frames} frames ({secs:.1} s)", path.display(), data.channels, data.rate);
    assert!(secs > 30.0, "a whole song");
    // Player: file mode reports the real player state (not sticky).
    let snd = Snd::new();
    assert!(snd.set_sound_file(path.to_str().unwrap(), 0));
    assert!(snd.play(1024, false, 1));
    let voice = snd.voice().unwrap();
    assert!(snd.is_playing());
    snd.stop();
    assert!(!snd.is_playing(), "CQTRemotePlayer::IsPlaying is [player isPlaying]");
    assert!(!backend::mixer().is_playing(voice));
    // A missing file fails like initWithContentsOfURL: returning nil.
    let bad = Snd::new();
    bad.set_sound_file("/nonexistent/x.mp3", 0);
    assert!(!bad.play(1024, false, 1));
}

#[test]
fn file_voices_stream_with_bounded_memory() {
    use std::sync::atomic::Ordering;
    let Some(dir) = testdata::game_file("Radio/Stations/Mayor/Music") else {
        testdata::skip("radio music");
        return;
    };
    let mut mp3s: Vec<_> =
        std::fs::read_dir(&dir).unwrap().filter_map(std::result::Result::ok).map(|e| e.path()).collect();
    mp3s.sort();
    let path = mp3s.iter().find(|p| p.extension().is_some_and(|e| e == "mp3")).unwrap();
    let data = backend::decode::open_file(path).expect("opens");
    let rate = data.rate as usize;
    let mixer = backend::Mixer::new();
    let voice = mixer.create_voice(data.clone());
    mixer.play(voice);
    let mut out = vec![0.0f32; 2 * 4096];
    let start = std::time::Instant::now();
    let mut max_held = 0;
    // 30 s of audio at the file's own rate (no resampling).
    while (mixer.position(voice).trunc_sat::<usize>()) < 30 * rate {
        out.fill(0.0);
        mixer.render(&mut out, 2, data.rate);
        max_held = max_held.max(data.frames());
        assert!(start.elapsed().as_secs() < 60, "decoder too slow");
        if (mixer.position(voice).trunc_sat::<usize>()) < 30 * rate {
            std::thread::yield_now();
        }
    }
    let base = data.base.load(Ordering::Acquire);
    eprintln!(
        "after 30 s: base frame {base}, at most {max_held} frames held ({:.1} s)",
        max_held.to_f64_lossy() / rate.to_f64_lossy()
    );
    assert!(base > 20 * rate, "played frames are dropped");
    assert!(max_held <= 11 * rate, "about 8 s ahead + 2 s behind");
    // Rewinding to the start (as AVAudioPlayer does at the end) restarts the decoder.
    mixer.release(voice);
    let voice = mixer.create_voice(data.clone());
    mixer.play(voice);
    let t = std::time::Instant::now();
    while (mixer.position(voice).trunc_sat::<usize>()) < rate && t.elapsed().as_secs() < 20 {
        out.fill(0.0);
        mixer.render(&mut out, 2, data.rate);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(mixer.position(voice).trunc_sat::<usize>() >= rate, "plays again from 0 after a restart");
    assert_eq!(data.base.load(Ordering::Acquire), 0);
}
