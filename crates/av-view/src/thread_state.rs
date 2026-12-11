//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::lot_configuration_editor::WinLotConfigurationEditor;
use crate::network_lot_editor::WinNetworkLotEditor;
use std::cell::Cell;

pub(crate) struct ThreadState {
    // lot_configuration_editor
    /// The lot editors this crate created, kept typed next to the window handles they are held through.
    pub(crate) lot_editors: av_iface::concrete_slot::ConcreteSlot<WinLotConfigurationEditor>,
    /// Flag recording whether static initialization has run.
    pub(crate) sb_static_init: Cell<bool>,
    // network_lot_editor
    /// The network lot editors this crate created, kept typed next to the window handles they are held through.
    pub(crate) network_lot_editors: av_iface::concrete_slot::ConcreteSlot<WinNetworkLotEditor>,
    // view3_d_win
    pub(crate) render_suppressed: Cell<bool>,
    // view_input_control_terrain_scrubber
    /// Brush strength increase rate (default 10.0).
    pub(crate) k_brush_strength_increase_rate: Cell<f32>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            lot_editors: av_iface::concrete_slot::ConcreteSlot::new(),
            sb_static_init: Cell::new(false),
            network_lot_editors: av_iface::concrete_slot::ConcreteSlot::new(),
            render_suppressed: Cell::new(false),
            k_brush_strength_increase_rate: Cell::new(10.0),
        }
    };
}
