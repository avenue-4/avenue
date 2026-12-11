//! An interactive preview of Avenue's HTML HUD, for theme and mod authors: no game data, no window, no GPU.
//!
//! The HUD is drawn by the real Blitz backend from the real theme templates, over a plain stand-in for the city. A
//! live [`PreviewCityState`] plays the part of the game: every call a template makes (`sim.setSpeed`,
//! `city.setMode`, `tool.select`, `region.act`, `mod.setSetting`...) changes it the way the game would, and the HUD
//! follows. Input goes through the backend's own hit-test, exactly as in the game's HUD window.
//!
//! The pieces:
//!
//! - [`state`]: the state the HUD shows, and replicas of the game's hidden state machines (the Establish dialog, the
//!   mega city conversion, the backup restore, the compatibility prompt, a running city).
//! - [`engine`]: one [`Engine`] owns the UI session, the state and the frame; it answers [`api::Command`]s.
//! - [`scenes`]: named moments of play (`god`, `mayor`, `build-zones`, `options-mods`, `region`, `mega-confirm`...).
//! - [`frame`]: the backdrop (day or night), the stand-ins for the game's pictures, compositing and PNG encoding.
//! - [`server`], [`watcher`], [`cli`]: the local HTTP inspector, the theme folder watcher and the command line.
//!
//! [`api`] is the contract between the server and the engine.

pub mod api;
pub mod cli;
pub mod engine;
pub mod frame;
pub mod mods;
pub mod scenes;
pub mod server;
pub mod state;
pub mod watcher;

pub use api::{EngineApi, EngineConfig, Locale, ThemeSource};
pub use engine::Engine;
pub use mods::{ModCatalog, SampleMods};
pub use state::PreviewCityState;
