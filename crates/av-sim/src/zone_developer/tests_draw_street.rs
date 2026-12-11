//! Street drawing and the simple parcellization: which street segments and lots are requested for a
//! region, in which order, and how a refused segment is retried.
use super::tests_support::*;
use super::*;

type Call = (i32, i32, i32, i32);

/// Runs `draw_street_in` and returns every street request; the n-th request is answered with
/// `answers[n]` (accepted when the list is exhausted).
fn draw(r: &CellRegion<i32>, from: (i32, i32), to: (i32, i32), singles: bool, answers: &[bool]) -> Vec<Call> {
    let mut calls = Vec::new();
    draw_street_in(r, from.0, from.1, to.0, to.1, singles, &mut |a, b, c, d| {
        let ok = answers.get(calls.len()).copied().unwrap_or(true);
        calls.push((a, b, c, d));
        ok
    });
    calls
}

/// Runs `simple_parcellize_in` and returns the street requests and the lots faced, in order.
fn parcellize(b: GridRect<i32>, mode: i32, side: i32, streets: bool, spacing: i32) -> (Vec<Call>, Vec<(i32, i32)>) {
    let mut draws = Vec::new();
    let mut faces = Vec::new();
    simple_parcellize_in(b, mode, side, streets, spacing, &mut |a, b, c, d| draws.push((a, b, c, d)), &mut |x, z| {
        faces.push((x, z));
    });
    (draws, faces)
}

/// Behaviour: a street from a cell to itself is laid as that one cell when it is inside the zone.
/// Why: the original treats a zero-length request as a single placement guarded by the zone bit.
#[test]
fn single_cell_inside_the_region_is_placed() {
    assert_eq!(draw(&region(0, 0, &["#"]), (0, 0), (0, 0), false, &[]), vec![(0, 0, 0, 0)]);
}

/// Behaviour: a street from a cell to itself outside the zone is ignored.
/// Why: the original returns before placing anything when the bit test fails or the cell is outside the bitmap.
#[test]
fn single_cell_outside_the_region_is_ignored() {
    assert!(draw(&region(0, 0, &["#"]), (5, 5), (5, 5), false, &[]).is_empty());
    assert!(draw(&region(0, 0, &["."]), (0, 0), (0, 0), false, &[]).is_empty());
}

/// Behaviour: a straight horizontal run inside the zone becomes one street segment.
/// Why: the original extends the run cell by cell while the zone bit is set and places it whole.
#[test]
fn horizontal_run_is_one_segment() {
    assert_eq!(draw(&region(0, 0, &["#####"]), (0, 0), (4, 0), false, &[]), vec![(0, 0, 4, 0)]);
}

/// Behaviour: a street drawn right to left keeps its direction.
/// Why: the original steps by -1 along x when the end is left of the start, so the segment runs from the start to the end.
#[test]
fn reversed_run_keeps_its_direction() {
    assert_eq!(draw(&region(0, 0, &["#####"]), (4, 0), (0, 0), false, &[]), vec![(4, 0, 0, 0)]);
}

/// Behaviour: a vertical run is one segment.
/// Why: the step along z is +1 when the end is further down and the x step is zero.
#[test]
fn vertical_run_is_one_segment() {
    let r = region(0, 0, &["#", "#", "#", "#"]);
    assert_eq!(draw(&r, (0, 0), (0, 3), false, &[]), vec![(0, 0, 0, 3)]);
}

/// Behaviour: a diagonal run is followed with both coordinates stepping together.
/// Why: the original adds both steps each time, so a diagonal zone strip is one segment.
#[test]
fn diagonal_run_is_one_segment() {
    let r = region(0, 0, &["#..", ".#.", "..#"]);
    assert_eq!(draw(&r, (0, 0), (2, 2), false, &[]), vec![(0, 0, 2, 2)]);
}

/// Behaviour: cells missing from the zone split the street into separate segments.
/// Why: each run of zone cells is placed on its own; the gap is skipped by stepping to the next set cell.
#[test]
fn gap_splits_the_street() {
    assert_eq!(draw(&region(0, 0, &["##.##"]), (0, 0), (4, 0), false, &[]), vec![(0, 0, 1, 0), (3, 0, 4, 0)]);
}

/// Behaviour: a street that starts outside the zone starts at the first zone cell.
/// Why: when the start cell is not in the zone the original steps toward the end until it finds a set cell.
#[test]
fn start_outside_the_region_moves_to_the_first_zone_cell() {
    assert_eq!(draw(&region(1, 0, &["####"]), (0, 0), (4, 0), false, &[]), vec![(1, 0, 4, 0)]);
}

