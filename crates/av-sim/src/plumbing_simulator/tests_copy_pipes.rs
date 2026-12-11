//! Idle state 2 copies the pipe bit of every cell the scanning iterator visits into the flood grid. The copy
//! borrows the simulator state once for the whole walk instead of twice per cell (once to step the iterator, once
//! to read the cell map); it must write the same cells, in the same order, and leave the iterator where the
//! per-cell walk left it.
use super::*;

/// The per-cell walk as idle state 2 ran it before: the iterator stepped and the map read one call at a time.
fn per_cell_reference(it: &mut ScanningIterator, map: &[u8], cell_count_x: i32, rows: &[Vec<Cell<u8>>]) {
    scan_reset(it);
    while let Some((x, z)) = scan_next(it) {
        let i = (cell_count_x.cast_unsigned()).wrapping_mul(z.cast_unsigned()).wrapping_add(x.cast_unsigned()) as usize;
        rows[x.wrap::<usize>()][z.wrap::<usize>()].set(map[i] >> 1 & 8);
    }
}

/// A `side` by `side` cell map with pipes (0x10) and other bits scattered by a fixed formula, and a grid of 0xff.
fn fixture(side: usize) -> (Vec<u8>, Vec<Vec<Cell<u8>>>) {
    let map = (0..side * side).map(|i| ((i * 2_654_435_761usize) >> 7) as u8).collect();
    let rows = (0..side).map(|_| (0..side).map(|_| Cell::new(0xff)).collect()).collect();
    (map, rows)
}

fn flat(rows: &[Vec<Cell<u8>>]) -> Vec<u8> {
    rows.iter().flatten().map(Cell::get).collect()
}

/// An iterator over `left..=right` by `top..=bottom` with step `step`, as Init and saves set it up.
fn iterator(left: i32, top: i32, right: i32, bottom: i32, step: u32) -> ScanningIterator {
    let mut it = new_scanning_iterator();
    it.rect = IntRect { left, top, right, bottom };
    it.value_c = step;
    it.byte_0 = 1;
    it.value_4 = 17;
    it.value_8 = -3;
    it
}

/// Behaviour: the single-borrow copy writes the same grid and leaves the iterator in the same state as the
/// per-cell walk, on 64, 256 and 512 cell maps, for the whole map, a sub-rectangle, steps of 1 to 3, and a
/// rectangle that leaves out the origin (no cell at all).
/// Why: only the borrows moved; the cells visited, their order and the iterator's end state are the walk's.
#[test]
fn copy_matches_the_per_cell_walk() {
    for side in [64usize, 256, 512] {
        let n = side.trunc::<i32>();
        for (left, top, right, bottom, step) in [
            (0, 0, n - 1, n - 1, 1),
            (0, 0, n / 2, n - 9, 1),
            (0, 0, n - 1, n - 1, 2),
            (0, 0, n - 3, n / 3, 3),
            (1, 0, n - 1, n - 1, 1),
        ] {
            let case = format!("side {side} rect ({left}, {top}, {right}, {bottom}) step {step}");
            let (map, expected_rows) = fixture(side);
            let mut expected_it = iterator(left, top, right, bottom, step);
            per_cell_reference(&mut expected_it, &map, n, &expected_rows);
            let (_, rows) = fixture(side);
            let mut it = iterator(left, top, right, bottom, step);
            copy_pipe_bits(&mut it, Some(&map), n, &rows);
            assert_eq!(flat(&rows), flat(&expected_rows), "{case}");
            assert_eq!(it, expected_it, "{case}");
        }
    }
}

/// Behaviour: a walk that visits no cell does not need the cell map; one that visits a cell panics without it.
/// Why: the per-cell walk read the map only for a visited cell, so a missing map crashed only then.
#[test]
fn the_cell_map_is_needed_only_for_a_visited_cell() {
    let (_, rows) = fixture(8);
    let mut empty = iterator(1, 0, 7, 7, 1);
    copy_pipe_bits(&mut empty, None, 8, &rows);
    assert_eq!(empty.byte_0, 2);
    let visited = std::panic::catch_unwind(|| {
        let (_, rows) = fixture(8);
        let mut it = iterator(0, 0, 7, 7, 1);
        copy_pipe_bits(&mut it, None, 8, &rows);
    });
    assert!(visited.is_err());
}
