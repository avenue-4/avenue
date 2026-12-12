//! A route provider that minimises changes of travel type: among the legal paths of a trip it picks the one with the
//! fewest transfers, then the least published cost, then the smallest edge list. Authored on its own against the
//! public SDK documentation (`avenue_mod_api::provider::sdk`), sharing no code with any other provider.
//!
//! Search: a label-setting pass over edges. A label is (transfers, cost, edges); the open set is a plain vector
//! scanned for its minimum, which is enough for city-sized trips and keeps the module small.

use avenue_mod_api::provider::sdk::{
    EdgeId, JUMP_MODE, NodeId, ProviderError, Route, RouteWriter, TrafficRoutes, TrafficWorld, Trip,
};
use avenue_mod_api::{Hooks, Registrar, SystemSpec};

/// Claims the route slot.
#[derive(Default)]
pub struct Claim;

impl Hooks for Claim {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "fewest-changes", replaces: Some("traffic.routes@1") });
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Label {
    transfers: u32,
    cost: u64,
    edges: Vec<EdgeId>,
    mode: u8,
    at: NodeId,
}

fn mode_allowed(mask: u16, mode: u8) -> bool {
    mode < 16 && mask >> mode & 1 == 1
}

/// The fewest-transfers provider.
#[derive(Default)]
pub struct FewestChanges;

impl FewestChanges {
    fn route(world: &dyn TrafficWorld, trip: &Trip) -> Option<Vec<EdgeId>> {
        let mut open: Vec<Label> = Vec::new();
        let mut settled: Vec<(EdgeId, u32, u64)> = Vec::new();
        for &node in world.starts(trip) {
            for edge in world.outgoing(node) {
                if edge.allowed
                    && edge.mode != JUMP_MODE
                    && mode_allowed(trip.start_modes & trip.allowed_modes, edge.mode)
                {
                    open.push(Label {
                        transfers: 0,
                        cost: u64::from(edge.cost_ms),
                        edges: vec![edge.id],
                        mode: edge.mode,
                        at: edge.to,
                    });
                }
            }
        }
        loop {
            let pick = (0..open.len()).min_by(|&a, &b| open[a].cmp(&open[b]))?;
            let label = open.swap_remove(pick);
            let last = label.edges[label.edges.len() - 1];
            if settled.iter().any(|&(edge, _, _)| edge == last) {
                continue;
            }
            settled.push((last, label.transfers, label.cost));
            if world.is_goal(trip, label.at) {
                return Some(label.edges);
            }
            if label.edges.len() as u32 >= trip.max_edges {
                continue;
            }
            for edge in world.outgoing(label.at) {
                let jump = edge.mode == JUMP_MODE;
                if !edge.allowed || (!jump && !mode_allowed(trip.allowed_modes, edge.mode)) {
                    continue;
                }
                if !world.may_follow(last, edge.id) || settled.iter().any(|&(done, _, _)| done == edge.id) {
                    continue;
                }
                let mode = if jump { label.mode } else { edge.mode };
                let changed = u32::from(mode != label.mode);
                let mut edges = label.edges.clone();
                edges.push(edge.id);
                open.push(Label {
                    transfers: label.transfers + changed,
                    cost: label.cost + u64::from(edge.cost_ms),
                    edges,
                    mode,
                    at: edge.to,
                });
            }
        }
    }
}

impl TrafficRoutes for FewestChanges {
    fn solve(
        &mut self,
        world: &dyn TrafficWorld,
        trips: &[Trip],
        out: &mut dyn RouteWriter,
    ) -> Result<(), ProviderError> {
        for trip in trips {
            let found = Self::route(world, trip);
            let answer = match &found {
                Some(edges) => Route::Path(edges),
                None => Route::Unreachable,
            };
            match out.push(trip.id, answer) {
                Ok(()) | Err(ProviderError::PathTooLong(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

avenue_mod_api::export!(Claim, provider = FewestChanges);
