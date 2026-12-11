//! Behaviour tests of the vertex height constraint solver: range arithmetic, constraint
//! bookkeeping, propagation and the full solve.

use super::*;

/// A satisfier initialized with the height range [0, 10].
fn sat() -> VertexHtConstraintSatisfier {
    let mut s = VertexHtConstraintSatisfier::new();
    assert!(s.init(0.0, 10.0));
    s
}

/// A satisfier with the given vertices added at the given heights.
fn sat_with(verts: &[(i32, f32)]) -> VertexHtConstraintSatisfier {
    let mut s = sat();
    for &(v, h) in verts {
        s.add_vertex_to_solve(v, h);
    }
    s
}

fn range_of(s: &VertexHtConstraintSatisfier, v: i32) -> HtRange {
    s.to_solve().get(&v).expect("vertex to solve").range
}

fn flags_of(s: &VertexHtConstraintSatisfier, v: i32) -> u32 {
    s.to_solve().get(&v).expect("vertex to solve").flags
}

/// Behaviour: intersecting two ranges narrows both bounds and reports the change.
/// Why: the original raises the minimum and lowers the maximum and sets the changed flag when either moved.
#[test]
fn intersect_narrows_both_bounds() {
    let mut r = HtRange { min: 0.0, max: 10.0 };
    let mut changed = false;
    assert!(r.intersect(&HtRange { min: 2.0, max: 7.0 }, &mut changed));
    assert_eq!(r, HtRange { min: 2.0, max: 7.0 });
    assert!(changed);
}

/// Behaviour: intersecting with a wider range changes nothing and reports no change.
/// Why: the changed flag is set only when a bound moved, so propagation stops once nothing narrows.
#[test]
fn intersect_with_wider_range_reports_no_change() {
    let mut r = HtRange { min: 2.0, max: 7.0 };
    let mut changed = true;
    assert!(r.intersect(&HtRange { min: 0.0, max: 10.0 }, &mut changed));
    assert_eq!(r, HtRange { min: 2.0, max: 7.0 });
    assert!(!changed);
}

/// Behaviour: two disjoint ranges more than 0.01 apart fail to intersect.
/// Why: the original only forgives an inversion of up to 0.01 and fails the vertex otherwise.
#[test]
fn intersect_disjoint_ranges_fails() {
    let mut r = HtRange { min: 0.0, max: 2.0 };
    let mut changed = false;
    assert!(!r.intersect(&HtRange { min: 5.0, max: 9.0 }, &mut changed));
}

/// Behaviour: an inversion of at most 0.01 collapses the range to its minimum and succeeds.
/// Why: the original absorbs float noise between constraints by setting the maximum to the minimum.
#[test]
fn intersect_small_inversion_collapses_to_min() {
    let mut r = HtRange { min: 5.0, max: 5.0 };
    let mut changed = false;
    assert!(r.intersect(&HtRange { min: 5.005, max: 10.0 }, &mut changed));
    assert_eq!(r.min, 5.005);
    assert_eq!(r.max, 5.005);
    assert!(changed);
}

/// Behaviour: a new solver is not initialized and has no solve result.
/// Why: the constructor only empties the containers; Init sets the flags.
#[test]
fn new_solver_is_not_initialized() {
    let s = VertexHtConstraintSatisfier::new();
    assert!(!s.initialized);
    assert!(!s.solve_ok);
    assert!(s.to_solve().is_empty());
    assert!(s.solved_heights().is_empty());
}

/// Behaviour: Init stores the height range and marks the solver ready and ok; a second Init is refused.
/// Why: the original returns false when the initialized byte is already set and leaves the range alone.
#[test]
fn init_sets_range_and_refuses_second_call() {
    let mut s = VertexHtConstraintSatisfier::new();
    assert!(s.init(1.0, 9.0));
    assert!(s.initialized);
    assert!(s.solve_ok);
    assert_eq!(s.height_range, HtRange { min: 1.0, max: 9.0 });
    assert!(!s.init(3.0, 4.0));
    assert_eq!(s.height_range, HtRange { min: 1.0, max: 9.0 });
}

/// Behaviour: shutting down a solver that was never initialized succeeds and does nothing.
/// Why: the original returns true straight away when the initialized byte is clear.
#[test]
fn shutdown_without_init_is_noop() {
    let mut s = VertexHtConstraintSatisfier::new();
    assert!(s.shutdown());
    assert!(!s.initialized);
}