/// Behaviour: when a segment is refused the street is retried with its first cell trimmed, then its last, then both.
/// Why: the original tries (start+1..end), then (start..end-1), then (start+1..end-1) and gives up after that.
#[test]
fn refused_segment_is_retried_with_trimmed_ends() {
    let calls = draw(&region(0, 0, &["#####"]), (0, 0), (4, 0), false, &[false, false, false, false]);
    assert_eq!(calls, vec![(0, 0, 4, 0), (1, 0, 4, 0), (0, 0, 3, 0), (1, 0, 3, 0)]);
}

/// Behaviour: the retries stop at the first one that is accepted.
/// Why: each retry is only attempted when the previous one returned false.
#[test]
fn retries_stop_after_the_first_success() {
    let r = region(0, 0, &["#####"]);
    assert_eq!(draw(&r, (0, 0), (4, 0), false, &[false, true]), vec![(0, 0, 4, 0), (1, 0, 4, 0)]);
    assert_eq!(draw(&r, (0, 0), (4, 0), false, &[false, false, true]).len(), 3);
}

/// Behaviour: with the singles option a run of several cells is laid whole and then cell by cell.
/// Why: the original places the run, then walks it placing every cell alone, ending with the last cell.
#[test]
fn singles_lay_the_run_and_then_each_cell() {
    let calls = draw(&region(0, 0, &["###"]), (0, 0), (2, 0), true, &[]);
    assert_eq!(calls, vec![(0, 0, 2, 0), (0, 0, 0, 0), (1, 0, 1, 0), (2, 0, 2, 0)]);
}

/// Behaviour: with the singles option a one-cell run is placed only as a single cell, once.
/// Why: the original skips the whole-run placement for a run whose start equals its end when singles is set.
#[test]
fn singles_place_a_lone_cell_once() {
    let calls = draw(&region(0, 0, &["#.##"]), (0, 0), (3, 0), true, &[]);
    assert_eq!(calls, vec![(0, 0, 0, 0), (2, 0, 3, 0), (2, 0, 2, 0), (3, 0, 3, 0)]);
}

/// Behaviour: when the walk reaches the end cell through a gap, the end cell is placed alone if it is in the zone.
/// Why: the original finishes with a single-cell placement of the end cell, guarded by the zone bit.
#[test]
fn end_cell_after_a_gap_is_placed_alone() {
    assert_eq!(draw(&region(0, 0, &["##.#"]), (0, 0), (3, 0), false, &[]), vec![(0, 0, 1, 0), (3, 0, 3, 0)]);
}

/// Behaviour: an end cell outside the zone is not placed.
/// Why: the original returns when the end cell's zone bit is clear.
#[test]
fn end_cell_outside_the_region_is_not_placed() {
    assert_eq!(draw(&region(0, 0, &["##"]), (0, 0), (3, 0), false, &[]), vec![(0, 0, 1, 0)]);
}

/// Behaviour: a refused end cell is retried by extending past it and by trimming the cell before it.
/// Why: the original tries (end,end), (end+1,end), (end,end-1), then (end+1,end-1) along the street direction.
#[test]
fn refused_end_cell_is_retried_three_ways() {
    let calls = draw(&region(0, 0, &["##.#"]), (0, 0), (3, 0), false, &[true, false, false, false, false]);
    assert_eq!(calls, vec![(0, 0, 1, 0), (3, 0, 3, 0), (4, 0, 3, 0), (3, 0, 2, 0), (4, 0, 2, 0)]);
}

/// Behaviour: without the street option only the lots are created, column by column, top to bottom.
/// Why: the original loops x outer and z inner over the bounds and asks for a 1x1 lot at each cell.
#[test]
fn parcellize_without_streets_only_faces_lots() {
    let (draws, faces) = parcellize(rect(3, 4, 4, 5), 0, 0, false, 2);
    assert!(draws.is_empty());
    assert_eq!(faces, vec![(3, 4), (3, 5), (4, 4), (4, 5)]);
}

/// Behaviour: a one-cell zone makes exactly one lot.
/// Why: the lot loops are inclusive on both ends.
#[test]
fn parcellize_single_cell_makes_one_lot() {
    let (draws, faces) = parcellize(rect(2, 2, 2, 2), 0, 0, true, 0);
    assert!(draws.is_empty());
    assert_eq!(faces, vec![(2, 2)]);
}

/// Behaviour: a zone whose first column is after its last makes no lots.
/// Why: the original guards the loop with x1 <= x2.
#[test]
fn parcellize_inverted_bounds_makes_nothing() {
    let (draws, faces) = parcellize(rect(5, 0, 2, 3), 0, 0, true, 0);
    assert!(draws.is_empty() && faces.is_empty());
}

