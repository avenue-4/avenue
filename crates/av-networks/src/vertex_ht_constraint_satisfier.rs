//! The height solver of the network tools: every vertex to solve has a range of feasible heights, equality, slope and smoothness constraints narrow the ranges by propagation, and Solve fixes one vertex at a time (the narrowest range first) until every vertex has a height.
//! Containers:
//! - the two `UnorderedMap<int, ...>` fields use `framework::libcxx::UnorderedMap`, because `PickASolution` and `GetNextSolvedVertexAndItsHeight` walk them, so the iteration order is libc++'s;
//! - sets of vertices are `BTreeSet<i32>`, which keeps ascending order;
//! - ordered lists are `Vec`: `push_back` appends, walks run front to back, and erasing in place keeps the order;
//! - equality sets are a `Vec<BTreeSet<i32>>`, and a set is named by its index where a pointer would be passed. The sets are disjoint, so each appears in the list once.

use av_iface::prelude::ctx;
use std::collections::BTreeSet;
use std::fmt::Write as _;

use framework::cast::*;
use framework::libcxx::UnorderedMap;

/// The slack allowed when a range ends up inverted: `min - max <= 0.01` collapses the range to `min` instead of failing.
pub const RANGE_TOLERANCE: f32 = 0.01;

/// Flags of `ToSolveVertInfo` (`flags`), by who sets them.
/// Set to `= 1` when a vertex is added to be solved, and `|= 1` when a range constraint is
/// inserted.
pub const FLAG_RANGE: u32 = 0x1;
/// `InsertPreferredValueConstraint`.
pub const FLAG_PREFERRED_VALUE: u32 = 0x2;
/// `InsertPreferredRangeConstraint`.
pub const FLAG_PREFERRED_RANGE: u32 = 0x4;
/// `InsertEqualityConstraint`; UpdateEqualityConstraints(int, float, ...) clears it.
pub const FLAG_EQUALITY: u32 = 0x8;
/// `InsertSlopeConstraint`.
pub const FLAG_SLOPE: u32 = 0x10;
/// `InsertSmoothnessConstraint`.
pub const FLAG_SMOOTHNESS: u32 = 0x20;
/// The vertex got its height (`PropagateRangeConstraintsOfVerts`, `PickASolution`).
pub const FLAG_SOLVED: u32 = 0x40;

/// tHtRange: a range of heights (8 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HtRange {
    pub min: f32,
    pub max: f32,
}

impl HtRange {
    /// Narrows `self` to `other`; `changed` is set when a bound moved. An empty result whose overshoot is within 0.01 collapses to `max = min` and still succeeds.
    /// A NaN never moves a bound and fails the tolerance check.
    pub fn intersect(&mut self, other: &HtRange, changed: &mut bool) -> bool {
        *changed = false;
        if other.min > self.min {
            self.min = other.min;
            *changed = true;
        }
        if self.max > other.max {
            self.max = other.max;
            *changed = true;
        }
        let (hi, lo) = (self.max, self.min);
        if lo > hi {
            if !(lo - hi <= 0.01f32) {
                return false;
            }
            self.max = lo;
        }
        true
    }
}

/// The value stored per vertex in the to-solve map (28 bytes). A missing entry is created zeroed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToSolveVertInfo {
    /// The heights still feasible.
    pub range: HtRange,
    pub preferred_value: f32,
    pub preferred_range: HtRange,
    /// The height given when a vertex is added to be solved. The solver clamps it into the range.
    pub current_height: f32,
    /// Bit set of the `FLAG_*` values.
    pub flags: u32,
}

/// Slope constraint: |h(vert0) - h(vert1)| <= `max_slope`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SlopeConstraint {
    pub vert0: i32,
    pub vert1: i32,
    pub max_slope: f32,
}

/// Smoothness constraint over three vertices in a row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SmoothnessConstraint {
    pub vert0: i32,
    /// The middle vertex.
    pub vert1: i32,
    pub vert2: i32,
    pub tolerance: f32,
}

/// What a smoothness constraint leaves on its two ends once the middle vertex has a height (symmetric in the two vertices).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SmoothConstrMidFixed {
    pub vert0: i32,
    pub vert1: i32,
    pub min: f32,
    pub max: f32,
}

/// What a smoothness constraint leaves on the other end (`vert0`) and the middle (`vert1`) once one end has a height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SmoothConstrEndFixed {
    pub vert0: i32,
    pub vert1: i32,
    pub min: f32,
    pub max: f32,
}

/// Solved-vertex record (8 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SolvedVert {
    pub vert: i32,
    pub height: f32,
}

