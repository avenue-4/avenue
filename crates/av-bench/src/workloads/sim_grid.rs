//! `SimGrid` reads: the per-cell lookup and the rectangle average every simulator layer
//! (crime, pollution, land value, ...) runs over the city each month.

use std::hint::black_box;
use std::rc::Rc;

use av_api::SimGridInterface;
use av_lib::sim_grid::{SimGrid, SimGridCity};

use super::Lcg;
use crate::harness::{BenchSpec, FOLD_SEED, Iteration, fold};

/// Side of the averaged rectangles, in cells, and the step between their corners.
const RECT: i32 = 8;
const RECT_STEP: i32 = 4;

pub fn specs() -> Vec<BenchSpec> {
    vec![
        BenchSpec {
            name: "sim_grid_lookup_and_avg/cell_lookup_64x64",
            ops_per_iter: lookups(64),
            build: || lookup(64),
        },
        BenchSpec { name: "sim_grid_lookup_and_avg/rect_avg8_64x64", ops_per_iter: rects(64), build: || average(64) },
        BenchSpec {
            name: "sim_grid_lookup_and_avg/cell_lookup_256x256",
            ops_per_iter: lookups(256),
            build: || lookup(256),
        },
        BenchSpec {
            name: "sim_grid_lookup_and_avg/rect_avg8_256x256",
            ops_per_iter: rects(256),
            build: || average(256),
        },
    ]
}

/// A square city of `cells` cells of 16 m, which is all a grid reads from its city.
struct SquareCity {
    cells: i32,
}

impl SimGridCity for SquareCity {
    fn cell_count_x(&self) -> i32 {
        self.cells
    }
    fn cell_count_z(&self) -> i32 {
        self.cells
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

/// A byte grid with one tract per cell, filled with deterministic values.
pub(crate) fn filled_grid(cells: i32) -> Rc<SimGrid<u8>> {
    let grid = SimGrid::<u8>::new();
    grid.set_tract_size_on(1, &SquareCity { cells });
    grid.init();
    let mut rng = Lcg(u64::from(cells.unsigned_abs()));
    for x in 0..cells {
        for z in 0..cells {
            grid.set_tract_value(x, z, rng.next_u32().to_le_bytes()[0]);
        }
    }
    grid
}

fn lookups(cells: i32) -> u64 {
    u64::from(cells.unsigned_abs()).pow(2)
}

fn rect_corners(cells: i32) -> impl Iterator<Item = (i32, i32)> {
    let starts = move || (0..=cells - RECT).step_by(RECT_STEP.unsigned_abs() as usize);
    starts().flat_map(move |x| starts().map(move |z| (x, z)))
}

fn rects(cells: i32) -> u64 {
    rect_corners(cells).count() as u64
}

/// Every cell once, in row order: the value of the tract holding it.
fn lookup(cells: i32) -> Iteration {
    let grid = filled_grid(cells);
    Box::new(move || {
        let mut sum = 0u64;
        for x in 0..cells {
            for z in 0..cells {
                sum += u64::from(grid.get_cell_value(black_box(x), black_box(z)));
            }
        }
        fold(FOLD_SEED, sum)
    })
}

/// The average of 8x8-cell rectangles whose corners step by 4 cells over the whole grid.
fn average(cells: i32) -> Iteration {
    let grid = filled_grid(cells);
    let corners: Vec<(i32, i32)> = rect_corners(cells).collect();
    Box::new(move || {
        let mut hash = FOLD_SEED;
        for &(x, z) in &corners {
            let v = grid.get_average_value_in_cell_rect(black_box(x), black_box(z), RECT, RECT);
            hash = fold(hash, u64::from(v));
        }
        hash
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: the operation counts match the loops: every cell, and 15x15 or 63x63 rectangles.
    /// Why: times are reported per operation, so the counts must be what the iteration performs.
    #[test]
    fn operation_counts_match_the_loops() {
        assert_eq!(lookups(64), 4096);
        assert_eq!(rects(64), 15 * 15);
        assert_eq!(rects(256), 63 * 63);
    }

    /// Behaviour: a filled grid answers its cells and averages them like the plain arithmetic mean
    /// truncated to a byte.
    /// Why: the workload must read real data, not an empty grid that returns zeros.
    #[test]
    fn the_grid_holds_the_data_it_averages() {
        let grid = filled_grid(64);
        let mut sum = 0u32;
        for x in 8..16 {
            for z in 4..12 {
                sum += u32::from(grid.get_cell_value(x, z));
            }
        }
        assert_ne!(sum, 0);
        assert_eq!(u32::from(grid.get_average_value_in_cell_rect(8, 4, RECT, RECT)), sum / 64);
    }
}
