//! Height changes, brush functions and water queries of the terrain on a small grid.

use super::*;

/// A terrain of 4 x 4 cells (5 x 5 vertices): sea level 10, every vertex at altitude 20 with no water.
fn terrain() -> Terrain {
    let t = Terrain::new();
    set_tunables(TerrainTunables::default());
    t.cell_count_x.set(4);
    t.cell_count_z.set(4);
    t.vert_count_x.set(5);
    t.vert_count_z.set(5);
    t.vertex_count.set(25);
    t.sea_level.set(10.0);
    let w = 5i32;
    t.neighbor_offsets.set([-1, !w, -w, 1 - w, 1, w + 1, w, w - 1]);
    *t.vertices.borrow_mut() = vec![TVertex { altitude: 20.0, ..TVertex::default() }; 25];
    let sw = SurfaceWater::new();
    *sw.water.borrow_mut() = vec![TWaterInfo::default(); 25];
    *t.surface_water.borrow_mut() = Some(sw);
    *t.water_levels_temp.borrow_mut() = vec![0.0; 25];
    t
}

fn idx(x: usize, z: usize) -> usize {
    z * 5 + x
}

fn alt(t: &Terrain, x: usize, z: usize) -> f32 {
    t.vertices.borrow()[idx(x, z)].altitude
}

fn set_alt(t: &Terrain, x: usize, z: usize, a: f32) {
    t.vertices.borrow_mut()[idx(x, z)].altitude = a;
}

fn depth(t: &Terrain, x: usize, z: usize) -> f32 {
    t.surface_water.borrow().as_ref().unwrap().water.borrow()[idx(x, z)].depth
}

fn set_depth(t: &Terrain, x: usize, z: usize, d: f32) {
    t.surface_water.borrow().as_ref().unwrap().water.borrow_mut()[idx(x, z)].depth = d;
}

fn lock(t: &Terrain, x: usize, z: usize) {
    t.vertices.borrow_mut()[idx(x, z)].flags |= 0x4000;
}

fn ctx(value: u8, strength: f32, neutral: u8, target: f32) -> TBrushContext {
    TBrushContext {
        vertex_value: value,
        strength,
        target_altitude: target,
        desc: Some(Rc::new(TBrushInfo { neutral_value: neutral, ..TBrushInfo::default() })),
        ..TBrushContext::default()
    }
}

fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
    GridRect { x1, y1, x2, y2 }
}

fn i(x: usize, z: usize) -> i32 {
    i32::try_from(idx(x, z)).unwrap()
}

/// Behaviour: raising adds the amount and the water depth becomes sea level minus the new altitude. Why: the vertex and its water record are updated together.
#[test]
fn raise_vertex_adds_and_updates_depth() {
    let t = terrain();
    t.raise_vertex(12, 5.0);
    assert_eq!(alt(&t, 2, 2), 25.0);
    assert_eq!(depth(&t, 2, 2), -15.0);
}

/// Behaviour: raising stops at the maximum terrain height. Why: heights above the tuned maximum are clamped, and the depth follows the clamped value.
#[test]
fn raise_vertex_clamps_to_max() {
    let t = terrain();
    t.raise_vertex(12, 500.0);
    assert_eq!(alt(&t, 2, 2), 200.0);
    assert_eq!(depth(&t, 2, 2), -190.0);
}

/// Behaviour: the maximum comes from the tuned value. Why: the clamp reads the terrain exemplar's maximum, not a constant.
#[test]
fn raise_vertex_uses_tuned_max() {
    let t = terrain();
    set_tunables(TerrainTunables { max_terrain_height: 100.0, ..TerrainTunables::default() });
    t.raise_vertex(12, 90.0);
    set_tunables(TerrainTunables::default());
    assert_eq!(alt(&t, 2, 2), 100.0);
}

/// Behaviour: lowering subtracts the amount and updates the depth. Why: depth is sea level minus altitude.
#[test]
fn lower_vertex_subtracts_and_updates_depth() {
    let t = terrain();
    t.lower_vertex(12, 5.0);
    assert_eq!(alt(&t, 2, 2), 15.0);
    assert_eq!(depth(&t, 2, 2), -5.0);
}

