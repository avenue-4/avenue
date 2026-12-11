//! The zoom-change cost of the terrain view on a large (256 x 256 cell) city: the first frame after a zoom change, against a steady frame at the same zoom. Posting the zoom change only marks the view rows dirty; the next terrain draw sees the new zoom and runs the zoom-change pass, which relights the whole city, recolours the whole water surface, and reassigns the u/v of every point.
//! A fingerprint of everything the frames write (sPoints, sWaterPoints, the border points, every draw call) pins the output, so a speed-up that changes one byte fails here.
//! Run: `cargo test --release -p av-terrain zoom_bench -- --ignored --nocapture --test-threads=1`
//! (ignored by default: it owns the process-wide sPoints/sWaterPoints for a 66049-vertex city).
use super::*;
use std::hash::Hasher;
use std::time::{Duration, Instant};

/// A lighting manager that answers one fixed colour for every vertex.
pub(super) struct Lighting;
impl Object for Lighting {}
impl av_iface::FakeLightingManagerInterface for Lighting {
    fn get_color_vector(&self, _: &Vector3) -> Vector3 {
        Vector3::new(0.8, 0.7, 0.6)
    }
}

/// Large tile: 256 x 256 cells.
const CELLS: u32 = 256;
const VX: u32 = CELLS + 1;

