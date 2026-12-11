use super::*;
use crate::terrain_view3_d::{TerrainDrawContext, TerrainFrustum};
use std::cell::RefCell as Cell2;

struct Lighting;
impl Object for Lighting {}
impl av_iface::FakeLightingManagerInterface for Lighting {
    fn get_shadow_params(&self, a: &mut f32, b: &mut f32, _: &mut Vector3) {
        *a = 0.5;
        *b = 0.25;
    }
}
struct Renderer(Rc<dyn LightingManagerInterface>);
impl Object for Renderer {}
impl av_iface::FakeRender3DInterface for Renderer {
    fn get_lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>> {
        Some(self.0.clone())
    }
}
struct Text;
impl Object for Text {}
impl av_iface::FakeCachedStringTextureInterface for Text {
    fn get_texture_id(&self) -> i32 {
        42
    }
}

struct Dc {
    log: Rc<Cell2<Vec<String>>>,
    bool28: bool,
    mv: Matrix4,
    tex: Cell2<Vec<Matrix4>>,
}
impl Dc {
    fn push(&self, s: String) {
        self.log.borrow_mut().push(s);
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
        self.push(format!("SetTexture binding {id} frame {frame} stage {stage}"));
    }
}
impl TerrainRenderContext for Dc {
    fn depth_offset(&self) -> i32 {
        7
    }
    fn set_depth_offset(&self, v: i32) {
        self.push(format!("SetDepthOffset {v}"));
    }
    fn set_render_state(&self, rs: &PackedRenderState) {
        self.push(format!("SetRenderState {:x}", rs.state));
    }
    fn set_tex_filtering(&self, a: i32, b: i32, s: i32) {
        self.push(format!("SetTexFiltering {a} {b} {s}"));
    }
    fn set_tex_wrap_modes(&self, a: i32, b: i32, s: i32) {
        self.push(format!("SetTexWrapModes {a} {b} {s}"));
    }
    fn enable_texture_state_flag(&self, on: bool, s: i32) {
        self.push(format!("EnableTextureStateFlag {on} {s}"));
    }
    fn reset_model_view_transform(&self) {
        self.push("ResetModelViewTransform".into());
    }
    fn driver(&self) -> Rc<dyn Object> {
        OverlayManager::new()
    }
    fn set_vertex_buffer(&self, _: i32, _: u32, _: crate::terrain_view3_d::TerrainVerts) {
        unreachable!()
    }
    fn set_local_quad(&self, _: &[crate::terrain_view3_d::ViewPoint; 4]) {
        unreachable!()
    }
    fn set_index_buffer(&self, _: u32, _: crate::terrain_view3_d::TerrainIndices) {
        unreachable!()
    }
    fn draw_prims_indexed(&self, _: i32, _: i32, _: i32) {
        unreachable!()
    }
    fn draw_prims(&self, _: i32, _: i32, _: u32, _: crate::terrain_view3_d::TerrainVerts) {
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
    fn render_terrain_flag(&self) -> bool {
        unreachable!()
    }
    fn water_pass(&self) -> bool {
        unreachable!()
    }
    fn render_property_bool(&self, i: u32) -> bool {
        i == DC_BOOL_DECALS || i == DC_BOOL_SHADOWS || (i == DC_BOOL_28 && self.bool28)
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
        self.mv
    }
}
impl OverlayDrawContext for Dc {
    fn set_transparency(&self, a: f32) {
        self.push(format!("SetTransparency {a}"));
    }
    fn reset_transparency(&self) {
        self.push("ResetTransparency".into());
    }
    fn set_shade(&self, c: &Vector3) {
        self.push(format!("SetShade {}", c.x));
    }
    fn set_self_lit_shade(&self, c: &Vector3) {
        self.push(format!("SetSelfLitShade {}", c.x));
    }
    fn reset_shade(&self) {
        self.push("ResetShade".into());
    }
    fn driver_enable(&self, s: u32) {
        self.push(format!("Enable {s}"));
    }
    fn driver_disable(&self, s: u32) {
        self.push(format!("Disable {s}"));
    }
    fn driver_is_enabled(&self, _: u32) -> bool {
        false
    }
    fn set_texture(&self, id: i32, s: i32) {
        self.push(format!("SetTexture id {id} stage {s}"));
    }
    fn set_tex_color(&self, c: &[f32; 4]) {
        self.push(format!("SetTexColor {} {}", c[0], c[3]));
    }
    fn enable_alpha_test_flag(&self, on: bool) {
        self.push(format!("EnableAlphaTestFlag {on}"));
    }
    fn set_alpha_func(&self, f: i32, r: f32) {
        self.push(format!("SetAlphaFunc {f} {r}"));
    }
    fn set_tex_combiner(&self, c: &[u8], s: i32) {
        self.push(format!("SetTexCombiner {:x} {s}", c[0]));
    }
}

fn overlay(slot: u32, flags: u64, binding: Option<u32>, text: Option<Rc<dyn CachedStringTextureInterface>>) -> Overlay {
    let mut o = Overlay::new();
    o.slot = slot;
    o.flags = flags;
    o.alpha = 0.5;
    o.color = Vector3 { x: 0.25, y: 0.0, z: 0.0 };
    o.draw_mode = 1;
    o.binding = binding.map(|id| Rc::new(TextureBindingRef::standalone(vec![(id)])));
    o.string_texture = StringTexture(text);
    o
}

/// Draws overlays with the two gating flags set, so the rect draw path only calls the view's water-surface subset draw in view frustum. A fresh view has no rows, so there are no draw calls.
/// Overlays: a decal with a string texture (flags 0x91), a free slot, a decal with a binding and flag 0x20 (0x31), a shadow (flags 9, binding 9).
#[test]
fn draw_overlays_call_sequence() {
    let rd = Rc::new(Renderer(Rc::new(Lighting)));
    ctx().set_renderer(Some(rd as Rc<dyn av_iface::Render3DInterface>));
    let txt: Rc<dyn CachedStringTextureInterface> = Rc::new(Text);
    let m = OverlayManager::new();
    {
        let mut s = m.st.borrow_mut();
        s.no_grid = true;
        s.redisplay_flag = true;
        s.draw_states = (0..5).map(|i| [0x100 + i, 0]).collect();
        s.overlay_texture = Some(Rc::new(TextureBindingRef::standalone(vec![(77u32)])));
        s.overlays.items = vec![
            overlay(u32::MAX, 0x91 | 0x40, None, Some(txt.clone())),
            overlay(0, 0x91, Some(1), None),
            overlay(u32::MAX, 0x31, Some(5), None),
            overlay(u32::MAX, 9, Some(9), None),
        ];
    }
    let mv = Matrix4 { m: [[2.0, 0.0, 0.0, 0.0], [0.0, 0.0, 4.0, 0.0], [0.0, 1.0, 0.0, 0.0], [3.0, -5.0, 6.0, 1.0]] };
    let dc = Dc { log: Rc::default(), bool28: false, mv, tex: Cell2::new(Vec::new()) };
    let view = TerrainView3D::new();
    assert!(m.update(&view, &dc));
    let want = [
        "ResetModelViewTransform", // cpp:431 ResetModelViewTransform, GetModelViewMatrix
        // DrawDecals (cpp.c:147): SetDepthOffset(2); overlay 0: self-lit (flag 0x40), string texture
        "SetDepthOffset 2",
        "SetTransparency 0.5",
        "SetSelfLitShade 0.25",
        "EnableVertexColors false false",
        "SetRenderState 101",
        "SetTexture id 42 stage 0",
        "SetTexFiltering 1 7 0",
        "SetTexWrapModes 2 2 0", // flags 0xd1: neither 0x20 nor 2 (cpp.c:147 L10072abfb)
        "SetTexTransform4 0",
        // overlay 2: shade, binding 5, flag 0x20 -> wraps (3, 2)
        "SetTransparency 0.5",
        "SetShade 0.25",
        "EnableVertexColors true false",
        "SetRenderState 101",
        "SetTexture binding 5 frame 0 stage 0",
        "SetTexFiltering 1 7 0",
        "SetTexWrapModes 3 2 0",
        "SetTexTransform4 0",
        "ResetTransparency",
        "ResetShade",
        "EnableVertexColors true true",
        // Draws the rough shadows: sets render state 4 and state 7, then the shadow parameters,
        // the saved state at the combiner, and the texture color.
        "SetRenderState 104",
        "Enable 7",
        "SetTexColor 0 0.5",
        "EnableAlphaTestFlag true",
        "SetAlphaFunc 6 0.125",
        "SetTexture binding 77 frame 0 stage 0",
        "SetTexFiltering 1 1 0",
        "SetTexWrapModes 2 2 0",
        "SetTexCombiner 1 0",
        "SetDepthOffset 3",
        "SetTexTransform4 0",
        "Disable 7",
        // Tail of the overlay drawing: clears the texture transform, then restores the saved depth
        // offset.
        "ClearTexTransform 0",
        "SetDepthOffset 7",
    ];
    let want: Vec<String> = want.iter().map(std::string::ToString::to_string).collect();
    assert_eq!(*dc.log.borrow(), want);
    let s = m.st.borrow();
    assert_eq!((s.decal_count, s.shadow_count, s.vbe_state), (2, 1, 0));
    // The matrix handed to DrawDecals is the inverse of the model-view matrix.
    let inv = dc.tex.borrow()[0];
    let o0 = s.overlays.items[0].transform;
    let back = mat_mul(&mat_mul(&mv, &inv), &o0);
    for i in 0..4 {
        for j in 0..4 {
            assert!((back.m[i][j] - o0.m[i][j]).abs() < 1e-5, "{i} {j}");
        }
    }
}

/// `DrawOverlays` returns first thing without the grid when bool 28 is set (cpp:431).
#[test]
fn draw_overlays_skips_without_grid_and_bool_28() {
    let m = OverlayManager::new();
    m.st.borrow_mut().no_grid = true;
    let dc = Dc { log: Rc::default(), bool28: true, mv: Matrix4 { m: [[0.0; 4]; 4] }, tex: Cell2::new(Vec::new()) };
    m.draw_overlays(&TerrainView3D::new(), &dc);
    assert!(dc.log.borrow().is_empty());
}

/// The early -1 returns of the Add* functions (cpp:629, cpp:1323, cpp:1568, cpp.c:63).
#[test]
fn add_functions_early_returns() {
    let m = OverlayManager::new();
    let p = Vector2 { x: 1.0, y: 2.0 };
    assert_eq!(m.add_decal_full(None, None, &p, 1.0, 0.0), -1);
    m.st.borrow_mut().shadow_mode = 0;
    let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    assert_eq!(m.add_shadow_decal_key_impl(&key, &p, 1.0, 0.0, false), -1);
    let b = BoundingBox::default();
    let xf = Transform::default();
    assert_eq!(m.add_shadow_impl(None, 0, &[], &[], &b, &xf), u32::MAX);
    let r = GridRect { x1: 0, y1: 0, x2: 1, y2: 1 };
    assert_eq!(m.add_overlay_binding(None, &r, &Matrix4 { m: [[0.0; 4]; 4] }, 8), u32::MAX);
}

/// `binding_rc`: the overlay's reference is an `AddRef` of the same TextureBindingRef.
#[test]
fn binding_rc_round_trip() {
    let b = TextureBindingRef::standalone(vec![3]);
    let r = binding_rc(&b);
    assert_eq!(*r, b);
    assert_eq!(b.ref_count(), 2);
    drop(r);
    assert_eq!(b.ref_count(), 1);
}

/// A lighting manager with shadow strength 0.5 and alpha reference 0.25, whose strength at a location falls below the
/// drawing threshold east of x = 100.
struct FineLighting;
impl Object for FineLighting {}
impl av_iface::FakeLightingManagerInterface for FineLighting {
    fn get_shadow_params(&self, a: &mut f32, b: &mut f32, _: &mut Vector3) {
        *a = 0.5;
        *b = 0.25;
    }
    fn get_shadow_strength_from_location(&self, at: &Vector2) -> f32 {
        if at.x < 100.0 { 0.75 } else { 0.05 }
    }
}

/// Logs the rects the passes draw into the draw context's log until it drops.
struct RectLog;
impl RectLog {
    fn into(dc: &Dc) -> Self {
        let log = dc.log.clone();
        rect_hook::set(move |name, r| log.borrow_mut().push(format!("{name} {} {} {} {}", r.x1, r.y1, r.x2, r.y2)));
        Self
    }
}
impl Drop for RectLog {
    fn drop(&mut self) {
        rect_hook::clear();
    }
}

fn shadow(slot: u32, flags: u64, binding: u32, x: i32) -> Overlay {
    let mut o = overlay(slot, flags, Some(binding), None);
    o.rect = GridRect { x1: x, y1: 2, x2: x + 3, y2: 4 };
    o
}

/// Overlays mixing what each pass draws and skips: decals (one self-lit, one with wraps 3/3, one with wraps 3/2, one
/// that only the 0x91 mask drops), shadows (one with wraps 3/3, one too faint at its location), and a free slot.
fn mixed_overlays() -> Vec<Overlay> {
    let txt: Rc<dyn CachedStringTextureInterface> = Rc::new(Text);
    let mut decal_lit = overlay(u32::MAX, 0x91 | 0x40, None, Some(txt));
    decal_lit.rect = GridRect { x1: 1, y1: 1, x2: 2, y2: 2 };
    let mut decal_wrap = overlay(u32::MAX, 0x91 | 2, Some(3), None);
    decal_wrap.alpha = 0.75;
    decal_wrap.draw_mode = 2;
    let mut decal_unmasked = overlay(u32::MAX, 0x11, Some(4), None);
    decal_unmasked.color = Vector3 { x: 0.5, y: 0.0, z: 0.0 };
    vec![
        decal_lit,
        shadow(u32::MAX, 9, 6, 4),
        overlay(0, 0x91, Some(1), None),
        decal_wrap,
        shadow(u32::MAX, 9 | 2, 7, 10),
        decal_unmasked,
        shadow(0, 9, 8, 0),
        shadow(u32::MAX, 9, 9, 1),
        overlay(u32::MAX, 0x31, Some(5), None),
    ]
}

fn manager_with(items: Vec<Overlay>, quality: i32) -> Rc<OverlayManager> {
    let m = OverlayManager::new();
    let mut s = m.st.borrow_mut();
    s.draw_states = (0..5).map(|i| [0x100 + i, 0]).collect();
    s.overlay_texture = Some(Rc::new(TextureBindingRef::standalone(vec![77u32])));
    s.shadow_quality = quality;
    s.cell_width = 16.0;
    s.overlays.items = items;
    drop(s);
    m
}

fn identity() -> Matrix4 {
    Matrix4 { m: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]] }
}