/// Behaviour: lowering below sea level gives positive water depth. Why: depth is sea level minus altitude.
#[test]
fn lower_vertex_under_sea_floods() {
    let t = terrain();
    t.lower_vertex(12, 12.0);
    assert_eq!(alt(&t, 2, 2), 8.0);
    assert_eq!(depth(&t, 2, 2), 2.0);
}

/// Behaviour: lowering stops at the minimum terrain height. Why: heights below the tuned minimum are clamped.
#[test]
fn lower_vertex_clamps_to_min() {
    let t = terrain();
    t.lower_vertex(12, 100.0);
    assert_eq!(alt(&t, 2, 2), 5.0);
    assert_eq!(depth(&t, 2, 2), 5.0);
}

/// Behaviour: the minimum comes from the tuned value. Why: the clamp reads the terrain exemplar's minimum.
#[test]
fn lower_vertex_uses_tuned_min() {
    let t = terrain();
    set_tunables(TerrainTunables { min_terrain_height: 15.0, ..TerrainTunables::default() });
    t.lower_vertex(12, 10.0);
    set_tunables(TerrainTunables::default());
    assert_eq!(alt(&t, 2, 2), 15.0);
}

/// Behaviour: a locked vertex cannot be raised. Why: flag 0x4000 makes both height changes return before touching anything.
#[test]
fn raise_vertex_locked_is_unchanged() {
    let t = terrain();
    lock(&t, 2, 2);
    t.raise_vertex(12, 5.0);
    assert_eq!((alt(&t, 2, 2), depth(&t, 2, 2)), (20.0, 0.0));
}

/// Behaviour: a locked vertex cannot be lowered. Why: flag 0x4000 makes both height changes return before touching anything.
#[test]
fn lower_vertex_locked_is_unchanged() {
    let t = terrain();
    lock(&t, 2, 2);
    t.lower_vertex(12, 5.0);
    assert_eq!((alt(&t, 2, 2), depth(&t, 2, 2)), (20.0, 0.0));
}

/// Behaviour: changing one vertex leaves its neighbours alone. Why: raise and lower write a single vertex and a single water record.
#[test]
fn height_change_touches_one_vertex() {
    let t = terrain();
    t.raise_vertex(12, 5.0);
    t.lower_vertex(6, 3.0);
    let others = (0..25).filter(|&k| k != 12 && k != 6);
    assert!(others.clone().all(|k| t.vertices.borrow()[k].altitude == 20.0));
    assert_eq!(depth(&t, 3, 2), 0.0);
}

/// Behaviour: setting the altitude at a vertex coordinate raises when the target is higher. Why: the vertex row has cell count plus one entries, and the change is a raise by the difference.
#[test]
fn set_altitude_at_vertex_raises() {
    let t = terrain();
    t.set_altitude_at_vertex(1, 2, 30.0);
    assert_eq!(alt(&t, 1, 2), 30.0);
    assert_eq!(depth(&t, 1, 2), -20.0);
}

/// Behaviour: setting the altitude lower than the current one lowers it. Why: the change is a lower by the difference.
#[test]
fn set_altitude_at_vertex_lowers() {
    let t = terrain();
    t.set_altitude_at_vertex(1, 2, 12.0);
    assert_eq!(alt(&t, 1, 2), 12.0);
    assert_eq!(depth(&t, 1, 2), -2.0);
}

/// Behaviour: setting the current altitude changes nothing, not even the water. Why: neither the raise nor the lower branch runs.
#[test]
fn set_altitude_at_vertex_same_is_noop() {
    let t = terrain();
    t.set_altitude_at_vertex(1, 2, 20.0);
    assert_eq!((alt(&t, 1, 2), depth(&t, 1, 2)), (20.0, 0.0));
}

/// Behaviour: setting an altitude beyond the limits clamps like a raise. Why: the call goes through the raise.
#[test]
fn set_altitude_at_vertex_clamps() {
    let t = terrain();
    t.set_altitude_at_vertex(4, 4, 500.0);
    assert_eq!(alt(&t, 4, 4), 200.0);
}

