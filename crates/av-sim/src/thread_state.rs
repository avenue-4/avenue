//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::aura_simulator::DEVELOPER_TYPE_TO_BASE_AURA_INIT;
use crate::aura_simulator::DeveloperBaseAura;
use crate::crime_simulator::CrimeType;
use crate::demand_simulator::OrdEffect;
use crate::department_budget::DepartmentBudget;
use crate::department_budget::LineItem;
use crate::fire_plane_dispatch_source::FirePlaneDispatchSource;
use crate::police_helicopter_dispatch_source::PoliceHelicopterDispatchSource;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeMap;

pub(crate) struct ThreadState {
    // aura_simulator
    /// The base aura of each developer type, written when the simulator tunables are read and
    /// when a tax rate change takes effect.
    pub(crate) developer_type_to_base_aura: RefCell<[DeveloperBaseAura; 4]>,
    /// The timer history baseline shared by the idle step; it starts as {1024, 0}.
    pub(crate) timer_history_aura_baseline: Cell<[u32; 2]>,
    // crime_simulator
    /// The crime type table.
    pub(crate) crime_types: RefCell<Vec<CrimeType>>,
    // demand_simulator
    /// Ordinance effects, keyed by u32 id.
    pub(crate) ordinance_effect_map: RefCell<BTreeMap<u32, Vec<OrdEffect>>>,
    /// The link counter of demand creation from an exemplar (starts at zero).
    pub(crate) link_count: Cell<i32>,
    // department_budget
    /// The department budgets this crate created, kept typed next to the interface handles the budget simulator stores.
    pub(crate) department_budgets: av_iface::concrete_slot::ConcreteSlot<DepartmentBudget>,
    /// The line items this crate created, kept typed next to the interface handles a save hands back.
    pub(crate) line_items: av_iface::concrete_slot::ConcreteSlot<LineItem>,
    // fire_plane_dispatch_source
    /// The dispatch sources this crate created, kept typed next to the interface handle the simulator stores.
    pub(crate) plane_sources: av_iface::concrete_slot::ConcreteSlot<FirePlaneDispatchSource>,
    // flora_simulator
    /// Global list of flora type ids.
    pub(crate) flora_type_array: RefCell<Vec<u32>>,
    /// Global map from a flora family id to the flora type ids belonging to it.
    pub(crate) flora_family_map: RefCell<BTreeMap<u32, Vec<u32>>>,
    // landfill_developer
    pub(crate) k_level_tolerance_threshold: Cell<f32>,
    pub(crate) k_max_garbage_to_take_per_month: Cell<u32>,
    pub(crate) landfill_developer_k_move_with_terrain: Cell<bool>,
    pub(crate) k_cost_per_cell_height_change: Cell<f32>,
    pub(crate) landfill_developer_k_default_landfill_tile_cost: Cell<i64>,
    // landfill_zone
    /// Default landfill tile cost. It stays zero until the landfill developer reads its tunables, and is set through [`set_default_landfill_tile_cost`].
    pub(crate) landfill_zone_k_default_landfill_tile_cost: std::cell::Cell<u64>,
    /// Table of 16 entries of {mask, texture id, rotation}. It is mutable because updating surrounding tiles rerolls the rotation of entries whose texture id is 0x2fa0000.
    pub(crate) landfill_tile_rules: RefCell<[i32; 48]>,
    /// Whether landfill tiles move with the terrain (default true). The developer's sheet owns the tunable and sets it through [`set_move_with_terrain`].
    pub(crate) landfill_zone_k_move_with_terrain: std::cell::Cell<bool>,
    // path_finder
    /// Function-local timer history for the path finder. On first use it starts as {1024, 0}.
    pub(crate) timer_history_path_finder: Cell<[i32; 2]>,
    // police_helicopter_dispatch_source
    /// The dispatch sources this crate created, kept typed next to the interface handle the simulator stores.
    pub(crate) helicopter_sources: av_iface::concrete_slot::ConcreteSlot<PoliceHelicopterDispatchSource>,
    // traffic_simulator
    /// Inverse maximum speed table, 9 by 13 floats, zero until the tunable values are loaded.
    pub(crate) inverse_maximum_speed: RefCell<[[f32; 13]; 9]>,
    /// For each of the 9 travel types, whether traffic affects it. All start false.
    pub(crate) travel_type_affected_by_traffic: RefCell<[bool; 9]>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            developer_type_to_base_aura: RefCell::new(DEVELOPER_TYPE_TO_BASE_AURA_INIT),
            timer_history_aura_baseline: Cell::new([0x400, 0]),
            crime_types: RefCell::new(Vec::new()),
            ordinance_effect_map: RefCell::new(BTreeMap::new()),
            link_count: Cell::new(0),
            department_budgets: av_iface::concrete_slot::ConcreteSlot::new(),
            line_items: av_iface::concrete_slot::ConcreteSlot::new(),
            plane_sources: av_iface::concrete_slot::ConcreteSlot::new(),
            flora_type_array: RefCell::new(Vec::new()),
            flora_family_map: RefCell::new(BTreeMap::new()),
            k_level_tolerance_threshold: Cell::new(1.0),
            k_max_garbage_to_take_per_month: Cell::new(40000),
            landfill_developer_k_move_with_terrain: Cell::new(true),
            k_cost_per_cell_height_change: Cell::new(1.0),
            landfill_developer_k_default_landfill_tile_cost: Cell::new(0),
            landfill_zone_k_default_landfill_tile_cost: std::cell::Cell::new(0),
            landfill_tile_rules: RefCell::new([
                    0, 49348608, 0, 1, 55443456, 3, 2, 55443456, 2, 3, 49872896, 3, 4, 55443456, 1,
                    5, 55508992, 0, 6, 49872896, 2, 7, 50003968, 3, 8, 55443456, 0, 9, 49872896, 0,
                    10, 55508992, 2, 11, 50003968, 0, 12, 49872896, 1, 13, 50003968, 1, 14, 50003968, 2,
                    15, 49938432, 0,
                ]),
            landfill_zone_k_move_with_terrain: std::cell::Cell::new(true),
            timer_history_path_finder: Cell::new([0x400, 0]),
            helicopter_sources: av_iface::concrete_slot::ConcreteSlot::new(),
            inverse_maximum_speed: RefCell::new([[0.0; 13]; 9]),
            travel_type_affected_by_traffic: RefCell::new([false; 9]),
        }
    };
}
