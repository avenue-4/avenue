//! Every member is static.
//! Simulation grids are borrowed as rows of `Cell`s (`&[Vec<Cell<T>>]`); local grids are `Vec<Vec<u8>>` passed by
//! `&mut`; lists are slices or Vecs.
//! The simulation grids expose their data through `GetGridData`.

use crate::response_curve::ResponseCurve;
use av_iface::{GridPoint, SimGridInterface};
use rayon::prelude::*;
use std::cell::Cell;

use framework::cast::*;
use framework::x86::cvttss2si as cvtt;

/// Smallest cell count worth waking the thread pool for; smaller jobs stay on the calling thread.
pub const PARALLEL_MIN_CELLS: usize = 4096;

/// Rewrites every element of `out` with `f(index, old)`, on the thread pool from [`PARALLEL_MIN_CELLS`] elements up.
/// `f` sees only its own element, so the result does not depend on the thread count.
pub fn map_cells<T: Send>(out: &mut [T], f: impl Fn(usize, &mut T) + Sync) {
    if out.len() < PARALLEL_MIN_CELLS {
        out.iter_mut().enumerate().for_each(|(i, v)| f(i, v));
    } else {
        out.par_iter_mut().with_min_len(1024).enumerate().for_each(|(i, v)| f(i, v));
    }
}

/// Copies the `rows` by `cols` corner of a grid into a flat row-major buffer; `None` if the grid is smaller.
fn snapshot<T: Copy>(grid: &[Vec<Cell<T>>], rows: usize, cols: usize) -> Option<Vec<T>> {
    let mut out = Vec::with_capacity(rows.checked_mul(cols)?);
    for row in grid.get(..rows)? {
        out.extend(row.get(..cols)?.iter().map(Cell::get));
    }
    Some(out)
}

/// Writes a flat row-major buffer back to the corner of the grid it was copied from.
fn write_back<T: Copy>(grid: &[Vec<Cell<T>>], cols: usize, values: &[T]) {
    for (row, chunk) in grid.iter().zip(values.chunks_exact(cols)) {
        for (cell, v) in row.iter().zip(chunk) {
            cell.set(*v);
        }
    }
}

/// Rewrites every cell of the `count_x` by `count_z` corner of a grid with `f(x, z, old)`, on the thread pool from
/// [`PARALLEL_MIN_CELLS`] cells up. `f` sees only its own cell, so the result does not depend on the thread count.
/// Returns false without touching anything when the grid is smaller than the counts; the caller then runs its own walk.
pub fn map_grid_cells<T: Copy + Send>(
    rows: &[Vec<Cell<T>>],
    count_x: i32,
    count_z: i32,
    f: impl Fn(usize, usize, T) -> T + Sync,
) -> bool {
    let (Ok(height), Ok(width)) = (usize::try_from(count_x.max(0)), usize::try_from(count_z.max(0))) else {
        return false;
    };
    let Some(mut cells) = snapshot(rows, height, width) else { return false };
    if width == 0 {
        return true;
    }
    map_cells(&mut cells, |n, cell| *cell = f(n / width, n % width, *cell));
    write_back(rows, width, &cells);
    true
}

/// The resolution and storage of one side of [`process_two_grids_parallel`].
pub struct GridView<'a, T> {
    pub shift: i32,
    pub count_x: i32,
    pub count_z: i32,
    pub rows: &'a [Vec<Cell<T>>],
}

/// Parallel form of the two-grid walk: applies `cb` once to each destination tract with the source value brought
/// to the destination resolution (same shift: the same tract; finer destination: the covering source tract, over
/// the source counts; coarser destination: the wrapping integer sum of the covered block, shifted right twice by
/// the shift difference and narrowed by `from_i32`).
///
/// Inputs are copied to plain buffers, rows are computed independently and stored back on the calling thread.
/// Returns false without touching anything when the extents do not fit the grids (or the shift difference is not
/// a small number); the caller then runs its sequential walk.
pub fn process_two_grids_parallel<D, S>(
    dst: &GridView<'_, D>,
    src: &GridView<'_, S>,
    to_i32: impl Fn(S) -> i32 + Sync,
    from_i32: impl Fn(i32) -> S + Sync,
    cb: impl Fn(&mut D, S) + Sync,
) -> bool
where
    D: Copy + Send,
    S: Copy + Send + Sync,
{
    let diff = dst.shift.wrapping_sub(src.shift);
    let d = diff.unsigned_abs();
    if d >= 16 {
        return false;
    }
    let len = |n: i32| usize::try_from(n.max(0)).ok();
    let (Some(dx), Some(dz), Some(sx), Some(sz)) =
        (len(dst.count_x), len(dst.count_z), len(src.count_x), len(src.count_z))
    else {
        return false;
    };
    // The destination extent written, and the source extent read.
    let extents = match diff.signum() {
        0 => Some((dx, dz, dx, dz)),
        -1 => sx.checked_mul(1 << d).zip(sz.checked_mul(1 << d)).map(|(x, z)| (x, z, sx, sz)),
        _ => dx.checked_mul(1 << d).zip(dz.checked_mul(1 << d)).map(|(x, z)| (dx, dz, x, z)),
    };
    let Some((out_x, out_z, in_x, in_z)) = extents else { return false };
    if out_x == 0 || out_z == 0 {
        return true;
    }
    let (Some(mut out), Some(input)) = (snapshot(dst.rows, out_x, out_z), snapshot(src.rows, in_x, in_z)) else {
        return false;
    };
    let row = |x: usize, cells: &mut [D]| {
        for (z, cell) in cells.iter_mut().enumerate() {
            let v = match diff.signum() {
                0 => input[x * in_z + z],
                -1 => input[(x >> d) * in_z + (z >> d)],
                _ => {
                    let mut sum = 0i32;
                    for bx in x << d..(x + 1) << d {
                        for v in &input[bx * in_z + (z << d)..bx * in_z + ((z + 1) << d)] {
                            sum = sum.wrapping_add(to_i32(*v));
                        }
                    }
                    from_i32((sum >> d) >> d)
                }
            };
            cb(cell, v);
        }
    };
    if out.len() < PARALLEL_MIN_CELLS {
        out.chunks_mut(out_z).enumerate().for_each(|(x, cells)| row(x, cells));
    } else {
        out.par_chunks_mut(out_z).enumerate().for_each(|(x, cells)| row(x, cells));
    }
    write_back(dst.rows, out_z, &out);
    true
}

