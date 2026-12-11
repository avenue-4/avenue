//! Tests `DrawPlumbingInfo` across its per-cell branches: cells with no pipe, bits 1 and 2 of the watered grid, a pipe and a pipe connection with their hidden triangles, the occupants of the cell, `IsCellWatered`, `IsWholeCellHidden`, rows without terrain, and the dry-cell flag of the tuning exemplar.
//! Uses fakes of the simulators and a test terrain and context.
use super::*;
use av_iface::UndergroundOccupant as UndergroundOccupantVirtuals;
use std::collections::HashMap;
use std::fmt::Write as _;

struct Dc {
    out: RefCell<String>,
}
impl Dc {
    // Call sites build the line with `format!`, so the log takes it owned.
    #[allow(clippy::needless_pass_by_value, reason = "281 call sites pass owned strings")]
    fn log(&self, s: String) {
        let mut o = self.out.borrow_mut();
        o.push_str(&s);
        o.push('\n');
    }
}
impl TerrainDrawContext for Dc {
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
impl TerrainRenderContext for Dc {
    fn set_vertex_buffer(&self, _: i32, _: u32, _: TerrainVerts) {
        unreachable!()
    }
    fn set_local_quad(&self, _: &[ViewPoint; 4]) {
        unreachable!()
    }
    fn set_index_buffer(&self, _: u32, _: TerrainIndices) {
        unreachable!()
    }
    fn draw_prims_indexed(&self, _: i32, _: i32, _: i32) {
        unreachable!()
    }
    fn draw_prims(&self, prim: i32, format: i32, count: u32, verts: TerrainVerts) {
        assert_eq!(verts, TerrainVerts::Colored);
        let v = colored_verts();
        let mut s = format!("dp {prim} {format} {count}");
        for p in &v[..count as usize] {
            let _ = write!(
                s,
                " ({} {} {} {:02x}{:02x}{:02x}{:02x})",
                p.x, p.y, p.z, p.color[0], p.color[1], p.color[2], p.color[3]
            );
        }
        self.log(s);
    }
    fn set_water_surface_texture(&self, _: i32, _: i32) {
        unreachable!()
    }
    fn enable_blend_state_flag(&self, on: bool) {
        self.log(format!("blend {}", u8::from(on)));
    }
    fn enable_depth_mask_flag(&self, on: bool) {
        self.log(format!("dmask {}", u8::from(on)));
    }
    fn set_blend_func(&self, a: i32, b: i32) {
        self.log(format!("bf {a} {b}"));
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
    fn enable_texture_state_flag(&self, on: bool, s: i32) {
        self.log(format!("tsf {} {s}", u8::from(on)));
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
        9
    }
    fn set_depth_offset(&self, v: i32) {
        self.log(format!("depth {v}"));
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

struct Terr;
impl TerrainViewTerrain for Terr {
    fn vertex_texture(&self, _: i64, _: usize) -> u16 {
        unreachable!()
    }
    fn do_lighting(&self, _: &GridRect<i32>) {
        unreachable!()
    }
    fn sea_level(&self) -> f32 {
        unreachable!()
    }
    fn vertex_altitude(&self, _: i64) -> f32 {
        unreachable!()
    }
    fn vertex_flags(&self, _: i64) -> u16 {
        unreachable!()
    }
    fn vertex_texture_alpha(&self, _: i64, _: usize) -> u8 {
        unreachable!()
    }
    fn set_vertex_flags(&self, _: i64, _: u16) {
        unreachable!()
    }
    fn redisplay_terrain(&self, _: bool, _: bool, _: &GridRect<i32>, _: u32) {
        unreachable!()
    }
}
impl TerrainRenderTerrain for Terr {
    fn is_triangulation_flipped(&self, x: u32, z: u32) -> bool {
        (x, z) == (1, 0)
    }
    fn is_whole_cell_hidden(&self, x: u32, z: u32) -> bool {
        (x, z) == (2, 0)
    }
    fn min_height(&self) -> f32 {
        unreachable!()
    }
    fn terrain_type(&self) -> i32 {
        unreachable!()
    }
    fn water_surface_display_state(&self) -> bool {
        unreachable!()
    }
    fn vertex_record(&self, _: i64) -> [u8; 36] {
        unreachable!()
    }
    fn max_height(&self) -> f32 {
        unreachable!()
    }
    fn cell_count_x(&self) -> u32 {
        unreachable!()
    }
    fn cell_count_z(&self) -> u32 {
        unreachable!()
    }
    fn as_terrain(&self) -> Rc<dyn TerrainInterface> {
        unreachable!()
    }
}

/// The pipe's underground occupant: what it hides, and the flipped flag it gets.
struct Pipe {
    set_flipped: Option<bool>,
    hide: (bool, bool),
    seen: Cell<Option<bool>>,
}
impl UndergroundOccupantVirtuals for Pipe {
    fn get_hidden_triangles(&self, a: &mut bool, b: &mut bool, c: &mut bool) {
        self.seen.set(Some(*a));
        if let Some(f) = self.set_flipped {
            *a = f;
        }
        *b = self.hide.0;
        *c = self.hide.1;
    }
    fn model_state_changed(&self, _: bool) {
        unreachable!()
    }
    fn get_cell(&self, _: &mut i32, _: &mut i32) {
        unreachable!()
    }
    fn slot_108(&self, _: bool) {
        unreachable!()
    }
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        unreachable!()
    }
    fn get_query_data(&self, _: &mut u32, _: &mut i32, _: &mut [f32; 4], _: &mut f32) {
        unreachable!()
    }
}

struct Rm {
    ex: Option<Rc<dyn ResExemplarInterface>>,
}
impl ::av_res::exemplar_cache::PersistResourceManagerSlots for Rm {
    fn get_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<framework::DynObj> {
        assert_eq!(*key, TUNING_EXEMPLAR_KEY);
        assert_eq!(iid, IID_ISC_RES_EXEMPLAR_LOCAL);
        self.ex.clone().map(|o| framework::answer!(dyn ResExemplarInterface, o))
    }
    fn db_segment_keys(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn find_db_segment_by_id(&self, _: u32) -> Option<Rc<dyn av_iface::PersistDBSegment>> {
        unreachable!()
    }
    fn find_db_segment_for_key(&self, _: &PersistResourceKey) -> Option<Rc<dyn av_iface::PersistDBSegment>> {
        unreachable!()
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!()
    }
    fn get_available_resource_list(
        &self,
        _: Option<&dyn for<'a> Fn(&'a PersistResourceKey) -> bool>,
    ) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_available_resource_list_for_type(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_new_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn get_private_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn register_db_segment_back(&self, _: &Rc<dyn av_iface::PersistDBSegment>) -> bool {
        unreachable!()
    }
    fn save_resource(
        &self,
        _: &Rc<dyn av_iface::PersistResourceInterface>,
        _: &PersistResourceKey,
        _: Option<&Rc<dyn av_iface::PersistDBSegment>>,
    ) -> bool {
        unreachable!()
    }
    fn test_for_key(&self, _: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn unregister_db_segment(&self, _: &Rc<dyn av_iface::PersistDBSegment>) -> bool {
        unreachable!()
    }
}

/// A variant over four bytes (the colour) or one boolean.
struct Var {
    bytes: *mut u8,
    flag: bool,
}
impl Object for Var {}
impl av_iface::FakeVariantInterface for Var {
    /// A `Uint8` array (0x8000 | 2) when it holds the colour bytes, a `Bool` otherwise.
    fn get_type(&self) -> u32 {
        if self.bytes.is_null() { u32::from(framework::variant::VariantTypeId::Bool as u16) } else { 0x8000 | 2 }
    }
    /// The four colour bytes, or the one boolean.
    fn get_count(&self) -> u32 {
        if self.bytes.is_null() { 1 } else { 4 }
    }
    fn ref_uint8(&self) -> *mut u8 {
        self.bytes
    }
    fn get_val_bool(&self, out: &mut bool) -> u32 {
        *out = self.flag;
        1
    }
}
struct Prop(Rc<Var>);
impl Object for Prop {}
impl av_iface::FakePropertyInterface for Prop {
    fn get_property_value(&self) -> Rc<dyn VariantInterface> {
        self.0.clone()
    }
}
struct Holder(HashMap<u32, Rc<Prop>>);
impl Object for Holder {}
impl av_iface::FakePropertyHolderInterface for Holder {
    fn get_property(&self, id: u32) -> Option<Rc<dyn PropertyInterface>> {
        self.0.get(&id).map(|p| p.clone() as Rc<dyn PropertyInterface>)
    }
}
struct Exemplar(Rc<Holder>);
impl Object for Exemplar {}
impl av_iface::FakeResExemplarInterface for Exemplar {
    fn as_isc_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.0.clone())
    }
}

/// The tuning exemplar: colors k = bytes 0x10+k, 0x20+k, 0x30+k, 0x40+k; the flag false.
fn tuning_exemplar() -> Rc<dyn ResExemplarInterface> {
    let mut props = HashMap::new();
    for (k, id) in [0x497f_42a4u32, 0xe97f_42b0, 0xa97f_42ce, 0x097f_4c4e].into_iter().enumerate() {
        let k = k.trunc::<u8>();
        let bytes: &'static mut [u8; 4] = Box::leak(Box::new([0x10 + k, 0x20 + k, 0x30 + k, 0x40 + k]));
        props.insert(id, Rc::new(Prop(Rc::new(Var { bytes: bytes.as_mut_ptr(), flag: false }))));
    }
    props.insert(0x297f_42b7, Rc::new(Prop(Rc::new(Var { bytes: std::ptr::null_mut(), flag: false }))));
    Rc::new(Exemplar(Rc::new(Holder(props))))
}

/// The watered grid: cell values by position.
struct Grid<T>(std::marker::PhantomData<T>);
impl<T: Copy + From<u8> + 'static> Object for Grid<T> {}
impl<T: Copy + From<u8> + 'static> av_iface::FakeSimGridInterface<T> for Grid<T> {
    fn get_cell_value(&self, x: i32, z: i32) -> T {
        T::from(match (x, z) {
            (0, 0) => 0,
            (1, 0) => 1,
            (0, 1) => 8 | 2,
            (1 | 2, 1) => 8,
            cell => panic!("GetCellValue {cell:?}"),
        })
    }
}

mod grid_impl {
    use super::Grid;
    use av_iface::*;
    av_iface::fake_impl_SimGridInterface!([T: Copy + From<u8> + 'static] Grid<T>);
}

/// The plumbing simulator, counting the queries the draw makes.
struct Plumbing {
    watered_calls: Cell<usize>,
    buildings_calls: Cell<usize>,
}
impl Object for Plumbing {}
impl av_iface::FakePlumbingSimulatorInterface for Plumbing {
    fn get_watered_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        Some(Rc::new(Grid::<u8>(std::marker::PhantomData)))
    }
    fn are_watered_buildings_in_cell(&self, _: i32, _: i32) -> bool {
        self.buildings_calls.set(self.buildings_calls.get() + 1);
        true
    }
    fn is_cell_watered(&self, _: i32, _: i32) -> bool {
        self.watered_calls.set(self.watered_calls.get() + 1);
        false
    }
}

/// A pipe piece that answers as the given underground occupant.
struct NetOcc(Rc<Pipe>);
impl Object for NetOcc {}
impl av_iface::FakeOccupantInterface for NetOcc {}
impl av_iface::FakeNetworkOccupantInterface for NetOcc {
    fn as_underground_occupant(&self) -> Option<Rc<dyn UndergroundOccupantVirtuals>> {
        Some(self.0.clone())
    }
}

/// An occupant of a fixed type.
struct Typed(u32);
impl Object for Typed {}
impl av_iface::FakeOccupantInterface for Typed {
    fn get_type(&self) -> u32 {
        self.0
    }
}

/// The network manager: pipes at (0, 1) and (2, 1), a pipe connection at (1, 1).
struct NetMgr {
    pipes: [(i32, i32, Rc<dyn NetworkOccupantInterface>); 2],
    conn: Rc<dyn OccupantInterface>,
    conn_calls: Cell<usize>,
}
impl Object for NetMgr {}
impl av_iface::FakeNetworkManagerInterface for NetMgr {
    fn find_pipe_occupant(&self, x: i32, z: i32) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.pipes.iter().find(|p| (p.0, p.1) == (x, z)).map(|p| p.2.clone())
    }
    fn find_pipe_connection_occupant(&self, x: i32, z: i32) -> Option<Rc<dyn OccupantInterface>> {
        assert_eq!((x, z), (1, 1));
        self.conn_calls.set(self.conn_calls.get() + 1);
        Some(self.conn.clone())
    }
}

struct StubCity(Rc<NetMgr>);
impl Object for StubCity {}
impl av_iface::FakeCityInterface for StubCity {
    fn get_network_manager(&self) -> Option<Rc<dyn NetworkManagerInterface>> {
        Some(self.0.clone())
    }
}

/// The occupants of the standard city cell: a property and a building at (0, 1), none at (2, 1).
struct OccMgr(Vec<Rc<dyn OccupantInterface>>);
impl Object for OccMgr {}
impl av_iface::FakeOccupantManagerInterface for OccMgr {
    fn get_occupants_by_standard_city_cells_filter(
        &self,
        list: &mut Vec<Rc<dyn OccupantInterface>>,
        c1: Option<&[i32; 2]>,
        c2: Option<&[i32; 2]>,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        value: u32,
    ) -> bool {
        let cell = *c1.expect("cell");
        assert_eq!(c1, c2);
        assert!(filter.is_none());
        assert_eq!(value, 0xffff_ffff);
        assert!(list.is_empty());
        if cell == [0, 1] {
            list.extend(self.0.iter().cloned());
            true
        } else {
            assert_eq!(cell, [2, 1]);
            false
        }
    }
}

/// 4 x 4 vertices (3 x 3 cells); rows 0..3 of the frustum, row 2 without terrain.
/// Cells: (0,0) no pipe; (1,0) bit 1, flipped; (2,0) hidden; (0,1) pipe hiding the first
/// triangle (and setting flipped), a building, watered buildings; (1,1) pipe connection;
/// (2,1) pipe hiding the second triangle, no occupants, not watered.
fn run(ex: Option<Rc<dyn ResExemplarInterface>>) -> (String, Rc<Pipe>, Rc<Pipe>) {
    with_view_statics(|s| {
        *s = ViewStatics::new();
        s.geom.size.vertex_count_x = 4;
        s.geom.draw.col_start = vec![0, 0, 0, 0];
        s.geom.draw.col_end = vec![4, 4, 4, 4];
        // Row 0 by its next row's flag, row 1 by its own, row 2 by neither.
        s.geom.draw.draw_terrain = vec![false, true, false, false];
    });
    let mut t = TerrainView3D::new();
    t.terrain_render = Some(Rc::new(Terr));
    t.draw_rows.row_start = 0;
    t.draw_rows.row_last = 3;

    let plumb = Rc::new(Plumbing { watered_calls: Cell::new(0), buildings_calls: Cell::new(0) });
    let pipe01 = Rc::new(Pipe { set_flipped: Some(true), hide: (true, false), seen: Cell::new(None) });
    let pipe21 = Rc::new(Pipe { set_flipped: None, hide: (false, true), seen: Cell::new(None) });
    let nm = Rc::new(NetMgr {
        pipes: [
            (0, 1, Rc::new(NetOcc(pipe01.clone())) as Rc<dyn NetworkOccupantInterface>),
            (2, 1, Rc::new(NetOcc(pipe21.clone())) as Rc<dyn NetworkOccupantInterface>),
        ],
        conn: Rc::new(Typed(0)),
        conn_calls: Cell::new(0),
    });
    let city = Rc::new(StubCity(nm.clone()));
    let om = Rc::new(OccMgr(vec![
        Rc::new(Typed(0x1234)) as Rc<dyn OccupantInterface>,
        Rc::new(Typed(OCCUPANT_TYPE_BUILDING)) as Rc<dyn OccupantInterface>,
    ]));
    ctx().set_plumbing_sim(Some(plumb.clone() as Rc<dyn PlumbingSimulatorInterface>));
    ctx().set_occupant_manager(Some(om as Rc<dyn OccupantManagerInterface>));
    ctx().set_city(Some(city as Rc<dyn CityInterface>));
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(Rm { ex })))));
    let dc = Dc { out: RefCell::new(String::new()) };
    let pts: Vec<ViewPoint> = (0..16)
        .map(|i| ViewPoint {
            x: i.to_f32_lossy(),
            y: i.to_f32_lossy() * 0.5,
            z: -(i.to_f32_lossy()),
            ..ViewPoint::default()
        })
        .collect();
    assert!(t.draw_plumbing_info_with(&dc, &|i| pts[i]));
    ctx().set_plumbing_sim(None);
    ctx().set_occupant_manager(None);
    ctx().set_city(None);
    ctx().set_rm(None);
    let mut out = dc.out.into_inner();
    for (name, n) in [
        ("plumb.IsCellWatered", plumb.watered_calls.get()),
        ("plumb.AreWateredBuildingsInCell", plumb.buildings_calls.get()),
        ("nm.FindPipeConnectionOccupant", nm.conn_calls.get()),
    ] {
        let _ = writeln!(out, "{name} x{n}");
    }
    (out, pipe01, pipe21)
}

