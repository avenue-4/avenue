//! Plays a PCM buffer through a [`crate::backend::Mixer`] voice, wrapping the samples in a 44-byte RIFF/WAVE header.
//! The playing flag is set by play and never cleared by stop, close, or when the sound ends.
//! In 2D mode only the volume is applied. The balance is stored but never applied, so 2D pan has no effect.
//! In 3D mode the pan is `2·R/(L+R) − 1` and the 2D volume is scaled by the distance attenuation `(L+R)/1.25` (capped at 1). L+R <= 0 or NaN mutes and centres the voice.
//! Frequency is stored only and never applied, so there is no pitch change.
//! The original frequency is never set (it stays 0), and close resets it to 0.

use std::sync::Arc;

use crate::backend::{self, PcmData};

#[derive(Debug)]
pub struct CPCMPlayer {
    /// +0: 3D mode (`SetIs3D`)
    is3d: bool,
    /// +1: loop flag of the last Play
    looped: bool,
    /// +2: set by Play, never cleared (see [`Self::is_playing`])
    started: bool,
    /// +4: volume (1.0)
    volume: f32,
    /// +8 / +c: 3D left/right gains (1.0)
    left: f32,
    right: f32,
    /// +10: balance (0.0), never applied
    balance: f32,
    /// +14: frequency
    frequency: u32,
    /// +18: original frequency (always 0)
    original_frequency: u32,
    /// +20: the `AVAudioPlayer` (mixer voice)
    voice: Option<u64>,
    /// The samples the voice plays (port plumbing for the decoded-sample cache).
    data: Option<Arc<PcmData>>,
}

impl Default for CPCMPlayer {
    fn default() -> Self {
        Self {
            is3d: false,
            looped: false,
            started: false,
            volume: 1.0,
            left: 1.0,
            right: 1.0,
            balance: 0.0,
            frequency: 0,
            original_frequency: 0,
            voice: None,
            data: None,
        }
    }
}

/// Quadratic taper from the linear 0..1 volume to the mixer gain
/// (0.5 → 0.25, about −12 dB), close to `DirectSound`'s logarithmic volume.
/// NaN and out-of-range input are clamped to 0..1. See
/// [`CPCMPlayer::update_volume_and_balance`].
pub fn perceptual_gain(volume: f32) -> f32 {
    let lin = if volume.is_nan() { 0.0 } else { volume.clamp(0.0, 1.0) };
    lin * lin
}

/// Float inequality test the -O0 code uses (`islessgreater || isunordered`).
fn differs(a: f32, b: f32) -> bool {
    a != b || a.is_nan() || b.is_nan()
}

impl CPCMPlayer {
    /// L + R for an unattenuated 3D sound: the pan law gives `0.625 ± 0.375·side` per side.
    pub const PAN_GAIN_SUM: f32 = 1.25;

    pub fn new() -> Self {
        Self::default()
    }

    /// Close: Stop, release the player, clear originalFrequency.
    pub fn close(&mut self) {
        if !self.is_open() {
            return;
        }
        self.stop();
        if let Some(v) = self.voice.take() {
            backend::mixer().release(v);
        }
        self.data = None;
        self.original_frequency = 0;
    }

