//! The host's check of a provider's path against the batch mirror, before anything is written.
//!
//! The rules are those of projection schema 1 (the guest's `GraphCache::may_follow`): every edge exists in the
//! mirror, each step starts where the previous one arrived, a step may leave a cell only by a side the cell's mask
//! allows for the side the traveller entered from, and the travel type changes only at a transit switch. On top of
//! that the path starts in the request's start rectangle with an allowed start type, uses only allowed types, ends in
//! its goal rectangle and is no longer than the request's cap.
//!
//! A request rectangle is a lot grown by one cell on each side (past the map edge too). Its four corner cells are
//! diagonal to the lot: the game's own search never starts there (it seeds the cells sharing a side with the start
//! lot) nor arrives there (it arrives on a cell sharing a side with the end lot), so a path may neither leave from a
//! corner of its start rectangle nor arrive on a corner of its goal rectangle.

use avenue_mod_api::provider::graph::{Edge, TRAVEL_TYPES};
use avenue_mod_api::provider::schema::{MAX_PATH_EDGES, RouteRect, RouteRequest};

use super::super::snapshot::NetworkMirror;
use crate::path_finder::{K_DX, K_DZ};

/// One cell of a validated path and the travel type the route is labelled with there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PathNode {
    pub x: i32,
    pub z: i32,
    pub travel: u8,
}

/// A path the validator accepted: its cells in travel order, the start first and the arrival last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidPath {
    pub nodes: Vec<PathNode>,
}

impl ValidPath {
    /// The cell the path arrives at.
    pub(crate) fn arrival(&self) -> (i32, i32) {
        let last = self.nodes.last().expect("a valid path has a start");
        (last.x, last.z)
    }
}

/// Why a provider's path was refused. `at` is the index of the offending edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathFault {
    Empty,
    TooLong(usize),
    UnknownEdge(u32),
    Discontinuous {
        at: usize,
    },
    IllegalTurn {
        at: usize,
    },
    IllegalTransfer {
        at: usize,
    },
    ModeNotAllowed {
        at: usize,
    },
    StartOutside,
    GoalOutside,
    /// The path leaves from a corner cell of its start rectangle, diagonal to the start lot.
    DiagonalStart,
    /// The path arrives on a corner cell of its goal rectangle, diagonal to the end lot.
    DiagonalArrival,
}

