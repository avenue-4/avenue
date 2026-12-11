//! A scrubber dig on a small map: the water of the cells around the dug vertex and the cliff marks that make them
//! unbuildable, with the expected values worked out by hand from the original's `LowerVertex`, `CellHasWater`,
//! `CalculateNormalsAndAssignCliffTextures` and `MarkCliff`.

use super::*;

/// 4 x 4 cells (5 x 5 vertices), sea level 10, every vertex at altitude 100 with no water, the brush's minimum
/// terrain height 5 and a cliff threshold of 0.3 on the normal's Y component.
fn flat_hill() -> Terrain {
    let t = Terrain::new();
    set_tunables(TerrainTunables::default());
    t.cell_count_x.set(4);
    t.cell_count_z.set(4);
    t.last_cell_x.set(3);
    t.last_cell_z.set(3);
    t.vert_count_x.set(5);
    t.vert_count_z.set(5);
    t.vertex_count.set(25);
    t.sea_level.set(10.0);
    *t.vertices.borrow_mut() = vec![TVertex { altitude: 100.0, ..TVertex::default() }; 25];
    let sw = SurfaceWater::new();
    *sw.water.borrow_mut() = vec![TWaterInfo::default(); 25];
    *t.surface_water.borrow_mut() = Some(sw);
    *t.water_levels_temp.borrow_mut() = vec![0.0; 25];
    t.normals_a.borrow_mut().resize(8, Vector3::default());
    t.normals_b.borrow_mut().resize(8, Vector3::default());
    t
}

fn flags(t: &Terrain, x: usize, z: usize) -> u16 {
    t.vertices.borrow()[z * 5 + x].flags
}

/// Behaviour: lowering one vertex of a flat hill by 95 (down to the minimum height 5, under the sea at 10) leaves
/// water of depth 5 on that vertex and puts water in exactly the four cells that touch it; the cells keep land.
/// Why: `LowerVertex` stores `seaLevel - newAltitude` as the vertex's depth and `CellHasWater` is true when any
/// of the cell's four corners has a depth above zero, `CellHasLand` when any corner has a depth of zero or less.
#[test]
fn dig_under_the_sea_floods_the_four_cells_around_the_vertex() {
    let t = flat_hill();
    let ctx = TBrushContext {
        vertex_value: 0,
        strength: 1.0,
        target_altitude: 0.0,
        desc: Some(Rc::new(TBrushInfo { neutral_value: 95, ..TBrushInfo::default() })),
        ..TBrushContext::default()
    };
    assert!(t.brush_fn_raise_lower(2 * 5 + 2, &ctx));
    assert_eq!(t.vertices.borrow()[12].altitude, 5.0);
    assert_eq!(t.surface_water.borrow().as_ref().unwrap().water.borrow()[12].depth, 5.0);
    for z in 0..4u32 {
        for x in 0..4u32 {
            let around = (1..=2).contains(&x) && (1..=2).contains(&z);
            assert_eq!(t.cell_has_water(x, z), around, "cell ({x},{z}) has water");
            assert!(t.cell_has_land(x, z), "cell ({x},{z}) keeps land");
        }
    }
}

/// Behaviour: after the dig, the cliff pass marks the dug vertex's neighbourhood: vertex flag 0x8 (not buildable)
/// on the vertices of every steep triangle, 0x800 plus the cell's internal flip 0x1000 on the cells whose diagonal
/// had to be flipped, and nothing anywhere else.
/// Why: a triangle is a cliff when 256 / sqrt(256^2 + (16 a)^2 + (16 b)^2) < 0.3 for its height differences a, b. A
/// drop of 95 gives 0.166 (cliff); a triangle that only touches the dug vertex along an edge has a difference of 0 and
/// a Y of 1.0. Per cell, with R the cell's own vertex, S the next row's, SE the diagonal one and E the next column's:
///  - cell (2,2), R dug: both triangles are cliffs and the other diagonal is not, so flip (R gets 0x800 and the cell
///    0x1000) and mark R, S, E with 8;
///  - cell (1,2), E dug: only the second triangle (R, SE, E) is a cliff, marks R, SE, E;
///  - cell (2,1), S dug: only the first triangle (R, S, SE) is a cliff, marks R, S, SE;
///  - cell (1,1), SE dug: both are cliffs but the other diagonal is a cliff too and the first is not, so flip (0x800,
///    cell 0x1000) and mark E, S, SE.
#[test]
fn dig_marks_cliff_vertices_and_flips_the_cells_it_must() {
    let t = flat_hill();
    t.lower_vertex(12, 95.0);
    t.calculate_normals_and_assign_cliff_textures(&GridRect { x1: 0, y1: 0, x2: 4, y2: 4 });
    let mut expected = [0u16; 25];
    for (x, z, f) in [(1usize, 1usize, 0x1800u16), (2, 1, 0x8), (1, 2, 0x8), (2, 2, 0x1808), (2, 3, 0x8), (3, 2, 0x8)] {
        expected[z * 5 + x] = f;
    }
    for z in 0..5 {
        for x in 0..5 {
            assert_eq!(flags(&t, x, z) & 0x1808, expected[z * 5 + x], "vertex ({x},{z}) flags");
        }
    }
}