/// Behaviour: the decal pass sets, for every decal it draws, transparency, shade or self-lit shade with vertex
/// colours, its draw state, texture, filtering (1, 7), wraps by flags and the texture matrix, then draws its rect;
/// free slots, shadows and (with bool 28) decals without flag 0x80 are skipped without a call, and the count is the
/// number drawn.
/// Why: `DrawDecals` sets the whole state per decal; the transparency call is what draws the previous decal's queued
/// triangles (the driver flushes its queue there) before the next texture and wraps are bound.
#[test]
fn decal_pass_sets_every_decals_state_and_skips_the_others() {
    let m = manager_with(mixed_overlays(), 3);
    let list: Vec<u32> = (0..9).collect();
    for (bool28, drawn) in [(false, 4), (true, 2)] {
        let dc = Dc { log: Rc::default(), bool28, mv: identity(), tex: Cell2::new(Vec::new()) };
        let _rects = RectLog::into(&dc);
        m.draw_decals(&identity(), &TerrainView3D::new(), &dc, &list);
        let per_decal = |alpha: &str, shade: &str, colors: bool, state: u32, tex: &str, wrap: &str, rect: &str| {
            [
                format!("SetTransparency {alpha}"),
                shade.to_string(),
                format!("EnableVertexColors {colors} false"),
                format!("SetRenderState {state:x}"),
                tex.to_string(),
                "SetTexFiltering 1 7 0".to_string(),
                format!("SetTexWrapModes {wrap} 0"),
                "SetTexTransform4 0".to_string(),
                format!("DrawRect {rect}"),
            ]
        };
        let mut want = vec!["SetDepthOffset 2".to_string()];
        want.extend(per_decal(
            "0.5",
            "SetSelfLitShade 0.25",
            false,
            0x101,
            "SetTexture id 42 stage 0",
            "2 2",
            "1 1 2 2",
        ));
        want.extend(per_decal(
            "0.75",
            "SetShade 0.25",
            true,
            0x102,
            "SetTexture binding 3 frame 0 stage 0",
            "3 3",
            "0 0 0 0",
        ));
        if !bool28 {
            want.extend(per_decal(
                "0.5",
                "SetShade 0.5",
                true,
                0x101,
                "SetTexture binding 4 frame 0 stage 0",
                "2 2",
                "0 0 0 0",
            ));
            want.extend(per_decal(
                "0.5",
                "SetShade 0.25",
                true,
                0x101,
                "SetTexture binding 5 frame 0 stage 0",
                "3 2",
                "0 0 0 0",
            ));
        }
        want.extend(["ResetTransparency", "ResetShade", "EnableVertexColors true true"].map(String::from));
        assert_eq!(*dc.log.borrow(), want, "bool 28 {bool28}");
        assert_eq!(m.st.borrow().decal_count, drawn, "bool 28 {bool28}");
    }
}

