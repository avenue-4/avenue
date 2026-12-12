//! The provider contract (API 1.3): a mod that takes over a game system (`traffic.routes@1`, `economy.demand@1`) talks to the
//! host through one bounded, typed envelope on one hook ([`crate::Hook::Provider`]) instead of a hook per message.
//!
//! - [`schema`] is the one definition of the records, their field order, the operation tags, the error codes, the page
//!   kinds and the capacities. Host and guest encode and decode with it.
//! - [`graph`] is the pure applier of published pages that host tests and the guest SDK share.
//! - [`guest`] routes provider calls inside a guest.
//! - [`sdk`] is what a route provider implements, and [`testing`] drives one natively as the host would.
//! - [`economy`] is what a demand model of `economy.demand@1` implements, its validator and its native harness.

pub mod economy;
pub mod graph;
pub mod guest;
pub mod schema;
pub mod sdk;
pub mod testing;

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod schema_tests;
#[cfg(test)]
mod sdk_tests;
