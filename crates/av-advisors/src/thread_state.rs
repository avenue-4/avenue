//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::advice_api::LuaExtensionEntry;
use crate::advisor_city_planning::AdvisorCityPlanning;
use crate::advisor_system::AdvisorSystem;
use crate::my_sim::MySim;
use std::cell::Cell;
use std::cell::RefCell;

pub(crate) struct ThreadState {
    // advice
    /// Session counter, incremented by each constructor. It is per thread, not process-wide. The simulation runs all advices on one thread, so the sequence is the same there. Parallel tests no longer advance each other's counter between two advices.
    pub(crate) s_new_session_id: std::cell::Cell<i32>,
    // advice_api
    /// The global list of Lua extension entries, one per thread.
    pub(crate) g_lua_extensions: std::cell::RefCell<Vec<LuaExtensionEntry>>,
    /// Whether the static initialiser has already run on this thread.
    pub(crate) g_lua_extensions_ready: Cell<bool>,
    // advisor_city_planning
    /// The city planning advisors this crate created, kept typed next to the interface they are handed out as.
    pub(crate) city_planning_advisors: av_iface::concrete_slot::ConcreteSlot<AdvisorCityPlanning>,
    // advisor_hq
    /// The ten `Vec<u32>` group-list globals, in the order they are built at startup.
    pub(crate) group_vectors: RefCell<[Vec<u32>; 10]>,
    // advisor_system
    /// The advisor systems this crate created, kept typed next to the interface it publishes.
    pub(crate) advisor_systems: av_iface::concrete_slot::ConcreteSlot<AdvisorSystem>,
    // my_sim
    /// The sims this crate created, kept typed next to the interface they are handed out as.
    pub(crate) my_sims: av_iface::concrete_slot::ConcreteSlot<MySim>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = {
        ThreadState {
            s_new_session_id: std::cell::Cell::new(0),
            g_lua_extensions: std::cell::RefCell::new(Vec::new()),
            g_lua_extensions_ready: Cell::new(false),
            city_planning_advisors: av_iface::concrete_slot::ConcreteSlot::new(),
            group_vectors: RefCell::new(Default::default()),
            advisor_systems: av_iface::concrete_slot::ConcreteSlot::new(),
            my_sims: av_iface::concrete_slot::ConcreteSlot::new(),
        }
    };
}
