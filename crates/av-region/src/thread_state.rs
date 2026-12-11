//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::region::region::RegionSeams;
use std::cell::Cell;
use std::cell::RefCell;

pub(crate) struct ThreadState {
    // region::nation::sc4nation
    /// Directory that holds the installed regions.
    pub(crate) region_directory: RefCell<String>,
    /// Downloads directory inside the regions directory, with a trailing slash.
    pub(crate) region_download_directory: RefCell<String>,
    // region::region
    pub(crate) region_seams: Cell<RegionSeams>,
    // region::regional_city
    /// Whether the static initialisation has run.
    pub(crate) static_initialized: Cell<bool>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            region_directory: RefCell::new(String::new()),
            region_download_directory: RefCell::new(String::new()),
            region_seams: Cell::new(RegionSeams::DEFAULT),
            static_initialized: Cell::new(false),
        }
    };
}