/// Walks a `std::list` front to back the way the Update*Constraints(int, float, ...) loops do:
/// `visit` answers Some(true) to erase the element, Some(false) to keep it, and None to stop on it
/// (the original returns false there, keeping that element; what it erased before stays erased).
fn walk_erasing<T>(list: &mut Vec<T>, mut visit: impl FnMut(&T) -> Option<bool>) -> bool {
    let mut ok = true;
    list.retain(|e| {
        if !ok {
            return true;
        }
        visit(e).map_or_else(
            || {
                ok = false;
                true
            },
            |erase| !erase,
        )
    });
    ok
}

pub struct VertexHtConstraintSatisfier {
    /// Init sets it, Shutdown clears it.
    pub initialized: bool,
    /// Init sets it, Solve stores its result in it. The constructor does not write it (0
    /// here).
    pub solve_ok: bool,
    /// The range a new vertex starts with (Init). Not written by the constructor.
    pub height_range: HtRange,
    /// The vertex where solution picking or the propagation failed. Not written by the
    /// constructor.
    pub failed_vertex: i32,
    /// An unordered map of int to float: the heights marked as solved.
    solved_heights: UnorderedMap<i32, f32>,
    /// An unordered map of int to `ToSolveVertInfo`.
    to_solve: UnorderedMap<i32, ToSolveVertInfo>,
    /// A list of sets of int.
    equality_sets: Vec<BTreeSet<i32>>,
    /// A list of `SlopeConstraint`.
    slope_constraints: Vec<SlopeConstraint>,
    /// A list of `SmoothnessConstraint`.
    smoothness_constraints: Vec<SmoothnessConstraint>,
    /// A list of `SmoothConstrMidFixed`.
    mid_fixed_constraints: Vec<SmoothConstrMidFixed>,
    /// A list of `SmoothConstrEndFixed`.
    end_fixed_constraints: Vec<SmoothConstrEndFixed>,
    /// A vector of `SolvedVert`, used as a stack.
    potentially_solved: Vec<SolvedVert>,
    /// The node of `solved_heights` that the next solved-vertex lookup returns, by its key
    /// (keys are unique, so the key names the node).
    solved_cursor: Option<i32>,
}

impl Default for VertexHtConstraintSatisfier {
    fn default() -> Self {
        Self::new()
    }
}

impl VertexHtConstraintSatisfier {
    /// Starts with empty containers (max load factor 1.0), not initialized, with no cursor.
    pub fn new() -> Self {
        VertexHtConstraintSatisfier {
            initialized: false,
            solve_ok: false,
            height_range: HtRange::default(),
            failed_vertex: 0,
            solved_heights: UnorderedMap::new(),
            to_solve: UnorderedMap::new(),
            equality_sets: Vec::new(),
            slope_constraints: Vec::new(),
            smoothness_constraints: Vec::new(),
            mid_fixed_constraints: Vec::new(),
            end_fixed_constraints: Vec::new(),
            potentially_solved: Vec::new(),
            solved_cursor: None,
        }
    }

    /// The vertices still to solve, in libc++ order.
    pub fn to_solve(&self) -> &UnorderedMap<i32, ToSolveVertInfo> {
        &self.to_solve
    }

    /// The heights solved so far, in libc++ order.
    pub fn solved_heights(&self) -> &UnorderedMap<i32, f32> {
        &self.solved_heights
    }

    /// The equality sets, in list order.
    pub fn equality_sets(&self) -> &[BTreeSet<i32>] {
        &self.equality_sets
    }

    /// The slope constraints, in list order.
    pub fn slope_constraints(&self) -> &[SlopeConstraint] {
        &self.slope_constraints
    }

    /// The smoothness constraints, in list order.
    pub fn smoothness_constraints(&self) -> &[SmoothnessConstraint] {
        &self.smoothness_constraints
    }

    /// The mid-fixed smoothness constraints, in list order.
    pub fn mid_fixed_constraints(&self) -> &[SmoothConstrMidFixed] {
        &self.mid_fixed_constraints
    }

    /// The end-fixed smoothness constraints, in list order.
    pub fn end_fixed_constraints(&self) -> &[SmoothConstrEndFixed] {
        &self.end_fixed_constraints
    }

    /// Narrows the existing end-fixed constraint on (vert0, vert1), or appends `c`. Returns false when the narrowed range is empty.
    pub fn add_end_fixed_smoothness_constraint(&mut self, c: &SmoothConstrEndFixed) -> bool {
        for e in &mut self.end_fixed_constraints {
            if e.vert0 == c.vert0 && e.vert1 == c.vert1 {
                if e.max > c.max {
                    e.max = c.max;
                }
                let max = e.max;
                if c.min > e.min {
                    e.min = c.min;
                }
                return max >= e.min;
            }
        }
        self.end_fixed_constraints.push(*c);
        true
    }

