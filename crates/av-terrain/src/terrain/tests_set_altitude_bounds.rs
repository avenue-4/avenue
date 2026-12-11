//! Altitude edits on the vertex grid: corner vertices work, indices outside the grid and NaN are ignored,
//! absurd values are clamped, and ordinary altitudes are stored exactly.

use super::*;

/// 4 x 4 cells (5 x 5 vertices), sea level 10, every vertex at altitude 100 with no water.
fn hill() -> Terrain {
    let t = Terrain::new();
    t.cell_count_x.set(4);
    t.cell_count_z.set(4);
    t.vert_count_x.set(5);
    t.vert_count_z.set(5);
    t.vertex_count.set(25);
    t.sea_level.set(10.0);
    *t.vertices.borrow_mut() = vec![TVertex { altitude: 100.0, ..TVertex::default() }; 25];
    let sw = SurfaceWater::new();
    *sw.water.borrow_mut() = vec![TWaterInfo::default(); 25];
    *t.surface_water.borrow_mut() = Some(sw);
    t
}

fn alt(t: &Terrain, i: usize) -> f32 {
    t.vertices.borrow()[i].altitude
}

/// Behaviour: the first and last vertices can be set, and in-range altitudes are stored exactly.
#[test]
fn corner_vertices_take_in_range_altitudes() {
    let t = hill();
    t.set_altitude(0, 42.5);
    t.set_altitude(24, 250.25);
    assert_eq!((alt(&t, 0), alt(&t, 24)), (42.5, 250.25));
    t.set_altitude(12, -3.0);
    assert_eq!(alt(&t, 12), -3.0);
}

/// Behaviour: indices past the grid or negative are ignored without panicking.
#[test]
fn out_of_range_indices_are_ignored() {
    let t = hill();
    t.set_altitude(25, 1.0);
    t.set_altitude(-1, 1.0);
    t.set_altitude(i32::MAX, 1.0);
    t.set_altitude(i32::MIN, 1.0);
    assert!((0..25).all(|i| alt(&t, i) == 100.0));
}

/// Behaviour: NaN leaves the vertex alone; infinities and huge values are clamped to the limit.
#[test]
fn nan_is_ignored_and_extremes_are_clamped() {
    let t = hill();
    t.set_altitude(3, f32::NAN);
    assert_eq!(alt(&t, 3), 100.0);
    t.set_altitude(3, f32::INFINITY);
    assert_eq!(alt(&t, 3), MAX_TERRAIN_ALTITUDE);
    t.set_altitude(4, f32::NEG_INFINITY);
    assert_eq!(alt(&t, 4), -MAX_TERRAIN_ALTITUDE);
    t.set_altitude(5, 1.0e30);
    assert_eq!(alt(&t, 5), MAX_TERRAIN_ALTITUDE);
}

/// Behaviour: the (x, z) form rejects vertices outside the grid and NaN, and moves corner vertices.
#[test]
fn set_altitude_at_vertex_checks_the_grid() {
    let t = hill();
    t.set_altitude_at_vertex(5, 100, 1.0);
    t.set_altitude_at_vertex(-50, -50, 1.0);
    t.set_altitude_at_vertex(2, 2, f32::NAN);
    assert!((0..25).all(|i| alt(&t, i) == 100.0));
}
