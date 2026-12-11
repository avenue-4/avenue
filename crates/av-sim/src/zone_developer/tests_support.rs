//! Helpers shared by the zone developer tests: cell regions written as ASCII pictures.
use super::*;

/// Builds a region whose top-left cell is (`x1`, `y1`) from a picture: one string per z row, one
/// character per x column, `#` for a set cell and anything else for a clear one.
pub(super) fn region(x1: i32, y1: i32, picture: &[&str]) -> CellRegion<i32> {
    let h = picture.len();
    let w = picture[0].len();
    let words = h.div_ceil(32);
    let mut rows = vec![vec![0u32; words]; w];
    for (z, line) in picture.iter().enumerate() {
        for (x, c) in line.bytes().enumerate() {
            if c == b'#' {
                rows[x][z >> 5] |= 1 << (z & 31);
            }
        }
    }
    CellRegion {
        bounds: GridRect { x1, y1, x2: x1 + i32::try_from(w).unwrap() - 1, y2: y1 + i32::try_from(h).unwrap() - 1 },
        unused_10: 0,
        width: u32::try_from(w).unwrap(),
        height: u32::try_from(h).unwrap(),
        row_word_count: u32::try_from(words).unwrap(),
        rows,
    }
}

/// The picture of a region, the inverse of [`region`].
pub(super) fn picture(r: &CellRegion<i32>) -> Vec<String> {
    (0..r.height).map(|z| (0..r.width).map(|x| if r.is_cell_set(x, z) { '#' } else { '.' }).collect()).collect()
}

/// A rectangle from its four corners.
pub(super) fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
    GridRect { x1, y1, x2, y2 }
}