    /// Like the end-fixed variant, but a constraint on (b, a) also matches (a, b).
    pub fn add_mid_fixed_smoothness_constraint(&mut self, c: &SmoothConstrMidFixed) -> bool {
        for e in &mut self.mid_fixed_constraints {
            if (e.vert0 == c.vert0 && e.vert1 == c.vert1) || (e.vert0 == c.vert1 && e.vert1 == c.vert0) {
                if e.max > c.max {
                    e.max = c.max;
                }
                let max = e.max;
                if c.min > e.min {
                    e.min = c.min;
                }
                return max >= e.min;
            }
        }
        self.mid_fixed_constraints.push(*c);
        true
    }

    /// A vertex already present is left alone. A new one gets the initial range, `height`, and flags = 1, with everything else zeroed.
    pub fn add_vertex_to_solve(&mut self, vert: i32, height: f32) {
        if self.to_solve.get(&vert).is_some() {
            return;
        }
        let range = self.height_range;
        let info = self.to_solve.get_or_insert_with(vert, ToSolveVertInfo::default);
        info.range = range;
        info.current_height = height;
        info.flags = FLAG_RANGE;
    }

    /// Clears everything except the solved heights. The to-solve map keeps its allocated buckets, as `clear` does.
    pub fn delete_constraints_and_other_temporary_data(&mut self) {
        self.to_solve.clear();
        self.equality_sets.clear();
        self.slope_constraints.clear();
        self.smoothness_constraints.clear();
        self.mid_fixed_constraints.clear();
        self.end_fixed_constraints.clear();
        self.potentially_solved.clear();
    }

    /// Does not reset the cursor used by `get_next_solved_vertex_and_its_height`, so the cursor is left dangling.
    pub fn shutdown(&mut self) -> bool {
        if !self.initialized {
            return true;
        }
        self.initialized = false;
        self.delete_constraints_and_other_temporary_data();
        self.solved_heights.clear();
        true
    }

    /// Pushes (vert, height) onto the stack that the solver pops first when picking a solution.
    pub fn mark_potentially_solved(&mut self, vert: i32, height: f32) -> bool {
        self.potentially_solved.push(SolvedVert { vert, height });
        true
    }

    /// The first set in list order that holds `vert`.
    pub fn find_equality_set(&self, vert: i32) -> Option<usize> {
        self.equality_sets.iter().position(|s| s.contains(&vert))
    }

    /// `vert` got `height`, so every other vertex of its equality set gets it too (within the tolerance). The ones that changed go to `changed_verts`, all lose the equality flag, and the set is dropped.
    pub fn update_equality_constraints(&mut self, vert: i32, height: f32, changed_verts: &mut BTreeSet<i32>) -> bool {
        let Some(idx) = self.find_equality_set(vert) else {
            return true;
        };
        for &v in &self.equality_sets[idx] {
            // The original dereferences the find() result unchecked: a member that was never
            // added to solve crashes it.
            let info = self
                .to_solve
                .get_mut(&v)
                .expect("equality set member not in the to-solve map (null dereference in the original)");
            if v != vert {
                let mut changed = false;
                let mut min = info.range.min;
                if height > min {
                    info.range.min = height;
                    min = height;
                    changed = true;
                }
                let mut max = info.range.max;
                if max > height {
                    info.range.max = height;
                    max = height;
                    changed = true;
                }
                if min > max {
                    if min - max <= RANGE_TOLERANCE {
                        info.range.max = min;
                    } else {
                        return false;
                    }
                }
                if changed {
                    changed_verts.insert(v);
                }
            }
            info.flags &= !FLAG_EQUALITY;
        }
        self.equality_sets.remove(idx);
        true
    }

    /// `IntersectVertexRange` over the to-solve map alone, so the loops can borrow the other fields.
    fn intersect_in(
        to_solve: &mut UnorderedMap<i32, ToSolveVertInfo>,
        vert: i32,
        range: HtRange,
        changed: &mut bool,
    ) -> bool {
        match to_solve.get_mut(&vert) {
            Some(info) => info.range.intersect(&range, changed),
            // `changed` is not written: the callers then read the value of their previous call
            // (or, before any call, an uninitialized stack byte: false here).
            None => true,
        }
    }

    /// True when `vert` is not to be solved (and then `changed` is left as it was).
    pub fn intersect_vertex_range(&mut self, vert: i32, range: &HtRange, changed: &mut bool) -> bool {
        Self::intersect_in(&mut self.to_solve, vert, *range, changed)
    }

