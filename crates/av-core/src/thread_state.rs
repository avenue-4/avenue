//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use std::any::TypeId;
use std::cell::Cell;

pub(crate) struct ThreadState {
    // current
    /// The context being torn down at thread exit, while its holder is no longer reachable. No
    /// destructor (plain `Cell` of `Copy` data), so it is readable from any other destructor.
    pub(crate) teardown: Cell<Option<(TypeId, *const ())>>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            teardown: Cell::new(None),
        }
    };
}
