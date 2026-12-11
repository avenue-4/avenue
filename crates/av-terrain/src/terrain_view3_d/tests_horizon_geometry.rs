//! The terrain geometry scope and the render-only terrain view, which draw the neighbouring cities of the region with
//! the open city's terrain code. The open city's geometry stays installed outside a scope and comes back bit for bit
//! after one; a render-only view draws its own points, walls and texture mapping and leaves nothing of itself in the
//! game.

use super::*;
use crate::overlay_manager::OverlayManager;
use crate::terrain::Terrain;
use crate::terrain::tests_render_only::{records, texture_tuning};
use std::collections::BTreeSet;

/// A lighting manager that leaves the terrain colours as they are and answers one colour for the border cliffs.
struct Lighting;
impl Object for Lighting {}
impl av_iface::FakeLightingManagerInterface for Lighting {
    fn get_color_vector(&self, _: &Vector3) -> Vector3 {
        Vector3::new(0.8, 0.7, 0.6)
    }
    fn get_terrain_vertex_colors(&self, _: i32, _: i32, _: i32, _: *const Vector3, _: i32, _: *mut u8, _: i32) {}
}

/// The graphics driver: the view only hands it to the vertex buffer extension lookup.
struct Driver;
impl Object for Driver {}

/// What the recording context received.
#[derive(Clone, Debug, PartialEq)]
enum Call {
    /// A vertex buffer. For the terrain points, the length of `sPoints` and the altitude of the buffer's first point
    /// when it was set, as the driver reads them.
    Buffer { verts: TerrainVerts, count: u32, points: Option<(usize, f32)> },
    /// An indexed draw: first index and index count.
    Draw { first: i32, count: i32 },
}

/// A draw context over a terrain of `size` metres seen whole from above, recording vertex buffers and draws.
struct Rec {
    size: [f32; 2],
    zoom: Cell<i32>,
    rotation: Cell<i32>,
    calls: RefCell<Vec<Call>>,
    /// The altitudes of the four corners of every textured quad drawn.
    quads: RefCell<Vec<[f32; 4]>>,
    /// The vertex buffer and index list in force, and every indexed draw made with them (first index, count).
    bound: Cell<(Option<TerrainVerts>, Option<TerrainIndices>)>,
    indexed: RefCell<Vec<(TerrainVerts, TerrainIndices, i32, i32)>>,
    /// Whether the draw is the water pass.
    water: Cell<bool>,
}

impl Rec {
    fn new(size: [f32; 2]) -> Rec {
        Rec {
            size,
            zoom: Cell::new(2),
            rotation: Cell::new(0),
            calls: RefCell::new(Vec::new()),
            quads: RefCell::new(Vec::new()),
            bound: Cell::new((None, None)),
            indexed: RefCell::new(Vec::new()),
            water: Cell::new(false),
        }
    }
    fn frustum(&self) -> TerrainFrustum {
        TerrainFrustum {
            min_z: 0.0,
            max_z: self.size[1],
            edge1_origin: [-16.0, 0.0],
            edge1_dir: [0.0, 1.0],
            edge2_origin: [self.size[0] + 16.0, 0.0],
            edge2_dir: [0.0, 1.0],
            plane: [0.0, 1.0, 0.0, 0.0],
        }
    }
    fn take(&self) -> Vec<Call> {
        std::mem::take(&mut *self.calls.borrow_mut())
    }
}

impl TerrainDrawContext for Rec {
    fn zoom(&self) -> i32 {
        self.zoom.get()
    }
    fn rotation(&self) -> i32 {
        self.rotation.get()
    }
    fn draw_frustum(&self) -> TerrainFrustum {
        self.frustum()
    }
    fn view_frustum(&self) -> TerrainFrustum {
        self.frustum()
    }
    fn visible_edges(&self, e1: &mut i32, e2: &mut i32) {
        (*e1, *e2) = (2, 3);
    }
    fn set_terrain_texture(&self, _: Option<&Rc<TextureBindingRef>>, _: u32, _: i32) {}
}