/// Default flood-fill test: reads the cell through the caller's get function and compares it with the old value.
fn flood_fill_default_test_function(x: i32, y: i32, value: i32, get: &mut dyn FnMut(i32, i32) -> i32) -> bool {
    get(x, y) == value
}

/// Expand: every cell equal to `value` lowers its four neighbours (clamped to the border) to `value + 1` (u8, wraps) when they are above it.
/// The row above is `r > 1 ? r - 1 : 0`, the column to the left `c > 1 ? c - 1 : 0`.
fn expand(grid: &mut [Vec<u8>], rows: i32, cols: u32, value: u8) -> bool {
    let mut changed = false;
    if rows > 0 {
        let next = value.wrapping_add(1);
        let cols = cols.cast_signed();
        let mut r: i64 = 0;
        loop {
            let up = if r > 1 { (r - 1).trunc::<u32>() as usize } else { 0 };
            let down = (if r + 1 < i64::from(rows) { (r + 1).trunc::<i32>() } else { rows - 1 }).wrap::<usize>();
            let ri = r.wrap::<usize>();
            for c in 0..cols {
                let c = c.wrap::<usize>();
                if grid[ri][c] == value {
                    if grid[up][c] > next {
                        grid[up][c] = next;
                        changed = true;
                    }
                    if grid[down][c] > next {
                        grid[down][c] = next;
                        changed = true;
                    }
                    let left = c.saturating_sub(1);
                    if grid[ri][left] > next {
                        grid[ri][left] = next;
                        changed = true;
                    }
                    let right =
                        if (c.wrap::<i64>() + 1) < i64::from(cols) { c + 1 } else { (cols - 1).wrap::<usize>() };
                    if grid[ri][right] > next {
                        grid[ri][right] = next;
                        changed = true;
                    }
                }
            }
            if r + 1 == i64::from(rows) {
                break;
            }
            r += 1;
        }
    }
    changed
}

/// The new value of one cell at distance `d` from a source; cells on a source or out of reach keep theirs.
#[inline]
fn distance_effect_cell(old: u8, d: u8, distance: f32, strength: f32, slope: f32) -> u8 {
    let fd = f32::from(d);
    if d == 0 || distance <= fd || distance.is_nan() {
        return old;
    }
    let v = cvtt(f32::from(old) + strength - fd * slope);
    let v = if v < 0 { 0 } else { v };
    if v >= 255 { 255 } else { v.trunc::<u8>() }
}

/// One chamfer pass over a line: `d = min(d + 1, cell)`, starting at 255, `ORing` `cell ^ d` into
/// the change mask (the loops of `ExpandFastOnePass` and `FloodFillDistance`).
#[inline]
fn relax(cell: &mut u8, d: &mut i32, changed: &mut i32) {
    let v = i32::from(*cell);
    *d = if *d + 1 > v { v } else { *d + 1 };
    *changed |= v ^ *d;
    *cell = d.trunc::<u8>();
}

/// Forward and backward chamfer pass over every line of a flat buffer (lines of `len` cells) in parallel; returns the OR of the change masks.
fn relax_lines_parallel(buf: &mut [u8], len: usize) -> i32 {
    buf.par_chunks_mut(len)
        .map(|line| {
            let mut changed = 0i32;
            let mut d = 255;
            for cell in line.iter_mut() {
                relax(cell, &mut d, &mut changed);
            }
            let mut d = 255;
            for cell in line.iter_mut().rev() {
                relax(cell, &mut d, &mut changed);
            }
            changed
        })
        .reduce(|| 0, |a, b| a | b)
}

