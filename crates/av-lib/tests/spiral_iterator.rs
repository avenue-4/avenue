//! Behaviour of the spiral iterator: the exact visiting order around a centre, the ring counter, clipping against the
//! bounding rectangle (square, rectangular, giant), and the degenerate 1x1 / outside-centre cases. Iterators are built
//! the way the callers build them (model loader and plumbing simulator): the first leg points along +x (mode 1) or
//! -x (mode 0), the centre is returned first.

use std::collections::HashSet;

use av_lib::spiral_iterator::SpiralIterator;

/// A spiral over the inclusive rectangle `[min_x, max_x] x [min_z, max_z]` around `(cx, cz)`. Mode 1 starts along +x,
/// any other mode along -x. A centre outside the rectangle starts exhausted.
fn spiral(min: (i32, i32), max: (i32, i32), c: (i32, i32), mode: u8) -> SpiralIterator {
    let d = if mode == 1 { 1 } else { -1 };
    let outside = min.0 > c.0 || min.1 > c.1 || max.0 < c.0 || max.1 < c.1;
    SpiralIterator {
        cur_x: c.0,
        cur_z: c.1,
        leg_end_x: c.0 + d,
        leg_end_z: c.1,
        min_x: min.0,
        min_z: min.1,
        max_x: max.0,
        max_z: max.1,
        mode,
        leg_len: d,
        state: if outside { 2 } else { 0 },
        axis: 1,
        blocked_mask: if outside { 15 } else { 0 },
        ring_counter: 0,
    }
}

/// Every `(x, z, ring)` the iterator yields until it is exhausted (with a safety cap against an endless walk).
fn walk(mut it: SpiralIterator) -> Vec<(i32, i32, i32)> {
    let mut out = Vec::new();
    let (mut x, mut z) = (0, 0);
    while it.get_next(&mut x, &mut z) {
        out.push((x, z, it.ring_counter));
        assert!(out.len() <= 4_000_000, "spiral did not terminate");
    }
    out
}

fn cells(v: &[(i32, i32, i32)]) -> Vec<(i32, i32)> {
    v.iter().map(|&(x, z, _)| (x, z)).collect()
}

/// Asserts that the walk visits every cell of the rectangle exactly once and nothing outside it.
fn assert_covers_exactly(v: &[(i32, i32, i32)], min: (i32, i32), max: (i32, i32)) {
    let mut seen = HashSet::new();
    for &(x, z, _) in v {
        assert!((min.0..=max.0).contains(&x) && (min.1..=max.1).contains(&z), "({x},{z}) outside {min:?}..{max:?}");
        assert!(seen.insert((x, z)), "({x},{z}) visited twice");
    }
    let area = usize::try_from((max.0 - min.0 + 1) * (max.1 - min.1 + 1)).unwrap();
    assert_eq!(seen.len(), area, "rectangle {min:?}..{max:?} not fully covered");
}

/// The 3x3 walk from the centre in mode 1: centre, +x, then counter-clockwise (in x/z) around the first ring.
#[test]
fn three_by_three_exact_order_mode_1() {
    let v = walk(spiral((0, 0), (2, 2), (1, 1), 1));
    assert_eq!(cells(&v), [(1, 1), (2, 1), (2, 2), (1, 2), (0, 2), (0, 1), (0, 0), (1, 0), (2, 0)]);
}

/// In mode 1 the ring counter is 0 at the centre and 1 for every cell of the first ring.
#[test]
fn three_by_three_ring_counter_mode_1() {
    let v = walk(spiral((0, 0), (2, 2), (1, 1), 1));
    let rings: Vec<i32> = v.iter().map(|&(_, _, r)| r).collect();
    assert_eq!(rings, [0, 1, 1, 1, 1, 1, 1, 1, 1]);
}

/// Unclipped, the second ring starts one step past the end of the first ring's last leg and follows the same turn
/// order; the ring counter there is 2.
#[test]
fn second_ring_exact_order_mode_1() {
    let v = walk(spiral((-10, -10), (10, 10), (0, 0), 1));
    let first_25: Vec<(i32, i32)> = cells(&v[..25]);
    assert_eq!(
        first_25,
        [
            (0, 0),
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
            (0, -1),
            (1, -1),
            (2, -1),
            (2, 0),
            (2, 1),
            (2, 2),
            (1, 2),
            (0, 2),
            (-1, 2),
            (-2, 2),
            (-2, 1),
            (-2, 0),
            (-2, -1),
            (-2, -2),
            (-1, -2),
            (0, -2),
            (1, -2),
            (2, -2),
        ]
    );
    assert_eq!(v[9].2, 2, "the first cell of ring 2 already reports ring 2");
}

