//! Audio output that replaces `AVAudioPlayer`: a software mixer of "players"
//! (one per `CPCMPlayer` / `CQTRemotePlayer`) rendered by cpal, plus MP3/WAV file
//! decoding with symphonia for the file players.

pub mod decode;
pub mod mixer;
pub mod output;

pub use mixer::{Mixer, PcmData};
pub use output::{mixer, start, stop};