impl TerrainRenderContext for Rec {
    fn set_vertex_buffer(&self, _: i32, count: u32, verts: TerrainVerts) {
        let points = match verts {
            TerrainVerts::Points(i) => POINTS.try_lock().ok().map(|p| (p.len(), p.get(i).map_or(f32::NAN, |q| q.y))),
            _ => None,
        };
        self.calls.borrow_mut().push(Call::Buffer { verts, count, points });
        self.bound.set((Some(verts), self.bound.get().1));
    }
    fn set_local_quad(&self, quad: &[ViewPoint; 4]) {
        self.quads.borrow_mut().push(quad.map(|p| p.y));
    }
    fn set_index_buffer(&self, _: u32, indices: TerrainIndices) {
        self.bound.set((self.bound.get().0, Some(indices)));
    }
    fn draw_prims_indexed(&self, _: i32, first: i32, count: i32) {
        self.calls.borrow_mut().push(Call::Draw { first, count });
        if let (Some(verts), Some(indices)) = self.bound.get() {
            self.indexed.borrow_mut().push((verts, indices, first, count));
        }
    }
    fn draw_prims(&self, _: i32, _: i32, _: u32, _: TerrainVerts) {}
    fn set_water_surface_texture(&self, _: i32, _: i32) {}
    fn enable_blend_state_flag(&self, _: bool) {}
    fn enable_depth_mask_flag(&self, _: bool) {}
    fn set_blend_func(&self, _: i32, _: i32) {}
    fn set_tex_env_mode(&self, _: i32, _: i32) {}
    fn enable_cull_face_flag(&self, _: bool) {}
    fn set_depth_func(&self, _: i32) {}
    fn enable_texture_state_flag(&self, _: bool, _: i32) {}
    fn set_tex_filtering(&self, _: i32, _: i32, _: i32) {}
    fn set_tex_wrap_modes(&self, _: i32, _: i32, _: i32) {}
    fn render_terrain_flag(&self) -> bool {
        true
    }
    fn driver(&self) -> Rc<dyn Object> {
        Rc::new(Driver)
    }
    fn depth_offset(&self) -> i32 {
        0
    }
    fn set_depth_offset(&self, _: i32) {}
    fn set_render_state(&self, _: &crate::terrain_selection_view::PackedRenderState) {}
    fn reset_model_view_transform(&self) {}
    fn water_pass(&self) -> bool {
        self.water.get()
    }
    fn render_property_bool(&self, _: u32) -> bool {
        false
    }
    fn enable_vertex_colors(&self, _: bool, _: bool) {}
    fn set_tex_transform4(&self, _: &Matrix4, _: i32) {}
    fn clear_tex_transform(&self, _: i32) {}
    fn get_model_view_matrix(&self) -> Matrix4 {
        unreachable!("the terrain and side cliff passes do not read the model view")
    }
    fn lighting_manager(&self) -> Rc<dyn LightingManagerInterface> {
        Rc::new(Lighting)
    }
}

/// The shared view state as the open city's view leaves it, and the open city's geometry: `cells` x `cells` cells
/// whose points carry their own altitudes and texture coordinates.
fn open_city(cells: u32) {
    with_view_statics(|s| {
        *s = ViewStatics::new();
        s.display_terrain_surface = true;
        s.display_water_surface = true;
        s.display_grid = false;
        s.terrain_tex_tiling_factor = 1.0;
        s.water_depth_to_color_gradient_factor = 4.0;
        s.city_edge_brightness_kludge_factor = 1.2;
        s.geom.water_color_depth_gradient_ht = 63;
        s.geom.city_edge_layer_heights = [vec![10.0; EDGE_MAP_WIDTH], vec![10.0; EDGE_MAP_WIDTH]];
    });
    texture_tuning();
    lock_points(&POINTS).clear();
    lock_points(&WATER_POINTS).clear();
    with_view_statics(|s| {
        set_terrain_size_with(s, cells, cells, || 0x0020_4080);
        s.geom.cur_zoom = 2;
        s.geom.cur_rotation = 0;
        s.geom.texture_zoom = 2;
        s.geom.texture_rotation = 0;
        s.geom.texture_spans_for_rows.resize_with(256, Vec::new);
    });
    for (i, p) in lock_points(&POINTS).iter_mut().enumerate() {
        let i = i.trunc::<u32>().to_f32_lossy();
        p.y = 100.0 + i * 0.25;
        p.u = i;
        p.v = -i;
    }
    *TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
        (0..256).map(|r| r % 3 == 0).collect();
    *K_MEAN_CITY_EDGE_LAYER_HEIGHTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = vec![3.5, 4.5];
}

/// Everything the open city's geometry is made of, printed so that any changed bit shows.
fn active_snapshot() -> String {
    let geom = with_view_statics(|s| format!("{:?}", s.geom));
    let dirty = TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    let mean = K_MEAN_CITY_EDGE_LAYER_HEIGHTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    let (points, water) = (lock_points(&POINTS).clone(), lock_points(&WATER_POINTS).clone());
    let bits = |v: &[ViewPoint]| v.iter().map(|p| [p.x, p.y, p.z, p.u, p.v].map(f32::to_bits)).collect::<Vec<_>>();
    format!("{geom}|{:?}|{:?}|{dirty:?}|{mean:?}", bits(&points), bits(&water))
}

