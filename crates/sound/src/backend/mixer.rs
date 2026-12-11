//! The software mixer that stands in for `AVAudioPlayer`.
//!
//! Each `CPCMPlayer` / `CQTRemotePlayer` owns one [`Voice`] (an `AVAudioPlayer`
//! instance in the original). A voice reproduces the `AVAudioPlayer` calls the
//! Mac code makes:
//! - `play` starts or resumes from the current position;
//! - `stop` stops but keeps the position (`AVAudioPlayer` documents that
//!   `stop` does not reset `currentTime`, so stop + play resumes);
//! - reaching the end with `numberOfLoops == 0` stops and rewinds to 0,
//!   `numberOfLoops == -1` loops forever, n > 0 plays n more times;
//! - `volume` is a linear gain 0..1 and `pan` −1..1.
//!
//! Backend choices (not specified by the original, which used the OS):
//! sample-rate conversion by linear interpolation; pan law: centre = unity
//! on both channels, a side at `1 − |pan|` (mono sources are played on both
//! channels, stereo sources keep their channels and pan acts as balance).

use framework::cast::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

/// Decoded audio shared between the player and the mixer: interleaved
/// 16-bit samples. A streamed file (see `decode::open_file`) is decoded on a
/// background thread a few seconds ahead of the voice and drops what was
/// played, so `samples` holds the frames `[base, base + len)`.
pub struct PcmData {
    pub channels: u16,
    pub rate: u32,
    pub samples: RwLock<Vec<i16>>,
    /// First frame held in `samples` (0 unless streamed).
    pub base: AtomicUsize,
    /// No more frames will come (end of file reached by the decoder).
    pub complete: AtomicBool,
    /// Frame the voice is at (read by the streaming decoder).
    pub played_to: AtomicUsize,
    /// The voice needs frames that were dropped (it rewound or looped):
    /// the streaming decoder starts again from frame 0.
    pub restart: AtomicBool,
}

impl PcmData {
    /// All samples at once (not streamed).
    pub fn new(channels: u16, rate: u32, samples: Vec<i16>) -> Self {
        Self {
            channels: channels.max(1),
            rate: rate.max(1),
            samples: RwLock::new(samples),
            base: AtomicUsize::new(0),
            complete: AtomicBool::new(true),
            played_to: AtomicUsize::new(0),
            restart: AtomicBool::new(false),
        }
    }

    /// An empty buffer a streaming decoder fills.
    pub fn streamed(channels: u16, rate: u32) -> Self {
        let d = Self::new(channels, rate, Vec::new());
        d.complete.store(false, Ordering::Relaxed);
        d
    }

    /// From little-endian integer PCM (8-bit unsigned or 16-bit signed, as in
    /// WAVE files).
    pub fn from_pcm_bytes(channels: u16, bits: u16, rate: u32, bytes: &[u8]) -> Self {
        // AVAudioPlayer reads the WAVE (tag 1) the category builds: 8-bit
        // unsigned, 16/24/32-bit signed little-endian.
        let samples: Vec<i16> = match bits {
            8 => bytes.iter().map(|&b| (i16::from(b) - 128) << 8).collect(),
            24 => bytes.as_chunks::<3>().0.iter().map(|c| i16::from_le_bytes([c[1], c[2]])).collect(),
            32 => bytes.as_chunks::<4>().0.iter().map(|c| i16::from_le_bytes([c[2], c[3]])).collect(),
            _ => bytes.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes([c[0], c[1]])).collect(),
        };
        Self::new(channels, rate, samples)
    }

    /// Frames held (from `base`).
    pub fn frames(&self) -> usize {
        self.samples.read().map_or(0, |s| s.len()) / self.channels as usize
    }
}