    /// The other end of each slope constraint on `vert` goes to [height - slope, slope + height] and the constraint is dropped (kept when the other end is negative).
    pub fn update_slope_constraints(&mut self, vert: i32, height: f32, changed_verts: &mut BTreeSet<i32>) -> bool {
        let mut changed = false;
        walk_erasing(&mut self.slope_constraints, |c| {
            let other = if c.vert0 == vert {
                c.vert1
            } else if c.vert1 == vert {
                c.vert0
            } else {
                return Some(false);
            };
            if other < 0 {
                return Some(false);
            }
            let r = HtRange { min: height - c.max_slope, max: c.max_slope + height };
            if !Self::intersect_in(&mut self.to_solve, other, r, &mut changed) {
                return None;
            }
            if changed {
                changed_verts.insert(other);
            }
            Some(true)
        })
    }

    /// Each smoothness constraint on `vert` becomes an end-fixed (vert at an end) or mid-fixed (vert in the middle) constraint and is dropped.
    pub fn update_smoothness_constraints(&mut self, vert: i32, height: f32) -> bool {
        // AddEnd/AddMidFixed touch other lists only: the walk owns this one meanwhile.
        let mut list = std::mem::take(&mut self.smoothness_constraints);
        let twice = height + height;
        let ok = walk_erasing(&mut list, |c| {
            let ok = if c.vert0 == vert {
                self.add_end_fixed_smoothness_constraint(&SmoothConstrEndFixed {
                    vert0: c.vert2,
                    vert1: c.vert1,
                    min: -c.tolerance - height,
                    max: c.tolerance - height,
                })
            } else if c.vert1 == vert {
                self.add_mid_fixed_smoothness_constraint(&SmoothConstrMidFixed {
                    vert0: c.vert0,
                    vert1: c.vert2,
                    min: twice - c.tolerance,
                    max: c.tolerance + twice,
                })
            } else if c.vert2 == vert {
                self.add_end_fixed_smoothness_constraint(&SmoothConstrEndFixed {
                    vert0: c.vert0,
                    vert1: c.vert1,
                    min: -c.tolerance - height,
                    max: c.tolerance - height,
                })
            } else {
                return Some(false);
            };
            if ok { Some(true) } else { None }
        });
        self.smoothness_constraints = list;
        ok
    }

    /// The other end goes to [min - height, max - height] and the constraint is dropped (kept when the other end is negative).
    pub fn update_mid_fixed_smoothness_constraints(
        &mut self,
        vert: i32,
        height: f32,
        changed_verts: &mut BTreeSet<i32>,
    ) -> bool {
        let mut changed = false;
        walk_erasing(&mut self.mid_fixed_constraints, |c| {
            let other = if c.vert0 == vert {
                c.vert1
            } else if c.vert1 == vert {
                c.vert0
            } else {
                return Some(false);
            };
            if other < 0 {
                return Some(false);
            }
            let r = HtRange { min: c.min - height, max: c.max - height };
            if !Self::intersect_in(&mut self.to_solve, other, r, &mut changed) {
                return None;
            }
            if changed {
                changed_verts.insert(other);
            }
            Some(true)
        })
    }

    /// With the end fixed, the middle goes to [(max - h) * -0.5, (min - h) * -0.5]. With the middle fixed, the end goes to [min + 2h, max + 2h]. The constraint is dropped.
    pub fn update_end_fixed_smoothness_constraints(
        &mut self,
        vert: i32,
        height: f32,
        changed_verts: &mut BTreeSet<i32>,
    ) -> bool {
        let mut changed = false;
        let twice = height + height;
        walk_erasing(&mut self.end_fixed_constraints, |c| {
            let (other, r) = if c.vert0 == vert {
                (c.vert1, HtRange { min: (c.max - height) * -0.5, max: (c.min - height) * -0.5 })
            } else if c.vert1 == vert {
                (c.vert0, HtRange { min: c.min + twice, max: c.max + twice })
            } else {
                return Some(false);
            };
            if !Self::intersect_in(&mut self.to_solve, other, r, &mut changed) {
                return None;
            }
            if changed {
                changed_verts.insert(other);
            }
            Some(true)
        })
    }

    /// Applies the constraint kinds named by the flags, for a vertex that got `height`.
    pub fn update_constraints(
        &mut self,
        vert: i32,
        height: f32,
        flags: u32,
        changed_verts: &mut BTreeSet<i32>,
    ) -> bool {
        if flags & FLAG_EQUALITY != 0 && !self.update_equality_constraints(vert, height, changed_verts) {
            return false;
        }
        if flags & FLAG_SLOPE != 0 && !self.update_slope_constraints(vert, height, changed_verts) {
            return false;
        }
        if flags & FLAG_SMOOTHNESS != 0 {
            return self.update_smoothness_constraints(vert, height)
                && self.update_mid_fixed_smoothness_constraints(vert, height, changed_verts)
                && self.update_end_fixed_smoothness_constraints(vert, height, changed_verts);
        }
        true
    }