/// A neighbouring city of `cells_x` x `cells_z` cells around `base` metres, built from its records as a render-only
/// terrain with its water, its four overlay managers and its view.
fn neighbour(cells_x: u32, cells_z: u32, base: f32, walls: EdgeWallMask, shift: [f32; 2]) -> RenderOnlyTerrainView {
    let terrain = Terrain::new_render_only(records(cells_x, cells_z, base));
    let water = terrain.surface_water.borrow().clone().expect("a render-only terrain has its water");
    let overlays =
        std::array::from_fn(|_| OverlayManager::new_render_only(cells_x.cast_signed(), cells_z.cast_signed()));
    TerrainView3D::new_render_only(terrain, water, overlays, walls, shift)
}

/// Behaviour: while a scope is open the view works on the scope's geometry (a different size, its own points), and
/// when the scope ends the open city's geometry and its four static vectors are back bit for bit; the scope's
/// geometry keeps what was built in it.
/// Why: the neighbours are drawn with the open city's code between two of its frames; the open city's state must be
/// exactly what it was, or its next frame (and a deterministic run) would differ.
#[test]
fn geometry_scope_restores_active_bit_exact() {
    open_city(8);
    let before = active_snapshot();
    let mut other = TerrainGeometry::new();
    {
        let _scope = TerrainGeometryScope::enter(&mut other);
        assert!(TerrainGeometryScope::is_open());
        with_view_statics(|s| set_terrain_size_with(s, 3, 5, || 0x0011_2233));
        assert_eq!(with_view_statics(|s| (s.geom.size.cell_count_x, s.geom.size.cell_count_z)), (3, 5));
        assert_eq!(lock_points(&POINTS).len(), 4 * 6);
        lock_points(&POINTS)[0].y = 99.0;
        TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    }
    assert!(!TerrainGeometryScope::is_open());
    assert_eq!(active_snapshot(), before);
    assert_eq!((other.size.cell_count_x, other.size.cell_count_z), (3, 5));
    assert_eq!(other.points.len(), 4 * 6);
    assert_eq!(other.points[0].y.to_bits(), 99.0f32.to_bits());
    assert!(other.tex_span_dirty.is_empty());
}

/// Behaviour: a panic while a scope is open still puts the open city's geometry back, bit for bit.
/// Why: a failing neighbour draw must not leave the open city drawing a neighbour's mesh.
#[test]
fn scope_restores_on_panic() {
    open_city(8);
    let before = active_snapshot();
    let mut other = TerrainGeometry::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _scope = TerrainGeometryScope::enter(&mut other);
        with_view_statics(|s| set_terrain_size_with(s, 2, 2, || 0));
        panic!("a neighbour draw failed");
    }));
    assert!(result.is_err());
    assert!(!TerrainGeometryScope::is_open());
    assert_eq!(active_snapshot(), before);
}

/// Behaviour: debug builds refuse a scope inside a scope, and the refused one changes nothing.
/// Why: a render-only terrain is drawn from the open city's state only; nesting would park a neighbour's geometry
/// in place of the open city's.
#[cfg(debug_assertions)]
#[test]
fn scopes_do_not_nest() {
    open_city(4);
    let (mut first, mut second) = (TerrainGeometry::new(), TerrainGeometry::new());
    let _scope = TerrainGeometryScope::enter(&mut first);
    let nested = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drop(TerrainGeometryScope::enter(&mut second));
    }));
    assert!(nested.is_err());
    assert!(TerrainGeometryScope::is_open());
}

/// Behaviour: two render-only views drawn one after the other each hand the driver their own points (their own
/// vertex count and altitudes), and the open city's geometry is the same afterwards.
/// Why: the vertex buffers point into `sPoints`; each terrain must be drawn from its own mesh.
#[test]
fn two_geometries_draw_their_own_points() {
    open_city(8);
    let before = active_snapshot();
    let mut a = neighbour(8, 8, 300.0, EdgeWallMask::ALL, [128.0, 0.0]);
    let mut b = neighbour(12, 12, 600.0, EdgeWallMask::ALL, [0.0, 128.0]);
    let points = |view: &mut RenderOnlyTerrainView, cells: u32| {
        let dc = Rec::new([cells.to_f32_lossy() * 16.0; 2]);
        assert!(view.draw_in_scope(&dc));
        dc.take()
            .into_iter()
            .filter_map(|c| match c {
                Call::Buffer { points, .. } => points,
                Call::Draw { .. } => None,
            })
            .collect::<Vec<_>>()
    };
    let (drawn_a, drawn_b) = (points(&mut a, 8), points(&mut b, 12));
    assert!(!drawn_a.is_empty() && !drawn_b.is_empty(), "both terrains drew their surface");
    assert!(drawn_a.iter().all(|&(n, y)| n == 9 * 9 && (280.0..320.0).contains(&y)), "{drawn_a:?}");
    assert!(drawn_b.iter().all(|&(n, y)| n == 13 * 13 && (580.0..630.0).contains(&y)), "{drawn_b:?}");
    assert_eq!(active_snapshot(), before);
}

