//! A route provider that minimises travel time: it replaces `traffic.routes@1` and answers each trip with the legal
//! path of least published cost, ties broken by the lexicographically smallest edge list. Written against the public
//! SDK only.
//!
//! The search is Dijkstra over "the last edge taken" (an edge fixes the cell, the travel type and the side the
//! traveller arrives by, which is what turn and transfer legality depend on).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use avenue_mod_api::provider::sdk::{
    Edge, EdgeId, FindPath, Found, JUMP_MODE, NodeId, ProviderError, RouteWriter, SingleTrip, TrafficRoutes,
    TrafficWorld, Trip,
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

/// Whether the trip may use `edge`; the first edge must also be one of the trip's start modes.
fn usable(trip: &Trip, edge: &Edge, first: bool) -> bool {
    if !edge.allowed {
        return false;
    }
    if edge.mode == JUMP_MODE {
        return !first;
    }
    let bit = 1u16.checked_shl(u32::from(edge.mode)).unwrap_or(0);
    let modes = if first { trip.start_modes & trip.allowed_modes } else { trip.allowed_modes };
    modes & bit != 0
}

/// The least-time search.
#[derive(Default)]
pub struct Fastest;

impl FindPath for Fastest {
    fn find_path(
        &mut self,
        world: &dyn TrafficWorld,
        trip: &Trip,
        path: &mut Vec<EdgeId>,
    ) -> Result<Found, ProviderError> {
        let limit = trip.max_edges as usize;
        let mut best: BTreeMap<EdgeId, (u64, Vec<EdgeId>)> = BTreeMap::new();
        let mut heap: BinaryHeap<Reverse<(u64, Vec<EdgeId>, NodeId)>> = BinaryHeap::new();
        for &start in world.starts(trip) {
            for edge in world.outgoing(start) {
                if !usable(trip, edge, true) || limit == 0 {
                    continue;
                }
                let cost = u64::from(edge.cost_ms);
                let walked = vec![edge.id];
                if best.get(&edge.id).is_none_or(|known| (cost, &walked) < (known.0, &known.1)) {
                    best.insert(edge.id, (cost, walked.clone()));
                    heap.push(Reverse((cost, walked, edge.to)));
                }
            }
        }
        while let Some(Reverse((cost, walked, at))) = heap.pop() {
            let last = *walked.last().expect("a label holds at least one edge");
            if best.get(&last).is_some_and(|known| (known.0, &known.1) < (cost, &walked)) {
                continue;
            }
            if world.is_goal(trip, at) {
                path.extend(walked);
                return Ok(Found::Path);
            }
            if walked.len() >= limit {
                continue;
            }
            for edge in world.outgoing(at) {
                if !usable(trip, edge, false) || !world.may_follow(last, edge.id) {
                    continue;
                }
                let next = cost + u64::from(edge.cost_ms);
                let mut longer = walked.clone();
                longer.push(edge.id);
                if best.get(&edge.id).is_none_or(|known| (next, &longer) < (known.0, &known.1)) {
                    best.insert(edge.id, (next, longer.clone()));
                    heap.push(Reverse((next, longer, edge.to)));
                }
            }
        }
        Ok(Found::Unreachable)
    }
}

/// The provider the module exports.
pub struct Routes(SingleTrip<Fastest>);

impl Default for Routes {
    fn default() -> Self {
        Routes(SingleTrip(Fastest))
    }
}

impl TrafficRoutes for Routes {
    fn solve(
        &mut self,
        world: &dyn TrafficWorld,
        trips: &[Trip],
        out: &mut dyn RouteWriter,
    ) -> Result<(), ProviderError> {
        self.0.solve(world, trips, out)
    }
}

avenue_mod_api::export!(Router, provider = Routes);
