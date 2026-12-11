//! PCM tap of the kernel (`SC4TEST_PCM=1`): what the port's mixer would send to the audio device,
//! for `tools/sc4golden.py pcm` (the safety net for rewriting the audio path).
//!
//! The kernel never opens an audio device (`avenue::headless`: muted), so nothing pulls the
//! process-wide mixer (`sound::backend::mixer`). With the tap on, the kernel pulls it itself after
//! every frame: `frame_ms` of virtual time at [`RATE`] Hz stereo (the cpal callback's work), into
//! `pcm-mix.wav` (16-bit stereo) in the dump directory of the item that runs. The WAV header is
//! patched after every append, so the file is complete even when the worker never tears down.
//!
//! This exists only in Avenue, not in the original game. The original's side is the e2e dylib's
//! `AudioQueue` enqueue tap (av_e2e.c `pcm_*`: the `DSound` shim's queue and `CPCMPlayer`'s and the
//! music's `AVAudioPlayer` queues), whose queues sc4golden.py mixes.
//! Pulling the mixer advances its voices, which the game can observe (a voice that finished), so
//! the tap is opt-in: without `SC4TEST_PCM` nothing here runs.

use framework::cast::*;
use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Output rate and channels of the tap (the usual cpal device format the mixer renders to).
pub const RATE: u32 = 44_100;
pub const CHANNELS: u16 = 2;

struct Tap {
    path: PathBuf,
    file: File,
    data_bytes: u32,
}

thread_local! {
    static TAP: RefCell<Option<Tap>> = const { RefCell::new(None) };
    /// Sub-frame remainder of the samples owed (frame_ms * RATE / 1000, in thousandths).
    static OWED: Cell<u64> = const { Cell::new(0) };
}

/// True when `SC4TEST_PCM` is set (read once).
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SC4TEST_PCM").is_some())
}

/// The 44-byte canonical WAV header of 16-bit PCM with `data_bytes` of samples.
pub fn wav_header(channels: u16, rate: u32, data_bytes: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    let block = u32::from(channels) * 2;
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + data_bytes).to_le_bytes());
    h[8..12].copy_from_slice(b"WAVE");
    h[12..16].copy_from_slice(b"fmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&channels.to_le_bytes());
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    h[28..32].copy_from_slice(&(rate * block).to_le_bytes());
    h[32..34].copy_from_slice(&(block.trunc::<u16>()).to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    h
}

/// The mixer's float samples as 16-bit (clamped to -1..1, scaled by 32767).
pub fn to_i16(x: f32) -> i16 {
    (x.clamp(-1.0, 1.0) * 32767.0).round().trunc_sat::<i16>()
}

/// Frames owed for one frame of `frame_ms`, carrying the remainder in `owed` (thousandths).
pub fn frames_for(frame_ms: u32, owed: &mut u64) -> usize {
    *owed += u64::from(frame_ms) * u64::from(RATE);
    let n = *owed / 1000;
    *owed %= 1000;
    n as usize
}

fn open(path: &Path) -> std::io::Result<Tap> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut file = File::create(path)?;
    file.write_all(&wav_header(CHANNELS, RATE, 0))?;
    Ok(Tap { path: path.to_path_buf(), file, data_bytes: 0 })
}

/// Appends interleaved samples to the tap's file at `path` (opened, or reopened when the item's
/// directory changed) and patches the header sizes.
pub fn append(path: &Path, samples: &[i16]) -> std::io::Result<()> {
    TAP.with(|t| {
        let mut t = t.borrow_mut();
        if t.as_ref().is_none_or(|x| x.path != path) {
            *t = Some(open(path)?);
        }
        let tap = t.as_mut().unwrap();
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        tap.file.seek(SeekFrom::End(0))?;
        tap.file.write_all(&bytes)?;
        tap.data_bytes += bytes.len().trunc::<u32>();
        tap.file.seek(SeekFrom::Start(0))?;
        tap.file.write_all(&wav_header(CHANNELS, RATE, tap.data_bytes))?;
        Ok(())
    })
}

/// After a kernel frame: with the tap on, `frame_ms` of the mixer's output to `pcm-mix.wav`.
pub fn after_frame(frame_ms: u32) {
    if !enabled() {
        return;
    }
    let n = OWED.with(|o| {
        let mut v = o.get();
        let n = frames_for(frame_ms, &mut v);
        o.set(v);
        n
    });
    let mut buf = vec![0f32; n * CHANNELS as usize];
    sound::backend::mixer().render(&mut buf, CHANNELS as usize, RATE);
    let samples: Vec<i16> = buf.iter().map(|&x| to_i16(x)).collect();
    let path = crate::lua::dump_dir().join("pcm-mix.wav");
    if let Err(e) = append(&path, &samples) {
        eprintln!("av-test: pcm tap {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests;