/// The columns (of 6 indices) of the strips drawn from vertex buffers that `pick` selects.
fn columns(calls: &[Call], pick: impl Fn(TerrainVerts) -> bool) -> BTreeSet<i32> {
    let mut on = false;
    let mut out = BTreeSet::new();
    for call in calls {
        match *call {
            Call::Buffer { verts, .. } => on = pick(verts),
            Call::Draw { first, count } if on => out.extend(first / 6..(first + count) / 6),
            Call::Draw { .. } => {}
        }
    }
    out
}

/// The cliff and water box draws of a neighbour 192 x 4 cells (three wall segments along X) around `base` metres,
/// with the south and east edges visible.
fn edge_draws(base: f32, walls: EdgeWallMask) -> Vec<Call> {
    let mut view = neighbour(192, 4, base, walls, [0.0; 2]);
    let dc = Rec::new([192.0 * 16.0, 4.0 * 16.0]);
    view.with_scope(|v| {
        v.visible_edge1 = 0;
        v.visible_edge2 = 1;
        v.draw_side_cliffs(&dc);
        v.draw_water_box(&dc);
    });
    dc.take()
}

/// The two kinds of edge wall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wall {
    Cliffs,
    WaterBox,
}

/// Selects the vertex buffers of one kind of wall on one side.
fn wall(kind: Wall, side: usize) -> impl Fn(TerrainVerts) -> bool {
    move |v| match kind {
        Wall::Cliffs => matches!(v, TerrainVerts::BorderPoints { side: s, .. } if s == side),
        Wall::WaterBox => matches!(v, TerrainVerts::WaterBoxPoints(s) if s == side),
    }
}

/// Behaviour: with the horizon on, a segment whose wall bit is off loses exactly its columns of the side cliffs
/// (a dry neighbour) and of the water box (a submerged one) on that side; every other side draws as with every wall
/// on, and no wall at all draws nothing. The border heights stay the terrain's own whatever the mask.
/// Why: where two cities of the region meet, the brown cross-section between them would show through the seam; the
/// walls stay on the region's outer border. Heights are never bent to hide a wall.
#[test]
fn edge_wall_mask_controls_cliffs_and_water_box() {
    let _horizon = crate::horizon_rules::test_lock::horizon_on();
    let _live = framework::clock::deterministic_on_this_thread(false);
    open_city(8);
    let gap = EdgeWallMask::ALL.with_segment(0, 1, false);
    for (base, kind) in [(300.0, Wall::Cliffs), (-140.0, Wall::WaterBox)] {
        let all = edge_draws(base, EdgeWallMask::ALL);
        let masked = edge_draws(base, gap);
        let full = columns(&all, wall(kind, 0));
        assert!(full.range(64..128).count() == 64, "the whole middle segment is walled with every bit on");
        let expected: BTreeSet<i32> = full.iter().copied().filter(|c| !(64..128).contains(c)).collect();
        assert_eq!(columns(&masked, wall(kind, 0)), expected);
        for side in 1..4 {
            for kind in [Wall::Cliffs, Wall::WaterBox] {
                assert_eq!(columns(&masked, wall(kind, side)), columns(&all, wall(kind, side)));
            }
        }
        let none = edge_draws(base, EdgeWallMask::NONE);
        assert!(!none.iter().any(|c| matches!(c, Call::Draw { .. })), "no wall draws nothing");
    }
    let records = records(192, 4, 300.0);
    let view = neighbour(192, 4, 300.0, gap, [0.0; 2]);
    for col in 0..=192usize {
        let altitude = records.altitudes[4 * 193 + col];
        assert_eq!(view.geometry().border_points[0][0][col].y.to_bits(), altitude.to_bits());
    }
}

/// A wall point: its position and colour.
type WallPoint = ([f32; 3], [u8; 4]);

