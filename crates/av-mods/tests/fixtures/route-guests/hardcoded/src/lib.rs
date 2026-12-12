//! An adversarial provider for the proof: it answers every trip with one fixed edge list, the time-best route of the
//! canonical fixture (cell shift 5: bus out of (2,4), rail out of (3,4), bus out of (4,4), each by +x). It passes the
//! canonical case and nothing else; the proof suite must reject it.

use avenue_mod_api::provider::sdk::{EdgeId, ProviderError, Route, RouteWriter, TrafficRoutes, TrafficWorld, Trip};
use avenue_mod_api::{Hooks, Registrar, SystemSpec};

/// The canonical route A: `key * 40 + type * 4 + side` with keys 68, 100 and 132.
const ROUTE_A: [EdgeId; 3] = [EdgeId(2730), EdgeId(4014), EdgeId(5290)];

#[derive(Default)]
pub struct Claim;

impl Hooks for Claim {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "router", replaces: Some("traffic.routes@1") });
    }
}

#[derive(Default)]
pub struct Fixed;

impl TrafficRoutes for Fixed {
    fn solve(
        &mut self,
        _world: &dyn TrafficWorld,
        trips: &[Trip],
        out: &mut dyn RouteWriter,
    ) -> Result<(), ProviderError> {
        for trip in trips {
            out.push(trip.id, Route::Path(&ROUTE_A))?;
        }
        Ok(())
    }
}

avenue_mod_api::export!(Claim, provider = Fixed);
