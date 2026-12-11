//! Edge cases of the software mixer that stands in for `AVAudioPlayer` (empty and degenerate
//! buffers, clipping, loops, resampling, streaming starvation, control clamping), the pan law and
//! perceptual volume taper, the `CPCMPlayer` 3D gain-to-pan/volume mapping, and the 3D distance
//! helpers (`DirectSound3D` rolloff, vector maths).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use framework::cast::*;

use sound::backend::mixer::pan_gains;
use sound::backend::{self, Mixer, PcmData};
use sound::mac::pcm_player::{CPCMPlayer, perceptual_gain};
use sound::mac::snd::{PAN_CENTRE_GAIN, rolloff_attenuation, v3};

const ONE: f32 = 1.0 / 32768.0;

/// A mono 16-bit voice whose frame `i` is `i * 100`, at `rate` Hz.
fn ramp(frames: usize, rate: u32) -> Arc<PcmData> {
    let samples = (0..frames).map(|i| i16::try_from(i * 100).unwrap()).collect();
    Arc::new(PcmData::new(1, rate, samples))
}

fn constant(channels: u16, value: i16, frames: usize) -> Arc<PcmData> {
    Arc::new(PcmData::new(channels, 100, vec![value; frames * channels as usize]))
}

/// Left channel of an interleaved stereo buffer.
fn left(out: &[f32]) -> Vec<f32> {
    out.iter().step_by(2).copied().collect()
}

// -- mixer -----------------------------------------------------------------------------------

/// Rendering into an empty buffer, or with no playing voice, touches nothing.
#[test]
fn rendering_nothing_changes_nothing() {
    let m = Mixer::new();
    let id = m.create_voice(ramp(10, 100));
    m.play(id);
    m.render(&mut [], 2, 100);
    assert_eq!(m.position(id), 0.0);
    assert!(m.is_playing(id));
    // A voice that was never played contributes nothing and does not move.
    let idle = m.create_voice(constant(1, 20000, 10));
    m.stop(id);
    let mut out = vec![0.0f32; 8];
    m.render(&mut out, 2, 100);
    assert!(out.iter().all(|&s| s == 0.0));
    assert_eq!(m.position(idle), 0.0);
    assert_eq!(m.playing_count(), 0);
}

/// Zero output channels are treated as one (mono): each frame gets the mean of left and right.
#[test]
fn zero_output_channels_mix_as_mono() {
    let m = Mixer::new();
    let id = m.create_voice(constant(1, 16384, 8));
    m.play(id);
    let mut out = vec![0.0f32; 4];
    m.render(&mut out, 0, 100);
    assert!(out.iter().all(|&s| s == 0.5), "{out:?}");
    assert_eq!(m.position(id), 4.0);
}

/// The sum of the voices is clamped to -1..1, and so is anything already in the buffer.
#[test]
fn the_mix_is_clamped_to_the_unit_range() {
    let m = Mixer::new();
    for v in [i16::MAX, i16::MAX, i16::MAX] {
        let id = m.create_voice(constant(2, v, 4));
        m.play(id);
    }
    let low = m.create_voice(constant(1, i16::MIN, 4));
    m.set_pan(low, -1.0); // left only
    m.play(low);
    let mut out = vec![0.0f32; 8];
    m.render(&mut out, 2, 100);
    // Left: 3 · 0.99997 − 1 ≈ 2 → 1; right: 3 · 0.99997 → 1.
    assert!(out.iter().all(|&s| s == 1.0), "{out:?}");

    let m = Mixer::new();
    let mut out = vec![5.0f32, -5.0, 0.25, f32::INFINITY, f32::NEG_INFINITY, -0.5];
    m.render(&mut out, 2, 100);
    assert_eq!(out, vec![1.0, -1.0, 0.25, 1.0, -1.0, -0.5]);
}

/// Full-scale negative samples reach exactly -1.
#[test]
fn full_scale_negative_reaches_minus_one() {
    let m = Mixer::new();
    let id = m.create_voice(constant(1, i16::MIN, 4));
    m.play(id);
    let mut out = vec![0.0f32; 8];
    m.render(&mut out, 2, 100);
    assert!(out.iter().all(|&s| s == -1.0));
}

/// A finite loop count plays the sound that many extra times, then stops and rewinds.
#[test]
fn finite_loops_play_n_more_times() {
    let m = Mixer::new();
    let id = m.create_voice(ramp(4, 100));
    m.set_loops(id, 2);
    m.play(id);
    let mut out = vec![0.0f32; 2 * 20];
    m.render(&mut out, 2, 100);
    let l = left(&out);
    for (f, &s) in l.iter().enumerate() {
        let want = if f < 12 { (f % 4).to_f32_lossy() * 100.0 * ONE } else { 0.0 };
        assert_eq!(s, want, "frame {f}");
    }
    assert!(!m.is_playing(id));
    assert_eq!(m.position(id), 0.0);
}

