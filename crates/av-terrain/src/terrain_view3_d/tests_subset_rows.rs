//! The terrain and water subset draws (each decal and shadow rect goes through one) read the frustum's visible
//! columns row by row instead of copying the whole column arrays on every call. Their draw calls must be exactly the
//! ones the copying version makes, for any rect, row range and frustum, in the draw and the view frustum.
use super::*;
use crate::terrain_selection_view::PackedRenderState;
use std::cell::RefCell;

/// Records the vertex, index and draw calls of the subset draws; nothing else is expected.
#[derive(Default)]
struct Recorder {
    log: RefCell<Vec<String>>,
}

impl Recorder {
    fn push(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
}

impl TerrainDrawContext for Recorder {
    fn zoom(&self) -> i32 {
        unreachable!()
    }
    fn rotation(&self) -> i32 {
        unreachable!()
    }
    fn draw_frustum(&self) -> TerrainFrustum {
        unreachable!()
    }
    fn view_frustum(&self) -> TerrainFrustum {
        unreachable!()
    }
    fn visible_edges(&self, _: &mut i32, _: &mut i32) {
        unreachable!()
    }
    fn set_terrain_texture(&self, _: Option<&Rc<TextureBindingRef>>, _: u32, _: i32) {
        unreachable!()
    }
}

impl TerrainRenderContext for Recorder {
    fn set_vertex_buffer(&self, format: i32, count: u32, verts: TerrainVerts) {
        self.push(format!("vertices {format} {count} {verts:?}"));
    }
    fn set_local_quad(&self, _: &[ViewPoint; 4]) {
        unreachable!()
    }
    fn set_index_buffer(&self, count: u32, indices: TerrainIndices) {
        self.push(format!("indices {count} {indices:?}"));
    }
    fn draw_prims_indexed(&self, prim: i32, first: i32, count: i32) {
        self.push(format!("draw indexed {prim} {first} {count}"));
    }
    fn draw_prims(&self, prim: i32, format: i32, count: u32, verts: TerrainVerts) {
        self.push(format!("draw {prim} {format} {count} {verts:?}"));
    }
    fn set_water_surface_texture(&self, _: i32, _: i32) {
        unreachable!()
    }
    fn enable_blend_state_flag(&self, _: bool) {
        unreachable!()
    }
    fn enable_depth_mask_flag(&self, _: bool) {
        unreachable!()
    }
    fn set_blend_func(&self, _: i32, _: i32) {
        unreachable!()
    }
    fn set_tex_env_mode(&self, _: i32, _: i32) {
        unreachable!()
    }
    fn enable_cull_face_flag(&self, _: bool) {
        unreachable!()
    }
    fn set_depth_func(&self, _: i32) {
        unreachable!()
    }
    fn enable_texture_state_flag(&self, _: bool, _: i32) {
        unreachable!()
    }
    fn set_tex_filtering(&self, _: i32, _: i32, _: i32) {
        unreachable!()
    }
    fn set_tex_wrap_modes(&self, _: i32, _: i32, _: i32) {
        unreachable!()
    }
    fn render_terrain_flag(&self) -> bool {
        unreachable!()
    }
    fn driver(&self) -> Rc<dyn Object> {
        unreachable!()
    }
    fn depth_offset(&self) -> i32 {
        unreachable!()
    }
    fn set_depth_offset(&self, _: i32) {
        unreachable!()
    }
    fn set_render_state(&self, _: &PackedRenderState) {
        unreachable!()
    }
    fn reset_model_view_transform(&self) {
        unreachable!()
    }
    fn water_pass(&self) -> bool {
        unreachable!()
    }
    fn render_property_bool(&self, _: u32) -> bool {
        unreachable!()
    }
    fn enable_vertex_colors(&self, _: bool, _: bool) {
        unreachable!()
    }
    fn set_tex_transform4(&self, _: &Matrix4, _: i32) {
        unreachable!()
    }
    fn clear_tex_transform(&self, _: i32) {
        unreachable!()
    }
    fn get_model_view_matrix(&self) -> Matrix4 {
        unreachable!()
    }
}

/// A small linear congruential generator: the same frusta and rects on every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }
    fn below(&mut self, n: u32) -> i32 {
        (self.next() % n).cast_signed()
    }
}

/// Puts the geometry the test installs back as it was, even when the test fails.
struct RestoreGeometry(Option<TerrainGeometry>);

impl Drop for RestoreGeometry {
    fn drop(&mut self) {
        if let Some(g) = self.0.take() {
            with_view_statics(|s| s.geom = g);
        }
    }
}

const VX: i32 = 65;
const VZ: i32 = 65;