/// `RADIUS_LOOKUP`: 31 rows of 31 f32, `sqrt(dx² + dz²)` to three decimals for dx, dz in -15..=15. Precomputed table.
#[rustfmt::skip]
static RADIUS_LOOKUP: [[f32; 31]; 31] = [
    [21.213, 20.518, 19.849, 19.209, 18.601, 18.028, 17.493, 17.0, 16.553, 16.155, 15.811, 15.524, 15.297, 15.133, 15.033, 15.0, 15.033, 15.133, 15.297, 15.524, 15.811, 16.155, 16.553, 17.0, 17.493, 18.028, 18.601, 19.209, 19.849, 20.518, 21.213],
    [20.518, 19.799, 19.105, 18.439, 17.804, 17.205, 16.643, 16.125, 15.652, 15.232, 14.866, 14.56, 14.318, 14.142, 14.036, 14.0, 14.036, 14.142, 14.318, 14.56, 14.866, 15.232, 15.652, 16.125, 16.643, 17.205, 17.804, 18.439, 19.105, 19.799, 20.518],
    [19.849, 19.105, 18.385, 17.692, 17.029, 16.401, 15.811, 15.264, 14.765, 14.318, 13.928, 13.601, 13.342, 13.153, 13.038, 13.0, 13.038, 13.153, 13.342, 13.601, 13.928, 14.318, 14.765, 15.264, 15.811, 16.401, 17.029, 17.692, 18.385, 19.105, 19.849],
    [19.209, 18.439, 17.692, 16.971, 16.279, 15.62, 15.0, 14.422, 13.892, 13.416, 13.0, 12.649, 12.369, 12.166, 12.042, 12.0, 12.042, 12.166, 12.369, 12.649, 13.0, 13.416, 13.892, 14.422, 15.0, 15.62, 16.279, 16.971, 17.692, 18.439, 19.209],
    [18.601, 17.804, 17.029, 16.279, 15.556, 14.866, 14.213, 13.601, 13.038, 12.53, 12.083, 11.705, 11.402, 11.18, 11.045, 11.0, 11.045, 11.18, 11.402, 11.705, 12.083, 12.53, 13.038, 13.601, 14.213, 14.866, 15.556, 16.279, 17.029, 17.804, 18.601],
    [18.028, 17.205, 16.401, 15.62, 14.866, 14.142, 13.454, 12.806, 12.207, 11.662, 11.18, 10.77, 10.44, 10.198, 10.05, 1e+01, 10.05, 10.198, 10.44, 10.77, 11.18, 11.662, 12.207, 12.806, 13.454, 14.142, 14.866, 15.62, 16.401, 17.205, 18.028],
    [17.493, 16.643, 15.811, 15.0, 14.213, 13.454, 12.728, 12.042, 11.402, 10.817, 10.296, 9.849, 9.487, 9.22, 9.055, 9.0, 9.055, 9.22, 9.487, 9.849, 10.296, 10.817, 11.402, 12.042, 12.728, 13.454, 14.213, 15.0, 15.811, 16.643, 17.493],
    [17.0, 16.125, 15.264, 14.422, 13.601, 12.806, 12.042, 11.314, 10.63, 1e+01, 9.434, 8.944, 8.544, 8.246, 8.062, 8.0, 8.062, 8.246, 8.544, 8.944, 9.434, 1e+01, 10.63, 11.314, 12.042, 12.806, 13.601, 14.422, 15.264, 16.125, 17.0],
    [16.553, 15.652, 14.765, 13.892, 13.038, 12.207, 11.402, 10.63, 9.899, 9.22, 8.602, 8.062, 7.616, 7.28, 7.071, 7.0, 7.071, 7.28, 7.616, 8.062, 8.602, 9.22, 9.899, 10.63, 11.402, 12.207, 13.038, 13.892, 14.765, 15.652, 16.553],
    [16.155, 15.232, 14.318, 13.416, 12.53, 11.662, 10.817, 1e+01, 9.22, 8.485, 7.81, 7.211, 6.708, 6.325, 6.083, 6.0, 6.083, 6.325, 6.708, 7.211, 7.81, 8.485, 9.22, 1e+01, 10.817, 11.662, 12.53, 13.416, 14.318, 15.232, 16.155],
    [15.811, 14.866, 13.928, 13.0, 12.083, 11.18, 10.296, 9.434, 8.602, 7.81, 7.071, 6.403, 5.831, 5.385, 5.099, 5.0, 5.099, 5.385, 5.831, 6.403, 7.071, 7.81, 8.602, 9.434, 10.296, 11.18, 12.083, 13.0, 13.928, 14.866, 15.811],
    [15.524, 14.56, 13.601, 12.649, 11.705, 10.77, 9.849, 8.944, 8.062, 7.211, 6.403, 5.657, 5.0, 4.472, 4.123, 4.0, 4.123, 4.472, 5.0, 5.657, 6.403, 7.211, 8.062, 8.944, 9.849, 10.77, 11.705, 12.649, 13.601, 14.56, 15.524],
    [15.297, 14.318, 13.342, 12.369, 11.402, 10.44, 9.487, 8.544, 7.616, 6.708, 5.831, 5.0, 4.243, 3.606, 3.162, 3.0, 3.162, 3.606, 4.243, 5.0, 5.831, 6.708, 7.616, 8.544, 9.487, 10.44, 11.402, 12.369, 13.342, 14.318, 15.297],
    [15.133, 14.142, 13.153, 12.166, 11.18, 10.198, 9.22, 8.246, 7.28, 6.325, 5.385, 4.472, 3.606, 2.828, 2.236, 2.0, 2.236, 2.828, 3.606, 4.472, 5.385, 6.325, 7.28, 8.246, 9.22, 10.198, 11.18, 12.166, 13.153, 14.142, 15.133],
    [15.033, 14.036, 13.038, 12.042, 11.045, 10.05, 9.055, 8.062, 7.071, 6.083, 5.099, 4.123, 3.162, 2.236, 1.414, 1.0, 1.414, 2.236, 3.162, 4.123, 5.099, 6.083, 7.071, 8.062, 9.055, 10.05, 11.045, 12.042, 13.038, 14.036, 15.033],
    [15.0, 14.0, 13.0, 12.0, 11.0, 1e+01, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 1e+01, 11.0, 12.0, 13.0, 14.0, 15.0],
    [15.033, 14.036, 13.038, 12.042, 11.045, 10.05, 9.055, 8.062, 7.071, 6.083, 5.099, 4.123, 3.162, 2.236, 1.414, 1.0, 1.414, 2.236, 3.162, 4.123, 5.099, 6.083, 7.071, 8.062, 9.055, 10.05, 11.045, 12.042, 13.038, 14.036, 15.033],
    [15.133, 14.142, 13.153, 12.166, 11.18, 10.198, 9.22, 8.246, 7.28, 6.325, 5.385, 4.472, 3.606, 2.828, 2.236, 2.0, 2.236, 2.828, 3.606, 4.472, 5.385, 6.325, 7.28, 8.246, 9.22, 10.198, 11.18, 12.166, 13.153, 14.142, 15.133],
    [15.297, 14.318, 13.342, 12.369, 11.402, 10.44, 9.487, 8.544, 7.616, 6.708, 5.831, 5.0, 4.243, 3.606, 3.162, 3.0, 3.162, 3.606, 4.243, 5.0, 5.831, 6.708, 7.616, 8.544, 9.487, 10.44, 11.402, 12.369, 13.342, 14.318, 15.297],
    [15.524, 14.56, 13.601, 12.649, 11.705, 10.77, 9.849, 8.944, 8.062, 7.211, 6.403, 5.657, 5.0, 4.472, 4.123, 4.0, 4.123, 4.472, 5.0, 5.657, 6.403, 7.211, 8.062, 8.944, 9.849, 10.77, 11.705, 12.649, 13.601, 14.56, 15.524],
    [15.811, 14.866, 13.928, 13.0, 12.083, 11.18, 10.296, 9.434, 8.602, 7.81, 7.071, 6.403, 5.831, 5.385, 5.099, 5.0, 5.099, 5.385, 5.831, 6.403, 7.071, 7.81, 8.602, 9.434, 10.296, 11.18, 12.083, 13.0, 13.928, 14.866, 15.811],
    [16.155, 15.232, 14.318, 13.416, 12.53, 11.662, 10.817, 1e+01, 9.22, 8.485, 7.81, 7.211, 6.708, 6.325, 6.083, 6.0, 6.083, 6.325, 6.708, 7.211, 7.81, 8.485, 9.22, 1e+01, 10.817, 11.662, 12.53, 13.416, 14.318, 15.232, 16.155],
    [16.553, 15.652, 14.765, 13.892, 13.038, 12.207, 11.402, 10.63, 9.899, 9.22, 8.602, 8.062, 7.616, 7.28, 7.071, 7.0, 7.071, 7.28, 7.616, 8.062, 8.602, 9.22, 9.899, 10.63, 11.402, 12.207, 13.038, 13.892, 14.765, 15.652, 16.553],
    [17.0, 16.125, 15.264, 14.422, 13.601, 12.806, 12.042, 11.314, 10.63, 1e+01, 9.434, 8.944, 8.544, 8.246, 8.062, 8.0, 8.062, 8.246, 8.544, 8.944, 9.434, 1e+01, 10.63, 11.314, 12.042, 12.806, 13.601, 14.422, 15.264, 16.125, 17.0],
    [17.493, 16.643, 15.811, 15.0, 14.213, 13.454, 12.728, 12.042, 11.402, 10.817, 10.296, 9.849, 9.487, 9.22, 9.055, 9.0, 9.055, 9.22, 9.487, 9.849, 10.296, 10.817, 11.402, 12.042, 12.728, 13.454, 14.213, 15.0, 15.811, 16.643, 17.493],
    [18.028, 17.205, 16.401, 15.62, 14.866, 14.142, 13.454, 12.806, 12.207, 11.662, 11.18, 10.77, 10.44, 10.198, 10.05, 1e+01, 10.05, 10.198, 10.44, 10.77, 11.18, 11.662, 12.207, 12.806, 13.454, 14.142, 14.866, 15.62, 16.401, 17.205, 18.028],
    [18.601, 17.804, 17.029, 16.279, 15.556, 14.866, 14.213, 13.601, 13.038, 12.53, 12.083, 11.705, 11.402, 11.18, 11.045, 11.0, 11.045, 11.18, 11.402, 11.705, 12.083, 12.53, 13.038, 13.601, 14.213, 14.866, 15.556, 16.279, 17.029, 17.804, 18.601],
    [19.209, 18.439, 17.692, 16.971, 16.279, 15.62, 15.0, 14.422, 13.892, 13.416, 13.0, 12.649, 12.369, 12.166, 12.042, 12.0, 12.042, 12.166, 12.369, 12.649, 13.0, 13.416, 13.892, 14.422, 15.0, 15.62, 16.279, 16.971, 17.692, 18.439, 19.209],
    [19.849, 19.105, 18.385, 17.692, 17.029, 16.401, 15.811, 15.264, 14.765, 14.318, 13.928, 13.601, 13.342, 13.153, 13.038, 13.0, 13.038, 13.153, 13.342, 13.601, 13.928, 14.318, 14.765, 15.264, 15.811, 16.401, 17.029, 17.692, 18.385, 19.105, 19.849],
    [20.518, 19.799, 19.105, 18.439, 17.804, 17.205, 16.643, 16.125, 15.652, 15.232, 14.866, 14.56, 14.318, 14.142, 14.036, 14.0, 14.036, 14.142, 14.318, 14.56, 14.866, 15.232, 15.652, 16.125, 16.643, 17.205, 17.804, 18.439, 19.105, 19.799, 20.518],
    [21.213, 20.518, 19.849, 19.209, 18.601, 18.028, 17.493, 17.0, 16.553, 16.155, 15.811, 15.524, 15.297, 15.133, 15.033, 15.0, 15.033, 15.133, 15.297, 15.524, 15.811, 16.155, 16.553, 17.0, 17.493, 18.028, 18.601, 19.209, 19.849, 20.518, 21.213],
];