/// Behaviour: shutdown clears the solved heights and the pending vertices and allows a new Init.
/// Why: Shutdown deletes the temporary data and empties the solved map before clearing the flag.
#[test]
fn shutdown_clears_state_and_allows_reinit() {
    let mut s = sat_with(&[(1, 5.0), (2, 6.0)]);
    s.mark_solution(1, 5.0);
    assert!(s.shutdown());
    assert!(!s.initialized);
    assert!(s.solved_heights().is_empty());
    assert!(s.to_solve().is_empty());
    assert!(s.init(0.0, 1.0));
}

/// Behaviour: a vertex added to solve starts with the initial range, its height and only the range flag.
/// Why: `AddVertexToSolve` zeroes the record, copies the initial range and sets the flags to 1.
#[test]
fn add_vertex_starts_with_full_range() {
    let s = sat_with(&[(7, 3.5)]);
    let info = s.to_solve().get(&7).unwrap();
    assert_eq!(info.range, HtRange { min: 0.0, max: 10.0 });
    assert_eq!(info.current_height, 3.5);
    assert_eq!(info.flags, FLAG_RANGE);
    assert_eq!(info.preferred_value, 0.0);
}

/// Behaviour: adding a vertex that is already present keeps its range and height.
/// Why: the original only fills the record when the map entry did not exist yet.
#[test]
fn add_vertex_twice_keeps_first_entry() {
    let mut s = sat_with(&[(7, 3.5)]);
    s.insert_range_constraint(7, 2.0, 4.0);
    s.add_vertex_to_solve(7, 9.0);
    assert_eq!(range_of(&s, 7), HtRange { min: 2.0, max: 4.0 });
    assert_eq!(s.to_solve().get(&7).unwrap().current_height, 3.5);
    assert_eq!(s.to_solve().len(), 1);
}

/// Behaviour: a range constraint narrows the range of a vertex to solve.
/// Why: `InsertRangeConstraint` raises the minimum and lowers the maximum and flags the vertex.
#[test]
fn range_constraint_narrows_range() {
    let mut s = sat_with(&[(1, 5.0)]);
    s.insert_range_constraint(1, 2.0, 8.0);
    s.insert_range_constraint(1, 1.0, 6.0);
    assert_eq!(range_of(&s, 1), HtRange { min: 2.0, max: 6.0 });
}

/// Behaviour: a range constraint on an unknown vertex is ignored.
/// Why: the original returns when the lookup in the to-solve map finds nothing.
#[test]
fn range_constraint_on_unknown_vertex_is_ignored() {
    let mut s = sat();
    s.insert_range_constraint(42, 1.0, 2.0);
    assert!(s.to_solve().is_empty());
}

/// Behaviour: a range constraint that inverts the range by more than 0.01 leaves it inverted.
/// Why: `InsertRangeConstraint` only collapses an inversion within the tolerance; the failure is found later by the solver.
#[test]
fn range_constraint_beyond_tolerance_leaves_inverted_range() {
    let mut s = sat_with(&[(1, 5.0)]);
    s.insert_range_constraint(1, 12.0, 15.0);
    assert_eq!(range_of(&s, 1), HtRange { min: 12.0, max: 10.0 });
}

/// Behaviour: a range constraint that inverts the range by less than 0.01 collapses it.
/// Why: the original sets the maximum to the minimum within the tolerance.
#[test]
fn range_constraint_within_tolerance_collapses() {
    let mut s = sat_with(&[(1, 5.0)]);
    s.insert_range_constraint(1, 4.0, 5.0);
    s.insert_range_constraint(1, 5.004, 9.0);
    assert_eq!(range_of(&s, 1), HtRange { min: 5.004, max: 5.004 });
}

/// Behaviour: a fixed vertex gets a single-height range.
/// Why: `InsertFixedVertex` adds the vertex and constrains its range to [height, height].
#[test]
fn fixed_vertex_has_single_height_range() {
    let mut s = sat();
    s.insert_fixed_vertex(3, 4.0);
    assert_eq!(range_of(&s, 3), HtRange { min: 4.0, max: 4.0 });
}

/// Behaviour: preferred value and preferred range are stored with their flags; unknown vertices are skipped.
/// Why: the original sets bit 2 or 4 and stores the values only when the vertex is in the to-solve map.
#[test]
fn preferred_constraints_set_flags_and_values() {
    let mut s = sat_with(&[(1, 5.0)]);
    s.insert_preferred_value_constraint(1, 6.0);
    s.insert_preferred_range_constraint(1, 2.0, 3.0);
    s.insert_preferred_value_constraint(9, 1.0);
    s.insert_preferred_range_constraint(9, 1.0, 2.0);
    let info = s.to_solve().get(&1).unwrap();
    assert_eq!(info.flags, FLAG_RANGE | FLAG_PREFERRED_VALUE | FLAG_PREFERRED_RANGE);
    assert_eq!(info.preferred_value, 6.0);
    assert_eq!(info.preferred_range, HtRange { min: 2.0, max: 3.0 });
    assert_eq!(s.to_solve().len(), 1);
}

