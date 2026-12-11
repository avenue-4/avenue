//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::view_utilities::ViewUtilitiesCell;

pub(crate) struct ThreadState {
    // view_utilities
    /// The view-utilities cells this crate created, kept typed next to the interface the services publish.
    pub(crate) cells: av_iface::concrete_slot::ConcreteSlot<ViewUtilitiesCell>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            cells: av_iface::concrete_slot::ConcreteSlot::new(),
        }
    };
}
