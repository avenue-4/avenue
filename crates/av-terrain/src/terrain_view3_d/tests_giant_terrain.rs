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