/// Behaviour: an equality constraint between two vertices to solve flags both and creates one set.
/// Why: `InsertEqualityConstraint` sets bit 8 on both vertices and appends a new set holding them.
#[test]
fn equality_creates_set_and_flags_vertices() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0)]);
    s.insert_equality_constraint(1, 2);
    assert_eq!(s.equality_sets().len(), 1);
    assert_eq!(s.equality_sets()[0].iter().copied().collect::<Vec<_>>(), vec![1, 2]);
    assert_ne!(flags_of(&s, 1) & FLAG_EQUALITY, 0);
    assert_ne!(flags_of(&s, 2) & FLAG_EQUALITY, 0);
}

/// Behaviour: chained equality constraints share one set.
/// Why: a vertex joins the set of the vertex it is tied to instead of making a second set.
#[test]
fn equality_chain_joins_one_set() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0), (3, 0.0)]);
    s.insert_equality_constraint(1, 2);
    s.insert_equality_constraint(2, 3);
    assert_eq!(s.equality_sets().len(), 1);
    assert_eq!(s.equality_sets()[0].len(), 3);
    s.insert_equality_constraint(3, 1);
    assert_eq!(s.equality_sets().len(), 1);
}

/// Behaviour: tying two vertices that sit in different sets merges the sets.
/// Why: the original unions the second set into the first and removes it from the list.
#[test]
fn equality_merges_two_sets() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0), (3, 0.0), (4, 0.0)]);
    s.insert_equality_constraint(1, 2);
    s.insert_equality_constraint(3, 4);
    assert_eq!(s.equality_sets().len(), 2);
    s.insert_equality_constraint(2, 3);
    assert_eq!(s.equality_sets().len(), 1);
    assert_eq!(s.equality_sets()[0].iter().copied().collect::<Vec<_>>(), vec![1, 2, 3, 4]);
}

/// Behaviour: a slope constraint between a vertex and itself is ignored.
/// Why: the original returns at once when both vertices are equal.
#[test]
fn slope_on_same_vertex_is_ignored() {
    let mut s = sat_with(&[(1, 0.0)]);
    s.insert_slope_constraint(1, 1, 2.0);
    assert!(s.slope_constraints().is_empty());
    assert_eq!(flags_of(&s, 1) & FLAG_SLOPE, 0);
}

/// Behaviour: a slope constraint needs both vertices to solve; the first one is flagged before the second is looked up.
/// Why: the original flags the first vertex, then returns if the second is missing.
#[test]
fn slope_with_missing_vertex_is_ignored() {
    let mut s = sat_with(&[(1, 0.0)]);
    s.insert_slope_constraint(1, 2, 2.0);
    assert!(s.slope_constraints().is_empty());
    assert_ne!(flags_of(&s, 1) & FLAG_SLOPE, 0);
    s.insert_slope_constraint(5, 1, 2.0);
    assert!(s.slope_constraints().is_empty());
}

/// Behaviour: the same slope pair given in either order keeps the smaller slope in one constraint.
/// Why: the original looks for (a, b) or (b, a) in the list and lowers its slope.
#[test]
fn slope_pair_keeps_smaller_slope() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0)]);
    s.insert_slope_constraint(1, 2, 3.0);
    s.insert_slope_constraint(2, 1, 1.5);
    s.insert_slope_constraint(1, 2, 4.0);
    assert_eq!(s.slope_constraints().len(), 1);
    assert_eq!(s.slope_constraints()[0].max_slope, 1.5);
}

/// Behaviour: a smoothness constraint with a repeated vertex, or with a vertex not to solve, is not stored.
/// Why: the original rejects equal vertices and returns when any of the three lookups fails.
#[test]
fn smoothness_rejects_repeated_or_missing_vertices() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0), (3, 0.0)]);
    s.insert_smoothness_constraint(1, 1, 3, 0.5);
    s.insert_smoothness_constraint(1, 2, 2, 0.5);
    s.insert_smoothness_constraint(1, 2, 1, 0.5);
    s.insert_smoothness_constraint(1, 2, 9, 0.5);
    assert!(s.smoothness_constraints().is_empty());
}