    /// The other vertices of the set are intersected with `range`. The set stays.
    pub fn update_equality_constraints_range(
        &mut self,
        vert: i32,
        range: &HtRange,
        changed_verts: &mut BTreeSet<i32>,
    ) -> bool {
        let Some(idx) = self.find_equality_set(vert) else {
            return true;
        };
        let mut changed = false;
        for &v in &self.equality_sets[idx] {
            if v != vert {
                if !Self::intersect_in(&mut self.to_solve, v, *range, &mut changed) {
                    return false;
                }
                if changed {
                    changed_verts.insert(v);
                }
            }
        }
        true
    }

    /// The other end goes to [min - slope, slope + max]. Nothing is dropped.
    pub fn update_slope_constraints_range(
        &mut self,
        vert: i32,
        range: &HtRange,
        changed_verts: &mut BTreeSet<i32>,
    ) -> bool {
        let mut changed = false;
        for c in &self.slope_constraints {
            let other = if c.vert0 == vert {
                c.vert1
            } else if c.vert1 == vert {
                c.vert0
            } else {
                continue;
            };
            if other >= 0 {
                let r = HtRange { min: range.min - c.max_slope, max: c.max_slope + range.max };
                if !Self::intersect_in(&mut self.to_solve, other, r, &mut changed) {
                    return false;
                }
                if changed {
                    changed_verts.insert(other);
                }
            }
        }
        true
    }

    /// Adds the end-fixed and mid-fixed constraints that `range` implies. Nothing is dropped.
    pub fn update_smoothness_constraints_range(&mut self, vert: i32, range: &HtRange) -> bool {
        // The walked list does not change in the loop (the calls touch the other two).
        for i in 0..self.smoothness_constraints.len() {
            let c = self.smoothness_constraints[i];
            let ok = if c.vert0 == vert {
                self.add_end_fixed_smoothness_constraint(&SmoothConstrEndFixed {
                    vert0: c.vert2,
                    vert1: c.vert1,
                    min: -c.tolerance - range.max,
                    max: c.tolerance - range.min,
                })
            } else if c.vert1 == vert {
                self.add_mid_fixed_smoothness_constraint(&SmoothConstrMidFixed {
                    vert0: c.vert0,
                    vert1: c.vert2,
                    min: range.min + range.min - c.tolerance,
                    max: range.max + range.max + c.tolerance,
                })
            } else if c.vert2 == vert {
                self.add_end_fixed_smoothness_constraint(&SmoothConstrEndFixed {
                    vert0: c.vert0,
                    vert1: c.vert1,
                    min: -c.tolerance - range.max,
                    max: c.tolerance - range.min,
                })
            } else {
                continue;
            };
            if !ok {
                return false;
            }
        }
        true
    }

    /// The other end goes to [min - range.max, max - range.min].
    pub fn update_mid_fixed_smoothness_constraints_range(
        &mut self,
        vert: i32,
        range: &HtRange,
        changed_verts: &mut BTreeSet<i32>,
    ) -> bool {
        let mut changed = false;
        for c in &self.mid_fixed_constraints {
            let other = if c.vert0 == vert {
                c.vert1
            } else if c.vert1 == vert {
                c.vert0
            } else {
                continue;
            };
            if other >= 0 {
                let r = HtRange { min: c.min - range.max, max: c.max - range.min };
                if !Self::intersect_in(&mut self.to_solve, other, r, &mut changed) {
                    return false;
                }
                if changed {
                    changed_verts.insert(other);
                }
            }
        }
        true
    }

    /// The range version of the height-based end-fixed update. Nothing is dropped.
    pub fn update_end_fixed_smoothness_constraints_range(
        &mut self,
        vert: i32,
        range: &HtRange,
        changed_verts: &mut BTreeSet<i32>,
    ) -> bool {
        let mut changed = false;
        for c in &self.end_fixed_constraints {
            let (other, r) = if c.vert0 == vert {
                (c.vert1, HtRange { min: (c.max - range.min) * -0.5, max: (c.min - range.max) * -0.5 })
            } else if c.vert1 == vert {
                (c.vert0, HtRange { min: range.min + range.min + c.min, max: range.max + range.max + c.max })
            } else {
                continue;
            };
            if !Self::intersect_in(&mut self.to_solve, other, r, &mut changed) {
                return false;
            }
            if changed {
                changed_verts.insert(other);
            }
        }
        true
    }

    /// Range-based counterpart of the height-based constraint update.
    pub fn update_constraints_range(
        &mut self,
        vert: i32,
        range: &HtRange,
        flags: u32,
        changed_verts: &mut BTreeSet<i32>,
    ) -> bool {
        if flags & FLAG_EQUALITY != 0 && !self.update_equality_constraints_range(vert, range, changed_verts) {
            return false;
        }
        if flags & FLAG_SLOPE != 0 && !self.update_slope_constraints_range(vert, range, changed_verts) {
            return false;
        }
        if flags & FLAG_SMOOTHNESS != 0 {
            return self.update_smoothness_constraints_range(vert, range)
                && self.update_mid_fixed_smoothness_constraints_range(vert, range, changed_verts)
                && self.update_end_fixed_smoothness_constraints_range(vert, range, changed_verts);
        }
        true
    }

