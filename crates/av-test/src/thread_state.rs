//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

pub(crate) struct ThreadState {
    // runner
    pub(crate) last_panic: std::cell::RefCell<Option<String>>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            last_panic: std::cell::RefCell::new(None),
        }
    };
}
