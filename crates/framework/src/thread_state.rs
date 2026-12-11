//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use std::cell::Cell;

pub(crate) struct ThreadState {
    // clock
    /// > 0 while this thread draws a frame ([`begin_presentation`]).
    pub(crate) presentation: Cell<u32>,
    pub(crate) trace_read_sites: Cell<bool>,
    // message2
    /// Re-entrancy guard for delayed notification replay, shared by all servers on the current thread. It is per thread rather than process-wide so that test threads running their own servers do not interfere.
    pub(crate) already_here: Cell<bool>,
    // refcount
    /// Set by a class without a count while one [`add_ref`] / [`release`] / [`get`] call asks it.
    pub(crate) uncounted_hit: Cell<bool>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            presentation: Cell::new(0),
            trace_read_sites: Cell::new(false),
            already_here: Cell::new(false),
            uncounted_hit: Cell::new(false),
        }
    };
}