    /// Rounds over `verts` and a local set by turns (round n reads one, fills the other, then clears it) until a round leaves nothing to visit. A vertex whose range is a single height propagates it and is pushed as potentially solved once. An empty range or a failed update stores the vertex in `failed_vertex`. A vertex not to be solved fails without being stored.
    pub fn propagate_range_constraints_of_verts(&mut self, verts: &mut BTreeSet<i32>) -> bool {
        let mut other = BTreeSet::new();
        if verts.is_empty() {
            return true;
        }
        let mut round = 0u32;
        loop {
            let (cur, next) = if round & 1 == 0 { (&mut *verts, &mut other) } else { (&mut other, &mut *verts) };
            for &v in cur.iter() {
                let Some(info) = self.to_solve.get(&v) else {
                    return false;
                };
                let (min, max, flags) = (info.range.min, info.range.max, info.flags);
                if !(max >= min) {
                    self.failed_vertex = v;
                    return false;
                }
                if min == max {
                    if !self.update_constraints(v, min, flags, next) {
                        self.failed_vertex = v;
                        return false;
                    }
                    // Same node as above: the updates never insert or erase in the map.
                    let info = self.to_solve.get_mut(&v).expect("node erased by UpdateConstraints");
                    if info.flags & FLAG_SOLVED == 0 {
                        info.flags |= FLAG_SOLVED;
                        let h = info.range.min;
                        self.mark_potentially_solved(v, h);
                    }
                } else {
                    // The original passes a reference to the node's range; no update writes the
                    // range of `v` itself (no constraint holds the same vertex twice), so a copy
                    // reads the same.
                    let range = info.range;
                    if !self.update_constraints_range(v, &range, flags, next) {
                        self.failed_vertex = v;
                        return false;
                    }
                }
            }
            cur.clear();
            round += 1;
            let cur = if round & 1 == 0 { &*verts } else { &other };
            if cur.is_empty() {
                return true;
            }
        }
    }

    /// Propagates from every vertex to solve, in ascending order of vertex id.
    pub fn do_initial_constraint_propagation(&mut self) -> bool {
        let mut verts: BTreeSet<i32> = self.to_solve.keys().copied().collect();
        self.propagate_range_constraints_of_verts(&mut verts)
    }

    /// The solved height of the vertex, or `None` when it has none.
    pub fn height(&self, vert: i32) -> Option<f32> {
        self.solved_heights.get(&vert).copied()
    }

    /// Returns the next solved vertex in libc++ map order since the cursor was last rewound. The successor is looked up on each call by walking the map (O(n) per call), so an insertion between calls, such as a rehash, changes what comes next.
    pub fn next_solved_vertex_and_its_height(&mut self) -> Option<(i32, f32)> {
        let k = self.solved_cursor?;
        let mut it = self.solved_heights.iter().skip_while(|(key, _)| **key != k);
        let Some((_, &h)) = it.next() else {
            // The node is gone (Shutdown cleared the map): a dangling pointer in the original.
            self.solved_cursor = None;
            return None;
        };
        self.solved_cursor = it.next().map(|(key, _)| *key);
        Some((k, h))
    }

    /// Returns false when already initialized.
    pub fn init(&mut self, min_height: f32, max_height: f32) -> bool {
        if self.initialized {
            return false;
        }
        // `f8 = 257`: initialized and solve_ok in one 16-bit store.
        self.initialized = true;
        self.solve_ok = true;
        self.height_range = HtRange { min: min_height, max: max_height };
        true
    }

    /// Sets `dst` to the union of `dst` and `src`.
    pub fn merge_into_set(dst: &mut BTreeSet<i32>, src: &BTreeSet<i32>) {
        for &v in src {
            dst.insert(v);
        }
    }