/// The vertex `i` of `pts` as the draw logs it, 0.2 higher, with `color`.
fn v(i: usize, color: &str) -> String {
    format!(" ({} {} {} {color})", i.to_f32_lossy(), i.to_f32_lossy() * 0.5 + 0.2f32, -(i.to_f32_lossy()))
}

fn expected(draws: &[(u32, &[usize], &str)], counts: [usize; 3]) -> String {
    let mut s = String::from("blend 1\nbf 4 5\ndmask 0\ntsf 0 0\ndepth -2\n");
    for (n, idx, color) in draws {
        let _ = write!(s, "dp 0 1 {n}");
        for &i in *idx {
            s.push_str(&v(i, color));
        }
        s.push('\n');
    }
    s.push_str("depth 9\nblend 0\ndmask 1\n");
    let _ = write!(
        s,
        "plumb.IsCellWatered x{}\nplumb.AreWateredBuildingsInCell x{}\nnm.FindPipeConnectionOccupant x{}\n",
        counts[0], counts[1], counts[2]
    );
    s
}

/// Without the tuning exemplar: the initial highlightColors and dry cells drawn (color 3).
#[test]
fn draws_cells_without_tuning() {
    let (out, pipe01, pipe21) = run(None);
    let c1 = "a7ffff66";
    let c2 = "7d83ff66";
    let c3 = "b6777466";
    let want = expected(
        &[
            // (0,0): no pipe, dry: both triangles, color 3.
            (6, &[0, 4, 5, 0, 5, 1], c3),
            // (1,0): bit 1 without bit 2: color 2, the flipped triangles.
            (6, &[1, 5, 2, 5, 6, 2], c2),
            // (0,1): the second triangle of the flipped cell (the pipe set flipped), color
            // highlightColorTable[1][1] = 1.
            (3, &[8, 9, 5], c1),
            // (2,1): the first triangle, highlightColorTable[0][0] = 3.
            (3, &[6, 10, 11], c3),
        ],
        [1, 1, 1],
    );
    assert_eq!(out, want);
    // The pipes get IsTriangulationFlipped of their cell (false for both).
    assert_eq!(pipe01.seen.get(), Some(false));
    assert_eq!(pipe21.seen.get(), Some(false));
    assert_eq!(HIGHLIGHT_COLORS.with(std::cell::Cell::get), PLUMBING_HIGHLIGHT_COLORS);
}

/// With the exemplar: its colors replace highlightColors and the dry cells are not drawn.
#[test]
fn tuning_colors_and_no_dry_cells() {
    let (out, _, _) = run(Some(tuning_exemplar()));
    let want = expected(&[(6, &[1, 5, 2, 5, 6, 2], "12223242"), (3, &[8, 9, 5], "11213141")], [1, 1, 1]);
    assert_eq!(out, want);
    assert_eq!(HIGHLIGHT_COLORS.with(std::cell::Cell::get), [0x4030_2010, 0x4131_2111, 0x4232_2212, 0x4333_2313]);
}

#[test]
fn constant_tables() {
    assert_eq!(PLUMBING_HIGHLIGHT_COLORS[0].to_le_bytes(), [0xb6, 0x2f, 0x00, 0x66]);
    assert_eq!(PLUMBING_TRIANGLES, [0, 1, 2, 0, 2, 3]);
    assert_eq!(PLUMBING_FLIPPED_TRIANGLES, [0, 1, 3, 1, 2, 3]);
    assert_eq!(PLUMBING_HIGHLIGHT_COLOR_TABLE, [[3, 2], [0, 1]]);
}
