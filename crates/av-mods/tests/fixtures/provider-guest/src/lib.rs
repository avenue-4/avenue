//! The smallest route provider built with the SDK: it replaces `traffic.routes@1` and answers each trip with the
//! first legal path a breadth-first search finds in the published graph, unreachable when there is none.

use avenue_mod_api::provider::sdk::{
    EdgeId, FindPath, Found, NodeId, ProviderError, SingleTrip, TrafficRoutes, TrafficWorld, Trip,
};
use avenue_mod_api::{Hooks, Registrar, SystemSpec};

/// The hook side: it takes over the route slot.
#[derive(Default)]
pub struct Router;

impl Hooks for Router {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "router", replaces: Some("traffic.routes@1") });
    }
}

/// Breadth-first search over the local world, edges in id order.
#[derive(Default)]
pub struct Bfs;

impl FindPath for Bfs {
    fn find_path(
        &mut self,
        world: &dyn TrafficWorld,
        trip: &Trip,
        path: &mut Vec<EdgeId>,
    ) -> Result<Found, ProviderError> {
        let mut frontier: Vec<(NodeId, Vec<EdgeId>)> = world.starts(trip).iter().map(|&n| (n, Vec::new())).collect();
        let mut seen: Vec<NodeId> = frontier.iter().map(|(node, _)| *node).collect();
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for (node, walked) in frontier {
                if world.is_goal(trip, node) {
                    path.extend(walked);
                    return Ok(Found::Path);
                }
                for edge in world.outgoing(node) {
                    let legal = walked.last().is_none_or(|&prev| world.may_follow(prev, edge.id));
                    if edge.allowed && legal && !seen.contains(&edge.to) {
                        seen.push(edge.to);
                        let mut longer = walked.clone();
                        longer.push(edge.id);
                        next.push((edge.to, longer));
                    }
                }
            }
            frontier = next;
        }
        Ok(Found::Unreachable)
    }
}

/// The provider the module exports.
pub struct Routes(SingleTrip<Bfs>);

impl Default for Routes {
    fn default() -> Self {
        Routes(SingleTrip(Bfs))
    }
}

impl TrafficRoutes for Routes {
    fn solve(
        &mut self,
        world: &dyn TrafficWorld,
        trips: &[Trip],
        out: &mut dyn avenue_mod_api::provider::sdk::RouteWriter,
    ) -> Result<(), ProviderError> {
        self.0.solve(world, trips, out)
    }
}

avenue_mod_api::export!(Router, provider = Routes);
