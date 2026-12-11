//! Zone region helpers: shrinking a region to its used cells and cutting out connected cells.
use super::tests_support::*;
use super::*;

/// Behaviour: a region with no set cells shrinks to a single clear cell at its corner.
/// Why: with nothing set the original uses a 0,0,0,0 box, so the region becomes one cell at its own origin.
#[test]
fn compress_empty_region_becomes_one_clear_cell() {
    let mut r = region(5, 7, &["...", "...", "..."]);
    compress_region(&mut r);
    assert_eq!(r.bounds, rect(5, 7, 5, 7));
    assert_eq!((r.width, r.height), (1, 1));
    assert_eq!(picture(&r), vec!["."]);
}

/// Behaviour: a region that already touches all four of its sides is left alone.
/// Why: the original returns early when the used cells span the whole region.
#[test]
fn compress_full_region_is_unchanged() {
    let mut r = region(2, 3, &["#.#", "...", "#.#"]);
    let before = r.clone();
    compress_region(&mut r);
    assert_eq!(r, before);
}

/// Behaviour: a one-cell set region is unchanged.
/// Why: its used box is the whole region.
#[test]
fn compress_one_set_cell_is_unchanged() {
    let mut r = region(0, 0, &["#"]);
    let before = r.clone();
    compress_region(&mut r);
    assert_eq!(r, before);
}

/// Behaviour: a single set cell in a larger region shrinks to a one-cell region at that cell's map position.
/// Why: the new bounds are the used box offset by the old origin.
#[test]
fn compress_single_cell_moves_the_bounds() {
    let mut r = region(10, 20, &["....", "....", ".#..", "...."]);
    compress_region(&mut r);
    assert_eq!(r.bounds, rect(11, 22, 11, 22));
    assert_eq!((r.width, r.height), (1, 1));
    assert_eq!(picture(&r), vec!["#"]);
}

/// Behaviour: the bounding box of an L shape is cut out with the cells in place.
/// Why: cells are copied bit by bit from the used box, so the clear corner stays clear.
#[test]
fn compress_keeps_the_shape_inside_the_box() {
    let mut r = region(0, 0, &[".....", ".##..", "..#..", "....."]);
    compress_region(&mut r);
    assert_eq!(r.bounds, rect(1, 1, 2, 2));
    assert_eq!(picture(&r), vec!["##", ".#"]);
}

/// Behaviour: a region taller than 32 rows keeps cells from the second bit word.
/// Why: bit z of a column lives in word z / 32; the copy must read and write the right word.
#[test]
fn compress_handles_cells_beyond_the_first_word() {
    let mut rows = vec!["..."; 40];
    rows[35] = ".#.";
    rows[2] = "...";
    let mut r = region(0, 0, &rows);
    compress_region(&mut r);
    assert_eq!(r.bounds, rect(1, 35, 1, 35));
    assert_eq!(picture(&r), vec!["#"]);
}

/// Behaviour: a region touching only some sides is cut on the other sides.
/// Why: the early return needs the used box to span the full width and height.
#[test]
fn compress_cuts_only_the_unused_sides() {
    let mut r = region(0, 0, &["#..", "#.#", "..."]);
    compress_region(&mut r);
    assert_eq!(r.bounds, rect(0, 0, 2, 1));
    assert_eq!(picture(&r), vec!["#..", "#.#"]);
}

/// Behaviour: extracting from a set cell moves the connected set cells out of the source.
/// Why: the original flips every cell it collects in the source and sets them in a new region of the same size.
#[test]
fn extract_set_cells_moves_the_connected_group() {
    let mut r = region(4, 6, &["##.", "#..", "..#"]);
    let out = extract_connected_cells(&mut r, 0, 0);
    assert_eq!(picture(&out), vec!["##.", "#..", "..."]);
    assert_eq!(picture(&r), vec!["...", "...", "..#"]);
    assert_eq!(out.bounds, r.bounds);
}

/// Behaviour: diagonal neighbours are not connected.
/// Why: the original only looks right, down, left and up.
#[test]
fn extract_does_not_follow_diagonals() {
    let mut r = region(0, 0, &["#.", ".#"]);
    let out = extract_connected_cells(&mut r, 0, 0);
    assert_eq!(picture(&out), vec!["#.", ".."]);
    assert_eq!(picture(&r), vec!["..", ".#"]);
}

/// Behaviour: a group surrounded by clear cells is extracted alone, including the far corner.
/// Why: the search spreads through every set neighbour.
#[test]
fn extract_follows_a_winding_group() {
    let mut r = region(0, 0, &["#.#", "#.#", "###"]);
    let out = extract_connected_cells(&mut r, 2, 0);
    assert_eq!(picture(&out), vec!["#.#", "#.#", "###"]);
    assert_eq!(picture(&r), vec!["...", "...", "..."]);
}

/// Behaviour: extracting from a clear cell works on the clear cells instead: the result has every cell set except the connected clear group, and the group is set in the source.
/// Why: the original starts the new region with the opposite of the start cell's value and flips the same cells in both.
#[test]
fn extract_from_a_clear_cell_inverts_the_roles() {
    let mut r = region(0, 0, &["##.", "#..", "..#"]);
    let out = extract_connected_cells(&mut r, 2, 0);
    assert_eq!(picture(&out), vec!["##.", "#..", "..#"]);
    assert_eq!(picture(&r), vec!["###", "###", "###"]);
}

/// Behaviour: a lone set cell is extracted by itself.
/// Why: no neighbour matches, so the group is just the start cell.
#[test]
fn extract_lone_cell() {
    let mut r = region(0, 0, &["##.", "#..", "..#"]);
    let out = extract_connected_cells(&mut r, 2, 2);
    assert_eq!(picture(&out), vec!["...", "...", "..#"]);
    assert_eq!(picture(&r), vec!["##.", "#..", "..."]);
}
