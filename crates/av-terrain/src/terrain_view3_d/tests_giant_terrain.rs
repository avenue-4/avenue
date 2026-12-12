//! A 513 x 513 vertex terrain (512 x 512 cells): the view's size-dependent storage and the edge map tiling.
use super::*;

/// Behaviour: a terrain view of 512 x 512 cells builds its tables and sets the border heights of its last vertex.
/// Why: the border tables and the edge layer heights used to hold 257 values per side.
#[test]
fn a_513_vertex_view_builds_and_sets_its_last_border_height() {
    with_view_statics(|s| {
        *s = ViewStatics::new();
        set_terrain_size_with(s, 512, 512, || 0x0020_4080);
        assert_eq!((s.geom.size.vertex_count_x, s.geom.size.vertex_count_z), (513, 513));
        for side in 0..4 {
            update_border_height(s, side, 512, 40.0, 10.0);
            update_border_height(s, side, 300, 40.0, 10.0);
            assert_eq!(s.geom.border_points[side][0][512].y, 40.0);
        }
    });
}

/// Behaviour: the edge layer heights past the displacement map's 257 values repeat it every 256 vertices, and the
/// first 257 are the map's own.
/// Why: a 513 vertex side needs 513 heights and the map is one 256 cell city wide.
#[test]
fn edge_layer_heights_tile_every_256_vertices() {
    let mut s = ViewStatics::new();
    for layer in 0..2 {
        for (i, h) in s.geom.city_edge_layer_heights[layer].iter_mut().enumerate() {
            *h = i as f32 + layer as f32 * 1000.0;
        }
    }
    assert_eq!(s.city_edge_layer_height(0, 256), 256.0);
    assert_eq!(s.city_edge_layer_height(0, 300), 44.0);
    assert_eq!(s.city_edge_layer_height(1, 512), 1000.0);
}

/// Behaviour: the per-row buffer of minimum visible heights has a slot for every vertex row of the terrain, 260 for
/// every terrain up to 257 rows (the original's size).
#[test]
fn min_visible_height_buffer_covers_every_row() {
    with_view_statics(|s| {
        *s = ViewStatics::new();
        set_terrain_size_with(s, 256, 256, || 0x0020_4080);
    });
    assert_eq!(min_visible_ht_buffer().len(), 260);
    with_view_statics(|s| set_terrain_size_with(s, 512, 512, || 0x0020_4080));
    assert!(min_visible_ht_buffer().len() >= 513);
}

/// Behaviour: the per-row texture span lists and their dirty flags hold a row for every cell row of the terrain,
/// keeping the 256 rows the view starts with for every terrain up to 256 cell rows; marking every row of a city 640
/// cells deep dirty and rebuilding its last row works.
/// Why: the view sizes both tables for the original's largest city (256 rows) when it starts, and a deeper city
/// indexed past them.
#[test]
fn texture_span_rows_cover_every_cell_row() {
    let saved = std::mem::take(&mut *TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    with_view_statics(|s| {
        *s = ViewStatics::new();
        s.geom.texture_spans_for_rows.resize_with(256, Vec::new);
    });
    TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).resize(256, false);

    with_view_statics(|s| set_terrain_size_with(s, 256, 256, || 0x0020_4080));
    assert_eq!(with_view_statics(|s| s.geom.texture_spans_for_rows.len()), 256);
    assert_eq!(TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len(), 256);

    with_view_statics(|s| set_terrain_size_with(s, 384, 640, || 0x0020_4080));
    mark_texture_span_info_dirty(0, 639);
    assert!(with_view_statics(|s| s.geom.texture_spans_for_rows.len()) >= 640);
    let dirty = TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    assert!(dirty.len() >= 640 && dirty[..640].iter().all(|d| *d));

    with_view_statics(|s| *s = ViewStatics::new());
    *TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = saved;
}