/// Behaviour: a dry vertex set above the sea keeps depth zero. Why: with no water the level is the sea level, and a vertex not below it gets no depth.
#[test]
fn set_altitude_dry_above_sea() {
    let t = terrain();
    t.set_altitude(12, 15.0);
    assert_eq!((alt(&t, 2, 2), depth(&t, 2, 2)), (15.0, 0.0));
}

/// Behaviour: a dry vertex set below the sea fills with water up to the sea level. Why: the level of a dry vertex is the sea level.
#[test]
fn set_altitude_dry_below_sea() {
    let t = terrain();
    t.set_altitude(12, 4.0);
    assert_eq!((alt(&t, 2, 2), depth(&t, 2, 2)), (4.0, 6.0));
}

/// Behaviour: a wet vertex keeps its water surface when the ground moves. Why: the old altitude plus depth is the level, and the new depth is the level minus the new altitude.
#[test]
fn set_altitude_wet_keeps_water_level() {
    let t = terrain();
    set_alt(&t, 2, 2, 7.0);
    set_depth(&t, 2, 2, 3.0);
    t.set_altitude(12, 8.0);
    assert_eq!(depth(&t, 2, 2), 2.0);
    t.set_altitude(12, 15.0);
    assert_eq!(depth(&t, 2, 2), -5.0);
}

/// Behaviour: a locked vertex ignores an altitude change. Why: the lock flag returns before anything is written.
#[test]
fn set_altitude_locked_is_unchanged() {
    let t = terrain();
    lock(&t, 2, 2);
    t.set_altitude(12, 4.0);
    assert_eq!((alt(&t, 2, 2), depth(&t, 2, 2)), (20.0, 0.0));
}

/// Behaviour: the raise-lower brush does nothing at the neutral value. Why: equal value and neutral value return false.
#[test]
fn brush_raise_lower_neutral_is_noop() {
    let t = terrain();
    assert!(!t.brush_fn_raise_lower(12, &ctx(128, 1.0, 128, 0.0)));
    assert_eq!(alt(&t, 2, 2), 20.0);
}

/// Behaviour: a brush value above neutral raises by the difference times the strength. Why: the amount is (value - neutral) * strength.
#[test]
fn brush_raise_lower_raises() {
    let t = terrain();
    assert!(t.brush_fn_raise_lower(12, &ctx(130, 2.5, 128, 0.0)));
    assert_eq!(alt(&t, 2, 2), 25.0);
}

/// Behaviour: a brush value below neutral lowers by the difference times the strength. Why: the amount is (neutral - value) * strength.
#[test]
fn brush_raise_lower_lowers() {
    let t = terrain();
    assert!(t.brush_fn_raise_lower(12, &ctx(120, 0.5, 128, 0.0)));
    assert_eq!(alt(&t, 2, 2), 16.0);
}

/// Behaviour: with neutral zero a value of 200 raises the vertex from 20 to 40.
/// Why: the comparison is on unsigned bytes (200 is not -56), and the raise is `(float)(200 - 0) * 0.1f`, which rounds to exactly 20.0f.
#[test]
fn brush_raise_lower_unsigned_compare() {
    let t = terrain();
    assert!(t.brush_fn_raise_lower(12, &ctx(200, 0.1, 0, 0.0)));
    assert_eq!(alt(&t, 2, 2), 40.0);
}

/// Behaviour: the level brush does nothing for a zero brush value. Why: a zero value returns false at once.
#[test]
fn brush_level_zero_value_is_noop() {
    let t = terrain();
    assert!(!t.brush_fn_level(12, &ctx(0, 1.0, 0, 10.0)));
    assert_eq!(alt(&t, 2, 2), 20.0);
}

/// Behaviour: the level brush lowers by value * strength / 256 when far above the target. Why: the step is smaller than the distance, so the vertex only moves one step.
#[test]
fn brush_level_steps_down() {
    let t = terrain();
    assert!(t.brush_fn_level(12, &ctx(200, 1.0, 0, 10.0)));
    assert_eq!(alt(&t, 2, 2), 20.0 - 0.781_25);
}