/// Behaviour: the fine shadow pass, in both shadow qualities, sets up the shadow stages once, then for every used
/// shadow overlay (flags 9) sets its texture matrices (and, below quality 4, its binding, wraps by flag 0xa, and the
/// alpha reference and colour for the strength at its centre), skips one too faint there before drawing, draws the
/// rest and counts them; decals and free slots are skipped without a call.
/// Why: `DrawShadows` reads each shadow's strength at its rect's centre and drops those under 0.05.
#[test]
fn fine_shadow_pass_draws_each_shadow_with_its_strength() {
    let rd = Rc::new(Renderer(Rc::new(FineLighting)));
    ctx().set_renderer(Some(rd as Rc<dyn av_iface::Render3DInterface>));
    let list: Vec<u32> = (0..9).collect();
    for quality in [3, 4] {
        let m = manager_with(mixed_overlays(), quality);
        let dc = Dc { log: Rc::default(), bool28: false, mv: identity(), tex: Cell2::new(Vec::new()) };
        let _rects = RectLog::into(&dc);
        m.draw_shadows(&identity(), &TerrainView3D::new(), &dc, &list);
        let log = dc.log.borrow().clone();
        let golden: Vec<&str> =
            if quality == 4 { GOLDEN_FINE_SHADOWS_Q4.to_vec() } else { GOLDEN_FINE_SHADOWS_Q3.to_vec() };
        assert_eq!(log, golden, "quality {quality}");
        assert_eq!(m.st.borrow().shadow_count, if quality == 4 { 3 } else { 2 }, "quality {quality}");
    }
}

