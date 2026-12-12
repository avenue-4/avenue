//! An adversarial provider for the proof: it holds `traffic.routes@1` but answers every trip with `Delegate`, so the
//! game's own algorithm does all the work. The proof suite must reject it.

use avenue_mod_api::provider::sdk::{ProviderError, Route, RouteWriter, TrafficRoutes, TrafficWorld, Trip};
use avenue_mod_api::{Hooks, Registrar, SystemSpec};

#[derive(Default)]
pub struct Claim;

impl Hooks for Claim {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "router", replaces: Some("traffic.routes@1") });
    }
}

#[derive(Default)]
pub struct Delegator;

impl TrafficRoutes for Delegator {
    fn solve(
        &mut self,
        _world: &dyn TrafficWorld,
        trips: &[Trip],
        out: &mut dyn RouteWriter,
    ) -> Result<(), ProviderError> {
        for trip in trips {
            out.push(trip.id, Route::Delegate)?;
        }
        Ok(())
    }
}

avenue_mod_api::export!(Claim, provider = Delegator);