/// A trailing partial frame (odd sample count in stereo) is never read.
#[test]
fn a_partial_stereo_frame_is_ignored() {
    let m = Mixer::new();
    let pcm = Arc::new(PcmData::new(2, 100, vec![1000, 2000, 3000, 4000, 5000]));
    assert_eq!(pcm.frames(), 2);
    let id = m.create_voice(pcm);
    m.play(id);
    let mut out = vec![0.0f32; 2 * 4];
    m.render(&mut out, 2, 100);
    assert_eq!(out, vec![1000.0 * ONE, 2000.0 * ONE, 3000.0 * ONE, 4000.0 * ONE, 0.0, 0.0, 0.0, 0.0]);
    assert!(!m.is_playing(id));
}

/// Up-sampling interpolates linearly and holds the last frame; down-sampling skips frames.
#[test]
fn resampling_interpolates_and_skips() {
    let m = Mixer::new();
    let up = m.create_voice(ramp(4, 50));
    m.play(up);
    let mut out = vec![0.0f32; 2 * 8];
    m.render(&mut out, 2, 100);
    let want: Vec<f32> = [0.0, 50.0, 100.0, 150.0, 200.0, 250.0, 300.0, 300.0].iter().map(|v| v * ONE).collect();
    assert_eq!(left(&out), want);

    let m = Mixer::new();
    let down = m.create_voice(ramp(8, 200));
    m.play(down);
    let mut out = vec![0.0f32; 2 * 4];
    m.render(&mut out, 2, 100);
    let want: Vec<f32> = [0.0, 200.0, 400.0, 600.0].iter().map(|v| v * ONE).collect();
    assert_eq!(left(&out), want);
    assert_eq!(m.position(down), 8.0);
    // The end is noticed on the next frame.
    m.render(&mut out, 2, 100);
    assert!(!m.is_playing(down));
}

/// An empty, complete buffer stops at once; an empty stream still being decoded waits.
#[test]
fn empty_buffers_stop_but_starving_streams_wait() {
    let m = Mixer::new();
    let empty = m.create_voice(Arc::new(PcmData::new(1, 100, Vec::new())));
    m.play(empty);
    let mut out = vec![0.0f32; 8];
    m.render(&mut out, 2, 100);
    assert!(!m.is_playing(empty));

    let pcm = Arc::new(PcmData::streamed(1, 100));
    let id = m.create_voice(pcm.clone());
    m.play(id);
    m.render(&mut out, 2, 100);
    assert!(m.is_playing(id), "waits for the decoder");
    assert!(out.iter().all(|&s| s == 0.0));
    pcm.samples.write().unwrap().extend([3000i16, 3000]);
    pcm.complete.store(true, Ordering::Release);
    m.render(&mut out, 2, 100);
    assert_eq!(left(&out), vec![3000.0 * ONE, 3000.0 * ONE, 0.0, 0.0]);
    assert!(!m.is_playing(id));
}

/// Volume and pan are clamped like `AVAudioPlayer`'s, NaN becoming silence and centre; unknown
/// voice ids are ignored everywhere.
#[test]
fn controls_clamp_and_unknown_ids_are_ignored() {
    let m = Mixer::new();
    let id = m.create_voice(ramp(4, 100));
    for (vol, want) in [(2.0f32, 1.0f32), (-1.0, 0.0), (f32::NAN, 0.0), (f32::INFINITY, 1.0), (0.3, 0.3)] {
        m.set_volume(id, vol);
        assert_eq!(m.volume_pan(id).unwrap().0, want, "volume {vol}");
    }
    for (pan, want) in [(5.0f32, 1.0f32), (-5.0, -1.0), (f32::NAN, 0.0), (0.25, 0.25)] {
        m.set_pan(id, pan);
        assert_eq!(m.volume_pan(id).unwrap().1, want, "pan {pan}");
    }
    let ghost = u64::MAX;
    assert!(!m.play(ghost));
    m.stop(ghost);
    m.set_volume(ghost, 1.0);
    m.set_pan(ghost, 1.0);
    m.set_loops(ghost, -1);
    assert!(!m.is_playing(ghost));
    assert_eq!(m.position(ghost), 0.0);
    assert!(m.volume_pan(ghost).is_none());
    assert_eq!(m.voice_count(), 1);
    m.release(id);
    m.release(id);
    assert_eq!(m.voice_count(), 0);
}

