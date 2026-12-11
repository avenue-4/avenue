//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

pub(crate) struct ThreadState {
    // gzsound::property_cache
    pub(crate) tried_and_failed: std::cell::Cell<bool>,
    // mac::sdl_timer
    pub(crate) next_id: std::cell::Cell<i32>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            tried_and_failed: std::cell::Cell::new(false),
            next_id: std::cell::Cell::new(1),
        }
    };
}