/// The two `AddRadiusEffect` overloads (u8 and i8) differ only in the cell type and the clamp; both go through this.
/// `rows`/`cols` bound x/z, `(cx, cz)` is the center.
/// `radius` is rounded via the `+ 12582912.0f` trick; up to 15 the distance comes from [`RADIUS_LOOKUP`], above it from `sqrt(dz² + dx²)`.
/// A cell changes when `radius > d`: `cell + round(center - d * ((center - edge) / radius))`, clamped by `clamp`.
/// All integer arithmetic wraps at 32 bits.
#[allow(clippy::too_many_arguments)]
fn add_radius_effect_impl<T: Copy>(
    grid: &[Vec<Cell<T>>],
    rows: i32,
    cols: i32,
    cx: i32,
    cz: i32,
    radius: f32,
    center: f32,
    edge: f32,
    to_i32: impl Fn(T) -> i32,
    clamp: impl Fn(i32) -> T,
) {
    const MAGIC: f32 = 12582912.0;
    const MAGIC_BITS: i32 = 0x4b40_0000;
    let bits = (MAGIC + radius).to_bits().cast_signed();
    let r = bits.wrapping_sub(MAGIC_BITS);
    let x_min = {
        let v = cx.wrapping_sub(r);
        if v < 0 { 0 } else { v }
    };
    let x_end = bits.wrapping_add(cx).wrapping_sub(MAGIC_BITS);
    let x_max = if x_end < rows { x_end } else { rows.wrapping_sub(1) };
    let z_min = {
        let v = cz.wrapping_sub(r);
        if v < 0 { 0 } else { v }
    };
    let z_end = bits.wrapping_add(cz).wrapping_sub(MAGIC_BITS);
    let z_max = if z_end < cols { z_end } else { cols.wrapping_sub(1) };
    let slope = (center - edge) / radius;
    if x_min > x_max {
        return;
    }
    let apply = |cell: &Cell<T>, d: f32| {
        let v = to_i32(cell.get())
            .wrapping_add(((center - d * slope) + MAGIC).to_bits().cast_signed())
            .wrapping_sub(MAGIC_BITS);
        cell.set(clamp(v));
    };
    if bits <= 0x4b40_000f {
        // Loops run as do-while; the lookup row is x - cx + 15, the column z - cz + 15.
        for x in x_min..=x_max {
            if z_min > z_max {
                continue;
            }
            let row = &RADIUS_LOOKUP[(15i32.wrapping_sub(cx).wrapping_add(x)).wrap::<usize>()];
            for z in z_min..=z_max {
                let d = row[z.wrapping_sub(cz).wrapping_add(15).wrap::<usize>()];
                if radius > d {
                    apply(&grid[x.wrap::<usize>()][z.wrap::<usize>()], d);
                }
            }
        }
    } else {
        // dx² is hoisted out of the z loop, then `sqrt(dz² + dx²)` is taken.
        for x in x_min..=x_max {
            if z_min > z_max {
                continue;
            }
            let dx = x.wrapping_sub(cx).to_f32_lossy();
            let dx2 = dx * dx;
            for z in z_min..=z_max {
                let dz = z.wrapping_sub(cz).to_f32_lossy();
                let d = (dz * dz + dx2).sqrt();
                if radius > d {
                    apply(&grid[x.wrap::<usize>()][z.wrap::<usize>()], d);
                }
            }
        }
    }
}

