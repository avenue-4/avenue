//! The persistent provider instance (contract sections 4 and 6): one metered wasm instance of the mod that owns a
//! replaceable game system (today `traffic.routes@1`), kept across passes and spoken to only through the bounded
//! provider envelope of [`avenue_mod_api::provider::schema`].
//!
//! - [`ProviderFactory`] is what the game thread hands the owner of the instance: the module compiled with the
//!   dedicated metered engine, the identity of the package that owns the slot, and the limits. It is `Send`, holds no
//!   `Mods`, no site session and no `Rc`.
//! - [`ProviderSession`] is the instance itself and its state machine (open, publish, solve, continue, cancel,
//!   close). The owner (the trip worker in play, an inline runner in a deterministic run) creates and drops it on its
//!   own thread; av-sim decides where it lives.
//! - Every reply is validated from its 68-byte header before a byte of it is decoded ([`validate_header`]), and every
//!   copied byte is counted in [`ProviderStats`].
//!
//! Thread role: any. Nothing here reaches the game thread: the instance links only `log` and the registration
//! imports, and every other host import traps with "<name> is not allowed in a provider".

mod engine;
mod instance;
mod port_mods;
mod session;
mod transport;

pub use engine::ProviderEngine;
pub use port_mods::{ModsRoutePort, ProviderCache, ProviderGate, ProviderOwner, offer_route_port, take_route_port};
pub use session::{
    ProviderCacheKey, ProviderDiagnostics, ProviderFactory, ProviderFault, ProviderLimits, ProviderSession,
    ProviderStats, Solve, check_declared,
};
pub use transport::{Expect, validate_header};

/// Compile-time checks: what the owner moves to its thread is `Send`.
const _: () = {
    const fn send<T: Send>() {}
    send::<ProviderFactory>();
    send::<ProviderSession>();
    send::<ModsRoutePort>();
};