/// Hard pans silence the opposite channel of a mono voice; half a pan halves it.
#[test]
fn pan_moves_a_mono_voice_between_channels() {
    for (pan, l, r) in [(-1.0f32, 1.0f32, 0.0f32), (1.0, 0.0, 1.0), (0.5, 0.5, 1.0), (0.0, 1.0, 1.0)] {
        let m = Mixer::new();
        let id = m.create_voice(constant(1, 16384, 4));
        m.set_pan(id, pan);
        m.play(id);
        let mut out = vec![0.0f32; 2];
        m.render(&mut out, 2, 100);
        assert_eq!(out, vec![0.5 * l, 0.5 * r], "pan {pan}");
    }
}

/// Integer PCM conversion: 8-bit is unsigned, 24/32-bit keep the top 16 bits, other widths read
/// as 16-bit, and a trailing partial sample is dropped.
#[test]
fn pcm_bytes_convert_per_bit_width() {
    let s = |d: &PcmData| d.samples.read().unwrap().clone();
    assert_eq!(s(&PcmData::from_pcm_bytes(1, 8, 100, &[0, 128, 255])), vec![-32768, 0, 32512]);
    assert_eq!(s(&PcmData::from_pcm_bytes(1, 16, 100, &[0x34, 0x12, 0xFF])), vec![0x1234]);
    assert_eq!(s(&PcmData::from_pcm_bytes(1, 24, 100, &[0xAA, 0x34, 0x12, 0x01])), vec![0x1234]);
    assert_eq!(s(&PcmData::from_pcm_bytes(1, 32, 100, &[1, 2, 0x00, 0x80, 9])), vec![i16::MIN]);
    assert_eq!(s(&PcmData::from_pcm_bytes(1, 12, 100, &[0x01, 0x00])), vec![1]);
    let d = PcmData::new(0, 0, vec![1, 2, 3]);
    assert_eq!((d.channels, d.rate, d.frames()), (1, 1, 3));
}

// -- pan law and volume taper -------------------------------------------------------------------

/// Centre is unity on both sides, a side falls to `1 − |pan|`; out of range and NaN are safe.
#[test]
fn pan_gains_law() {
    assert_eq!(pan_gains(0.0), (1.0, 1.0));
    assert_eq!(pan_gains(-1.0), (1.0, 0.0));
    assert_eq!(pan_gains(1.0), (0.0, 1.0));
    assert_eq!(pan_gains(0.25), (0.75, 1.0));
    assert_eq!(pan_gains(-0.25), (1.0, 0.75));
    assert_eq!(pan_gains(9.0), (0.0, 1.0));
    assert_eq!(pan_gains(f32::NEG_INFINITY), (1.0, 0.0));
    assert_eq!(pan_gains(f32::NAN), (1.0, 1.0));
}

/// The taper is quadratic, monotonic and bounded to 0..1.
#[test]
fn perceptual_gain_is_monotonic_and_bounded() {
    let mut prev = -1.0f32;
    for k in 0u8..=100 {
        let g = perceptual_gain(f32::from(k) / 100.0);
        assert!(g >= prev && (0.0..=1.0).contains(&g), "{k}: {g}");
        prev = g;
    }
    assert_eq!(perceptual_gain(0.5), 0.25);
    assert_eq!(perceptual_gain(-3.0), 0.0);
    assert_eq!(perceptual_gain(f32::INFINITY), 1.0);
    assert_eq!(perceptual_gain(f32::NEG_INFINITY), 0.0);
}

// -- CPCMPlayer ---------------------------------------------------------------------------------

/// Formats `AVAudioPlayer` cannot read are refused and leave the player closed.
#[test]
fn pcm_player_refuses_unreadable_formats() {
    for (ch, bits, rate) in [(0u16, 16u16, 22050u32), (1, 12, 22050), (1, 0, 22050), (2, 16, 0)] {
        let mut p = CPCMPlayer::new();
        assert!(!p.open(ch, bits, rate, vec![0; 64]), "{ch} {bits} {rate}");
        assert!(!p.is_open());
        p.play(true);
        assert!(!p.is_playing());
        assert!(p.voice().is_none());
    }
}