pub struct MapUtilities;

impl MapUtilities {
    /// `AddRadiusEffect` for u8 grids: clamp to 0..=255.
    #[allow(clippy::too_many_arguments)]
    pub fn add_radius_effect_u8(
        grid: &[Vec<Cell<u8>>],
        rows: i32,
        cols: i32,
        cx: i32,
        cz: i32,
        radius: f32,
        center: f32,
        edge: f32,
    ) {
        add_radius_effect_impl(grid, rows, cols, cx, cz, radius, center, edge, i32::from, |v| {
            let v = if v < 0 { 0 } else { v };
            if v >= 255 { 255 } else { v.trunc::<u8>() }
        });
    }

    /// `AddRadiusEffect` for i8 grids: clamp to -128..=127.
    #[allow(clippy::too_many_arguments)]
    pub fn add_radius_effect_i8(
        grid: &[Vec<Cell<i8>>],
        rows: i32,
        cols: i32,
        cx: i32,
        cz: i32,
        radius: f32,
        center: f32,
        edge: f32,
    ) {
        add_radius_effect_impl(grid, rows, cols, cx, cz, radius, center, edge, i32::from, |v| {
            let v = if v <= -129 { -128 } else { v };
            if v >= 127 { 127 } else { v.trunc::<i8>() }
        });
    }

    /// `AddRadiusEffect` for i16 grids: clamp to -32768..=32767.
    #[allow(clippy::too_many_arguments)]
    pub fn add_radius_effect_i16(
        grid: &[Vec<Cell<i16>>],
        rows: i32,
        cols: i32,
        cx: i32,
        cz: i32,
        radius: f32,
        center: f32,
        edge: f32,
    ) {
        add_radius_effect_impl(grid, rows, cols, cx, cz, radius, center, edge, i32::from, |v| {
            let v = if v <= -32769 { -32768 } else { v };
            if v >= 32767 { 32767 } else { v.trunc::<i16>() }
        });
    }

    /// Float operations are performed in this order (all single precision).
    /// Note: when the mask tract is 0, the z position is not advanced.
    #[allow(clippy::too_many_arguments)]
    pub fn add_radius_effect_with_curves(
        cell_grid: Option<&dyn SimGridInterface<u8>>,
        effect_grid: &dyn SimGridInterface<f32>,
        cell_curves: &[ResponseCurve],
        x: f32,
        z: f32,
        radius: f32,
        distance_curves: &[ResponseCurve],
        magnitude: f32,
        max_value: f32,
        scale: i32,
        divisor_grid: &dyn SimGridInterface<u8>,
        mask_grid: &dyn SimGridInterface<u16>,
        total: &mut f32,
    ) {
        let tract_size = effect_grid.get_tract_size();
        let w = effect_grid.get_tract_width_x();
        let mut x_min = cvtt((x - radius) / w);
        let mut x_max = cvtt((x + radius) / w);
        let z_lo = cvtt((z - radius) / w);
        let mut z_max = cvtt((z + radius) / w);
        if x_min < 0 {
            x_min = 0;
        }
        if effect_grid.get_tract_count_x() <= x_max {
            x_max = effect_grid.get_tract_count_x() - 1;
        }
        let z_min = if z_lo >= 0 { z_lo } else { 0 };
        if effect_grid.get_tract_count_z() <= z_max {
            z_max = effect_grid.get_tract_count_z() - 1;
        }
        let divisors = divisor_grid.get_grid_data();
        let effects = effect_grid.get_grid_data();
        if x_min > x_max {
            return;
        }
        let half = 0.5f32 * w;
        let mut xpos = x_min.to_f32_lossy() * w + half;
        let zpos0 = z_min.to_f32_lossy() * w + half;
        let fscale = scale.to_f32_lossy();
        let mut xi = i64::from(x_min);
        loop {
            if z_min <= z_max {
                let dx = xpos - x;
                let dx2 = dx * dx;
                let cell_x = tract_size.wrapping_mul(xi.trunc::<i32>());
                let mut zi = i64::from(z_min);
                let mut zpos = zpos0;
                loop {
                    if mask_grid.get_tract_value(xi.trunc::<i32>(), zi.trunc::<i32>()) != 0 {
                        let dz = zpos - z;
                        let d = (dz * dz + dx2).sqrt();
                        if radius >= d {
                            let mut acc = 1.0f32;
                            if !distance_curves.is_empty() {
                                let input = 1.0f32 - (radius - d) / radius;
                                for c in distance_curves {
                                    acc *= c.get_output_value(input) / 100.0f32;
                                }
                            }
                            if let Some(cg) = cell_grid {
                                let cell_z = tract_size.wrapping_mul(zi.trunc::<i32>());
                                for c in cell_curves {
                                    let v = cg.get_cell_value(cell_x, cell_z);
                                    acc *= c.get_output_value(f32::from(v)) / 100.0f32;
                                }
                            }
                            let mut eff = acc * magnitude;
                            let mut v = mask_grid.get_tract_value(xi.trunc::<i32>(), zi.trunc::<i32>());
                            let b = divisors[xi.wrap::<usize>()][zi.wrap::<usize>()].get();
                            if b != 0 {
                                let f = fscale / f32::from(b);
                                eff *= f;
                                v = cvtt(f32::from(v) * f).trunc::<u16>();
                            }
                            *total += f32::from(v) * eff;
                            let cell = &effects[xi.wrap::<usize>()][zi.wrap::<usize>()];
                            let sum = eff + cell.get();
                            cell.set(if max_value < sum { max_value } else { sum });
                        }
                        zpos += w;
                    }
                    if zi >= i64::from(z_max) {
                        break;
                    }
                    zi += 1;
                }
            }
            xpos += w;
            if xi >= i64::from(x_max) {
                break;
            }
            xi += 1;
        }
    }