/// The view of a render-only `cells` x `cells` terrain about 300 m high, and its terrain.
fn picked_view(cells: u32) -> (RenderOnlyTerrainView, Rc<crate::terrain::Terrain>) {
    crate::terrain::tests_render_only::texture_tuning();
    let terrain =
        crate::terrain::Terrain::new_render_only(crate::terrain::tests_render_only::records(cells, cells, 300.0));
    let water = terrain.surface_water.borrow().clone().expect("a render-only terrain has its water");
    let side = cells.cast_signed();
    let overlays = std::array::from_fn(|_| crate::overlay_manager::OverlayManager::new_render_only(side, side));
    let view = TerrainView3D::new_render_only(Rc::clone(&terrain), water, overlays, EdgeWallMask::ALL, [0.0; 2]);
    (view, terrain)
}

/// The view direction of the classic camera at rotation 0 and a close zoom: yaw 3/8 of a turn's quarter past -pi/8,
/// looking down 45 degrees.
fn close_zoom_dir() -> [f32; 3] {
    let (yaw, pitch) = (3.0 * std::f32::consts::FRAC_PI_8, std::f32::consts::FRAC_PI_4);
    [-(yaw.cos() * pitch.cos()), -pitch.sin(), -(yaw.sin() * pitch.cos())]
}

/// Picks the ground under the middle of cell (`x`, `z`) of `view` along `dir`, from `back` metres up the ray (the
/// classic camera's plane stands some 25 km back over a giant city at a close zoom). The middle's height is the mean
/// of the cell's corners (on the cell's diagonal, so on its ground).
fn pick_cell(
    view: &mut RenderOnlyTerrainView,
    terrain: &crate::terrain::Terrain,
    (x, z): (u32, u32),
    back: f32,
) -> (Option<[f32; 3]>, [f32; 3]) {
    let dir = close_zoom_dir();
    let vx = view.with_scope(|_| with_view_statics(|s| s.geom.size.vertex_count_x));
    let h = |x: u32, z: u32| terrain.vertex_altitude(i64::from(z * vx + x));
    let height = (h(x, z) + h(x + 1, z) + h(x, z + 1) + h(x + 1, z + 1)) / 4.0;
    let ground = [x.to_f32_lossy() * 16.0 + 8.0, height, z.to_f32_lossy() * 16.0 + 8.0];
    let origin: [f32; 3] = std::array::from_fn(|i| ground[i] - dir[i] * back);
    let mut hit = [0.0f32; 3];
    (view.with_scope(|v| v.pick(&origin, &dir, Some(&mut hit), false)).then_some(hit), ground)
}

/// Behaviour: the pick's step limit is the original's 768 cells for every city up to 256 cells a side, and three
/// times the longer side past that.
/// Why: the original steps at most three of its largest cities' sides; original cities must keep its pick exactly.
#[test]
fn pick_steps_follow_the_city_side() {
    for (x, z) in [(64, 64), (128, 64), (256, 256), (64, 256)] {
        assert_eq!(pick_step_limit(x, z), 768, "{x} x {z}");
    }
    assert_eq!(pick_step_limit(512, 512), 1536);
    assert_eq!(pick_step_limit(640, 384), 1920);
    assert_eq!(pick_step_limit(1024, 1024), 3072);
}

/// Behaviour: on a 1024 x 1024-cell terrain, a ray of the classic camera at a close zoom (from 25 km and 60 km up the
/// ray) picks the ground in the middle of every cell aimed at: the middle, the corners, and the far quarter (low z,
/// more than 768 cells from where the ray enters the city's box) included; on a 256 x 256-cell terrain the same.
/// Why: the pick stopped after 768 cells, so over the far part of a giant city it found no ground and the scrolled
/// view target fell to y = 0, under the terrain.
#[test]
fn a_giant_city_is_picked_to_its_far_edge() {
    for cells in [256u32, 1024] {
        let (mut view, terrain) = picked_view(cells);
        let (mid, last) = (cells / 2, cells - 9);
        for back in [25_000.0f32, 60_000.0] {
            for cell in [(mid, mid), (mid, 8), (8, 8), (last, 8), (8, last), (last, last), (mid, cells / 5)] {
                let (hit, ground) = pick_cell(&mut view, &terrain, cell, back);
                let Some(hit) = hit else { panic!("{cells} cells, {back} m back: no ground picked at cell {cell:?}") };
                let miss = (hit[0] - ground[0]).hypot(hit[2] - ground[2]);
                assert!(miss < 16.0, "{cells} cells, {back} m back: cell {cell:?} picked at {hit:?}, not {ground:?}");
            }
        }
    }
}
