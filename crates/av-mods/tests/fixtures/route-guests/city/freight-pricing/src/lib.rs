//! The pricing package of the city-level proof: before each inputs revision of the route slot is published it adds
//! five minutes (300,000 milli-cost) to one edge, the freight rail step out of the switch X1 = (3,4) by +x in a city
//! of at most 256 cells per side (cell shift 8: `(3 << 8 | 4) * 40 + 5 * 4 + 2`). That is the middle leg of the proof
//! city's route A. It changes the search objective only.

use avenue_mod_api::{CostDelta, Hook, Hooks, Registrar, RouteCostTransformEvent, SimView};

/// The tolled freight rail edge.
pub const TOLLED_EDGE: u32 = 30_902;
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