/// Behaviour: a smoothness constraint flags its three vertices; the same triple with swapped ends keeps the smaller tolerance.
/// Why: the original matches the same middle vertex with either end order and lowers the tolerance.
#[test]
fn smoothness_triple_keeps_smaller_tolerance() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0), (3, 0.0)]);
    s.insert_smoothness_constraint(1, 2, 3, 0.5);
    s.insert_smoothness_constraint(3, 2, 1, 0.25);
    s.insert_smoothness_constraint(1, 2, 3, 0.75);
    assert_eq!(s.smoothness_constraints().len(), 1);
    assert_eq!(s.smoothness_constraints()[0].tolerance, 0.25);
    for v in [1, 2, 3] {
        assert_ne!(flags_of(&s, v) & FLAG_SMOOTHNESS, 0);
    }
}

/// Behaviour: end-fixed constraints on the same vertex pair merge into their intersection.
/// Why: `AddEndFixedSmoothnessConstraint` lowers the maximum and raises the minimum and answers whether the result is non-empty.
#[test]
fn end_fixed_constraints_merge_and_report_emptiness() {
    let mut s = sat();
    let c = |min, max| SmoothConstrEndFixed { vert0: 0, vert1: 1, min, max };
    assert!(s.add_end_fixed_smoothness_constraint(&c(-3.0, 3.0)));
    assert!(s.add_end_fixed_smoothness_constraint(&c(-2.0, 5.0)));
    assert_eq!(s.end_fixed_constraints().len(), 1);
    assert_eq!((s.end_fixed_constraints()[0].min, s.end_fixed_constraints()[0].max), (-2.0, 3.0));
    assert!(!s.add_end_fixed_smoothness_constraint(&c(4.0, 6.0)));
}

/// Behaviour: mid-fixed constraints match their vertex pair in either order.
/// Why: the middle-fixed constraint is symmetric in its two vertices, so (b, a) merges into (a, b).
#[test]
fn mid_fixed_constraints_match_reversed_pair() {
    let mut s = sat();
    let first = SmoothConstrMidFixed { vert0: 1, vert1: 2, min: 0.0, max: 8.0 };
    let second = SmoothConstrMidFixed { vert0: 2, vert1: 1, min: 3.0, max: 9.0 };
    assert!(s.add_mid_fixed_smoothness_constraint(&first));
    assert!(s.add_mid_fixed_smoothness_constraint(&second));
    assert_eq!(s.mid_fixed_constraints().len(), 1);
    assert_eq!((s.mid_fixed_constraints()[0].min, s.mid_fixed_constraints()[0].max), (3.0, 8.0));
    let disjoint = SmoothConstrMidFixed { vert0: 1, vert1: 2, min: 9.0, max: 10.0 };
    assert!(!s.add_mid_fixed_smoothness_constraint(&disjoint));
}

/// Behaviour: fixing the end of a smoothness constraint turns it into an end-fixed constraint on the other end and the middle.
/// Why: with h1 fixed, |h1 + h3 - 2 h2| <= tol gives h3 - 2 h2 in [-tol - h1, tol - h1]; the original stores exactly that and drops the constraint.
#[test]
fn smoothness_with_fixed_end_becomes_end_fixed() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0), (3, 0.0)]);
    s.insert_smoothness_constraint(1, 2, 3, 0.5);
    assert!(s.update_smoothness_constraints(1, 2.0));
    assert!(s.smoothness_constraints().is_empty());
    assert_eq!(s.end_fixed_constraints(), &[SmoothConstrEndFixed { vert0: 3, vert1: 2, min: -2.5, max: -1.5 }]);
}

/// Behaviour: fixing the end of a smoothness constraint then the other end narrows the middle vertex.
/// Why: with h3 = 4 and h3 - 2 h2 in [-2.5, -1.5] the middle height lies in [2.75, 3.25].
#[test]
fn end_fixed_update_narrows_middle() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0), (3, 0.0)]);
    s.insert_smoothness_constraint(1, 2, 3, 0.5);
    assert!(s.update_smoothness_constraints(1, 2.0));
    let mut changed = BTreeSet::new();
    assert!(s.update_end_fixed_smoothness_constraints(3, 4.0, &mut changed));
    assert_eq!(range_of(&s, 2), HtRange { min: 2.75, max: 3.25 });
    assert_eq!(changed.into_iter().collect::<Vec<_>>(), vec![2]);
    assert!(s.end_fixed_constraints().is_empty());
}