/// Away from the edges, mode 1's ring counter equals the Chebyshev distance of each yielded cell from the centre,
/// which is what the plumbing simulator returns as the distance to water.
#[test]
fn ring_counter_is_chebyshev_distance_when_unclipped() {
    let v = walk(spiral((-20, -20), (20, 20), (0, 0), 1));
    for &(x, z, ring) in v.iter().take(19 * 19) {
        assert_eq!(ring, x.abs().max(z.abs()), "cell ({x},{z})");
    }
}

/// Cells come out ring by ring: the Chebyshev distance never decreases along an unclipped walk.
#[test]
fn distance_never_decreases_when_unclipped() {
    let v = walk(spiral((-15, -15), (15, 15), (0, 0), 1));
    let d: Vec<i32> = v.iter().take(29 * 29).map(|&(x, z, _)| x.abs().max(z.abs())).collect();
    assert!(d.windows(2).all(|w| w[0] <= w[1]), "{d:?}");
}

/// Consecutive cells of an unclipped walk are 4-neighbours, including the step from one ring into the next.
#[test]
fn consecutive_cells_are_adjacent_when_unclipped() {
    let v = walk(spiral((-12, -12), (12, 12), (0, 0), 1));
    for w in v[..23 * 23].windows(2) {
        let (a, b) = (w[0], w[1]);
        assert_eq!((a.0 - b.0).abs() + (a.1 - b.1).abs(), 1, "{a:?} -> {b:?}");
    }
}

/// Unclipped, mode 0 starts along -x and turns the other way round: x-, z+, x+, z-, covering the first ring once.
#[test]
fn three_by_three_exact_order_mode_0() {
    let v = walk(spiral((-5, -5), (5, 5), (0, 0), 0));
    assert_eq!(cells(&v)[..9], [(0, 0), (-1, 0), (-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1), (-1, -1)]);
    let rings: Vec<i32> = v[..9].iter().map(|&(_, _, r)| r).collect();
    assert_eq!(rings, [0, 1, 1, 1, 1, 1, 1, 1, 1]);
}

/// Mode 0's edge clamps are the ones written for mode 1's turn directions, so a clipped mode 0 walk can yield a cell
/// just outside the rectangle at a turn (here `(2, 0)` for the 2x2 area), while still visiting every inside cell once.
/// Every caller in the game uses mode 1; this records the mode 0 behaviour as it is.
#[test]
fn clipped_mode_0_can_step_outside_at_a_turn() {
    let v = walk(spiral((0, 0), (1, 1), (1, 1), 0));
    assert_eq!(cells(&v), [(1, 1), (0, 1), (2, 0), (1, 0), (0, 0)]);
}

/// A centred square grid is covered exactly once in mode 1 (the game's mode), for odd and even sides.
#[test]
fn centred_square_grids_are_covered_once() {
    for side in [1, 2, 3, 4, 5, 8, 16, 17] {
        let c = (side / 2, side / 2);
        let v = walk(spiral((0, 0), (side - 1, side - 1), c, 1));
        assert_covers_exactly(&v, (0, 0), (side - 1, side - 1));
        assert_eq!(v[0], (c.0, c.1, 0), "the centre comes first");
    }
}

/// An off-centre start clips the spiral against the near edges and still covers the whole rectangle exactly once.
#[test]
fn off_centre_start_is_clipped_and_covers_once() {
    for c in [(0, 0), (7, 7), (7, 0), (0, 7), (2, 5), (6, 1)] {
        let v = walk(spiral((0, 0), (7, 7), c, 1));
        assert_covers_exactly(&v, (0, 0), (7, 7));
        assert_eq!(cells(&v)[0], c);
    }
}

/// Rectangular areas (wider than tall and taller than wide) are covered exactly once from any interior start.
#[test]
fn rectangular_areas_are_covered_once() {
    let rects = [((0, 0), (9, 2)), ((0, 0), (2, 9)), ((3, 5), (12, 6)), ((-4, -2), (4, 2)), ((10, 0), (10, 6))];
    for (min, max) in rects {
        for cx in min.0..=max.0 {
            for cz in min.1..=max.1 {
                let v = walk(spiral(min, max, (cx, cz), 1));
                assert_covers_exactly(&v, min, max);
            }
        }
    }
}

