//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use avenue_mod_api::CarInstance;
use std::cell::Cell;
use std::cell::RefCell;

pub(crate) struct ThreadState {
    // mod_hooks
    /// This exists only in Avenue: the cars the mods added in the current frame
    /// (`traffic_frame` + `traffic_draw`), drawn by [`crate::mod_cars_view::ModCarsView`].
    pub(crate) mod_cars: RefCell<Vec<CarInstance>>,
    /// This exists only in Avenue: the count of cancelled spawns.
    pub(crate) spawns_cancelled: Cell<u64>,
    /// This exists only in Avenue: the count of guided paths.
    pub(crate) paths_guided: Cell<u64>,
    /// This exists only in Avenue: the count of keep-alives.
    pub(crate) keep_alives: Cell<u64>,
    // watercraft
    pub(crate) wm_ferry_instantiation_last_check: Cell<f32>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            mod_cars: RefCell::new(Vec::new()),
            spawns_cancelled: Cell::new(0),
            paths_guided: Cell::new(0),
            keep_alives: Cell::new(0),
            wm_ferry_instantiation_last_check: Cell::new(0.0),
        }
    };
}
