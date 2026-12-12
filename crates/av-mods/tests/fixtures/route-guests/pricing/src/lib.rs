//! A pricing package for the proof: before each inputs revision of the route slot is published it adds five minutes
//! (300,000 milli-cost) to one edge, the rail step out of cell (3,4) by +x at cell shift 5 (`100 * 40 + 3 * 4 + 2`),
//! which is the middle leg of the canonical fixture's route A. It changes the search objective only.

use avenue_mod_api::{CostDelta, Hook, Hooks, Registrar, RouteCostTransformEvent, SimView};

/// The tolled rail edge.
pub const TOLLED_EDGE: u32 = 4014;
/// Five minutes in milli-cost.
pub const TOLL_MS: i32 = 300_000;

#[derive(Default)]
pub struct Toll;

impl Hooks for Toll {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::RouteCostTransform);
    }

    fn route_cost_transform(&self, _view: &dyn SimView, _e: &RouteCostTransformEvent) -> Vec<CostDelta> {
        vec![CostDelta { edge: TOLLED_EDGE, delta_ms: TOLL_MS }]
    }
}

avenue_mod_api::export!(Toll);
