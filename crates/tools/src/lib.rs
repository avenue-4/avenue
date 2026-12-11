//! Engine tools — `Log` and `Tools`.
//!
//! * [`log`] — `Log::cService`: log by group and level with pluggable back
//!   ends, same IDs, level scales, option parsing and dispatch rules as the
//!   original; the default back end emits `tracing` events.
//! * [`rtd`] — `RealtimeDebugDisplay`: the system service that collects
//!   text lines / bar graphs / strip meters for the debug overlay.
//! * [`debug_display`] — `DebugDisplayWindow` and its row windows, minus `Window`:
//!   layout, messages, keys, metrics, colours, bar geometry, behind the
//!   [`debug_display::DebugDisplayHost`] / [`debug_display::RtdRenderer`] traits.
//! * [`spy`] — `WinSpy`, minus `Window`: hot key, interface table, formats, tree walk.
//! * [`director`] — `ToolsCOMDirector` (ID 1549045916), loaded only with `kShowFps`.
//!
//! Not ported: `WinTestService` and `RunMiscTests` (dead code: no test
//! service is ever registered and the function is empty). The Lua script
//! server that lives next to these folders belongs to the script crate.

pub mod debug_display;
pub mod director;
pub mod ids;
pub mod log;
pub mod options;
pub mod rtd;
pub mod spy;

pub use director::ToolsCOMDirector;
pub use log::LogService;
pub use rtd::RealtimeDebugDisplay;