/// In 3D the pan is `2·R/(L+R) − 1` and `(L+R)/1.25` (capped at 1) scales the volume; non-positive
/// or NaN sums mute and centre the voice.
#[test]
fn pcm_player_3d_gains_map_to_pan_and_volume() {
    let mut p = CPCMPlayer::new();
    p.set_is_3d(true);
    assert!(p.open(1, 16, 22050, vec![0; 64]));
    let cases: [(f32, f32, f32, f32); 7] = [
        (PAN_CENTRE_GAIN, PAN_CENTRE_GAIN, 1.0, 0.0),
        (1.0, 1.0, 1.0, 0.0),
        (0.25, 1.0, 1.0, 0.6),
        (0.1, 0.0, 0.08, -1.0),
        (-0.5, 0.5, 0.0, 0.0),
        (0.0, 0.0, 0.0, 0.0),
        (f32::NAN, 0.5, 0.0, 0.0),
    ];
    for (l, r, vol, pan) in cases {
        p.set_volumes(l, r);
        let (v, pn) = p.mixer_volume_pan().unwrap();
        assert!((v - vol).abs() < 1e-6 && (pn - pan).abs() < 1e-6, "({l}, {r}) → ({v}, {pn})");
    }
    // The stored 2D volume tapers the 3D volume too.
    p.set_volumes(PAN_CENTRE_GAIN, PAN_CENTRE_GAIN);
    p.set_volume(0.5);
    assert_eq!(p.mixer_volume_pan().unwrap(), (0.25, 0.0));
}

/// In 2D the balance is stored but never reaches the mixer.
#[test]
fn pcm_player_2d_balance_is_not_applied() {
    let mut p = CPCMPlayer::new();
    assert!(p.open(2, 16, 22050, vec![0; 64]));
    p.set_balance(-1.0);
    p.set_volumes(0.0, 1.0);
    assert_eq!(p.levels().3, -1.0);
    assert_eq!(p.mixer_volume_pan(), Some((1.0, 0.0)));
}

/// Close releases the mixer voice; a second close and a stop before play are harmless.
#[test]
fn pcm_player_close_releases_its_voice() {
    let mut p = CPCMPlayer::new();
    assert!(p.open(1, 8, 11025, vec![128; 32]));
    let v = p.voice().unwrap();
    p.stop();
    assert!(backend::mixer().volume_pan(v).is_some());
    p.close();
    p.close();
    assert!(p.voice().is_none());
    assert!(backend::mixer().volume_pan(v).is_none());
    assert_eq!(p.get_original_frequency(), 0);
}

// -- 3D distance helpers ----------------------------------------------------------------------

/// `DirectSound3D` rolloff: 1 inside the reference distance, monotonic beyond it, 0 for infinite
/// or NaN distances, and no rolloff for a non-positive factor or reference.
#[test]
fn rolloff_attenuation_edges() {
    assert_eq!(rolloff_attenuation(0.5, 1.0, 4.0), 1.0);
    assert_eq!(rolloff_attenuation(1.0, 1.0, 4.0), 1.0);
    assert_eq!(rolloff_attenuation(2.0, 1.0, 4.0), 0.2);
    assert_eq!(rolloff_attenuation(1e9, 1.0, -2.0), 1.0, "negative factor: no rolloff");
    assert_eq!(rolloff_attenuation(1e9, -1.0, 4.0), 1.0, "negative reference");
    assert_eq!(rolloff_attenuation(f32::INFINITY, 1.0, 4.0), 0.0);
    assert_eq!(rolloff_attenuation(f32::NAN, 1.0, 4.0), 0.0);
    assert_eq!(rolloff_attenuation(10.0, 1.0, f32::INFINITY), 0.0);
    let mut prev = 1.0f32;
    for k in 1u8..200 {
        let d = f32::from(k) * 0.5;
        let a = rolloff_attenuation(d, 2.0, 1.5);
        assert!(a <= prev && (0.0..=1.0).contains(&a), "d {d}: {a}");
        prev = a;
    }
}

/// The vector helpers follow the usual right-handed definitions.
#[test]
fn vector_helpers() {
    let x = [1.0f32, 0.0, 0.0];
    let y = [0.0f32, 1.0, 0.0];
    assert_eq!(v3::cross(x, y), [0.0, 0.0, 1.0]);
    assert_eq!(v3::cross(y, x), [0.0, 0.0, -1.0]);
    assert_eq!(v3::dot(x, y), 0.0);
    assert_eq!(v3::dot([1.0, 2.0, 3.0], [4.0, 5.0, 6.0]), 32.0);
    assert_eq!(v3::length([3.0, 4.0, 0.0]), 5.0);
    assert_eq!(v3::length([0.0; 3]), 0.0);
    assert_eq!(v3::scale([1.0, -2.0, 0.5], 2.0), [2.0, -4.0, 1.0]);
    assert_eq!(v3::add([1.0, 2.0, 3.0], [1.0, 1.0, 1.0]), [2.0, 3.0, 4.0]);
    assert_eq!(v3::sub([1.0, 2.0, 3.0], [1.0, 1.0, 1.0]), [0.0, 1.0, 2.0]);
}
