//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::demolition::LotDemolishedData;
use crate::prop_manager::PropManagerStatics;
use framework::libcxx::UnorderedSet;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeSet;

pub(crate) struct ThreadState {
    // city2
    /// Reentrancy counter for the region thumbnail writer, kept as a function-local static.
    pub(crate) thumbnail_reentrancy: Cell<i32>,
    // demolition
    /// The demolition blocks this crate created, kept typed next to the generic handle a message carries.
    pub(crate) lot_demolished_data: av_iface::concrete_slot::ConcreteSlot<LotDemolishedData>,
    // dispatch_vehicle_view
    /// The last handle issued when tracking an occupant.
    pub(crate) n_current_handle: Cell<u32>,
    // feature_manager
    /// Bitmask of installed expansion packs. Bit i is set when expansion resource i was found at static init.
    pub(crate) eps_installed: Cell<u32>,
    /// Set of enabled feature ids, kept sorted.
    pub(crate) feature_set: RefCell<BTreeSet<u32>>,
    /// The static shutdown callback registered at static init, waiting for the app (see the
    /// module notes).
    pub(crate) pending_shutdown: Cell<bool>,
    // lot_configuration_manager
    /// Set of family IDs, with a max load factor of 1.0.
    pub(crate) lot_configuration_family_id_set: RefCell<UnorderedSet<u32>>,
    /// Preferences detail the statics were initialized with.
    pub(crate) static_init_detail: Cell<u8>,
    // obliterate_city
    /// Cluster window width, default 8.
    pub(crate) k_cluster_window_width: Cell<i32>,
    /// Smoke-screen formation time, 250000 µs.
    pub(crate) k_smoke_screen_formation_time: Cell<i32>,
    /// Maximum seconds before total blow-up; zero-initialised.
    pub(crate) k_max_secs_before_total_blow_up: Cell<f32>,
    // prop_manager
    pub(crate) statics: RefCell<PropManagerStatics>,
    // traffic_network_map
    /// The fallback the lane tick query returns when no tile info is found (zeroed each time).
    pub(crate) lane_tick_bad_result: Cell<u32>,
    /// The fallback the autos-per-second query returns when no tile info is found (never zeroed).
    pub(crate) autos_per_second_bad_result: Cell<f32>,
    /// The fallback the automata count query returns when no tile info is found (zeroed each time).
    pub(crate) automata_count_bad_result: Cell<u32>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = {
        ThreadState {
            thumbnail_reentrancy: Cell::new(0),
            lot_demolished_data: av_iface::concrete_slot::ConcreteSlot::new(),
            n_current_handle: Cell::new(0),
            eps_installed: Cell::new(0),
            feature_set: RefCell::new(BTreeSet::new()),
            pending_shutdown: Cell::new(false),
            lot_configuration_family_id_set: RefCell::new(UnorderedSet::new()),
            static_init_detail: Cell::new(0),
            k_cluster_window_width: Cell::new(8),
            k_smoke_screen_formation_time: Cell::new(250_000),
            k_max_secs_before_total_blow_up: Cell::new(0.0),
            statics: RefCell::new(PropManagerStatics::default()),
            lane_tick_bad_result: Cell::new(0),
            autos_per_second_bad_result: Cell::new(0.0),
            automata_count_bad_result: Cell::new(0),
        }
    };
}