/// The points of one wall's vertex buffer in `g` (the upper line, then the lower one), with the wall's kind, side
/// and layer; `None` for any other buffer.
fn wall_points(g: &TerrainGeometry, verts: TerrainVerts) -> Option<(Wall, usize, usize, Vec<WallPoint>)> {
    match verts {
        TerrainVerts::BorderPoints { side, layer } => {
            let points = g.border_points[side][layer].iter().map(|p| ([p.x, p.y, p.z], p.color)).collect();
            Some((Wall::Cliffs, side, layer, points))
        }
        TerrainVerts::WaterBoxPoints(side) => Some((
            Wall::WaterBox,
            side,
            0,
            g.water_box_points[side].iter().map(|p| ([p.x, p.y, p.z], p.color)).collect(),
        )),
        _ => None,
    }
}

/// The index list a wall draw reads in `g`.
fn wall_indices(g: &TerrainGeometry, indices: TerrainIndices) -> &[u16] {
    match indices {
        TerrainIndices::Triangles => &g.indices.triangle_indices,
        TerrainIndices::ZSideTriangles => &g.indices.z_side_triangle_indices,
        other => panic!("a wall draws with {other:?}"),
    }
}

/// The area of the triangle `a b c`.
fn triangle_area(a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
    let cross = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    0.5 * (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt()
}

/// One wall draw: which wall and the columns it covers.
struct WallRun {
    kind: Wall,
    side: usize,
    layer: usize,
    columns: std::ops::Range<i32>,
}

/// Installs the water depth gradients the game loads (one column, darker with depth, never black), which the water
/// box and the water surface take their colours from.
fn install_water_gradients() {
    use graphic::buffer::BufferInterface as _;
    use graphic::color_type::{BufferColorType, ct};
    let gradient = graphic::buffer::PixelBuffer::new();
    assert!(gradient.init(1, 64, BufferColorType::of(ct::XRGB8888)));
    for y in 0..64 {
        gradient.set_pixel(0, y, 0x0040_80d0 - y * 0x0000_0102);
    }
    with_view_statics(|s| {
        s.water_color_depth_gradient = Some(Rc::clone(&gradient) as Rc<dyn graphic::buffer::BufferInterface>);
        s.water_box_gradient = Some(gradient);
    });
}

/// Draws a neighbour of `cells` cells around `base` metres with `walls` and the step cells `steps` installed, the
/// way the region scene draws it, and checks every wall column drawn: its six indices are the two triangles of the
/// quad between that column's own two upper and two lower points, every vertex is finite and lit (not black), and
/// the quad has an area. Answers the wall runs drawn.
fn checked_wall_runs(cells: [u32; 2], base: f32, walls: EdgeWallMask, steps: &[Vec<u64>; 4]) -> Vec<WallRun> {
    let mut view = neighbour(cells[0], cells[1], base, walls, [0.0; 2]);
    view.with_scope(|_| with_view_statics(|s| s.geom.step_walls.clone_from(steps)));
    let dc = Rec::new(cells.map(|c| c.to_f32_lossy() * 16.0));
    assert!(view.draw_in_scope(&dc), "the terrain pass");
    dc.water.set(true);
    assert!(view.draw_in_scope(&dc), "the water pass");
    let g = view.geometry();
    let mut runs = Vec::new();
    for (verts, indices, first, count) in dc.indexed.take() {
        let Some((kind, side, layer, points)) = wall_points(g, verts) else { continue };
        let what = format!("{cells:?} at {base}: {kind:?} side {side} layer {layer}, indices {first}+{count}");
        assert!(count > 0 && first % 6 == 0 && count % 6 == 0, "{what}: whole columns");
        let n = (if side & 1 == 0 { g.size.vertex_count_x } else { g.size.vertex_count_z }).cast_signed();
        assert_eq!(points.len(), 2 * n.wrap::<usize>(), "{what}: two lines of the side's points");
        let columns = first / 6..(first + count) / 6;
        assert!(columns.end < n, "{what}: inside the side's {} cells", n - 1);
        let list = wall_indices(g, indices);
        assert!((first + count).wrap::<usize>() <= list.len(), "{what}: the index list holds the draw");
        for column in columns.clone() {
            let quad = &list[(column * 6).wrap::<usize>()..(column * 6 + 6).wrap::<usize>()];
            let corners: BTreeSet<i32> = quad.iter().map(|&i| i32::from(i)).collect();
            assert_eq!(
                corners,
                BTreeSet::from([column, column + 1, n + column, n + column + 1]),
                "{what}: column {column} joins its own upper and lower points"
            );
            let mut area = 0.0;
            for triangle in quad.chunks(3) {
                let v = triangle.iter().map(|&i| points[usize::from(i)]).collect::<Vec<_>>();
                for (p, c) in &v {
                    assert!(p.iter().all(|x| x.is_finite()), "{what}: column {column} has a point at {p:?}");
                    assert_ne!(c[..3], [0, 0, 0], "{what}: column {column} has a black point at {p:?}");
                }
                area += triangle_area(v[0].0, v[1].0, v[2].0);
            }
            assert!(area > 0.0, "{what}: column {column} covers no area");
        }
        runs.push(WallRun { kind, side, layer, columns });
    }
    runs
}

/// Behaviour: with the horizon on and a partial wall mask (open segments and step cells) on cities that are not
/// square, every wall column drawn on every side is the quad between its own two upper and two lower points, with
/// finite, lit vertices and an area; the columns drawn are exactly the walled ones among those drawn with every
/// wall on, and a run of them stops only where the wall or the original's strip stops.
/// Why: the walls along Z hold as many points as the city has cells along Z; an index list laid out for the walls
/// along X joins points of other columns (or reads past the list) once the two counts differ, and draws dark
/// slivers between the walled segments.
#[test]
fn partial_wall_mask_draws_whole_lit_quads() {
    let _horizon = crate::horizon_rules::test_lock::horizon_on();
    let _live = framework::clock::deterministic_on_this_thread(false);
    open_city(8);
    install_water_gradients();
    let walls = EdgeWallMask::ALL.with_segment(0, 1, false).with_segment(2, 0, false).with_segment(3, 0, false);
    let mut steps: [Vec<u64>; 4] = Default::default();
    steps[2] = vec![0b111 << 5];
    steps[3] = vec![0b1111 << 10];
    for cells in [[128, 64], [64, 128]] {
        for (base, main) in [(300.0, Wall::Cliffs), (-140.0, Wall::WaterBox)] {
            let all = checked_wall_runs(cells, base, EdgeWallMask::ALL, &Default::default());
            let partial = checked_wall_runs(cells, base, walls, &steps);
            for kind in [Wall::Cliffs, Wall::WaterBox] {
                let mut odd_side_drawn = false;
                for (side, layer) in (0..4).flat_map(|side| (0..3).map(move |layer| (side, layer))) {
                    let pick = |runs: &[WallRun]| {
                        runs.iter()
                            .filter(|r| r.kind == kind && r.side == side && r.layer == layer)
                            .map(|r| r.columns.clone())
                            .collect::<Vec<_>>()
                    };
                    let walled = |c: i32| {
                        walls.segments[side] & (1u64 << (c / EdgeWallMask::SEGMENT_CELLS)) != 0
                            || (kind == Wall::Cliffs && terrain_geometry::cell_bit(&steps[side], c))
                    };
                    let (full_runs, runs) = (pick(&all), pick(&partial));
                    let full: BTreeSet<i32> = full_runs.iter().cloned().flatten().collect();
                    let drawn: BTreeSet<i32> = runs.iter().cloned().flatten().collect();
                    let what = format!("{cells:?} at {base}: {kind:?} side {side} layer {layer}");
                    assert_eq!(drawn, full.iter().copied().filter(|&c| walled(c)).collect(), "{what}");
                    assert_eq!(drawn.len(), runs.iter().map(ExactSizeIterator::len).sum::<usize>(), "{what}: twice");
                    for run in &runs {
                        let starts = full_runs.iter().any(|r| r.start == run.start) || !walled(run.start - 1);
                        let ends = full_runs.iter().any(|r| r.end == run.end) || !walled(run.end);
                        assert!(starts && ends, "{what}: the run {run:?} stops where the wall goes on");
                    }
                    odd_side_drawn |= side & 1 == 1 && !runs.is_empty();
                }
                assert!(odd_side_drawn || kind != main, "{cells:?} at {base}: {kind:?} draws a wall along Z");
            }
        }
    }
}

/// Behaviour: while a thumbnail or saved image is drawn, and in a deterministic run, every wall is drawn whatever
/// the mask: the calls are the ones with every wall on.
/// Why: those images and runs must look as the original game's, which walls every edge.
#[test]
fn wall_mask_ignored_in_thumbnail_scope() {
    let _horizon = crate::horizon_rules::test_lock::horizon_on();
    let _live = framework::clock::deterministic_on_this_thread(false);
    open_city(8);
    for base in [300.0, -140.0] {
        let all = edge_draws(base, EdgeWallMask::ALL);
        assert!(all.iter().any(|c| matches!(c, Call::Draw { .. })));
        {
            let _thumbnail = framework::extension::render_scope::ThumbnailScope::enter();
            assert_eq!(edge_draws(base, EdgeWallMask::NONE), all);
        }
        {
            let _readback = framework::extension::render_scope::ReadbackScope::enter();
            assert_eq!(edge_draws(base, EdgeWallMask::NONE), all);
        }
        let _deterministic = framework::clock::deterministic_on_this_thread(true);
        assert_eq!(edge_draws(base, EdgeWallMask::NONE), edge_draws(base, EdgeWallMask::ALL));
    }
}

/// The texture coordinates (bits) of every terrain and water point.
fn uv_bits(points: &[ViewPoint]) -> Vec<[u32; 2]> {
    points.iter().map(|p| [p.u.to_bits(), p.v.to_bits()]).collect()
}

/// Behaviour: in every rotation, a neighbour placed at the open city's east, west or south edge gets on its shared
/// edge the very texture coordinates the open city has on its side, and the open city keeps the original mapping.
/// Why: the ground texture tiles across the whole region, so a neighbour's texture must run on from the open city's
/// without a seam.
#[test]
fn uv_shift_continues_active_mapping() {
    open_city(8);
    let dc = Rec::new([128.0, 128.0]);
    dc.zoom.set(3);
    let scale = K_TEXTURE_SCALE[3];
    for rotation in 0..4 {
        dc.rotation.set(rotation);
        with_view_statics(|s| {
            s.geom.cur_zoom = 3;
            s.geom.texture_zoom = -1;
            assign_terrain_and_water_texture_coordinates(s, &dc);
        });
        let active = lock_points(&POINTS).clone();
        for p in &active {
            let (u, v) = match rotation {
                0 => (p.x * scale, p.z * scale),
                1 => (p.z * scale, (128.0 - p.x) * scale),
                2 => ((128.0 - p.x) * scale, (128.0 - p.z) * scale),
                _ => ((128.0 - p.z) * scale, p.x * scale),
            };
            assert_eq!([p.u.to_bits(), p.v.to_bits()], [u.to_bits(), v.to_bits()], "the open city maps as before");
        }
        let placed = |cells: [u32; 2], shift: [f32; 2]| {
            let mut geom = TerrainGeometry::new();
            geom.uv_shift = shift;
            geom.uv_frame_size = Some([128.0, 128.0]);
            {
                let _scope = TerrainGeometryScope::enter(&mut geom);
                with_view_statics(|s| {
                    set_terrain_size_with(s, cells[0], cells[1], || 0);
                    s.geom.cur_zoom = 3;
                    s.geom.texture_zoom = -1;
                    assign_terrain_and_water_texture_coordinates(s, &dc);
                });
            }
            geom
        };
        let east = placed([4, 8], [128.0, 0.0]);
        let west = placed([4, 8], [-64.0, 0.0]);
        let south = placed([8, 4], [0.0, 128.0]);
        for row in 0..=8usize {
            let open_east = uv_bits(&active[row * 9 + 8..=row * 9 + 8]);
            let open_west = uv_bits(&active[row * 9..=row * 9]);
            assert_eq!(uv_bits(&east.points[row * 5..=row * 5]), open_east, "east, rotation {rotation}");
            assert_eq!(uv_bits(&east.water_points[row * 5..=row * 5]), open_east);
            assert_eq!(uv_bits(&west.points[row * 5 + 4..=row * 5 + 4]), open_west, "west, rotation {rotation}");
        }
        assert_eq!(uv_bits(&south.points[..9]), uv_bits(&active[8 * 9..]), "south, rotation {rotation}");
    }
}

/// Behaviour: building and drawing a render-only view, and dropping it, leaves the game as it was: the open city's
/// geometry, the shared view state, the shared random generator and the overlay draw list are unchanged; the view
/// holds no city, selection, ripple or COM object, is not initialised, and its overlay managers are not published.
/// Why: the neighbours are scenery; the open city's game, saves and deterministic runs must not see them.
#[test]
fn render_only_view_is_invisible_to_the_game() {
    open_city(8);
    let shared = || {
        with_view_statics(|s| {
            format!(
                "{} {:?} {} {} {:?} {:?}",
                s.cur_terrain_type,
                s.terrain_textures_loaded,
                s.inited,
                s.display_grid,
                s.water_glare_mask.as_ref().map(Rc::as_ptr),
                s.water_glare_mask_buf
            )
        })
    };
    let overlays_to_draw = || crate::thread_state::THREAD_STATE.with(|t| t.s_overlays_to_draw.borrow().clone());
    let (geometry, state, rand, drawn) =
        (active_snapshot(), shared(), crate::terrain::with_s_rand(|r| r.raw_state()), overlays_to_draw());
    {
        let mut view = neighbour(8, 8, 300.0, EdgeWallMask::ALL.with_side(3, false), [128.0, 0.0]);
        assert!(view.draw_in_scope(&Rec::new([128.0; 2])));
        view.with_scope(|v| {
            assert!(!v.is_initialized);
            assert!(v.city.is_none() && v.zone_manager.is_none() && v.lot_manager.is_none());
            assert!(v.selected_area.is_none() && v.water_ripple.is_none() && v.grid_texture.is_none());
            assert!(v.com.upgrade().is_none());
            v.draw_water_box(&Rec::new([128.0; 2]));
        });
        for slot in 0..4 {
            let m = view.overlay_manager(slot).expect("four overlay managers");
            assert!(OverlayManager::concrete(&(m as Rc<dyn OverlayManagerInterface>)).is_none());
        }
        assert_eq!(active_snapshot(), geometry);
    }
    assert_eq!(active_snapshot(), geometry);
    assert_eq!(shared(), state);
    assert_eq!(crate::terrain::with_s_rand(|r| r.raw_state()), rand);
    assert_eq!(overlays_to_draw(), drawn);
}

/// Behaviour (T4.6): a lot texture of a neighbouring city, drawn through that city's own terrain view while its
/// geometry is installed, drapes over the neighbour's mesh: the textured quad's corners carry the neighbour's
/// altitudes. The view's face is published nowhere, and the open city's geometry is back bit for bit afterwards.
/// Why: a neighbour's lot textures must lie on the neighbour's ground, never float at the open city's heights or
/// reach the open city's terrain view.
#[test]
fn lot_textures_drape_on_tile_mesh() {
    open_city(8);
    let before = active_snapshot();
    let mut tile = neighbour(8, 8, 300.0, EdgeWallMask::ALL, [128.0, 0.0]);
    assert!(TerrainView3DCom::concrete(&tile.face()).is_none(), "the tile's face is published nowhere");
    let view = tile.face_view();
    let dc = Rec::new([128.0; 2]);
    let uv = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
    tile.with_geometry(|| view.borrow().draw_textured_terrain_quad(&dc, 2, 3, &uv, 1.0, true));
    let quads = dc.quads.borrow().clone();
    assert_eq!(quads.len(), 1, "one textured quad");
    assert!(quads[0].iter().all(|y| (280.0..320.0).contains(y)), "the quad lies on the tile's ground: {quads:?}");
    assert_eq!(active_snapshot(), before);
}

/// A city's size of `cells` cells of 16 metres along each axis.
fn sized(cells: u32) -> TerrainSize {
    let metres = 16.0 * f32::from(u16::try_from(cells).unwrap());
    let vertices = cells + 1;
    TerrainSize {
        city_size_x: metres,
        city_size_z: metres,
        cell_count_x: cells,
        cell_count_z: cells,
        vertex_count_x: vertices,
        vertex_count_z: vertices,
        num_vertices: vertices * vertices,
    }
}

/// Behaviour: the open city reads the water glare mask at its own vertex, on its own grid, as before. A
/// neighbouring city reads it at the open city's vertex on the same world point, on the open city's grid, held at
/// the open city's edges: its seam vertices read exactly the open city's edge vertices, and its vertices beyond
/// the seam keep the edge's value.
/// Why: the mask is spread over each city's own grid, so a neighbour restarted it from its own corner and its water
/// was glared differently from the open city's right at the seam, a hard step in the water's brightness.
#[test]
fn neighbour_water_glare_runs_on_across_the_seam() {
    let open = sized(256);
    let own = |x, z| glare_spot(&open, [0.0; 2], None, x, z);
    for (x, z) in [(0, 0), (256, 17), (30, 256)] {
        assert_eq!(own(x, z), GlareSpot { vertex: [x, z], cells: [256, 256], vertices: [257, 257] });
    }
    let frame = Some([4096.0; 2]);
    // A large city to the east, sharing the whole east edge.
    let east = |x, z| glare_spot(&open, [4096.0, 0.0], frame, x, z);
    for z in 0..=256 {
        assert_eq!(east(0, z), own(256, z), "east seam vertex {z}");
        assert_eq!(east(40, z), own(256, z), "held at the open city's east edge");
    }
    // A small city to the west, half a large city down the west edge.
    let small = sized(64);
    let west = |x, z| glare_spot(&small, [-1024.0, 2048.0], frame, x, z);
    for z in 0..=64 {
        assert_eq!(west(64, z), own(0, z + 128), "west seam vertex {z}");
        assert_eq!(west(3, z), own(0, z + 128), "held at the open city's west edge");
    }
    // A small city off the south-east corner, touching it at one vertex.
    let corner = glare_spot(&small, [4096.0, 4096.0], frame, 0, 0);
    assert_eq!(corner, own(256, 256), "the corner vertex");
    assert_eq!(glare_spot(&small, [4096.0, 4096.0], frame, 64, 64), own(256, 256), "held at the corner");
}