/// Format and length only (the samples would flood the output).
impl std::fmt::Debug for PcmData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PcmData")
            .field("channels", &self.channels)
            .field("rate", &self.rate)
            .field("frames", &self.frames())
            .field("complete", &self.complete.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

/// One `AVAudioPlayer`.
pub struct Voice {
    pub data: Arc<PcmData>,
    /// Position in source frames (fractional for resampling).
    pub pos: f64,
    pub playing: bool,
    /// numberOfLoops
    pub loops: i32,
    pub volume: f32,
    pub pan: f32,
}

#[derive(Default)]
struct Inner {
    /// By id. `BTreeMaps`, not `HashMaps`: `render()` sums the voices into the buffer in map order (f32
    /// addition is not associative) and std's `RandomState` would change that order every run (B0272).
    /// Ids come from one increasing counter, so key order is creation order.
    voices: BTreeMap<u64, Voice>,
    /// Callback voices (see [`CallbackVoice`]): kept apart because the mixer calls their fill
    /// closure without holding this lock.
    callbacks: BTreeMap<u64, Arc<CallbackVoice>>,
}

/// The fill closure of a [`CallbackVoice`]: appends the next chunk of interleaved 16-bit samples
/// to the vector and returns true, or returns false when nothing is queued right now (the voice
/// plays silence and asks again on the next render).
pub type FillFn = Box<dyn FnMut(&mut Vec<i16>) -> bool + Send>;

/// A "callback source" voice: instead of reading [`PcmData`], the mixer calls a closure for the
/// next chunk each time the previous chunk has been played. It is the stand-in for a `CoreAudio`
/// `AudioQueue` (SND's Mac `DirectSound` shim renders each `DirectSound` buffer through one; the
/// closure is that queue's buffer callback, `crates/av-sndcodec/src/mac/audio_queue.rs`).
///
/// Locking: the closure may take other locks (the SND library lock), so the mixer never calls
/// it while holding its own state lock, and the controls (`play`, `stop`, `set_volume`,
/// `set_pan`) are atomics that never wait for the render. `state` is only locked by the render.
pub struct CallbackVoice {
    pub channels: u16,
    pub rate: f64,
    playing: AtomicBool,
    volume: AtomicU32,
    pan: AtomicU32,
    state: Mutex<CallbackState>,
}

struct CallbackState {
    fill: FillFn,
    /// The chunk being played (interleaved) and the position in it, in frames.
    chunk: Vec<i16>,
    pos: f64,
}

impl CallbackVoice {
    /// Renders into `out` (adding), calling the fill closure whenever the chunk runs out.
    fn render(&self, out: &mut [f32], channels: usize, rate: u32) {
        if !self.playing.load(Ordering::Acquire) {
            return;
        }
        let vol = f32::from_bits(self.volume.load(Ordering::Relaxed));
        let (gl, gr) = pan_gains(f32::from_bits(self.pan.load(Ordering::Relaxed)));
        let sc = self.channels.max(1) as usize;
        let step = self.rate / f64::from(rate.max(1));
        if channels == 0 {
            return;
        }
        let frames = out.len() / channels;
        let mut st = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let st = &mut *st;
        for f in 0..frames {
            let mut i = st.pos.trunc_sat::<usize>();
            while i >= st.chunk.len() / sc {
                st.pos -= (st.chunk.len() / sc).to_f64_lossy();
                if st.pos < 0.0 {
                    st.pos = 0.0;
                }
                st.chunk.clear();
                // A panicking fill callback counts as "nothing queued" so the mixer keeps working.
                let produced = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (st.fill)(&mut st.chunk)))
                    .unwrap_or(false);
                // A chunk without a single whole frame would make this loop spin forever.
                if !produced || st.chunk.len() / sc == 0 {
                    // Nothing queued: silence until the next render asks again.
                    st.chunk.clear();
                    st.pos = 0.0;
                    return;
                }
                i = st.pos.trunc_sat::<usize>();
            }
            let end = st.chunk.len() / sc;
            let frac = (st.pos - i.to_f64_lossy()).to_f32_lossy();
            let j = if i + 1 < end { i + 1 } else { i };
            let s = |frame: usize, ch: usize| f32::from(st.chunk[frame * sc + ch.min(sc - 1)]) * (1.0 / 32768.0);
            let l = s(i, 0) + (s(j, 0) - s(i, 0)) * frac;
            let r = if sc > 1 { s(i, 1) + (s(j, 1) - s(i, 1)) * frac } else { l };
            let (l, r) = (l * vol * gl, r * vol * gr);
            if channels == 1 {
                out[f] += f32::midpoint(l, r);
            } else {
                out[f * channels] += l;
                out[f * channels + 1] += r;
            }
            st.pos += step;
        }
    }
}

/// The mixer: voices + rendering. Cloning shares the same state.
#[derive(Clone, Default)]
pub struct Mixer {
    inner: Arc<Mutex<Inner>>,
}

