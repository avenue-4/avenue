//! The ordered cost transforms of a route slot (docs/WASM-PROVIDER-CONTRACT.md section 5, "Cost transforms"): the
//! adjustment lists the mods answered on the game thread (`RouteCostTransform`), composed against the costs of one
//! inputs revision before its dynamic pages are published.
//!
//! Projection schema 1 publishes one cost per cell and travel type (the step cost of entering the cell with that
//! type), and every step edge leaving the cell with that type costs it. An adjustment names a step edge; it moves the
//! published cost the edge reads. Composition, per mod in load order, with a checked signed 64-bit accumulator over
//! the published integer milli-cost:
//!
//! - an edge that is not a step edge of the revision's topology (no such cell, type or exit side, a jump, or a cell
//!   with no published cost for the type) refuses that mod's list;
//! - two adjustments of one mod that land on one published cost refuse its list (each cost at most once per mod);
//! - an accumulator that overflows, or a cost that would leave `0..u32::MAX` after the mod's stage (negative, or past
//!   what a page carries), refuses its list.
//!
//! A refused list changes nothing, so the costs never hold half a mod's pricing; the next mod composes on what the
//! accepted ones made. Pricing moves the objective only: the game's own costs, accounting and money are untouched.

use std::collections::BTreeMap;

use avenue_mod_api::CostDelta;
use avenue_mod_api::provider::graph::{EDGES_PER_CELL, FIRST_JUMP, TRAVEL_TYPES};

use super::super::snapshot::SnapshotWorld;
use super::pages::entry_cost;

/// One mod's adjustments as the game thread gathered them: its id and its list, sorted by edge, each edge once.
pub(crate) type CostAnswer = (String, Vec<CostDelta>);

/// The composed costs of one revision, by `(cell key, travel type)`: only the costs some accepted list moved.
pub(crate) type Costs = BTreeMap<(u32, u8), u32>;

/// What a composition made: the adjusted costs and one line per refused list.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Composed {
    pub costs: Costs,
    pub refused: Vec<String>,
}

/// Composes `answers` in their order against the costs `world` publishes.
pub(crate) fn compose(world: &SnapshotWorld, answers: &[CostAnswer]) -> Composed {
    let mut composed = Composed::default();
    for (owner, deltas) in answers {
        match stage(world, &composed.costs, deltas) {
            Ok(moved) => composed.costs.extend(moved),
            Err(why) => composed.refused.push(format!("the cost adjustments of {owner} were refused: {why}")),
        }
    }
    composed
}

/// One mod's stage over the costs so far: the costs it moves, or why its whole list is refused.
fn stage(world: &SnapshotWorld, so_far: &Costs, deltas: &[CostDelta]) -> Result<Costs, String> {
    let mut moved = Costs::new();
    for delta in deltas {
        let (entry, base) = published(world, delta.edge)?;
        if moved.contains_key(&entry) {
            return Err(format!("edge {} moves a cost another of its adjustments already moved", delta.edge));
        }
        let current = so_far.get(&entry).copied().unwrap_or(base);
        let cost = i64::from(current)
            .checked_add(i64::from(delta.delta_ms))
            .ok_or_else(|| format!("edge {} overflows", delta.edge))?;
        if cost < 0 {
            return Err(format!("edge {} would cost {cost} ms, below zero", delta.edge));
        }
        let cost = u32::try_from(cost)
            .ok()
            .filter(|&cost| cost < u32::MAX)
            .ok_or_else(|| format!("edge {} overflows the published cost ({cost} ms)", delta.edge))?;
        moved.insert(entry, cost);
    }
    Ok(moved)
}

/// The published cost edge `edge` reads, with its `(cell key, travel type)`; why it has none otherwise.
fn published(world: &SnapshotWorld, edge: u32) -> Result<((u32, u8), u32), String> {
    let unknown = |what: &str| format!("edge {edge} is unknown ({what})");
    let (key, slot) = (edge / EDGES_PER_CELL, edge % EDGES_PER_CELL);
    if slot >= FIRST_JUMP {
        return Err(unknown("a jump has no published cost"));
    }
    let (travel, side) = (slot / 4, slot % 4);
    debug_assert!(travel < TRAVEL_TYPES);
    let m = &world.mirror;
    let (x, z) = ((key >> m.cell_shift) as i32, (key & ((1 << m.cell_shift) - 1)) as i32);
    let map = m.map_rect;
    let record = (x >= map.x1.max(0) && x <= map.x2 && z >= map.y1.max(0) && z <= map.y2)
        .then(|| m.cells.get(key as usize))
        .flatten()
        .ok_or_else(|| unknown("no such cell"))?;
    let mask = record.connection_masks[travel as usize];
    if !(0..4).any(|from| mask >> (side + from * 4) & 1 != 0) {
        return Err(unknown("no such step"));
    }
    let base = entry_cost(world, x, z, travel as usize).ok_or_else(|| unknown("no published cost"))?;
    Ok(((key, travel as u8), base))
}
