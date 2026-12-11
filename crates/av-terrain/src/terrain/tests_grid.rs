//! Grid geometry, sea tests, shore tests and height bookkeeping of the terrain.

use super::*;

/// A terrain of 4 x 4 cells (5 x 5 vertices), sea level 10, every vertex at altitude 20.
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
    t
}

fn set_alt(t: &Terrain, x: usize, z: usize, a: f32) {
    t.vertices.borrow_mut()[z * 5 + x].altitude = a;
}

fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
    GridRect { x1, y1, x2, y2 }
}

fn flags(t: &Terrain, x: usize, z: usize) -> u16 {
    t.vertices.borrow()[z * 5 + x].flags
}

/// Behaviour: an interior vertex keeps all eight neighbour bits. Why: the mask only drops directions that leave the grid.
#[test]
fn neighbors_interior_has_all_bits() {
    assert_eq!(terrain().get_neighbors(1, 1), 255);
}

/// Behaviour: at the left border the west-pointing directions are dropped. Why: x not above zero starts the mask at 124.
#[test]
fn neighbors_left_border() {
    assert_eq!(terrain().get_neighbors(0, 2), 124);
}

/// Behaviour: at the right border the east-pointing directions are dropped. Why: x at the cell count clears bits 3 to 5.
#[test]
fn neighbors_right_border() {
    assert_eq!(terrain().get_neighbors(4, 2), 0xc7);
}

/// Behaviour: at the top row the north-pointing directions are dropped. Why: z not above zero clears bits 1 to 3.
#[test]
fn neighbors_top_row() {
    assert_eq!(terrain().get_neighbors(2, 0), 0xf1);
}

/// Behaviour: at the bottom row the south-pointing directions are dropped. Why: z at the cell count clears bits 5 to 7.
#[test]
fn neighbors_bottom_row() {
    assert_eq!(terrain().get_neighbors(2, 4), 0x1f);
}

/// Behaviour: corners combine the border masks. Why: each border test clears its own bits independently.
#[test]
fn neighbors_corners() {
    let t = terrain();
    assert_eq!(t.get_neighbors(0, 0), 0x7c & 0xf1);
    assert_eq!(t.get_neighbors(4, 4), 0xc7 & 0x1f);
    assert_eq!(t.get_neighbors(0, 4), 0x7c & 0x1f);
    assert_eq!(t.get_neighbors(4, 0), 0xc7 & 0xf1);
}

/// Behaviour: coordinates outside the grid are treated as borders. Why: the column and row limits are compared as unsigned numbers, so a negative coordinate is past the limit.
#[test]
fn neighbors_out_of_range_coordinates() {
    let t = terrain();
    assert_eq!(t.get_neighbors(-1, 2), 0x7c & 0xc7);
    assert_eq!(t.get_neighbors(9, 2), 0xc7);
    assert_eq!(t.get_neighbors(2, 9), 0x1f);
}

/// Behaviour: padding grows a rectangle on every side. Why: the origin subtracts the pad from the low corner and adds it to the high corner.
#[test]
fn pad_rectangle_grows_all_sides() {
    let t = terrain();
    let mut r = rect(1, 1, 2, 2);
    t.pad_rectangle(&mut r, 1);
    assert_eq!((r.x1, r.y1, r.x2, r.y2), (0, 0, 3, 3));
}

/// Behaviour: padding is clamped to zero at the low borders. Why: negative corners are reset to 0.
#[test]
fn pad_rectangle_clamps_low() {
    let t = terrain();
    let mut r = rect(1, 0, 2, 2);
    t.pad_rectangle(&mut r, 3);
    assert_eq!((r.x1, r.y1), (0, 0));
}

/// Behaviour: padding is clamped to the cell counts at the high borders. Why: the high corners never exceed the cell count of their axis.
#[test]
fn pad_rectangle_clamps_high() {
    let t = terrain();
    let mut r = rect(1, 1, 3, 3);
    t.pad_rectangle(&mut r, 5);
    assert_eq!((r.x2, r.y2), (4, 4));
}