    /// `AddDistanceEffect`: a local distance map (255 everywhere, 0 where `source == value`) grows by Expand `(int)distance` times; each cell with 0 < d < distance gets `grid + strength - d * slope`, slope = (strength - falloff) / distance, truncated and clamped to 0..255.
    #[allow(clippy::too_many_arguments)]
    pub fn add_distance_effect(
        grid: &[Vec<Cell<u8>>],
        rows: i32,
        cols: i32,
        source: &[Vec<Cell<u8>>],
        value: u8,
        distance: f32,
        strength: f32,
        falloff: f32,
    ) {
        let mut dist: Vec<Vec<u8>> = vec![Vec::new(); rows.wrap::<usize>()];
        for row in &mut dist {
            row.resize(cols.wrap::<usize>(), 255); // MAX_UINT8
        }
        for i in 0..rows {
            for j in 0..cols {
                if source[i.wrap::<usize>()][j.wrap::<usize>()].get() == value {
                    dist[i.wrap::<usize>()][j.wrap::<usize>()] = 0;
                }
            }
        }
        let mut k = 0i32;
        while k < cvtt(distance) {
            expand(&mut dist, rows, cols.cast_unsigned(), k.trunc::<u8>());
            k += 1;
        }
        let slope = (strength - falloff) / distance;
        let (height, width) = (rows.wrap::<usize>(), cols.max(0).wrap::<usize>());
        if height == 0 || width == 0 {
            return;
        }
        let mut cells = snapshot(grid, height, width).expect("grid smaller than the distance effect extent");
        map_cells(&mut cells, |n, cell| {
            *cell = distance_effect_cell(*cell, dist[n / width][n % width], distance, strength, slope);
        });
        write_back(grid, width, &cells);
    }

    /// Forward and backward chamfer pass on each row, then on each column; returns the OR of `old ^ new` (0 when nothing changed).
    ///
    /// Large grids are copied into a flat buffer; the rows are relaxed in parallel, then the columns (on a transposed
    /// copy) in parallel. Every line is independent and the change mask is an OR, so the result equals the
    /// sequential walk for any thread count.
    pub fn expand_fast_one_pass(grid: &[Vec<Cell<u8>>], rows: i32, cols: i32) -> i32 {
        let (height, width) = (rows.max(0).wrap::<usize>(), cols.max(0).wrap::<usize>());
        if height * width >= PARALLEL_MIN_CELLS
            && let Some(mut flat) = snapshot(grid, height, width)
        {
            let changed = relax_lines_parallel(&mut flat, width);
            let mut columns = vec![0u8; flat.len()];
            for (r, line) in flat.chunks_exact(width).enumerate() {
                for (c, v) in line.iter().enumerate() {
                    columns[c * height + r] = *v;
                }
            }
            let changed = changed | relax_lines_parallel(&mut columns, height);
            for (r, row) in grid.iter().take(height).enumerate() {
                for (c, cell) in row.iter().take(width).enumerate() {
                    cell.set(columns[c * height + r]);
                }
            }
            return changed;
        }
        Self::expand_fast_one_pass_serial(grid, rows, cols)
    }

    /// The sequential form of [`Self::expand_fast_one_pass`].
    fn expand_fast_one_pass_serial(grid: &[Vec<Cell<u8>>], rows: i32, cols: i32) -> i32 {
        let mut changed = 0i32;
        let relax = |cell: &Cell<u8>, d: &mut i32, changed: &mut i32| {
            let mut v = cell.get();
            relax(&mut v, d, changed);
            cell.set(v);
        };
        for r in 0..rows {
            if cols > 0 {
                let row = &grid[r.wrap::<usize>()];
                let mut d = 255;
                #[allow(clippy::needless_range_loop, reason = "the bound is cols, not the slice length")]
                for c in 0..cols.wrap::<usize>() {
                    relax(&row[c], &mut d, &mut changed);
                }
                let mut d = 255;
                for c in (0..cols.wrap::<usize>()).rev() {
                    relax(&row[c], &mut d, &mut changed);
                }
            }
        }
        #[allow(clippy::needless_range_loop, reason = "the bound is cols, not the slice length")]
        for c in 0..cols.max(0).wrap::<usize>() {
            if rows > 0 {
                let mut d = 255;
                #[allow(clippy::needless_range_loop, reason = "the bound is rows, not the slice length")]
                for r in 0..rows.wrap::<usize>() {
                    relax(&grid[r][c], &mut d, &mut changed);
                }
                let mut d = 255;
                for r in (0..rows.wrap::<usize>()).rev() {
                    relax(&grid[r][c], &mut d, &mut changed);
                }
            }
        }
        changed
    }

    /// Sets 0 where the source (rescaled by the tract shift difference) holds `value`, 255 elsewhere.
    /// Known quirk: the store goes to `dst[x][0]` for every z, and with equal shifts the test reads `src[x][0]`.
    pub fn flood_fill_distance_setup(
        dst: Option<&dyn SimGridInterface<u8>>,
        src: Option<&dyn SimGridInterface<u8>>,
        value: u8,
    ) {
        let (Some(dst), Some(src)) = (dst, src) else { return };
        let d = dst.get_grid_data();
        let cx = dst.get_tract_count_x();
        let cz = dst.get_tract_count_z();
        let dshift = dst.get_tract_shift();
        let sshift = src.get_tract_shift();
        let s = src.get_grid_data();
        if cx <= 0 {
            return;
        }
        let rd = |i: i32, j: i32| s[i.wrap::<usize>()][j.wrap::<usize>()].get();
        let diff = dshift.wrapping_sub(sshift);
        let neg = diff.wrapping_neg();
        let mut x: i32 = 0;
        loop {
            if cz > 0 {
                let xs = x >> (neg & 31);
                let x0 = x << (diff & 31);
                let x1 = (x + 1) << (diff & 31);
                for z in 0..cz {
                    // Three-way split on the shift difference, kept as the original's chain.
                    #[allow(clippy::comparison_chain)]
                    let v: u8 = if diff == 0 {
                        if rd(x, 0) == value { 0 } else { 0xff }
                    } else if diff < 0 {
                        if rd(xs, z >> (neg & 31)) == value { 0 } else { 0xff }
                    } else {
                        let z0 = z << (diff & 31);
                        let z1 = (z + 1) << (diff & 31);
                        let mut c = 0xffu8;
                        let mut i = x0;
                        while i < x1 {
                            let mut j = z0;
                            while j < z1 {
                                if rd(i, j) == value {
                                    c = 0;
                                    i = x1;
                                    j = z1;
                                }
                                j += 1;
                            }
                            i += 1;
                        }
                        c
                    };
                    d[x.wrap::<usize>()][0].set(v);
                }
            }
            if x + 1 == cx {
                break;
            }
            x += 1;
        }
    }