/// Installs a 64 x 64 cell terrain whose draw and view frusta have random visible columns and terrain and water
/// flags per row, and level-cell indices that grow along each row.
fn install_geometry(rng: &mut Lcg) -> RestoreGeometry {
    let saved = with_view_statics(|s| s.geom.clone());
    let mut cols = || {
        let mut c = FrustumCols::default();
        for _ in 0..VZ {
            let a = rng.below(VX as u32 + 4) - 2;
            let b = a + rng.below(VX as u32);
            c.col_start.push(a);
            c.col_end.push(b);
            c.draw_terrain.push(rng.below(3) != 0);
            c.draw_water.push(rng.below(3) == 0);
        }
        c
    };
    let (draw, view) = (cols(), cols());
    with_view_statics(|s| {
        s.geom.size.vertex_count_x = VX.cast_unsigned();
        s.geom.size.vertex_count_z = VZ.cast_unsigned();
        s.geom.size.cell_count_x = (VX - 1).cast_unsigned();
        s.geom.indices.num_triangle_indices_per_row = 6 * (VX - 1).cast_unsigned();
        s.geom.indices.all_level_cell_indices = (0..VX * VZ).map(|i| (i % VX * 3 + i / VX).trunc::<u16>()).collect();
        s.geom.draw = draw;
        s.geom.view = view;
    });
    RestoreGeometry(Some(saved))
}

/// The terrain subset draw as it was, copying the frustum's column arrays at entry.
fn terrain_subset_copying(dc: &dyn TerrainRenderContext, rect: [i32; 4], rows: (i32, i32), view: bool) {
    let (vx, vz, cx, nti, cols) = with_view_statics(|s| {
        let c = if view { &s.geom.view } else { &s.geom.draw };
        (
            s.geom.size.vertex_count_x.cast_signed(),
            s.geom.size.vertex_count_z.cast_signed(),
            s.geom.size.cell_count_x.cast_signed(),
            s.geom.indices.num_triangle_indices_per_row,
            (c.col_start.clone(), c.col_end.clone(), c.draw_terrain.clone()),
        )
    });
    let (col_start, col_end, draw_terrain) = cols;
    let y1 = rect[1].max(0);
    let y2 = if vz > rect[3] { rect[3] } else { vz };
    let x2 = if vx > rect[2] { rect[2] } else { vx };
    let mut row = if y1 < rows.0 { rows.0 } else { y1 };
    let last = (if rows.1 < y2 { rows.1 } else { y2 }) - 1;
    let x1 = rect[0].max(0);
    while row < last {
        let r = row.wrap::<usize>();
        if draw_terrain[r] || draw_terrain[r + 1] {
            let c0 = if col_start[r] < x1 { x1 } else { col_start[r] };
            let c1 = if col_end[r] > x2 { x2 } else { col_end[r] };
            if c1 > c0 {
                dc.set_vertex_buffer(
                    11,
                    (vx << 1).cast_unsigned(),
                    TerrainVerts::Points(vx.wrapping_mul(row).cast_unsigned() as usize),
                );
                dc.set_index_buffer(nti, TerrainIndices::AllTriangles(nti.wrapping_mul(row.cast_unsigned()) as usize));
                let n = ((c1 - c0) << 1) - 2;
                if n > 0 {
                    dc.draw_prims_indexed(0, (c0 << 1) * 3, n * 3);
                }
                let stride = if view { cx + 1 } else { vx };
                let (first, end) = with_view_statics(|s| {
                    let ix = &s.geom.indices.all_level_cell_indices;
                    (ix[(c0 + stride * row).wrap::<usize>()], ix[(c1 + stride * row - 1).wrap::<usize>()])
                });
                if end > first {
                    let count = ((i32::from(end) - i32::from(first)) << 2).cast_unsigned();
                    dc.draw_prims(6, 11, count, TerrainVerts::LevelCellQuads { row: r, quad: first as usize });
                }
            }
        }
        row += 1;
    }
}

