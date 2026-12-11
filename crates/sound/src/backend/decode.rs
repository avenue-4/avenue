//! File decoding for the file players (`CQTRemotePlayer` opened `AVAudioPlayer`
//! on a file URL; the radio's MP3s go through it). symphonia decodes MP3 and
//! WAV. [`open_file`] probes the format synchronously (a bad file fails like
//! `initWithContentsOfURL:` returning nil) and streams: a background thread
//! keeps the decoded audio a few seconds ahead of the voice and drops what
//! was played, starting over from the beginning when the voice rewinds or
//! loops. [`decode_file`] decodes a whole file at once (tests, tools).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use super::mixer::PcmData;
use framework::cast::*;

/// Seconds decoded ahead of the voice / kept behind it.
const AHEAD_SECS: usize = 8;
const BEHIND_SECS: usize = 1;

struct Stream {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    channels: u16,
    rate: u32,
}

fn open_stream(path: &Path) -> Option<Stream> {
    let file = File::open(path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), symphonia::core::io::MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let format =
        symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default()).ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let params = track.codec_params.as_ref()?.audio()?.clone();
    let track_id = track.id;
    let decoder = symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).ok()?;
    let channels = params.channels.as_ref().map_or(2, |c| c.count().trunc::<u16>().max(1));
    let rate = params.sample_rate.unwrap_or(44100);
    Some(Stream { format, decoder, track_id, channels, rate })
}

/// Next packet as 16-bit interleaved samples; `None` at the end or on a
/// fatal error.
fn next_samples(s: &mut Stream, buf: &mut Vec<f32>) -> Option<Vec<i16>> {
    loop {
        let Ok(Some(packet)) = s.format.next_packet() else { return None };
        if packet.track_id != s.track_id {
            continue;
        }
        match s.decoder.decode(&packet) {
            Ok(audio) => {
                buf.resize(audio.samples_interleaved(), 0.0);
                audio.copy_to_slice_interleaved(&mut *buf);
                return Some(
                    buf.iter().map(|&x| (x * 32768.0).round().clamp(-32768.0, 32767.0).trunc_sat::<i16>()).collect(),
                );
            }
            Err(Error::DecodeError(_)) => {}
            Err(_) => return None,
        }
    }
}

/// Opens `path` and starts streaming it; `None` when the file cannot be
/// opened or holds no decodable audio track.
pub fn open_file(path: &Path) -> Option<Arc<PcmData>> {
    let stream = open_stream(path)?;
    let data = Arc::new(PcmData::streamed(stream.channels, stream.rate));
    let shared = data.clone();
    let path: PathBuf = path.to_path_buf();
    std::thread::spawn(move || stream_thread(path, stream, shared));
    Some(data)
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "both arguments are moved into the decoding thread, which owns them for its whole life"
)]
fn stream_thread(path: PathBuf, mut stream: Stream, voice_data: Arc<PcmData>) {
    let ch = (voice_data.channels as usize).max(1);
    let ahead = AHEAD_SECS * voice_data.rate as usize;
    let behind = BEHIND_SECS * voice_data.rate as usize;
    let mut buf = Vec::new();
    loop {
        // The voice was released: nobody else holds the data.
        if Arc::strong_count(&voice_data) <= 1 {
            return;
        }
        if voice_data.restart.swap(false, Ordering::AcqRel) {
            if let Some(s) = open_stream(&path) {
                stream = s;
            } else {
                voice_data.complete.store(true, Ordering::Release);
                continue;
            }
            // Clear the samples, rewind the base and re-open decoding under one write lock, so the
            // render never sees empty samples next to the old, non-zero base (or the reverse).
            {
                let mut samples = voice_data.samples.write().unwrap_or_else(std::sync::PoisonError::into_inner);
                samples.clear();
                voice_data.base.store(0, Ordering::Release);
                voice_data.played_to.store(0, Ordering::Release);
                voice_data.complete.store(false, Ordering::Release);
            }
        }
        if voice_data.complete.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let played = voice_data.played_to.load(Ordering::Acquire);
        let base = voice_data.base.load(Ordering::Acquire);
        let end = base + voice_data.samples.read().unwrap().len() / ch;
        if end > played + ahead {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        match next_samples(&mut stream, &mut buf) {
            Some(pcm) => {
                let mut s = voice_data.samples.write().unwrap();
                s.extend_from_slice(&pcm);
                // Drop what lies more than BEHIND_SECS behind the voice.
                let base = voice_data.base.load(Ordering::Acquire);
                if played > base + 2 * behind {
                    let n = (played - behind - base).min(s.len() / ch);
                    s.drain(..n * ch);
                    voice_data.base.store(base + n, Ordering::Release);
                }
            }
            None => voice_data.complete.store(true, Ordering::Release),
        }
    }
}

/// Decodes a whole file synchronously (tests, tools).
pub fn decode_file(path: &Path) -> Option<Arc<PcmData>> {
    let mut s = open_stream(path)?;
    let mut buf = Vec::new();
    let mut all = Vec::new();
    while let Some(pcm) = next_samples(&mut s, &mut buf) {
        all.extend_from_slice(&pcm);
    }
    Some(Arc::new(PcmData::new(s.channels, s.rate, all)))
}
