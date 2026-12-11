//! The visual effect pass sums each 8x8 cell block of the water, air, radiation and garbage grids (garbage values
//! masked to 15 bits). The sums read each grid's rows directly, once per block, instead of making one virtual cell
//! lookup per cell and grid (256 per block); they must equal the per-cell lookups on every block.
use super::*;
use ::av_lib::sim_grid::SimGridCity;

/// A square city of `side` 16 m cells.
struct SquareCity(i32);
impl SimGridCity for SquareCity {
    fn cell_count_x(&self) -> i32 {
        self.0
    }
    fn cell_count_z(&self) -> i32 {
        self.0
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

/// A grid of tract size `size` on the city, filled from `seed` with values over the whole i16 range.
fn filled_grid(city: &SquareCity, size: i32, seed: u32) -> Rc<dyn SimGridInterface<i16>> {
    let g = SimGrid::<i16>::new();
    g.set_tract_size_on(size, city);
    let g: Rc<dyn SimGridInterface<i16>> = g;
    for (x, row) in g.get_grid_data().iter().enumerate() {
        for (z, cell) in row.iter().enumerate() {
            let h = (x.trunc::<u32>().wrapping_mul(0x9e37_79b9) ^ z.trunc::<u32>().wrapping_mul(0x85eb_ca6b))
                .wrapping_add(seed)
                .rotate_left(13);
            cell.set(h.trunc::<u16>().cast_signed());
        }
    }
    g
}

/// The block sums as the pass computed them before: one virtual cell lookup per cell and grid.
fn per_cell_reference(grids: [&dyn SimGridInterface<i16>; 4], x8: i32, z8: i32) -> [u32; 4] {
    let [gw, ga, gr, gg] = grids;
    let (mut sw, mut sa, mut sr, mut sg) = (0u32, 0u32, 0u32, 0u32);
    for cx in x8..=x8 + 7 {
        for cz in z8..=z8 + 7 {
            sw = sw.wrapping_add(i32::from(gw.get_cell_value(cx, cz)).cast_unsigned());
            sa = sa.wrapping_add(i32::from(ga.get_cell_value(cx, cz)).cast_unsigned());
            sr = sr.wrapping_add(i32::from(gr.get_cell_value(cx, cz)).cast_unsigned());
            sg = sg.wrapping_add(u32::from(gg.get_cell_value(cx, cz).cast_unsigned()) & 0x7fff);
        }
    }
    [sw, sa, sr, sg]
}

/// Behaviour: on 64, 256 and 512 cell cities, with the grids' tract sizes (2, 2, 2 and 1 for garbage) and also all
/// of size 1 or 4, every block's four sums equal the per-cell lookups.
/// Why: a cell reads the tract `(x >> shift, z >> shift)` either way; only the lookup moved.
#[test]
fn block_sums_match_per_cell_lookups() {
    for side in [64, 256, 512] {
        let city = SquareCity(side);
        for sizes in [[2, 2, 2, 1], [1, 1, 1, 1], [4, 2, 4, 1]] {
            let grids: Vec<_> = sizes
                .iter()
                .zip([11u32, 22, 33, 44])
                .map(|(&size, seed)| filled_grid(&city, size, seed.wrapping_add(side.cast_unsigned())))
                .collect();
            let refs = [&*grids[0], &*grids[1], &*grids[2], &*grids[3]];
            for bx in 0..side / 8 {
                for bz in 0..side / 8 {
                    let (x8, z8) = (bx * 8, bz * 8);
                    assert_eq!(
                        effect_block_sums(refs, x8, z8),
                        per_cell_reference(refs, x8, z8),
                        "side {side} sizes {sizes:?} block ({bx}, {bz})"
                    );
                }
            }
        }
    }
}