/// Behaviour: the level brush raises by one step when far below the target. Why: same step, opposite direction.
#[test]
fn brush_level_steps_up() {
    let t = terrain();
    assert!(t.brush_fn_level(12, &ctx(200, 1.0, 0, 30.0)));
    assert_eq!(alt(&t, 2, 2), 20.0 + 0.781_25);
}

/// Behaviour: when the step covers the distance the vertex lands exactly on the target. Why: the altitude is set directly instead of stepping.
#[test]
fn brush_level_snaps_to_target() {
    let t = terrain();
    assert!(t.brush_fn_level(12, &ctx(200, 1.0, 0, 20.5)));
    assert_eq!(alt(&t, 2, 2), 20.5);
    assert!(t.brush_fn_level(13, &ctx(200, 1.0, 0, 19.218_75)));
    assert_eq!(alt(&t, 3, 2), 19.218_75);
}

/// Behaviour: a vertex already at the target is not changed and reports false. Why: a zero difference returns false.
#[test]
fn brush_level_at_target_is_noop() {
    let t = terrain();
    assert!(!t.brush_fn_level(12, &ctx(200, 1.0, 0, 20.0)));
}

/// Behaviour: the smoothen brush does nothing for a zero brush value. Why: a zero value returns false at once.
#[test]
fn brush_smoothen_zero_value_is_noop() {
    let t = terrain();
    set_alt(&t, 1, 2, 0.0);
    assert!(!t.brush_fn_smoothen(12, &ctx(0, 1.0, 0, 0.0)));
    assert_eq!(alt(&t, 1, 2), 0.0);
}

/// Behaviour: a flat area is left alone. Why: no neighbour is lower than the cross threshold.
#[test]
fn brush_smoothen_flat_is_noop() {
    let t = terrain();
    assert!(!t.brush_fn_smoothen(12, &ctx(128, 1.0, 0, 0.0)));
    assert_eq!(alt(&t, 2, 2), 20.0);
}

/// Behaviour: a steep cross neighbour receives part of the excess height. Why: the excess over the cross threshold (16) times value * strength / 256 is moved from the vertex to the neighbour.
#[test]
fn brush_smoothen_moves_excess_to_neighbor() {
    let t = terrain();
    set_alt(&t, 1, 2, 0.0);
    assert!(t.brush_fn_smoothen(12, &ctx(128, 1.0, 0, 0.0)));
    assert_eq!(alt(&t, 2, 2), 18.0);
    assert_eq!(alt(&t, 1, 2), 2.0);
    assert_eq!(depth(&t, 2, 2), -8.0);
}

/// Behaviour: a drop equal to the cross threshold is not smoothed. Why: only a drop strictly above the threshold counts.
#[test]
fn brush_smoothen_threshold_is_strict() {
    let t = terrain();
    set_alt(&t, 1, 2, 4.0);
    assert!(!t.brush_fn_smoothen(12, &ctx(128, 1.0, 0, 0.0)));
}

/// Behaviour: diagonal neighbours tolerate a bigger drop than cross neighbours: a drop of 20 to the diagonal is kept, a drop of 25 moves 1.188 from the vertex (30 -> 28.812) to the neighbour (5 -> 6.188), and nothing else moves.
/// Why: the diagonal threshold is 22.624f (bits 0x41b4fdf4) against 16 for the cross; the original moves `((30 - 5) - 22.624f) * (128 * 1.0 / 256)` in single precision with `LowerVertex` then `RaiseVertex`, and after it the cross neighbours (20) are 8.812 below, under their threshold.
#[test]
fn brush_smoothen_diagonal_threshold() {
    let t = terrain();
    set_alt(&t, 2, 2, 30.0);
    set_alt(&t, 1, 1, 10.0);
    assert!(!t.brush_fn_smoothen(12, &ctx(128, 1.0, 0, 0.0)));
    set_alt(&t, 1, 1, 5.0);
    assert!(t.brush_fn_smoothen(12, &ctx(128, 1.0, 0, 0.0)));
    assert_eq!(alt(&t, 2, 2).to_bits(), 0x41e6_7efa, "28.812");
    assert_eq!(alt(&t, 1, 1).to_bits(), 0x40c6_0418, "6.188");
    for (x, z) in [(1, 2), (2, 1), (3, 1), (3, 2), (3, 3), (2, 3), (1, 3)] {
        assert_eq!(alt(&t, x, z), 20.0, "({x}, {z})");
    }
}