    /// Flags both vertices (when they are to be solved) and joins them in one set. This creates a new set at the end of the list, joins the other vertex's set, or merges the set of `b` into the set of `a` and drops it from the list.
    pub fn insert_equality_constraint(&mut self, a: i32, b: i32) {
        if let Some(info) = self.to_solve.get_mut(&a) {
            info.flags |= FLAG_EQUALITY;
        }
        if let Some(info) = self.to_solve.get_mut(&b) {
            info.flags |= FLAG_EQUALITY;
        }
        let sa = self.find_equality_set(a);
        let sb = self.find_equality_set(b);
        match (sa, sb) {
            (None, None) => {
                self.equality_sets.push(BTreeSet::new());
                let s = self.equality_sets.last_mut().unwrap();
                s.insert(a);
                s.insert(b);
            }
            (None, Some(j)) => {
                self.equality_sets[j].insert(a);
            }
            (Some(i), None) => {
                self.equality_sets[i].insert(b);
            }
            (Some(i), Some(j)) => {
                if i == j {
                    return;
                }
                let src = std::mem::take(&mut self.equality_sets[j]);
                Self::merge_into_set(&mut self.equality_sets[i], &src);
                // std::list::remove(set_b), then delete set_b.
                self.equality_sets.remove(j);
            }
        }
    }

    /// Narrows the range of a vertex to solve to [min, max], like `intersect` without the changed flag. The vertex is looked up once.
    pub fn insert_range_constraint(&mut self, vert: i32, min: f32, max: f32) {
        let Some(info) = self.to_solve.get_mut(&vert) else {
            return;
        };
        info.flags |= FLAG_RANGE;
        if min > info.range.min {
            info.range.min = min;
        }
        let lo = info.range.min;
        if info.range.max > max {
            info.range.max = max;
        }
        let hi = info.range.max;
        if lo > hi && lo - hi <= RANGE_TOLERANCE {
            info.range.max = lo;
        }
    }

    pub fn insert_fixed_vertex(&mut self, vert: i32, height: f32) {
        self.add_vertex_to_solve(vert, height);
        self.insert_range_constraint(vert, height, height);
    }

    pub fn insert_preferred_value_constraint(&mut self, vert: i32, value: f32) {
        if let Some(info) = self.to_solve.get_mut(&vert) {
            info.flags |= FLAG_PREFERRED_VALUE;
            info.preferred_value = value;
        }
    }

    pub fn insert_preferred_range_constraint(&mut self, vert: i32, min: f32, max: f32) {
        if let Some(info) = self.to_solve.get_mut(&vert) {
            info.flags |= FLAG_PREFERRED_RANGE;
            info.preferred_range = HtRange { min, max };
        }
    }

    /// Both vertices must be to-solve; the first is flagged even when the second is not.
    /// A constraint on the same pair, in either order, keeps the smaller slope.
    pub fn insert_slope_constraint(&mut self, a: i32, b: i32, max_slope: f32) {
        if a == b {
            return;
        }
        let Some(info) = self.to_solve.get_mut(&a) else {
            return;
        };
        info.flags |= FLAG_SLOPE;
        let Some(info) = self.to_solve.get_mut(&b) else {
            return;
        };
        info.flags |= FLAG_SLOPE;
        for c in &mut self.slope_constraints {
            if (c.vert0 == a && c.vert1 == b) || (c.vert0 == b && c.vert1 == a) {
                if c.max_slope > max_slope {
                    c.max_slope = max_slope;
                }
                return;
            }
        }
        self.slope_constraints.push(SlopeConstraint { vert0: a, vert1: b, max_slope });
    }

    /// Three distinct vertices must be to-solve, flagged in order until one is missing.
    /// A constraint with the same middle vertex and the same ends, in either order, keeps the smaller tolerance.
    pub fn insert_smoothness_constraint(&mut self, a: i32, b: i32, c: i32, tolerance: f32) {
        if c == a || a == b || b == c {
            return;
        }
        for v in [a, b, c] {
            let Some(info) = self.to_solve.get_mut(&v) else {
                return;
            };
            info.flags |= FLAG_SMOOTHNESS;
        }
        for e in &mut self.smoothness_constraints {
            if e.vert1 == b && ((e.vert0 == a && e.vert2 == c) || (e.vert0 == c && e.vert2 == a)) {
                if e.tolerance > tolerance {
                    e.tolerance = tolerance;
                }
                return;
            }
        }
        self.smoothness_constraints.push(SmoothnessConstraint { vert0: a, vert1: b, vert2: c, tolerance });
    }

    /// Records `height` as the solved height of `vert` and removes the vertex from the to-solve map.
    pub fn mark_solution(&mut self, vert: i32, height: f32) {
        *self.solved_heights.get_or_insert_with(vert, || 0.0) = height;
        self.to_solve.remove(&vert);
    }

