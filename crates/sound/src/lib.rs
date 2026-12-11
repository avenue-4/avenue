//! Sound — faithful port of the game's sound module plus the active Mac backend:
//! `Sound` (sound system, manager, caches, events,
//! segment data sources XA / `UTalk` / WAV), `HitMan` (the .hit track VM),
//! Freshness (ambient soundscape), `SimRadio`, and the Mac renderer
//! (Snd / Snd3D / SndSysMac), whose `AVAudioPlayer` playback is
//! replaced by a cpal mixer that keeps `AVAudioPlayer`'s semantics.
//!
//! Engine logic follows the original code (and the binary where the
//! original listing is ambiguous); see `docs/reference/sound.md` for the map and
//! each module's header for the details checked against the binary.

#![forbid(unsafe_code)]

pub mod clock;
pub mod com;
pub mod ids;
pub mod interfaces;
pub mod property_set;
pub mod resources;
pub mod rzutil;
pub mod testdata;

pub mod backend;
pub mod engine;
pub mod gzsound;
pub mod mac;

pub mod freshness;
pub mod hitman;
pub mod hitres;
pub mod radio;
mod thread_state;

pub use com::Object;
pub use gzsound::mgr::{sound_id_from_name, sound_key};
pub use interfaces::*;
pub use property_set::PropertySet;
