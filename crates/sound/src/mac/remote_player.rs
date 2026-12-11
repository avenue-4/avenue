//! Plays an audio file opened from a file URL, decoding MP3, AAC or WAV with symphonia into a mixer voice.
//! Used for file-based playback such as radio and music.
//! Unlike the raw PCM player, this reports the player's actual playing state, Play does not stop first, and calls on a missing player are no-ops.

use std::path::Path;

use crate::backend::{self, decode};

#[derive(Debug, Default)]
pub struct CQTRemotePlayer {
    voice: Option<u64>,
}

impl CQTRemotePlayer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Open(path): releases the previous player, then opens the file.
    pub fn open(&mut self, path: &str) -> bool {
        self.close();
        match decode::open_file(Path::new(path)) {
            Some(data) => {
                self.voice = Some(backend::mixer().create_voice(data));
                true
            }
            None => false,
        }
    }

    pub fn close(&mut self) {
        if let Some(v) = self.voice.take() {
            backend::mixer().release(v);
        }
    }

    /// Play(loop): `setNumberOfLoops:(loop ? -1 : 0)` then `play`.
    pub fn play(&mut self, looped: bool) {
        if let Some(v) = self.voice {
            let m = backend::mixer();
            m.set_loops(v, if looped { -1 } else { 0 });
            m.play(v);
        }
    }

    pub fn stop(&mut self) {
        if let Some(v) = self.voice {
            backend::mixer().stop(v);
        }
    }

    pub fn is_playing(&self) -> bool {
        self.voice.is_some_and(|v| backend::mixer().is_playing(v))
    }

    pub fn set_volume(&mut self, x: f32) {
        if let Some(v) = self.voice {
            backend::mixer().set_volume(v, x);
        }
    }

    pub fn is_open(&self) -> bool {
        self.voice.is_some()
    }

    pub fn voice(&self) -> Option<u64> {
        self.voice
    }
}

impl Drop for CQTRemotePlayer {
    fn drop(&mut self) {
        self.close();
    }
}
