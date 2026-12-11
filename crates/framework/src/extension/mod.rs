//! This exists only in Avenue: the mod-agnostic extension points the engine crates read.
//!
//! The engine crates (networks, view, terrain, render, advisors, region, resources) depend only on `framework`, so
//! the points a mod can steer live here, typed and with no knowledge of any mod:
//!
//! - [`rules`]: rule values, typed knobs whose defaults are the original game's behaviour. The host merges the
//!   running mods' rules and publishes one snapshot that any thread reads for a generation compare.
//! - [`decide`]: decision sites, points where the game computes its own answer and lets an installed handler fold
//!   it. An unsubscribed site costs one relaxed atomic load.
//!
//! This crate never names a mod and never depends on the mod API; the host translates the mod API's types into
//! these.

pub mod decide;
pub mod render_scope;
pub mod rules;

pub use decide::Site;
pub use rules::RuleSet;
