//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::construction_occupant::ConstructionStatics;
use crate::load_save_help_extra::RegionalCityClass;
use std::cell::RefCell;

pub(crate) struct ThreadState {
    // construction_occupant
    pub(crate) statics: RefCell<ConstructionStatics>,
    // load_save_help_extra
    pub(crate) regional_city_class: std::cell::Cell<Option<RegionalCityClass>>,
    // utility
    /// B0407: how many `sc4_snapshot_scope`s are open on this thread (the snapshots are taken on
    /// the game thread).
    pub(crate) snapshot_scope_depth: std::cell::Cell<u32>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = {
        ThreadState {
            statics: RefCell::new(ConstructionStatics::default()),
            regional_city_class: std::cell::Cell::new(None),
            snapshot_scope_depth: std::cell::Cell::new(0),
        }
    };
}