/// Checks `edges` for `request` against `mirror`.
///
/// # Errors
/// The first rule the path breaks, as a [`PathFault`].
pub(crate) fn validate(mirror: &NetworkMirror, request: &RouteRequest, edges: &[u32]) -> Result<ValidPath, PathFault> {
    if edges.is_empty() {
        return Err(PathFault::Empty);
    }
    let cap = (request.max_edges as usize).min(MAX_PATH_EDGES);
    if edges.len() > cap {
        return Err(PathFault::TooLong(edges.len()));
    }
    let mut nodes = Vec::with_capacity(edges.len() + 1);
    // Where the previous edge arrived: the cell, the side it entered by (none after a jump) and its type.
    let mut arrived: Option<((i32, i32), Option<u8>, u8)> = None;
    for (at, &id) in edges.iter().enumerate() {
        let edge = Edge::of(id);
        let (x, z) = cell_of(mirror, edge.key()).ok_or(PathFault::UnknownEdge(id))?;
        let travel = match (edge, arrived) {
            (Edge::Step { travel, side, .. }, _) => {
                if u32::from(travel) >= TRAVEL_TYPES || !leaves(mirror, edge.key(), travel, side) {
                    return Err(PathFault::UnknownEdge(id));
                }
                travel
            }
            (Edge::Jump { index, .. }, _) if index != 0 || tunnel(mirror, edge.key()).is_none() => {
                return Err(PathFault::UnknownEdge(id));
            }
            (Edge::Jump { .. }, Some((_, _, travel))) => travel,
            // A jump has no travel type of its own: it cannot open a path.
            (Edge::Jump { .. }, None) => return Err(PathFault::ModeNotAllowed { at }),
        };
        match arrived {
            None => {
                if !in_rect(&request.start, x, z) {
                    return Err(PathFault::StartOutside);
                }
                if corner(&request.start, x, z) {
                    return Err(PathFault::DiagonalStart);
                }
                if request.start_types >> travel & 1 == 0 {
                    return Err(PathFault::ModeNotAllowed { at });
                }
            }
            Some((cell, entry, previous)) => {
                if cell != (x, z) {
                    return Err(PathFault::Discontinuous { at });
                }
                if let (Edge::Step { side, .. }, Some(entry)) = (edge, entry) {
                    if travel != previous && switch_at(mirror, edge.key()) == 0 {
                        return Err(PathFault::IllegalTransfer { at });
                    }
                    let mask = mirror.cells[edge.key() as usize].connection_masks[usize::from(travel)];
                    if mask >> (u32::from(side) + u32::from(entry) * 4) & 1 == 0 {
                        return Err(PathFault::IllegalTurn { at });
                    }
                }
            }
        }
        if request.allowed_types >> travel & 1 == 0 {
            return Err(PathFault::ModeNotAllowed { at });
        }
        if let Edge::Jump { .. } = edge {
            let t = tunnel(mirror, edge.key()).expect("checked above");
            if t.travel_type_mask >> travel & 1 == 0 {
                return Err(PathFault::ModeNotAllowed { at });
            }
        }
        nodes.push(PathNode { x, z, travel });
        let next = match edge {
            Edge::Step { side, .. } => {
                let (nx, nz) = (x + K_DX[usize::from(side)], z + K_DZ[usize::from(side)]);
                ((nx, nz), Some((side + 2) % 4))
            }
            Edge::Jump { .. } => {
                let t = tunnel(mirror, edge.key()).expect("checked above");
                ((i32::from(t.other_x), i32::from(t.other_z)), None)
            }
        };
        if !on_map(mirror, next.0.0, next.0.1) {
            return Err(if at + 1 == edges.len() {
                PathFault::GoalOutside
            } else {
                PathFault::Discontinuous { at: at + 1 }
            });
        }
        arrived = Some((next.0, next.1, travel));
    }
    let ((x, z), _, travel) = arrived.expect("at least one edge");
    if !in_rect(&request.goal, x, z) {
        return Err(PathFault::GoalOutside);
    }
    if corner(&request.goal, x, z) {
        return Err(PathFault::DiagonalArrival);
    }
    nodes.push(PathNode { x, z, travel });
    Ok(ValidPath { nodes })
}

/// The map cell of `key`, if the key is one.
fn cell_of(mirror: &NetworkMirror, key: u32) -> Option<(i32, i32)> {
    let shift = mirror.cell_shift;
    if key as usize >= mirror.cells.len() || shift >= 16 {
        return None;
    }
    let (x, z) = ((key >> shift) as i32, (key & ((1 << shift) - 1)) as i32);
    on_map(mirror, x, z).then_some((x, z))
}

pub(super) fn on_map(mirror: &NetworkMirror, x: i32, z: i32) -> bool {
    let m = mirror.map_rect;
    m.x1 <= x && m.y1 <= z && m.x2 >= x && m.y2 >= z
}

fn in_rect(rect: &RouteRect, x: i32, z: i32) -> bool {
    (i32::from(rect.x1)..=i32::from(rect.x2)).contains(&x) && (i32::from(rect.z1)..=i32::from(rect.z2)).contains(&z)
}

/// Whether the cell `(x, z)` of `rect` is one of its four corners: on an x edge and a z edge at once.
fn corner(rect: &RouteRect, x: i32, z: i32) -> bool {
    (x == i32::from(rect.x1) || x == i32::from(rect.x2)) && (z == i32::from(rect.z1) || z == i32::from(rect.z2))
}

/// Whether a traveller of `travel` may leave cell `key` by `side` from some entry side.
fn leaves(mirror: &NetworkMirror, key: u32, travel: u8, side: u8) -> bool {
    let mask = mirror.cells[key as usize].connection_masks[usize::from(travel)];
    (0..4).any(|from| mask >> (u32::from(side) + from * 4) & 1 != 0)
}

fn switch_at(mirror: &NetworkMirror, key: u32) -> u32 {
    mirror.transit_switch_keys.get(key as usize).copied().unwrap_or(0)
}

fn tunnel(mirror: &NetworkMirror, key: u32) -> Option<&super::super::TunnelInfo> {
    let i = mirror.tunnels.binary_search_by_key(&key, |t| t.0).ok()?;
    Some(&mirror.tunnels[i].1)
}
