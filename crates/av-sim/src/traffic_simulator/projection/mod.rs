//! The route projection of the provider contract (docs/WASM-PROVIDER-CONTRACT.md section 4): an ordered journal of
//! changes kept on the main thread, the paged projection of the traffic mirror with its own graph and inputs
//! revisions, and the port a route provider is driven through.
//!
//! Nothing here runs in a vanilla game: the journal stays detached, so no mark is evaluated or stored, and no
//! projection is built, until a consumer attaches.
//!
//! The consumer that drives a provider from the trip pass (the route seam) lands separately; until then only the
//! tests reach the projection and the session, so a non-test build allows them to be unused.
#![cfg_attr(not(test), allow(dead_code))]

pub(crate) mod costs;
pub(crate) mod journal;
pub(crate) mod pages;
pub(crate) mod port;

#[cfg(test)]
mod fixture;
#[cfg(test)]
mod overlay;
#[cfg(test)]
mod tests_costs;
#[cfg(test)]
mod tests_invalidation;
#[cfg(test)]
mod tests_native_costs;
#[cfg(test)]
mod tests_pages;
#[cfg(test)]
mod tests_trace;