/// Behaviour: fixing the middle of a smoothness constraint then one end narrows the other end.
/// Why: with h2 = 3 the ends sum to 6 within 0.5, so fixing h1 = 2 leaves h3 in [3.5, 4.5].
#[test]
fn mid_fixed_update_narrows_other_end() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0), (3, 0.0)]);
    s.insert_smoothness_constraint(1, 2, 3, 0.5);
    assert!(s.update_smoothness_constraints(2, 3.0));
    assert_eq!(s.mid_fixed_constraints(), &[SmoothConstrMidFixed { vert0: 1, vert1: 3, min: 5.5, max: 6.5 }]);
    let mut changed = BTreeSet::new();
    assert!(s.update_mid_fixed_smoothness_constraints(1, 2.0, &mut changed));
    assert_eq!(range_of(&s, 3), HtRange { min: 3.5, max: 4.5 });
    assert!(s.mid_fixed_constraints().is_empty());
}

/// Behaviour: a slope constraint narrows the other vertex to the height plus or minus the slope and is then dropped.
/// Why: `UpdateSlopeConstraints` intersects the other end with [h - slope, h + slope] and erases the constraint.
#[test]
fn slope_update_narrows_other_vertex_and_drops_constraint() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0)]);
    s.insert_slope_constraint(1, 2, 2.0);
    let mut changed = BTreeSet::new();
    assert!(s.update_slope_constraints(1, 5.0, &mut changed));
    assert_eq!(range_of(&s, 2), HtRange { min: 3.0, max: 7.0 });
    assert_eq!(changed.into_iter().collect::<Vec<_>>(), vec![2]);
    assert!(s.slope_constraints().is_empty());
}

/// Behaviour: the range form of the slope update widens the range by the slope and keeps the constraint.
/// Why: the other end must stay within [min - slope, max + slope] of the range; the constraint is still needed once the vertex is fixed.
#[test]
fn slope_range_update_keeps_constraint() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0)]);
    s.insert_slope_constraint(1, 2, 1.0);
    let mut changed = BTreeSet::new();
    assert!(s.update_slope_constraints_range(1, &HtRange { min: 4.0, max: 6.0 }, &mut changed));
    assert_eq!(range_of(&s, 2), HtRange { min: 3.0, max: 7.0 });
    assert!(changed.contains(&2));
    assert_eq!(s.slope_constraints().len(), 1);
}

/// Behaviour: a slope update that leaves the other vertex with an empty range fails.
/// Why: the intersection fails beyond the 0.01 tolerance and the failure is passed up.
#[test]
fn slope_update_fails_on_empty_intersection() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0)]);
    s.insert_range_constraint(2, 9.0, 10.0);
    s.insert_slope_constraint(1, 2, 1.0);
    let mut changed = BTreeSet::new();
    assert!(!s.update_slope_constraints(1, 2.0, &mut changed));
}

/// Behaviour: giving one vertex of an equality set a height gives it to the others and removes the set.
/// Why: `UpdateEqualityConstraints` intersects every other member with the height, clears their equality flag and erases the set.
#[test]
fn equality_update_propagates_height_and_drops_set() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0), (3, 0.0)]);
    s.insert_equality_constraint(1, 2);
    s.insert_equality_constraint(2, 3);
    let mut changed = BTreeSet::new();
    assert!(s.update_equality_constraints(1, 4.0, &mut changed));
    assert_eq!(range_of(&s, 2), HtRange { min: 4.0, max: 4.0 });
    assert_eq!(range_of(&s, 3), HtRange { min: 4.0, max: 4.0 });
    assert_eq!(changed.into_iter().collect::<Vec<_>>(), vec![2, 3]);
    assert!(s.equality_sets().is_empty());
    assert_eq!(flags_of(&s, 2) & FLAG_EQUALITY, 0);
}

/// Behaviour: an equality update on a vertex without a set does nothing and succeeds.
/// Why: the original returns true when `FindEqualitySet` finds no set.
#[test]
fn equality_update_without_set_is_ok() {
    let mut s = sat_with(&[(1, 0.0)]);
    let mut changed = BTreeSet::new();
    assert!(s.update_equality_constraints(1, 4.0, &mut changed));
    assert!(changed.is_empty());
}

/// Behaviour: an equality member that already had that height is not reported as changed.
/// Why: only vertices whose range actually moved are added to the changed set.
#[test]
fn equality_update_skips_unchanged_members() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0)]);
    s.insert_range_constraint(2, 4.0, 4.0);
    s.insert_equality_constraint(1, 2);
    let mut changed = BTreeSet::new();
    assert!(s.update_equality_constraints(1, 4.0, &mut changed));
    assert!(changed.is_empty());
}