/// Behaviour: streets are laid every third column and row (spacing 2), columns from the right and rows from the top, with two cells kept clear at the near edge.
/// Why: mode 0 starts the column scan at the right edge going left and the row scan at the top going down; a street needs at least two cells before it and two after it.
#[test]
fn parcellize_mode_0_scans_columns_from_the_right() {
    let (draws, faces) = parcellize(rect(0, 0, 9, 9), 0, 0, true, 2);
    assert_eq!(draws, vec![(7, 0, 7, 9), (4, 0, 4, 9), (0, 2, 9, 2), (0, 5, 9, 5)]);
    assert_eq!(faces.len(), 100);
    assert_eq!((faces[0], faces[99]), ((0, 0), (9, 9)));
}

/// Behaviour: mode 0 with side 3 scans the columns from the left instead.
/// Why: the original starts the column scan at x1 and steps up when the second setting is 3.
#[test]
fn parcellize_mode_0_side_3_scans_columns_from_the_left() {
    let (draws, _) = parcellize(rect(0, 0, 9, 9), 0, 3, true, 2);
    assert_eq!(draws, vec![(2, 0, 2, 9), (5, 0, 5, 9), (0, 2, 9, 2), (0, 5, 9, 5)]);
}

/// Behaviour: mode 1 scans columns from the right and rows from the top, or from the bottom when the second setting is not 0.
/// Why: mode 1 starts at x2 going left; the row scan starts at y1 going down for side 0 and at y2 going up otherwise.
#[test]
fn parcellize_mode_1_rows_depend_on_the_side() {
    let (top, _) = parcellize(rect(0, 0, 9, 9), 1, 0, true, 2);
    assert_eq!(top, vec![(7, 0, 7, 9), (4, 0, 4, 9), (0, 2, 9, 2), (0, 5, 9, 5)]);
    let (bottom, _) = parcellize(rect(0, 0, 9, 9), 1, 1, true, 2);
    assert_eq!(bottom, vec![(7, 0, 7, 9), (4, 0, 4, 9), (0, 7, 9, 7), (0, 4, 9, 4)]);
}

/// Behaviour: mode 2 scans rows from the bottom and columns from the right (or from the left with side 3).
/// Why: the original starts the row scan at y2 going up in this mode.
#[test]
fn parcellize_mode_2_scans_rows_from_the_bottom() {
    let (right, _) = parcellize(rect(0, 0, 9, 9), 2, 0, true, 2);
    assert_eq!(right, vec![(7, 0, 7, 9), (4, 0, 4, 9), (0, 7, 9, 7), (0, 4, 9, 4)]);
    let (left, _) = parcellize(rect(0, 0, 9, 9), 2, 3, true, 2);
    assert_eq!(left, vec![(2, 0, 2, 9), (5, 0, 5, 9), (0, 7, 9, 7), (0, 4, 9, 4)]);
}

/// Behaviour: mode 3 scans columns from the left and rows from the top (side 0) or the bottom.
/// Why: the original starts at x1 going right in this mode.
#[test]
fn parcellize_mode_3_scans_columns_from_the_left() {
    let (draws, _) = parcellize(rect(0, 0, 9, 9), 3, 0, true, 2);
    assert_eq!(draws, vec![(2, 0, 2, 9), (5, 0, 5, 9), (0, 2, 9, 2), (0, 5, 9, 5)]);
    let (bottom, _) = parcellize(rect(0, 0, 9, 9), 3, 1, true, 2);
    assert_eq!(bottom, vec![(2, 0, 2, 9), (5, 0, 5, 9), (0, 7, 9, 7), (0, 4, 9, 4)]);
}

/// Behaviour: spacing 0 puts a street in every column and row that leaves two cells on each side.
/// Why: the spacing counter is already at the limit, so only the two-cell margin stops a street.
#[test]
fn parcellize_spacing_zero_fills_every_allowed_line() {
    let (draws, _) = parcellize(rect(0, 0, 9, 9), 3, 0, true, 0);
    let columns: Vec<Call> = (2..=7).map(|x| (x, 0, x, 9)).collect();
    let rows: Vec<Call> = (2..=7).map(|z| (0, z, 9, z)).collect();
    assert_eq!(draws, [columns, rows].concat());
}

/// Behaviour: a zone too small to keep two cells clear on both sides gets no streets, but still gets its lots.
/// Why: a street is only drawn when at least two cells remain before and after it.
#[test]
fn parcellize_small_zone_gets_no_streets() {
    let (draws, faces) = parcellize(rect(0, 0, 3, 3), 3, 0, true, 0);
    assert!(draws.is_empty());
    assert_eq!(faces.len(), 16);
}

/// Behaviour: the street pattern is relative to the zone, not to the map origin.
/// Why: the margin and spacing tests compare against the zone's own bounds.
#[test]
fn parcellize_offset_zone_uses_relative_positions() {
    let (draws, faces) = parcellize(rect(10, 20, 19, 29), 3, 0, true, 2);
    assert_eq!(draws, vec![(12, 20, 12, 29), (15, 20, 15, 29), (10, 22, 19, 22), (10, 25, 19, 25)]);
    assert_eq!(faces[0], (10, 20));
}