/// Locks the mixer state, recovering from a poisoned lock so the audio callback never panics.
fn lock_inner(m: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

static NEXT_VOICE: AtomicU64 = AtomicU64::new(1);

impl Mixer {
    pub fn new() -> Self {
        Self::default()
    }

    /// `[[AVAudioPlayer alloc] init…]`: a stopped voice at position 0,
    /// volume 1, pan 0, no loops.
    pub fn create_voice(&self, pcm: Arc<PcmData>) -> u64 {
        let id = NEXT_VOICE.fetch_add(1, Ordering::Relaxed);
        let v = Voice { data: pcm, pos: 0.0, playing: false, loops: 0, volume: 1.0, pan: 0.0 };
        lock_inner(&self.inner).voices.insert(id, v);
        id
    }

    /// A stopped callback voice (volume 1, pan 0) of `channels` interleaved 16-bit channels at
    /// `rate` Hz, pulling its samples from `fill` (see [`CallbackVoice`]).
    pub fn create_callback_voice(&self, channels: u16, rate: f64, fill: FillFn) -> u64 {
        let id = NEXT_VOICE.fetch_add(1, Ordering::Relaxed);
        let v = CallbackVoice {
            channels: channels.max(1),
            rate: if rate > 0.0 { rate } else { 1.0 },
            playing: AtomicBool::new(false),
            volume: AtomicU32::new(1f32.to_bits()),
            pan: AtomicU32::new(0f32.to_bits()),
            state: Mutex::new(CallbackState { fill, chunk: Vec::new(), pos: 0.0 }),
        };
        lock_inner(&self.inner).callbacks.insert(id, Arc::new(v));
        id
    }

    /// `release`.
    pub fn release(&self, id: u64) {
        let mut inner = lock_inner(&self.inner);
        inner.voices.remove(&id);
        inner.callbacks.remove(&id);
    }

    fn with<R>(&self, id: u64, f: impl FnOnce(&mut Voice) -> R) -> Option<R> {
        lock_inner(&self.inner).voices.get_mut(&id).map(f)
    }

    fn callback(&self, id: u64) -> Option<Arc<CallbackVoice>> {
        lock_inner(&self.inner).callbacks.get(&id).cloned()
    }

    /// `play`.
    pub fn play(&self, id: u64) -> bool {
        if let Some(c) = self.callback(id) {
            c.playing.store(true, Ordering::Release);
            return true;
        }
        self.with(id, |v| {
            v.playing = true;
            true
        })
        .unwrap_or(false)
    }

    /// `stop` (keeps the position).
    pub fn stop(&self, id: u64) {
        if let Some(c) = self.callback(id) {
            c.playing.store(false, Ordering::Release);
            return;
        }
        self.with(id, |v| v.playing = false);
    }

    /// `setNumberOfLoops:`.
    pub fn set_loops(&self, id: u64, n: i32) {
        self.with(id, |v| v.loops = n);
    }

    /// `setVolume:` (`AVAudioPlayer` clamps to 0..1).
    pub fn set_volume(&self, id: u64, vol: f32) {
        let vol = if vol.is_nan() { 0.0 } else { vol.clamp(0.0, 1.0) };
        if let Some(c) = self.callback(id) {
            c.volume.store(vol.to_bits(), Ordering::Relaxed);
            return;
        }
        self.with(id, |v| v.volume = vol);
    }

    /// `setPan:` (clamped to −1..1; NaN — which `CPCMPlayer` can produce when
    /// both 3D gains are 0 — is treated as centre).
    pub fn set_pan(&self, id: u64, pan: f32) {
        let pan = if pan.is_nan() { 0.0 } else { pan.clamp(-1.0, 1.0) };
        if let Some(c) = self.callback(id) {
            c.pan.store(pan.to_bits(), Ordering::Relaxed);
            return;
        }
        self.with(id, |v| v.pan = pan);
    }

    /// `isPlaying`.
    pub fn is_playing(&self, id: u64) -> bool {
        if let Some(c) = self.callback(id) {
            return c.playing.load(Ordering::Acquire);
        }
        self.with(id, |v| v.playing).unwrap_or(false)
    }

    /// Volume and pan of a voice (either kind), as stored after clamping.
    pub fn volume_pan(&self, id: u64) -> Option<(f32, f32)> {
        if let Some(c) = self.callback(id) {
            return Some((
                f32::from_bits(c.volume.load(Ordering::Relaxed)),
                f32::from_bits(c.pan.load(Ordering::Relaxed)),
            ));
        }
        self.with(id, |v| (v.volume, v.pan))
    }

    /// `currentTime` in source frames.
    pub fn position(&self, id: u64) -> f64 {
        self.with(id, |v| v.pos).unwrap_or(0.0)
    }

    /// Number of live voices (both kinds).
    pub fn voice_count(&self) -> usize {
        let inner = lock_inner(&self.inner);
        inner.voices.len() + inner.callbacks.len()
    }

    /// Every voice: id, data, playing flag, volume, pan (tests/diagnostics).
    pub fn voices(&self) -> Vec<(u64, Arc<PcmData>, bool, f32, f32)> {
        let inner = lock_inner(&self.inner);
        let mut v: Vec<_> =
            inner.voices.iter().map(|(id, v)| (*id, v.data.clone(), v.playing, v.volume, v.pan)).collect();
        v.sort_by_key(|x| x.0);
        v
    }

    /// Number of playing voices.
    pub fn playing_count(&self) -> usize {
        lock_inner(&self.inner).voices.values().filter(|v| v.playing).count()
    }

    /// Mixes every playing voice into `out` (interleaved, `channels` per
    /// frame, `rate` Hz), adding to what is there and clamping to −1..1.
    pub fn render(&self, out: &mut [f32], channels: usize, rate: u32) {
        let channels = channels.max(1);
        let frames = out.len() / channels;
        let mut inner = lock_inner(&self.inner);
        for v in inner.voices.values_mut() {
            if !v.playing {
                continue;
            }
            let data = v.data.clone();
            let samples = data.samples.read().unwrap_or_else(PoisonError::into_inner);
            let sc = (data.channels as usize).max(1);
            let base = data.base.load(Ordering::Acquire);
            let end = base + samples.len() / sc;
            let complete = data.complete.load(Ordering::Acquire);
            if end == 0 && complete {
                v.playing = false;
                v.pos = 0.0;
                continue;
            }
            let step = f64::from(data.rate) / f64::from(rate.max(1));
            let (gl, gr) = pan_gains(v.pan);
            'frames: for f in 0..frames {
                let mut i = v.pos.trunc_sat::<usize>();
                while i >= end {
                    if !complete {
                        break 'frames; // still decoding: wait for more data
                    }
                    if v.loops != 0 {
                        if v.loops > 0 {
                            v.loops -= 1;
                        }
                        v.pos -= end.to_f64_lossy();
                        if v.pos < 0.0 {
                            v.pos = 0.0;
                        }
                    } else {
                        v.playing = false;
                        v.pos = 0.0;
                        break 'frames;
                    }
                    i = v.pos.trunc_sat::<usize>();
                }
                if i < base {
                    // Dropped by the streaming decoder: start it again.
                    data.restart.store(true, Ordering::Release);
                    break;
                }
                let frac = (v.pos - i.to_f64_lossy()).to_f32_lossy();
                let j = if i + 1 < end { i + 1 } else { i };
                let s = |frame: usize, ch: usize| {
                    f32::from(samples[(frame - base) * sc + ch.min(sc - 1)]) * (1.0 / 32768.0)
                };
                let l = s(i, 0) + (s(j, 0) - s(i, 0)) * frac;
                let r = if sc > 1 { s(i, 1) + (s(j, 1) - s(i, 1)) * frac } else { l };
                let (l, r) = (l * v.volume * gl, r * v.volume * gr);
                if channels == 1 {
                    out[f] += f32::midpoint(l, r);
                } else {
                    out[f * channels] += l;
                    out[f * channels + 1] += r;
                }
                v.pos += step;
            }
            data.played_to.store(v.pos.trunc_sat::<usize>(), Ordering::Release);
        }
        // Callback voices, outside the state lock (their closures may take other locks).
        let mut cbs: Vec<(u64, Arc<CallbackVoice>)> = inner.callbacks.iter().map(|(k, v)| (*k, v.clone())).collect();
        drop(inner);
        cbs.sort_by_key(|c| c.0);
        for (_, c) in cbs {
            c.render(out, channels, rate);
        }
        for s in out.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
    }
}

/// Left/right gains for a pan value (see the module notes).
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    let l = if p > 0.0 { 1.0 - p } else { 1.0 };
    let r = if p < 0.0 { 1.0 + p } else { 1.0 };
    (l, r)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_stream;