/// Behaviour: a pad of zero leaves an in-range rectangle unchanged. Why: nothing is added and nothing is out of range.
#[test]
fn pad_rectangle_zero_is_identity() {
    let t = terrain();
    let mut r = rect(1, 2, 3, 4);
    t.pad_rectangle(&mut r, 0);
    assert_eq!((r.x1, r.y1, r.x2, r.y2), (1, 2, 3, 4));
}

/// Behaviour: the vertex rectangle around a vertex spans the radius on each side. Why: low corners are x - r and z - r, high corners x + r and z + r.
#[test]
fn vert_rect_around_vertex_interior() {
    let t = terrain();
    let mut r = rect(0, 0, 0, 0);
    t.create_vert_rect_around_vertex(&mut r, 2, 2, 1);
    assert_eq!((r.x1, r.y1, r.x2, r.y2), (1, 1, 3, 3));
}

/// Behaviour: the rectangle is clamped at the low borders. Why: negative low corners become 0.
#[test]
fn vert_rect_around_vertex_clamps_low() {
    let t = terrain();
    let mut r = rect(9, 9, 9, 9);
    t.create_vert_rect_around_vertex(&mut r, 0, 1, 3);
    assert_eq!((r.x1, r.y1), (0, 0));
}

/// Behaviour: the rectangle is clamped at the cell counts. Why: high corners never exceed the cell count of their axis.
#[test]
fn vert_rect_around_vertex_clamps_high() {
    let t = terrain();
    let mut r = rect(0, 0, 0, 0);
    t.create_vert_rect_around_vertex(&mut r, 4, 3, 3);
    assert_eq!((r.x2, r.y2), (4, 4));
}

/// Behaviour: a zero radius gives a single-vertex rectangle. Why: both corners equal the vertex.
#[test]
fn vert_rect_around_vertex_zero_radius() {
    let t = terrain();
    let mut r = rect(7, 7, 7, 7);
    t.create_vert_rect_around_vertex(&mut r, 2, 3, 0);
    assert_eq!((r.x1, r.y1, r.x2, r.y2), (2, 3, 2, 3));
}

/// Behaviour: a vertex is sea only when strictly below the sea level. Why: the test is sea level greater than altitude.
#[test]
fn sea_vertex_is_strict() {
    let t = terrain();
    set_alt(&t, 0, 0, 9.9);
    set_alt(&t, 1, 0, 10.0);
    assert!(t.is_sea_vertex(0));
    assert!(!t.is_sea_vertex(1));
    assert!(!t.is_sea_vertex(2));
}

/// Behaviour: a rectangle of only submerged vertices is sea. Why: every vertex of the rectangle is below the sea level.
#[test]
fn are_sea_vertices_all_below() {
    let t = terrain();
    for z in 0..=2 {
        for x in 0..=2 {
            set_alt(&t, x, z, 0.0);
        }
    }
    assert!(t.are_sea_vertices(&rect(0, 0, 2, 2)));
}

/// Behaviour: one dry vertex at the far corner makes the rectangle not sea. Why: the rectangle bounds are inclusive.
#[test]
fn are_sea_vertices_inclusive_corner() {
    let t = terrain();
    for z in 0..=2 {
        for x in 0..=2 {
            set_alt(&t, x, z, 0.0);
        }
    }
    set_alt(&t, 2, 2, 50.0);
    assert!(!t.are_sea_vertices(&rect(0, 0, 2, 2)));
    assert!(t.are_sea_vertices(&rect(0, 0, 1, 1)));
}

/// Behaviour: a rectangle that touches or passes the vertex grid is not sea. Why: out-of-grid rectangles answer false before any vertex is read.
#[test]
fn are_sea_vertices_out_of_grid() {
    let t = terrain();
    for v in t.vertices.borrow_mut().iter_mut() {
        v.altitude = 0.0;
    }
    assert!(!t.are_sea_vertices(&rect(5, 0, 5, 0)));
    assert!(!t.are_sea_vertices(&rect(0, 0, 5, 1)));
    assert!(!t.are_sea_vertices(&rect(0, 0, 1, 5)));
    assert!(!t.are_sea_vertices(&rect(-1, 0, 1, 1)));
}

/// Behaviour: an inverted rectangle is vacuously sea. Why: when the first row is past the last row no vertex is tested and the answer is true.
#[test]
fn are_sea_vertices_inverted_rows() {
    let t = terrain();
    assert!(t.are_sea_vertices(&rect(0, 3, 2, 1)));
}