/// Every start cell of a small square works: full, duplicate-free coverage regardless of position.
#[test]
fn every_start_of_a_six_by_six_covers_once() {
    for cx in 0..6 {
        for cz in 0..6 {
            let v = walk(spiral((0, 0), (5, 5), (cx, cz), 1));
            assert_covers_exactly(&v, (0, 0), (5, 5));
        }
    }
}

/// A giant rectangular city area (640x384 tracts of 16 cells: 40x24) is covered exactly once from a corner and from
/// the middle.
#[test]
fn giant_rectangular_area_is_covered_once() {
    let (min, max) = ((0, 0), (39, 23));
    for c in [(0, 0), (39, 23), (20, 12), (39, 0)] {
        let v = walk(spiral(min, max, c, 1));
        assert_covers_exactly(&v, min, max);
    }
}

/// A plumbing-style search window (a range around a cell, clamped to a 256x256 map) visits exactly the clamped window.
#[test]
fn clamped_search_window_on_map_edge() {
    let (x, z, range) = (2, 254, 4);
    let min = ((x - range).max(0), (z - range).max(0));
    let max = ((x + range).min(255), (z + range).min(255));
    let v = walk(spiral(min, max, (x, z), 1));
    assert_eq!(min, (0, 250));
    assert_eq!(max, (6, 255));
    assert_covers_exactly(&v, min, max);
}

/// A 1x1 rectangle yields only its single cell, then is exhausted.
#[test]
fn one_by_one_yields_a_single_cell() {
    let v = walk(spiral((5, 9), (5, 9), (5, 9), 1));
    assert_eq!(cells(&v), [(5, 9)]);
}

/// A single row and a single column are walked along their only axis, each cell once.
#[test]
fn single_row_and_column() {
    let v = walk(spiral((0, 3), (6, 3), (3, 3), 1));
    assert_covers_exactly(&v, (0, 3), (6, 3));
    let v = walk(spiral((3, 0), (3, 6), (3, 3), 1));
    assert_covers_exactly(&v, (3, 0), (3, 6));
}

/// A centre outside the rectangle starts exhausted: nothing is yielded and the outputs are not written.
#[test]
fn centre_outside_yields_nothing() {
    let mut it = spiral((0, 0), (3, 3), (4, 1), 1);
    let (mut x, mut z) = (-7, -7);
    assert!(!it.get_next(&mut x, &mut z));
    assert_eq!((x, z), (-7, -7));
}

/// After exhaustion the iterator stays exhausted (state 2, every side blocked) and leaves the outputs alone.
#[test]
fn exhausted_iterator_stays_exhausted() {
    let mut it = spiral((0, 0), (2, 2), (1, 1), 1);
    let (mut x, mut z) = (0, 0);
    let mut n = 0;
    while it.get_next(&mut x, &mut z) {
        n += 1;
    }
    assert_eq!(n, 9);
    assert_eq!((it.state, it.blocked_mask), (2, 15));
    let (mut x, mut z) = (42, 43);
    for _ in 0..3 {
        assert!(!it.get_next(&mut x, &mut z));
    }
    assert_eq!((x, z), (42, 43));
}

/// The iterator is a plain value: a copy taken mid-walk continues independently with the same remaining cells.
#[test]
fn copies_continue_independently() {
    let mut it = spiral((0, 0), (4, 4), (2, 2), 1);
    let (mut x, mut z) = (0, 0);
    for _ in 0..7 {
        assert!(it.get_next(&mut x, &mut z));
    }
    let copy = it;
    assert_eq!(walk(it), walk(copy));
}

/// A clipped 4x2 area started on its bottom edge yields its 8 cells, and only then are all four sides blocked.
#[test]
fn blocked_mask_completes_only_at_the_end() {
    let mut it = spiral((0, 0), (3, 1), (1, 0), 1);
    let (mut x, mut z) = (0, 0);
    let mut yielded = 0;
    while it.get_next(&mut x, &mut z) {
        yielded += 1;
    }
    assert_eq!(yielded, 8);
    assert_eq!((it.state, it.blocked_mask), (2, 15));
}