/// The water subset draw as it was, copying the frustum's columns at entry.
fn water_subset_copying(dc: &dyn TerrainRenderContext, rect: [i32; 4], rows: (i32, i32), view: bool) -> bool {
    let (vx, vz, nti, cols) = with_view_statics(|s| {
        let c = if view { &s.geom.view } else { &s.geom.draw };
        (
            s.geom.size.vertex_count_x.cast_signed(),
            s.geom.size.vertex_count_z.cast_signed(),
            s.geom.indices.num_triangle_indices_per_row,
            c.clone(),
        )
    });
    let y1 = if rect[1] > 0 { rect[1] } else { 0 };
    let y2 = if vz > rect[3] { rect[3] } else { vz };
    let x2 = if vx > rect[2] { rect[2] } else { vx };
    let mut row = if y1 < rows.0 { rows.0 } else { y1 };
    let end = if rows.1 < y2 { rows.1 } else { y2 };
    if row >= end {
        return true;
    }
    dc.set_index_buffer(nti, TerrainIndices::Triangles);
    let last = end - 1;
    let x1 = rect[0].max(0);
    while row < last {
        let r = row.wrap::<usize>();
        if cols.draw_water[r] || cols.draw_water[r + 1] {
            let c0 = if cols.col_start[r] < x1 { x1 } else { cols.col_start[r] };
            let c1 = if cols.col_end[r] > x2 { x2 } else { cols.col_end[r] };
            let n = ((c1 - c0) << 1) - 2;
            if n > 0 {
                dc.set_vertex_buffer(
                    11,
                    vx.cast_unsigned(),
                    TerrainVerts::WaterPoints((row.cast_unsigned()).wrapping_mul(vx.cast_unsigned()) as usize),
                );
                dc.draw_prims_indexed(0, (c0 << 1) * 3, n * 3);
            }
        }
        row += 1;
    }
    true
}

/// A decal-sized rect (a few cells, now and then past an edge) and the frustum's row range.
fn random_case(rng: &mut Lcg) -> ([i32; 4], (i32, i32)) {
    let x1 = rng.below(VX as u32 + 6) - 3;
    let y1 = rng.below(VZ as u32 + 6) - 3;
    let rect = [x1, y1, x1 + 1 + rng.below(12), y1 + 1 + rng.below(12)];
    let r0 = rng.below(VZ as u32 / 2);
    (rect, (r0, r0 + rng.below(VZ as u32 - r0.cast_unsigned()) + 1))
}

/// Behaviour: the terrain subset draw (the decal and rough-shadow rects) makes the same vertex, index and draw calls,
/// in the same order, as when it copied the frustum's column arrays, in the draw and the view frustum.
/// Why: the copy of three whole-terrain arrays on every decal was most of a decal's cost; the draw calls in between
/// rows never touch those arrays, so reading each row as it is reached gives the same values.
#[test]
fn terrain_subset_rows_draw_as_the_copying_version() {
    let mut rng = Lcg(0x7e44);
    let _restore = install_geometry(&mut rng);
    let mut drawn = 0;
    for case in 0..2000 {
        let (rect, rows) = random_case(&mut rng);
        let view = case % 2 == 1;
        let (want, got) = (Recorder::default(), Recorder::default());
        terrain_subset_copying(&want, rect, rows, view);
        TerrainView3D::draw_terrain_mesh_subset(&got, rect, rows, view);
        assert_eq!(got.log.borrow().as_slice(), want.log.borrow().as_slice(), "case {case}: {rect:?} {rows:?}");
        drawn += usize::from(!want.log.borrow().is_empty());
    }
    assert!(drawn > 500, "most cases draw something ({drawn})");
}

/// Behaviour: the water subset draw (the shadow rects over water) makes the same calls as when it copied the
/// frustum's columns.
/// Why: as above, for the water rows.
#[test]
fn water_subset_rows_draw_as_the_copying_version() {
    let mut rng = Lcg(0x3a7e);
    let _restore = install_geometry(&mut rng);
    let mut drawn = 0;
    for case in 0..2000 {
        let (rect, rows) = random_case(&mut rng);
        let view = case % 2 == 1;
        let (want, got) = (Recorder::default(), Recorder::default());
        let want_result = water_subset_copying(&want, rect, rows, view);
        let got_result = TerrainView3D::draw_water_surface_subset(&got, rect, rows, view);
        assert_eq!(got_result, want_result);
        assert_eq!(got.log.borrow().as_slice(), want.log.borrow().as_slice(), "case {case}: {rect:?} {rows:?}");
        drawn += usize::from(want.log.borrow().len() > 1);
    }
    assert!(drawn > 300, "many cases draw water ({drawn})");
}

/// Behaviour: a row's columns are read only when that row or the next has terrain (or water) in the frustum.
/// Why: the copying version read `col_start`/`col_end` only inside that test.
#[test]
fn row_columns_follow_the_row_flags() {
    let mut rng = Lcg(1);
    let _restore = install_geometry(&mut rng);
    for view in [false, true] {
        let c = with_view_statics(|s| if view { s.geom.view.clone() } else { s.geom.draw.clone() });
        for r in 0..(VZ - 1).wrap::<usize>() {
            let cols = Some((c.col_start[r], c.col_end[r]));
            let terrain = c.draw_terrain[r] || c.draw_terrain[r + 1];
            let water = c.draw_water[r] || c.draw_water[r + 1];
            assert_eq!(terrain_row_columns(view, r), if terrain { cols } else { None });
            assert_eq!(water_row_columns(view, r), if water { cols } else { None });
        }
    }
}