/// The fine shadow pass below quality 4 over [`mixed_overlays`]: binding 7 (centre x 184) is too faint to draw.
const GOLDEN_FINE_SHADOWS_Q3: [&str; 31] = [
    "SetRenderState 104",
    "SetTexColor 0 0.5",
    "EnableAlphaTestFlag true",
    "SetAlphaFunc 6 0.125",
    "SetTexFiltering 1 1 0",
    "SetTexCombiner 1 0",
    "EnableTextureStateFlag true 1",
    "SetTexture binding 77 frame 0 stage 1",
    "SetTexFiltering 0 0 1",
    "SetTexWrapModes 2 2 1",
    "SetTexCombiner 1 1",
    "SetDepthOffset 3",
    "SetTexture binding 6 frame 0 stage 0",
    "SetTexWrapModes 3 3 0",
    "SetTexTransform4 0",
    "SetTexTransform4 1",
    "SetAlphaFunc 6 0.09375",
    "SetTexColor 0 0.375",
    "DrawRect 4 2 7 4",
    "SetTexture binding 7 frame 0 stage 0",
    "SetTexWrapModes 3 3 0",
    "SetTexTransform4 0",
    "SetTexTransform4 1",
    "SetTexture binding 9 frame 0 stage 0",
    "SetTexWrapModes 3 3 0",
    "SetTexTransform4 0",
    "SetTexTransform4 1",
    "SetAlphaFunc 6 0.09375",
    "SetTexColor 0 0.375",
    "DrawRect 1 2 4 4",
    "EnableTextureStateFlag false 1",
];
/// The fine shadow pass at quality 4 over [`mixed_overlays`]: every shadow is drawn, one texture for all.
const GOLDEN_FINE_SHADOWS_Q4: [&str; 19] = [
    "SetRenderState 104",
    "SetTexColor 0 0.5",
    "EnableAlphaTestFlag true",
    "SetAlphaFunc 6 0.125",
    "SetTexFiltering 1 1 0",
    "SetTexCombiner 1 0",
    "EnableTextureStateFlag true 0",
    "SetTexture binding 77 frame 0 stage 0",
    "SetTexFiltering 0 0 0",
    "SetTexWrapModes 2 2 0",
    "SetTexCombiner 1 0",
    "SetDepthOffset 3",
    "SetTexTransform4 0",
    "DrawRect 4 2 7 4",
    "SetTexTransform4 0",
    "DrawRect 10 2 13 4",
    "SetTexTransform4 0",
    "DrawRect 1 2 4 4",
    "EnableTextureStateFlag false 1",
];