/// Behaviour: a dry vertex above a dry neighbour is not shore. Why: the shore needs a land vertex with a submerged cross neighbour.
#[test]
fn shore_needs_submerged_neighbor() {
    let t = terrain();
    assert!(!t.is_shore_vertex(12));
}

/// Behaviour: a land vertex next to a submerged cross neighbour is shore. Why: any of the four cross neighbours below the sea level qualifies.
#[test]
fn shore_with_cross_neighbor_under_water() {
    for (nx, nz) in [(1, 2), (3, 2), (2, 1), (2, 3)] {
        let t = terrain();
        set_alt(&t, nx, nz, 0.0);
        assert!(t.is_shore_vertex(12), "neighbour ({nx},{nz})");
    }
}

/// Behaviour: a diagonal submerged neighbour does not make a shore. Why: only directions 0, 2, 4 and 6 are examined.
#[test]
fn shore_ignores_diagonals() {
    let t = terrain();
    set_alt(&t, 1, 1, 0.0);
    set_alt(&t, 3, 3, 0.0);
    assert!(!t.is_shore_vertex(12));
}

/// Behaviour: a submerged vertex is never shore. Why: the vertex itself must not be below or at the sea level.
#[test]
fn shore_requires_vertex_above_sea() {
    let t = terrain();
    set_alt(&t, 2, 2, 0.0);
    set_alt(&t, 1, 2, 0.0);
    assert!(!t.is_shore_vertex(12));
    set_alt(&t, 2, 2, 10.0);
    assert!(!t.is_shore_vertex(12));
}

/// Behaviour: the west neighbour of the first column is not read from the previous row. Why: the neighbour mask drops the west directions at x = 0.
#[test]
fn shore_left_border_does_not_wrap() {
    let t = terrain();
    set_alt(&t, 4, 1, 0.0);
    assert!(!t.is_shore_vertex(10));
}

/// Behaviour: a vertex on the first row is tested only against neighbours inside the grid. Why: the neighbour mask drops the north directions at z = 0, so no vertex before the grid is read.
#[test]
fn shore_top_row_has_no_north() {
    let t = terrain();
    assert!(!t.is_shore_vertex(2));
    set_alt(&t, 1, 0, 0.0);
    assert!(t.is_shore_vertex(2));
}

/// Behaviour: clearing flags over a rectangle is inclusive and keeps the other bits. Why: only the mask bits are removed, on rows y1..=y2 and columns x1..=x2.
#[test]
fn clear_flags_in_rect_is_inclusive() {
    let t = terrain();
    for v in t.vertices.borrow_mut().iter_mut() {
        v.flags = 0x0c14;
    }
    t.clear_vertex_property_flags(&rect(1, 1, 2, 2), 0x0010);
    assert_eq!(flags(&t, 1, 1), 0x0c04);
    assert_eq!(flags(&t, 2, 2), 0x0c04);
    assert_eq!(flags(&t, 3, 2), 0x0c14);
    assert_eq!(flags(&t, 0, 1), 0x0c14);
    assert_eq!(flags(&t, 1, 3), 0x0c14);
}

/// Behaviour: clearing flags over the whole terrain affects every vertex. Why: the loop covers the vertex count.
#[test]
fn clear_flags_all_clears_every_vertex() {
    let t = terrain();
    for v in t.vertices.borrow_mut().iter_mut() {
        v.flags = 0x4010;
    }
    t.clear_vertex_property_flags_all(0x4000);
    assert!(t.vertices.borrow().iter().all(|v| v.flags == 0x0010));
}

/// Behaviour: clearing a mask of zero changes nothing. Why: and-ing with the complement of zero keeps all bits.
#[test]
fn clear_flags_zero_mask_is_noop() {
    let t = terrain();
    for v in t.vertices.borrow_mut().iter_mut() {
        v.flags = 0x1234;
    }
    t.clear_vertex_property_flags_all(0);
    t.clear_vertex_property_flags(&rect(0, 0, 4, 4), 0);
    assert!(t.vertices.borrow().iter().all(|v| v.flags == 0x1234));
}

