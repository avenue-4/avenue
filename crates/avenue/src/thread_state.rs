//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

pub(crate) struct ThreadState {
    // city_dump
    pub(crate) gridrows: std::cell::Cell<bool>,
    // start
    /// Global state from app initialisation: a flag set when resource setup fails, and the language used to report that failure.
    pub(crate) resource_error: std::cell::Cell<(bool, u32)>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            gridrows: std::cell::Cell::new(false),
            resource_error: std::cell::Cell::new((false, 0)),
        }
    };
}