/// Behaviour: an equality member whose range excludes the height by more than 0.01 fails the update.
/// Why: the range would be empty beyond the tolerance, which the original reports as failure.
#[test]
fn equality_update_fails_when_member_cannot_match() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0)]);
    s.insert_range_constraint(2, 5.0, 5.0);
    s.insert_equality_constraint(1, 2);
    let mut changed = BTreeSet::new();
    assert!(!s.update_equality_constraints(1, 0.0, &mut changed));
}

/// Behaviour: the range form of the equality update intersects the others with the range and keeps the set.
/// Why: an undecided vertex only narrows its partners; the set stays until a height is chosen.
#[test]
fn equality_range_update_keeps_set() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0)]);
    s.insert_equality_constraint(1, 2);
    let mut changed = BTreeSet::new();
    assert!(s.update_equality_constraints_range(1, &HtRange { min: 2.0, max: 3.0 }, &mut changed));
    assert_eq!(range_of(&s, 2), HtRange { min: 2.0, max: 3.0 });
    assert_eq!(s.equality_sets().len(), 1);
}

/// Behaviour: intersecting the range of a vertex that is not to be solved succeeds and leaves the changed flag alone.
/// Why: the original returns true when the map lookup fails without writing the flag.
#[test]
fn intersect_unknown_vertex_succeeds_untouched() {
    let mut s = sat();
    let mut changed = true;
    assert!(s.intersect_vertex_range(5, &HtRange { min: 1.0, max: 2.0 }, &mut changed));
    assert!(changed);
}

/// Behaviour: propagating from an empty set succeeds without touching anything.
/// Why: the original returns true when there is nothing to visit.
#[test]
fn propagate_empty_set_succeeds() {
    let mut s = sat();
    let mut verts = BTreeSet::new();
    assert!(s.propagate_range_constraints_of_verts(&mut verts));
}

/// Behaviour: propagating from a vertex that is not to be solved fails without recording it.
/// Why: the original returns false on a missing map entry before it stores the failed vertex.
#[test]
fn propagate_unknown_vertex_fails_without_recording() {
    let mut s = sat();
    let mut verts = BTreeSet::from([99]);
    assert!(!s.propagate_range_constraints_of_verts(&mut verts));
    assert_eq!(s.failed_vertex, 0);
}

/// Behaviour: propagating over an inverted range fails and records that vertex.
/// Why: a vertex with max below min has no feasible height; the original stores it in the failed vertex.
#[test]
fn propagate_inverted_range_records_failed_vertex() {
    let mut s = sat_with(&[(4, 1.0)]);
    s.insert_range_constraint(4, 12.0, 15.0);
    assert!(!s.do_initial_constraint_propagation());
    assert_eq!(s.failed_vertex, 4);
}

/// Behaviour: the initial propagation of a fixed vertex pushes it as potentially solved, once.
/// Why: a vertex with a single-height range is solved already; the solver pops it first when picking.
#[test]
fn initial_propagation_marks_fixed_vertex_solved() {
    let mut s = sat();
    s.insert_fixed_vertex(1, 4.0);
    assert!(s.do_initial_constraint_propagation());
    assert_ne!(flags_of(&s, 1) & FLAG_SOLVED, 0);
    let (mut v, mut h, mut changed) = (0, 0.0, true);
    assert!(s.pick_a_solution(&mut v, &mut h, &mut changed));
    assert_eq!((v, h, changed), (1, 4.0, false));
}

/// Behaviour: picking pops the potentially solved stack last-in first-out.
/// Why: the original takes the last pushed entry and shrinks the vector by one.
#[test]
fn pick_pops_potentially_solved_in_lifo_order() {
    let mut s = sat();
    assert!(s.mark_potentially_solved(1, 1.0));
    assert!(s.mark_potentially_solved(2, 2.0));
    let (mut v, mut h, mut changed) = (0, 0.0, true);
    assert!(s.pick_a_solution(&mut v, &mut h, &mut changed));
    assert_eq!((v, h, changed), (2, 2.0, false));
    assert!(s.pick_a_solution(&mut v, &mut h, &mut changed));
    assert_eq!((v, h, changed), (1, 1.0, false));
}

/// Behaviour: picking chooses the vertex with the narrowest range.
/// Why: the original scans the map for the smallest max - min.
#[test]
fn pick_chooses_narrowest_range() {
    let mut s = sat_with(&[(1, 5.0), (2, 4.5)]);
    s.insert_range_constraint(2, 4.0, 5.0);
    let (mut v, mut h, mut changed) = (0, 0.0, false);
    assert!(s.pick_a_solution(&mut v, &mut h, &mut changed));
    assert_eq!(v, 2);
    assert_eq!(h, 4.5);
    assert!(changed);
    assert_eq!(range_of(&s, 2), HtRange { min: 4.5, max: 4.5 });
    assert_ne!(flags_of(&s, 2) & FLAG_SOLVED, 0);
}

