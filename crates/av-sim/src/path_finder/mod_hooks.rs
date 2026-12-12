//! Built only when a mod is loaded, when the path search reports a found route (result 0 or 1). It is made from plain reads of the search's nodes. The commuters are the search's density, and each route cell carries its travel type, so a traffic mod drives only the car part of the trip.

use avenue_mod_api::{CellXZ, CommuteTripEvent, Edge, EdgeDensityEvent, EdgeTableEvent, Hook, TripGoalCostEvent};

use super::{PathFinderState, PathWorld};
use framework::cast::*;

impl<W: PathWorld> PathFinderState<W> {
    /// The route of the last search, origin first: the goal's parent chain, reversed. Empty
    /// without a goal. The walk is bounded by the node count (a parent chain has no cycle, but a
    /// mod hook must never hang the game).
    pub fn mod_route(&self) -> Vec<CellXZ> {
        self.mod_route_with_modes().0
    }

    /// The route of the last search with each cell's travel type (the node's travel mode field),
    /// origin first.
    pub fn mod_route_with_modes(&self) -> (Vec<CellXZ>, Vec<u8>) {
        let mut route = Vec::new();
        let mut modes = Vec::new();
        let mut cur = self.goal;
        let nodes = &self.nodes.nodes;
        while let Some(n) = cur {
            let Some(node) = nodes.get(n as usize) else { break };
            if route.len() > nodes.len() {
                break;
            }
            route.push(CellXZ { x: i32::from(node.x), z: i32::from(node.z) });
            modes.push(node.travel_type);
            cur = node.parent;
        }
        route.reverse();
        modes.reverse();
        (route, modes)
    }

    /// The trip of a finished search (`result` 0 or 1) as the event of the world's `commute_trip` hook.
    pub fn mod_commute_trip(&self, result: i32) -> CommuteTripEvent {
        let found = result == 1;
        let (route, modes) = if found { self.mod_route_with_modes() } else { (Vec::new(), Vec::new()) };
        let (s, e) = (self.start_rect, self.end_rect);
        let origin = route.first().copied().unwrap_or(CellXZ { x: s.x1, z: s.y1 });
        let destination = route.last().copied().unwrap_or(CellXZ { x: e.x1, z: e.y1 });
        let cost = self.goal.filter(|_| found).and_then(|g| self.nodes.nodes.get(g as usize)).map_or(0.0, |n| n.cost);
        CommuteTripEvent { origin, destination, found, route, modes, commuters: self.traffic_density, cost }
    }

    /// The cost kept for the trip of a found search: either the mod's answer from the world's `trip_goal_cost` hook, or `original`. Only called when a mod is loaded.
    pub fn mod_commute_cost(&self, original: f32) -> f32 {
        if !self.world.mods_active() {
            return original;
        }
        self.world
            .trip_goal_cost(|| {
                let t = self.mod_commute_trip(1);
                TripGoalCostEvent {
                    origin: t.origin,
                    destination: t.destination,
                    route: t.route,
                    modes: t.modes,
                    commuters: t.commuters,
                    cost: original,
                }
            })
            .unwrap_or(original)
    }
}

/// The travel type of cars in the traffic simulator's tables (TrafficSimulator `TravelType` 1).
const TRAVEL_CAR: u32 = 1;

/// For a traffic mod: the entry -> exit table of the car traffic of cell (x, z), with what the mods answer. `original`
/// holds the entry's values. Returns `None` when nothing changes: other travel types, no mod listening to the table or
/// pair hook, or nothing answered.
/// The gate is two relaxed loads ([`av_mods::site::wants`]): a run where no mod listens sets up no call at all.
/// A whole-cell `EdgeTable` answer comes first: the first complete table in load order is the cell, taken as is for a
/// forward read and transposed once for a reverse one, and no pair is asked. Only when every table provider declines
/// (or none listens) are the sixteen per-pair `EdgeDensity` events raised, asked with `both = false`; the reverse table
/// swaps from and to. A pair the mod answers `None` for keeps the original's value. A pair answer is rounded half to
/// even and saturated to u16 (a table holds whole numbers already).
pub fn mod_edge_density(x: u16, z: u16, travel: u32, rev: bool, original: &[[u16; 4]; 4]) -> Option<[[u16; 4]; 4]> {
    if travel != TRAVEL_CAR {
        return None;
    }
    let (tables, pairs) = (av_mods::site::wants(Hook::EdgeTable), av_mods::site::wants(Hook::EdgeDensity));
    if !tables && !pairs {
        return None;
    }
    let cell = CellXZ { x: i32::from(x), z: i32::from(z) };
    if tables && let Some(table) = av_mods::site::edge_table(|| EdgeTableEvent { cell, travel: 1 }) {
        return Some(if rev { std::array::from_fn(|from| std::array::from_fn(|to| table[to][from])) } else { table });
    }
    if !pairs {
        return None;
    }
    let mut table = *original;
    let mut answered = false;
    #[allow(clippy::needless_range_loop, reason = "the indices are the edge ids passed to Edge::from_index")]
    for from in 0..4 {
        #[allow(clippy::needless_range_loop, reason = "the indices are the edge ids passed to Edge::from_index")]
        for to in 0..4 {
            let (Some(f), Some(t)) = (Edge::from_index(from), Edge::from_index(to)) else { continue };
            let (f, t) = if rev { (t, f) } else { (f, t) };
            let answer =
                av_mods::site::edge_density(|| EdgeDensityEvent { cell, from: f, to: t, travel: 1, both: false });
            if let Some(v) = answer {
                // `as` saturates for floats (NaN -> 0).
                table[from][to] = v.round_ties_even().trunc_sat::<u16>();
                answered = true;
            }
        }
    }
    answered.then_some(table)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_goal_cost;