    /// Pops the potentially solved stack first; otherwise picks the vertex with the narrowest range (the first in map iteration order on a tie, stopping at a zero width).
    /// It gives that vertex the preferred value when it fits, else its current height clamped into the range (narrowed by the preferred range when they meet).
    /// `changed` is whether the range was wider than the height; returns false (and sets `failed_vertex`) on an empty range.
    pub fn pick_a_solution(&mut self, vert: &mut i32, height: &mut f32, changed: &mut bool) -> bool {
        *changed = false;
        if let Some(s) = self.potentially_solved.pop() {
            *vert = s.vert;
            *height = s.height;
            return true;
        }
        let mut best_width = f32::MAX;
        let mut best = None;
        for (&k, info) in &self.to_solve {
            let width = info.range.max - info.range.min;
            if 0.0 > width {
                self.failed_vertex = k;
                return false;
            }
            if best_width > width {
                best = Some(k);
                best_width = width;
            }
            if best_width == 0.0 {
                break;
            }
        }
        // An empty map (or only NaN widths) leaves the original with a null info pointer.
        let k = best.expect("PickASolution: no vertex to pick (null dereference in the original)");
        *vert = k;
        let info = self.to_solve.get_mut(&k).unwrap();
        let (lo0, hi0) = (info.range.min, info.range.max);
        let h = 'pick: {
            if info.flags & FLAG_PREFERRED_VALUE != 0 {
                let pref = info.preferred_value;
                if hi0 >= pref && pref >= lo0 {
                    break 'pick pref;
                }
            }
            let (mut lo, mut hi) = (lo0, hi0);
            if info.flags & FLAG_PREFERRED_RANGE != 0 {
                let p = info.preferred_range;
                // maxss/minss: the range's bound when the comparison fails (NaN too).
                let nlo = if p.min > lo { p.min } else { lo };
                let nhi = if p.max < hi { p.max } else { hi };
                if nlo > nhi {
                    if nlo - nhi <= RANGE_TOLERANCE {
                        lo = nlo;
                        hi = nlo;
                    }
                } else {
                    lo = nlo;
                    hi = nhi;
                }
            }
            let cur = info.current_height;
            if cur > hi {
                hi
            } else if lo > cur {
                lo
            } else {
                cur
            }
        };
        *height = h;
        *changed = info.range.min != info.range.max;
        info.range.max = h;
        info.range.min = h;
        info.flags |= FLAG_SOLVED;
        true
    }

    /// Moves the cursor to the first solved node.
    pub fn rewind_solved_vertex_list(&mut self) {
        self.solved_cursor = self.solved_heights.keys().next().copied();
    }

    /// Trace output is compiled out. What remains builds a line per equality set ("< x,z ... >", querying `SL::spTerrain` for each vertex twice) and discards it, and walks two lists without doing anything.
    /// `solve` calls this after the constraints and temporary data are deleted, so here it sees no set and never queries the terrain.
    pub fn dump_constraints(&self) {
        for set in &self.equality_sets {
            let mut line = String::from("<");
            for &v in set {
                let terrain = ctx().terrain();
                let (mut x, mut z) = (0, 0);
                terrain.get_vertex(v, &mut x, &mut z);
                let x0 = x;
                terrain.get_vertex(v, &mut x, &mut z);
                let _ = write!(line, " {x0},{z}");
            }
            line += " >";
            // mToSolve.find(*set->begin()), result unused.
            let _ = set.first().map(|v| self.to_solve.get(v));
            drop(line);
        }
    }

    /// Runs an initial propagation, then repeatedly calls `pick_a_solution` and `mark_solution` until no vertex is left, propagating each new height that narrowed a range.
    /// The constraints are dropped at the end either way; `solve_ok` keeps the result.
    pub fn solve(&mut self) -> bool {
        let mut queue = BTreeSet::new();
        // -0x30/-0x34(%rbp): uninitialized in the original, PickASolution writes them before use.
        let (mut vert, mut height, mut changed) = (0i32, 0f32, false);
        self.solve_ok = self.do_initial_constraint_propagation();
        if self.solve_ok && !self.to_solve.is_empty() {
            loop {
                // `testl %r14d`: the low 32 bits of the size, as a signed int.
                if (self.to_solve.len().trunc::<i32>()) <= 0 {
                    self.solve_ok = false;
                    break;
                }
                self.solve_ok = self.pick_a_solution(&mut vert, &mut height, &mut changed);
                if !self.solve_ok {
                    break;
                }
                if changed {
                    queue.insert(vert);
                    self.solve_ok = self.propagate_range_constraints_of_verts(&mut queue);
                    if !self.solve_ok {
                        break;
                    }
                }
                self.mark_solution(vert, height);
                if self.to_solve.is_empty() {
                    break;
                }
            }
        }
        self.delete_constraints_and_other_temporary_data();
        let mut ok = true;
        if !self.solve_ok {
            self.dump_constraints();
            ok = self.solve_ok;
        }
        ok
    }
}

impl Drop for VertexHtConstraintSatisfier {
    /// Runs shutdown if the satisfier was initialized; the containers free their own memory.
    fn drop(&mut self) {
        if self.initialized {
            self.shutdown();
        }
    }
}

#[cfg(test)]
mod tests_solver;