/// Behaviour: picking fails on a vertex with an inverted range and records it.
/// Why: a negative width means no height is feasible; the original stores the vertex and returns false.
#[test]
fn pick_fails_on_inverted_range() {
    let mut s = sat_with(&[(1, 5.0)]);
    s.insert_range_constraint(1, 12.0, 15.0);
    let (mut v, mut h, mut changed) = (0, 0.0, false);
    assert!(!s.pick_a_solution(&mut v, &mut h, &mut changed));
    assert_eq!(s.failed_vertex, 1);
}

/// Behaviour: the picked height is the vertex height clamped into its range.
/// Why: without a preference the original keeps the current height inside [min, max].
#[test]
fn pick_clamps_current_height_into_range() {
    for (given, expected) in [(20.0, 10.0), (-3.0, 0.0), (6.0, 6.0)] {
        let mut s = sat_with(&[(1, given)]);
        let (mut v, mut h, mut changed) = (0, 0.0, false);
        assert!(s.pick_a_solution(&mut v, &mut h, &mut changed));
        assert_eq!(h, expected);
    }
}

/// Behaviour: a preferred value inside the range wins over the current height; outside it is ignored.
/// Why: the original returns the preferred value when min <= value <= max, otherwise falls back to the clamped height.
#[test]
fn pick_uses_preferred_value_only_when_it_fits() {
    let mut s = sat_with(&[(1, 2.0)]);
    s.insert_preferred_value_constraint(1, 8.0);
    let (mut v, mut h, mut changed) = (0, 0.0, false);
    assert!(s.pick_a_solution(&mut v, &mut h, &mut changed));
    assert_eq!(h, 8.0);

    let mut s = sat_with(&[(1, 2.0)]);
    s.insert_preferred_value_constraint(1, 12.0);
    assert!(s.pick_a_solution(&mut v, &mut h, &mut changed));
    assert_eq!(h, 2.0);
}

/// Behaviour: a preferred range narrows the choice; a disjoint one is ignored.
/// Why: the original intersects the preferred range with the range (tolerance 0.01) and clamps the height into the result, or keeps the full range when they miss.
#[test]
fn pick_uses_preferred_range_when_it_overlaps() {
    let (mut v, mut h, mut changed) = (0, 0.0, false);
    let mut s = sat_with(&[(1, 2.0)]);
    s.insert_preferred_range_constraint(1, 6.0, 7.0);
    assert!(s.pick_a_solution(&mut v, &mut h, &mut changed));
    assert_eq!(h, 6.0);

    let mut s = sat_with(&[(1, 2.0)]);
    s.insert_preferred_range_constraint(1, 20.0, 30.0);
    assert!(s.pick_a_solution(&mut v, &mut h, &mut changed));
    assert_eq!(h, 2.0);
}

/// Behaviour: marking a solution records the height and removes the vertex from the to-solve map.
/// Why: `MarkSolution` stores the pair in the solved map and erases the pending entry.
#[test]
fn mark_solution_moves_vertex_to_solved() {
    let mut s = sat_with(&[(1, 5.0), (2, 5.0)]);
    s.mark_solution(1, 3.0);
    assert_eq!(s.height(1), Some(3.0));
    assert_eq!(s.height(2), None);
    assert!(s.to_solve().get(&1).is_none());
    assert_eq!(s.to_solve().len(), 1);
}

/// Behaviour: the solved vertex list is walked from the rewind point until it ends.
/// Why: `GetNextSolvedVertexAndItsHeight` returns each solved pair once after `RewindSolvedVertexList` and then false.
#[test]
fn solved_vertex_walk_visits_each_pair_once() {
    let mut s = sat();
    assert_eq!(s.next_solved_vertex_and_its_height(), None);
    for (v, h) in [(1, 1.0), (2, 2.0), (3, 3.0)] {
        s.mark_solution(v, h);
    }
    s.rewind_solved_vertex_list();
    let mut seen = Vec::new();
    while let Some((v, h)) = s.next_solved_vertex_and_its_height() {
        seen.push((v, h.to_bits()));
    }
    seen.sort_unstable();
    assert_eq!(seen, vec![(1, 1.0f32.to_bits()), (2, 2.0f32.to_bits()), (3, 3.0f32.to_bits())]);
    assert_eq!(s.next_solved_vertex_and_its_height(), None);
}