/// Behaviour: a corner vertex only looks at neighbours inside the grid, in direction order east, south-east, south, each move lowering the corner before the next drop is measured: 100 -> 68 -> 55.312 -> 45.656, the east neighbour 52, the south-east 32.688 and the south 29.656.
/// Why: at (0, 0) the original's mask keeps only directions 4, 5 and 6; each moves `(drop - threshold) * 0.5` in single precision: (80 - 16) * 0.5 = 32, (48 - 22.624) * 0.5 = 12.688 and (35.312 - 16) * 0.5 = 9.656.
#[test]
fn brush_smoothen_corner_stays_inside() {
    let t = terrain();
    set_alt(&t, 0, 0, 100.0);
    assert!(t.brush_fn_smoothen(0, &ctx(128, 1.0, 0, 0.0)));
    assert_eq!(alt(&t, 0, 0).to_bits(), 0x4236_9fbe, "45.656");
    assert_eq!(alt(&t, 1, 0), 52.0);
    assert_eq!(alt(&t, 1, 1).to_bits(), 0x4202_c083, "32.688");
    assert_eq!(alt(&t, 0, 1).to_bits(), 0x41ed_3f7d, "29.656");
    assert_eq!(alt(&t, 4, 0), 20.0);
}

/// Behaviour: a vertex with no lower neighbour has no water direction. Why: the search starts from a best drop of zero and returns -1 when nothing drops.
#[test]
fn lowest_water_neighbor_flat_is_none() {
    assert_eq!(terrain().get_neighbor_with_lowest_water_level(12), -1);
}

/// Behaviour: the lowest cross neighbour gives its direction number. Why: directions 0, 2, 4 and 6 are west, north, east and south.
#[test]
fn lowest_water_neighbor_cross_directions() {
    for (x, z, d) in [(1, 2, 0), (2, 1, 2), (3, 2, 4), (2, 3, 6)] {
        let t = terrain();
        set_alt(&t, x, z, 15.0);
        assert_eq!(t.get_neighbor_with_lowest_water_level(12), d);
    }
}

/// Behaviour: a diagonal wins only when its drop beats the best cross drop times the square root of two. Why: diagonals are further away, so they must drop more to count.
#[test]
fn lowest_water_neighbor_diagonal_needs_root2() {
    let t = terrain();
    set_alt(&t, 1, 2, 15.0);
    set_alt(&t, 1, 1, 13.0);
    assert_eq!(t.get_neighbor_with_lowest_water_level(12), 0);
    set_alt(&t, 1, 1, 12.0);
    assert_eq!(t.get_neighbor_with_lowest_water_level(12), 1);
}

/// Behaviour: water depth counts as part of the level. Why: the level compared is altitude plus water depth for the vertex and each neighbour.
#[test]
fn lowest_water_neighbor_includes_depth() {
    let t = terrain();
    set_depth(&t, 2, 2, 5.0);
    set_alt(&t, 3, 2, 10.0);
    assert_eq!(t.get_neighbor_with_lowest_water_level(12), 4);
    let t = terrain();
    set_depth(&t, 1, 2, 5.0);
    assert_eq!(t.get_neighbor_with_lowest_water_level(12), -1);
}

/// Behaviour: the first column does not look at the previous row's last vertex. Why: the neighbour mask drops the west directions at the first column.
#[test]
fn lowest_water_neighbor_left_border() {
    let t = terrain();
    set_alt(&t, 4, 1, 0.0);
    assert_eq!(t.get_neighbor_with_lowest_water_level(i(0, 2)), -1);
    set_alt(&t, 0, 3, 0.0);
    assert_eq!(t.get_neighbor_with_lowest_water_level(i(0, 2)), 6);
}

