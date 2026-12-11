//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::surface_water::SurfaceWater;
use crate::terrain::*;
use std::cell::RefCell;

pub(crate) struct ThreadState {
    // ste_overlay_manager
    pub(crate) s_overlays_to_draw: RefCell<Vec<u32>>,
    // ste_surface_water
    /// The surface waters this crate created, kept typed next to the interface the city publishes.
    pub(crate) surface_waters: av_iface::concrete_slot::ConcreteSlot<SurfaceWater>,
    // ste_terrain::j1_com
    /// The terrains this crate created, kept typed next to the interface the city publishes.
    pub(crate) terrains: av_iface::concrete_slot::ConcreteSlot<Terrain>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            s_overlays_to_draw: RefCell::new(Vec::new()),
            surface_waters: av_iface::concrete_slot::ConcreteSlot::new(),
            terrains: av_iface::concrete_slot::ConcreteSlot::new(),
        }
    };
}