/// Behaviour: deleting the temporary data keeps the solved heights.
/// Why: `DeleteConstraintsAndOtherTemporaryData` clears the pending vertices and every constraint list but not the solved map.
#[test]
fn delete_temporary_data_keeps_solved_heights() {
    let mut s = sat_with(&[(1, 0.0), (2, 0.0), (3, 0.0)]);
    s.insert_equality_constraint(1, 2);
    s.insert_slope_constraint(1, 3, 1.0);
    s.mark_solution(3, 7.0);
    s.delete_constraints_and_other_temporary_data();
    assert!(s.to_solve().is_empty());
    assert!(s.equality_sets().is_empty());
    assert!(s.slope_constraints().is_empty());
    assert_eq!(s.height(3), Some(7.0));
}

/// Behaviour: solving with nothing to solve succeeds.
/// Why: the initial propagation over an empty map is true and the loop is skipped.
#[test]
fn solve_with_no_vertices_succeeds() {
    let mut s = sat();
    assert!(s.solve());
    assert!(s.solve_ok);
}

/// Behaviour: a free vertex is solved at its own height, clamped into the initial range.
/// Why: the solver picks the vertex and keeps its current height unless the range forbids it.
#[test]
fn solve_single_vertex_keeps_its_height() {
    let mut s = sat_with(&[(1, 5.0), (2, 20.0)]);
    assert!(s.solve());
    assert_eq!(s.height(1), Some(5.0));
    assert_eq!(s.height(2), Some(10.0));
    assert!(s.to_solve().is_empty());
}

/// Behaviour: a fixed vertex is solved at its fixed height.
/// Why: its single-height range wins over the height it was added with.
#[test]
fn solve_fixed_vertex_uses_fixed_height() {
    let mut s = sat_with(&[(1, 9.0)]);
    s.insert_range_constraint(1, 4.0, 4.0);
    assert!(s.solve());
    assert_eq!(s.height(1), Some(4.0));
}

/// Behaviour: tied vertices end up at the same height.
/// Why: fixing one vertex of an equality set narrows the others to that height, so all are solved there.
#[test]
fn solve_equality_gives_same_height() {
    let mut s = sat_with(&[(1, 0.0), (2, 9.0)]);
    s.insert_range_constraint(1, 3.0, 3.0);
    s.insert_equality_constraint(1, 2);
    assert!(s.solve());
    assert_eq!(s.height(1), Some(3.0));
    assert_eq!(s.height(2), Some(3.0));
}

/// Behaviour: a slope constraint limits how far a free vertex may sit from a fixed one.
/// Why: with h1 = 5 and slope 2 the other vertex is limited to [3, 7], so a requested 10 becomes 7.
#[test]
fn solve_slope_limits_free_vertex() {
    let mut s = sat_with(&[(1, 5.0), (2, 10.0)]);
    s.insert_range_constraint(1, 5.0, 5.0);
    s.insert_slope_constraint(1, 2, 2.0);
    assert!(s.solve());
    assert_eq!(s.height(1), Some(5.0));
    assert_eq!(s.height(2), Some(7.0));
}

/// Behaviour: contradictory constraints make the solve fail and record the offending vertex.
/// Why: a slope of 2 between heights 0 and 10 is impossible; the original reports failure and the vertex that failed.
#[test]
fn solve_fails_on_contradiction_and_clears_constraints() {
    let mut s = sat_with(&[(1, 0.0), (2, 10.0)]);
    s.insert_range_constraint(1, 0.0, 0.0);
    s.insert_range_constraint(2, 10.0, 10.0);
    s.insert_slope_constraint(1, 2, 2.0);
    assert!(!s.solve());
    assert!(!s.solve_ok);
    assert_eq!(s.failed_vertex, 1);
    assert!(s.to_solve().is_empty());
}

/// Behaviour: two tied vertices fixed at different heights make the solve fail.
/// Why: the equality update leaves an empty range beyond the tolerance.
#[test]
fn solve_fails_on_conflicting_equality() {
    let mut s = sat_with(&[(1, 0.0), (2, 5.0)]);
    s.insert_range_constraint(1, 0.0, 0.0);
    s.insert_range_constraint(2, 5.0, 5.0);
    s.insert_equality_constraint(1, 2);
    assert!(!s.solve());
}

/// Behaviour: the solved heights survive the solve until Shutdown.
/// Why: Solve only deletes the temporary data; the caller reads the heights afterwards.
#[test]
fn solved_heights_survive_solve_until_shutdown() {
    let mut s = sat_with(&[(1, 5.0)]);
    assert!(s.solve());
    assert_eq!(s.height(1), Some(5.0));
    assert!(s.shutdown());
    assert_eq!(s.height(1), None);
}