    /// Runs setup, then the `ExpandFastOnePass` passes (same order) until a pass changes nothing.
    pub fn flood_fill_distance_grid(
        dst: Option<&dyn SimGridInterface<u8>>,
        src: Option<&dyn SimGridInterface<u8>>,
        value: u8,
    ) {
        let (Some(dst), Some(src)) = (dst, src) else { return };
        Self::flood_fill_distance_setup(Some(dst), Some(src), value);
        let data = dst.get_grid_data();
        let cx = dst.get_tract_count_x();
        let cz = dst.get_tract_count_z();
        let grid = &data;
        while Self::expand_fast_one_pass(grid, cx, cz) != 0 {}
    }

    /// Expand from `start` up to `start + count` (u8), stopping at the first level that changes nothing; returns that level, or `start + count`.
    pub fn flood_fill_distance(grid: &mut [Vec<u8>], start: u8, count: u8) -> u8 {
        let end = count.wrapping_add(start);
        let rows = grid.len().trunc::<i32>();
        if rows <= 0 {
            return 0;
        }
        let cols = grid[0].len().trunc::<u32>();
        let mut d = start;
        while d < end {
            if !expand(grid, rows, cols, d) {
                return d;
            }
            d = d.wrapping_add(1);
        }
        end
    }

    /// Scanline seed fill over [`x_min`, `x_max`) x [`y_min`, `y_max`) with a stack of 10000 segments (160000 bytes; pushes beyond it are dropped).
    /// The callback and data pairs are closures here; `test == None` is the default test (get == old value), and only then does `old == new_value` return early.
    #[allow(clippy::too_many_arguments)]
    pub fn flood_fill(
        x: i32,
        y: i32,
        new_value: i32,
        x_min: i32,
        y_min: i32,
        x_max: i32,
        y_max: i32,
        get: &mut dyn FnMut(i32, i32) -> i32,
        set: &mut dyn FnMut(i32, i32, i32),
        mut test: Option<&mut dyn FnMut(i32, i32, i32) -> bool>,
    ) {
        const STACK_MAX: usize = 10000;
        let old = get(x, y);
        if old == new_value && test.is_none() {
            return;
        }
        if !(x >= x_min && x < x_max && y >= y_min && y < y_max) {
            return;
        }
        let mut check = |cx: i32, cy: i32| -> bool {
            match test.as_mut() {
                Some(t) => t(cx, cy, old),
                None => flood_fill_default_test_function(cx, cy, old, get),
            }
        };
        // Segments [y, xl, xr, dy]; popping yields the row y + dy.
        let mut stack: Vec<[i32; 4]> = Vec::with_capacity(STACK_MAX);
        let mut y1 = y;
        let first_y = if y_max - 1 > y1 {
            let f = y1;
            y1 += 1;
            f
        } else {
            y1 - 1
        };
        stack.push([first_y, x, x, 1]);
        stack.push([y1, x, x, -1]);
        while let Some([py, xl, xr, dy]) = stack.pop() {
            let yy = py + dy;
            let mut cx = xl;
            let mut l = 0;
            let mut fill_right = false;
            if cx >= x_min {
                let mut k = cx;
                let stop;
                loop {
                    if !check(k, yy) {
                        stop = k;
                        break;
                    }
                    set(k, yy, new_value);
                    if k <= x_min {
                        stop = k - 1;
                        break;
                    }
                    k -= 1;
                }
                if stop < cx {
                    l = stop + 1;
                    if l < cx && py >= y_min && py < y_max && stack.len() < STACK_MAX {
                        stack.push([yy, l, cx - 1, -dy]);
                    }
                    cx += 1;
                    fill_right = true;
                } else {
                    cx = stop;
                }
            }
            loop {
                if fill_right {
                    while cx < x_max && check(cx, yy) {
                        set(cx, yy, new_value);
                        cx += 1;
                    }
                    let ny = yy + dy;
                    if ny >= y_min && ny < y_max && stack.len() < STACK_MAX {
                        stack.push([yy, l, cx - 1, dy]);
                    }
                    let r1 = xr + 1;
                    if cx > r1 && py >= y_min && py < y_max && stack.len() < STACK_MAX {
                        stack.push([yy, r1, cx - 1, -dy]);
                    }
                }
                let mut found = false;
                while cx < xr {
                    if check(cx + 1, yy) {
                        cx += 1;
                        l = cx;
                        found = true;
                        break;
                    }
                    cx += 1;
                }
                if !found {
                    break;
                }
                fill_right = true;
            }
        }
    }

