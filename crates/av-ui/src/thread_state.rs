//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::win_alert_border::WinAlertBorder;

pub(crate) struct ThreadState {
    // win_alert_border
    /// The alert borders this crate created, kept typed next to the window handles they are held through.
    pub(crate) alert_borders: av_iface::concrete_slot::ConcreteSlot<WinAlertBorder>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            alert_borders: av_iface::concrete_slot::ConcreteSlot::new(),
        }
    };
}