    /// Open(channels, bits, rate, pcm, size): Close, create the player from
    /// the samples (the buffer is consumed), then `UpdateVolumeAndBalance` and
    /// `UpdateFrequency`. False when `AVAudioPlayer` refuses the data.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "callers outside this file hand the decoded buffer over (it is consumed by the player's owner)"
    )]
    pub fn open(&mut self, channels: u16, bits: u16, rate: u32, pcm: Vec<u8>) -> bool {
        self.close();
        // initWithData: refuses formats AVAudioPlayer cannot read.
        if channels == 0 || !matches!(bits, 8 | 16 | 24 | 32) || rate == 0 {
            return false;
        }
        let data = Arc::new(PcmData::from_pcm_bytes(channels, bits, rate, &pcm));
        self.open_data(data);
        true
    }

    /// `Open` with samples already converted by an earlier `Open` of the same
    /// format (the decoded-sample cache, see `sample_cache`): the format
    /// checks passed then, so this only does the rest of `Open`.
    pub fn open_shared(&mut self, shared_data: Arc<PcmData>) -> bool {
        self.close();
        self.open_data(shared_data);
        true
    }

    /// The part of `Open` after the format check: create the player, then
    /// `UpdateVolumeAndBalance` and `UpdateFrequency`.
    fn open_data(&mut self, pcm_data: Arc<PcmData>) {
        self.voice = Some(backend::mixer().create_voice(pcm_data.clone()));
        self.data = Some(pcm_data);
        self.update_volume_and_balance();
        self.update_frequency();
    }

    /// The samples of the open player (the decoded-sample cache keeps them).
    pub fn data(&self) -> Option<Arc<PcmData>> {
        self.data.clone()
    }

    /// The volume sent to the mixer goes through [`perceptual_gain`], so volumes are treated as decibels and matched to the Windows loudness. A linear send made mid-level effects 6..14 dB louder. The stored volume stays linear.
    /// In 3D mode the distance attenuation `(L + R) / PAN_GAIN_SUM` (capped at 1) also scales the volume, not only the pan. L + R <= 0 (or NaN) mutes the voice and centres the pan instead of producing NaN.
    fn update_volume_and_balance(&self) {
        let Some(v) = self.voice else { return };
        let m = backend::mixer();
        let gain = perceptual_gain(self.volume);
        if self.is3d {
            let sum = self.left + self.right;
            if sum > 0.0 {
                let att = (sum / Self::PAN_GAIN_SUM).min(1.0);
                m.set_volume(v, gain * att);
                m.set_pan(v, 2.0f32 * self.right / sum - 1.0);
            } else {
                m.set_volume(v, 0.0);
                m.set_pan(v, 0.0);
            }
        } else {
            m.set_volume(v, gain);
        }
    }

    /// The (volume, pan) the mixer voice got (diagnostics/tests): see
    /// [`Self::update_volume_and_balance`].
    pub fn mixer_volume_pan(&self) -> Option<(f32, f32)> {
        self.voice.and_then(|v| backend::mixer().volume_pan(v))
    }

    /// Empty in the original (no pitch change on the Mac).
    fn update_frequency(&self) {}

    pub fn is_open(&self) -> bool {
        self.voice.is_some()
    }

    /// Stop: `stop` only if open and Play was called once.
    pub fn stop(&mut self) {
        if !self.is_open() || !self.started {
            return;
        }
        if let Some(v) = self.voice {
            backend::mixer().stop(v);
        }
    }

    /// Play(loop): Stop, `UpdateVolumeAndBalance`, `setNumberOfLoops:(loop ? -1 : 0)`, `play`.
    pub fn play(&mut self, looped: bool) {
        if !self.is_open() {
            return;
        }
        self.stop();
        self.update_volume_and_balance();
        self.looped = looped;
        self.started = true;
        if let Some(v) = self.voice {
            let m = backend::mixer();
            m.set_loops(v, if self.looped { -1 } else { 0 });
            m.play(v);
        }
    }

    pub fn set_volume(&mut self, v: f32) {
        if !differs(self.volume, v) {
            return;
        }
        self.volume = v;
        self.update_volume_and_balance();
    }

    pub fn set_volumes(&mut self, l: f32, r: f32) {
        if !differs(self.left, l) && self.right == r {
            return;
        }
        self.left = l;
        self.right = r;
        self.update_volume_and_balance();
    }

    pub fn set_balance(&mut self, b: f32) {
        if !differs(self.balance, b) {
            return;
        }
        self.balance = b;
        self.update_volume_and_balance();
    }

    pub fn set_frequency(&mut self, f: u32) {
        if self.frequency == f {
            return;
        }
        self.frequency = f;
        self.update_frequency();
    }

    /// Returns true only while the playing flag is set and the mixer voice is still playing, so a finished or stopped one-shot reports not playing.
    /// Without the voice check, a finished one-shot would report playing forever. Its completion would never run, and it would replay on every later focus change or unpause. Looping players are unaffected because their voice never ends.
    pub fn is_playing(&self) -> bool {
        self.started && self.voice.is_some_and(|v| backend::mixer().is_playing(v))
    }

    pub fn set_is_3d(&mut self, b: bool) {
        self.is3d = b;
    }

    pub fn get_original_frequency(&self) -> u32 {
        self.original_frequency
    }

    pub fn get_frequency(&self) -> u32 {
        self.frequency
    }

    /// The mixer voice (diagnostics/tests).
    pub fn voice(&self) -> Option<u64> {
        self.voice
    }

    /// (volume, left, right, balance) as stored (tests).
    pub fn levels(&self) -> (f32, f32, f32, f32) {
        (self.volume, self.left, self.right, self.balance)
    }
}

impl Drop for CPCMPlayer {
    fn drop(&mut self) {
        self.close();
    }
}