    /// Appends every tract whose center is within `radius` of (x, z), x outer and z inner.
    #[allow(clippy::too_many_arguments)]
    pub fn get_tracts_in_radius(
        x: f32,
        z: f32,
        radius: f32,
        width: f32,
        count_x: u32,
        count_z: u32,
        out: &mut Vec<GridPoint<u32>>,
    ) {
        let x_lo = cvtt((x - radius) / width);
        let x_hi = cvtt((x + radius) / width);
        let z_lo = cvtt((z - radius) / width);
        let z_hi = cvtt((z + radius) / width);
        let mut xi = if x_lo < 0 { 0 } else { x_lo };
        let z_start = if z_lo > 0 { z_lo } else { 0 };
        let half = 0.5f32 * width;
        let r2 = radius * radius;
        let mut xpos = xi.to_f32_lossy() * width + half;
        let zpos0 = z_start.to_f32_lossy() * width + half;
        let x_end = if x_hi < count_x.cast_signed() { x_hi } else { count_x.cast_signed() - 1 };
        let z_end = if z_hi < count_z.cast_signed() { z_hi } else { count_z.cast_signed() - 1 };
        while xi <= x_end {
            let mut zi = z_start - 1;
            let dx = xpos - x;
            let dx2 = dx * dx;
            let mut zpos = zpos0;
            while zi < z_end {
                zi += 1;
                let dz = zpos - z;
                if r2 >= dz * dz + dx2 {
                    out.push(GridPoint { x: xi.cast_unsigned(), y: zi.cast_unsigned() });
                }
                zpos += width;
            }
            xpos += width;
            xi += 1;
        }
    }
}

#[cfg(test)]
mod tests_parallel {
    use super::*;

    fn on_pool<R: Send>(threads: usize, f: impl FnOnce() -> R + Send) -> R {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build().expect("thread pool").install(f)
    }

    /// Seeded xorshift stream, so that every run builds the same grids.
    fn stream(seed: u32) -> impl FnMut() -> u32 {
        let mut s = seed;
        move || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s
        }
    }

    type Rows = Vec<Vec<Cell<u8>>>;

    fn rows(side: usize, mut value: impl FnMut() -> u8) -> Rows {
        (0..side).map(|_| (0..side).map(|_| Cell::new(value())).collect()).collect()
    }

    fn inputs(side: usize) -> (Rows, Rows) {
        let mut r = stream(0x1234_5678);
        let grid = rows(side, || [0, 1, 254, 255, r().to_le_bytes()[0]][(r() % 5) as usize]);
        let mut r = stream(0x0bad_cafe);
        let source = rows(side, || u8::from(r() % 97 != 0));
        (grid, source)
    }

    fn flat(g: &Rows) -> Vec<u8> {
        g.iter().flatten().map(Cell::get).collect()
    }

    /// The effect with a plain nested loop over the final pass.
    fn sequential(side: usize, distance: f32, strength: f32, falloff: f32) -> Vec<u8> {
        let (grid, source) = inputs(side);
        let mut dist: Vec<Vec<u8>> =
            source.iter().map(|r| r.iter().map(|c| if c.get() == 0 { 0 } else { 255 }).collect()).collect();
        for k in 0..cvtt(distance) {
            expand(&mut dist, side.trunc::<i32>(), side.trunc::<u32>(), k.trunc::<u8>());
        }
        let slope = (strength - falloff) / distance;
        for (row, dist) in grid.iter().zip(&dist) {
            for (cell, &d) in row.iter().zip(dist) {
                if d != 0 && distance > f32::from(d) {
                    let v = cvtt(f32::from(cell.get()) + strength - f32::from(d) * slope);
                    cell.set(v.clamp(0, 255).trunc::<u8>());
                }
            }
        }
        flat(&grid)
    }

    fn actual(side: usize, distance: f32, strength: f32, falloff: f32) -> Vec<u8> {
        let (grid, source) = inputs(side);
        let n = side.trunc::<i32>();
        MapUtilities::add_distance_effect(&grid, n, n, &source, 0, distance, strength, falloff);
        flat(&grid)
    }

    #[test]
    fn distance_effect_is_identical_for_any_thread_count() {
        for side in [256usize, 512] {
            // Upward and downward clamping extremes.
            for (distance, strength, falloff) in [(12.0, 400.0, 0.0), (9.0, -400.0, -10.0), (7.5, 33.3, 1.7)] {
                let expected = sequential(side, distance, strength, falloff);
                assert_ne!(expected, flat(&inputs(side).0));
                for threads in [1, 8] {
                    let got = on_pool(threads, || actual(side, distance, strength, falloff));
                    assert_eq!(got, expected, "side {side}, {threads} threads");
                }
            }
        }
    }

    /// The chamfer pass gives the same grid and change mask sequentially, on one thread and on eight.
    #[test]
    fn chamfer_pass_is_identical_for_any_thread_count() {
        for side in [256usize, 512] {
            let n = side.trunc::<i32>();
            let seeded = || {
                let g = rows(side, || 255);
                for (i, row) in g.iter().enumerate() {
                    for (j, c) in row.iter().enumerate() {
                        if (i * 31 + j * 17) % 211 == 0 {
                            c.set(0);
                        }
                    }
                }
                g
            };
            let run = |pass: fn(&Rows, i32) -> i32| {
                let g = seeded();
                let mut out = Vec::new();
                loop {
                    let m = pass(&g, n);
                    out.push((m, flat(&g)));
                    if m == 0 {
                        break;
                    }
                }
                out
            };
            let expected = run(|g, n| MapUtilities::expand_fast_one_pass_serial(g, n, n));
            assert_ne!(expected[0].0, 0, "the first pass must change cells");
            for threads in [1, 8] {
                let got = on_pool(threads, || run(|g, n| MapUtilities::expand_fast_one_pass(g, n, n)));
                assert_eq!(got, expected, "side {side}, {threads} threads");
            }
        }
    }

    /// The simulators fall back to their sequential walk when the helper declines, which would hide it from their
    /// equality tests: it must accept all three resolution pairings.
    #[test]
    fn two_grid_walk_accepts_every_resolution_pairing() {
        for (dst_shift, src_shift, dst_side, src_side) in [(0, 0, 256, 256), (0, 2, 256, 64), (2, 0, 64, 256)] {
            let dst = rows(dst_side, || 0);
            let src = rows(src_side, || 3);
            let view = |shift, side: usize, rows| {
                let n = side.trunc::<i32>();
                GridView { shift, count_x: n, count_z: n, rows }
            };
            assert!(process_two_grids_parallel(
                &view(dst_shift, dst_side, &dst),
                &view(src_shift, src_side, &src),
                i32::from,
                IntCast::trunc::<u8>,
                |d, v| *d = v,
            ));
            assert!(flat(&dst).iter().all(|&v| v == 3));
        }
    }
}