/// A deterministic hash of everything the draw calls receive.
#[derive(Default)]
pub(super) struct Dc {
    pub(super) zoom: Cell<i32>,
    hash: RefCell<std::collections::hash_map::DefaultHasher>,
    pub(super) calls: Cell<u64>,
    /// Off in the timed runs (the hashing would be part of the timing).
    hashing: bool,
}
impl Dc {
    fn feed(&self, tag: u8, vals: &[i64]) {
        if !self.hashing {
            return;
        }
        let mut h = self.hash.borrow_mut();
        h.write_u8(tag);
        for v in vals {
            h.write_i64(*v);
        }
        self.calls.set(self.calls.get() + 1);
    }
    /// The whole city, seen from above (the far zooms show all of a large tile).
    fn frustum() -> TerrainFrustum {
        let city = CELLS.to_f32_lossy() * 16.0;
        TerrainFrustum {
            min_z: 0.0,
            max_z: city,
            edge1_origin: [-16.0, 0.0],
            edge1_dir: [0.0, 1.0],
            edge2_origin: [city + 16.0, 0.0],
            edge2_dir: [0.0, 1.0],
            plane: [0.0, 1.0, 0.0, 0.0],
        }
    }
}
fn verts_key(v: TerrainVerts) -> i64 {
    match v {
        TerrainVerts::Points(i) => i.wrap::<i64>(),
        TerrainVerts::WaterPoints(i) => 1_000_000 + i.wrap::<i64>(),
        TerrainVerts::BorderPoints { side, layer } => 2_000_000 + (side * 4 + layer).wrap::<i64>(),
        other => 3_000_000 + format!("{other:?}").len().wrap::<i64>(),
    }
}
impl TerrainDrawContext for Dc {
    fn zoom(&self) -> i32 {
        self.zoom.get()
    }
    fn rotation(&self) -> i32 {
        0
    }
    fn draw_frustum(&self) -> TerrainFrustum {
        Self::frustum()
    }
    fn view_frustum(&self) -> TerrainFrustum {
        Self::frustum()
    }
    fn visible_edges(&self, e1: &mut i32, e2: &mut i32) {
        (*e1, *e2) = (2, 3);
    }
    fn set_terrain_texture(&self, b: Option<&Rc<TextureBindingRef>>, frame: u32, stage: i32) {
        self.feed(1, &[i64::from(b.is_some()), i64::from(frame), i64::from(stage)]);
    }
}
impl TerrainRenderContext for Dc {
    fn set_vertex_buffer(&self, f: i32, n: u32, v: TerrainVerts) {
        self.feed(2, &[i64::from(f), i64::from(n), verts_key(v)]);
    }
    fn set_local_quad(&self, _: &[ViewPoint; 4]) {
        unreachable!()
    }
    fn set_index_buffer(&self, n: u32, i: TerrainIndices) {
        let k = match i {
            TerrainIndices::AllTriangles(o) => o.wrap::<i64>(),
            other => -(format!("{other:?}").len().wrap::<i64>()),
        };
        self.feed(3, &[i64::from(n), k]);
    }
    fn draw_prims_indexed(&self, p: i32, a: i32, b: i32) {
        // What the driver would read: the colour/alpha bytes of the points the call covers are in
        // the fingerprint of sPoints taken at the end; the call itself is hashed here.
        self.feed(4, &[i64::from(p), i64::from(a), i64::from(b)]);
    }
    fn draw_prims(&self, p: i32, f: i32, n: u32, v: TerrainVerts) {
        self.feed(5, &[i64::from(p), i64::from(f), i64::from(n), verts_key(v)]);
    }
    fn set_water_surface_texture(&self, z: i32, s: i32) {
        self.feed(6, &[i64::from(z), i64::from(s)]);
    }
    fn enable_blend_state_flag(&self, on: bool) {
        self.feed(7, &[i64::from(on)]);
    }
    fn enable_depth_mask_flag(&self, on: bool) {
        self.feed(8, &[i64::from(on)]);
    }
    fn set_blend_func(&self, a: i32, b: i32) {
        self.feed(9, &[i64::from(a), i64::from(b)]);
    }
    fn set_tex_env_mode(&self, a: i32, b: i32) {
        self.feed(10, &[i64::from(a), i64::from(b)]);
    }
    fn enable_cull_face_flag(&self, on: bool) {
        self.feed(11, &[i64::from(on)]);
    }
    fn set_depth_func(&self, f: i32) {
        self.feed(12, &[i64::from(f)]);
    }
    fn enable_texture_state_flag(&self, on: bool, s: i32) {
        self.feed(13, &[i64::from(on), i64::from(s)]);
    }
    fn set_tex_filtering(&self, a: i32, b: i32, s: i32) {
        self.feed(14, &[i64::from(a), i64::from(b), i64::from(s)]);
    }
    fn set_tex_wrap_modes(&self, a: i32, b: i32, s: i32) {
        self.feed(15, &[i64::from(a), i64::from(b), i64::from(s)]);
    }
    fn render_terrain_flag(&self) -> bool {
        true
    }
    fn driver(&self) -> Rc<dyn Object> {
        unreachable!()
    }
    fn depth_offset(&self) -> i32 {
        0
    }
    fn set_depth_offset(&self, v: i32) {
        self.feed(16, &[i64::from(v)]);
    }
    fn set_render_state(&self, _: &crate::terrain_selection_view::PackedRenderState) {
        unreachable!()
    }
    fn reset_model_view_transform(&self) {
        unreachable!()
    }
    fn water_pass(&self) -> bool {
        unreachable!()
    }
    fn render_property_bool(&self, _: u32) -> bool {
        false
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
    fn lighting_manager(&self) -> Rc<dyn LightingManagerInterface> {
        Rc::new(Lighting)
    }
}

/// The terrain's 36-byte vertex records, read through a `RefCell` as the real one is.
pub(super) struct Terr {
    recs: RefCell<Vec<[u8; 36]>>,
}
impl Terr {
    /// Rolling hills, 1..=3 texture layers whose ids and alphas change across the city.
    fn new() -> Self {
        let mut recs = vec![[0u8; 36]; (VX * VX) as usize];
        for (i, r) in recs.iter_mut().enumerate() {
            let (x, z) = ((i.trunc::<u32>() % VX), (i.trunc::<u32>() / VX));
            let alt = 40.0f32 + 30.0 * ((x.to_f32_lossy()) * 0.07).sin() * ((z.to_f32_lossy()) * 0.05).cos();
            r[0..4].copy_from_slice(&alt.to_le_bytes());
            for k in 0..6 {
                r[0x10 + k] = ((x * 7 + z * 3 + k.trunc::<u32>() * 31) & 0xff) as u8;
            }
            let layers = 1 + (x / 23 + z / 17) % 3;
            for layer in 0..3u32 {
                let tex: u16 = if layer < layers { (1 + (x / 40 + z / 33 + layer * 3) % 8).trunc::<u16>() } else { 0 };
                let o = 0x16 + layer as usize * 4;
                r[o..o + 2].copy_from_slice(&tex.to_le_bytes());
                r[o + 2] = ((x * 11 + z * 5 + layer * 77) & 0xff) as u8;
            }
        }
        Self { recs: RefCell::new(recs) }
    }
}
impl TerrainViewTerrain for Terr {
    fn vertex_texture(&self, v: i64, layer: usize) -> u16 {
        let r = self.recs.borrow()[v.wrap::<usize>()];
        u16::from_le_bytes([r[0x16 + layer * 4], r[0x17 + layer * 4]])
    }
    fn do_lighting(&self, _: &GridRect<i32>) {
        // Each row is handed to the lighting manager in av_render (`GetTerrainVertexColors`); that cost is not this crate's.
    }
    fn sea_level(&self) -> f32 {
        20.0
    }
    fn vertex_altitude(&self, v: i64) -> f32 {
        let r = self.recs.borrow()[v.wrap::<usize>()];
        f32::from_le_bytes([r[0], r[1], r[2], r[3]])
    }
    fn vertex_flags(&self, _: i64) -> u16 {
        0
    }
    fn vertex_texture_alpha(&self, v: i64, layer: usize) -> u8 {
        self.recs.borrow()[v.wrap::<usize>()][0x18 + layer * 4]
    }
    fn set_vertex_flags(&self, _: i64, _: u16) {
        unreachable!()
    }
    fn redisplay_terrain(&self, _: bool, _: bool, _: &GridRect<i32>, _: u32) {
        unreachable!()
    }
}
impl TerrainRenderTerrain for Terr {
    fn vertex_record(&self, v: i64) -> [u8; 36] {
        self.recs.borrow()[v.wrap::<usize>()]
    }
    fn is_triangulation_flipped(&self, _: u32, _: u32) -> bool {
        false
    }
    fn terrain_type(&self) -> i32 {
        0
    }
    fn water_surface_display_state(&self) -> bool {
        true
    }
    fn min_height(&self) -> f32 {
        10.0
    }
    fn max_height(&self) -> f32 {
        70.0
    }
    fn is_whole_cell_hidden(&self, _: u32, _: u32) -> bool {
        false
    }
    fn cell_count_x(&self) -> u32 {
        CELLS
    }
    fn cell_count_z(&self) -> u32 {
        CELLS
    }
    fn as_terrain(&self) -> Rc<dyn TerrainInterface> {
        unreachable!()
    }
}

/// sSurfaceWater's depths: a lake in one corner.
pub(super) struct Water(Vec<f32>);
impl TerrainViewWater for Water {
    fn water_depth(&self, v: i64) -> f32 {
        self.0[v.wrap::<usize>()]
    }
}

/// The driver's vertex buffer extension (VertBufExtn's spExtn): accepts everything; with
/// `.1` on, hashes what it receives.
pub(super) struct Extn(Cell<u64>, bool);
impl crate::vert_buf_extn::VertexBufferExtension for Extn {
    fn gen_buffer(&self, _: i32) -> i32 {
        1
    }
    fn buffer_kind(&self, _: i32) -> i32 {
        11
    }
    fn capacity(&self, _: i32) -> u32 {
        VX * 4
    }
    fn lock(&self, _: i32, _: i32, _: i32) -> bool {
        true
    }
    fn unlock(&self, _: i32, vertex_bytes: &[u8]) {
        if !self.1 {
            return;
        }
        // The vertices the extension receives are part of the output.
        let mut h = std::collections::hash_map::DefaultHasher::new();
        h.write(vertex_bytes);
        self.0.set(self.0.get().wrapping_mul(31).wrapping_add(h.finish()));
    }
    fn draw_indexed(&self, _: i32, first: i32, count: i32, indices: &[u16], base: i32, bytes: i32) {
        if !self.1 {
            return;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        h.write_i32(first);
        h.write_i32(count);
        h.write_i32(base);
        h.write_i32(bytes);
        for i in &indices[..count.max(0).wrap::<usize>()] {
            h.write_u16(*i);
        }
        self.0.set(self.0.get().wrapping_mul(31).wrapping_add(h.finish()));
    }
}

/// The view of a large city at `zoom`, its statics, sPoints and sWaterPoints filled as
/// `ObtainHeightFieldInfo`/`ObtainWaterSurfaceInfo` would.
pub(super) fn setup(zoom: i32, vbe: bool, hashing: bool) -> (TerrainView3D, Rc<Terr>, Dc, Rc<Extn>) {
    let terr = Rc::new(Terr::new());
    with_view_statics(|s| {
        *s = ViewStatics::new();
        s.display_terrain_surface = true;
        s.display_water_surface = true;
        s.display_grid = false;
        s.terrain_tex_tiling_factor = 1.0;
        s.water_depth_to_color_gradient_factor = 4.0;
        s.geom.water_color_depth_gradient_ht = 63;
        s.water_depth_for_max_alpha = 12.0;
        s.water_min_alpha = 40;
        s.city_edge_brightness_kludge_factor = 1.2;
        lock_points(&POINTS).clear();
        lock_points(&WATER_POINTS).clear();
        set_terrain_size_with(s, CELLS, CELLS, || 0x0020_4080);
        for z in 0..5 {
            s.terrain_textures_loaded[z] = true;
            s.terrain_texture_binding[z] = vec![None; 64];
        }
        s.geom.cur_zoom = zoom;
        s.cur_terrain_type = 0;
        s.geom.cur_rotation = 0;
        s.geom.texture_zoom = zoom;
        s.geom.texture_rotation = 0;
        s.geom.texture_spans_for_rows = vec![Vec::new(); VX as usize];
        let t = &*terr;
        for row in 0..CELLS {
            for col in 0..CELLS {
                set_triangle_indices_for_cell(s, t, row.cast_signed(), col.cast_signed());
            }
        }
    });
    {
        let mut d = TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *d = vec![true; VX as usize];
    }
    let mut depths = vec![0f32; (VX * VX) as usize];
    {
        let mut pts = lock_points(&POINTS);
        let mut wpts = lock_points(&WATER_POINTS);
        for i in 0..(VX * VX) as usize {
            let alt = terr.vertex_altitude(i.wrap::<i64>());
            pts[i].y = alt;
            let (x, z) = (i.trunc::<u32>() % VX, i.trunc::<u32>() / VX);
            let depth = if x + z < 160 { (24.0 - alt).max(0.0) + (x % 5).to_f32_lossy() } else { 0.0 };
            depths[i] = depth;
            wpts[i].y = alt + depth;
        }
    }
    let mut view = TerrainView3D::new();
    view.terrain = Some(terr.clone() as Rc<dyn TerrainViewTerrain>);
    view.terrain_render = Some(terr.clone() as Rc<dyn TerrainRenderTerrain>);
    view.water = Some(Rc::new(Water(depths)) as Rc<dyn TerrainViewWater>);
    view.is_water_glare_enabled = true;
    view.lighting_done = true;
    view.water_color_rect_empty = true;
    let dc = Dc { zoom: Cell::new(zoom), hashing, ..Dc::default() };
    let extn = Rc::new(Extn(Cell::new(0), hashing));
    crate::vert_buf_extn::STATE.with(|st| {
        let mut st = st.borrow_mut();
        *st = crate::vert_buf_extn::VertBufState::default();
        if vbe {
            st.extn = Some(extn.clone() as Rc<dyn crate::vert_buf_extn::VertexBufferExtension>);
            st.cell_count_x = CELLS.cast_signed();
            st.cell_count_z = CELLS.cast_signed();
            st.vertex_count_x = VX.cast_signed();
            st.num_triangle_indices_per_row = (CELLS * 6).cast_signed();
            st.vert_buf_tri_indices = vec![0; (CELLS * 6 * 4) as usize];
        }
    });
    (view, terr, dc, extn)
}

/// spWaterColorDepthGradient (`GetPixel(0, y)`) and spWaterGlareMaskBuf (128 x 128).
pub(super) fn gradient(_: u32, y: u32) -> u32 {
    0x0010_3060 + y * 0x0001_0203
}
pub(super) fn glare_px(x: u32, y: u32) -> u32 {
    (x * 3 + y * 5) & 0xff
}

/// One frame of the terrain view: the terrain pass, then the water pass, with the gradient and the mask passed as closures.
pub(super) fn frame(view: &mut TerrainView3D, dc: &Dc, vbe: bool) {
    view.draw_terrain_layers(dc, vbe);
    if !view.water_color_rect_empty {
        let (w, h) = (|| 128, || 128);
        view.set_color_of_water_surface_with(
            false,
            &gradient,
            Some(GlareMask { width: &w, height: &h, pixel: &glare_px }),
        );
    }
    view.draw_water_box(dc);
    view.draw_water_surface(dc, vbe);
}

/// Everything the frames left behind: the points, the border/water-box points, the draw calls
/// and what the vertex buffer extension received.
fn fingerprint(dc: &Dc, extn: &Extn) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for m in [&POINTS, &WATER_POINTS] {
        for p in lock_points(m).iter() {
            for f in [p.x, p.y, p.z, p.u, p.v] {
                h.write_u32(f.to_bits());
            }
            h.write(&p.color);
            h.write_u32(p.scale_x);
            h.write_u32(p.scale_y);
        }
    }
    with_view_statics(|s| {
        for side in 0..4 {
            for layer in 0..3 {
                for p in &s.geom.border_points[side][layer] {
                    h.write(&p.color);
                    h.write_u32(p.y.to_bits());
                }
            }
            for p in &s.geom.water_box_points[side] {
                h.write(&p.color);
            }
        }
    });
    h.write_u64(dc.hash.borrow().finish());
    h.write_u64(dc.calls.get());
    h.write_u64(extn.0.get());
    h.finish()
}

/// Steady frames at zoom 1, then the zoom goes to 2 (`PostViewZoom`) and the next frame pays the
/// change, and back to 1 (the round trip of a scroll). With `hashing`, the fingerprint of the round
/// trip; without it, the best (steady frame, zoom frame) of `iters` runs.
fn run(vbe: bool, iters: u32, hashing: bool) -> (Duration, Duration, u64) {
    let (mut steady, mut zoom) = (Duration::MAX, Duration::MAX);
    let mut fp = 0;
    for _ in 0..iters {
        let (mut view, _terr, dc, extn) = setup(1, vbe, hashing);
        // The first frame computes the texture spans of every row (not zoom work).
        frame(&mut view, &dc, vbe);
        let t = Instant::now();
        frame(&mut view, &dc, vbe);
        steady = steady.min(t.elapsed());
        let t = Instant::now();
        dc.zoom.set(2);
        assert!(view.do_message(&*framework::message2::StandardMessage::with_type(MSG_VIEW_CHANGED_A)));
        frame(&mut view, &dc, vbe);
        zoom = zoom.min(t.elapsed());
        dc.zoom.set(1);
        view.do_message(&*framework::message2::StandardMessage::with_type(MSG_VIEW_CHANGED_A));
        frame(&mut view, &dc, vbe);
        fp = fingerprint(&dc, &extn);
    }
    (steady, zoom, fp)
}

/// The fingerprints of the frames before the speed-up (recorded from the code as it was when the
/// benchmark was written); the optimized code must leave exactly the same bytes behind.
const FINGERPRINT_VBE: u64 = 0x1514_7cd4_afd7_9553;
const FINGERPRINT_NO_VBE: u64 = 0x6931_482e_ad42_dd35;

#[test]
#[ignore = "benchmark: run alone with --release --ignored --nocapture"]
fn zoom_bench_large_city() {
    let iters = if cfg!(debug_assertions) { 1 } else { 5 };
    for (vbe, want) in [(true, FINGERPRINT_VBE), (false, FINGERPRINT_NO_VBE)] {
        let (steady, zoom, _) = run(vbe, iters, false);
        let (_, _, fp) = run(vbe, 1, true);
        println!(
            "256x256 vbe={vbe}: steady frame {:.2} ms, zoom-change frame {:.2} ms (+{:.2} ms), fingerprint {fp:#018x}",
            steady.as_secs_f64() * 1e3,
            zoom.as_secs_f64() * 1e3,
            (zoom.saturating_sub(steady)).as_secs_f64() * 1e3,
        );
        if want != 0 {
            assert_eq!(fp, want, "vbe={vbe}: the frames' output changed");
        }
    }
}

#[test]
#[ignore = "benchmark breakdown"]
fn zoom_bench_breakdown() {
    for vbe in [true, false] {
        let (mut view, _terr, dc, _extn) = setup(1, vbe, false);
        frame(&mut view, &dc, vbe);
        let time = |name: &str, f: &mut dyn FnMut()| {
            let t = Instant::now();
            f();
            println!("vbe={vbe} {name}: {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
        };
        dc.zoom.set(2);
        time("change_zoom_level", &mut || view.change_zoom_level(&dc));
        let lm = dc.lighting_manager();
        time("do_lighting", &mut || view.do_lighting(&*lm));
        time("view frustum", &mut || view.compute_view_frustum_optimization_info(&dc));
        time("draw frustum", &mut || view.compute_draw_frustum_optimization_info(&dc));
        time("draw_terrain_surface", &mut || {
            view.draw_terrain_surface(&dc, vbe);
        });
        time("draw_side_cliffs", &mut || {
            view.draw_side_cliffs(&dc);
        });
        time("water color", &mut || {
            let (w, h) = (|| 128, || 128);
            view.set_color_of_water_surface_with(
                false,
                &gradient,
                Some(GlareMask { width: &w, height: &h, pixel: &glare_px }),
            );
        });
        time("draw_water_box", &mut || {
            view.draw_water_box(&dc);
        });
        time("draw_water_surface", &mut || {
            view.draw_water_surface(&dc, vbe);
        });
    }
}

#[test]
#[ignore = "benchmark: the zoom-only steps, best of 20"]
fn zoom_bench_zoom_steps() {
    let (mut view, _terr, dc, _extn) = setup(1, false, false);
    frame(&mut view, &dc, false);
    let (mut czl, mut wc) = (Duration::MAX, Duration::MAX);
    for k in 0..20 {
        dc.zoom.set(2 - (k & 1));
        let t = Instant::now();
        view.change_zoom_level(&dc);
        czl = czl.min(t.elapsed());
        view.set_water_color_update_rect(None);
        let t = Instant::now();
        let (w, h) = (|| 128, || 128);
        view.set_color_of_water_surface_with(
            false,
            &gradient,
            Some(GlareMask { width: &w, height: &h, pixel: &glare_px }),
        );
        wc = wc.min(t.elapsed());
    }
    println!(
        "change_zoom_level {:.3} ms, whole-city water color {:.3} ms",
        czl.as_secs_f64() * 1e3,
        wc.as_secs_f64() * 1e3
    );
}