/// Behaviour: a corner only considers inside neighbours. Why: the neighbour mask keeps east, south and the south-east diagonal at the top-left corner.
#[test]
fn lowest_water_neighbor_corner() {
    let t = terrain();
    set_alt(&t, 0, 0, 30.0);
    assert_eq!(t.get_neighbor_with_lowest_water_level(0), 4);
}

/// Behaviour: a vertex is a water vertex only with positive depth. Why: the test is depth greater than zero.
#[test]
fn water_vertex_needs_positive_depth() {
    let t = terrain();
    set_depth(&t, 1, 0, 0.5);
    set_depth(&t, 2, 0, -3.0);
    assert!(!t.is_water_vertex(0));
    assert!(t.is_water_vertex(1));
    assert!(!t.is_water_vertex(2));
}

/// Behaviour: a cell has water when any of its four corners has positive depth. Why: the four vertices of the cell are tested in turn.
#[test]
fn cell_has_water_any_corner() {
    for (cx, cz) in [(1, 1), (2, 1), (1, 2), (2, 2)] {
        let t = terrain();
        set_depth(&t, cx, cz, 1.0);
        assert!(t.cell_has_water(1, 1), "corner ({cx},{cz})");
    }
    assert!(!terrain().cell_has_water(1, 1));
}

/// Behaviour: a cell has land when any corner has depth zero or less. Why: land is the opposite test on the same four corners.
#[test]
fn cell_has_land_any_corner() {
    let t = terrain();
    for z in 1..=2 {
        for x in 1..=2 {
            set_depth(&t, x, z, 1.0);
        }
    }
    assert!(!t.cell_has_land(1, 1));
    set_depth(&t, 2, 2, 0.0);
    assert!(t.cell_has_land(1, 1));
}

/// Behaviour: cells outside the grid have neither water nor land. Why: coordinates at or past the cell count answer false before any read.
#[test]
fn cell_queries_out_of_range() {
    let t = terrain();
    for z in 0..5 {
        for x in 0..5 {
            set_depth(&t, x, z, 1.0);
        }
    }
    assert!(!t.cell_has_water(4, 0));
    assert!(!t.cell_has_water(0, 4));
    assert!(!t.cell_has_land(4, 4));
    assert!(t.cell_has_water(3, 3));
}

/// Behaviour: the last cell reads its far corner vertices. Why: the cell at (3, 3) covers vertices up to (4, 4).
#[test]
fn cell_has_water_last_cell_far_corner() {
    let t = terrain();
    set_depth(&t, 4, 4, 2.0);
    assert!(t.cell_has_water(3, 3));
    assert!(!t.cell_has_water(2, 2));
}

/// Behaviour: saved water depths come back over the whole rectangle, bounds included. Why: the restore copies the saved value for every vertex from the first to the last row and column.
#[test]
fn water_levels_save_and_restore_round_trip() {
    let t = terrain();
    for z in 0..5 {
        for x in 0..5 {
            set_depth(&t, x, z, 1.0 + f32::from(u8::try_from(idx(x, z)).unwrap()));
        }
    }
    t.save_water_levels_in_temp_array(&rect(1, 1, 2, 2));
    for z in 0..5 {
        for x in 0..5 {
            set_depth(&t, x, z, -1.0);
        }
    }
    t.restore_water_levels_from_temp_array(&mut rect(1, 1, 2, 2));
    assert_eq!(depth(&t, 1, 1), 7.0);
    assert_eq!(depth(&t, 2, 2), 13.0);
    assert_eq!(depth(&t, 2, 1), 8.0);
    assert_eq!(depth(&t, 3, 1), -1.0);
    assert_eq!(depth(&t, 0, 0), -1.0);
}

/// Behaviour: restoring an inverted rectangle changes nothing. Why: the row loop does not run when the first row is past the last.
#[test]
fn water_levels_restore_inverted_rect() {
    let t = terrain();
    *t.water_levels_temp.borrow_mut() = vec![9.0; 25];
    t.restore_water_levels_from_temp_array(&mut rect(1, 3, 2, 1));
    assert_eq!(depth(&t, 1, 2), 0.0);
}
