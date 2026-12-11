//! The C library `rand()` / `srand()` pair, which the Freshness probability check uses to decide whether a cell starts.
//! The one process-wide state lives in [`framework::libc_rand`]: every `rand()` caller (simulators, `SimRadio`, Freshness, Lua) advances the same `static u_long next`, so the sound crate does not own it.
//! Re-exported here for the Freshness code and its tests.

pub use framework::libc_rand::*;
