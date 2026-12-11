use super::*;

#[derive(Default)]
struct Dc {
    bool28: bool,
    mv: Matrix4,
    calls: RefCell<Vec<String>>,
    tex: RefCell<Vec<Matrix4>>,
}
impl Dc {
    fn push(&self, s: String) {
        self.calls.borrow_mut().push(s);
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
    fn set_terrain_texture(&self, b: Option<&Rc<TextureBindingRef>>, frame: u32, stage: i32) {
        let id = b.map_or(0, |b| b.texture(0));
        self.push(format!("SetTexture {id} {frame} {stage}"));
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
    fn draw_prims(&self, _: i32, _: i32, _: u32, _: TerrainVerts) {
        unreachable!()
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
    fn set_tex_filtering(&self, a: i32, b: i32, s: i32) {
        self.push(format!("SetTexFiltering {a} {b} {s}"));
    }
    fn set_tex_wrap_modes(&self, a: i32, b: i32, s: i32) {
        self.push(format!("SetTexWrapModes {a} {b} {s}"));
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
    fn set_render_state(&self, rs: &crate::terrain_selection_view::PackedRenderState) {
        self.push(format!("SetRenderState {:08x} {:08x}", rs.state, rs.mask));
    }
    fn reset_model_view_transform(&self) {
        self.push("ResetModelViewTransform".into());
    }
    fn water_pass(&self) -> bool {
        unreachable!()
    }
    fn render_property_bool(&self, i: u32) -> bool {
        assert_eq!(i, GRID_RENDER_PROPERTY);
        self.bool28
    }
    fn enable_vertex_colors(&self, a: bool, b: bool) {
        self.push(format!("EnableVertexColors {a} {b}"));
    }
    fn set_tex_transform4(&self, m: &Matrix4, s: i32) {
        self.tex.borrow_mut().push(*m);
        self.push(format!("SetTexTransform4 {s}"));
    }
    fn clear_tex_transform(&self, s: i32) {
        self.push(format!("ClearTexTransform {s}"));
    }
    fn get_model_view_matrix(&self) -> Matrix4 {
        self.push("GetModelViewMatrix".into());
        self.mv
    }
}

fn diag(a: f32, b: f32, c: f32, d: f32) -> Matrix4 {
    let mut m = Matrix4 { m: [[0.0; 4]; 4] };
    m.m[0][0] = a;
    m.m[1][1] = b;
    m.m[2][2] = c;
    m.m[3][3] = d;
    m
}

fn pt(y: f32) -> ViewPoint {
    ViewPoint { x: 0.0, y, z: 0.0, color: [1, 2, 3, 4], u: 0.0, v: 0.0, scale_x: 0, scale_y: 0 }
}

/// The alpha's three arms: at or above 2 (255), below 0 (0) and the rounded ramp in between
/// (d * 128, then `v - (v >> 8)` maps 256 to 255).
#[test]
fn grid_vertex_alpha_arms() {
    assert_eq!(grid_vertex_alpha(10.0, 5.0), 255); // d = 3
    assert_eq!(grid_vertex_alpha(6.0, 2.0), 255); // d = 2 exactly
    assert_eq!(grid_vertex_alpha(1.0, 0.0), 0); // d = -1
    assert_eq!(grid_vertex_alpha(2.0, 0.0), 0); // d = 0: the ramp's 0
    assert_eq!(grid_vertex_alpha(3.0, 0.0), 128); // d = 1: 128
    assert_eq!(grid_vertex_alpha(2.5, 0.0), 64); // d = 0.5
    assert_eq!(grid_vertex_alpha(3.999, 0.0), 255); // round(255.87) = 256 -> 255
    assert_eq!(grid_vertex_alpha(2.01, 0.0), 1); // round(1.28) = 1
}

/// The loop writes only the alpha byte, only between the columns of each row in range.
#[test]
fn set_grid_alphas_rows_and_columns() {
    let vx = 4u32;
    let mut pts: Vec<ViewPoint> = (0..12).map(|i| pt(3.0 + i.to_f32_lossy())).collect();
    let water: Vec<ViewPoint> = (0..12).map(|_| pt(0.0)).collect();
    let col_start = [0, 1, 0];
    let col_end = [4, 3, 0];
    set_grid_alphas(&mut pts, &water, vx, (1, 3), &col_start, &col_end);
    for (i, p) in pts.iter().enumerate() {
        let want = if i == 5 || i == 6 { grid_vertex_alpha(p.y, 0.0) } else { 4 };
        assert_eq!(p.color[3], want, "vertex {i}");
        assert_eq!(&p.color[..3], &[1, 2, 3]);
    }
    assert_eq!(pts[5].color[3], 255);
    // An empty row range touches nothing.
    let before: Vec<u8> = pts.iter().map(|p| p.color[3]).collect();
    set_grid_alphas(&mut pts, &water, vx, (2, 2), &col_start, &col_end);
    assert_eq!(before, pts.iter().map(|p| p.color[3]).collect::<Vec<_>>());
}

/// The inverse of the model-view (transposed cofactors over the row-0 determinant) times the
/// grid matrix.
#[test]
fn grid_tex_transform_inverts_the_model_view() {
    assert_eq!(grid_tex_transform(&diag(1.0, 1.0, 1.0, 1.0)).m, GRID_TEX_MATRIX);
    let r = grid_tex_transform(&diag(2.0, 2.0, 2.0, 1.0));
    assert_eq!(r.m, [[0.03125, 0.0, 0.0, 0.0], [0.0; 4], [0.0, 0.03125, 0.5, 0.0], [0.0, 0.0, 0.0, 1.0]]);
    // A translation: the inverse moves back, then the grid matrix.
    let mut t = diag(1.0, 1.0, 1.0, 1.0);
    t.m[3] = [16.0, 0.0, 32.0, 1.0];
    let r = grid_tex_transform(&t);
    assert_eq!(r.m[3], [-1.0, -2.0, -32.0, 1.0]);
    assert_eq!(r.m[0], GRID_TEX_MATRIX[0]);
}

/// No grid binding or the render property 28: nothing drawn, false.
#[test]
fn draw_grid_needs_the_binding_and_not_bool28() {
    let mut v = TerrainView3D::new();
    let dc = Dc::default();
    assert!(!v.draw_grid(&dc, false));
    v.grid_texture = Some(Rc::new(TextureBindingRef::standalone(vec![7])));
    let dc = Dc { bool28: true, ..Default::default() };
    assert!(!v.draw_grid(&dc, false));
    assert!(dc.calls.borrow().is_empty());
    v.grid_texture = None;
}

/// The whole call order with an empty draw frustum (no rows: no point is touched and the mesh
/// draws nothing).
#[test]
fn draw_grid_call_order() {
    with_view_statics(|s| {
        s.geom.size.vertex_count_x = 0;
        s.geom.size.vertex_count_z = 0;
    });
    let mut v = TerrainView3D::new();
    v.grid_texture = Some(Rc::new(TextureBindingRef::standalone(vec![7])));
    let dc = Dc { mv: diag(2.0, 2.0, 2.0, 1.0), ..Default::default() };
    assert!(v.draw_grid(&dc, false));
    let [state, mask] = grid_packed_render_state();
    let want = vec![
        format!("SetRenderState {state:08x} {mask:08x}"),
        "SetTexture 7 0 0".to_string(),
        "SetTexFiltering 1 7 0".to_string(),
        "SetTexWrapModes 3 3 0".to_string(),
        "ResetModelViewTransform".to_string(),
        "GetModelViewMatrix".to_string(),
        "SetTexTransform4 0".to_string(),
        "EnableVertexColors false true".to_string(),
        "EnableVertexColors true true".to_string(),
        "ClearTexTransform 0".to_string(),
    ];
    assert_eq!(*dc.calls.borrow(), want);
    assert_eq!(dc.tex.borrow()[0].m, grid_tex_transform(&diag(2.0, 2.0, 2.0, 1.0)).m);
    // The state is packed once and kept.
    assert_eq!(GRID_RENDER_STATE.with(std::cell::Cell::get), Some([state, mask]));
    // PackRenderState(1, 0, 1, 0, 1, ..): bits 0, 2 and 4 of the state.
    assert_eq!(state & 0x1f, 0x15);
}

struct Ms2(RefCell<Vec<(usize, u32)>>);
impl framework::message2::MessageServer2Interface for Ms2 {
    fn message_send(&self, _: &framework::message2::MessageRef) -> bool {
        unreachable!()
    }
    fn message_post(&self, _: &framework::message2::MessageRef, _: bool) -> bool {
        unreachable!()
    }
    fn add_notification(&self, _: &framework::message2::TargetRef, _: u32) -> bool {
        unreachable!()
    }
    fn remove_notification(&self, t: &framework::message2::TargetRef, m: u32) -> bool {
        self.0.borrow_mut().push((Rc::as_ptr(t).cast::<u8>() as usize, m));
        true
    }
    fn general_message_post_to_target(
        &self,
        _: &framework::message2::MessageRef,
        _: &framework::message2::TargetRef,
    ) -> bool {
        unreachable!()
    }
    fn cancel_general_message_posts_to_target(&self, _: &framework::message2::TargetRef) -> bool {
        unreachable!()
    }
    fn on_tick(&self, _: u32) -> bool {
        unreachable!()
    }
    fn get_message_queue_size(&self) -> u32 {
        unreachable!()
    }
    fn set_always_clear_queue_on_tick(&self, _: bool) {
        unreachable!()
    }
}

struct Prefs(RefCell<Vec<u8>>);
impl av_iface::app::PreferencesBytesInterface for Prefs {
    fn bytes_mut(&self) -> std::cell::RefMut<'_, [u8]> {
        std::cell::RefMut::map(self.0.borrow_mut(), |v| &mut v[..])
    }
    fn bytes(&self) -> std::cell::Ref<'_, [u8]> {
        std::cell::Ref::map(self.0.borrow(), |v| &v[..])
    }
}

/// The first COM wrapper is the view's `com`; a second one leaves it; a borrowed view is left
/// alone (no borrow panic).
#[test]
fn wrap_registers_the_first_com() {
    let com = TerrainView3DCom::new();
    let view = com.view.clone();
    assert!(Rc::ptr_eq(&view.borrow().com.upgrade().unwrap(), &com));
    let second = TerrainView3DCom::wrap(view.clone());
    assert!(Rc::ptr_eq(&view.borrow().com.upgrade().unwrap(), &com));
    drop(com);
    let held = view.borrow();
    let third = TerrainView3DCom::wrap(view.clone());
    assert!(view.borrow().com.upgrade().is_none());
    drop(held);
    drop((second, third));
}

/// The SL host: `RemoveNotification` of the six messages with the view's message target, no
/// view objects without the renderer, the grid flag into `SL::spPreferences` byte 1; all while
/// Shutdown holds the view mutably.
#[test]
fn sl_shutdown_host_reaches_ms2_and_preferences() {
    let ms2 = Rc::new(Ms2(RefCell::new(Vec::new())));
    let prefs = Rc::new(Prefs(RefCell::new(vec![0u8; 8])));
    ctx().set_ms2(Some(ms2.clone() as Rc<dyn framework::message2::MessageServer2Interface>));
    ctx().set_preferences(Some(prefs.clone() as Rc<av_iface::app::Preferences>));
    ctx().set_renderer(None);
    set_terrain_view_shutdown_host(Some(Rc::new(SlTerrainViewShutdownHost)));
    with_view_statics(|s| s.display_grid = true);
    let com = TerrainView3DCom::new();
    com.view.borrow_mut().is_initialized = true;
    com.view.borrow_mut().shutdown();
    set_terrain_view_shutdown_host(None);
    ctx().set_ms2(None);
    ctx().set_preferences(None);
    let target = com.clone() as framework::message2::TargetRef;
    let addr = Rc::as_ptr(&target).cast::<u8>() as usize;
    let got = ms2.0.borrow().clone();
    assert_eq!(got, SHUTDOWN_NOTIFICATIONS.ids().iter().map(|&m| (addr, m)).collect::<Vec<_>>());
    assert_eq!(prefs.0.borrow()[1], 1);
    assert!(!com.view.borrow().is_initialized);
    // The view objects: the view's own face; no water ripple; the faceless ones none.
    let v = com.view.borrow();
    let o = SlTerrainViewShutdownHost::view_object(&v, TerrainInitViewObject::TerrainView).unwrap();
    assert_eq!(Rc::as_ptr(&o).cast::<u8>(), Rc::as_ptr(&com).cast::<u8>());
    assert!(SlTerrainViewShutdownHost::view_object(&v, TerrainInitViewObject::WaterRipple).is_none());
    assert!(SlTerrainViewShutdownHost::view_object(&v, TerrainInitViewObject::SelectedArea).is_none());
    assert!(SlTerrainViewShutdownHost::view_object(&v, TerrainInitViewObject::Overlay(0)).is_none());
}

/// A view whose COM object is gone (the destructor's Shutdown): no notification to remove.
#[test]
fn sl_shutdown_host_without_com() {
    let ms2 = Rc::new(Ms2(RefCell::new(Vec::new())));
    ctx().set_ms2(Some(ms2.clone() as Rc<dyn framework::message2::MessageServer2Interface>));
    let v = TerrainView3D::new();
    SlTerrainViewShutdownHost.ms2_remove_notification(&v, 0x678e_6e3a);
    SlTerrainViewShutdownHost.renderer_remove_view_object(&v, TerrainInitViewObject::TerrainView);
    ctx().set_ms2(None);
    assert!(ms2.0.borrow().is_empty());
    assert!(!SlTerrainViewShutdownHost.has_ms2());
}