/// Behaviour: the rough shadow pass sets draw state 4, turns driver state 7 on (and off again at the end when it was
/// off), sets the shadow parameters and the overlay texture on stage 0 once, then for every used shadow (flags 9) sets
/// the texture matrix `inv * shadow matrix` and draws its rect; decals and free slots are skipped without a call, and
/// the count is the number drawn.
/// Why: `DrawShadowsRough` projects every shadow through the one overlay texture with its second matrix.
#[test]
fn rough_shadow_pass_draws_every_shadow_through_its_second_matrix() {
    let rd = Rc::new(Renderer(Rc::new(FineLighting)));
    ctx().set_renderer(Some(rd as Rc<dyn av_iface::Render3DInterface>));
    let mut items = mixed_overlays();
    for (i, o) in items.iter_mut().enumerate() {
        o.transform2 = identity();
        o.transform2.m[3][0] = i as f32;
        o.transform2.m[0][1] = 0.5;
    }
    let m = manager_with(items, 3);
    let mut inv = identity();
    inv.m[0][0] = 2.0;
    inv.m[3][1] = -1.0;
    let list: Vec<u32> = (0..9).collect();
    let dc = Dc { log: Rc::default(), bool28: false, mv: identity(), tex: Cell2::new(Vec::new()) };
    let rects = RectLog::into(&dc);
    m.draw_shadows_rough(&inv, &TerrainView3D::new(), &dc, &list);
    drop(rects);
    assert_eq!(
        *dc.log.borrow(),
        [
            "SetRenderState 104",
            "Enable 7",
            "SetTexColor 0 0.5",
            "EnableAlphaTestFlag true",
            "SetAlphaFunc 6 0.125",
            "SetTexture binding 77 frame 0 stage 0",
            "SetTexFiltering 1 1 0",
            "SetTexWrapModes 2 2 0",
            "SetTexCombiner 1 0",
            "SetDepthOffset 3",
            "SetTexTransform4 0",
            "DrawRect 4 2 7 4",
            "SetTexTransform4 0",
            "DrawRect 10 2 13 4",
            "SetTexTransform4 0",
            "DrawRect 1 2 4 4",
            "Disable 7",
        ]
    );
    let shadows = [1usize, 4, 7];
    let expected: Vec<Matrix4> = shadows
        .iter()
        .map(|&i| {
            let mut t = inv;
            t.mul_assign_matrix(&m.st.borrow().overlays.items[i].transform2);
            t
        })
        .collect();
    assert_eq!(*dc.tex.borrow(), expected);
    assert_eq!(m.st.borrow().shadow_count, 3);
}
