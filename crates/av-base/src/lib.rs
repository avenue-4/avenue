//! The application bootstrap of the engine framework.
//!
//! - [`framework::Framework`] is Framework: the system-service registry
//!   (priority multimap + ID map), the tick and idle lists, the hooks, and the
//!   `Main`/`sInit`/`sRun` lifecycle with its init/shutdown priority bands.
//! - [`app::FrameworkApp`] is App/FrameworkApp: the hooks the game's app overrides.
//!
//! COM, the COM runtime the framework embeds, lives in `framework::class_registry`
//! (it is needed below this layer); this crate wires it up in `sInit`.

#![forbid(unsafe_code)]

pub mod app;
pub mod framework;

pub use app::{AppBase, AppMut, FrameworkApp};
pub use framework::{
    EventPump, FrameWorkHooks, Framework, FrameworkHandle, NullStream, Service, ServiceRef, Stream, StreamDirection,
    StreamRef,
};