/// Behaviour: the minimum and maximum heights are found over all vertices. Why: the first vertex seeds both and the others widen them.
#[test]
fn find_min_and_max_heights_scans_all() {
    let t = terrain();
    set_alt(&t, 3, 3, 2.5);
    set_alt(&t, 1, 4, 99.0);
    t.find_min_and_max_heights();
    assert_eq!((t.min_height.get(), t.max_height.get()), (2.5, 99.0));
}

/// Behaviour: a flat terrain has equal minimum and maximum. Why: the first vertex seeds both and nothing widens them.
#[test]
fn find_min_and_max_heights_flat() {
    let t = terrain();
    t.find_min_and_max_heights();
    assert_eq!((t.min_height.get(), t.max_height.get()), (20.0, 20.0));
}

/// Behaviour: without a vertex array the stored heights are untouched. Why: the scan returns at once when there are no vertices.
#[test]
fn find_min_and_max_heights_without_vertices() {
    let t = terrain();
    t.vertices.borrow_mut().clear();
    t.min_height.set(1.0);
    t.max_height.set(2.0);
    t.find_min_and_max_heights();
    assert_eq!((t.min_height.get(), t.max_height.get()), (1.0, 2.0));
}

/// Behaviour: the scan covers only the vertex count. Why: the loop runs from the second vertex up to the vertex count.
#[test]
fn find_min_and_max_heights_respects_count() {
    let t = terrain();
    set_alt(&t, 4, 4, 500.0);
    t.vertex_count.set(24);
    t.find_min_and_max_heights();
    assert_eq!(t.max_height.get(), 20.0);
}

/// Behaviour: low vertices are raised to the tuned minimum height. Why: when the tuned minimum exceeds the stored minimum, every altitude is raised to at least it.
#[test]
fn ensure_min_allowed_height_raises_low_vertices() {
    let t = terrain();
    set_tunables(TerrainTunables { min_terrain_height: 50.0, ..TerrainTunables::default() });
    set_alt(&t, 0, 0, 3.0);
    set_alt(&t, 1, 0, 80.0);
    t.min_height.set(3.0);
    t.ensure_min_allowed_height();
    set_tunables(TerrainTunables::default());
    assert_eq!(t.vertices.borrow()[0].altitude, 50.0);
    assert_eq!(t.vertices.borrow()[1].altitude, 80.0);
    assert_eq!(t.min_height.get(), 50.0);
}

/// Behaviour: nothing changes when the stored minimum already reaches the tuned minimum. Why: the raise only runs when the tuned minimum is above the stored one.
#[test]
fn ensure_min_allowed_height_noop_when_high_enough() {
    let t = terrain();
    set_tunables(TerrainTunables { min_terrain_height: 5.0, ..TerrainTunables::default() });
    set_alt(&t, 0, 0, 5.0);
    t.min_height.set(5.0);
    t.ensure_min_allowed_height();
    set_tunables(TerrainTunables::default());
    assert_eq!(t.vertices.borrow()[0].altitude, 5.0);
    assert_eq!(t.min_height.get(), 5.0);
}

/// Behaviour: a rectangle around a point with no rotation is axis aligned. Why: corner 0 is the low corner and the others follow around the rectangle.
#[test]
fn rect_around_point_without_rotation() {
    let mut pts = [GridPoint { x: 0.0f32, y: 0.0f32 }; 4];
    Terrain::compute_rect_around_pt(&mut pts, 10.0, 20.0, 4.0, 2.0, 0.0);
    let got: Vec<(f32, f32)> = pts.iter().map(|p| (p.x, p.y)).collect();
    assert_eq!(got, vec![(8.0, 19.0), (8.0, 21.0), (12.0, 21.0), (12.0, 19.0)]);
}

/// Behaviour: a rectangle with zero size collapses on the centre. Why: all corner offsets are zero.
#[test]
fn rect_around_point_zero_size() {
    let mut pts = [GridPoint { x: 9.0f32, y: 9.0f32 }; 4];
    Terrain::compute_rect_around_pt(&mut pts, 3.0, 4.0, 0.0, 0.0, 0.0);
    assert!(pts.iter().all(|p| (p.x, p.y) == (3.0, 4.0)));
}
