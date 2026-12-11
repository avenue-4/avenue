//! The shared texture family grids once a giant terrain (more than 257 vertices on a side) is built: they grow to
//! cover it, and every terrain of an original size built afterwards still gets the original's texture variation.

use super::tests_render_only::{records, texture_tuning};
use super::*;

/// The vertices on a side of the original's largest terrain.
const ORIGINAL_VERTICES: u32 = 257;

/// The family member grid `k` gives its cell at row `r`, column `c`, read through the grid's current row stride as
/// the surface texture lookup reads it.
fn member(k: usize, r: u32, c: u32) -> u16 {
    let stride = texture_grid_cell_count_x()[k].cast_unsigned();
    with_statics(|s| s.texture_family_member_for_grid[k][(stride * r + c) as usize])
}

/// Every cell the original's terrains read, by grid: `(grid, row, column, member)`.
fn original_cells() -> Vec<(usize, u32, u32, u16)> {
    let sizes = with_statics(|s| s.texture_randomization_grid_size.clone());
    let mut cells = Vec::new();
    for (k, g) in sizes.iter().enumerate() {
        let side = ORIGINAL_VERTICES / g + 1;
        for r in 0..side {
            for c in 0..side {
                cells.push((k, r, c, member(k, r, c)));
            }
        }
    }
    cells
}

/// Behaviour: building a terrain of 1025 x 17 vertices grows the texture family grids to cover 1025 vertices, every
/// cell the original's terrains read keeps its family member, and the shared generator is where it was.
/// Why: the grids are shared by every terrain of the session. Redrawn from scratch for a giant terrain (with a wider
/// row stride and other random draws), they gave every city of an original size opened afterwards a texture
/// variation other than the original's, and the draws moved the generator the terrain brushes use.
#[test]
fn a_giant_terrain_keeps_the_original_texture_variation() {
    texture_tuning();
    let before = original_cells();
    let state = with_s_rand(|r| r.raw_state());

    let _giant = Terrain::new_render_only(records(1024, 16, 300.0));

    assert_eq!(with_s_rand(|r| r.raw_state()), state, "the shared generator moved");
    let sizes = with_statics(|s| s.texture_randomization_grid_size.clone());
    for (k, g) in sizes.iter().enumerate() {
        let side = (1025 / g + 1).cast_signed();
        assert!(texture_grid_cell_count_x()[k] >= side, "grid {k} does not cover 1025 vertices");
    }
    let changed: Vec<_> = before.iter().filter(|&&(k, r, c, m)| member(k, r, c) != m).collect();
    assert!(changed.is_empty(), "{} of {} original cells changed, first {:?}", changed.len(), before.len(), changed[0]);
}

/// Behaviour: growing the grids twice to the same size gives the same members, and growing to a size they already
/// cover changes nothing.
/// Why: a giant city opened twice in a session must look the same both times.
#[test]
fn growing_the_texture_grids_is_repeatable() {
    let (a, b, cached, value) = with_s_rand(|r| r.raw_state());
    texture_tuning();
    Terrain::ensure_texture_family_grids(769);
    let first: Vec<Vec<u16>> = with_statics(|s| s.texture_family_member_for_grid.to_vec());
    Terrain::ensure_texture_family_grids(513);
    assert_eq!(with_statics(|s| s.texture_family_member_for_grid.to_vec()), first, "a covered size changed the grids");
    with_s_rand(|r| r.set_raw_state(a, b, cached, value));
    texture_tuning();
    Terrain::ensure_texture_family_grids(769);
    assert_eq!(with_statics(|s| s.texture_family_member_for_grid.to_vec()), first);
}
