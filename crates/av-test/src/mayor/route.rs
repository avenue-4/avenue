//! Routing for the mayor robot's brain: A* over the mind map for roads, power lines and pipes,
//! and the split of a path into the straight drags a player makes. The network tool drags
//! straight lines that walk one axis at a time, so a bent drag is several segments. Test-only code.

use framework::cast::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::mind::{DIRS, Mind};

/// Costs are integers (tenths of a cell).
pub type Cost = u32;

/// The cost of a move between two adjacent cells, or `None` when the move is not allowed.
pub type StepFn<'a> = Box<dyn Fn(&Mind, (i32, i32), (i32, i32)) -> Option<Cost> + 'a>;

/// What a route may cross and what it costs. `step(m, from, to)` is None for a forbidden move
/// and the move's cost (>= `min_step`) otherwise; `turn` is added at every change of direction
/// (straight drags are cheaper to build and read: a player drags lines).
pub struct Router<'a> {
    pub mind: &'a Mind,
    pub turn: Cost,
    pub min_step: Cost,
    pub step: StepFn<'a>,
}

impl Router<'_> {
    /// The cheapest path from any of `starts` to a cell where `goal` holds, both ends included;
    /// None when there is none within `max_cells` expanded states.
    pub fn find(
        &self,
        starts: &[(i32, i32)],
        goal: &dyn Fn(i32, i32) -> bool,
        max_cells: usize,
    ) -> Option<Vec<(i32, i32)>> {
        let m = self.mind;
        let n = m.cells.len();
        // State = cell * 5 + incoming direction (4 = none).
        let mut best = vec![Cost::MAX; n * 5];
        let mut prev = vec![u32::MAX; n * 5];
        let mut heap = BinaryHeap::new();
        // The heuristic: the Manhattan distance to the nearest goal is unknown in general (a
        // predicate), so plain Dijkstra with a tie-break on insertion order: deterministic.
        let mut order = 0u64;
        for &(x, z) in starts {
            if !m.inb(x, z) {
                continue;
            }
            let s = m.idx(x, z) * 5 + 4;
            if best[s] > 0 {
                best[s] = 0;
                heap.push(Reverse((0 as Cost, order, s.trunc::<u32>())));
                order += 1;
            }
        }
        let mut expanded = 0usize;
        while let Some(Reverse((c, _, s))) = heap.pop() {
            let s = s as usize;
            if c > best[s] {
                continue;
            }
            let cell = s / 5;
            let dir_in = s % 5;
            let (x, z) = ((cell.trunc::<i32>()) % m.w, (cell.trunc::<i32>()) / m.w);
            if goal(x, z) {
                let mut path = vec![(x, z)];
                let mut cur = s;
                while prev[cur] != u32::MAX {
                    cur = prev[cur] as usize;
                    let cc = cur / 5;
                    path.push(((cc.trunc::<i32>()) % m.w, (cc.trunc::<i32>()) / m.w));
                }
                path.reverse();
                return Some(path);
            }
            expanded += 1;
            if expanded > max_cells {
                return None;
            }
            for (d, (dx, dz)) in DIRS.iter().enumerate() {
                let (nx, nz) = (x + dx, z + dz);
                if !m.inb(nx, nz) {
                    continue;
                }
                let Some(sc) = (self.step)(m, (x, z), (nx, nz)) else { continue };
                let turn = if dir_in != 4 && dir_in != d { self.turn } else { 0 };
                let nc = c.saturating_add(sc.max(self.min_step)).saturating_add(turn);
                let ns = m.idx(nx, nz) * 5 + d;
                if nc < best[ns] {
                    best[ns] = nc;
                    prev[ns] = s.trunc::<u32>();
                    heap.push(Reverse((nc, order, ns.trunc::<u32>())));
                    order += 1;
                }
            }
        }
        None
    }
}

/// A path's maximal straight runs, as (start, end) cells. A path of one cell is one run of one
/// cell.
pub fn straight_runs(path: &[(i32, i32)]) -> Vec<((i32, i32), (i32, i32))> {
    if path.is_empty() {
        return vec![];
    }
    if path.len() == 1 {
        return vec![(path[0], path[0])];
    }
    let mut out = vec![];
    let mut start = path[0];
    let dir = |a: (i32, i32), b: (i32, i32)| (b.0 - a.0, b.1 - a.1);
    let mut d = dir(path[0], path[1]);
    for i in 1..path.len() - 1 {
        let nd = dir(path[i], path[i + 1]);
        if nd != d {
            out.push((start, path[i]));
            start = path[i];
            d = nd;
        }
    }
    out.push((start, *path.last().unwrap()));
    out
}

/// The cells of a straight run (inclusive), from `a` to `b`.
pub fn run_cells(a: (i32, i32), b: (i32, i32)) -> Vec<(i32, i32)> {
    let (dx, dz) = ((b.0 - a.0).signum(), (b.1 - a.1).signum());
    let n = (b.0 - a.0).abs().max((b.1 - a.1).abs());
    (0..=n).map(|i| (a.0 + dx * i, a.1 + dz * i)).collect()
}

#[cfg(test)]
mod tests;
