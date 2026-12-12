use crate::free_camera::CameraMode;
use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use graphic::wgpu_driver::render::retained::StaticSlotReplay;
use std::cell::RefCell;
use std::sync::{Mutex, MutexGuard};

use av_iface::Vector2;
use framework::random::Random;

/// The fixed seed for the shake random number generator, `0x58`.
pub const SHAKE_RANDOM_SEED: u32 = 0x58;

/// Profiling results record: a byte at offset 0, a 64-bit value at offset 8 and a 32-bit value at offset 16, all zeroed at initialisation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProfilingResults {
    pub flag_0: u8,
    pub value_8: u64,
    pub steps_per_second_bits: u32,
}

/// The vectors and the profiling block of the unit.
#[derive(Default)]
pub struct RenderStatics {
    pub profiling_results: ProfilingResults,
    /// Random shake offsets, stored as a `Vec` of `Vector2`.
    pub shake_table_random: Vec<Vector2>,
    /// Sine-based shake offsets for the Y axis, stored as a `Vec` of `Vector2`.
    pub shake_table_sine_y: Vec<Vector2>,
    /// This exists only in Avenue (B0444): the model background loader swapped models on screen
    /// since the last draw (see [`port_note_zoom_load_batch`]).
    pub port_zoom_load_batch: bool,
    /// This exists only in Avenue (B0444): the camera panned (`DoTranslatedViewUpdate`) since the
    /// loader's last tick
    /// (see [`port_note_pan_frame`]).
    pub port_pan_frame: bool,
}

/// This exists only in Avenue (B0444): above this many dirty rectangles queued by one zoom-load
/// batch, the draw
/// redraws the whole view once instead of one partial update and backing-store save per rectangle.
pub const PORT_ZOOM_BATCH_DIRTY_RECTS: usize = 4;

/// This exists only in Avenue (B0444): the model background loader committed a staged screen of
/// model swaps in this
/// tick (live play only; `ModelBackgroundLoader::port_stage_commit`). The next draw takes it
/// ([`Render3D::port_collapse_zoom_load_dirty_rects`]) and redraws the view once.
pub fn port_note_zoom_load_batch() {
    with_statics(|s| s.port_zoom_load_batch = true);
}

/// This exists only in Avenue (B0444): takes the signal of [`port_note_zoom_load_batch`].
pub fn port_take_zoom_load_batch() -> bool {
    with_statics(|s| std::mem::take(&mut s.port_zoom_load_batch))
}

/// Records that the current frame panned the camera. The model background loader's next tick takes this flag and yields, so it never lengthens a pan frame (measured: 3.6 ms pan frames went to 33-47 ms when the loader ran during them, and a trackpad pan sends no ScrollBegin/ScrollEnd to suspend it). A tick with no pan since the previous one finds the flag clear and loads again.
pub fn port_note_pan_frame() {
    with_statics(|s| s.port_pan_frame = true);
}

/// This exists only in Avenue (B0444): takes the signal of [`port_note_pan_frame`].
pub fn port_take_pan_frame() -> bool {
    with_statics(|s| std::mem::take(&mut s.port_pan_frame))
}

thread_local! {
    /// Unlike the original game, which keeps these as process globals, this is per thread (only the
    /// game thread touches them), built at first use.
    static STATICS: RefCell<RenderStatics> = RefCell::new(RenderStatics::default());
}

/// Access to the statics above.
pub fn with_statics<R>(f: impl FnOnce(&mut RenderStatics) -> R) -> R {
    STATICS.with(|s| f(&mut s.borrow_mut()))
}

/// Shake random number generator, constructed from the fixed seed `0x58`.
static SHAKE_RANDOM: Mutex<Option<Random>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Random>> {
    SHAKE_RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Runs the closure with exclusive access to the shake random generator. Calls are sequential, in the order they are made.
pub fn with_s_shake_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    let mut g = lock();
    f(g.get_or_insert_with(|| Random::new(SHAKE_RANDOM_SEED)))
}

/// Runs static initialisation for this module. The grid element allocator needs no setup in Rust. The profiling results are zeroed, both shake tables start as empty vectors, and the shake random generator is built once with seed `0x58`. Header constants are defined once, where their types live.
pub fn static_init() {
    with_statics(|s| *s = RenderStatics::default());
    *lock() = Some(Random::new(SHAKE_RANDOM_SEED));
}

// ===================================================================================
// Render3D (R8-O0-07a; the rest of the class comes with R8-O0-07b and later fichas)
// ===================================================================================

use std::cell::Cell;
use std::rc::{Rc, Weak};

use av_iface::*;

/// Interface ID of the message-target sub-object returned by interface queries.
pub const IID_3_D_RENDER_MESSAGE_TARGET: u32 = 0x452294aa;
/// Class ID of this renderer. Interface queries for it return the object itself (offset 0).
pub const CLSID_3_D_RENDER: u32 = 0xe9c622d8;
/// Interface ID handed to the generic read helper when deserialising the camera control.
pub const IID_CAMERA_CONTROL_SERIAL: u32 = 0xc9c628ec;
/// Key (type, group, instance) of the exemplar holding the render properties.
pub const RENDER_PROPERTIES_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534284a, group_id: 0x690f693f, instance_id: 0x4a639ef2 };
/// First of the 11 highlight-colour properties (0xea639fb1..0xea639fbb, `ReadProperties`).
pub const PROP_HIGHLIGHT_COLOR_0: u32 = 0xea639fb1;

/// The `DrawContext` calls Render3D makes ([`DrawContextRef`] implements them over the
/// context).
pub trait RenderDrawContext {
    /// The zoom (1..5) the shake damping and the backing store compare against.
    fn zoom(&self) -> i32;
    /// This exists only in Avenue. Reads the rotation (0..3) `SetZoomAndRotationFields` writes: the
    /// retained static scene's
    /// slot key ([`port_static_slot_key`]).
    fn port_rotation(&self) -> i32 {
        0
    }
    /// `DrawContext::SetHighlightColor(int`, Vector4 const&).
    fn set_highlight_color(&self, index: u32, color: &[f32; 4]);
    /// `DrawContext::SetLighting(bool)`.
    fn set_lighting(&self, on: bool);
    /// `DrawContext::SetCamera(Camera`*).
    fn set_camera(&self, camera: Option<&Rc<dyn RenderCamera>>);
    /// `DrawContext::SetModelViewTransformChanged()`.
    fn set_model_view_transform_changed(&self);
    /// `DrawContext::EnableColorMaskFlag(bool)`.
    fn enable_color_mask_flag(&self, on: bool);
    /// `DrawContext::EnableDepthMaskFlag(bool)`.
    fn enable_depth_mask_flag(&self, on: bool);
    /// `DrawContext::EnableDepthTestFlag(bool)`.
    fn enable_depth_test_flag(&self, on: bool);
    /// `DrawContext::EnableTextureStateFlag(bool`, int).
    fn enable_texture_state_flag(&self, on: bool, stage: i32);
    /// `DrawContext::SetDepthFunc(int)`.
    fn set_depth_func(&self, func: i32);
    /// `DrawContext::DrawPrims(eGDPrimType`, eGDVertexFormat, unsigned int, void const*).
    fn draw_prims(&self, prim: u32, format: u32, count: u32, vertices: &[u8]);
    /// `DrawContext::SetTexture(unsigned` int, int).
    fn set_texture(&self, texture: u32, stage: i32);
    /// The reason code of the last full view update.
    fn set_view_update_reason(&self, reason: i32);
    /// Zoom is stored in two fields, and rotation in another.
    fn set_zoom_and_rotation_fields(&self, zoom: i32, rotation: i32);
    /// The draw phase (`DrawStaticView` 1, `UpdateViewportRect` 0/2, `DoTranslatedViewUpdate` 3/5,
    /// `DrawDynamicView` 4).
    fn set_draw_phase(&self, phase: i32);
    /// The draw pass the models see (0..11).
    fn pass(&self) -> u32;
    fn set_pass(&self, pass: u32);
    /// `DrawContext::SetDefaultRenderStateUnilaterally()`.
    fn set_default_render_state_unilaterally(&self);
    /// `DrawContext::SetFog(bool`, float const*, float, float).
    fn set_fog(&self, on: bool, color: Option<&[f32; 4]>, start: f32, end: f32);
    /// Reports whether lighting is enabled on the draw context. Used when clearing the viewport.
    fn get_lighting(&self) -> bool {
        unreachable!("SC4DrawContext::GetLighting on this draw context")
    }
    /// `DrawContext::EnableBlendStateFlag(bool)` (`ClearViewport`).
    fn enable_blend_state_flag(&self, on: bool) {
        let _ = on;
        unreachable!("SC4DrawContext::EnableBlendStateFlag on this draw context")
    }
    /// `DrawContext::EnableAlphaTestFlag(bool)` (`ClearViewport`).
    fn enable_alpha_test_flag(&self, on: bool) {
        let _ = on;
        unreachable!("SC4DrawContext::EnableAlphaTestFlag on this draw context")
    }
    /// `DrawContext::SetTexEnvMode(int`, int) (`ClearViewport`).
    fn set_tex_env_mode(&self, mode: i32, stage: i32) {
        let _ = (mode, stage);
        unreachable!("SC4DrawContext::SetTexEnvMode on this draw context")
    }
    /// Sets texture filtering on the draw context from two filter parameters and a texture stage.
    fn set_tex_filtering(&self, a: i32, b: i32, stage: i32) {
        let _ = (a, b, stage);
        unreachable!("SC4DrawContext::SetTexFiltering on this draw context")
    }
    /// `DrawContext::SetTexWrapModes(eGDTextureParam`, eGDTextureParam, int).
    fn set_tex_wrap_modes(&self, s: i32, t: i32, stage: i32) {
        let _ = (s, t, stage);
        unreachable!("SC4DrawContext::SetTexWrapModes on this draw context")
    }
    /// Sets how a translucent draw mixes into the frame: the factors of the source and destination colours (0 zero,
    /// 1 one, 4 source alpha, 5 one minus source alpha).
    fn set_blend_func(&self, src: i32, dst: i32) {
        let _ = (src, dst);
        unreachable!("SC4DrawContext::SetBlendFunc on this draw context")
    }
    /// Picks the view object hit by a ray, with this context.
    fn pick_view_object(
        &self,
        object: &Rc<dyn ViewObject3DInterface>,
        start: &[f32; 3],
        dir: &[f32; 3],
        hit: &mut [f32; 3],
    ) -> bool {
        let _ = (object, start, dir, hit);
        unreachable!("cISC4ViewObject3D::Pick through this draw context")
    }
    /// Picks the terrain view hit by a ray, also reporting water, with this context.
    fn pick_terrain_view(
        &self,
        view: &Rc<dyn TerrainViewInterface>,
        start: &[f32; 3],
        dir: &[f32; 3],
        hit: &mut [f32; 3],
        water: bool,
    ) -> bool {
        let _ = (view, start, dir, hit, water);
        unreachable!("cISTETerrainView::Pick through this draw context")
    }
    /// `DrawContext::SetDepthOffset(int)`.
    fn set_depth_offset(&self, offset: i32);
    /// The terrain and its view, set when the city is ready.
    fn set_terrain(&self, terrain: Option<Rc<dyn TerrainInterface>>, view: Option<Rc<dyn TerrainViewInterface>>);
    /// This exists only in Avenue. The world origin premultiplied into the camera view while a
    /// neighbouring city of the region is drawn in its own local metres (see
    /// `DrawContext::set_world_origin`). `None` is the original's view. Contexts that never draw
    /// region tiles ignore it.
    fn set_world_origin(&self, origin: Option<[f32; 3]>) {
        let _ = origin;
    }
    /// The draw phase last set with [`Self::set_draw_phase`].
    fn draw_phase(&self) -> i32 {
        0
    }
    /// This exists only in Avenue. The context as the terrain view draws with it, so a neighbouring city of the
    /// region is drawn by the same terrain code as the open city; `None` for contexts that cannot draw terrain.
    fn terrain_render_context(&self) -> Option<&dyn av_terrain::terrain_view3_d::TerrainRenderContext> {
        None
    }
    /// This exists only in Avenue. The terrain and terrain view last set with [`Self::set_terrain`], so a
    /// neighbouring city's draw can set its own and put the open city's back afterwards.
    fn terrain_pair(&self) -> (Option<Rc<dyn TerrainInterface>>, Option<Rc<dyn TerrainViewInterface>>) {
        (None, None)
    }
    /// This exists only in Avenue. The context as the overlay managers draw with it, so a neighbouring city's
    /// shadows, decals and lot textures are drawn by the same overlay code; `None` for contexts that cannot.
    fn overlay_render_context(&self) -> Option<&dyn av_terrain::overlay_manager::OverlayDrawContext> {
        None
    }
    /// Draws the model with this context, returning the int the model answers (2 = draw me again in
    /// the next pass).
    /// av_iface's `draw` takes the context as `&mut dyn Any` and returns bool, which loses the 2;
    /// the context port does it.
    fn draw_model(&self, model: &Rc<dyn ModelInstanceInterface>, translucent: bool) -> i32;
    /// Updates the view object with this context.
    fn update_view_object(&self, object: &Rc<dyn ViewObject3DInterface>);
}

/// The Camera methods Render3D calls, implemented by [`CameraRef`] over the shared
/// `Rc<RefCell<Camera>>` (and by the tests' fakes).
pub trait RenderCamera {
    /// Sets the camera subview to the given x, y, width and height (floats).
    fn set_subview(&self, x: f32, y: f32, width: f32, height: f32);
    /// Clears the camera subview.
    fn clear_subview(&self);
    /// Sets the camera depth size.
    fn set_depth_size(&self, depth: f32);
    /// Returns the camera's projection state.
    fn get_projection_state(&self) -> i32;
    /// Returns the camera's view state.
    fn get_view_state(&self) -> i32;
    /// Gets the eye ray through the given screen point into `origin` and `dir`, returning a bool.
    fn get_eye_ray(&self, screen: &Vector2, origin: &mut Vector3, dir: &mut Vector3) -> bool;
    /// The Camera object itself (av_iface's `Camera`), for `DrawContext::SetCamera`.
    fn camera_rc(&self) -> Option<Rc<RefCell<Camera>>> {
        None
    }
}

/// `ViewUtilities` as Render3D reads it (`crate::view_utilities`, implemented below).
pub trait RenderViewUtilities {
    /// `ViewUtilities::RayIntersectsGroundPlane(float` const*, float const*, float*).
    fn ray_intersects_ground_plane(&self, origin: &[f32; 3], dir: &[f32; 3], out: &mut [f32; 3]) -> bool;
    /// The view centre (x, z) the shake falloff measures from.
    fn view_center_xz(&self) -> (f32, f32);
    /// The rotation (0..3).
    fn rotation(&self) -> i32;
    /// `ViewUtilities::ProjectPointToFixedViewCoordinates(float`*).
    fn project_point_to_fixed_view_coordinates(&self, p: &mut [f32; 3]);
    /// `ViewUtilities::ProjectBoundingBoxToViewportRectangle(float` const*, float const*, int*, int*).
    fn project_bounding_box_to_viewport_rectangle(
        &self,
        min: &[f32; 3],
        max: &[f32; 3],
        lo: &mut [i32; 2],
        hi: &mut [i32; 2],
    );
    /// `ViewUtilities::BuildDrawFrustumDataFromViewportRect(int` const*, int const*).
    fn build_draw_frustum_data_from_viewport_rect(&self, p0: &[i32; 2], p1: &[i32; 2]);
    /// `ViewUtilities::ProjectPointFromViewportCoordinatesToFixedViewCoordinates(float`*).
    fn project_point_from_viewport_coordinates_to_fixed_view_coordinates(&self, p: &mut [f32; 3]);
    /// `ViewUtilities::UnProjectPointFromViewportCoordinatesToWorldCoordinates(float`*).
    fn unproject_point_from_viewport_coordinates_to_world_coordinates(&self, p: &mut [f32; 3]);
    /// `ViewUtilities::ProjectPointToViewportZ(float` const*).
    fn project_point_to_viewport_z(&self, p: &[f32; 3]) -> f32;
    /// The viewport width and height (int).
    fn viewport_size(&self) -> [i32; 2];
    /// The viewport rectangle of the draw frustum.
    fn draw_frustum_viewport_rect(&self) -> [i32; 4];
    /// The city size in metres.
    fn set_city_size(&self, x: f32, z: f32);
    /// The zoom level, a byte used as a shift count when computing the visible terrain metrics.
    fn zoom(&self) -> i32;
    /// Visible terrain metrics: centre x, y and z, half size, min x, min z, max x and max z.
    fn visible_terrain_metrics(&self) -> [f32; 8];
    /// Writes the visible terrain metrics (see `visible_terrain_metrics`).
    fn set_visible_terrain_metrics(&self, m: [f32; 8]);
    /// Projects a point in place into viewport coordinates.
    fn project_point_to_viewport_coordinates(&self, p: &mut [f32; 3]);
    /// Clips a world position to the city area, in place.
    fn clip_world_position_to_city_position(&self, p: &mut [f32; 3]);
    /// `ViewUtilities::IsReady()` (`ClearViewport`).
    fn is_ready(&self) -> bool {
        unreachable!("SC4ViewUtilities::IsReady on this view utilities")
    }
    /// The draw frustum is a sub-rectangle of the viewport.
    fn draw_frustum_is_subrect(&self) -> bool {
        unreachable!("SC4ViewUtilities +0x230 on this view utilities")
    }
    /// Returns the four ground-plane positions of the draw frustum.
    fn draw_frustum_ground_plane_positions(&self) -> [[f32; 2]; 4] {
        unreachable!("SC4ViewUtilities::GetDrawFrustumGroundPlanePositions on this view utilities")
    }
    /// Returns the block-rounded visible ground-plane rectangle as its min and max corners.
    fn ground_plane_visible_area_rectangle(&self) -> ([f32; 3], [f32; 3]) {
        unreachable!("SC4ViewUtilities::GetGroundPlaneVisibleAreaRectangle on this view utilities")
    }
    /// `ViewUtilities::ProjectPointToViewportCoordinates2D(float`*).
    fn project_point_to_viewport_coordinates_2d(&self, p: &mut [f32; 3]) {
        let _ = p;
        unreachable!("SC4ViewUtilities::ProjectPointToViewportCoordinates2D on this view utilities")
    }
    /// Corner `i` of the view frustum.
    fn view_frustum_corner(&self, i: usize) -> [f32; 3] {
        let _ = i;
        unreachable!("SC4ViewUtilities view frustum corners on this view utilities")
    }
}

/// `ViewUtilitiesCell` in `view_utilities.rs`, which the renderer keeps as a field, serves as this
/// file's view utilities.
impl RenderViewUtilities for crate::view_utilities::ViewUtilitiesCell {
    /// `ViewUtilities::RayIntersectsGroundPlane(float` const*, float const*, float*).
    fn ray_intersects_ground_plane(&self, origin: &[f32; 3], dir: &[f32; 3], out: &mut [f32; 3]) -> bool {
        self.borrow().ray_intersects_ground_plane(origin, dir, out)
    }
    fn view_center_xz(&self) -> (f32, f32) {
        let v = self.borrow();
        (v.visible_terrain_metrics[0], v.visible_terrain_metrics[2])
    }
    fn rotation(&self) -> i32 {
        self.borrow().rotation
    }
    framework::delegate! { to self.borrow();
        fn project_point_to_fixed_view_coordinates(&self, p: &mut [f32; 3]);
        fn project_bounding_box_to_viewport_rectangle(&self, min: &[f32; 3], max: &[f32; 3], lo: &mut [i32; 2], hi: &mut [i32; 2]);
    }
    fn build_draw_frustum_data_from_viewport_rect(&self, p0: &[i32; 2], p1: &[i32; 2]) {
        self.borrow_mut().build_draw_frustum_data_from_viewport_rect(p0, p1);
    }
    framework::delegate! { to self.borrow();
        fn project_point_from_viewport_coordinates_to_fixed_view_coordinates(&self, p: &mut [f32; 3]);
        fn unproject_point_from_viewport_coordinates_to_world_coordinates(&self, p: &mut [f32; 3]);
        fn project_point_to_viewport_z(&self, p: &[f32; 3]) -> f32;
    }
    fn viewport_size(&self) -> [i32; 2] {
        let v = self.borrow();
        [v.viewport_width, v.viewport_height]
    }
    fn draw_frustum_viewport_rect(&self) -> [i32; 4] {
        let v = self.borrow();
        [v.draw_rect_min[0], v.draw_rect_min[1], v.draw_rect_max[0], v.draw_rect_max[1]]
    }
    fn set_city_size(&self, x: f32, z: f32) {
        let mut v = self.borrow_mut();
        v.city_width = x;
        v.city_depth = z;
    }
    fn zoom(&self) -> i32 {
        self.borrow().zoom
    }
    fn visible_terrain_metrics(&self) -> [f32; 8] {
        let v = self.borrow();
        let a = v.visible_terrain_metrics;
        [a[0], a[1], a[2], a[3], a[4], a[5], v.visible_terrain_max_x, v.visible_terrain_max_z]
    }
    fn set_visible_terrain_metrics(&self, m: [f32; 8]) {
        let mut v = self.borrow_mut();
        v.visible_terrain_metrics = [m[0], m[1], m[2], m[3], m[4], m[5]];
        v.visible_terrain_max_x = m[6];
        v.visible_terrain_max_z = m[7];
    }
    framework::delegate! { to self.borrow();
        /// Projects a point in place into viewport coordinates.
        fn project_point_to_viewport_coordinates(&self, p: &mut [f32; 3]);
        /// Clips a world position to the city area, in place.
        fn clip_world_position_to_city_position(&self, p: &mut [f32; 3]);
        /// ViewUtilities::IsReady().
        fn is_ready(&self) -> bool;
    }
    fn draw_frustum_is_subrect(&self) -> bool {
        self.borrow().draw_is_clipped != 0
    }
    /// Returns the four ground-plane positions of the draw frustum.
    fn draw_frustum_ground_plane_positions(&self) -> [[f32; 2]; 4] {
        let mut p = [[0f32; 2]; 4];
        let [a, b, c, d] = &mut p;
        self.borrow().get_draw_frustum_ground_plane_positions(a, b, c, d);
        p
    }
    /// Returns the block-rounded visible ground-plane rectangle as its min and max corners.
    fn ground_plane_visible_area_rectangle(&self) -> ([f32; 3], [f32; 3]) {
        let (mut lo, mut hi) = ([0f32; 3], [0f32; 3]);
        self.borrow_mut().get_ground_plane_visible_area_rectangle(None, None, Some(&mut lo), Some(&mut hi));
        (lo, hi)
    }
    /// `ViewUtilities::ProjectPointToViewportCoordinates2D(float`*).
    fn project_point_to_viewport_coordinates_2d(&self, p: &mut [f32; 3]) {
        self.borrow().project_point_to_viewport_coordinates_2d(p);
    }
    fn view_frustum_corner(&self, i: usize) -> [f32; 3] {
        self.borrow().view_corners[i]
    }
}

/// The camera control as the renderer uses it: serialized by Write and Read, with `f13c` read by
/// `SetShakeOffsets`.
pub trait RenderCameraControl: Object {
    fn f13c(&self) -> f32;
    /// The position and the previous one.
    fn position_fields(&self) -> [f32; 4];
    /// Adds the given x and y offsets to the camera position tweak.
    fn set_camera_position_tweak_add(&self, x: f32, y: f32);
    /// Sets the camera zoom to the given value, returning a bool.
    fn set_zoom(&self, zoom: f32) -> bool;
    /// Zooms the camera in, returning a bool.
    fn zoom_in(&self) -> bool;
    /// Zooms the camera out, returning a bool.
    fn zoom_out(&self) -> bool;
    /// Sets the camera rotation, returning a bool.
    fn set_rotation(&self, rotation: i32) -> bool;
    /// Rotates the camera left, returning a bool.
    fn rotate_left(&self) -> bool;
    fn rotate_right(&self) -> bool;
    fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) -> bool;
    fn update_camera_position(&self, kind: u32);
    /// The concrete CameraControlImpl, for `ViewUtilities::UpdateCameraPosition`.
    fn concrete(&self) -> Option<&crate::camera_control::CameraControlImpl> {
        None
    }
}

/// CameraControlImpl (`camera_control.rs`) as this file's camera control.
impl RenderCameraControl for crate::camera_control::CameraControlImpl {
    fn f13c(&self) -> f32 {
        self.meters_per_pixel.get()
    }
    /// The camera screen position and the saved plane position.
    fn position_fields(&self) -> [f32; 4] {
        let a = self.camera_screen_position.get();
        let b = self.saved_plane_position.get();
        [a[0], a[1], b[2], b[3]]
    }
    fn set_camera_position_tweak_add(&self, x: f32, y: f32) {
        crate::camera_control::CameraControlImpl::set_camera_position_tweak_add(self, x, y);
    }
    fn set_zoom(&self, zoom: f32) -> bool {
        crate::camera_control::CameraControlImpl::set_zoom(self, zoom)
    }
    fn zoom_in(&self) -> bool {
        crate::camera_control::CameraControlImpl::zoom_in(self)
    }
    fn zoom_out(&self) -> bool {
        crate::camera_control::CameraControlImpl::zoom_out(self)
    }
    fn set_rotation(&self, rotation: i32) -> bool {
        crate::camera_control::CameraControlImpl::set_rotation(self, rotation)
    }
    fn rotate_left(&self) -> bool {
        crate::camera_control::CameraControlImpl::rotate_left(self)
    }
    fn rotate_right(&self) -> bool {
        crate::camera_control::CameraControlImpl::rotate_right(self)
    }
    fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) -> bool {
        crate::camera_control::CameraControlImpl::set_zoom_and_rotation(self, zoom, rotation)
    }
    fn update_camera_position(&self, kind: u32) {
        crate::camera_control::CameraControlImpl::update_camera_position(self, kind);
    }
    fn concrete(&self) -> Option<&crate::camera_control::CameraControlImpl> {
        Some(self)
    }
}

/// The concrete camera control behind the interface handle, read from the typed slot (`None`
/// for a test double of the interface).
pub fn camera_control_from_any(c: &Rc<CameraControlImpl>) -> Option<Rc<crate::camera_control::CameraControlImpl>> {
    crate::camera_control::CameraControlImpl::concrete(c)
}

/// The object in `options` (the app's render options): a flag in it gates `SetClipRect`, and its
/// inner object holds the backing-store zoom limits.
pub trait RenderOptions {
    /// The flag that gates `SetClipRect`.
    fn clip_rect_enabled(&self) -> bool;
    fn backing_store_zoom_limits(&self) -> [i32; 3];
    /// The zoom below which the backing store is on.
    fn backing_store_max_zoom(&self) -> i32;
    /// Bool render property 30 in the backing-store group: when set, the backing store is off.
    fn f7d0(&self) -> bool;
    /// `DoTranslatedViewUpdate` keeps the draw frustum when set.
    fn f450(&self) -> bool;
    /// `ClearViewport` turns the lighting off around the background.
    fn f750(&self) -> bool {
        unreachable!("render options +0x750 on these options")
    }
}

/// The render options are a shared render-properties object. Values are read directly from its bool vector (0x40-byte records) and int vector (0x48-byte records), each value at offset 0x38 within its record, so the value for index i sits at `0x38 + i * size`.
pub struct RenderPropertiesOptions(pub Rc<dyn RenderPropertiesInterface>);

impl RenderOptions for RenderPropertiesOptions {
    /// Bool render property 24, the clip-rect setting.
    fn clip_rect_enabled(&self) -> bool {
        self.0.bool_value(24)
    }
    /// Ints 10, 9 and 11 of the options.
    fn backing_store_zoom_limits(&self) -> [i32; 3] {
        [self.0.int_value(10), self.0.int_value(9), self.0.int_value(11)]
    }
    /// Int render property 8: the backing-store zoom limit.
    fn backing_store_max_zoom(&self) -> i32 {
        self.0.int_value(8)
    }
    /// Bool render property 30, the backing-store-off flag.
    fn f7d0(&self) -> bool {
        self.0.bool_value(30)
    }
    /// Bool render property 16.
    fn f450(&self) -> bool {
        self.0.bool_value(16)
    }
    /// Bool render property 28.
    fn f750(&self) -> bool {
        self.0.bool_value(28)
    }
}

/// The `DrawContext` as this file's draw context. The `Rc` is the object `GetDrawContext` hands out.
pub struct DrawContextRef(pub Rc<::av_scene3d::draw_context::DrawContext>);

impl DrawContextRef {
    fn f4_set(&self, i: usize, v: u32) {
        let mut a = self.0.view_params.get();
        a[i] = v;
        self.0.view_params.set(a);
    }
}

impl RenderDrawContext for DrawContextRef {
    fn zoom(&self) -> i32 {
        self.0.view_params.get()[4].cast_signed()
    }
    fn port_rotation(&self) -> i32 {
        self.0.view_params.get()[5].cast_signed()
    }
    framework::delegate! { to self.0;
        fn set_highlight_color(&self, index: u32, color: &[f32; 4]);
        fn set_lighting(&self, on: bool);
    }
    /// The camera held behind the adapter.
    fn set_camera(&self, camera: Option<&Rc<dyn RenderCamera>>) {
        self.0.set_camera(camera.map(|c| c.camera_rc().expect("SC4DrawContext::SetCamera: not a cS3DCamera")));
    }
    framework::delegate! { to self.0;
        fn set_model_view_transform_changed(&self);
        fn enable_color_mask_flag(&self, on: bool);
        fn enable_depth_mask_flag(&self, on: bool);
        fn enable_depth_test_flag(&self, on: bool);
        fn enable_texture_state_flag(&self, on: bool, stage: i32);
        fn set_depth_func(&self, func: i32);
    }
    fn draw_prims(&self, prim: u32, format: u32, count: u32, vertices: &[u8]) {
        // SAFETY: `vertices` holds the `count` vertices of `format` the callers built, and lives
        // until the call returns (the driver draws inside DrawArrays).
        unsafe { self.0.draw_prims_buffer(prim, format, count, vertices.as_ptr()) }
    }
    fn set_texture(&self, texture: u32, stage: i32) {
        self.0.set_texture(texture.cast_signed(), stage);
    }
    framework::delegate! { to self.0;
        fn get_lighting(&self) -> bool;
        /// DrawContext::EnableBlendStateFlag.
        fn enable_blend_state_flag(&self, on: bool);
        /// DrawContext::EnableAlphaTestFlag.
        fn enable_alpha_test_flag(&self, on: bool);
        /// DrawContext::SetTexEnvMode.
        fn set_tex_env_mode(&self, mode: i32, stage: i32);
        fn set_tex_filtering(&self, a: i32, b: i32, stage: i32);
        /// DrawContext::SetTexWrapModes.
        fn set_tex_wrap_modes(&self, s: i32, t: i32, stage: i32);
        fn set_blend_func(&self, src: i32, dst: i32);
    }
    fn set_view_update_reason(&self, reason: i32) {
        self.f4_set(7, reason.cast_unsigned());
    }
    /// Zoom is stored in two fields; rotation is stored in one.
    fn set_zoom_and_rotation_fields(&self, zoom: i32, rotation: i32) {
        self.f4_set(3, zoom.cast_unsigned());
        self.f4_set(4, zoom.cast_unsigned());
        self.f4_set(5, rotation.cast_unsigned());
    }
    fn set_draw_phase(&self, phase: i32) {
        self.0.draw_phase.set(phase);
    }
    fn pass(&self) -> u32 {
        self.0.view_params.get()[0]
    }
    fn set_pass(&self, pass: u32) {
        self.f4_set(0, pass);
    }
    framework::delegate! { to self.0;
        fn set_default_render_state_unilaterally(&self);
        fn set_fog(&self, on: bool, color: Option<&[f32; 4]>, start: f32, end: f32);
        fn set_depth_offset(&self, offset: i32);
    }
    fn set_terrain(&self, terrain: Option<Rc<dyn TerrainInterface>>, view: Option<Rc<dyn TerrainViewInterface>>) {
        *self.0.terrain.borrow_mut() = terrain;
        *self.0.terrain_view.borrow_mut() = view;
    }
    fn set_world_origin(&self, origin: Option<[f32; 3]>) {
        self.0.set_world_origin(origin);
    }
    fn draw_phase(&self) -> i32 {
        self.0.draw_phase.get()
    }
    fn terrain_render_context(&self) -> Option<&dyn av_terrain::terrain_view3_d::TerrainRenderContext> {
        Some(&*self.0)
    }
    fn terrain_pair(&self) -> (Option<Rc<dyn TerrainInterface>>, Option<Rc<dyn TerrainViewInterface>>) {
        (self.0.terrain.borrow().clone(), self.0.terrain_view.borrow().clone())
    }
    fn overlay_render_context(&self) -> Option<&dyn av_terrain::overlay_manager::OverlayDrawContext> {
        Some(&*self.0)
    }
    /// Calls the model's draw slot, which returns an int ([`ModelInstanceInterface::draw_pass`]). A model answering 2 ("draw me again") is sent to the next pass of the caller's loop, as the zone-tint and translucent lot-texture models do at pass 0.
    fn draw_model(&self, model: &Rc<dyn ModelInstanceInterface>, translucent: bool) -> i32 {
        // Exists only in Avenue (mod shaders): while a mod shader set reads draw classes, a flora model (property bit
        // `FLORA_MODEL_PROPERTY`, set when a flora occupant's models load) is tagged as a tree or as ground cover by
        // its shape, so a tree's shadow is cast from an upright card at its foot. Off, the draw is the original's.
        let _plant = (graphic::wgpu_driver::draw_tagging_on()
            && model.get_properties() & crate::model_maker::FLORA_MODEL_PROPERTY != 0)
            .then(|| {
                let mut b = BoundingBox::default();
                model.get_bounds(&mut b);
                let size = [b.max.x - b.min.x, b.max.y - b.min.y, b.max.z - b.min.z];
                graphic::wgpu_driver::tag_draws(graphic::wgpu_driver::DrawClass::of_plant(size))
            })
            .flatten();
        model.draw_pass(&self.0, translucent)
    }
    /// Picks on the view object, with the same context.
    fn pick_view_object(
        &self,
        object: &Rc<dyn ViewObject3DInterface>,
        start: &[f32; 3],
        dir: &[f32; 3],
        hit: &mut [f32; 3],
    ) -> bool {
        let v = |p: &[f32; 3]| Vector3 { x: p[0], y: p[1], z: p[2] };
        object.pick(&v(start), &v(dir), Some(&self.0), Some(hit))
    }
    /// Picks on the terrain view, with the same context.
    fn pick_terrain_view(
        &self,
        view: &Rc<dyn TerrainViewInterface>,
        start: &[f32; 3],
        dir: &[f32; 3],
        hit: &mut [f32; 3],
        water: bool,
    ) -> bool {
        let v = |p: &[f32; 3]| Vector3 { x: p[0], y: p[1], z: p[2] };
        view.pick(&v(start), &v(dir), Some(&self.0), Some(hit), water)
    }
    /// Updates the view object, passing this renderer, with the same context.
    fn update_view_object(&self, object: &Rc<dyn ViewObject3DInterface>) {
        object.update(&self.0);
    }
}

/// The interface of the graphic system: its call fills the two driver strings.
pub trait GraphicSystemDriverInfo: Object {
    fn get_driver_info(&self, name: &mut EngineString, version: &mut EngineString) -> bool;
}

/// Entry of the view-object list, holding the object and its priority.
#[derive(Clone)]
pub struct ViewObjectInfo {
    pub object: Rc<dyn ViewObject3DInterface>,
    pub priority: u32,
}

/// Queued model change: the model, the change (read as a signed byte), and the world bounds the model had when it was queued (min, then max). The bounds are read when the queue is processed.
/// Entries are stored in a vector on the render object.
#[derive(Clone)]
pub struct ModelChangeQueueItem {
    pub model: Option<Rc<dyn ModelInstanceInterface>>,
    pub change: i32,
    pub old_bounds: BoundingBox,
}

/// Queued dirty rectangle: the frame counter at the time it was queued, its kind, the rectangle (left, top, right, bottom), and the model. The model holds a reference that is released when the queue is cleared.
#[derive(Clone)]
pub struct DirtyRectangleQueueItem {
    pub frame: i32,
    pub kind: i32,
    pub rect: [i32; 4],
    pub object: Option<Rc<dyn ModelInstanceInterface>>,
}

/// Grid element of 64 bytes, created when the quad grid is rebuilt. It holds the grid-element base (refcount, object flags, quadrant rectangle), the model, and the world bounds, initialised to (1, 1, 1) and (0, 0, 0). The model's custom data points back at the element.
/// Has no destructor logic of its own; dropping it returns the memory through the Rc.
pub struct GridElement3DData {
    pub base: ::av_lib::quad_grid::GridElementBase,
    /// The model (the original did not add a reference to it).
    pub model: RefCell<Option<Rc<dyn ModelInstanceInterface>>>,
    /// The world bounds (min, max).
    pub bounds: Cell<BoundingBox>,
}

impl av_iface::GridElement3DInterface for GridElement3DData {
    fn model(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.model.borrow().clone()
    }
    fn bounds(&self) -> BoundingBox {
        self.bounds.get()
    }
    fn take_model(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.model.borrow_mut().take()
    }
}

impl ::av_lib::quad_grid::GridElement for GridElement3DData {
    fn grid_element(&self) -> &::av_lib::quad_grid::GridElementBase {
        &self.base
    }
    fn as_3d_grid_element(&self) -> Option<&dyn av_iface::GridElement3DInterface> {
        Some(self)
    }
}

impl GridElement3DData {
    pub fn fa(&self) -> u16 {
        self.base.flags()
    }
    pub fn set_fa(&self, v: u16) {
        self.base.set_flags(v);
    }
    /// The grid element a model points back at through its custom data, as a new reference.
    /// `None` when the model has no element (null custom data).
    ///
    /// This is the one place that turns custom data back into an element: the renderer is the only
    /// writer of that slot on models it manages and stores either null or the `Rc::as_ptr` of the
    /// element it keeps alive in the grid, so the pointer is valid whenever it is non-null.
    pub fn of_model(model: &dyn ModelInstanceInterface) -> Option<Rc<GridElement3DData>> {
        // SAFETY: custom data is written only by this module, as null or the `Rc::as_ptr` of a live
        // element (see `from_custom_data`'s contract).
        unsafe { Self::from_custom_data(model.get_custom_data()) }
    }

    /// The element behind a model's custom data, as the grid's reference.
    ///
    /// # Safety
    /// `p` is null or the `Rc::as_ptr` of a live element (what `RebuildQuadGrid` stores).
    unsafe fn from_custom_data(p: *mut std::ffi::c_void) -> Option<Rc<GridElement3DData>> {
        if p.is_null() {
            return None;
        }
        let p = p as *const GridElement3DData;
        // SAFETY: see above; the count goes up first so the Rc we build is an extra reference.
        unsafe { Rc::increment_strong_count(p) };
        // SAFETY: `p` is an `Rc::as_ptr` (contract) and the count was just raised for the Rc built here.
        Some(unsafe { Rc::from_raw(p) })
    }
}

/// A shake, held in the renderer's `shakes` list; the value starts at node + 0x10.
#[derive(Clone, Default)]
pub struct Shake {
    /// The point in time, in seconds of the timer.
    pub start_time: f32,
    /// Accumulated phase.
    pub phase: f32,
    /// The shake has a centre (falls off with the distance to the view centre).
    pub has_center: bool,
    /// The centre (x, z).
    pub center: Vector2,
    /// The length of the shake.
    pub duration: f32,
    /// The fade `StopScreenShake` leaves (0: the shake goes at once); copied with the
    /// duration from the shake description.
    pub stop_fade: f32,
    /// The amplitude curve.
    pub amplitude: Vec<f32>,
    /// The frequency curve.
    pub frequency: Vec<f32>,
    /// x/y aspect ratio, the float used to scale the shake offsets.
    pub aspect: f32,
    /// 0 = random, 1 = sine along Y, other = no offset.
    pub table: u32,
    /// The id `StartScreenShake` hands out (from `next_shake_id`) and `StopScreenShake` looks for.
    pub id: u32,
}

/// The Render3D statics of the driver (mbStaticInitialized, mpGDriver,
/// mpDriverBufferRegionExtension, mpDriverSnapshotExtension, sMacBackingStoreFBO).
pub struct RenderDriverStatics {
    pub initialized: bool,
    pub g_driver: Option<Rc<dyn GDriverInterface>>,
    pub buffer_region_extension: Option<Rc<dyn graphic::simgl::driver::GBufferRegionExtension>>,
    pub snapshot_extension: Option<Rc<dyn DriverSnapshotExtension>>,
    pub backing_store_enabled: bool,
    /// sMacBackingStoreFBO: the framebuffer object of the backing store (an id of the driver).
    pub backing_store_fbo: u32,
    /// The glBlitFramebufferEXT/glDeleteFramebuffersEXT of the Mac build, done by the wgpu
    /// driver in the port (divergence: no GL here; the game installs
    /// `platform::WgpuBackingStore` before sInit). `None` (headless kernels on the null
    /// sink): `CreateBackingStore` fails and every frame is a full static redraw.
    pub framebuffer_ops: Option<Rc<dyn BackingStoreFramebuffer>>,
}

impl Default for RenderDriverStatics {
    fn default() -> Self {
        Self {
            initialized: false,
            g_driver: None,
            buffer_region_extension: None,
            snapshot_extension: None,
            // Starts enabled. Only the backing-store setter and the view zoom change update it.
            backing_store_enabled: true,
            backing_store_fbo: 0,
            framebuffer_ops: None,
        }
    }
}

/// Driver extension used for snapshots: its read-back method copies the frame buffer into a new buffer.
pub trait DriverSnapshotExtension: Object {
    fn snapshot(&self, x: i32, y: i32, width: i32, height: i32, flags: u32) -> Option<Rc<dyn BufferInterface>>;
}

/// The GL framebuffer calls of the backing store, which the wgpu driver does in the port.
pub trait BackingStoreFramebuffer {
    /// glBindFramebufferEXT(READ, 0), (DRAW, fbo), glBlitFramebufferEXT(src, dst, 0x4100, 0x2600),
    /// glBindFramebufferEXT(0x8d40, 0) (`SaveBackingStore`). Rectangles as (x0, y0, x1, y1).
    fn blit_to_backing_store(&self, fbo: u32, src: [i32; 4], dst: [i32; 4]);
    /// glBindFramebufferEXT(READ, fbo), (DRAW, 0), glBlitFramebufferEXT(src, dst, 0x4100, 0x2600),
    /// glBindFramebufferEXT(0x8d40, 0) (`RestoreBackingStore`).
    fn blit_from_backing_store(&self, fbo: u32, src: [i32; 4], dst: [i32; 4]);
    /// `CreateBackingStore`'s GL: a framebuffer with an RGBA (0x1908) and a `DEPTH_COMPONENT24`
    /// (0x81a6) renderbuffer of `width` x `height`; the framebuffer id and whether
    /// glCheckFramebufferStatusEXT said complete (0x8cd5).
    fn create_backing_store(&self, width: i32, height: i32) -> (u32, bool);
    /// glDeleteFramebuffersEXT(1, &fbo) (`StaticShutdown`).
    fn delete_framebuffer(&self, fbo: u32);
}

thread_local! {
    /// Unlike the original game, which uses process globals, only the game thread draws.
    static DRIVER_STATICS: std::cell::RefCell<RenderDriverStatics> =
        std::cell::RefCell::new(RenderDriverStatics::default());
}

/// Access to the driver statics above.
pub fn with_driver_statics<R>(f: impl FnOnce(&mut RenderDriverStatics) -> R) -> R {
    DRIVER_STATICS.with(|s| f(&mut s.borrow_mut()))
}

/// Exists only in Avenue, for speed: the retained static scenes of the wgpu driver
/// (`render::retained`), which the renderer replays from VRAM instead of drawing the static city
/// again on the CPU: while a Free / Orthographic camera orbits, tilts or zooms, and on a return
/// to a classic zoom or rotation whose scene is still resident (one slot per camera mode, zoom and
/// rotation, [`port_static_slot_key`]). `FrontDriver` has no interface for it (the original driver
/// has nothing similar), so the host
/// installs it with [`set_port_static_scene_driver`]. Matrices are GL column-major (four columns).
pub trait PortStaticSceneDriver {
    /// Keeps every following draw (still drawn) as a scene seen from `capture_view`.
    fn begin_static_scene_capture(&self, capture_view: [[f32; 4]; 4]);
    /// Ends the capture; true when a non-empty scene was retained.
    fn end_static_scene_capture(&self) -> bool;
    /// Whether a scene is retained.
    fn has_retained_static_scene(&self) -> bool;
    /// Drops the retained scene.
    fn invalidate_static_scene(&self);
    /// Draws the retained scene from `new_view` / `new_proj`; false when nothing was drawn (no
    /// scene, deterministic run, readback scope, a texture dropped): the caller draws itself.
    fn replay_static_scene(&self, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool;
    /// Keeps every following draw (still drawn) as slot `slot`'s scene seen from `capture_view`.
    fn begin_static_scene_capture_slot(&self, slot: u64, capture_view: [[f32; 4]; 4]);
    /// Ends the capture into its slot; true when a non-empty scene was retained.
    fn end_static_scene_capture_slot(&self) -> bool;
    /// Whether slot `slot` holds a scene.
    fn has_retained_static_scene_slot(&self, slot: u64) -> bool;
    /// Drops slot `slot`'s scene alone.
    fn invalidate_static_scene_slot(&self, slot: u64);
    /// Draws slot `slot`'s scene from `new_view` / `new_proj`; false when nothing was drawn.
    fn replay_static_scene_slot(&self, slot: u64, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool;
    /// The game's current global light (None: unknown, or the static view unlit): captures keep
    /// it, replays relight their scene to it (`graphic::wgpu_driver::relight_scale`).
    fn set_static_scene_light(&self, _light: Option<[f32; 3]>) {}
    /// The camera's own projection for the captures that follow: a captured draw whose projection
    /// differs from it in depth (the depth offset that lifts terrain shadows and decals off the
    /// ground) keeps that difference when its scene is replayed.
    fn set_static_scene_projection(&self, _proj: Option<[[f32; 4]; 4]>) {}
    /// Keeps every following draw as slot `slot`'s scene seen from `capture_view` without drawing
    /// it (a scene built while the city loads), declined past `max_bytes`.
    fn begin_static_scene_capture_slot_offscreen(&self, slot: u64, capture_view: [[f32; 4]; 4], max_bytes: u64) {
        let _ = max_bytes;
        self.begin_static_scene_capture_slot(slot, capture_view);
    }
    /// The VRAM every retained scene takes together (0: unknown).
    fn retained_static_scene_bytes(&self) -> u64 {
        0
    }
    /// Draws every scene of `slots`, in order, each from its own camera, as one batch (one shadow
    /// pass and one submission for all of them). Answers, per entry in order, whether it was drawn;
    /// the caller draws the scenes answered false itself. The default replays them one by one.
    fn replay_static_scene_slots(&self, slots: &[StaticSlotReplay]) -> Vec<bool> {
        slots.iter().map(|s| self.replay_static_scene_slot(s.slot, s.view, s.proj)).collect()
    }
    /// How far from a perspective replay's eye, in metres, retained geometry is still drawn (None:
    /// no limit). Meant for the distance where the fog hides everything.
    fn set_static_scene_max_distance(&self, _metres: Option<f32>) {}
}

impl PortStaticSceneDriver for graphic::wgpu_driver::FrontDriver {
    fn begin_static_scene_capture(&self, capture_view: [[f32; 4]; 4]) {
        graphic::wgpu_driver::FrontDriver::begin_static_scene_capture(self, capture_view);
    }
    fn end_static_scene_capture(&self) -> bool {
        graphic::wgpu_driver::FrontDriver::end_static_scene_capture(self)
    }
    fn has_retained_static_scene(&self) -> bool {
        graphic::wgpu_driver::FrontDriver::has_retained_static_scene(self)
    }
    fn invalidate_static_scene(&self) {
        graphic::wgpu_driver::FrontDriver::invalidate_static_scene(self);
    }
    fn replay_static_scene(&self, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool {
        graphic::wgpu_driver::FrontDriver::replay_static_scene(self, new_view, new_proj)
    }
    fn begin_static_scene_capture_slot(&self, slot: u64, capture_view: [[f32; 4]; 4]) {
        graphic::wgpu_driver::FrontDriver::begin_static_scene_capture_slot(self, slot, capture_view);
    }
    fn end_static_scene_capture_slot(&self) -> bool {
        graphic::wgpu_driver::FrontDriver::end_static_scene_capture_slot(self)
    }
    fn has_retained_static_scene_slot(&self, slot: u64) -> bool {
        graphic::wgpu_driver::FrontDriver::has_retained_static_scene_slot(self, slot)
    }
    fn invalidate_static_scene_slot(&self, slot: u64) {
        graphic::wgpu_driver::FrontDriver::invalidate_static_scene_slot(self, slot);
    }
    fn replay_static_scene_slot(&self, slot: u64, new_view: [[f32; 4]; 4], new_proj: [[f32; 4]; 4]) -> bool {
        graphic::wgpu_driver::FrontDriver::replay_static_scene_slot(self, slot, new_view, new_proj)
    }
    fn set_static_scene_light(&self, light: Option<[f32; 3]>) {
        graphic::wgpu_driver::FrontDriver::set_static_scene_light(self, light);
    }
    fn set_static_scene_projection(&self, proj: Option<[[f32; 4]; 4]>) {
        graphic::wgpu_driver::FrontDriver::set_static_scene_projection(self, proj);
    }
    fn begin_static_scene_capture_slot_offscreen(&self, slot: u64, capture_view: [[f32; 4]; 4], max_bytes: u64) {
        let opts = graphic::wgpu_driver::render::retained::StaticCaptureOptions { offscreen: true, max_bytes };
        graphic::wgpu_driver::FrontDriver::begin_static_scene_capture_slot_with(self, slot, capture_view, opts);
    }
    fn retained_static_scene_bytes(&self) -> u64 {
        graphic::wgpu_driver::FrontDriver::retained_static_scene_bytes(self)
    }
    fn replay_static_scene_slots(&self, slots: &[StaticSlotReplay]) -> Vec<bool> {
        graphic::wgpu_driver::FrontDriver::replay_static_scene_slots(self, slots)
    }
    fn set_static_scene_max_distance(&self, metres: Option<f32>) {
        graphic::wgpu_driver::FrontDriver::set_static_scene_max_distance(self, metres);
    }
}

thread_local! {
    /// Exists only in Avenue. See [`PortStaticSceneDriver`]; only the game thread draws.
    static PORT_STATIC_SCENE_DRIVER: RefCell<Option<Rc<dyn PortStaticSceneDriver>>> = const { RefCell::new(None) };
}

/// Exists only in Avenue: installs (or removes) the driver whose retained static scene the renderer
/// uses in Free / Orthographic live play. Without one the static view is always drawn on the CPU.
pub fn set_port_static_scene_driver(driver: Option<Rc<dyn PortStaticSceneDriver>>) {
    PORT_STATIC_SCENE_DRIVER.with(|d| *d.borrow_mut() = driver);
}

pub(crate) fn port_static_scene_driver() -> Option<Rc<dyn PortStaticSceneDriver>> {
    PORT_STATIC_SCENE_DRIVER.with(|d| d.borrow().clone())
}

thread_local! {
    /// Exists only in Avenue: the initialized renderer, from its init until its shutdown, so the
    /// model background loader can ask it for a resident zoom scene
    /// ([`Render3D::port_has_cached_zoom_scene`]).
    static PORT_LIVE_RENDER: RefCell<Weak<Render3D>> = const { RefCell::new(Weak::new()) };
}

/// Exists only in Avenue: the initialized renderer, if any (see [`PORT_LIVE_RENDER`]).
pub fn port_live_render() -> Option<Rc<Render3D>> {
    PORT_LIVE_RENDER.with(|r| r.borrow().upgrade())
}

/// Exists only in Avenue: makes `render` the renderer [`port_live_render`] answers (None: no
/// renderer).
pub fn set_port_live_render(render: Option<&Rc<Render3D>>) {
    PORT_LIVE_RENDER.with(|r| *r.borrow_mut() = render.map_or_else(Weak::new, Rc::downgrade));
}

/// Exists only in Avenue: the retained-scene slot of a camera mode, zoom and rotation:
/// `(mode << 16) | (zoom << 8) | rotation`. Each slot keeps its own scene in VRAM, so a zoom or
/// rotation change never drops the scenes of the others. A giant city's zoomed-out levels are
/// zooms -1 and -2 (bytes `0xff` and `0xfe`, [`port_static_slot_zoom`] reads them back).
pub fn port_static_slot_key(mode: CameraMode, zoom: i32, rotation: i32) -> u64 {
    let tag: u64 = match mode {
        CameraMode::Classic => 0,
        CameraMode::Free => 1,
        CameraMode::Orthographic => 2,
    };
    (tag << 16) | (u64::from(zoom.cast_unsigned() & 0xff) << 8) | u64::from(rotation.cast_unsigned() & 0xff)
}

/// Exists only in Avenue: the zoom of slot key `key` ([`port_static_slot_key`]), negative for a
/// giant city's zoomed-out levels.
pub fn port_static_slot_zoom(key: u64) -> i32 {
    i32::from(u8::try_from((key >> 8) & 0xff).unwrap_or_default().cast_signed())
}

/// Exists only in Avenue: whether a slot whose last capture over `refused` was refused (past the
/// VRAM cap) is worth a new capture for a view whose capture region is `padded`: at most half the
/// refused area. A view narrowed after one wide capture (the horizon, an overview level) gets its
/// replays back, while a refused view that keeps its size is not captured again every draw (each
/// refusal halves the area the next try needs).
fn port_retry_refused_capture(refused: &[f32; 4], padded: &[f32; 4]) -> bool {
    let area = |r: &[f32; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    area(padded) * 2.0 <= area(refused)
}

/// Exists only in Avenue: the grid (world metres) the tiles of a split retained scene are aligned
/// to; a tile's side is a multiple of it ([`PortTileLayout`]).
pub const PORT_TILE_STEP: f32 = 256.0;

/// Exists only in Avenue: the most tiles one split retained scene has. Smaller tiles keep each
/// part's capture short (a tile of a dense 4 km city at 1024 m took 9-34 ms, one at 512 m about a
/// quarter of that); with its two ground parts a split takes at most 18 of the driver's city slots
/// ([`graphic::wgpu_driver::render::retained::MAX_RETAINED_SLOTS`]), and a split never takes more
/// than the other zooms' scenes leave free ([`Render3D::port_tile_budget`]).
pub const PORT_TILE_MAX: usize = 16;

/// Exists only in Avenue: how long the camera must have stood still before a split scene captures
/// its next parts, so a pan (right-drag, scroll) never builds a tile between two of its steps.
pub const PORT_TILE_STILL_DELAY: std::time::Duration = std::time::Duration::from_millis(400);

// Every part of a split scene has a bit in a `u64` mask ([`PortStaticSlotState::parts_dirty`]).
const _: () = assert!(PORT_TILE_MAX + 2 <= 64);

/// Exists only in Avenue: a resident scene whose drawn region's longer side is past this (world
/// metres) is split into parts when a minor change would capture it again whole; smaller scenes
/// cost little to capture.
pub const PORT_TILED_MIN_SIDE: f32 = 1024.0;

/// Exists only in Avenue: how long one draw may spend capturing the parts of a split scene; it
/// captures at least one part and stops starting new ones past this.
pub const PORT_TILE_REFRESH_BUDGET: std::time::Duration = std::time::Duration::from_millis(8);

/// Exists only in Avenue: while a scene is being split, the least time between two draws that
/// capture its parts, so the split's cost is spread over several frames.
pub const PORT_TILE_PART_INTERVAL: std::time::Duration = std::time::Duration::from_millis(150);

/// Exists only in Avenue: how a retained static scene is split into separately captured parts, so
/// a change refreshes only the parts it reaches. Part 0 is the ground drawn before the models (the
/// terrain's first pass), parts `1..=tiles` are the static models of one tile each (a model belongs
/// to the tile holding the centre of its box), and the last part is the ground drawn after the
/// models (overlays and water). Replayed in that order, the parts draw what the single scene drew.
/// The ground is never split: its draws overlap tile edges and are partly translucent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortTileLayout {
    /// The world region `[min_x, min_z, max_x, max_z]` the parts cover (the scene's drawn region).
    pub region: [f32; 4],
    /// The corner of the tile grid, aligned to [`PORT_TILE_STEP`].
    pub origin: [f32; 2],
    /// A tile's side, a multiple of [`PORT_TILE_STEP`].
    pub side: f32,
    /// Tile columns (along x) and rows (along z).
    pub cols: u8,
    pub rows: u8,
}

impl PortTileLayout {
    /// The split of `region` into the fewest tiles of the smallest side (a multiple of
    /// [`PORT_TILE_STEP`]) giving at most `max_tiles`; None when that is a single tile (nothing to
    /// split) or the region is empty.
    pub fn new(region: [f32; 4], max_tiles: usize) -> Option<Self> {
        let max_tiles = max_tiles.min(PORT_TILE_MAX);
        if max_tiles < 2 || !region.iter().all(|v| v.is_finite()) || !(region[0] < region[2] && region[1] < region[3]) {
            return None;
        }
        let origin = [
            (region[0] / PORT_TILE_STEP).floor() * PORT_TILE_STEP,
            (region[1] / PORT_TILE_STEP).floor() * PORT_TILE_STEP,
        ];
        let (w, d) = (region[2] - origin[0], region[3] - origin[1]);
        if !(w.is_finite() && d.is_finite()) || w.max(d) > 1.0e6 {
            return None;
        }
        let count = |side: f32| ((w / side).ceil().max(1.0), (d / side).ceil().max(1.0));
        for k in 1..=4096u16 {
            let side = PORT_TILE_STEP * f32::from(k);
            let (cols, rows) = count(side);
            if cols * rows <= max_tiles.to_f32_lossy() {
                if cols * rows < 2.0 {
                    return None;
                }
                return Some(Self { region, origin, side, cols: cols.trunc_sat::<u8>(), rows: rows.trunc_sat::<u8>() });
            }
        }
        None
    }

    /// The number of tiles.
    pub fn tiles(&self) -> usize {
        usize::from(self.cols) * usize::from(self.rows)
    }

    /// The number of parts: the tiles and the two ground parts.
    pub fn parts(&self) -> usize {
        self.tiles() + 2
    }

    /// The bits of the two ground parts.
    pub fn ground_mask(&self) -> u64 {
        1 | (1 << (self.parts() - 1))
    }

    /// The bits of every part.
    pub fn all_mask(&self) -> u64 {
        (1u64 << self.parts()) - 1
    }

    /// Tile `i`'s world rectangle, cut to the region.
    pub fn tile_rect(&self, i: usize) -> [f32; 4] {
        let (c, r) = ((i % usize::from(self.cols)).to_f32_lossy(), (i / usize::from(self.cols)).to_f32_lossy());
        let (x0, z0) = (self.origin[0] + c * self.side, self.origin[1] + r * self.side);
        [
            x0.max(self.region[0]),
            z0.max(self.region[1]),
            (x0 + self.side).min(self.region[2]),
            (z0 + self.side).min(self.region[3]),
        ]
    }

    /// The tile holding world point `(x, z)` (half-open tiles); a point outside the region belongs
    /// to the nearest edge tile.
    pub fn tile_of(&self, x: f32, z: f32) -> usize {
        let cell = |v: f32, o: f32, n: u8| {
            let k = ((v - o) / self.side).floor();
            if k.is_nan() || k < 0.0 { 0 } else { k.min(f32::from(n - 1)).trunc_sat::<u8>() }
        };
        let (c, r) = (cell(x, self.origin[0], self.cols), cell(z, self.origin[1], self.rows));
        usize::from(r) * usize::from(self.cols) + usize::from(c)
    }

    /// The part bit of the tile owning world box `b` (the tile of its centre).
    fn box_bit(&self, b: &BoundingBox) -> u64 {
        1 << (1 + self.tile_of((b.min.x + b.max.x) * 0.5, (b.min.z + b.max.z) * 0.5))
    }
}

/// Exists only in Avenue: the driver slot of part `part` of slot `base` split into `tiles` tiles
/// ([`PortTileLayout`]): the logical key with a tag in bits 24..32 (1: the early ground, 2: the
/// late ground, `0x10 + i`: tile `i`). Never a logical slot (those stay below bit 24) nor a region-tile
/// slot.
pub fn port_scene_part_key(base: u64, part: usize, tiles: usize) -> u64 {
    let tag: u64 = if part == 0 {
        1
    } else if part > tiles {
        2
    } else {
        0x10 + (part as u64 - 1)
    };
    base | (tag << 24)
}

/// Exists only in Avenue: whether the driver holds slot `key`'s scene: the single scene, or for a
/// split scene ([`PortStaticSlotState::split`]) every part that drew something.
fn port_slot_resident(drv: &dyn PortStaticSceneDriver, key: u64, st: &PortStaticSlotState) -> bool {
    match st.split() {
        Some(l) => (0..l.parts()).all(|p| {
            st.parts_empty & (1 << p) != 0 || drv.has_retained_static_scene_slot(port_scene_part_key(key, p, l.tiles()))
        }),
        None => drv.has_retained_static_scene_slot(key),
    }
}

/// Exists only in Avenue: drops from the driver every part slot `key`'s state `st` split its scene
/// into (none for a single scene).
fn port_forget_parts(drv: &dyn PortStaticSceneDriver, key: u64, st: &PortStaticSlotState) {
    if let Some(l) = st.tiles {
        for p in 0..l.parts() {
            drv.invalidate_static_scene_slot(port_scene_part_key(key, p, l.tiles()));
        }
    }
}

/// Exists only in Avenue: the batched replay of the parts of slot `key`'s scene split as `layout`, in
/// draw order, leaving out the parts `skip`.
fn port_part_replays(
    key: u64,
    layout: &PortTileLayout,
    skip: u64,
    view: &[f32; 16],
    proj: &[f32; 16],
) -> Vec<StaticSlotReplay> {
    let (view, proj) = (port_columns(view), port_columns(proj));
    (0..layout.parts())
        .filter(|&p| skip & (1 << p) == 0)
        .map(|p| StaticSlotReplay { slot: port_scene_part_key(key, p, layout.tiles()), view, proj })
        .collect()
}

/// Exists only in Avenue: the most bytes a new retained scene may take without the driver evicting
/// another one: what the VRAM budget has left, up to the cap of one scene.
fn port_free_scene_bytes(drv: &dyn PortStaticSceneDriver) -> u64 {
    use graphic::wgpu_driver::render::retained::{retained_scene_cap, total_budget};
    let total = total_budget();
    retained_scene_cap(total).min(total.saturating_sub(drv.retained_static_scene_bytes()))
}

/// Exists only in Avenue: what capturing some parts of a split scene came to
/// ([`Render3D::port_capture_parts`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PortPartsCapture {
    /// These parts (bits) are captured; those that drew nothing are in
    /// [`PortStaticSlotState::parts_empty`].
    Captured(u64),
    /// The driver kept nothing for a part that drew (a readback, a lost device): the parts stay as
    /// they were marked.
    Refused,
    /// A part passed the VRAM budget.
    OverCap,
}

/// Exists only in Avenue: what one step of splitting a scene came to
/// ([`Render3D::port_split_step`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PortSplitStep {
    /// The scene is not split (too small, no driver slots left, refused): it is captured whole.
    Declined,
    /// Some parts are still to be captured; the single scene is still the one replayed.
    Building,
    /// Every part is captured: the parts are replayed from now on.
    Done,
}

thread_local! {
    /// Exists only in Avenue: see [`set_port_view_cutoff`].
    static PORT_VIEW_CUTOFF: Cell<Option<f32>> = const { Cell::new(None) };
    /// Exists only in Avenue: see [`set_port_vehicle_fade_distance`].
    static PORT_VEHICLE_FADE: Cell<Option<f32>> = const { Cell::new(None) };
}

/// Exists only in Avenue (live play): the distance in metres from a perspective camera's eye past
/// which the fog hides everything (None: unknown; the renderer's own fog end is used then). The
/// retained scenes are not replayed past it and the dynamic view is not walked past it.
pub fn set_port_view_cutoff(metres: Option<f32>) {
    PORT_VIEW_CUTOFF.with(|c| c.set(metres.filter(|m| m.is_finite() && *m > 0.0)));
}

/// Exists only in Avenue (live play): the distance in metres from a perspective camera's eye past
/// which vehicles are faded out (None: no fade); the dynamic view is not walked past it.
pub fn set_port_vehicle_fade_distance(metres: Option<f32>) {
    PORT_VEHICLE_FADE.with(|c| c.set(metres.filter(|m| m.is_finite() && *m > 0.0)));
}

/// Exists only in Avenue: the view cutoff the host set last ([`set_port_view_cutoff`]), whatever
/// the camera; [`Render3D::port_view_cutoff`] is the one a draw applies.
pub fn port_view_cutoff_setting() -> Option<f32> {
    PORT_VIEW_CUTOFF.with(Cell::get)
}

/// Exists only in Avenue: the vehicle fade distance the host set last
/// ([`set_port_vehicle_fade_distance`]).
pub fn port_vehicle_fade_distance() -> Option<f32> {
    PORT_VEHICLE_FADE.with(Cell::get)
}

/// Exists only in Avenue: the eye of a perspective row-major `view_proj` (the point it maps to
/// clip w = 0 at the centre), None for an orthographic or singular one.
fn port_perspective_eye(view_proj: &[f32; 16]) -> Option<[f32; 3]> {
    let inv = crate::free_camera::invert4(&view_proj.map(f64::from))?;
    // Clip (0, 0, 1, 0) is the eye in homogeneous world coordinates; for an orthographic matrix it
    // is a direction (w = 0).
    let p = [inv[2], inv[6], inv[10], inv[14]];
    if !(p[3].abs() > 1e-12) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let e = [(p[0] / p[3]) as f32, (p[1] / p[3]) as f32, (p[2] / p[3]) as f32];
    e.iter().all(|v| v.is_finite()).then_some(e)
}

/// Exists only in Avenue: the most city edits a slot remembers the place of ([`PortEditBoxes`]).
pub const PORT_EDIT_BOX_CAP: usize = 256;

/// Exists only in Avenue: the most rectangles a settled replay redraws for the city edits made
/// since its scene's capture; with more on screen the view is captured again instead. Below the
/// count at which the dirty rectangle queue starts merging distant rectangles into large ones.
pub const PORT_EDIT_PATCH_RECTS: usize = 12;

/// Exists only in Avenue: the longest side (world units) of the region a replay draws the city
/// edits made since its scene's capture over ([`Render3D::port_draw_edit_overlay`]); edits spread
/// wider wait for the settled view's refresh, so a replay never costs a draw of the whole view.
pub const PORT_EDIT_OVERLAY_MAX_SIDE: f32 = 1024.0;

/// Exists only in Avenue: how many edit rectangles one draw queues for redraw; the rest wait
/// for the next draws, so no single frame of a standing view pays for all of them.
pub const PORT_EDIT_PATCH_RECTS_PER_DRAW: usize = 3;

/// Exists only in Avenue: the world boxes (`[min_x, min_y, min_z, max_x, max_y, max_z]`)
/// of the city edits made since a slot's capture. A settled replay of the slot redraws only those
/// places ([`Render3D::port_refresh_replayed_edit`]) instead of capturing the whole view again.
/// Past [`PORT_EDIT_BOX_CAP`] edits the last box grows to cover each new one; after an edit of
/// unknown extent the places are no longer known and the whole view is captured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortEditBoxes {
    boxes: [[f32; 6]; PORT_EDIT_BOX_CAP],
    len: usize,
    unknown: bool,
}

impl Default for PortEditBoxes {
    fn default() -> Self {
        Self { boxes: [[0.0; 6]; PORT_EDIT_BOX_CAP], len: 0, unknown: false }
    }
}

impl PortEditBoxes {
    /// Remembers one edit: its world box, or None when its extent is not known. A box inside one
    /// already kept (a prop toggling in place) is not kept twice.
    pub fn push(&mut self, world: Option<[f32; 6]>) {
        let Some(b) = world.filter(|b| b.iter().all(|v| v.is_finite())) else {
            self.unknown = true;
            return;
        };
        let inside = |o: &[f32; 6]| (0..3).all(|i| o[i] <= b[i] && b[i + 3] <= o[i + 3]);
        if self.unknown || self.boxes[..self.len].iter().any(inside) {
            return;
        }
        if self.len == PORT_EDIT_BOX_CAP {
            // Past the cap the last box grows to take the edit in: the region covering every edit
            // stays known ([`Render3D::port_draw_edit_overlay`]).
            let last = &mut self.boxes[self.len - 1];
            for i in 0..3 {
                last[i] = last[i].min(b[i]);
                last[i + 3] = last[i + 3].max(b[i + 3]);
            }
            return;
        }
        self.boxes[self.len] = b;
        self.len += 1;
    }

    /// The boxes of every edit, or None when some (or all) are not known.
    pub fn known(&self) -> Option<&[[f32; 6]]> {
        (!self.unknown && self.len > 0).then(|| &self.boxes[..self.len])
    }
}

/// Exists only in Avenue: the bookkeeping of one retained static scene slot
/// ([`port_static_slot_key`]); a slot without an entry has never been captured (it needs a
/// capture).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortStaticSlotState {
    /// The world region `[min_x, min_z, max_x, max_z]` the scene covers for a view needing it
    /// ([`Render3D::port_static_needed_region`]): the padded capture region of a port camera; in
    /// Classic the frustum's ground rectangle grown by the capture pad
    /// ([`port_classic_capture_region`]), for which the drawn region still holds every tall
    /// building a view panned within the pad sees.
    pub region: [f32; 4],
    /// The world region the capture actually drew (culled with), containing `region`: static
    /// model changes reaching it count for the slot.
    pub drawn: [f32; 4],
    /// The scene no longer matches the city and must be captured again at once (major): fog and
    /// lighting switches, static view object changes, non-camera full view updates, large dirty
    /// rectangles and [`PORT_STATIC_MAJOR_HITS`] or more static model changes in one batch.
    pub dirty: bool,
    /// Slightly stale (minor): fewer than [`PORT_STATIC_MAJOR_HITS`] static model changes inside
    /// its region, or a small dirty rectangle.
    pub minor_dirty: bool,
    /// The city itself changed since the capture (a static model inserted or removed outside any
    /// zoom swap, or terrain redisplayed), unlike an animated prop's redraw or a zoom swap's own
    /// model changes: a replay shows the city from before the edit, so the view is brought up to
    /// date as soon as it settles ([`Render3D::port_refresh_replayed_edit`]).
    pub edit_dirty: bool,
    /// Where those edits are, when known and few ([`PortEditBoxes`]).
    pub edits: PortEditBoxes,
    /// The last capture was refused (VRAM cap, no GPU): draw normally until the slot is dirty
    /// again, instead of paying a capture every frame.
    pub capture_failed: bool,
    /// When the slot was last captured.
    pub last_minor_capture: Option<std::time::Instant>,
    /// The model background loader skipped this zoom's commit because the scene is resident
    /// ([`Render3D::port_begin_zoom_swap`]): the grid catches up in the background, its swaps
    /// neither dirty the slot nor queue dirty rectangles, and the slot is never captured from the
    /// half-swapped grid.
    pub swap_pending: bool,
    /// Static model changes in its region since the last [`Render3D::port_flush_static_hits`]
    /// originating from real city edits (outside any zoom/rotation background swap).
    pub hits: u32,
    /// Incremental zoom/rotation background-loader swaps in its region since the last
    /// [`Render3D::port_flush_static_hits`]. Coalesced as `minor_dirty` instead of `dirty` so
    /// orbiting/zooming in Free/Orthographic 3D cameras replays from VRAM at 120 FPS instead of
    /// re-capturing every frame while `ModelBackgroundLoader` streams 40-60 slices.
    pub swap_hits: u32,
    /// When background-loader swaps last reached the slot: a minor refresh waits for the stream
    /// to pause instead of capturing again while models are still arriving.
    pub last_swap: Option<std::time::Instant>,
    /// The slot was captured from its zoom's own complete models (a prebuild with the zoom's models
    /// loaded, or a capture outside any zoom swap): later background-loader swaps in its region
    /// only redraw those same models, so they do not make it stale. Real city edits still do.
    pub own_models: bool,
    /// Live play only: the scene is split into separately captured parts ([`PortTileLayout`]);
    /// None for a single scene.
    pub tiles: Option<PortTileLayout>,
    /// Bit `p`: part `p` is not captured yet. While any is, the split is still being built and the
    /// single scene is the one replayed.
    pub parts_unbuilt: u64,
    /// Bit `p`: part `p` no longer matches the city (a change reached it): replayed as it is while
    /// the camera moves, captured again once it stands still.
    pub parts_dirty: u64,
    /// Bit `p`: part `p` drew nothing when captured (a tile without static models): the driver keeps
    /// no scene for it and it is left out of the replays.
    pub parts_empty: u64,
    /// The part the next refresh of stale parts starts from: the one after the part refreshed last,
    /// so stale parts take turns.
    pub parts_next: usize,
}

impl PortStaticSlotState {
    /// A slot just captured over `region` (`ok` false: refused).
    pub fn captured(region: [f32; 4], ok: bool) -> Self {
        Self::captured_drawn(region, region, ok)
    }

    /// A slot just captured covering `region` after drawing `drawn` (containing it).
    pub fn captured_drawn(region: [f32; 4], drawn: [f32; 4], ok: bool) -> Self {
        Self {
            region,
            drawn,
            dirty: false,
            minor_dirty: false,
            edit_dirty: false,
            edits: PortEditBoxes::default(),
            capture_failed: !ok,
            last_minor_capture: Some(std::time::Instant::now()),
            swap_pending: false,
            hits: 0,
            swap_hits: 0,
            last_swap: None,
            own_models: false,
            tiles: None,
            parts_unbuilt: 0,
            parts_dirty: 0,
            parts_empty: 0,
            parts_next: 0,
        }
    }

    /// Whether world bounds `b` reach the drawn region (grown by [`PORT_STATIC_HIT_PAD`]) in XZ.
    fn reaches(&self, b: &BoundingBox) -> bool {
        let (r, p) = (&self.drawn, PORT_STATIC_HIT_PAD);
        b.min.x <= r[2] + p && b.max.x >= r[0] - p && b.min.z <= r[3] + p && b.max.z >= r[1] - p
    }

    /// The split layout once every part is built (the parts are what is replayed); None for a single
    /// scene or a split still being built.
    pub fn split(&self) -> Option<PortTileLayout> {
        self.tiles.filter(|_| self.parts_unbuilt == 0)
    }

    /// Marks the parts `bits` of a split scene stale; parts not built yet will be captured as the
    /// city is when they are.
    fn mark_parts(&mut self, bits: u64) {
        if self.tiles.is_some() {
            self.parts_dirty |= bits & !self.parts_unbuilt;
        }
    }
}

/// Exists only in Avenue: how far past a slot's region a static model change still counts for it
/// (world units): a tall building just behind the far edge of a classic frustum's ground
/// rectangle still shows in its scene.
pub const PORT_STATIC_HIT_PAD: f32 = 128.0;

/// Exists only in Avenue: how far (world units) the needed region may reach past a slot's region
/// and still replay it (float noise of the same classic frustum rebuilt after a zoom back).
pub const PORT_STATIC_REGION_EPSILON: f32 = 1.0;

/// Exists only in Avenue: an RAII scope of a zoom / rotation model swap (the model background
/// loader building the models of `(zoom, rotation)`, [`Render3D::port_zoom_model_swap`]): its
/// model inserts and removes only switch the quad grid between zoom levels, so they count for the
/// target slot alone and never for the other slots' resident scenes.
pub struct PortZoomModelSwap {
    render: Rc<Render3D>,
    prev: Option<u64>,
}

impl Drop for PortZoomModelSwap {
    fn drop(&mut self) {
        self.render.st.borrow_mut().port_zoom_model_swap = self.prev;
    }
}

/// Exists only in Avenue (live play, perf log): what reached the screen while a resident zoom's
/// background swap was pending ([`Render3D::port_swap_stats`]). A clean swap does no partial
/// update and queues no dirty rectangle: the replayed scene stays on screen untouched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PortSwapStats {
    /// Dirty rectangles `ProcessDirtyRectangleQueue` redrew (partial view updates and single
    /// model additions).
    pub partial_updates: u32,
    /// Dirty rectangles `AddDirtyRectangle` queued.
    pub dirty_rects: u32,
    /// `TerrainRedisplayed` rectangles dropped.
    pub terrain_suppressed: u32,
}

/// This exists only in Avenue: an active non-blocking proxy zoom swap. While the background loader
/// swaps visible occupants into `target_key` (`(mode, z_new, rot)`), frames 0..N replay the
/// resident neighbour VRAM slot `proxy_key` (`(mode, z_other, rot)`) with the new camera matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortProxySwap {
    /// The target slot being loaded in the background.
    pub target_key: u64,
    /// The resident neighbour slot replayed as an instant proxy.
    pub proxy_key: u64,
}

/// This exists only in Avenue: draws after a resident zoom's swap ended, during which a late
/// `TerrainRedisplayed` is still dropped ([`Render3D::port_terrain_redisplay_suppressed`]): the
/// message is posted by the swap's last cells and delivered on a following frame.
pub const PORT_SWAP_TERRAIN_GRACE_DRAWS: u8 = 2;

/// This exists only in Avenue: after the draw grace ([`PORT_SWAP_TERRAIN_GRACE_DRAWS`]) a late
/// `TerrainRedisplayed` is still dropped while messages keep arriving: each dropped message keeps
/// the window open for this long.
pub const PORT_SWAP_TERRAIN_QUIET: std::time::Duration = std::time::Duration::from_millis(300);

/// This exists only in Avenue: the longest the quiet window ([`PORT_SWAP_TERRAIN_QUIET`]) may stay
/// open after a zoom swap ended, so a real terrain edit is never dropped for longer than this.
pub const PORT_SWAP_TERRAIN_GRACE_MAX: std::time::Duration = std::time::Duration::from_millis(2500);

/// This exists only in Avenue: how far (world units) a Classic capture reaches past the view
/// frustum's ground rectangle ([`port_classic_capture_region`]) at zooms 0..=2, so a small pan
/// still finds the zoom's scene resident.
pub const PORT_CLASSIC_CAPTURE_PAD: f32 = 128.0;

/// This exists only in Avenue: Classic capture pad at zoom 3 (384 m = 24 cells), so normal panning
/// stays inside the VRAM slot and a zoom-out proxy covers zoom 2's viewport while staying well
/// under the per-slot VRAM cap.
pub const PORT_CLASSIC_CAPTURE_PAD_Z3: f32 = 384.0;

/// This exists only in Avenue: Classic capture pad at zoom 4 (256 m = 16 cells), so normal panning
/// stays inside the VRAM slot and a zoom-out proxy covers zoom 3's viewport while staying well
/// under the per-slot VRAM cap.
pub const PORT_CLASSIC_CAPTURE_PAD_Z4: f32 = 256.0;

/// This exists only in Avenue: the Classic capture pad (world units) for `zoom`.
pub fn port_classic_capture_pad(zoom: i32) -> f32 {
    match zoom {
        3 => PORT_CLASSIC_CAPTURE_PAD_Z3,
        4 => PORT_CLASSIC_CAPTURE_PAD_Z4,
        _ => PORT_CLASSIC_CAPTURE_PAD,
    }
}

/// This exists only in Avenue: the largest city side (world units) whose zoomed-out (zoom 0..=2)
/// Classic captures take the whole city, so every later pan at that zoom still replays the resident
/// slot (a whole 2048 m city at zoom 2 stays well under the per-slot VRAM cap).
pub const PORT_CLASSIC_FULL_CITY_MAX_SIDE: f32 = 2048.0;

/// This exists only in Avenue: the largest city side (world units) a zoomed-out Classic view takes
/// whole after a pan left its resident scene ([`port_classic_whole_city_on_pan`]).
pub const PORT_CLASSIC_PAN_CITY_MAX_SIDE: f32 = 4096.0;

/// This exists only in Avenue: whether a Classic capture at `zoom` should take the whole city
/// because the view panned off the resident scene (`pan_miss`): only zoomed out, on a city past
/// [`PORT_CLASSIC_FULL_CITY_MAX_SIDE`] (smaller ones are always taken whole) and up to
/// [`PORT_CLASSIC_PAN_CITY_MAX_SIDE`]. Later pans then replay it. A refused one (VRAM cap) is not
/// tried again, and refreshes of a changed scene stay padded, which is far cheaper.
pub fn port_classic_whole_city_on_pan(pan_miss: bool, city: [f32; 2], zoom: i32) -> bool {
    let side = city[0].max(city[1]);
    pan_miss && zoom <= 2 && side > PORT_CLASSIC_FULL_CITY_MAX_SIDE && side <= PORT_CLASSIC_PAN_CITY_MAX_SIDE
}

/// This exists only in Avenue: the region a Classic capture draws for a view whose frustum ground
/// rectangle is `needed` (cut to the city): zoomed out (`zoom <= 2`) on a city no larger than
/// [`PORT_CLASSIC_FULL_CITY_MAX_SIDE`], the whole city; otherwise `needed` grown by
/// [`port_classic_capture_pad`] and cut to the city. Always contains `needed`; `needed` itself
/// while the city size is unknown.
pub fn port_classic_capture_region(needed: &[f32; 4], city: [f32; 2], zoom: i32) -> [f32; 4] {
    if !(city[0] > 0.0 && city[1] > 0.0) {
        return *needed;
    }
    let p = port_classic_capture_pad(zoom);
    let r = port_clip_region_to_city(&[needed[0] - p, needed[1] - p, needed[2] + p, needed[3] + p], city);
    if r[0] > r[2] || r[1] > r[3] {
        return *needed;
    }
    if zoom <= 2 && city[0].max(city[1]) <= PORT_CLASSIC_FULL_CITY_MAX_SIDE {
        return [0.0, 0.0, city[0], city[1]];
    }
    r
}

/// This exists only in Avenue: the VRAM the city-load prebuild
/// ([`Render3D::port_prebuild_zoom_scenes`]) may fill with retained scenes, every zoom of the
/// current rotation together. A dense 4 km city's five whole-city scenes take about 645 MB. A lower
/// driver budget (`retained::total_budget`) bounds it further.
pub const PORT_PREBUILD_BUDGET_BYTES: u64 = 768 << 20;

/// This exists only in Avenue: the VRAM a prebuild capture keeps back for each zoom still to come,
/// so the last zooms are never starved by the first ones.
pub const PORT_PREBUILD_MIN_SLOT_BYTES: u64 = 48 << 20;

/// This exists only in Avenue: the margins (world units) around the view a prebuild capture narrows
/// to, widest first, when the zoom's whole loaded region does not fit its byte cap.
pub const PORT_PREBUILD_MARGINS: [f32; 3] = [1024.0, 512.0, 256.0];

/// This exists only in Avenue: the longest city side (world units: 256 cells) the city-load prebuild
/// ([`Render3D::port_prebuild_zoom_scenes_with`]) runs for. A giant city wider or deeper than that
/// opens on its starting zoom and captures every other zoom on its first visit.
pub const PORT_PREBUILD_MAX_CITY_SIDE: f32 = 4096.0;

/// This exists only in Avenue: how long the prebuild waits for one zoom's models to load before
/// capturing what is there over a narrower region.
pub const PORT_PREBUILD_LOAD_CAP: std::time::Duration = std::time::Duration::from_secs(20);

/// This exists only in Avenue: one prebuild capture
/// ([`Render3D::port_prebuild_zoom_scenes_with`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortPrebuildRequest {
    /// The world region the zoom's models are loaded over (None: unknown, or not finished).
    pub loaded: Option<[f32; 4]>,
    /// None: the whole loaded region; Some: the view grown by this margin.
    pub margin: Option<f32>,
    /// The capture's byte cap.
    pub max_bytes: u64,
}

/// This exists only in Avenue: the region a prebuild capture draws and the region its slot then
/// covers, for a Classic view whose frustum's ground rectangle is `needed` and which sees `seen`
/// (`needed` plus the tall buildings beyond it), both cut to the city. The whole loaded region is
/// drawn, and covers every view whose tall buildings it holds: shrunk by how far `seen` reaches
/// past `needed` on each side, except at the city's edges. With a margin: `seen` and `needed` grown
/// by it. None when the slot would not cover `needed`.
pub fn port_prebuild_regions(
    needed: &[f32; 4],
    seen: &[f32; 4],
    city: [f32; 2],
    loaded: Option<[f32; 4]>,
    margin: Option<f32>,
) -> Option<([f32; 4], [f32; 4])> {
    let grow = |r: &[f32; 4], p: f32| port_clip_region_to_city(&[r[0] - p, r[1] - p, r[2] + p, r[3] + p], city);
    let (drawn, claim) = if let Some(p) = margin {
        (grow(seen, p), grow(needed, p))
    } else {
        let l = port_clip_region_to_city(&loaded?, city);
        let m =
            [needed[0] - seen[0], needed[1] - seen[1], seen[2] - needed[2], seen[3] - needed[3]].map(|v| v.max(0.0));
        let claim = [
            if l[0] > 0.0 { l[0] + m[0] } else { l[0] },
            if l[1] > 0.0 { l[1] + m[1] } else { l[1] },
            if l[2] < city[0] { l[2] - m[2] } else { l[2] },
            if l[3] < city[1] { l[3] - m[3] } else { l[3] },
        ];
        if !port_region_contains(&l, seen) {
            return None;
        }
        (l, claim)
    };
    port_region_contains(&claim, needed).then_some((drawn, claim))
}

/// This exists only in Avenue: the region a Free / Orthographic prebuild capture `pb` draws (and its
/// slot then covers) for a view needing `needed` and seeing `visible`, both cut to the city: the
/// zoom's whole loaded region when it holds the view; with a margin, the visible region grown by
/// it; otherwise `padded`, the region a live capture takes.
pub fn port_prebuild_region(
    needed: &[f32; 4],
    visible: Option<[f32; 4]>,
    city: [f32; 2],
    pb: PortPrebuildRequest,
    padded: [f32; 4],
) -> [f32; 4] {
    let region = match pb.margin {
        None => pb.loaded.map(|l| port_clip_region_to_city(&l, city)),
        Some(m) => visible.map(|v| port_clip_region_to_city(&[v[0] - m, v[1] - m, v[2] + m, v[3] + m], city)),
    };
    region.filter(|r| port_region_contains(r, needed)).unwrap_or(padded)
}

/// This exists only in Avenue: the height above the terrain's highest point a camera's frustum is
/// still cut at, so the tallest buildings on the highest ground are in the visible region.
pub const PORT_BUILDING_HEADROOM: f32 = 640.0;
/// This exists only in Avenue: how far a query into a grid placed for another pitch reaches past
/// the converted rectangle, in container units.
const PORT_GRID_QUERY_PAD: f32 = 4.0;

/// This exists only in Avenue: how far the retained static scene's region reaches past the visible
/// region when it is captured, so orbiting, tilting and zooming replay it without a new capture:
/// this fraction of the visible region's longer side, clamped to [`PORT_STATIC_CAPTURE_PAD_MIN`]..
/// [`PORT_STATIC_CAPTURE_PAD_MAX`] world units ([`port_static_capture_pad`]). Unlike the earlier
/// fixed 1024 m pad, which grew a 400 x 300 m view into the whole 2 km city: measured with
/// `AVENUE_FRAME_LOG=1`, every capture drew all of it (277-334 ms).
pub const PORT_STATIC_CAPTURE_PAD_FRACTION: f32 = 0.25;
/// This exists only in Avenue: the smallest capture pad (world units), see
/// [`PORT_STATIC_CAPTURE_PAD_FRACTION`].
pub const PORT_STATIC_CAPTURE_PAD_MIN: f32 = 128.0;
/// This exists only in Avenue: the largest capture pad (world units), see
/// [`PORT_STATIC_CAPTURE_PAD_FRACTION`].
pub const PORT_STATIC_CAPTURE_PAD_MAX: f32 = 224.0;

/// This exists only in Avenue: static model changes in one `ProcessModelChangeQueue` batch (inside
/// the captured region) from which the retained static scene is captured again at once (major);
/// fewer are a minor change, refreshed lazily ([`PortStaticSlotState::minor_dirty`]).
pub const PORT_STATIC_MAJOR_HITS: u32 = 64;

/// This exists only in Avenue: while the camera stands still, a minor change is re-captured at most
/// this often, so an animated prop or streaming background loader does not cost a capture every
/// frame.
pub const PORT_STATIC_MINOR_COOLDOWN: std::time::Duration = std::time::Duration::from_millis(500);

/// This exists only in Avenue: a dirty rectangle covering at least this percentage of the viewport
/// is a major change of the retained static scene; a smaller one is minor.
pub const PORT_STATIC_MAJOR_RECT_PERCENT: i64 = 25;

/// This exists only in Avenue: whether a clean-enough retained static scene is replayed: always
/// without a minor change; with one, while the camera moves (never stall an orbit, tilt or zoom on
/// a prop tick) or within [`PORT_STATIC_MINOR_COOLDOWN`] of the last capture; otherwise it is
/// captured again.
pub fn port_static_replay_allowed(
    minor_dirty: bool,
    camera_moving: bool,
    last_capture: Option<std::time::Instant>,
) -> bool {
    !minor_dirty || camera_moving || last_capture.is_some_and(|t| t.elapsed() < PORT_STATIC_MINOR_COOLDOWN)
}

/// This exists only in Avenue: the capture pad for `visible` (`[min_x, min_z, max_x, max_z]`), see
/// [`PORT_STATIC_CAPTURE_PAD_FRACTION`].
pub fn port_static_capture_pad(visible: &[f32; 4]) -> f32 {
    let span = (visible[2] - visible[0]).max(visible[3] - visible[1]).max(0.0);
    (span * PORT_STATIC_CAPTURE_PAD_FRACTION).clamp(PORT_STATIC_CAPTURE_PAD_MIN, PORT_STATIC_CAPTURE_PAD_MAX)
}

/// This exists only in Avenue: converts a row-major matrix into GL column-major columns.
pub(crate) fn port_columns(m: &[f32; 16]) -> [[f32; 4]; 4] {
    [0, 1, 2, 3].map(|c| [m[c], m[4 + c], m[8 + c], m[12 + c]])
}

/// This exists only in Avenue: whether `inner` lies inside `outer`
/// (both `[min_x, min_z, max_x, max_z]`).
pub fn port_region_contains(outer: &[f32; 4], inner: &[f32; 4]) -> bool {
    port_region_contains_eps(outer, inner, 0.0)
}

/// This exists only in Avenue: [`port_region_contains`] with `outer` grown by `eps` on every side.
pub fn port_region_contains_eps(outer: &[f32; 4], inner: &[f32; 4], eps: f32) -> bool {
    inner[0] >= outer[0] - eps && inner[1] >= outer[1] - eps && inner[2] <= outer[2] + eps && inner[3] <= outer[3] + eps
}

/// This exists only in Avenue: whether two world rectangles `[min_x, min_z, max_x, max_z]` overlap
/// with positive area.
pub fn port_regions_overlap(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

/// This exists only in Avenue: the region a retained static scene is captured over: the visible
/// region grown by [`port_static_capture_pad`], clipped to the city `[0, w] x [0, d]` (when its
/// size is known).
pub fn port_static_capture_region(visible: &[f32; 4], city: [f32; 2]) -> [f32; 4] {
    let p = port_static_capture_pad(visible);
    let r = [visible[0] - p, visible[1] - p, visible[2] + p, visible[3] + p];
    let c = port_clip_region_to_city(&r, city);
    if c[0] > c[2] || c[1] > c[3] { [0.0, 0.0, city[0], city[1]] } else { c }
}

/// This exists only in Avenue: `r` cut to the city `[0, w] x [0, d]` (unchanged while the city size
/// is unknown); an empty cut is an inverted rectangle every region contains.
pub fn port_clip_region_to_city(r: &[f32; 4], city: [f32; 2]) -> [f32; 4] {
    if !(city[0] > 0.0 && city[1] > 0.0) {
        return *r;
    }
    let c = [r[0].max(0.0), r[1].max(0.0), r[2].min(city[0]), r[3].min(city[1])];
    if c[0] > c[2] || c[1] > c[3] { [f32::MAX, f32::MAX, -f32::MAX, -f32::MAX] } else { c }
}

/// Returns the graphics driver. It is dereferenced without a null check.
fn g_driver() -> Rc<dyn GDriverInterface> {
    with_driver_statics(|s| s.g_driver.clone()).expect("cSC43DRender::mpGDriver is null")
}

/// Uses the `x86_64` libm sinf, bit for bit, because Rust's `f32::sin` (arm64 libm) is one ulp off at index 3 of the sine table. Checked by the `r8_o0_07a_shake_tables` fixture.
fn sinf_x86(x: f32) -> f32 {
    framework::x86_libm::sinf(x)
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// A terrain pick callback: two ray points, the hit point, and two flags; answers whether it hit.
type PickFn<'a> = dyn FnMut(&[f32; 3], &[f32; 3], &mut [f32; 3], bool, bool) -> bool + 'a;

/// Floor of `x + -0.5 + 12582912.0`, computed from the bit pattern minus 0x4b400000, plus 1 when the value equals it exactly.
fn magic_floor(x: f32) -> u32 {
    let bits = (x + -0.5f32 + 12582912.0f32).to_bits();
    let k = bits.wrapping_sub(0x4b40_0000);
    let k1 = bits.wrapping_sub(0x4b3f_ffff);
    if x == (k1.cast_signed()).to_f32_lossy() { k1 } else { k }
}

/// Linearly samples a shake curve at `t` in [0, 1]. The index is converted back from the zero-extended u32.
fn sample_curve(curve: &[f32], t: f32) -> f32 {
    let n = (curve.len().trunc::<u32>()).wrapping_sub(1);
    if n == 0 {
        return curve[0];
    }
    let x = (u64::from(n).to_f32_lossy()) * t;
    let k = magic_floor(x);
    let frac = x - (u64::from(k).to_f32_lossy());
    let a = curve[k as usize];
    if frac > 0.0 { a + frac * (curve[k as usize + 1] - a) } else { a }
}

/// Samples a shake table by linear interpolation: (1 - f) * t[k] + f * t[k + 1].
fn sample_table(table: &[Vector2], t: f32) -> Vector2 {
    let n = (table.len().trunc::<u32>()).wrapping_sub(1);
    if n == 0 {
        return table[0];
    }
    let x = t * (u64::from(n).to_f32_lossy());
    let k = magic_floor(x);
    let frac = x - (u64::from(k).to_f32_lossy());
    if frac > 0.0 {
        let g = 1.0f32 - frac;
        let a = table[k as usize];
        let b = table[k as usize + 1];
        let ax = g * a.x;
        let ay = g * a.y;
        Vector2 { x: frac * b.x + ax, y: frac * b.y + ay }
    } else {
        table[k as usize]
    }
}

/// One colour channel of `DrawViewportRectangle`: `f2i(c + 49152.0) - 0x47400000` (c * 256 rounded),
/// minus itself >> 8, then i2f/f2i into the vertex byte.
fn color_channel(c: f32) -> u8 {
    let n = (c + 49152.0f32).to_bits().wrapping_sub(0x4740_0000);
    let v = n.wrapping_sub(n >> 8);
    cvttss2si(u64::from(v).to_f32_lossy()).trunc::<u8>()
}

/// Four (x, y, z, u, v) vertices as the bytes `DrawPrims` takes (vertex format 2, 20 B each).
fn quad_bytes(v: &[[f32; 5]; 4]) -> Vec<u8> {
    v.iter().flatten().flat_map(|f| f.to_le_bytes()).collect()
}

fn rect_ltrb(r: &IntRect) -> [i32; 4] {
    [r.left, r.top, r.right, r.bottom]
}

/// This exists only in Avenue: the matrices and lighting of the current 3D view
/// ([`Render3D::port_frame_matrices`]), for the host's shader frame block. Matrices are rows
/// (`m[row][col]`), column vectors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortFrameMatrices {
    pub view: [[f32; 4]; 4],
    pub proj: [[f32; 4]; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    pub camera_pos: [f32; 4],
    pub sun_dir: [f32; 4],
    pub fog_color: [f32; 4],
    pub fog_range: [f32; 4],
}

impl Default for PortFrameMatrices {
    fn default() -> Self {
        let id = rows4(&IDENTITY16);
        Self {
            view: id,
            proj: id,
            inv_view_proj: id,
            camera_pos: [0.0, 0.0, 0.0, 1.0],
            sun_dir: [0.0; 4],
            fog_color: [0.0; 4],
            fog_range: [0.0; 4],
        }
    }
}

const IDENTITY16: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

fn rows4(m: &[f32; 16]) -> [[f32; 4]; 4] {
    [0, 1, 2, 3].map(|r| [m[4 * r], m[4 * r + 1], m[4 * r + 2], m[4 * r + 3]])
}

/// `a * b` of two row-major 4x4 (in f64).
pub(crate) fn port_mul4(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    #[allow(clippy::cast_possible_truncation)]
    crate::free_camera::mul4(&a.map(f64::from), &b.map(f64::from)).map(|v| v as f32)
}

/// The inverse of a row-major 4x4 (in f64); `None` when singular.
fn port_invert4(m: &[f32; 16]) -> Option<[f32; 16]> {
    #[allow(clippy::cast_possible_truncation)]
    crate::free_camera::invert4(&m.map(f64::from)).map(|i| i.map(|v| v as f32))
}

/// Plain-data render state: no interior mutability, `Send + Sync`; lives in `Render3D::st`.
pub struct RenderState {
    /// Whether initialization has finished.
    pub initialized: bool,
    /// Whether the render system is borrowed rather than owned.
    pub render_system_borrowed: bool,
    /// Whether the background picture is enabled.
    pub background_picture_enabled: bool,
    /// The background picture's texture id, and its width and height.
    pub background_texture: u32,
    pub background_size: [i32; 2],
    /// The flag that the background picture setter keeps and the getter returns.
    pub background_flag: bool,
    /// When set, draw clears to (0.6, 0.6, 0.7) first (nothing in this port sets it: zero,
    /// as the constructor leaves it).
    pub clear_to_sky_color: bool,
    /// Whether the background is transparent.
    pub transparent_background: bool,
    /// The viewport width and height.
    pub viewport_width: i32,
    pub viewport_height: i32,
    /// The viewport rectangle (the viewport size setter writes its last two entries).
    pub viewport_rect: [i32; 4],
    /// The subpixel image bias.
    pub subpixel_bias: [f32; 2],
    /// Projection state minus 1, as set by the camera setter.
    pub projection_state: i32,
    /// The view state, set by the 3D camera view setter.
    pub view_state: i32,
    /// The UI projection matrix that the UI camera view setter loads.
    pub ui_matrix: [f32; 16],
    /// The current camera view (1 = 2D, 2 = 3D, 3 = UI, 0 = none).
    pub camera_view: u32,
    pub lighting_enabled: bool,
    pub view_fog_enabled: bool,
    /// The width of the quad grid, set when the quad grid is created.
    pub quad_grid_width: f32,
    /// The viewport clear colour.
    pub viewport_clear_color: [f32; 4],
    /// Cleared when the viewport clear colour is set.
    pub clear_color_applied: u8,
    /// The clear depth.
    pub clear_depth_value: f32,
    /// Whether the model change queue is being processed.
    pub processing_model_changes: bool,
    pub dirty_rect_count: i32,
    pub dirty_area: i32,
    /// The id to give the next shake.
    pub next_shake_id: u32,
    /// The shake offsets in pixels.
    pub shake_offset: [i32; 2],
    /// The time of the last shake offset update.
    pub last_shake_time: f32,
    pub map_scale_factor: i32,
    /// Exists only in Avenue: whether `map_scale_factor` was raised for a city larger than the original's (see
    /// [`Render3D::fit_map_scale_to_city`]), so the next original city puts it back to 1.
    pub port_city_scaled: bool,
    /// The draw statistics that the two stats string functions print, one entry per counter.
    pub stats: [u32; 19],
    /// Exists only in Avenue (live play): the camera pitch `[cos, sin]` the grid's elements are
    /// placed for. A zoom change at the same rotation keeps that placement (see
    /// [`Self::port_resync_quad_grid`]). `None` in deterministic runs.
    pub port_grid_pitch: Option<[f32; 2]>,
    /// Exists only in Avenue (live play): the queued model changes whose box reaches the viewport
    /// (see [`Self::port_note_model_change`]); the live stand-in for the queue length that the
    /// original turns into a full view update at 200. Reset when the queue is processed or cleared
    /// and by a full view update.
    pub port_visible_model_changes: u32,
    /// The frame counter that dirty rectangles carry.
    pub draw_frame_counter: i32,
    pub dirty_frame_counter: i32,
    /// The dirty area above which a full view update is done (constructor: 0x7fffffff).
    pub max_dirty_area: i32,
    /// Set to 40000 at initialization.
    pub value_320: i32,
    pub dirty_rect_frame_base: i32,
    /// Per rotation, the x and y offsets `WorldToContainerRect` adds to the fixed
    /// view coordinates.
    pub container_offset_x: [f32; 4],
    pub container_offset_y: [f32; 4],
    /// The backing store may be used. `DoMessage` 0xc9f775bb sets `partial_backing_store_allowed`
    /// from it.
    pub backing_store_usable: bool,
    /// The camera movement in whole pixels (`DoMessage` 0xa6b79612).
    pub camera_move_x: i32,
    pub camera_move_y: i32,
    /// The fog colour `DoTranslatedViewUpdate` hands to `SetFog`.
    pub fog_color: [f32; 4],
    /// Fog start and end distances, handed to the fog setup when the view is updated. The constructor sets them to 10000.0 and 15000.0.
    pub fog_range: [f32; 2],
    /// Exists only in Avenue: the camera's (projection state, view state) last pushed by
    /// `set_3d_camera_view_port` in a port camera mode (Free / Orthographic), so a moved camera is
    /// pushed again.
    pub port_pushed_camera_states: Option<(i32, i32)>,
    /// Exists only in Avenue: inside a zoom / rotation model swap ([`PortZoomModelSwap`]), the slot
    /// it builds: model changes and full view updates then count for that slot alone.
    pub port_zoom_model_swap: Option<u64>,
    /// Exists only in Avenue: the (view, projection) of the last `port_draw_static`, to tell a
    /// moving camera.
    pub port_last_static_camera: Option<([f32; 16], [f32; 16])>,
    /// Exists only in Avenue, for live play: whether it was night (`is_night()`) when the retained
    /// static scenes were last captured or relit; None before the first static draw of a city.
    /// [`Render3D::port_lighting_full_view_update`] marks every slot stale when it flips.
    pub port_last_static_night: Option<bool>,
    /// Exists only in Avenue, for live play: the slot whose last static draw replayed a scene
    /// captured before a city edit ([`PortStaticSlotState::edit_dirty`]): the screen shows the city
    /// without the edit until [`Render3D::port_refresh_replayed_edit`] refreshes it.
    pub port_edit_replayed: Option<u64>,
    /// The world region `[min_x, min_z, max_x, max_z]` of the last edit overlay drawn on top of a
    /// replayed scene ([`Render3D::port_draw_edit_overlay`]); None before the first.
    pub port_edit_overlay_region: Option<[f32; 4]>,
    /// Exists only in Avenue, for live play: the slot the next static draw captures again instead
    /// of replaying (set by [`Render3D::port_refresh_replayed_edit`]).
    pub port_edit_refresh: Option<u64>,
    /// Exists only in Avenue, for the live-play perf log: during a resident zoom's background swap
    /// ([`PortStaticSlotState::swap_pending`]), the partial redraws `ProcessDirtyRectangleQueue`
    /// did, the dirty rectangles `AddDirtyRectangle` queued and the `TerrainRedisplayed` rectangles
    /// dropped ([`Render3D::port_terrain_redisplay_suppressed`]); the `zoom-swap done` line
    /// prints and resets them ([`Render3D::port_take_swap_stats`]).
    pub port_swap_stats: PortSwapStats,
    /// Exists only in Avenue, for live play: draws left after a resident zoom's swap ended during
    /// which a `TerrainRedisplayed` posted by its last cells is still dropped (see
    /// [`Render3D::port_terrain_redisplay_suppressed`]).
    pub port_swap_grace: u8,
    /// Exists only in Avenue, for live play: until when a late `TerrainRedisplayed` is still
    /// dropped after the draw grace ran out, with the hard limit the window never passes
    /// ([`PORT_SWAP_TERRAIN_QUIET`], [`PORT_SWAP_TERRAIN_GRACE_MAX`]).
    pub port_swap_grace_window: Option<(std::time::Instant, std::time::Instant)>,
    /// Exists only in Avenue, for live play: active non-blocking proxy zoom swap (replaying a
    /// neighbour VRAM slot on Frame 0..N while visible cells of `target_key` stream in the
    /// background).
    pub port_proxy_swap: Option<PortProxySwap>,
    /// Exists only in Avenue, for the live-play perf log: the slot a zoom or rotation change
    /// switched to and the static draws since, until the first draw that shows that slot's own
    /// scene (the `zoom-ready` line).
    pub port_view_change_probe: Option<(u64, u32, std::time::Instant)>,
    /// Exists only in Avenue, for live play: the city-load prebuild of every zoom's retained scene
    /// is still to run ([`Render3D::port_prebuild_zoom_scenes`], on the first draw after
    /// `InitImpl`).
    pub port_prebuild_pending: bool,
    /// Exists only in Avenue: inside the prebuild, no zoom is replayed as another's proxy (each is
    /// captured from its own models).
    pub port_prebuilding: bool,
    /// Exists only in Avenue: the prebuild capture the next [`Render3D::port_draw_static`]
    /// takes.
    pub port_prebuild_request: Option<PortPrebuildRequest>,
    /// Exists only in Avenue: while one tile part of a split scene is captured or drawn, its layout
    /// and tile: the static view then draws only the models that tile owns ([`PortTileLayout`]).
    pub port_tile_owner: Option<(PortTileLayout, usize)>,
    /// Exists only in Avenue: how many static models the last tile part drawn found
    /// ([`Self::port_tile_owner`]); none means the part is empty.
    pub port_tile_models: usize,
    /// Exists only in Avenue (live play): set while a dirty rectangle of a change at a known world
    /// place is queued (redisplayed terrain, an edit patch). A major mark it causes (a large
    /// rectangle, or a dirty area overflow) leaves a scene that refreshes such changes by parts
    /// ([`Render3D::port_slot_tileable`]) only slightly stale instead of capturing it whole.
    pub port_located_dirty: bool,
    /// Exists only in Avenue (live play): the last static draw of a port camera saw it move, so the
    /// frame skips saving the backing store ([`Render3D::port_skip_backing_store_save`]).
    pub port_static_camera_moved: bool,
    /// When the static view's camera last changed (live play); split builds wait for it to settle.
    pub port_camera_moved_at: Option<std::time::Instant>,
    /// Set while inside `DoTranslatedViewUpdate`.
    pub in_translated_update: bool,
    /// The city size along X and Z.
    pub city_size: [f32; 2],
    /// Set while inside `ProcessDirtyRectangleQueue`.
    pub processing_dirty_rects: bool,
    /// Whether the view cleanup is on, and whether it is pending (`DoViewCleanup`).
    pub view_cleanup_on: bool,
    pub view_cleanup_pending: bool,
    /// The rectangle still to clean up, and the width cleaned per step.
    pub cleanup_rect: [i32; 4],
    pub cleanup_step: i32,
    pub cleanup_delay: u32,
    /// The list of dirty rectangles, emptied when the dirty rectangle queue is cleared.
    pub dirty_rects: Vec<[i32; 4]>,
    /// The active shakes (a list; index 0 is the front, where new ones go).
    pub shakes: Vec<Shake>,
    /// The shake timer, an `Timer` running in units of 5.
    pub shake_timer: crate::timer::Timer,
    /// Exists only in Avenue: queued model changes made inside a zoom model swap (the model's
    /// address), with the swap's slot, classified by `process_model_change_queue` as swaps.
    pub port_swap_queued: std::collections::HashMap<usize, u64>,
    /// Exists only in Avenue: edit rectangles (viewport pixels) of the standing view still to be
    /// queued for redraw, [`PORT_EDIT_PATCH_RECTS_PER_DRAW`] per draw.
    pub port_edit_patch_pending: Vec<[i32; 4]>,
    /// Exists only in Avenue: the slots whose whole-city capture was refused
    /// ([`port_classic_whole_city_on_pan`]).
    pub port_whole_city_refused: std::collections::BTreeSet<u64>,
    /// Exists only in Avenue: the slots whose split ran out of VRAM: they are captured whole.
    pub port_split_refused: std::collections::BTreeSet<u64>,
    /// The view cleanup timer, and the milliseconds to wait between steps.
    pub cleanup_timer: crate::timer::Timer,
    /// Driver name and version strings.
    pub driver_name: EngineString,

    pub driver_version: EngineString,
}

impl Default for RenderState {
    fn default() -> Self {
        Self {
            initialized: false,
            render_system_borrowed: false,
            background_picture_enabled: false,
            background_texture: 0,
            background_size: [0; 2],
            background_flag: false,
            clear_to_sky_color: false,
            transparent_background: false,
            viewport_width: 0,
            viewport_height: 0,
            viewport_rect: [0; 4],
            subpixel_bias: [0.0; 2],
            projection_state: 0,
            view_state: 0,
            ui_matrix: [0.0; 16],
            camera_view: 0,
            lighting_enabled: false,
            view_fog_enabled: false,
            quad_grid_width: 0.0,
            viewport_clear_color: [0.0; 4],
            clear_color_applied: 0,
            clear_depth_value: 0.0,
            processing_model_changes: false,
            dirty_rect_count: 0,
            dirty_area: 0,
            next_shake_id: 0,
            shake_offset: [0; 2],
            last_shake_time: 0.0,
            map_scale_factor: 0,
            port_city_scaled: false,
            stats: [0; 19],
            port_grid_pitch: None,
            port_visible_model_changes: 0,
            draw_frame_counter: 0,
            dirty_frame_counter: 0,
            max_dirty_area: 0,
            value_320: 0,
            dirty_rect_frame_base: 0,
            container_offset_x: [0.0; 4],
            container_offset_y: [0.0; 4],
            backing_store_usable: false,
            camera_move_x: 0,
            camera_move_y: 0,
            fog_color: [0.0; 4],
            fog_range: [0.0; 2],
            port_pushed_camera_states: None,
            port_zoom_model_swap: None,
            port_last_static_camera: None,
            port_last_static_night: None,
            port_edit_replayed: None,
            port_edit_overlay_region: None,
            port_edit_refresh: None,
            port_swap_stats: PortSwapStats::default(),
            port_swap_grace: 0,
            port_swap_grace_window: None,
            port_proxy_swap: None,
            port_view_change_probe: None,
            port_prebuild_pending: false,
            port_prebuilding: false,
            port_prebuild_request: None,
            port_tile_owner: None,
            port_tile_models: 0,
            port_located_dirty: false,
            port_static_camera_moved: false,
            port_camera_moved_at: None,
            in_translated_update: false,
            city_size: [0.0; 2],
            processing_dirty_rects: false,
            view_cleanup_on: false,
            view_cleanup_pending: false,
            cleanup_rect: [0; 4],
            cleanup_step: 0,
            cleanup_delay: 0,
            dirty_rects: Vec::new(),
            shakes: Vec::new(),
            shake_timer: crate::timer::Timer::new(5),
            port_swap_queued: std::collections::HashMap::new(),
            port_edit_patch_pending: Vec::new(),
            port_whole_city_refused: Default::default(),
            port_split_refused: Default::default(),
            cleanup_timer: crate::timer::Timer::new(4),
            driver_name: EngineString::new(),
            driver_version: EngineString::new(),
        }
    }
}

/// Short-lived access to `RefCell<RenderState>`: the guard never escapes the closure.
pub trait StAccess {
    /// Reads from the state.
    fn rd<R>(&self, f: impl FnOnce(&RenderState) -> R) -> R;
    /// Mutates the state.
    fn wr<R>(&self, f: impl FnOnce(&mut RenderState) -> R) -> R;
}

impl StAccess for RefCell<RenderState> {
    fn rd<R>(&self, f: impl FnOnce(&RenderState) -> R) -> R {
        f(&self.borrow())
    }
    fn wr<R>(&self, f: impl FnOnce(&mut RenderState) -> R) -> R {
        f(&mut self.borrow_mut())
    }
}
/// Fields are kept in a fixed order so their offsets can be documented.
pub struct Render3D {
    /// Self handle: `target`, `init_impl` and the draw-context setup (interface methods the game
    /// calls through `&dyn`) hand out `this`, and no `Rc` reaches them.
    pub me: Weak<Render3D>,
    /// All plain-data state (flags, viewport scalars, counters, rects, timing); `Send + Sync` inside, one short-lived borrow at a time.
    pub st: RefCell<RenderState>,
    /// The reference count.
    pub ref_count: framework::refcount::RefCount,
    /// Driver information for the graphic system.
    pub graphic_system_info: RefCell<Option<Rc<dyn GraphicSystemDriverInfo>>>,
    /// The graphics system interface.
    pub graphic_system: RefCell<Option<Rc<dyn GraphicSystem2Interface>>>,
    /// The render options object.
    pub options: RefCell<Option<Rc<dyn RenderOptions>>>,
    /// The same object viewed as the render properties interface, set up at init, for the draw
    /// context.
    pub render_properties: RefCell<Option<Rc<dyn RenderPropertiesInterface>>>,
    /// The background picture buffer.
    pub background_picture: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Whether the backing store may take partial rectangles.
    pub partial_backing_store_allowed: Cell<bool>,
    /// The 3D camera.
    pub camera: RefCell<Option<Rc<dyn RenderCamera>>>,
    /// The controller for the camera.
    pub camera_control: RefCell<Option<Rc<dyn RenderCameraControl>>>,
    /// The 2D camera.
    pub camera_2d: RefCell<Option<Rc<dyn RenderCamera>>>,
    /// The same 2D camera, held as the camera object itself.
    pub camera_2d_obj: RefCell<Option<Rc<std::cell::RefCell<Camera>>>>,
    /// As the render getters hand them out: the 3D camera (`Camera`), the camera control's
    /// av_iface face, the concrete `ViewUtilities` and the `DrawContext`; the fields above
    /// are the same objects through this file's traits.
    pub camera_obj: RefCell<Option<Rc<RefCell<Camera>>>>,
    pub camera_control_obj: RefCell<Option<Rc<CameraControlImpl>>>,
    pub view_utilities_obj: RefCell<Option<Rc<crate::view_utilities::ViewUtilitiesCell>>>,
    pub draw_context_obj: RefCell<Option<Rc<::av_scene3d::draw_context::DrawContext>>>,
    pub view_utilities: RefCell<Option<Rc<dyn RenderViewUtilities>>>,
    pub lighting_manager: RefCell<Option<Rc<dyn LightingManagerInterface>>>,
    pub draw_context: RefCell<Option<Rc<dyn RenderDrawContext>>>,
    /// The view object lists.
    pub view_object_lists: [RefCell<Vec<ViewObjectInfo>>; 4],
    /// Scratch snapshot of a view object list while its objects update, kept between frames so the
    /// per-frame update allocates nothing ([`Render3D::update_view_object_list`]).
    view_object_scratch: Cell<Vec<Rc<dyn ViewObject3DInterface>>>,
    /// The sort lists and overlay list of the dynamic view draw, kept between frames so the per-frame draw allocates
    /// nothing ([`Render3D::draw_dynamic_view`]).
    dynamic_draw_scratch: Cell<DynamicDrawScratch>,
    /// The terrain view object.
    pub terrain_view: RefCell<Option<Rc<dyn ViewObject3DInterface>>>,
    /// The queue of model changes.
    pub model_change_queue: RefCell<Vec<ModelChangeQueueItem>>,
    /// The dirty rectangle queue (a list).
    pub dirty_rectangle_queue: RefCell<Vec<DirtyRectangleQueueItem>>,
    /// The quad grid of the model grid elements.
    pub quad_grid: RefCell<Option<::av_lib::quad_grid::QuadGrid>>,
    pub backing_store_valid: Cell<bool>,
    /// A full view update is pending (dirty rectangles are ignored meanwhile).
    pub full_view_update: Cell<bool>,
    pub view_frustum_rect_valid: Cell<i32>,
    pub draw_frustum_rect_valid: Cell<i32>,
    /// Exists only in Avenue, for speed in live play: the retained static scene slots
    /// (`graphic::wgpu_driver` `render::retained`), one per camera mode, zoom and rotation
    /// ([`port_static_slot_key`]). A zoom or rotation change keeps the other slots: only a world
    /// change (fog, lighting, view objects, non-camera full view updates, large dirty rectangles,
    /// static model changes in their regions outside a zoom swap) dirties them.
    pub port_static_slots: RefCell<std::collections::HashMap<u64, PortStaticSlotState>>,
    /// The cached view and draw frustum container rectangles, each with a valid flag
    /// (`GetVisibleContainerRect`).
    pub view_frustum_rect: Cell<[f32; 4]>,
    pub draw_frustum_rect: Cell<[f32; 4]>,
    /// The terrain, with its reference count increased when stored.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
}

/// Returns the timer's elapsed time as a float, computed from its millisecond count (plus the live tick difference while running).
/// Unit 3 multiplies by 1000.0, unit 4 casts directly, unit 5 divides by 1000.0, unit 6 divides by 60000.0; any other unit yields 0.
fn timer_elapsed_seconds(t: &crate::timer::Timer) -> f32 {
    let mut ms = t.elapsed;
    if t.start != 0 {
        ms = ms.wrapping_sub(t.start).wrapping_add(u64::from(crate::timer::sdl_get_ticks()));
    }
    match t.units {
        3 => ms.to_f32_lossy() * 1000.0f32,
        4 => ms.to_f64_lossy().to_f32_lossy(),
        5 => ms.to_f32_lossy() / 1000.0f32,
        6 => ms.to_f32_lossy() / 60000.0f32,
        _ => 0.0,
    }
}

/// Reads the float values of property `id` from the property holder.
fn property_floats(h: &dyn PropertyHolderInterface, id: u32) -> Option<Vec<f32>> {
    crate::lighting_manager::prop_vec_f32(h, id)
}

/// The shared Camera (`Rc<RefCell<Camera>>`, as `DrawContext::SetCamera` in av_scene3d
/// `draw_context.rs` takes it) as this file's [`RenderCamera`].
pub struct CameraRef(pub Rc<std::cell::RefCell<Camera>>);

impl CameraRef {
    fn cam(&self) -> &RefCell<Camera> {
        &self.0
    }
}

impl RenderCamera for CameraRef {
    framework::delegate! { to self.cam().borrow_mut();
        /// Sets the camera's subview rectangle from x, y, width and height.
        fn set_subview(&self, x: f32, y: f32, width: f32, height: f32);
        /// Clears any subview set on the camera.
        fn clear_subview(&self);
        /// Sets the camera's depth size.
        fn set_depth_size(&self, depth: f32);
    }
    /// Returns the camera's projection state.
    fn get_projection_state(&self) -> i32 {
        self.cam().borrow().projection_state().cast_signed()
    }
    /// Returns the camera's view state.
    fn get_view_state(&self) -> i32 {
        self.cam().borrow().view_state().cast_signed()
    }
    /// Computes the eye ray for a screen point; always reports success (true).
    fn get_eye_ray(&self, screen: &Vector2, origin: &mut Vector3, dir: &mut Vector3) -> bool {
        let (o, d) = self.cam().borrow_mut().eye_ray([screen.x, screen.y]);
        *origin = Vector3 { x: o[0], y: o[1], z: o[2] };
        *dir = Vector3 { x: d[0], y: d[1], z: d[2] };
        true
    }
    fn camera_rc(&self) -> Option<Rc<RefCell<Camera>>> {
        Some(self.0.clone())
    }
}

/// The shared Camera as the camera of this file.
fn camera_from_any(c: &Rc<std::cell::RefCell<Camera>>) -> Rc<dyn RenderCamera> {
    Rc::new(CameraRef(c.clone()))
}

impl Render3D {
    /// The members as the constructor leaves them where this file knows them (the ctor is
    /// another sheet's): zero, empty, the shake timer of units 5.
    pub fn new_zeroed() -> Rc<Self> {
        Rc::new_cyclic(|me| Render3D {
            me: me.clone(),
            st: RefCell::new(RenderState::default()),
            ref_count: framework::refcount::RefCount::new(0),
            graphic_system_info: RefCell::new(None),
            graphic_system: RefCell::new(None),
            options: RefCell::new(None),
            render_properties: RefCell::new(None),
            background_picture: RefCell::new(None),
            partial_backing_store_allowed: Cell::new(false),
            camera: RefCell::new(None),
            camera_control: RefCell::new(None),
            camera_2d: RefCell::new(None),
            camera_2d_obj: RefCell::new(None),
            camera_obj: RefCell::new(None),
            camera_control_obj: RefCell::new(None),
            view_utilities_obj: RefCell::new(None),
            draw_context_obj: RefCell::new(None),
            view_utilities: RefCell::new(None),
            lighting_manager: RefCell::new(None),
            draw_context: RefCell::new(None),
            view_object_lists: Default::default(),
            view_object_scratch: Cell::new(Vec::new()),
            dynamic_draw_scratch: Cell::new(DynamicDrawScratch::default()),
            terrain_view: RefCell::new(None),
            model_change_queue: RefCell::new(Vec::new()),
            dirty_rectangle_queue: RefCell::new(Vec::new()),
            quad_grid: RefCell::new(None),
            backing_store_valid: Cell::new(false),
            full_view_update: Cell::new(false),
            view_frustum_rect_valid: Cell::new(0),
            draw_frustum_rect_valid: Cell::new(0),
            port_static_slots: RefCell::new(std::collections::HashMap::new()),
            view_frustum_rect: Cell::new([0.0; 4]),
            draw_frustum_rect: Cell::new([0.0; 4]),
            terrain: RefCell::new(None),
        })
    }

    fn dc(&self) -> Rc<dyn RenderDrawContext> {
        self.draw_context.borrow().clone().expect("cSC43DRender::drawContext is null")
    }

    /// Adds the object to the list, keeping it ordered by priority: it goes before the first entry with a larger priority, otherwise at the end.
    /// The list takes a new reference to the object (an Rc clone).
    pub fn insert_into_view_object_list(
        list: &mut Vec<ViewObjectInfo>,
        object: &Rc<dyn ViewObject3DInterface>,
        priority: u32,
    ) {
        let info = ViewObjectInfo { object: object.clone(), priority };
        match list.iter().position(|e| e.priority > priority) {
            Some(i) => list.insert(i, info),
            None => list.push(info),
        }
    }

    /// Removes the first entry for that object from the list and releases it.
    pub fn remove_from_view_object_list(
        list: &mut Vec<ViewObjectInfo>,
        object: &Rc<dyn ViewObject3DInterface>,
    ) -> bool {
        let p = Rc::as_ptr(object).cast::<u8>();
        match list.iter().position(|e| Rc::as_ptr(&e.object).cast::<u8>() == p) {
            Some(i) => {
                list.remove(i);
                true
            }
            None => false,
        }
    }

    /// Releases every object in the list in order, then empties the list.
    pub fn clear_view_object_list(list: &mut Vec<ViewObjectInfo>) {
        for e in list.drain(..) {
            drop(e);
        }
    }

    /// Runs once: deletes the backing store FBO when there is a driver, then releases the driver and both extensions.
    pub fn static_shutdown() -> bool {
        with_driver_statics(|s| {
            if !s.initialized {
                return true;
            }
            s.initialized = false;
            if s.g_driver.is_some() {
                if s.backing_store_fbo != 0 {
                    if let Some(ops) = &s.framebuffer_ops {
                        ops.delete_framebuffer(s.backing_store_fbo);
                    }
                    s.backing_store_fbo = 0;
                }
                s.g_driver = None;
            }
            s.buffer_region_extension = None;
            s.snapshot_extension = None;
            true
        })
    }

    /// Builds the quad grid for the current scale: the stored value becomes scale * 8192, and the grid is a new QuadGrid(1, 1) sized (8192 * scale, scale * 32).
    pub fn create_quad_grid(&self) -> ::av_lib::quad_grid::QuadGrid {
        self.st.borrow_mut().quad_grid_width = self.st.rd(|s| s.map_scale_factor).to_f32_lossy() * 8192.0f32;
        let mut g = ::av_lib::quad_grid::QuadGrid::new(1.0, 1.0);
        let scale = self.st.rd(|s| s.map_scale_factor).to_f32_lossy();
        g.set_size(8192.0f32 * scale, scale * 32.0f32);
        g
    }

    /// Reads the exemplar properties 0x6534284a, 0x690f693f and 0x4a639ef2 from the resource manager (type 0xa52160f5), passes its property holder to [`Self::apply_properties`], then releases it.
    pub fn read_properties(&self) {
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else {
            // Unlike the original game, the resource manager is checked rather than called
            // unchecked.
            return;
        };
        let Some(res) = rm.get_resource(&RENDER_PROPERTIES_KEY, IID_ISC_RES_EXEMPLAR) else { return };
        let Some(ex) = res.role::<dyn ResExemplarInterface>() else { return };
        if let Some(h) = ex.as_isc_property_holder() {
            self.apply_properties(&*h);
        }
    }

    /// Reads properties 0xea639fb1 + i for i in 0..10 as float lists; exactly 4 floats set highlight colour i.
    pub fn apply_properties(&self, h: &dyn PropertyHolderInterface) {
        for i in 0..11u32 {
            if let Some(v) = property_floats(h, PROP_HIGHLIGHT_COLOR_0 + i)
                && v.len() == 4
            {
                self.dc().set_highlight_color(i, &[v[0], v[1], v[2], v[3]]);
            }
        }
    }

    /// Does nothing while the queue is being processed.
    /// Otherwise each queued model with a grid element (custom data, slot 5) loses flags 0x18 from its flags word and is removed from the grid, its entry nulled in the meantime. Every model is released and the queue is emptied.
    pub fn clear_model_change_queue(&self) {
        if self.st.rd(|s| s.processing_model_changes) {
            return;
        }
        self.st.borrow_mut().processing_model_changes = true;
        let mut i = 0;
        loop {
            let model = {
                let q = self.model_change_queue.borrow();
                if i >= q.len() {
                    break;
                }
                q[i].model.clone()
            };
            if let Some(m) = model {
                // SAFETY: the custom data of an inserted model is its GridElement3D.
                if let Some(ge) = GridElement3DData::of_model(m.as_ref()) {
                    ge.set_fa(ge.fa() & 0xffe7);
                    let taken = self.model_change_queue.borrow_mut()[i].model.take();
                    Render3DInterface::remove_model(self, taken.as_ref());
                    self.model_change_queue.borrow_mut()[i].model = taken;
                }
                // Release: the queue's reference goes with the clear below.
            }
            i += 1;
        }
        self.model_change_queue.borrow_mut().clear();
        self.st.borrow_mut().port_swap_queued.clear();
        self.st.borrow_mut().port_visible_model_changes = 0;
        self.st.borrow_mut().processing_model_changes = false;
    }

    /// Writes version 2, the viewport size, the rectangle, the camera control, and the fields at offsets 0xe8, 0xec and 0x138.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        s.set_sint32(self.st.rd(|s| s.viewport_width));
        s.set_sint32(self.st.rd(|s| s.viewport_height));
        for v in self.st.rd(|s| s.viewport_rect) {
            s.set_sint32(v);
        }
        let cc = self.camera_control.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, cc.as_ref());
        s.set_uint32(self.st.rd(|s| s.projection_state).cast_unsigned());
        s.set_uint32(self.st.rd(|s| s.view_state).cast_unsigned());
        s.set_sint32(self.st.rd(|s| s.camera_view).cast_signed());
        !s.get_error()
    }

    /// Reads version 2 (otherwise returns false), then the same fields as the write.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 2 {
            return false;
        }
        let mut v = 0i32;
        s.get_sint32(&mut v);
        self.st.borrow_mut().viewport_width = v;
        s.get_sint32(&mut v);
        self.st.borrow_mut().viewport_height = v;
        for k in 0..4 {
            let mut r = self.st.rd(|s| s.viewport_rect);
            s.get_sint32(&mut r[k]);
            self.st.borrow_mut().viewport_rect = r;
        }
        let cc = ::av_lib::load_save::read_serializable_as::<crate::camera_control::CameraControlImpl>(
            s,
            IID_CAMERA_CONTROL_SERIAL,
            false,
        );
        *self.camera_control.borrow_mut() = cc.ok().flatten().map(|c| c as Rc<dyn RenderCameraControl>);
        let mut u = 0u32;
        s.get_uint32(&mut u);
        self.st.borrow_mut().projection_state = u.cast_signed();
        s.get_uint32(&mut u);
        self.st.borrow_mut().view_state = u.cast_signed();
        s.get_sint32(&mut v);
        self.st.borrow_mut().camera_view = v.cast_unsigned();
        !s.get_error()
    }

    /// Takes a reference to the new system, releases the previously held pointers at offsets 0x20 and 0x28, keeps the new system and queries it for interface 0x0073283c into the slot at 0x20.
    /// Without that interface both driver strings are erased; with it they are filled.
    /// The slot is cleared on release, so a null system or a failed query erases the strings instead of reading from the released pointer.
    pub fn set_graphic_system_impl(&self, gs: Option<&Rc<dyn GraphicSystem2Interface>>) {
        let gs = gs.cloned();
        self.graphic_system_info.borrow_mut().take();
        self.graphic_system.borrow_mut().take();
        // No graphic system implements this module's driver-info trait, so there is never an
        // info object: the driver strings are always erased.
        let info: Option<Rc<dyn GraphicSystemDriverInfo>> = None;
        *self.graphic_system.borrow_mut() = gs;
        *self.graphic_system_info.borrow_mut() = info.clone();
        match info {
            None => {
                self.st.borrow_mut().driver_name = EngineString::new();
                self.st.borrow_mut().driver_version = EngineString::new();
            }
            Some(i) => {
                let (mut name, mut version) = (EngineString::new(), EngineString::new());
                i.get_driver_info(&mut name, &mut version);
                let mut st = self.st.borrow_mut();
                st.driver_name = name;
                st.driver_version = version;
            }
        }
    }

    /// Only applies when the option at 0x650 is set. Sets the driver viewport to (left, height - bottom, right - left, bottom - top), gives both cameras the same subview, and clears the camera view.
    pub fn set_clip_rect_impl(&self, r: [i32; 4]) {
        let enabled =
            self.options.borrow().as_ref().map(|o| o.clip_rect_enabled()).expect("cSC43DRender +0x88 is null");
        if !enabled {
            return;
        }
        let vp_x = r[0].cast_unsigned();
        let right = r[2].cast_unsigned();
        let vp_y = (self.st.rd(|s| s.viewport_height).cast_unsigned()).wrapping_sub(r[3].cast_unsigned());
        let vp_w = right.wrapping_sub(vp_x);
        let vp_h = (r[3].cast_unsigned()).wrapping_sub(r[1].cast_unsigned());
        g_driver().set_viewport(vp_x, vp_y, vp_w, vp_h);
        let (sub_x, sub_y, sub_w, sub_h) = (
            u64::from(vp_x).to_f32_lossy(),
            u64::from(vp_y).to_f32_lossy(),
            u64::from(vp_w).to_f32_lossy(),
            u64::from(vp_h).to_f32_lossy(),
        );
        if let Some(c) = self.camera.borrow().as_ref() {
            c.set_subview(sub_x, sub_y, sub_w, sub_h);
        }
        if let Some(c) = self.camera_2d.borrow().as_ref() {
            c.set_subview(sub_x, sub_y, sub_w, sub_h);
        }
        self.st.borrow_mut().camera_view = 0;
    }

    /// Resets the driver viewport to the full viewport, clears subviews, and clears the camera view.
    pub fn unset_clip_rect(&self) {
        g_driver().set_viewport_full();
        if let Some(c) = self.camera.borrow().as_ref() {
            c.clear_subview();
        }
        if let Some(c) = self.camera_2d.borrow().as_ref() {
            c.clear_subview();
        }
        self.st.borrow_mut().camera_view = 0;
    }

    /// Does nothing if the camera is already the current one. Otherwise takes a reference to the new camera and releases the old one.
    /// With a camera, reads the driver's video mode (unused), sets the depth size to 65536, and sets the field at 0xe8 to the camera's projection state minus 1.
    pub fn set_camera_obj(&self, cam: Option<Rc<dyn RenderCamera>>) {
        let same = match (self.camera.borrow().as_ref(), cam.as_ref()) {
            (Some(a), Some(b)) => Rc::as_ptr(a).cast::<u8>() == Rc::as_ptr(b).cast::<u8>(),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        *self.camera.borrow_mut() = cam.clone();
        let Some(c) = cam else { return };
        let _ = g_driver().get_current_video_mode_info();
        c.set_depth_size(65536.0f32);
        self.st.borrow_mut().projection_state = c.get_projection_state() - 1;
    }

    /// Packs the model's properties (slot 13) and draw attributes (slot 15, read twice) into the flags word.
    pub fn update_grid_element_object_flags(model: &dyn ModelInstanceInterface, fa: &mut u16) {
        let props = model.get_properties().cast_unsigned();
        let prop_bits = (props.trunc::<u8>()).cast_signed();
        *fa = ((props << 5) & 0x20) as u16 | (*fa & 0xc01f);
        let a = model.get_draw_attributes();
        if a[0] & 4 == 0 {
            let b = model.get_draw_attributes();
            if b[0] & 2 == 0 {
                if prop_bits & 2 != 0 {
                    *fa |= 0x40;
                }
                if prop_bits & 4 != 0 {
                    *fa |= 0x100;
                }
            } else {
                *fa |= 0x100;
            }
        } else {
            *fa |= 0x101;
        }
        if prop_bits & 8 != 0 {
            *fa |= 0x200;
        }
        if prop_bits.cast_unsigned() & 0xf0 == 0 {
            *fa |= 0x800;
        } else {
            if prop_bits & 0x10 != 0 {
                *fa |= 0x400;
            }
            if prop_bits & 0x20 != 0 {
                *fa |= 0x800;
            }
            if prop_bits & 0x40 != 0 {
                *fa |= 0x1000;
            }
            if prop_bits >= 0 {
                return;
            }
            *fa |= 0x2000;
        }
    }

    /// Returns true when the flags word lacks bit 0x100, (fa & 0x60) == 0x40, and one of the flag groups 0x400, 0x1800 or 0x2000 has a zoom limit above the draw context's zoom.
    pub fn model_should_go_into_backing_store(&self, fa: u16) -> bool {
        Self::backing_store_candidate(fa) && Self::backing_store_groups_match(fa, self.backing_store_zoom_groups())
    }

    /// Whether the flags allow the backing store at all, at some zoom.
    fn backing_store_candidate(fa: u16) -> bool {
        (fa >> 8) & 1 == 0 && (fa & 0x60) == 0x40
    }

    /// Which of the three flag groups the draw context's zoom is below the limit of.
    fn backing_store_zoom_groups(&self) -> [bool; 3] {
        let limits =
            self.options.borrow().as_ref().map(|o| o.backing_store_zoom_limits()).expect("cSC43DRender +0x88 is null");
        let zoom = self.dc().zoom();
        limits.map(|limit| zoom < limit)
    }

    /// Whether the flags name one of the groups in `groups`.
    fn backing_store_groups_match(fa: u16, groups: [bool; 3]) -> bool {
        let hi = fa >> 8;
        (hi & 4 != 0 && groups[0]) || (hi & 0x18 != 0 && groups[1]) || (hi & 0x20 != 0 && groups[2])
    }

    /// If the queue is non-empty, releases its objects in order, clears it and the vector at 0x308, and zeroes the fields at 0x2f8 and 0x300.
    pub fn clear_dirty_rectangle_queue(&self) {
        if self.dirty_rectangle_queue.borrow().is_empty() {
            return;
        }
        let items: Vec<_> = self.dirty_rectangle_queue.borrow_mut().drain(..).collect();
        for it in items {
            drop(it.object);
        }
        self.st.borrow_mut().dirty_rects.clear();
        self.st.borrow_mut().dirty_rect_count = 0;
        self.st.borrow_mut().dirty_area = 0;
    }

    /// Lighting is only turned on when requested and when lighting is enabled.
    pub fn turn_on_lighting(&self, on: bool) {
        self.dc().set_lighting(on && self.st.rd(|s| s.lighting_enabled));
    }

    /// Copies the rectangle, moved by the shake offsets and clipped to the viewport, into the backing store FBO, flipping it to GL row order.
    /// Partial rectangles are only allowed with the option at 0xb0.
    pub fn save_backing_store(&self, mut x: i32, y: i32, mut w: i32, h: i32) -> bool {
        let [sx, sy] = self.st.rd(|s| s.shake_offset);
        let fb4 = self.st.rd(|s| s.viewport_width);
        let fb8 = self.st.rd(|s| s.viewport_height);
        let mut a3 = y;
        let (left, copy_h, top);
        if sx == 0 && sy == 0 {
            copy_h = h;
            left = x;
            top = y;
        } else {
            let mut t = x - sx;
            if t < 0 {
                if w <= sx {
                    return true;
                }
                w -= sx;
                x += sx;
                t = 0;
            } else if t + w > fb4 {
                w = fb4 - t;
                if fb4 <= t {
                    return true;
                }
            }
            left = t;
            let shifted_y = y - sy;
            if shifted_y < 0 {
                if h <= sy {
                    return true;
                }
                copy_h = h - sy;
                a3 = sy + y;
                top = 0;
            } else if shifted_y + h > fb8 {
                copy_h = fb8 - shifted_y;
                if fb8 <= shifted_y {
                    return true;
                }
                top = shifted_y;
            } else {
                copy_h = h;
                top = shifted_y;
            }
        }
        if copy_h <= 0 || w <= 0 || (!self.partial_backing_store_allowed.get() && (w != fb4 || copy_h != fb8)) {
            return false;
        }
        let src = [x, fb8 - (copy_h + a3), w + x, fb8 - a3];
        let dst = [left, fb8 - (copy_h + top), left + w, fb8 - top];
        let (fbo, ops) = with_driver_statics(|s| (s.backing_store_fbo, s.framebuffer_ops.clone()));
        if let Some(ops) = ops {
            ops.blit_to_backing_store(fbo, src, dst);
        }
        true
    }

    /// Builds the shake tables once: a random generator seeded with 88 yields 64 pairs of uniform values in [-10, 10], and 64 pairs of (0, 10 * sin(i * pi / 32)).
    /// Zeroes the offsets. When shakes are active, sums each live shake (expired ones are removed from the list) at its amplitude, frequency, phase and falloff, damped by 0.6 for each zoom step below 4.
    pub fn set_shake_offsets(&self) {
        with_statics(|s| {
            if s.shake_table_random.is_empty() {
                with_s_shake_random(|r| {
                    r.seed(88);
                    for _ in 0..64 {
                        let x = r.random_double_range_uniform(-10.0, 10.0).to_f32_lossy();
                        let y = r.random_double_range_uniform(-10.0, 10.0).to_f32_lossy();
                        s.shake_table_random.push(Vector2 { x, y });
                    }
                });
                for i in 0..64u32 {
                    let sine_v = sinf_x86(i.to_f32_lossy() * 0.09817477f32);
                    s.shake_table_sine_y.push(Vector2 { x: 0.0, y: sine_v * 10.0f32 });
                }
            }
        });
        self.st.borrow_mut().shake_offset = [0, 0];
        if self.st.borrow().shakes.is_empty() {
            return;
        }
        let zoom = self.dc().zoom();
        let (cx, cz) = self.view_utilities.borrow().as_ref().expect("cSC43DRender +0x170 is null").view_center_xz();
        let cam_scale = self.camera_control.borrow().as_ref().expect("cSC43DRender +0xe0 is null").f13c();
        let l60 = timer_elapsed_seconds(&self.st.borrow().shake_timer);
        let frame_dt = l60 - self.st.rd(|s| s.last_shake_time);
        self.st.borrow_mut().last_shake_time = l60;
        let mut acc = Vector2 { x: 0.0, y: 0.0 };
        let radius = cam_scale * 640.0f32;
        let inv_r2 = 1.0f32 / (radius * radius);
        let mut i = 0;
        loop {
            let len = self.st.borrow().shakes.len();
            if i >= len {
                break;
            }
            let sh = self.st.borrow().shakes[i].clone();
            let age = l60 - sh.start_time;
            if age > sh.duration {
                self.st.borrow_mut().shakes.remove(i);
                continue;
            }
            let falloff = if sh.has_center {
                let dy = sh.center.y - cz;
                let dx = sh.center.x - cx;
                1.0f32 - (dx * dx + dy * dy) * inv_r2
            } else {
                1.0f32
            };
            if sh.has_center && falloff < 0.0 {
                i += 1;
                continue;
            }
            let norm_age = age / sh.duration;
            let amp = sample_curve(&sh.amplitude, norm_age);
            let freq = sample_curve(&sh.frequency, norm_age);
            let aspect = sh.aspect;
            let weighted_amp = falloff * amp;
            let dt = if age < frame_dt { age } else { frame_dt };
            let angle = dt * freq + sh.phase;
            self.st.borrow_mut().shakes[i].phase = angle;
            let n = with_statics(|s| s.shake_table_random.len());
            let wave = (n.wrap::<i64>()).to_f32_lossy();
            let sample = weighted_amp / aspect;
            let sx_add = weighted_amp * aspect;
            let sy_add = angle / wave;
            let k = magic_floor(sy_add);
            let damp = sy_add - (k.cast_signed()).to_f32_lossy();
            let off = match sh.table {
                0 => Some(with_statics(|s| sample_table(&s.shake_table_random, damp))),
                1 => Some(with_statics(|s| sample_table(&s.shake_table_sine_y, damp))),
                _ => None,
            };
            if let Some(scaled) = off {
                let contrib = sx_add * scaled.y;
                acc = Vector2 { x: acc.x + sample * scaled.x, y: acc.y + contrib };
            }
            i += 1;
        }
        let w_final = if 5 - zoom >= 2 {
            let mut wx = 6 - zoom;
            let mut wy = 1.0f32;
            let mut w_final;
            loop {
                w_final = wy * 0.6f32;
                wx -= 1;
                wy *= 0.6f32;
                if wx <= 2 {
                    break;
                }
            }
            w_final
        } else {
            1.0f32
        };
        let x = (acc.x * w_final + 12582912.0f32).to_bits().wrapping_sub(0x4b40_0000).cast_signed();
        let y = (acc.y * w_final + 12582912.0f32).to_bits().wrapping_sub(0x4b40_0000).cast_signed();
        self.st.borrow_mut().shake_offset = [x, y];
    }

    /// Sets the 3D camera into the draw context as view 2 and stores its view state in the field at 0xec.
    /// In Free and Orthographic camera modes see [`Self::set_3d_camera_view_port`]; Classic mode runs this body unchanged.
    pub fn set_3d_camera_view_impl(&self) {
        let mode = self.port_camera_mode();
        if mode != CameraMode::Classic {
            self.set_3d_camera_view_port(mode);
            return;
        }
        self.st.borrow_mut().port_pushed_camera_states = None;
        if self.st.rd(|s| s.camera_view) == 2 {
            return;
        }
        let cam = self.camera.borrow().clone();
        self.dc().set_camera(cam.as_ref());
        self.st.borrow_mut().camera_view = 2;
        self.st.borrow_mut().view_state = cam.expect("cSC43DRender::camera is null").get_view_state();
    }

    /// Exists only in Avenue: the camera mode of the attached `camera_control` (`Classic` without
    /// one).
    pub fn port_camera_mode(&self) -> CameraMode {
        self.camera_control
            .borrow()
            .as_ref()
            .and_then(|c| c.concrete().map(super::camera_control::CameraControlImpl::camera_mode))
            .unwrap_or_default()
    }

    /// Exists only in Avenue: `set_3d_camera_view_port` for the port cameras. The original skips
    /// the call when view 2 is already set, which is right for its camera: every classic move goes
    /// through the view-change messages. A port camera moves every displayed frame, so the camera
    /// is pushed again (the camera setter: the projection, true perspective in Free, and the view
    /// matrix into `g_driver()`) whenever its projection or view state changed since the last push.
    /// In Free and Orthographic a changed camera also queues `DoFullViewUpdate` (reason 4): a
    /// perspective view, or an orthographic one at a yaw/pitch between the classic ones, cannot
    /// reuse the backing store by translation (the redraw replays the retained static scene, see
    /// [`Self::port_draw_static`]). The real camera's frustum goes to the view utilities first
    /// ([`Self::port_sync_camera_footprint`]) so the redraw culls against it.
    fn set_3d_camera_view_port(&self, mode: CameraMode) {
        let Some(cam) = self.camera.borrow().clone() else { return };
        let states = (cam.get_projection_state(), cam.get_view_state());
        let pushed = self.st.rd(|s| s.port_pushed_camera_states);
        if self.st.rd(|s| s.camera_view) == 2 && pushed == Some(states) {
            return;
        }
        self.port_sync_camera_footprint();
        self.dc().set_camera(Some(&cam));
        self.st.borrow_mut().camera_view = 2;
        self.st.borrow_mut().view_state = states.1;
        self.st.borrow_mut().port_pushed_camera_states = Some(states);
        if mode != CameraMode::Classic && pushed.is_some_and(|p| p != states) {
            self.port_camera_full_view_update(|| self.do_full_view_update(4));
        }
    }

    /// Exists only in Avenue: the retained-scene slot of the current camera mode, zoom and
    /// rotation.
    pub fn port_static_slot_key_now(&self) -> u64 {
        let dc = self.dc();
        let zoom = dc.zoom().wrapping_add(self.port_overview_level());
        port_static_slot_key(self.port_camera_mode(), zoom, dc.port_rotation())
    }

    /// Exists only in Avenue: the giant-city zoomed-out level the camera is at (0, or -1 / -2:
    /// zoom 1 drawn at magnification 1/2 or 1/4,
    /// [`crate::camera_control::CameraControlImpl::overview_level`]). Each level draws a wider view
    /// than zoom 1, so it gets a retained slot of its own ([`Self::port_static_slot_key_now`]).
    pub fn port_overview_level(&self) -> i32 {
        self.camera_control
            .borrow()
            .as_ref()
            .and_then(|c| c.concrete().map(super::camera_control::CameraControlImpl::overview_level))
            .unwrap_or(0)
    }

    /// Exists only in Avenue: slot `key`'s bookkeeping (None: never captured).
    pub fn port_static_slot(&self, key: u64) -> Option<PortStaticSlotState> {
        self.port_static_slots.borrow().get(&key).copied()
    }

    /// Exists only in Avenue: whether slot `key` must be captured again at once
    /// (never captured, or dirty).
    pub fn port_static_slot_dirty(&self, key: u64) -> bool {
        self.port_static_slot(key).is_none_or(|s| s.dirty)
    }

    /// Applies `f` to the slots a change reaches: inside a zoom model swap
    /// ([`Self::port_zoom_model_swap`]) only the swap's slot, and not while its swap is pending
    /// ([`PortStaticSlotState::swap_pending`] or [`Self::port_proxy_swap`]); otherwise (a world
    /// change) every slot. `f` gets each slot's key and state.
    fn port_for_changed_slots(&self, mut f: impl FnMut(u64, &mut PortStaticSlotState)) {
        let swap = self.st.rd(|s| s.port_zoom_model_swap);
        let proxy_target = self.st.rd(|s| s.port_proxy_swap).map(|ps| ps.target_key);
        // order-free: each static scene slot is updated on its own; no slot reads another.
        for (key, st) in self.port_static_slots.borrow_mut().iter_mut() {
            if swap.is_some_and(|t| t != *key || st.swap_pending || proxy_target == Some(*key)) {
                continue;
            }
            f(*key, st);
        }
    }

    /// Exists only in Avenue: marks the retained static scenes stale (and allows new captures);
    /// inside a zoom model swap only the swap's slot (see [`Self::port_for_changed_slots`]).
    pub fn port_mark_static_dirty(&self) {
        self.port_for_changed_slots(|_, st| {
            st.dirty = true;
            st.capture_failed = false;
        });
    }

    /// Exists only in Avenue (live play): the next draw redraws the whole view, as after a camera move, while every
    /// retained static scene keeps its state (the city's scene is replayed, not captured again). The region scene asks
    /// for it while a neighbouring city on screen can be captured: those are captured and replayed only inside the
    /// whole-view redraw, which a still camera skips by restoring its saved frame. Does nothing in a deterministic run.
    pub fn port_redraw_whole_view(&self) {
        if framework::clock::deterministic() {
            return;
        }
        self.full_view_update_for_camera_move();
    }

    /// Exists only in Avenue: a major change to the static view ([`Self::port_mark_static_dirty`]).
    /// Inside a change at a known place ([`Self::port_located_dirty`]) a scene that refreshes such
    /// changes by parts ([`Self::port_slot_tileable`]) is only marked slightly stale: the parts the
    /// change reached (or the split still being built) are captured again and the rest is kept,
    /// instead of the whole scene being captured again in one draw.
    fn port_mark_static_major(&self) {
        if !self.st.rd(|s| s.port_located_dirty) {
            self.port_mark_static_dirty();
            return;
        }
        self.port_for_changed_slots(|key, st| {
            if self.port_slot_tileable(key, st) {
                st.minor_dirty = true;
            } else {
                st.dirty = true;
                st.capture_failed = false;
            }
        });
    }

    /// Exists only in Avenue: runs `f` as a change at a known world place
    /// ([`Self::port_located_dirty`]), restoring the previous state after it.
    fn port_with_located_dirty(&self, f: impl FnOnce()) {
        let prev = self.st.wr(|s| std::mem::replace(&mut s.port_located_dirty, true));
        f();
        self.st.borrow_mut().port_located_dirty = prev;
    }

    /// Exists only in Avenue (live play): whether slot `key`'s scene (state `st`) refreshes a change
    /// at a known place by parts instead of a whole capture: it is split, or being split, or it was
    /// captured over a drawn region longer than [`PORT_TILED_MIN_SIDE`] and no earlier split of it
    /// ran out of VRAM, so its next refresh splits it ([`Self::port_split_step`]). A scene whose
    /// capture failed is not: only a major change allows it a new capture. Never in deterministic
    /// runs (no scene is captured there).
    fn port_slot_tileable(&self, key: u64, st: &PortStaticSlotState) -> bool {
        if framework::clock::deterministic() || st.capture_failed {
            return false;
        }
        if st.tiles.is_some() {
            return true;
        }
        let d = st.drawn;
        (d[2] - d[0]).max(d[3] - d[1]) > PORT_TILED_MIN_SIDE && !self.st.borrow().port_split_refused.contains(&key)
    }

    /// Exists only in Avenue: marks the retained static scenes slightly stale (see
    /// [`Self::port_for_changed_slots`]).
    fn port_mark_static_minor(&self) {
        self.port_for_changed_slots(|_, st| st.minor_dirty = true);
    }

    /// Exists only in Avenue: classifies the static model changes counted since the last call
    /// ([`PortStaticSlotState::hits`] for real city edits and [`PortStaticSlotState::swap_hits`]
    /// for incremental zoom/rotation background swaps) per slot: [`PORT_STATIC_MAJOR_HITS`] or more
    /// real city edits are major (dirty, a new capture allowed); fewer edits or incremental
    /// zoom/rotation swaps are minor (replayed while moving, lazily refreshed when still). Every
    /// change has a known place, so a scene that refreshes such changes by parts
    /// ([`Self::port_slot_tileable`]) is never major: a split one already marked the parts its
    /// changes reached, one being split keeps the parts it built (those the changes reached are
    /// marked) and goes on, and a large single one is split by its next refresh. A sim month's
    /// growth then never captures a whole large scene again in one draw.
    pub fn port_flush_static_hits(&self) {
        // order-free: each static scene slot is updated on its own; no slot reads another.
        for (key, st) in self.port_static_slots.borrow_mut().iter_mut() {
            if st.split().is_some() {
                // A split scene already marked the parts its changes reached
                // ([`Self::port_static_record`]): they alone are captured again.
            } else if st.hits >= PORT_STATIC_MAJOR_HITS && !self.port_slot_tileable(*key, st) {
                st.dirty = true;
                st.capture_failed = false;
            } else if st.hits > 0 || (st.swap_hits > 0 && !st.own_models) {
                st.minor_dirty = true;
            }
            if st.swap_hits > 0 {
                st.last_swap = Some(std::time::Instant::now());
            }
            st.hits = 0;
            st.swap_hits = 0;
        }
    }

    /// Exists only in Avenue: one static model change whose world bounds are any of `boxes`,
    /// counted for every slot whose region it reaches. `swap`: the change belongs to the zoom model
    /// swap building that slot, which alone counts it in `swap_hits` (not while its swap is
    /// pending); None: a world change, counted in `hits` by every slot. `edit`: the change adds or
    /// removes a static model (not a redraw or a move of one already there); as a world change it
    /// marks the slot edited ([`PortStaticSlotState::edit_dirty`]). True when a slot counted it.
    fn port_static_record(&self, boxes: &[BoundingBox], swap: Option<u64>, edit: bool) -> bool {
        let mut any = false;
        let proxy_target = self.st.rd(|s| s.port_proxy_swap).map(|ps| ps.target_key);
        // order-free: each slot counts the change on its own, and the result is whether any slot did.
        for (key, st) in self.port_static_slots.borrow_mut().iter_mut() {
            if swap.is_some_and(|t| t != *key || st.swap_pending || proxy_target == Some(*key)) {
                continue;
            }
            if boxes.iter().any(|b| st.reaches(b)) {
                // A split scene marks the tile owning each box (a zoom swap's own models change
                // nothing in a scene captured from them).
                if let Some(layout) = st.tiles
                    && (swap.is_none() || !st.own_models)
                {
                    let bits = boxes.iter().filter(|b| st.reaches(b)).fold(0, |m, b| m | layout.box_bit(b));
                    st.mark_parts(bits);
                }
                if swap.is_some() {
                    st.swap_hits = st.swap_hits.saturating_add(1);
                } else {
                    st.hits = st.hits.saturating_add(1);
                    if edit {
                        st.edit_dirty = true;
                        for b in boxes {
                            if st.reaches(b) {
                                st.edits.push(Some([b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]));
                            }
                        }
                    }
                }
                any = true;
            }
        }
        any
    }

    /// Only in Avenue: [`Self::port_static_record`] of `m`'s current world bounds.
    fn port_static_record_model(&self, m: &dyn ModelInstanceInterface, swap: Option<u64>, edit: bool) -> bool {
        if self.port_static_slots.borrow().is_empty() {
            return false;
        }
        let mut b = empty_bounds();
        m.get_world_bounds(&mut b);
        self.port_static_record(&[b], swap, edit)
    }

    /// Only in Avenue: counts queued change `change` (0..=4) of `m` for the retained static scenes:
    /// an insert (0) always, a remove (1, `old` bounds), move (2, old or new bounds) or redraw
    /// (3/4) only for a model in the backing store (the flags before the change, bit 8), and only
    /// for the slots whose region it reaches. An insert or a remove is a city edit, a move or a
    /// redraw is not. True when a slot counted it.
    fn port_static_change_hit(
        &self,
        m: &dyn ModelInstanceInterface,
        change: i8,
        flags: u16,
        old: &BoundingBox,
        swap: Option<u64>,
    ) -> bool {
        match change {
            0 => self.port_static_record_model(m, swap, true),
            1 => flags & 8 != 0 && self.port_static_record(&[*old], swap, true),
            2 if flags & 8 != 0 => {
                let mut b = empty_bounds();
                m.get_world_bounds(&mut b);
                self.port_static_record(&[*old, b], swap, false)
            }
            3 | 4 => flags & 8 != 0 && self.port_static_record_model(m, swap, false),
            _ => false,
        }
    }

    /// Only in Avenue: the swap slot `m` was queued in (`queue_model_change` inside a
    /// [`PortZoomModelSwap`]), if any.
    fn port_swap_tag(&self, m: &Rc<dyn ModelInstanceInterface>) -> Option<u64> {
        let st = self.st.borrow();
        if st.port_swap_queued.is_empty() {
            return None;
        }
        st.port_swap_queued.get(&(Rc::as_ptr(m).cast::<u8>() as usize)).copied()
    }

    /// Only in Avenue: whether slot `key`'s zoom swap (resident or proxy) is pending or is the
    /// Classic off-screen tail (`u64::MAX`): its swaps change no captured pixel and queue no dirty
    /// rectangles.
    fn port_swap_pending(&self, key: Option<u64>) -> bool {
        key.is_some_and(|k| {
            k == u64::MAX
                || self.st.rd(|s| s.port_proxy_swap).is_some_and(|ps| ps.target_key == k)
                || self.port_static_slots.borrow().get(&k).is_some_and(|s| s.swap_pending)
        })
    }

    /// Only in Avenue: opens a zoom / rotation model swap scope building `(zoom, rotation)` in the
    /// current camera mode ([`PortZoomModelSwap`]); the previous scope comes back when it drops.
    pub fn port_zoom_model_swap(self: &Rc<Self>, zoom: i32, rotation: i32) -> PortZoomModelSwap {
        let key = port_static_slot_key(self.port_camera_mode(), zoom, rotation);
        let prev = self.st.wr(|s| std::mem::replace(&mut s.port_zoom_model_swap, Some(key)));
        PortZoomModelSwap { render: self.clone(), prev }
    }

    /// Only in Avenue: opens a swap scope for the background loader's off-screen tail after the
    /// zoom's visible cells are already committed (`!port_committing && !port_visible_loading()`).
    /// Every camera mode captures a padded region (Classic: [`port_classic_capture_region`]), so
    /// the tail's cells inside it change the captured scene: they count for the slot as swaps
    /// (minor, refreshed lazily), as in [`Self::port_zoom_model_swap`]. A slot without a camera
    /// (captured over the bare frustum rectangle) keeps the tail's swaps away
    /// ([`Self::port_swap_pending`]'s `u64::MAX`): off-screen corner cells change none of its
    /// pixels.
    pub fn port_zoom_model_swap_offscreen(self: &Rc<Self>, zoom: i32, rotation: i32) -> PortZoomModelSwap {
        let key = if self.port_camera_view_proj().is_some() {
            port_static_slot_key(self.port_camera_mode(), zoom, rotation)
        } else {
            u64::MAX
        };
        let prev = self.st.wr(|s| std::mem::replace(&mut s.port_zoom_model_swap, Some(key)));
        PortZoomModelSwap { render: self.clone(), prev }
    }

    /// The world region the static view of the current frame needs, cut to the city: a port camera's visible region, or in Classic mode the view frustum's city-clipped ground rectangle. Returns None without view utilities or when the region is empty.
    pub fn port_static_needed_region(&self) -> Option<[f32; 4]> {
        let cell = self.view_utilities_obj.borrow().clone()?;
        let v = cell.borrow();
        let r = if self.port_camera_mode() == CameraMode::Classic {
            let (mut lo, mut hi) = (Vector3::default(), Vector3::default());
            v.get_frustum_aabb_city_clipped(true, &mut lo, &mut hi);
            [lo.x, lo.z, hi.x, hi.z]
        } else {
            let visible = self.port_clip_to_view_cutoff(v.port_visible_region()?);
            port_clip_region_to_city(&visible, self.st.rd(|s| s.city_size))
        };
        (r[2] > r[0] && r[3] > r[1]).then_some(r)
    }

    /// Only in Avenue (live play): whether `(zoom, rotation)` in the current camera mode has a resident
    /// scene covering the view the frame needs: the slot was captured, is neither major-dirty nor
    /// refused, the driver still holds it, and its region covers
    /// [`Self::port_static_needed_region`]. A `minor_dirty` slot (1..63 animated props in a living
    /// city) still serves Frame 0 instantly from VRAM and refreshes once the background grid swap
    /// finishes and the camera stands still. The model background loader then skips the zoom's
    /// blocking commit ([`crate::model_background_loader::ModelBackgroundLoader::port_dry_cut_zoom_commit`]).
    /// Never in deterministic runs.
    pub fn port_has_cached_zoom_scene(&self, zoom: i32, rotation: i32) -> bool {
        self.port_static_needed_region()
            .is_some_and(|needed| self.port_has_cached_zoom_scene_for(zoom, rotation, &needed))
    }

    /// [`Self::port_has_cached_zoom_scene`] for a given needed region.
    pub fn port_has_cached_zoom_scene_for(&self, zoom: i32, rotation: i32, needed: &[f32; 4]) -> bool {
        if framework::clock::deterministic() {
            return false;
        }
        let key = port_static_slot_key(self.port_camera_mode(), zoom, rotation);
        let Some(st) = self.port_static_slot(key) else { return false };
        if st.dirty || st.capture_failed {
            return false;
        }
        port_region_contains_eps(&st.region, needed, PORT_STATIC_REGION_EPSILON)
            && port_static_scene_driver().is_some_and(|d| port_slot_resident(&*d, key, &st))
    }

    /// Only in Avenue (live play): whether `(zoom, rotation)` has a clean retained scene of the
    /// whole city, captured from that zoom's own models and not in the middle of a swap. A pan
    /// inside such a scene replays it from VRAM, so the grid needs no model loading for the pan.
    /// Never in deterministic runs.
    pub fn port_whole_city_scene_resident(&self, zoom: i32, rotation: i32) -> bool {
        if framework::clock::deterministic() {
            return false;
        }
        let key = port_static_slot_key(self.port_camera_mode(), zoom, rotation);
        let Some(st) = self.port_static_slot(key) else { return false };
        let city = self.st.rd(|s| s.city_size);
        let whole = [0.0, 0.0, city[0], city[1]];
        st.own_models
            && !st.dirty
            && !st.minor_dirty
            && !st.capture_failed
            && !st.swap_pending
            && port_region_contains_eps(&st.region, &whole, PORT_STATIC_REGION_EPSILON)
            && port_static_scene_driver().is_some_and(|d| port_slot_resident(&*d, key, &st))
    }

    /// Only in Avenue (live play): finds a clean, resident neighbour VRAM slot for `(mode, z_other,
    /// rotation)` (`z_other != zoom`, same camera mode and rotation) to replay immediately on
    /// Frame 0 when `(mode, zoom, rotation)` is uncached or its region does not cover the current
    /// view. Prefers full coverage over partial overlap, then smallest `|z_other - zoom|`,
    /// breaking ties in favour of higher detail (`z_other > zoom`). In Free mode a slot of another
    /// rotation qualifies too (the orbit crossed a rotation bucket), ranked after every slot of the
    /// same rotation with the same coverage. Never in deterministic runs.
    pub fn port_find_proxy_zoom_scene(&self, zoom: i32, rotation: i32) -> Option<u64> {
        let needed = self.port_static_needed_region()?;
        self.port_find_proxy_zoom_scene_for(zoom, rotation, &needed)
    }

    /// [`Self::port_find_proxy_zoom_scene`] for a given needed region.
    pub fn port_find_proxy_zoom_scene_for(&self, zoom: i32, rotation: i32, needed: &[f32; 4]) -> Option<u64> {
        if framework::clock::deterministic() || self.st.rd(|s| s.port_prebuilding) {
            return None;
        }
        let drv = port_static_scene_driver()?;
        let mode = self.port_camera_mode();
        let target_key = port_static_slot_key(mode, zoom, rotation);
        let mode_tag = target_key >> 16;
        let rot_byte = target_key & 0xff;
        // A Free orbit crosses rotation buckets: another rotation's scene is still the same city.
        let any_rotation = mode == CameraMode::Free;
        let mut best: Option<((bool, bool, u32, bool, u64), u64)> = None;
        // order-free: the rank ends with the key itself, so no two slots tie.
        for (&k, st) in self.port_static_slots.borrow().iter() {
            if k == target_key || (k >> 16) != mode_tag || (!any_rotation && (k & 0xff) != rot_byte) {
                continue;
            }
            if st.dirty || st.capture_failed || !port_slot_resident(&*drv, k, st) {
                continue;
            }
            let contains = port_region_contains_eps(&st.region, needed, PORT_STATIC_REGION_EPSILON);
            if !contains && !port_regions_overlap(&st.region, needed) {
                continue;
            }
            let z_other = port_static_slot_zoom(k);
            let dist = z_other.abs_diff(zoom);
            // Smaller rank wins: full coverage first, then the same rotation, then nearest zoom,
            // then higher detail.
            let rank = (!contains, (k & 0xff) != rot_byte, dist, z_other < zoom, k);
            if best.is_none_or(|(b, _)| rank < b) {
                best = Some((rank, k));
            }
        }
        best.map(|(_, k)| k)
    }

    /// Only in Avenue: the model background loader skips `(zoom, rotation)`'s commit on a resident
    /// scene ([`Self::port_has_cached_zoom_scene`]): until [`Self::port_end_zoom_swap`] its swaps
    /// change nothing on screen and the slot is never captured from the half-swapped grid.
    pub fn port_begin_zoom_swap(&self, zoom: i32, rotation: i32) {
        let key = port_static_slot_key(self.port_camera_mode(), zoom, rotation);
        if let Some(st) = self.port_static_slots.borrow_mut().get_mut(&key) {
            st.swap_pending = true;
        }
        self.st.borrow_mut().port_proxy_swap = None;
        self.st.borrow_mut().port_swap_stats = PortSwapStats::default();
        self.st.borrow_mut().port_swap_grace = 0;
        self.st.borrow_mut().port_swap_grace_window = None;
    }

    /// Only in Avenue: the grid caught up with `(zoom, rotation)` (see
    /// [`Self::port_begin_zoom_swap`]). A slot that went stale during the swap was drawn from the
    /// grid instead of being captured from it half swapped: in live play one full view update
    /// (every other resident slot kept) has the next draw capture it from the complete grid.
    pub fn port_end_zoom_swap(&self, zoom: i32, rotation: i32) {
        let key = port_static_slot_key(self.port_camera_mode(), zoom, rotation);
        let stale = self
            .port_static_slots
            .borrow_mut()
            .get_mut(&key)
            .is_some_and(|st| std::mem::replace(&mut st.swap_pending, false) && st.dirty);
        self.port_arm_swap_grace();
        if stale
            && !framework::clock::deterministic()
            && self.draw_context.borrow().is_some()
            && self.view_utilities.borrow().is_some()
        {
            self.port_camera_full_view_update(|| self.do_full_view_update(4));
        }
    }

    /// Only in Avenue (live play): begins a non-blocking proxy zoom swap for `(zoom, rotation)`
    /// where Frame 0..N replay the resident neighbour VRAM slot `proxy_key` while the background
    /// loader swaps visible occupants into `(zoom, rotation)`.
    pub fn port_begin_proxy_zoom_swap(&self, zoom: i32, rotation: i32, proxy_key: u64) {
        let target_key = port_static_slot_key(self.port_camera_mode(), zoom, rotation);
        self.st.borrow_mut().port_proxy_swap = Some(PortProxySwap { target_key, proxy_key });
        self.st.borrow_mut().port_swap_stats = PortSwapStats::default();
        self.st.borrow_mut().port_swap_grace = 0;
        self.st.borrow_mut().port_swap_grace_window = None;
    }

    /// Only in Avenue (live play): ends the proxy zoom swap for `(zoom, rotation)` once its visible
    /// occupants have finished swapping; triggers one full view update (keeping all other resident
    /// slots clean) so the next frame captures the crisp native `(zoom, rotation)` slot.
    pub fn port_end_proxy_zoom_swap(&self, zoom: i32, rotation: i32) {
        let target_key = port_static_slot_key(self.port_camera_mode(), zoom, rotation);
        if self.st.rd(|s| s.port_proxy_swap).is_some_and(|ps| ps.target_key == target_key) {
            self.st.borrow_mut().port_proxy_swap = None;
        }
        self.port_arm_swap_grace();
        if !framework::clock::deterministic()
            && self.draw_context.borrow().is_some()
            && self.view_utilities.borrow().is_some()
        {
            self.port_camera_full_view_update(|| self.do_full_view_update(4));
        }
    }

    /// Only in Avenue (live play): refreshes a standing view that shows a scene captured before a
    /// city edit. A zoom, rotation or camera move replays the slot's scene at once even when the
    /// city was edited since its capture ([`PortStaticSlotState::edit_dirty`]); the screen then
    /// lacks the edit (a road just placed, a tree's shadow) and no dirty rectangle will ever bring
    /// it back. Once no zoom swap is pending, the camera stands where that replay drew it and the
    /// slot is past [`PORT_STATIC_MINOR_COOLDOWN`], the edits are brought to the screen: a few at
    /// known places ([`PortStaticSlotState::edits`]) each as a dirty rectangle the original's
    /// partial view update redraws; otherwise by one full view update (every resident scene kept)
    /// whose static draw captures the slot again instead of replaying it. Called once per draw;
    /// true when it queued or scheduled that. Slightly stale scenes that are not edits (animated
    /// props, a zoom swap's own models) are never refreshed this way, and deterministic runs never
    /// replay a scene at all.
    pub fn port_refresh_replayed_edit(&self) -> bool {
        if framework::clock::deterministic() {
            return false;
        }
        if self.port_queue_pending_edit_patches() || self.port_continue_split() {
            return true;
        }
        let Some(key) = self.st.rd(|s| s.port_edit_replayed) else { return false };
        if key != self.port_static_slot_key_now() {
            self.st.borrow_mut().port_edit_replayed = None;
            return false;
        }
        let Some(st) = self.port_static_slot(key) else { return false };
        if !st.edit_dirty || st.dirty || st.capture_failed {
            // Nothing left to show, or the next full redraw captures or draws it anyway.
            self.st.borrow_mut().port_edit_replayed = None;
            return false;
        }
        if self.port_any_swap_pending()
            || st.last_minor_capture.is_some_and(|t| t.elapsed() < PORT_STATIC_MINOR_COOLDOWN)
            || self.port_camera_view_and_proj() != self.st.rd(|s| s.port_last_static_camera)
            || self.draw_context.borrow().is_none()
            || self.view_utilities.borrow().is_none()
        {
            return false;
        }
        self.st.borrow_mut().port_edit_replayed = None;
        if let Some(rects) = self.port_edit_patch_rects(&st.edits) {
            // Few edits at known places: only those rectangles are redrawn from the city as it is
            // now (the original's partial view update), far cheaper than a capture. The slot's
            // scene keeps its mark: its next replay is patched the same way.
            self.st.borrow_mut().port_edit_patch_pending = rects;
            return self.port_queue_pending_edit_patches();
        }
        self.st.borrow_mut().port_edit_refresh = Some(key);
        self.port_camera_full_view_update(|| self.do_full_view_update(4));
        true
    }

    /// Only in Avenue (live play): while the current slot's scene is being split
    /// ([`Self::port_split_step`]) and the camera stands still, asks for one full view update (every
    /// resident scene kept) once [`PORT_TILE_PART_INTERVAL`] has passed since the last parts were
    /// captured, so the split goes on: a still view is otherwise never redrawn whole. True when it
    /// asked.
    fn port_continue_split(&self) -> bool {
        if self.draw_context.borrow().is_none() || self.view_utilities.borrow().is_none() {
            return false;
        }
        let key = self.port_static_slot_key_now();
        let building = self.port_static_slot(key).is_some_and(|st| {
            st.tiles.is_some()
                && st.parts_unbuilt != 0
                && !st.dirty
                && st.last_minor_capture.is_none_or(|t| t.elapsed() >= PORT_TILE_PART_INTERVAL)
                && self.st.rd(|s| s.port_camera_moved_at).is_none_or(|t| t.elapsed() >= PORT_TILE_STILL_DELAY)
        });
        if !building
            || self.port_any_swap_pending()
            || self.port_camera_view_and_proj() != self.st.rd(|s| s.port_last_static_camera)
        {
            return false;
        }
        self.st.borrow_mut().port_edit_refresh = Some(key);
        self.port_camera_full_view_update(|| self.do_full_view_update(4));
        true
    }

    /// Only in Avenue: the world region `[min_x, min_z, max_x, max_z]` covering the known city
    /// edits `edits`, clipped to the city; None when their places are not all known, the region is
    /// longer than [`PORT_EDIT_OVERLAY_MAX_SIDE`] either way, or it is empty. How many edits there
    /// are does not matter: a street of many tiles and its zoned lots are one small region.
    fn port_edit_overlay_world_region(&self, edits: &PortEditBoxes) -> Option<[f32; 4]> {
        let boxes = edits.known()?;
        let city = self.st.rd(|s| s.city_size);
        let mut r = [f32::MAX, f32::MAX, -f32::MAX, -f32::MAX];
        for b in boxes {
            r = [r[0].min(b[0]), r[1].min(b[2]), r[2].max(b[3]), r[3].max(b[5])];
        }
        if city[0] > 0.0 && city[1] > 0.0 {
            r = [r[0].max(0.0), r[1].max(0.0), r[2].min(city[0]), r[3].min(city[1])];
        }
        let small = (r[2] - r[0]).max(r[3] - r[1]) <= PORT_EDIT_OVERLAY_MAX_SIDE;
        (r[0] <= r[2] && r[1] <= r[3] && small).then_some(r)
    }

    /// Only in Avenue: whether slot state `st`'s scene predates city edits that cannot be drawn over
    /// its replay ([`Self::port_draw_edit_overlay`]): unknown, or spread too wide, as the growth
    /// of a running city is. A replay of it would hide them.
    fn port_edits_hidden(&self, st: &PortStaticSlotState) -> bool {
        st.edit_dirty && self.port_edit_overlay_world_region(&st.edits).is_none()
    }

    /// Only in Avenue: right after a replay of a scene captured before a city edit, draws the
    /// city as it is now inside the region of the recorded edit boxes ([`PortStaticSlotState::edits`]) on top
    /// of the replay, in the same frame. Without it a road just placed vanishes on every pan, zoom
    /// or rotation (the replayed scene predates it) and blinks back only once the view settles
    /// ([`Self::port_refresh_replayed_edit`]). Draws only that small region, so the replay stays
    /// fast; with edits of unknown extent or spread wider than [`PORT_EDIT_OVERLAY_MAX_SIDE`]
    /// nothing is drawn and the settled-view refresh recaptures the view as before.
    fn port_draw_edit_overlay(&self, dc: &dyn RenderDrawContext, edits: &PortEditBoxes) {
        let Some(region) = self.port_edit_overlay_world_region(edits) else { return };
        if self.port_with_edit_region(region, || self.draw_static_with_objects(dc)) {
            self.st.borrow_mut().port_edit_overlay_region = Some(region);
        }
    }

    /// Only in Avenue: runs `draw` with every culling test held to the world region `region`. The
    /// culling reads a region only with a port camera, so Classic lends the view utilities its
    /// camera's `proj * view` and altitude slab for the draw, as its static capture does. False,
    /// without drawing, when the region cannot be applied (the whole view would be drawn).
    fn port_with_edit_region(&self, region: [f32; 4], draw: impl FnOnce()) -> bool {
        let Some(cell) = self.view_utilities_obj.borrow().clone() else { return false };
        let classic = self.port_camera_mode() == CameraMode::Classic;
        if classic {
            let Some(vp) = self.port_camera_view_proj() else { return false };
            cell.borrow_mut().set_port_camera(Some(vp), self.port_altitude_slab());
        }
        cell.borrow_mut().port_capture_region = Some(region);
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
        draw();
        if classic {
            // Back to the classic frustum (this drops the capture region).
            cell.borrow_mut().set_port_camera(None, [0.0; 2]);
        } else {
            cell.borrow_mut().port_capture_region = None;
        }
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
        true
    }

    /// Only in Avenue: queues this draw's share ([`PORT_EDIT_PATCH_RECTS_PER_DRAW`]) of the edit
    /// rectangles still waiting for redraw; true when it queued any. They are dropped once the
    /// camera has moved or the whole view is being redrawn: that draw replays or captures the
    /// scene and the refresh starts over from it.
    fn port_queue_pending_edit_patches(&self) -> bool {
        if self.st.rd(|s| s.port_edit_patch_pending.is_empty()) {
            return false;
        }
        if self.full_view_update.get() || self.port_camera_view_and_proj() != self.st.rd(|s| s.port_last_static_camera)
        {
            self.st.borrow_mut().port_edit_patch_pending.clear();
            return false;
        }
        let now: Vec<[i32; 4]> = self.st.wr(|s| {
            let n = s.port_edit_patch_pending.len().min(PORT_EDIT_PATCH_RECTS_PER_DRAW);
            s.port_edit_patch_pending.drain(..n).collect()
        });
        // The edits are recorded in the scenes: a patch never makes one capture again whole.
        self.port_with_located_dirty(|| {
            for r in &now {
                self.add_dirty_rectangle(3, *r, None, 0);
            }
        });
        true
    }

    /// Only in Avenue: the viewport rectangles of the city edits `edits` as the camera sees them
    /// now, those off the viewport left out. None when the places are not all known, a full view
    /// update is already under way, more than [`PORT_EDIT_PATCH_RECTS`] are on screen, or together
    /// they cover [`PORT_STATIC_MAJOR_RECT_PERCENT`] of the viewport or more: the view is then
    /// captured again whole.
    fn port_edit_patch_rects(&self, edits: &PortEditBoxes) -> Option<Vec<[i32; 4]>> {
        let boxes = edits.known()?;
        if self.full_view_update.get() {
            return None;
        }
        let (w, h) = (self.st.rd(|s| s.viewport_width), self.st.rd(|s| s.viewport_height));
        let mut rects = Vec::with_capacity(boxes.len());
        let mut area = 0i64;
        for b in boxes {
            let (mut lo, mut hi) = ([0i32; 2], [0i32; 2]);
            self.vu().project_bounding_box_to_viewport_rectangle(
                &[b[0], b[1], b[2]],
                &[b[3], b[4], b[5]],
                &mut lo,
                &mut hi,
            );
            if !port_rect_in_viewport(lo, hi, w, h) {
                continue;
            }
            let cw = i64::from(hi[0].min(w)) - i64::from(lo[0].max(0));
            let ch = i64::from(hi[1].min(h)) - i64::from(lo[1].max(0));
            area += cw.max(0) * ch.max(0);
            rects.push([lo[0], lo[1], hi[0], hi[1]]);
        }
        let small = area * 100 < i64::from(w) * i64::from(h) * PORT_STATIC_MAJOR_RECT_PERCENT;
        (small && rects.len() <= PORT_EDIT_PATCH_RECTS).then_some(rects)
    }

    /// Only in Avenue: the dirty rectangle `r` (viewport pixels) of redisplayed terrain (terrain
    /// edits and the shadow overlays of what stands on it). As any dirty rectangle it marks the
    /// retained scenes stale by its size; one inside the viewport is also a city edit
    /// ([`PortStaticSlotState::edit_dirty`]), so a later replay of those scenes is refreshed.
    #[cfg(test)]
    fn port_terrain_dirty_rectangle(&self, r: [i32; 4], frame_offset: i32) {
        self.port_terrain_edit(r, frame_offset, None);
    }

    /// Only in Avenue: [`Self::port_terrain_dirty_rectangle`] of the terrain inside the world box
    /// `world` (`[min_x, min_y, min_z, max_x, max_y, max_z]`; None: not known), which the edited
    /// scenes remember ([`PortStaticSlotState::edits`]). An edit off the viewport but inside the
    /// margin a scene drew around the view makes that scene stale too: no dirty rectangle does it.
    fn port_terrain_edit(&self, r: [i32; 4], frame_offset: i32, world: Option<[f32; 6]>) {
        let (w, h) = (self.st.rd(|s| s.viewport_width), self.st.rd(|s| s.viewport_height));
        if !framework::clock::deterministic() {
            let on_screen = port_rect_in_viewport([r[0], r[1]], [r[2], r[3]], w, h);
            let bounds = world.map(|b| {
                let mut s = BoundingBox::default();
                (s.min.x, s.min.y, s.min.z, s.max.x, s.max.y, s.max.z) = (b[0], b[1], b[2], b[3], b[4], b[5]);
                s
            });
            self.port_for_changed_slots(|_, st| {
                let in_margin = !on_screen && bounds.as_ref().is_some_and(|b| st.reaches(b));
                if on_screen || in_margin {
                    st.edit_dirty = true;
                    st.edits.push(world);
                    st.minor_dirty |= in_margin;
                    // The terrain and its overlays are the two ground parts of a split scene.
                    if let Some(layout) = st.tiles {
                        st.mark_parts(layout.ground_mask());
                    }
                }
            });
        }
        if world.is_some() {
            // The scenes recorded where it is: a split one marked its ground parts.
            self.port_with_located_dirty(|| self.add_dirty_rectangle(3, r, None, frame_offset));
        } else {
            self.add_dirty_rectangle(3, r, None, frame_offset);
        }
    }

    /// Only in Avenue (perf log): the swap counters since [`Self::port_begin_zoom_swap`], reset.
    pub fn port_take_swap_stats(&self) -> PortSwapStats {
        self.st.wr(|s| std::mem::take(&mut s.port_swap_stats))
    }

    /// Only in Avenue: whether any slot's resident-zoom or proxy-zoom swap is pending
    /// ([`PortStaticSlotState::swap_pending`] or [`Self::port_proxy_swap`]; a zoom change ends
    /// the other slots' swaps, so this is the active slot's). Never in deterministic runs (no
    /// slot is ever captured there).
    pub fn port_any_swap_pending(&self) -> bool {
        !framework::clock::deterministic()
            && (self.st.rd(|s| s.port_proxy_swap).is_some()
                || self.port_static_slots.borrow().values().any(|s| s.swap_pending))
    }

    /// Only in Avenue (live play): whether a `TerrainRedisplayed` (0x870bc918) rectangle is dropped
    /// instead of queued: while a resident zoom's swap is pending, and for
    /// [`PORT_SWAP_TERRAIN_GRACE_DRAWS`] draws after it. Its cells' occupant models
    /// (`LoadOccupantModelsForZoomAndRotation`) hide terrain under them and redraw shadow overlays
    /// (`RedisplayTerrainRect`); the message arrives asynchronously outside the
    /// [`PortZoomModelSwap`] scope, and its dirty rectangle then partially redrew the screen from
    /// the half-swapped grid in spiral order (18-45 ms per frame, over the replayed scene) and
    /// marked every slot stale. The replayed scene already shows that terrain as captured at this
    /// zoom. Unlike the original game, a real terrain edit landing in that window is not redrawn
    /// until the next full view update; only reachable while a zoom swap catches up (a few hundred
    /// ms).
    pub fn port_terrain_redisplay_suppressed(&self) -> bool {
        if framework::clock::deterministic() {
            return false;
        }
        if self.st.rd(|s| s.port_swap_grace) > 0 || self.port_any_swap_pending() {
            return true;
        }
        // The draw grace is over: messages still arriving keep the window open, up to its limit.
        let Some((until, limit)) = self.st.rd(|s| s.port_swap_grace_window) else { return false };
        let now = std::time::Instant::now();
        if now >= until {
            self.st.borrow_mut().port_swap_grace_window = None;
            return false;
        }
        self.st.borrow_mut().port_swap_grace_window = Some(((now + PORT_SWAP_TERRAIN_QUIET).min(limit), limit));
        true
    }

    /// Only in Avenue (live play): a zoom swap or prebuild ended; the terrain redisplays its last
    /// cells posted are dropped for [`PORT_SWAP_TERRAIN_GRACE_DRAWS`] draws and then while they
    /// keep arriving (see [`Self::port_terrain_redisplay_suppressed`]).
    fn port_arm_swap_grace(&self) {
        let now = std::time::Instant::now();
        self.st.borrow_mut().port_swap_grace = PORT_SWAP_TERRAIN_GRACE_DRAWS;
        self.st.borrow_mut().port_swap_grace_window =
            Some((now + PORT_SWAP_TERRAIN_QUIET, now + PORT_SWAP_TERRAIN_GRACE_MAX));
    }

    /// Only in Avenue (perf log): counts one event in [`Self::port_swap_stats`] while a resident
    /// zoom's swap is pending.
    fn port_count_swap(&self, f: impl FnOnce(&mut PortSwapStats)) {
        if self.port_any_swap_pending() {
            let mut st = self.st.rd(|s| s.port_swap_stats);
            f(&mut st);
            self.st.borrow_mut().port_swap_stats = st;
        }
    }

    /// Only in Avenue: a zoom or rotation change to slot `key`: the pending swaps of the other
    /// slots end (their zoom is left; their scenes stay valid, nothing is captured for them
    /// meanwhile).
    fn port_static_view_changed(&self, key: u64) {
        // order-free: each static scene slot is updated on its own; no slot reads another.
        for (k, st) in self.port_static_slots.borrow_mut().iter_mut() {
            if *k != key {
                st.swap_pending = false;
            }
        }
        if self.st.rd(|s| s.port_proxy_swap).is_some_and(|ps| ps.target_key != key) {
            self.st.borrow_mut().port_proxy_swap = None;
        }
        if framework::perf::enabled() && !framework::clock::deterministic() {
            self.st.borrow_mut().port_view_change_probe = Some((key, 0, std::time::Instant::now()));
        }
    }

    /// Only in Avenue (live play, perf log): one static draw of slot `key` after a zoom or rotation
    /// change; `native` when it shows the slot's own scene (`path`: how). The first native draw
    /// prints how many draws showed something else before it.
    fn port_probe_static_draw(&self, key: u64, native: bool, path: &str) {
        let Some((k, n, t0)) = self.st.rd(|s| s.port_view_change_probe) else { return };
        if k != key {
            self.st.borrow_mut().port_view_change_probe = None;
        } else if native {
            self.st.borrow_mut().port_view_change_probe = None;
            eprintln!(
                "avenue: zoom-ready slot={key:#x} draws_before={n} after={:.1} ms path={path}",
                t0.elapsed().as_secs_f64() * 1000.0
            );
        } else {
            self.st.borrow_mut().port_view_change_probe = Some((k, n + 1, t0));
        }
    }

    /// This exists only in Avenue. Every slot is dropped when the city closes: the bookkeeping and
    /// the driver's scenes.
    fn port_static_forget_all(&self) {
        self.st.borrow_mut().port_whole_city_refused.clear();
        self.st.borrow_mut().port_split_refused.clear();
        self.port_static_slots.borrow_mut().clear();
        self.st.borrow_mut().port_swap_queued.clear();
        self.st.borrow_mut().port_proxy_swap = None;
        self.st.borrow_mut().port_last_static_night = None;
        if let Some(d) = port_static_scene_driver() {
            d.invalidate_static_scene();
        }
    }

    /// This exists only in Avenue. A dirty rectangle `r` (viewport pixels, before clamping) that is
    /// not part of a model-change batch (those are classified per model by
    /// `process_model_change_queue`): none when it misses the viewport, major from
    /// [`PORT_STATIC_MAJOR_RECT_PERCENT`] of the viewport ([`Self::port_mark_static_major`]: only
    /// slightly stale for a scene refreshed by parts when the change's place is known), minor below.
    fn port_classify_dirty_rect(&self, r: &[i32; 4]) {
        if self.st.rd(|s| s.processing_model_changes) {
            return;
        }
        let (w, h) = (self.st.rd(|s| s.viewport_width), self.st.rd(|s| s.viewport_height));
        if !port_rect_in_viewport([r[0], r[1]], [r[2], r[3]], w, h) {
            return;
        }
        let cw = i64::from(r[2].min(w)) - i64::from(r[0].max(0));
        let ch = i64::from(r[3].min(h)) - i64::from(r[1].max(0));
        let area = cw.max(0) * ch.max(0);
        let full = i64::from(w) * i64::from(h);
        if area * 100 >= full * PORT_STATIC_MAJOR_RECT_PERCENT {
            self.port_mark_static_major();
        } else {
            self.port_mark_static_minor();
        }
    }

    /// This exists only in Avenue. A full view update caused only by a camera move (orbit, tilt,
    /// smooth zoom, pan) or a
    /// zoom-load batch: the static city is unchanged, so the retained static scenes stay valid and
    /// the redraw replays them.
    fn port_camera_full_view_update(&self, update: impl FnOnce()) {
        let saved: Vec<(u64, bool, bool)> =
            // order-free: restored by key right after.
            self.port_static_slots.borrow().iter().map(|(k, s)| (*k, s.dirty, s.capture_failed)).collect();
        update();
        let mut slots = self.port_static_slots.borrow_mut();
        for (k, dirty, failed) in saved {
            if let Some(st) = slots.get_mut(&k) {
                st.dirty = dirty;
                st.capture_failed = failed;
            }
        }
    }

    /// This exists only in Avenue. The global light the static view is lit with (the lighting
    /// manager's colour, which lit static draws are multiplied by when lighting is set on and when
    /// the model shade is set): None without a lighting manager or with the renderer's lighting off
    /// (turning lighting on then leaves the static view unlit).
    pub fn port_static_light(&self) -> Option<[f32; 3]> {
        if !self.st.rd(|s| s.lighting_enabled) {
            return None;
        }
        let lm = self.lighting_manager.borrow().clone()?;
        let mut g = Vector3::default();
        lm.get_global_light(&mut g);
        Some([g.x, g.y, g.z])
    }

    /// A day/night lighting change triggers a full redraw (reason 10) when `SetTimeOfDay` reports a change.
    /// In live play with retained scenes and a lit static view, an intermediate dusk or dawn step alters no geometry, only the global light that lit static draws multiply, so resident scenes stay valid: their replays relight to it ([`PortStaticSceneDriver::set_static_scene_light`]).
    /// The redraw still happens (full view update, backing store invalid) but replays the active zoom in a few milliseconds instead of capturing it again, and no other zoom's scene is marked stale.
    /// The step where `is_night()` flips (nightfall or dawn) marks every slot stale once: the terrain rebuilds its night lighting and water colour tables, the model maker drops its caches, and night props, streetlights and bridges toggle.
    /// A scene that refreshes by parts has every part marked stale instead of being captured whole in one draw ([`Self::port_mark_static_night_flip`]).
    /// Known divergence in live play: the terrain tables rebuilt on message 0xc9da96ea by an intermediate step reach a resident scene only on its next capture.
    /// Deterministic runs and other cases use a plain full redraw.
    pub fn port_lighting_full_view_update(&self) {
        let night = self.lighting_manager.borrow().as_ref().map(|lm| lm.is_night());
        let prev = self.st.wr(|s| std::mem::replace(&mut s.port_last_static_night, night));
        let night_flipped = matches!((prev, night), (Some(a), Some(b)) if a != b);
        let relight = !framework::clock::deterministic()
            && port_static_scene_driver().is_some()
            && self.port_static_light().is_some();
        if relight {
            self.port_camera_full_view_update(|| self.do_full_view_update(10));
            if night_flipped {
                self.port_mark_static_night_flip();
            }
        } else {
            self.do_full_view_update(10);
        }
    }

    /// Exists only in Avenue (live play): nightfall or dawn makes every resident scene stale once (see
    /// [`Self::port_for_changed_slots`]). A scene that refreshes by parts ([`Self::port_slot_tileable`]) is marked
    /// slightly stale with every part stale: its budgeted refresh captures the parts a few per draw while the others
    /// replay relit, as the city lights up in a gradual wave. Any other scene is captured again whole.
    fn port_mark_static_night_flip(&self) {
        self.port_for_changed_slots(|key, st| {
            if self.port_slot_tileable(key, st) {
                if let Some(layout) = st.tiles {
                    st.mark_parts(layout.all_mask());
                }
                st.minor_dirty = true;
            } else {
                st.dirty = true;
                st.capture_failed = false;
            }
        });
    }

    /// This exists only in Avenue. The active camera's row-major `proj * view` (OpenGL clip space),
    /// the same matrices
    /// [`Self::port_frame_matrices`] hands to the shaders. `None` without a camera.
    fn port_camera_view_proj(&self) -> Option<[f32; 16]> {
        let (view, proj) = self.port_camera_view_and_proj()?;
        Some(port_mul4(&proj, &view))
    }

    /// This exists only in Avenue. The camera's row-major view (scale, rotation, translation of its
    /// view transform) and
    /// projection matrices; `None` without a camera.
    fn port_camera_view_and_proj(&self) -> Option<([f32; 16], [f32; 16])> {
        let rc = self.camera.borrow().as_ref().and_then(|c| c.camera_rc())?;
        let mut c = rc.borrow_mut();
        let proj = *c.projection_matrix();
        let x = *c.view_xform();
        let s = if x.flags & 2 != 0 { x.scale } else { 1.0 };
        let mut view = [0.0f32; 16];
        for r in 0..3 {
            for k in 0..3 {
                view[4 * r + k] = s * x.rot[3 * r + k];
            }
            view[4 * r + 3] = x.trans[r];
        }
        view[15] = 1.0;
        Some((view, proj))
    }

    /// This exists only in Avenue. The altitude slab a camera's frustum is cut with: the terrain's
    /// lowest point (or sea
    /// level 0) minus a cell, up to its highest plus [`PORT_BUILDING_HEADROOM`].
    fn port_altitude_slab(&self) -> [f32; 2] {
        let (lo, hi) = self.terrain.borrow().as_ref().map_or((0.0, 0.0), |t| (t.min_height(), t.max_height()));
        let (lo, hi) = if lo.is_finite() && hi.is_finite() && lo <= hi { (lo, hi) } else { (0.0, 0.0) };
        [lo.min(0.0) - 16.0, hi.max(0.0) + PORT_BUILDING_HEADROOM]
    }

    /// This exists only in Avenue. Hands the active camera's real frustum (`proj * view`) and
    /// altitude slab to the view
    /// utilities, or `None` in Classic (which leaves every original path untouched). The terrain's
    /// frustum box and edges
    /// and [`Self::get_visible_container_rect`] then cover what the Free / Orthographic camera
    /// really sees instead of the
    /// classic rotation's view.
    pub fn port_sync_camera_footprint(&self) {
        let Some(cell) = self.view_utilities_obj.borrow().clone() else { return };
        let vp = if self.port_camera_mode() == CameraMode::Classic { None } else { self.port_camera_view_proj() };
        let slab = if vp.is_some() { self.port_altitude_slab() } else { [0.0; 2] };
        let mut v = cell.borrow_mut();
        if v.port_camera_view_proj != vp || (vp.is_some() && v.port_camera_slab != slab) {
            v.set_port_camera(vp, slab);
            self.view_frustum_rect_valid.set(0);
            self.draw_frustum_rect_valid.set(0);
        }
    }

    /// This exists only in Avenue. The matrices and lighting of the current 3D view for the host's
    /// shader frame block. `view` / `proj` are the camera's (row-major, column vectors: `clip =
    /// proj * view * p`, OpenGL clip space), `inv_view_proj` their product's inverse, `camera_pos`
    /// the eye (w = 1), `sun_dir` the lighting manager's shadow direction (the sun, from the shadow
    /// direction getter; w = 0), `fog_color` / `fog_range` (start, end, 0, 0) what the translated
    /// view update hands to the fog setter. Identity matrices and zero vectors stand in for a
    /// missing camera or manager.
    pub fn port_frame_matrices(&self) -> PortFrameMatrices {
        let mut out = PortFrameMatrices::default();
        if let Some((view, proj)) = self.port_camera_view_and_proj()
            && let Some(rc) = self.camera.borrow().as_ref().and_then(|c| c.camera_rc())
        {
            let pos = rc.borrow_mut().position();
            out.view = rows4(&view);
            out.proj = rows4(&proj);
            out.inv_view_proj = rows4(&port_invert4(&port_mul4(&proj, &view)).unwrap_or(IDENTITY16));
            out.camera_pos = [pos[0], pos[1], pos[2], 1.0];
        }
        if let Some(lm) = self.lighting_manager.borrow().as_ref() {
            let d = lm.get_shadow_direction();
            out.sun_dir = [d.x, d.y, d.z, 0.0];
        }
        out.fog_color = self.st.rd(|s| s.fog_color);
        let [start, end] = self.st.rd(|s| s.fog_range);
        out.fog_range = [start, end, 0.0, 0.0];
        out
    }

    /// Sets the 2D camera (from the field at 0x130) as view 1.
    pub fn set_2d_camera_view_impl(&self) {
        if self.st.rd(|s| s.camera_view) == 1 {
            return;
        }
        let cam = self.camera_2d.borrow().clone();
        self.dc().set_camera(cam.as_ref());
        self.st.borrow_mut().camera_view = 1;
    }

    /// Sets the projection to the matrix at 0xf0, the model view to identity, and selects view 3.
    pub fn set_ui_camera_view_impl(&self) {
        if self.st.rd(|s| s.camera_view) == 3 {
            return;
        }
        let d = g_driver();
        d.matrix_mode(1);
        d.load_matrix(&self.st.rd(|s| s.ui_matrix));
        d.matrix_mode(0);
        d.load_identity();
        self.dc().set_model_view_transform_changed();
        self.st.borrow_mut().camera_view = 3;
    }

    /// Clears the viewport to the given colour with colour writes enabled.
    /// Without depth it clears the colour buffer only; with depth it enables depth writes, clears depth to the value at 0x2b0, and clears colour and depth together.
    /// Afterwards the viewport clear colour is restored.
    pub fn clear_viewport_with_solid_color_impl(&self, c: &[f32; 4], depth: bool) {
        let d = g_driver();
        d.clear_color(c[0], c[1], c[2], c[3]);
        let dc = self.dc();
        dc.enable_color_mask_flag(true);
        if depth {
            dc.enable_depth_mask_flag(true);
            d.clear_depth(f64::from(self.st.rd(|s| s.clear_depth_value)));
            d.clear(0x5000);
        } else {
            d.clear(0x4000);
        }
        let k = self.st.rd(|s| s.viewport_clear_color);
        d.clear_color(k[0], k[1], k[2], k[3]);
    }

    /// Draws a 4-vertex strip at depth -32500, inside the 2D camera's far plane so it is not clipped, in black or the given colour. Texture is off, the depth test is on with func 7, the depth and colour masks are as given, and it uses the 2D camera with DrawPrims(1, 1, 4).
    pub fn draw_viewport_rectangle_impl(&self, r: [i32; 4], color: &[f32; 4], depth_mask: bool, color_mask: bool) {
        let bytes: [u8; 4] = if color_mask {
            [color_channel(color[0]), color_channel(color[1]), color_channel(color[2]), color_channel(color[3])]
        } else {
            0xff00_0000u32.to_le_bytes()
        };
        let (x0, y0, x1, y1) = (r[0].to_f32_lossy(), r[1].to_f32_lossy(), r[2].to_f32_lossy(), r[3].to_f32_lossy());
        let mut v = Vec::with_capacity(64);
        for (x, y) in [(x0, y0), (x0, y1), (x1, y0), (x1, y1)] {
            v.extend_from_slice(&x.to_le_bytes());
            v.extend_from_slice(&y.to_le_bytes());
            v.extend_from_slice(&(-32500.0f32).to_le_bytes());
            v.extend_from_slice(&bytes);
        }
        let dc = self.dc();
        dc.enable_texture_state_flag(false, 0);
        dc.enable_depth_test_flag(true);
        dc.set_depth_func(7);
        dc.enable_depth_mask_flag(depth_mask);
        dc.enable_color_mask_flag(color_mask);
        self.set_2d_camera_view_impl();
        dc.draw_prims(1, 1, 4, &v);
    }

    /// The eye ray of a screen point, direction normalized (`k_one` / sqrt), as `PickTerrain` and
    /// `PickTerrainAlways` (int, int) do it; `None` without camera or ray.
    fn screen_ray(&self, x: i32, y: i32) -> Option<([f32; 3], [f32; 3])> {
        let cam = self.camera.borrow().clone()?;
        let mut o = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let mut d = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        if !cam.get_eye_ray(&Vector2 { x: x.to_f32_lossy(), y: y.to_f32_lossy() }, &mut o, &mut d) {
            return None;
        }
        let len_xy_sq = d.x * d.x + d.y * d.y;
        let len_sq = d.z * d.z + len_xy_sq;
        let inv_len = 1.0f32 / len_sq.sqrt();
        Some(([o.x, o.y, o.z], [d.x * inv_len, d.y * inv_len, inv_len * d.z]))
    }

    /// Needs a camera and a terrain view. Casts the normalized eye ray to the terrain pick and returns its result.
    pub fn pick_terrain_screen_impl(&self, x: i32, y: i32, out: &mut [f32; 3], a: bool, b: bool) -> bool {
        if self.camera.borrow().is_none() || self.terrain_view.borrow().is_none() {
            return false;
        }
        let Some((o, d)) = self.screen_ray(x, y) else { return false };
        Render3DInterface::pick_terrain(self, &o, &d, out, a, b)
    }

    /// Casts the same ray to the always-pick variant and returns its result.
    pub fn pick_terrain_always_screen_impl(&self, x: i32, y: i32, out: &mut [f32; 3], a: bool) -> bool {
        if self.camera.borrow().is_none() || self.terrain_view.borrow().is_none() {
            return false;
        }
        let Some((o, d)) = self.screen_ray(x, y) else { return false };
        Render3DInterface::pick_terrain_always(self, &o, &d, out, a)
    }

    /// Delegates to `PickTerrain` through the vtable.
    pub fn pick_terrain_always_impl(&self, start: &[f32; 3], dir: &[f32; 3], out: &mut [f32; 3], b: bool) -> bool {
        self.pick_terrain_always_with(start, dir, out, b, &mut |s, d, o, x, y| {
            Render3DInterface::pick_terrain(self, s, d, o, x, y)
        })
    }

    /// Picks along a segment from `start` in direction `dir` using the `pick` function (a `PickTerrain` call with flags).
    /// No terrain: false. A plain pick (flag 0) that hits: true. Otherwise, a ray that does not go down (`dir.y > -1e-5`): false.
    /// Otherwise the segment from start to its crossing of the ground plane (y = 0) is clipped as points (w = `k_one`) against the four city edges: x >= 0.01, z >= 0.01, x <= 16 * `CellCountX` - 0.01, z <= 16 * `CellCountZ` - 0.01. Only the first crossing per plane gets a point; the projection uses `dot3 + w * 0 + d`, not `w * d`.
    /// With two points: one pick of the whole segment with flag 1. Otherwise each edge but the last is tried with flag 0, accepted only when the hit is not past the edge end (`(q - p) . (hit - q) <= 0`); with no such hit, the last edge is tried with flag 1.
    /// On a hit, out.x and out.z are moved back onto the ray at out.y.
    pub fn pick_terrain_always_with(
        &self,
        start: &[f32; 3],
        dir: &[f32; 3],
        out: &mut [f32; 3],
        b: bool,
        pick: &mut PickFn<'_>,
    ) -> bool {
        const K_ONE: f32 = 1.0; // Constant 1.0, the w component used for points in the ground-crossing clip.
        let Some(terrain) = self.terrain.borrow().clone() else { return false };
        if pick(start, dir, out, false, b) {
            return true;
        }
        // Compares the direction's y component against -1e-5. A NaN fails this test and continues.
        if f64::from(dir[1]) > -1e-5 {
            return false;
        }
        let mut v: Vec<[f32; 4]> = Vec::with_capacity(2);
        v.push([start[0], start[1], start[2], K_ONE]);
        let t = start[1] / dir[1];
        v.push([start[0] - dir[0] * t, start[1] - dir[1] * t, start[2] - t * dir[2], K_ONE]);
        let cx = terrain.cell_count_x();
        let cz = terrain.cell_count_z();
        // Plane equations (normal, offset) for the four city edges. The far edges use an offset of -0.01.
        let planes: [[f32; 4]; 4] = [
            [1.0, 0.0, 0.0, -0.01],
            [0.0, 0.0, 1.0, -0.01],
            [-1.0, 0.0, 0.0, cx.wrapping_shl(4).to_f32_lossy() + -0.01f32],
            [0.0, 0.0, -1.0, cz.wrapping_shl(4).to_f32_lossy() + -0.01f32],
        ];
        let lerp = |a: [f32; 4], q: [f32; 4], s: f32| {
            let r = 1.0f32 - s;
            [q[0] * s + a[0] * r, q[1] * s + a[1] * r, q[2] * s + a[2] * r, q[3] * s + a[3] * r]
        };
        for &[nx, ny, nz, dd] in &planes {
            if v.len() != 1 {
                let mut k = 0usize;
                loop {
                    let a = v[k];
                    let q = v[k + 1];
                    let dot3a = a[2] * nz + (a[1] * ny + nx * a[0]);
                    let da = a[3] * dd + dot3a;
                    let dot3b = q[2] * nz + (q[1] * ny + nx * q[0]);
                    let db = q[3] * dd + dot3b;
                    if 0.0 > da {
                        let t = (dot3a + a[3] * 0.0) + dd;
                        v[k] = [a[0] - t * nx, a[1] - t * ny, a[2] - t * nz, a[3] - t * 0.0];
                        if db > 0.0 {
                            let s = da / (da - db);
                            v.insert(k + 1, lerp(a, q, s));
                            break;
                        }
                    } else if 0.0 > db {
                        let s = da / (da - db);
                        v.insert(k + 1, lerp(a, q, s));
                        k += 1;
                    }
                    k += 1;
                    if v.len() - 1 <= k {
                        break;
                    }
                }
            }
            let last = v.len() - 1;
            let l = v[last];
            let dot3 = l[2] * nz + (l[1] * ny + nx * l[0]);
            if 0.0 > dd * l[3] + dot3 {
                let t = dd + (dot3 + l[3] * 0.0);
                v[last] = [l[0] - t * nx, l[1] - t * ny, l[2] - t * nz, l[3] - t * 0.0];
            }
        }
        let xyz = |p: [f32; 4]| [p[0], p[1], p[2]];
        let diff = |p: [f32; 4], q: [f32; 4]| [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
        let mut i = 0usize;
        let mut found = false;
        if v.len() != 2 {
            loop {
                if pick(&xyz(v[i]), &diff(v[i], v[i + 1]), out, false, b) {
                    let (p, q) = (v[i], v[i + 1]);
                    let s = (q[2] - p[2]) * (out[2] - q[2])
                        + ((q[1] - p[1]) * (out[1] - q[1]) + (q[0] - p[0]) * (out[0] - q[0]));
                    if s <= 0.0 {
                        found = true;
                        break;
                    }
                }
                i += 1;
                if v.len() - 2 <= i {
                    break;
                }
            }
        }
        if !found {
            found = pick(&xyz(v[i]), &diff(v[i], v[i + 1]), out, true, b);
        }
        if found {
            let s = (out[1] - start[1]) / dir[1];
            out[0] = dir[0] * s + start[0];
            out[2] = s * dir[2] + start[2];
        }
        found
    }

    /// Picks the terrain under a ray. Without a terrain view, returns false.
    /// Otherwise it picks with the water flag, else as a view object. On a miss it tries again with the ray origin raised 4 m. If still a miss and `ground` is set, it falls back to intersecting the ground plane.
    pub fn pick_terrain_impl(
        &self,
        start: &[f32; 3],
        dir: &[f32; 3],
        out: &mut [f32; 3],
        ground: bool,
        water: bool,
    ) -> bool {
        let Some(tv) = self.terrain_view.borrow().clone() else { return false };
        let te = framework::concrete_slot::role_of::<dyn TerrainViewInterface, _>(&tv);
        let dc = self.dc();
        let pick = |s: &[f32; 3], out: &mut [f32; 3]| match &te {
            Some(te) => dc.pick_terrain_view(te, s, dir, out, water),
            None => dc.pick_view_object(&tv, s, dir, out),
        };
        if pick(start, out) {
            return true;
        }
        let higher = [start[0], start[1] + 4.0f32, start[2]];
        if pick(&higher, out) {
            return true;
        }
        ground && self.vu().ray_intersects_ground_plane(start, dir, out)
    }

    /// Picks the object under a screen position. `out` is first cleared to null. The grid elements in the quadrants under the viewport ray container rectangle are each visited once (flag 0x2) and collected into a list.
    /// The pick context starts with the maximum float distance. A terrain hit (tried again 4 m higher on a miss, with the origin restored afterwards) limits the distance to the hit distance.
    /// Each element's model is picked against the context, after the filter's occupant-inclusion test when a filter is given (checking the owner). A hit replaces `out`, releasing the old one and adding a reference to the new one. The flag is cleared for every element.
    /// The context is the [`av_iface::PickContext`].
    pub fn pick_ray_impl(
        &self,
        x: i32,
        y: i32,
        start: &[f32; 3],
        dir: &[f32; 3],
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        out: &mut Option<Rc<dyn ModelInstanceInterface>>,
    ) -> bool {
        *out = None;
        // Builds the pick context from the ray, the (x, y) position, the view utilities, the filter, and the maximum float distance.
        let vu = self.view_utilities_obj.borrow().clone().map(|v| v as Rc<dyn av_iface::ViewUtilitiesInterface>);
        let mut ctx = av_iface::PickContext::new(*start, *dir, x, y, vu, filter.cloned());
        let rect = self.get_viewport_ray_container_rect(x, y);
        let mut elems: Vec<::av_lib::quad_grid::GridElementRef> = Vec::new();
        if let Some(g) = self.quad_grid.borrow().as_ref() {
            // Room for the taller search of a grid placed for another pitch.
            let mut quads: [Option<&::av_lib::quad_grid::QuadGridQuadrant>; 128] = [None; 128];
            let mut n = 128;
            g.get_quadrants_of_screen_rect(&rect_f(rect), &mut quads, &mut n);
            for q in quads.iter().take(n.max(0).wrap::<usize>()).flatten() {
                for e in q.elements() {
                    let b = e.grid_element();
                    let f = b.flags();
                    if f & 2 == 0 {
                        b.set_flags(f | 2);
                        elems.push(e.clone());
                    }
                }
            }
        }
        if let Some(tv) = self.terrain_view.borrow().clone() {
            let dc = self.dc();
            let mut hit = [0f32; 3];
            let dist = |o: &[f32; 3], h: &[f32; 3]| {
                let (a, b, c) = (h[0] - o[0], h[1] - o[1], h[2] - o[2]);
                (c * c + (a * a + b * b)).sqrt()
            };
            if dc.pick_view_object(&tv, &ctx.origin, &ctx.dir, &mut hit) {
                ctx.dist = dist(&ctx.origin, &hit);
            } else {
                ctx.origin[1] += 4.0f32; // Raises the pick origin by 4 m for the retry.
                let o = ctx.origin;
                if dc.pick_view_object(&tv, &o, &ctx.dir, &mut hit) {
                    ctx.dist = dist(&ctx.origin, &hit);
                }
                ctx.origin[1] += -4.0f32; // Lowers the pick origin back by 4 m.
            }
        }
        let mut found = false;
        for e in &elems {
            let ge = e.as_3d_grid_element().expect("SC4QuadGrid element is not a SC43DGridElement");
            let model = ge.model();
            if let Some(model) = model {
                let included = match filter {
                    None => true,
                    Some(f) => model
                        .get_owner()
                        .and_then(|o| av_iface::handle_occupant(&o))
                        .is_some_and(|occ| f.is_occupant_included(Some(&occ))),
                };
                if included && model.pick(&mut ctx) {
                    // Release of the previous result and AddRef of the new one: the `Rc`s.
                    *out = Some(model);
                    found = true;
                }
            }
            let b = e.grid_element();
            b.set_flags(b.flags() & !2);
        }
        found
    }

    /// Uses the raw eye ray, not normalized; the eye-ray lookup's result is ignored. Passes it to the full screen pick.
    pub fn pick_impl(
        &self,
        x: i32,
        y: i32,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        out: &mut Option<Rc<dyn ModelInstanceInterface>>,
    ) -> bool {
        let Some(cam) = self.camera.borrow().clone() else { return false };
        let mut o = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let mut d = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        cam.get_eye_ray(&Vector2 { x: x.to_f32_lossy(), y: y.to_f32_lossy() }, &mut o, &mut d);
        Render3DInterface::pick_ray(self, x, y, &[o.x, o.y, o.z], &[d.x, d.y, d.z], filter, out)
    }
}

// ----------------------------------------------------------------------------------------------
// R8-O0-07b: shakes, background picture, backing store, snapshots, statistics.
// ----------------------------------------------------------------------------------------------

/// Saves the buffer through a newly created image-export factory, using the buffer's area rectangle. The factory comes from the COM class registry. If none is available, returns false.
fn gimex_save_to_file(path: &EngineString, buffer: &Rc<dyn BufferInterface>, quality: i32) -> bool {
    let Some(f) = ctx().create::<dyn GimexFactoryInterface>(CLSID_GZ_GIMEX_FACTORY) else { return false };
    let rect = buffer.get_buffer_area();
    f.save_to_file(path, &**buffer, &rect, quality.cast_unsigned()) != 0
}

/// printf's `%.1f` of a double: Rust's `{:.1}` but with the C spellings of NaN.
fn printf_f1(x: f64) -> String {
    if x.is_nan() {
        return if x.is_sign_negative() { "-nan".into() } else { "nan".into() };
    }
    format!("{x:.1}")
}

impl Render3D {
    /// Starts a screen shake of the given duration and amplitude: amplitude curve (0, amplitude, 0), frequency curve (0, 60, 0), aspect 1, table 0, and no centre. The stop-fade field is left at 0 since no value is specified.
    pub fn start_screen_shake_simple(&self, amplitude: f32, duration: f32) -> u32 {
        let d = ::av_effects::effects_parser::ShakeDescription {
            float_0: duration,
            float_4: 0.0,
            floats_8: vec![0.0, amplitude, 0.0],
            floats_20: vec![0.0, 60.0, 0.0],
            float_38: 1.0,
            base_table: 0,
        };
        self.start_screen_shake_desc(&d, None)
    }

    /// With no active shakes, the timer restarts and the associated counter is zeroed. A new shake goes at the front of the list with the description (duration, both curves, and the other fields) and the centre when given. It starts now and takes the next id.
    pub fn start_screen_shake_desc(
        &self,
        d: &::av_effects::effects_parser::ShakeDescription,
        center: Option<&Vector2>,
    ) -> u32 {
        if self.st.borrow().shakes.is_empty() {
            self.st.borrow_mut().shake_timer.restart();
            self.st.borrow_mut().last_shake_time = 0.0;
        }
        let start = timer_elapsed_seconds(&self.st.borrow().shake_timer);
        let id = self.st.rd(|s| s.next_shake_id);
        self.st.borrow_mut().next_shake_id = id.wrapping_add(1);
        let sh = Shake {
            start_time: start,
            phase: 0.0,
            has_center: center.is_some(),
            center: center.copied().unwrap_or(Vector2 { x: 0.0, y: 0.0 }),
            duration: d.float_0,
            stop_fade: d.float_4,
            amplitude: d.floats_8.clone(),
            frequency: d.floats_20.clone(),
            aspect: d.float_38,
            table: d.base_table.cast_unsigned(),
            id,
        };
        self.st.borrow_mut().shakes.insert(0, sh);
        id
    }

    /// Stops the shake with the given id. If its fade is 0 it ends at once. Otherwise its start time moves back so it ends `fade` seconds from now, but only when that is earlier.
    pub fn stop_screen_shake_impl(&self, id: u32) {
        let Some(i) = self.st.borrow().shakes.iter().position(|s| s.id == id) else { return };
        let (fade, duration, start) = {
            let s = &self.st.borrow().shakes[i];
            (s.stop_fade, s.duration, s.start_time)
        };
        if fade == 0.0 {
            self.st.borrow_mut().shakes.remove(i);
            return;
        }
        let now = timer_elapsed_seconds(&self.st.borrow().shake_timer);
        let t = fade - duration + now;
        if start > t {
            self.st.borrow_mut().shakes[i].start_time = t;
        }
    }

    /// Checks whether a view object is known: first the terrain view, then the four view-object lists in order.
    pub fn find_view_object_impl(&self, obj: Option<&Rc<dyn ViewObject3DInterface>>) -> bool {
        let p = obj.map_or(std::ptr::null(), |o| Rc::as_ptr(o).cast::<u8>());
        let terrain = self.terrain_view.borrow().as_ref().map_or(std::ptr::null(), |t| Rc::as_ptr(t).cast::<u8>());
        if terrain == p {
            return true;
        }
        [1usize, 0, 3, 2]
            .iter()
            .any(|&k| self.view_object_lists[k].borrow().iter().any(|e| Rc::as_ptr(&e.object).cast::<u8>() == p))
    }

    /// Draws a 4-vertex textured strip (x, y, -depth, u, v) over the rectangle. Texture state and colour mask follow the last flag. Depth test is on with func 3, the depth mask is as given, the texture is on stage 0, and it uses the 2D camera with DrawPrims(1, 2, 4).
    pub fn draw_textured_viewport_rectangle_impl(
        &self,
        r: [i32; 4],
        texture: u32,
        depth: f32,
        depth_mask: bool,
        color_mask: bool,
    ) {
        let (l, t, rt, b) = (r[0].to_f32_lossy(), r[1].to_f32_lossy(), r[2].to_f32_lossy(), r[3].to_f32_lossy());
        let z = -depth;
        let verts: [[f32; 5]; 4] =
            [[l, t, z, 0.0, 0.0], [l, b, z, 0.0, 1.0], [rt, t, z, 1.0, 0.0], [rt, b, z, 1.0, 1.0]];
        let bytes: Vec<u8> = verts.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let dc = self.dc();
        dc.enable_texture_state_flag(color_mask, 0);
        dc.enable_color_mask_flag(color_mask);
        dc.enable_depth_test_flag(true);
        dc.set_depth_func(3);
        dc.enable_depth_mask_flag(depth_mask);
        dc.set_texture(texture, 0);
        self.set_2d_camera_view_impl();
        dc.draw_prims(1, 2, 4, &bytes);
    }

    /// Clears the viewport. With the background picture on, and its texture and view utilities ready: lighting is turned off when the render option says so and the depth offset is 0. Then:
    /// - If the flag is clear (full draw frustum only): the picture is tiled over the viewport in pixels by [`Self::background_picture_quad`], with the 2D camera.
    /// - If the flag is set: depth is cleared (depth test off), or for a sub-rectangle draw frustum the rectangle is drawn over it (depth only). Uses the 3D camera. When the draw frustum reaches outside the city (or `force`), ground tiles of `kTextureSizeTable[zoom]` metres outside the city ([`Self::background_ground_tiles`]) are drawn, plus the bands above and below the horizon in the clear colour.
    ///   Without a picture: `Clear(0x5000)` (colour too, when outside the city or `force`, and the background is not transparent), or `Clear(0x1000)`, or the sub-rectangle is drawn.
    pub fn clear_viewport_impl(&self, force: bool) {
        // Texture sizes in metres per zoom level, indexed by the draw context zoom.
        const K_TEXTURE_SIZE_TABLE: [i32; 7] = [1024, 512, 256, 128, 64, 32, 16];
        let vu = self.vu();
        let city = self.st.rd(|s| s.city_size);
        let outside = |force: bool| {
            let p = vu.draw_frustum_ground_plane_positions();
            let (mut lo, mut hi) = ([0f32; 2], [0f32; 2]);
            ::av_lib::geometry_utilities::GeometryUtilities::get_bounding_box_of_vertices_2d(&p, 4, &mut lo, &mut hi);
            lo[0] < 0.0 || force || hi[0] > city[0] || lo[1] < 0.0 || hi[1] > city[1]
        };
        let sub_rect = |vu: &Rc<dyn RenderViewUtilities>| {
            let r = vu.draw_frustum_viewport_rect();
            IntRect { left: r[0], top: r[1], right: r[2], bottom: r[3] }
        };
        let texture = self.st.rd(|s| s.background_texture);
        if !self.st.rd(|s| s.background_picture_enabled) || texture == 0 || !vu.is_ready() {
            let needs = outside(force);
            if vu.draw_frustum_is_subrect() {
                let r = sub_rect(&vu);
                Render3DInterface::draw_viewport_rectangle(
                    self,
                    &r,
                    &self.st.rd(|s| s.viewport_clear_color),
                    true,
                    needs,
                );
            } else {
                let dc = self.dc();
                if needs && !self.st.rd(|s| s.transparent_background) {
                    dc.enable_color_mask_flag(true);
                    dc.enable_depth_mask_flag(true);
                    g_driver().clear(0x5000);
                    return;
                }
                dc.enable_depth_mask_flag(true);
                g_driver().clear(0x1000);
            }
            return;
        }
        let dc = self.dc();
        let lighting = dc.get_lighting();
        let opts = self.options.borrow().clone().expect("cSC43DRender +0x88 is null");
        if opts.f750() {
            dc.set_lighting(false);
        }
        dc.set_depth_offset(0);
        if self.st.rd(|s| s.background_flag) {
            let zoom = dc.zoom();
            dc.enable_alpha_test_flag(false);
            if vu.draw_frustum_is_subrect() {
                let r = sub_rect(&vu);
                Render3DInterface::draw_viewport_rectangle(
                    self,
                    &r,
                    &self.st.rd(|s| s.viewport_clear_color),
                    true,
                    false,
                );
                dc.enable_color_mask_flag(true);
                dc.enable_depth_test_flag(true);
                dc.set_depth_func(3);
            } else {
                dc.enable_depth_mask_flag(true);
                g_driver().clear(0x1000);
                dc.enable_color_mask_flag(true);
                dc.enable_depth_test_flag(false);
            }
            self.set_3d_camera_view_impl();
            if outside(force) {
                let tile = K_TEXTURE_SIZE_TABLE[zoom.wrap::<usize>()];
                dc.enable_depth_mask_flag(false);
                dc.enable_texture_state_flag(true, 0);
                dc.enable_blend_state_flag(false);
                dc.set_tex_env_mode(1, 0);
                dc.set_texture(texture, 0);
                dc.set_tex_filtering(1, 1, 0);
                dc.set_tex_wrap_modes(3, 3, 0);
                let (lo, hi) = vu.ground_plane_visible_area_rectangle();
                for [x0, z0, x1, z1] in Self::background_ground_tiles(lo, hi, tile, city, force) {
                    let v = [
                        [x0, 0.0, z0, 0.0, 0.0],
                        [x0, 0.0, z1, 0.0, 1.0],
                        [x1, 0.0, z0, 1.0, 0.0],
                        [x1, 0.0, z1, 1.0, 1.0],
                    ];
                    dc.draw_prims(1, 2, 4, &quad_bytes(&v));
                }
                let c2 = vu.view_frustum_corner(2);
                let c3 = vu.view_frustum_corner(3);
                let dir = [c2[0] - c3[0], c2[1] - c3[1], c2[2] - c3[2]];
                let ground = crate::view_utilities::ViewUtilities::get_ray_intersection_with_ground_plane;
                let mut p = [0f32; 3];
                ground(&c3, &dir, &mut p);
                vu.project_point_to_viewport_coordinates_2d(&mut p);
                let (w, h) = (self.st.rd(|s| s.viewport_width), self.st.rd(|s| s.viewport_height));
                if h.to_f32_lossy() > p[1] {
                    let r = IntRect { left: 0, top: p[1].trunc_sat::<i32>(), right: w, bottom: h };
                    Render3DInterface::draw_viewport_rectangle(
                        self,
                        &r,
                        &self.st.rd(|s| s.viewport_clear_color),
                        false,
                        true,
                    );
                }
                ground(&vu.view_frustum_corner(7), &dir, &mut p);
                vu.project_point_to_viewport_coordinates_2d(&mut p);
                if p[1] > 0.0 {
                    let r = IntRect {
                        left: 0,
                        top: 0,
                        right: self.st.rd(|s| s.viewport_width),
                        bottom: p[1].trunc_sat::<i32>(),
                    };
                    Render3DInterface::draw_viewport_rectangle(
                        self,
                        &r,
                        &self.st.rd(|s| s.viewport_clear_color),
                        false,
                        true,
                    );
                }
            }
        } else if !vu.draw_frustum_is_subrect() {
            let [tw, th] = self.st.rd(|s| s.background_size);
            let v = Self::background_picture_quad(
                self.st.rd(|s| s.viewport_width),
                self.st.rd(|s| s.viewport_height),
                tw,
                th,
            );
            dc.enable_color_mask_flag(true);
            dc.enable_depth_mask_flag(true);
            dc.enable_depth_test_flag(true);
            dc.set_depth_func(7);
            dc.enable_texture_state_flag(true, 0);
            dc.enable_blend_state_flag(false);
            dc.enable_alpha_test_flag(false);
            dc.set_tex_env_mode(1, 0);
            dc.set_texture(texture, 0);
            dc.set_tex_filtering(1, 1, 0);
            dc.set_tex_wrap_modes(3, 3, 0);
            self.set_2d_camera_view_impl();
            dc.draw_prims(1, 2, 4, &quad_bytes(&v));
        }
        if opts.f750() {
            dc.set_lighting(lighting);
        }
    }

    /// The background picture quad: the picture is repeated over ceil(width / tile width) x ceil(height / tile height) tiles at z = -32500, as (x, y, z, u, v). The ceil is a signed integer division plus one when the division falls short.
    pub fn background_picture_quad(width: i32, height: i32, tile_w: i32, tile_h: i32) -> [[f32; 5]; 4] {
        let ceil = |n: i32, d: i32| {
            let q = n.wrapping_div(d);
            q.wrapping_add(i32::from((q.wrapping_mul(d).cast_unsigned()) < n.cast_unsigned()))
        };
        let nx = ceil(width, tile_w);
        let ny = ceil(height, tile_h);
        let w = (tile_w.wrapping_mul(nx).cast_unsigned()).to_f32_lossy();
        let h = (tile_h.wrapping_mul(ny).cast_unsigned()).to_f32_lossy();
        let (u, v) = (nx.cast_unsigned().to_f32_lossy(), ny.cast_unsigned().to_f32_lossy());
        const Z: f32 = -32500.0;
        [[0.0, 0.0, Z, 0.0, 0.0], [0.0, h, Z, 0.0, v], [w, 0.0, Z, u, 0.0], [w, h, Z, u, v]]
    }

    /// Ground tiles: the visible area (`lo`, `hi`) is rounded out to `tile` (down for the low corner, up for the high one), then visited column by column (x) and row by row (z). Every tile is kept except those inside the city (x > -5, z >= -4, x < city x - 4, z < city z - 4, in float), unless `force` is set, in which case all are kept. Each is (x0, z0, x1, z1).
    pub fn background_ground_tiles(
        lo: [f32; 3],
        hi: [f32; 3],
        tile: i32,
        city: [f32; 2],
        force: bool,
    ) -> Vec<[f32; 4]> {
        use crate::view_utilities::ViewUtilities as V;
        let x_lo = V::round_down_to_nearest_block_boundary(lo[0], tile).trunc_sat::<i32>();
        let z_lo = V::round_down_to_nearest_block_boundary(lo[2], tile).trunc_sat::<i32>();
        let x_hi = V::round_up_to_nearest_block_boundary(hi[0], tile).trunc_sat::<i32>();
        let z_hi = V::round_up_to_nearest_block_boundary(hi[2], tile).trunc_sat::<i32>();
        let mut out = Vec::new();
        let mut x = x_lo;
        while x < x_hi {
            if z_lo < z_hi {
                let skip_ok = x > -5 && !force;
                let fx0 = x.to_f32_lossy();
                x = x.wrapping_add(tile);
                let fx1 = x.to_f32_lossy();
                let mut z = z_lo;
                loop {
                    let fz = z.to_f32_lossy();
                    if skip_ok && z >= -4 && city[0] + -4.0f32 > fx0 && city[1] + -4.0f32 > fz {
                        z = z.wrapping_add(tile);
                    } else {
                        z = z.wrapping_add(tile);
                        out.push([fx0, fz, fx1, z.to_f32_lossy()]);
                    }
                    if z >= z_hi {
                        break;
                    }
                }
            } else {
                x = x.wrapping_add(tile);
            }
        }
        out
    }

    /// A snapshot of the whole viewport read back by the driver's snapshot extension; `None`
    /// without that extension or when it produced no buffer.
    pub fn take_snapshot_impl(&self) -> Option<Rc<dyn BufferInterface>> {
        let ext = with_driver_statics(|s| s.snapshot_extension.clone())?;
        ext.snapshot(0, 0, self.st.rd(|s| s.viewport_width), self.st.rd(|s| s.viewport_height), 0)
    }

    /// Writes the snapshot to the path through a new image-export factory with quality 100. Both are released afterwards.
    pub fn take_snapshot_to_file_impl(&self, path: &EngineString, overwrite: bool) -> bool {
        let Some(buf) = Render3DInterface::take_snapshot(self, overwrite) else {
            return false;
        };
        gimex_save_to_file(path, &buf, 100)
    }

    /// Sets the background picture from a buffer. The flag is stored. If the buffer is the same as the current one, returns true. Otherwise the old buffer and its texture are released (the texture only when there is a driver). A null buffer returns true; with no driver, returns false.
    /// Otherwise the buffer is uploaded as a texture and stored with its width and height.
    pub fn set_background_picture_impl(&self, buf: Option<&Rc<dyn BufferInterface>>, background_flag: bool) -> bool {
        self.st.borrow_mut().background_flag = background_flag;
        let same = match (self.background_picture.borrow().as_ref(), buf) {
            (Some(a), Some(b)) => Rc::as_ptr(a).cast::<u8>() == Rc::as_ptr(b).cast::<u8>(),
            (None, None) => true,
            _ => false,
        };
        if same {
            return true;
        }
        self.background_picture.borrow_mut().take();
        self.release_background_texture();
        let Some(b) = buf else { return true };
        let Some(drv) = with_driver_statics(|s| s.g_driver.clone()) else { return false };
        let mut tex = self.st.rd(|s| s.background_texture);
        let ok = ::av_lib::texture_util::setup_texture(b, &*drv, &mut tex, false, None, None, None);
        self.st.borrow_mut().background_texture = tex;
        if !ok {
            return false;
        }
        *self.background_picture.borrow_mut() = Some(b.clone());
        self.st.borrow_mut().background_size = [b.width().cast_signed(), b.height().cast_signed()];
        true
    }

    /// Sets the background picture from an existing texture. The flag is stored. If it is the same texture, returns true. Otherwise the buffer and old texture are released, and the new texture and its size are kept. Always returns true.
    pub fn set_background_picture_texture_impl(&self, tex: u32, width: i32, height: i32, tiled: bool) -> bool {
        self.st.borrow_mut().background_flag = tiled;
        if self.st.rd(|s| s.background_texture) == tex {
            return true;
        }
        self.background_picture.borrow_mut().take();
        self.release_background_texture();
        self.st.borrow_mut().background_texture = tex;
        self.st.borrow_mut().background_size = [width, height];
        true
    }

    /// Releases the background texture if one is held, then clears it.
    /// Both background picture setters do this.
    fn release_background_texture(&self) {
        let tex = self.st.rd(|s| s.background_texture);
        if tex != 0 {
            let drv = with_driver_statics(|s| s.g_driver.clone());
            if drv.is_some() {
                ::av_lib::texture_util::release_texture(drv.as_ref(), tex);
            }
            self.st.borrow_mut().background_texture = 0;
        }
    }

    /// Reports whether the backing store framebuffer has been created.
    pub fn has_backing_store() -> bool {
        with_driver_statics(|s| s.backing_store_fbo != 0)
    }

    /// Creates a framebuffer the size of the driver's viewport and returns true when it is complete. The GL calls are the wgpu driver's ([`BackingStoreFramebuffer::create_backing_store`]). With no driver installed (the headless null sink), returns false and the backing store is turned off, since drawing as if it existed would leave static views undrawn.
    pub fn create_backing_store() -> bool {
        let r = g_driver().get_viewport();
        let (w, h) = (r.right.wrapping_sub(r.left), r.bottom.wrapping_sub(r.top));
        let Some(ops) = with_driver_statics(|s| s.framebuffer_ops.clone()) else {
            with_driver_statics(|s| s.backing_store_enabled = false);
            return false;
        };
        let (fbo, complete) = ops.create_backing_store(w, h);
        with_driver_statics(|s| s.backing_store_fbo = fbo);
        complete
    }

    /// Blits the rectangle (x, y, w, h) of the backing store to (dx, dy) on screen, flipping rows by the viewport height. Always returns true.
    pub fn restore_backing_store(&self, x: i32, y: i32, w: i32, h: i32, dx: i32, dy: i32) -> bool {
        let vh = self.st.rd(|s| s.viewport_height);
        let src = [x, vh.wrapping_sub(h.wrapping_add(y)), w.wrapping_add(x), vh.wrapping_sub(y)];
        let dst = [dx, vh.wrapping_sub(h.wrapping_add(dy)), dx.wrapping_add(w), vh.wrapping_sub(dy)];
        let (fbo, ops) = with_driver_statics(|s| (s.backing_store_fbo, s.framebuffer_ops.clone()));
        if let Some(ops) = ops {
            ops.blit_from_backing_store(fbo, src, dst);
        }
        true
    }

    /// Text of the first statistics line.
    pub fn stats_string1(&self) -> String {
        let c = self.st.rd(|s| s.stats);
        let sps = f64::from(f32::from_bits(with_statics(|s| s.profiling_results.steps_per_second_bits)));
        format!(
            "SPS:{} BST:{} BRT:{} VCT:{} PrVDT:{} TeDT:{} PoVDT:{} ToDT:{}",
            printf_f1(sps),
            c[0],
            c[1],
            c[2],
            c[3],
            c[9],
            c[4],
            c[13]
        )
    }

    /// Text of the second statistics line.
    pub fn stats_string2(&self) -> String {
        let c = self.st.rd(|s| s.stats);
        format!(
            "QGT:{} MST:{} MTC:{}, MC1:{} MDC:{} AIT:{} AMT:{} ART:{} TPT{} MPT:{}",
            c[7], c[8], c[10], c[11], c[12], c[14], c[15], c[16], c[17], c[18]
        )
    }
}

/// Interface ID requested from the driver when the driver is set, for the buffer-region extension.
pub const IID_DRIVER_BUFFER_REGION_EXTENSION: u32 = 0x669565fe;

/// The `GridRect<float>` (l, t, r, b) the quad grid takes.
fn rect_f(r: [f32; 4]) -> GridRect<f32> {
    GridRect { x1: r[0], y1: r[1], x2: r[2], y2: r[3] }
}

fn bbox_min(b: &BoundingBox) -> [f32; 3] {
    [b.min.x, b.min.y, b.min.z]
}

fn bbox_max(b: &BoundingBox) -> [f32; 3] {
    [b.max.x, b.max.y, b.max.z]
}

/// Tests whether a projected rectangle in viewport pixels reaches the w x h viewport. It must lie right of 0, left of w, above 0 and below h. This is the inverse of the dirty-rectangle rejection test.
pub fn port_rect_in_viewport(lo: [i32; 2], hi: [i32; 2], w: i32, h: i32) -> bool {
    hi[0] > 0 && lo[0] < w && hi[1] > 0 && lo[1] < h
}

/// The (1, 1, 1), (0, 0, 0) box the original puts on the stack before `GetWorldBounds`.
fn empty_bounds() -> BoundingBox {
    let mut b = BoundingBox::default();
    b.min.x = 1.0;
    b.min.y = 1.0;
    b.min.z = 1.0;
    b
}

/// The quad grid flags of an element: `((fa >> 7) | ~(fa >> 3)) & 1` (`MoveGridElement`, `RebuildQuadGrid`).
fn grid_add_flags(fa: u16) -> u32 {
    let fa = i32::from(fa);
    (((fa >> 7) | !(fa >> 3)) & 1).cast_unsigned()
}

/// `!(b > a) && !(|a - b| < 0.0001)`: the old box ends before the new one (`ProcessModelChangeQueue`).
fn apart(a: f32, b: f32) -> bool {
    let d = a - b;
    !(b > a) && !((if d < 0.0f32 { -d } else { d }) < 0.0001f32)
}

/// Runs Shutdown, then drops the members in declaration order rather than reverse; none has a side effect the game sees.
/// The early exit for a render that never ran Init is checked here, so such a render drops without calling Shutdown.
impl Drop for Render3D {
    fn drop(&mut self) {
        if self.st.rd(|s| s.initialized) {
            Render3DInterface::shutdown(self);
        }
    }
}

impl Render3D {
    /// Initial state: the background-picture flag and two other flags start set, two fields start at -1, lighting is on, map scale is 1, one field is 1.0 and another is `i32::MAX`. Creates the view utilities and the av_scene3d draw context.
    pub fn new() -> Rc<Self> {
        let r = Self::new_zeroed();
        let vu = crate::view_utilities::ViewUtilitiesCell::new_rc(crate::view_utilities::ViewUtilities::new());
        *r.view_utilities_obj.borrow_mut() = Some(vu.clone());
        *r.view_utilities.borrow_mut() = Some(vu as Rc<dyn RenderViewUtilities>);
        let dc = Rc::new(::av_scene3d::draw_context::DrawContext::new());
        *r.draw_context_obj.borrow_mut() = Some(dc.clone());
        *r.draw_context.borrow_mut() = Some(Rc::new(DrawContextRef(dc)) as Rc<dyn RenderDrawContext>);
        r.st.borrow_mut().background_picture_enabled = true;
        r.st.borrow_mut().background_flag = true;
        r.partial_backing_store_allowed.set(true);
        r.st.borrow_mut().projection_state = -1;
        r.st.borrow_mut().view_state = -1;
        r.st.borrow_mut().lighting_enabled = true;
        r.st.borrow_mut().view_fog_enabled = false;
        // The fog colour components are 1.0, the fog range runs from 10000.0 to 15000.0, and the
        // clear depth is 1.0.
        r.st.borrow_mut().fog_color = [1.0; 4];
        r.st.borrow_mut().fog_range = [10000.0, 15000.0];
        r.st.borrow_mut().clear_depth_value = 1.0;
        r.st.borrow_mut().max_dirty_area = 0x7fff_ffff;
        r.st.borrow_mut().map_scale_factor = 1;
        r
    }

    /// Sets the graphics driver. Setting the same driver does nothing. Otherwise the old driver's backing store framebuffer is dropped, the driver is swapped, both driver extensions are released and requested again from the new driver, then the backing store is created.
    /// An associated function, as a static.
    pub fn static_set_g_driver(drv: Option<&Rc<dyn GDriverInterface>>) {
        let same = with_driver_statics(|s| match (&s.g_driver, drv) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        });
        if same {
            return;
        }
        with_driver_statics(|s| {
            if s.g_driver.is_some() && s.backing_store_fbo != 0 {
                if let Some(ops) = &s.framebuffer_ops {
                    ops.delete_framebuffer(s.backing_store_fbo);
                }
                s.backing_store_fbo = 0;
            }
        });
        let new = drv.cloned();
        let old = with_driver_statics(|s| std::mem::replace(&mut s.g_driver, new));
        drop(old);
        let ext = with_driver_statics(|s| (s.buffer_region_extension.take(), s.snapshot_extension.take()));
        drop(ext);
        if drv.is_none() {
            return;
        }
        // The renderer has never held the driver's buffer-region extension: its backing store is
        // a framebuffer object, so the region slot stays empty (holding the extension would turn
        // on the partial-region-write path, a behaviour change). No driver implements this
        // module's snapshot-extension trait, so that slot stays empty too.
        let region = None;
        let snap: Option<Rc<dyn DriverSnapshotExtension>> = None;
        with_driver_statics(|s| {
            s.buffer_region_extension = region;
            s.snapshot_extension = snap;
        });
        Self::create_backing_store();
    }

    fn vu(&self) -> Rc<dyn RenderViewUtilities> {
        self.view_utilities.borrow().clone().expect("cSC43DRender::viewUtilities is null")
    }

    /// Exists only in Avenue: the pitch `[cos, sin]` of the current view.
    fn port_view_pitch(&self) -> Option<[f32; 2]> {
        let cell = self.view_utilities_obj.borrow().clone()?;
        let v = cell.borrow();
        Some([v.cos_pitch, v.sin_pitch])
    }

    /// Exists only in Avenue: the grid's pitch and the view's, when the grid is placed for another
    /// pitch than the view's.
    fn port_grid_pitch_mismatch(&self) -> Option<([f32; 2], [f32; 2])> {
        let grid = self.st.rd(|s| s.port_grid_pitch)?;
        let view = self.port_view_pitch()?;
        (grid != view && view[1] != 0.0).then_some((grid, view))
    }

    /// Exists only in Avenue: records that the grid's elements are placed for the current pitch.
    /// Nothing is recorded in deterministic runs, which place the grid again on every change.
    fn port_note_grid_pitch(&self) {
        let live = !framework::clock::deterministic();
        self.st.borrow_mut().port_grid_pitch = if live { self.port_view_pitch() } else { None };
    }

    /// Exists only in Avenue: a container rectangle of the current view as the quadrants to search
    /// in a grid placed for another pitch (unchanged when the pitches agree).
    ///
    /// Container x does not depend on the pitch. For one world point at altitude `h`, container y
    /// under the grid's pitch `g` is the view's (pitch `p`) scaled by `sin g / sin p` about the
    /// rotation's offset, plus `h * sin(g - p) / sin p`; `h` runs over the altitude slab.
    pub fn port_grid_query_rect(&self, r: [f32; 4]) -> [f32; 4] {
        let Some(([cos_g, sin_g], [cos_p, sin_p])) = self.port_grid_pitch_mismatch() else { return r };
        let ri = (self.vu().rotation() & 3).wrap::<usize>();
        let oy = self.st.rd(|s| s.container_offset_y)[ri];
        let scale = sin_g / sin_p;
        let per_altitude = sin_g * cos_p / sin_p - cos_g;
        let [low, high] = self.port_altitude_slab().map(|h| h * per_altitude);
        let y0 = oy + scale * (r[1] - oy) + low.min(high) - PORT_GRID_QUERY_PAD;
        let y1 = oy + scale * (r[3] - oy) + low.max(high) + PORT_GRID_QUERY_PAD;
        [r[0], y0, r[2], y1]
    }

    /// Exists only in Avenue: places the grid for the current view if it still holds another
    /// pitch's placement. Called before a CPU draw of the whole static view, so a capture or a
    /// direct draw lists exactly the models of the view.
    fn port_resync_quad_grid(&self) {
        if self.port_grid_pitch_mismatch().is_none() {
            return;
        }
        self.place_quad_grid(self.vu().rotation());
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
    }

    /// Exists only in Avenue, for speed: [`Self::draw_static_with_objects`] as the whole static
    /// view, on a grid placed for this view.
    fn port_draw_static_from_grid(&self, dc: &dyn RenderDrawContext) {
        self.port_resync_quad_grid();
        self.draw_static_with_objects(dc);
    }

    /// Computes a container rectangle for a world box. Two corners are chosen by rotation and moved by 0.3535534 and 0.1464466 of the extent, then projected to fixed view coordinates and offset by the per-rotation offsets. The result is grown by 2 and clamped to [0.5, grid size - 0.5]. A degenerate side becomes 0.1 wide; a side over half the grid becomes 1 wide.
    pub fn world_to_container_rect(&self, world_min: &[f32; 3], world_max: &[f32; 3], rotation: i32) -> [f32; 4] {
        let mut l68 = [0.0f32; 3];
        let mut l80 = [0.0f32; 3];
        let corner_z0;
        match rotation {
            3 => {
                let max_x0 = world_max[0];
                let min_x0 = world_min[0];
                let min_z0 = world_min[2];
                let extent_a = max_x0 - min_x0;
                let off0a = 0.3535534f32 * extent_a;
                let off0b = extent_a * 0.1464466f32;
                l68[0] = min_x0 + off0b;
                l68[1] = world_max[1];
                corner_z0 = min_z0 - off0a;
                l68[2] = off0a + world_max[2];
                l80[0] = max_x0 - off0b;
                l80[1] = world_min[1];
            }
            1 => {
                let max_x1 = world_max[0];
                let min_x1 = world_min[0];
                let extent_b = max_x1 - min_x1;
                let off1a = 0.3535534f32 * extent_b;
                let off1b = extent_b * 0.1464466f32;
                l68[0] = max_x1 - off1b;
                l68[1] = world_max[1];
                l68[2] = world_min[2] - off1a;
                l80[0] = off1b + min_x1;
                l80[1] = world_min[1];
                corner_z0 = off1a + world_max[2];
            }
            2 => {
                let max_z2 = world_max[2];
                let min_x2 = world_min[0];
                let min_z2 = world_min[2];
                let extent_c = max_z2 - min_z2;
                let off2a = 0.3535534f32 * extent_c;
                let off2b = extent_c * 0.1464466f32;
                let corner_x2 = min_x2 - off2a;
                l68[0] = off2a + world_max[0];
                l68[1] = world_max[1];
                l68[2] = max_z2 - off2b;
                l80[0] = corner_x2;
                l80[1] = world_min[1];
                corner_z0 = off2b + min_z2;
            }
            _ => {
                let max_z3 = world_max[2];
                let min_x3 = world_min[0];
                let min_z3 = world_min[2];
                let extent_d = max_z3 - min_z3;
                let off3a = 0.3535534f32 * extent_d;
                let off3b = extent_d * 0.1464466f32;
                l68[0] = min_x3 - off3a;
                l68[1] = world_max[1];
                l68[2] = min_z3 + off3b;
                l80[0] = off3a + world_max[0];
                l80[1] = world_min[1];
                corner_z0 = max_z3 - off3b;
            }
        }
        l80[2] = corner_z0;
        let vu = self.vu();
        // This exists only in Avenue, for speed in live play: a grid kept across a zoom change
        // takes new elements in its own pitch.
        let grid_pitch = self.port_grid_pitch_mismatch();
        let project = |p: &mut [f32; 3]| {
            let altitude = p[1];
            vu.project_point_to_fixed_view_coordinates(p);
            if let Some(([cos_g, sin_g], [cos_p, sin_p])) = grid_pitch {
                // The yawed depth, recovered from the view's projected height.
                let depth = (cos_p * altitude - p[1]) / sin_p;
                p[1] = cos_g * altitude - sin_g * depth;
            }
        };
        // Unlike the original game, the rotation is masked to its low two bits before the container
        // offsets are indexed,
        // instead of being indexed unchecked.
        let ri = (rotation & 3).wrap::<usize>();
        let ox = self.st.rd(|s| s.container_offset_x)[ri];
        let oy = self.st.rd(|s| s.container_offset_y)[ri];
        project(&mut l68);
        l68[0] += ox;
        l68[1] = oy - l68[1];
        project(&mut l80);
        let max_x4 = ox + l80[0];
        let min_x4 = oy - l80[1];
        let mut a4 = [0.0f32; 4];
        let mut min_z4 = l68[0] + -2.0f32;
        let mut extent_e = -2.0f32 + l68[1];
        a4[0] = min_z4;
        a4[1] = extent_e;
        let off4a = max_x4 + 2.0f32;
        a4[2] = off4a;
        let off4b = min_x4 + 2.0f32;
        a4[3] = off4b;
        if !(min_z4 > 0.5f32) {
            a4[0] = 0.5;
            min_z4 = 0.5;
        }
        if !(extent_e > 0.5f32) {
            a4[1] = 0.5;
            extent_e = 0.5;
        }
        let f190 = self.st.rd(|s| s.quad_grid_width);
        let corner_x4 = -0.5f32 + f190;
        if !(corner_x4 > off4a) {
            a4[2] = corner_x4;
        }
        let corner_z4 = a4[2];
        let extent_f = f190 + -0.5f32;
        if !(extent_f > off4b) {
            a4[3] = extent_f;
        }
        let half = a4[3];
        if !(corner_z4 > min_z4) {
            min_z4 = -0.1f32 + corner_z4;
            a4[0] = min_z4;
        }
        if !(half > extent_e) {
            extent_e = -0.1f32 + half;
            a4[1] = extent_e;
        }
        if corner_z4 - min_z4 > 0.5f32 * f190 {
            a4[2] = min_z4 + 1.0f32;
        }
        if half - extent_e > f190 * 0.5f32 {
            a4[3] = extent_e + 1.0f32;
        }
        a4
    }

    /// Moves a grid element to match its model: takes the model's world bounds into the element, computes its container rectangle for the current rotation, and moves it in the quad grid. On failure the model's custom data is cleared.
    pub fn move_grid_element(&self, ge: &Rc<GridElement3DData>, model: &dyn ModelInstanceInterface) -> bool {
        let mut b = ge.bounds.get();
        model.get_world_bounds(&mut b);
        ge.bounds.set(b);
        let rect = self.world_to_container_rect(&bbox_min(&b), &bbox_max(&b), self.vu().rotation());
        let flags = grid_add_flags(ge.fa());
        let e: ::av_lib::quad_grid::GridElementRef = ge.clone();
        let r = self.quad_grid.borrow_mut().as_mut().expect("cSC43DRender +0x188 is null").move_element(
            &e,
            &rect_f(rect),
            flags,
        );
        if r {
            return r;
        }
        model.set_custom_data(std::ptr::null_mut());
        r
    }

    /// Full view update with a reason: the reason is stored in the draw context. Then, once until the next draw: one flag is set, another is cleared, the draw frustum is recomputed from the viewport rectangle, two counters are reset to 0, and the dirty rectangle queue is cleared.
    pub fn do_full_view_update(&self, reason: i32) {
        // This exists only in Avenue. The visible-change count restarts with the full redraw that
        // covers them.
        self.st.borrow_mut().port_visible_model_changes = 0;
        // This exists only in Avenue. A full redraw for anything but a camera move (those go
        // through `port_camera_full_view_update`) may change the static view; one forced by a
        // model-change batch's dirty area is classified per model by `process_model_change_queue`,
        // and one forced by the dirty area of a change at a known place (`port_located_dirty`)
        // spares the scenes refreshed by parts.
        if !self.st.rd(|s| s.processing_model_changes) {
            self.port_mark_static_major();
        }
        self.dc().set_view_update_reason(reason);
        if self.full_view_update.get() {
            return;
        }
        self.full_view_update.set(true);
        self.backing_store_valid.set(false);
        let r = self.st.rd(|s| s.viewport_rect);
        self.vu().build_draw_frustum_data_from_viewport_rect(&[r[0], r[1]], &[r[2], r[3]]);
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
        self.clear_dirty_rectangle_queue();
    }

    /// This exists only in Avenue (B0444). A zoom load's staged commit
    /// ([`port_note_zoom_load_batch`]) swaps hundreds of models at once; each insert and remove
    /// queues a dirty rectangle (`process_model_change_queue`), and the dirty rectangle queue then
    /// did up to 16 partial redraws and backing-store saves in one frame. With `live` (outside the
    /// deterministic mode), a pending batch and more than [`PORT_ZOOM_BATCH_DIRTY_RECTS`] queued,
    /// the queue becomes one full view update (reason 4, the one the original uses when the dirty
    /// area overflows): the backing store is invalid, so this frame redraws the static view once
    /// and saves it once. Returns whether it did. The signal is taken by every draw that gets this
    /// far, so a batch does not linger.
    pub fn port_collapse_zoom_load_dirty_rects(&self, live: bool) -> bool {
        let batch = port_take_zoom_load_batch();
        if !live || !batch || self.full_view_update.get() {
            return false;
        }
        // Only the queued model changes that reach the viewport count: an off-screen one never
        // dirties a pixel (`AddDirtyRectangle` drops its rectangle).
        let pending = self.dirty_rectangle_queue.borrow().len() + self.st.rd(|s| s.port_visible_model_changes) as usize;
        if pending <= PORT_ZOOM_BATCH_DIRTY_RECTS {
            return false;
        }
        // A zoom-load batch only swaps models between zoom levels; its own changes were counted for
        // their slot by `process_model_change_queue`, so the redraw keeps the resident scenes.
        self.port_camera_full_view_update(|| self.do_full_view_update(4));
        true
    }

    /// Merges the rectangle into the best-scoring queued rectangle when a merge is worthwhile, otherwise queues it.
    /// The score for a candidate is area(q) + area(r) - area(union), minus min(area(r), area(q)) unless both kinds are non-zero. A merge happens when the best score is above -2501 or 16 rectangles are queued: the added area is accumulated, the queued model is released, and the merged rectangle is requeued as kind 6 (when the accumulated area grew and 2 or more are queued) or replaces the entry as kind 6.
    /// Otherwise the rectangle is queued, with its model when the kind is 0. Once the accumulated area reaches its threshold, a full view update (reason 4) is requested.
    pub fn add_dirty_rectangle_internal(
        &self,
        kind: i32,
        r: [i32; 4],
        model: Option<&Rc<dyn ModelInstanceInterface>>,
        frame_offset: i32,
    ) {
        let target_model = if kind != 0 { None } else { model };
        let area_r = (r[3].wrapping_sub(r[1])).wrapping_mul(r[2].wrapping_sub(r[0]));
        let max_area = self.st.rd(|s| s.max_dirty_area);
        let len = self.dirty_rectangle_queue.borrow().len();
        if len == 0 {
            self.st.borrow_mut().dirty_rect_frame_base =
                self.st.rd(|s| s.draw_frame_counter).wrapping_sub(frame_offset);
        } else {
            let mut best_score = max_area.wrapping_neg();
            self.st.borrow_mut().dirty_rect_frame_base =
                self.st.rd(|s| s.dirty_rect_frame_base).wrapping_sub(frame_offset);
            let mut best_idx: Option<usize> = None;
            let mut best_delta = 0i32;
            {
                let q = self.dirty_rectangle_queue.borrow();
                for (i, n) in q.iter().enumerate() {
                    let nr = n.rect;
                    let u = [r[0].min(nr[0]), r[1].min(nr[1]), r[2].max(nr[2]), r[3].max(nr[3])];
                    let area_nr = (nr[3].wrapping_sub(nr[1])).wrapping_mul(nr[2].wrapping_sub(nr[0]));
                    let area_u = (u[3].wrapping_sub(u[1])).wrapping_mul(u[2].wrapping_sub(u[0]));
                    let mut score = area_nr.wrapping_add(area_r).wrapping_sub(area_u);
                    if kind == 0 || n.kind == 0 {
                        score = score.wrapping_sub(if area_r < area_nr { area_r } else { area_nr });
                    }
                    let delta = area_u.wrapping_sub(area_nr);
                    if score > best_score {
                        best_idx = Some(i);
                        best_delta = delta;
                        best_score = score;
                    }
                }
            }
            if best_score > -2501 || self.st.rd(|s| s.dirty_rect_count).cast_unsigned() >= 16 {
                let new_area = self.st.rd(|s| s.dirty_area).wrapping_add(best_delta);
                self.st.borrow_mut().dirty_area = new_area;
                if new_area < max_area {
                    // Unlike the original game, a missing best entry panics here instead of being
                    // dereferenced as null; it has never
                    // been seen.
                    let i = best_idx.expect("AddDirtyRectangleInternal: no best entry");
                    let (u, released) = {
                        let mut q = self.dirty_rectangle_queue.borrow_mut();
                        let nr = q[i].rect;
                        let u = [
                            if r[0] < nr[0] { r[0] } else { nr[0] },
                            if r[1] < nr[1] { r[1] } else { nr[1] },
                            if r[2] > nr[2] { r[2] } else { nr[2] },
                            if r[3] <= nr[3] { nr[3] } else { r[3] },
                        ];
                        (u, q[i].object.take())
                    };
                    drop(released);
                    if best_delta > 0 && self.st.rd(|s| s.dirty_rect_count) >= 2 {
                        let removed = self.dirty_rectangle_queue.borrow_mut().remove(i);
                        drop(removed);
                        self.st.borrow_mut().dirty_rect_count = self.st.rd(|s| s.dirty_rect_count) - 1;
                        self.add_dirty_rectangle_internal(6, u, None, 0);
                    } else {
                        let mut q = self.dirty_rectangle_queue.borrow_mut();
                        q[i].kind = 6;
                        q[i].rect = u;
                    }
                } else {
                    self.do_full_view_update(4);
                }
                return;
            }
        }
        let flush_threshold = area_r.wrapping_add(self.st.rd(|s| s.dirty_area));
        self.st.borrow_mut().dirty_area = flush_threshold;
        if flush_threshold < max_area {
            let item = DirtyRectangleQueueItem {
                frame: self.st.rd(|s| s.dirty_frame_counter),
                kind,
                rect: r,
                object: target_model.cloned(),
            };
            self.dirty_rectangle_queue.borrow_mut().push(item);
            self.st.borrow_mut().dirty_rect_count = self.st.rd(|s| s.dirty_rect_count) + 1;
        } else {
            self.do_full_view_update(4);
        }
    }

    /// Queues a dirty rectangle. It is ignored during a full view update or when it misses the viewport; otherwise it is clamped to the viewport and queued.
    pub fn add_dirty_rectangle(
        &self,
        kind: i32,
        r: [i32; 4],
        model: Option<&Rc<dyn ModelInstanceInterface>>,
        frame_offset: i32,
    ) {
        // This exists only in Avenue. What is under an on-screen dirty rectangle changed, so does
        // the retained static scene
        // (major or minor by its size).
        self.port_classify_dirty_rect(&r);
        if self.full_view_update.get() {
            return;
        }
        let mut l = r;
        let right = l[2];
        if right <= 0 {
            return;
        }
        let left = l[0];
        let vp_w = self.st.rd(|s| s.viewport_width);
        if left >= vp_w {
            return;
        }
        let bottom = l[3];
        if bottom <= 0 {
            return;
        }
        let top = l[1];
        let vp_h = self.st.rd(|s| s.viewport_height);
        if top >= vp_h {
            return;
        }
        if left < 0 {
            l[0] = 0;
        }
        if right > vp_w {
            l[2] = vp_w;
        }
        if top < 0 {
            l[1] = 0;
        }
        if bottom > vp_h {
            l[3] = vp_h;
        }
        // This exists only in Avenue, for the performance log. A clean resident-zoom swap queues
        // none.
        self.port_count_swap(|st| st.dirty_rects = st.dirty_rects.saturating_add(1));
        self.add_dirty_rectangle_internal(kind, l, model, frame_offset);
    }

    fn dirty_box(
        &self,
        kind: i32,
        min: &[f32; 3],
        max: &[f32; 3],
        model: &Rc<dyn ModelInstanceInterface>,
        frame_offset: i32,
    ) {
        let (mut lo, mut hi) = ([0i32; 2], [0i32; 2]);
        self.vu().project_bounding_box_to_viewport_rectangle(min, max, &mut lo, &mut hi);
        self.add_dirty_rectangle(kind, [lo[0], lo[1], hi[0], hi[1]], Some(model), frame_offset);
    }

    /// Applies the queued model changes one at a time. For each queued model that has a grid element (its queued flag is cleared), the change is applied by kind:
    /// 0 inserts it (sets backing-store flag 8); 1 removes it (its old bounds are dirtied as kind 2, then it is removed from the grid and its entry cleared); 2 moves it (the old and new boxes are dirtied separately, or as their union); 3 and 4 dirty with kinds 0 and 3; 5 updates object flags and the backing store, dirtying when the backing-store flag changes.
    /// Dirty rectangles are only added when no full view update is pending and the backing store is on. Each model is released and the queue empties.
    pub fn process_model_change_queue(&self) {
        if self.st.rd(|s| s.processing_model_changes) {
            return;
        }
        // This exists only in Avenue. Live play classifies each change against the retained static
        // scenes (dynamic models and
        // changes outside a slot's region leave it valid; a zoom swap's changes count for its own
        // slot alone); the
        // deterministic mode keeps the blanket mark (it never replays a retained scene).
        let live = !framework::clock::deterministic();
        if !live && !self.model_change_queue.borrow().is_empty() {
            self.port_mark_static_dirty();
        }
        let mut l88 = empty_bounds();
        let dirty = !self.full_view_update.get() && with_driver_statics(|s| s.backing_store_enabled);
        self.st.borrow_mut().processing_model_changes = true;
        let mut i = 0;
        loop {
            let (model, change, old) = {
                let q = self.model_change_queue.borrow();
                if i >= q.len() {
                    break;
                }
                (q[i].model.clone(), q[i].change.trunc::<i8>(), q[i].old_bounds)
            };
            i += 1;
            let Some(m) = model else { continue };
            // SAFETY: the custom data of an inserted model is its GridElement3D.
            if let Some(elem) = GridElement3DData::of_model(m.as_ref()) {
                let old_flags = elem.fa();
                let new_flags = old_flags & 0xffef;
                elem.set_fa(new_flags);
                let swap = if live { self.port_swap_tag(&m) } else { None };
                if live {
                    self.port_static_change_hit(&*m, change, old_flags, &old, swap);
                }
                // This exists only in Avenue, during live play. A swap whose resident scene is
                // already on screen
                // (`PortStaticSlotState::swap_pending`) dirties no pixel: no dirty rectangle.
                let dirty = dirty && !self.port_swap_pending(swap);
                match change {
                    3 | 4 => {
                        if dirty {
                            let k = i32::from(change != 3) * 3;
                            m.get_world_bounds(&mut l88);
                            self.dirty_box(k, &bbox_min(&l88), &bbox_max(&l88), &m, 0);
                        }
                    }
                    0 => {
                        elem.set_fa(new_flags | 8);
                        if dirty {
                            let k = i32::from(old_flags >> 9 & 1);
                            m.get_world_bounds(&mut l88);
                            self.dirty_box(k, &bbox_min(&l88), &bbox_max(&l88), &m, 0);
                        }
                    }
                    1 => {
                        elem.set_fa(old_flags & 0xffe7);
                        if dirty {
                            self.dirty_box(2, &bbox_min(&old), &bbox_max(&old), &m, 0);
                        }
                        let taken = self.model_change_queue.borrow_mut()[i - 1].model.take();
                        Render3DInterface::remove_model(self, taken.as_ref());
                        self.model_change_queue.borrow_mut()[i - 1].model = taken;
                    }
                    2 => {
                        if self.move_grid_element(&elem, &*m) {
                            m.get_world_bounds(&mut l88);
                            if dirty {
                                let k = i32::from(elem.fa() >> 9 & 1);
                                let (rect, union_bounds, new_box) = (old.min.x, old.min.y, old.min.z);
                                let (k3, was_backing, dirty_k) = (old.max.x, old.max.y, old.max.z);
                                let (k4, now_backing, bounds_k) = (l88.min.x, l88.min.y, l88.min.z);
                                let (other_bounds, old_box, k2) = (l88.max.x, l88.max.y, l88.max.z);
                                if apart(rect, other_bounds)
                                    || apart(union_bounds, old_box)
                                    || apart(new_box, k2)
                                    || apart(k3, k4)
                                    || apart(was_backing, now_backing)
                                    || apart(dirty_k, bounds_k)
                                {
                                    self.dirty_box(k, &bbox_min(&old), &bbox_max(&old), &m, 0);
                                } else if !(rect > k3) {
                                    if k4 > other_bounds {
                                        l88 = old;
                                    } else {
                                        l88.max.x = if other_bounds > k3 { other_bounds } else { k3 };
                                        l88.min.x = if k4 < rect { k4 } else { rect };
                                        l88.max.y = if old_box > was_backing { old_box } else { was_backing };
                                        l88.min.y = if now_backing < union_bounds { now_backing } else { union_bounds };
                                        l88.max.z = if k2 > dirty_k { k2 } else { dirty_k };
                                        l88.min.z = if bounds_k < new_box { bounds_k } else { new_box };
                                    }
                                }
                                self.dirty_box(k, &bbox_min(&l88), &bbox_max(&l88), &m, 0);
                            }
                        }
                    }
                    5 => {
                        let mut fa = elem.fa();
                        Self::update_grid_element_object_flags(&*m, &mut fa);
                        elem.set_fa(fa);
                        let is_backing = fa;
                        let flag_bit = self.model_should_go_into_backing_store(is_backing);
                        let cleared = if flag_bit { is_backing | 8 } else { is_backing & 0xfff7 };
                        elem.set_fa(cleared);
                        if live && (is_backing & 8) != (cleared & 8) {
                            self.port_static_record_model(&*m, swap, false);
                        }
                        if dirty {
                            if is_backing & 8 == 0 && cleared & 8 != 0 {
                                let k = i32::from(cleared >> 9 & 1);
                                m.get_world_bounds(&mut l88);
                                self.dirty_box(k, &bbox_min(&l88), &bbox_max(&l88), &m, 8);
                            } else if cleared & 8 == 0 && is_backing & 8 != 0 {
                                self.quad_grid
                                    .borrow_mut()
                                    .as_mut()
                                    .expect("cSC43DRender +0x188 is null")
                                    .set_quadrant_flags_for_element(&elem.base, 1);
                                m.get_world_bounds(&mut l88);
                                self.dirty_box(2, &bbox_min(&l88), &bbox_max(&l88), &m, 0);
                            }
                        }
                    }
                    _ => {}
                }
            }
            // Release (slot 2): the queue's reference.
            let released = self.model_change_queue.borrow_mut().get_mut(i - 1).and_then(|e| e.model.take());
            drop(released);
        }
        self.model_change_queue.borrow_mut().clear();
        self.st.borrow_mut().port_swap_queued.clear();
        self.st.borrow_mut().port_visible_model_changes = 0;
        self.st.borrow_mut().processing_model_changes = false;
        if live {
            self.port_flush_static_hits();
        }
    }

    /// Rebuilds the quad grid after a zoom or rotation change, if there are elements in it. Every element is placed again by its model's world bounds for the new view (the camera pitch differs between zooms, so a zoom alone moves elements), in the order the old grid lists them (x, then y, then list order).
    /// If adding an element fails, it is retried on quadrants (0, 0) through (1, 1); a second failure clears the custom data.
    pub fn rebuild_quad_grid(&self, old_zoom: i32, old_rotation: i32, new_zoom: i32, new_rotation: i32) {
        if new_zoom == old_zoom && new_rotation == old_rotation {
            return;
        }
        self.place_quad_grid(new_rotation);
    }

    /// This exists only in Avenue: lays the quad grid and the container offsets out for a city of `size_x` x
    /// `size_z` metres (see [`city_map_scale_factor`]). A city larger than the original's would otherwise project
    /// past the grid's side: its models were squeezed onto the grid's edge, and the views over the rest of the city
    /// found none of them to draw. The elements already in the grid are placed again. The next original city puts
    /// the factor back to 1; an original city after an original city leaves the renderer exactly as the original.
    pub fn fit_map_scale_to_city(&self, size_x: f32, size_z: f32) {
        let want = city_map_scale_factor(size_x, size_z);
        let (current, scaled, initialized) = self.st.rd(|s| (s.map_scale_factor, s.port_city_scaled, s.initialized));
        if want == current || (want == 1 && !scaled) {
            return;
        }
        {
            let mut st = self.st.borrow_mut();
            st.map_scale_factor = want;
            st.port_city_scaled = want > 1;
            let scale = want.to_f32_lossy();
            st.container_offset_x = FV_TO_CX_BASE.map(|o| scale * o);
            st.container_offset_y = FV_TO_CY_BASE.map(|o| scale * o);
        }
        if !initialized {
            return;
        }
        let empty = self.quad_grid.borrow().as_ref().is_none_or(|g| g.element_count == 0);
        if empty {
            let grid = self.create_quad_grid();
            *self.quad_grid.borrow_mut() = Some(grid);
        } else {
            self.place_quad_grid(self.vu().rotation());
        }
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
    }

    /// Places every element of the grid again for the current pitch and `rotation`.
    fn place_quad_grid(&self, rotation: i32) {
        self.port_note_grid_pitch();
        let elements = {
            let mut g = self.quad_grid.borrow_mut();
            let Some(g) = g.as_mut() else { return };
            let n = g.element_count;
            if n == 0 {
                return;
            }
            let mut v = vec![None; n.max(0).wrap::<usize>()];
            let mut count = n;
            g.get_all_elements(&mut v, &mut count);
            v.truncate(count.max(0).wrap::<usize>());
            v
        };
        let mut grid = self.emptied_quad_grid();
        for e in elements.into_iter().flatten() {
            let model = e
                .as_3d_grid_element()
                .expect("SC4QuadGrid element is not a SC43DGridElement")
                .model()
                .expect("SC43DGridElement +0x20 is null");
            let mut world = empty_bounds();
            model.get_world_bounds(&mut world);
            let rect = rect_f(self.world_to_container_rect(&bbox_min(&world), &bbox_max(&world), rotation));
            let base = e.grid_element();
            grid.set_grid_rect_for_element(&rect, base);
            let add_flags = grid_add_flags(base.flags());
            if !grid.add_element(&e, add_flags) {
                base.x1.set(0);
                base.y1.set(0);
                base.x2.set(1);
                base.y2.set(1);
                if !grid.add_element(&e, add_flags) {
                    model.set_custom_data(std::ptr::null_mut());
                }
            }
        }
        *self.quad_grid.borrow_mut() = Some(grid);
    }

    /// Takes the quad grid out and empties it, keeping its quadrant storage: a rebuild then
    /// allocates neither the quadrants nor the elements again. A grid of another size is replaced.
    fn emptied_quad_grid(&self) -> ::av_lib::quad_grid::QuadGrid {
        let scale = self.st.rd(|s| s.map_scale_factor).to_f32_lossy();
        let old = self.quad_grid.borrow_mut().take();
        match old {
            Some(mut g) if g.width == 8192.0f32 * scale && g.quadrant_size == scale * 32.0f32 => {
                self.st.borrow_mut().quad_grid_width = g.width;
                g.remove_all_elements();
                g.element_count = 0;
                for q in g.quadrants.iter_mut().flatten() {
                    q.flags = 0;
                }
                g
            }
            _ => self.create_quad_grid(),
        }
    }

    /// Re-evaluates the backing-store flag (8) for every element by asking whether each model should go into the backing store, with the flag set. Then re-evaluates the quadrant flag (1) on every quadrant.
    pub fn reevaluate_backing_store_object_flags(&self) {
        if self.quad_grid.borrow().is_none() {
            return;
        }
        // The zoom and the limits are the same for every element: read once.
        let groups = self.backing_store_zoom_groups();
        let mut g = self.quad_grid.borrow_mut();
        let g = g.as_mut().expect("cSC43DRender +0x188 is null");
        for (x, col) in (0i32..).zip(g.quadrants.iter_mut()) {
            for (y, q) in (0i32..).zip(col.iter_mut()) {
                for e in q.elements() {
                    let ge = e.grid_element();
                    // Once per element: at the first quadrant that lists it.
                    if x != ge.x1.get().max(0) || y != ge.y1.get().max(0) {
                        continue;
                    }
                    let flags = ge.flags();
                    let keep = Self::backing_store_candidate(flags) && Self::backing_store_groups_match(flags, groups);
                    ge.set_flags(if keep { flags | 8 } else { flags & 0xfff7 });
                }
                q.flags |= 1;
            }
        }
    }

    /// Handles a new view rotation. The model changes are applied first, then a full redraw is flagged and a secondary flag cleared. The zoom and rotation are passed to the draw context, the grid is rebuilt, and the draw frustum is updated. Two counters are cleared and one is incremented, and the dirty queue is cleared.
    pub fn do_view_rotation_change2(&self, old_zoom: i32, old_rotation: i32, new_zoom: i32, new_rotation: i32) {
        if old_rotation == new_rotation {
            return;
        }
        // This exists only in Avenue. Other-facing models and a new quad grid, but the city is
        // unchanged: every rotation keeps
        // its own retained scene slot ([`port_static_slot_key`]), none is dropped.
        self.port_static_view_changed(port_static_slot_key(self.port_camera_mode(), new_zoom, new_rotation));
        if !self.model_change_queue.borrow().is_empty() {
            self.process_model_change_queue();
        }
        self.full_view_update.set(true);
        self.backing_store_valid.set(false);
        self.dc().set_zoom_and_rotation_fields(new_zoom, new_rotation);
        self.rebuild_quad_grid(old_zoom, old_rotation, new_zoom, new_rotation);
        let r = self.st.rd(|s| s.viewport_rect);
        self.vu().build_draw_frustum_data_from_viewport_rect(&[r[0], r[1]], &[r[2], r[3]]);
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
        self.st.borrow_mut().dirty_frame_counter = self.st.rd(|s| s.dirty_frame_counter).wrapping_add(1);
        self.clear_dirty_rectangle_queue();
    }

    /// Handles a new zoom, as for a rotation change, with two differences: the backing store is enabled only when the zoom limit exceeds the zoom (set before the rebuild), and backing-store flags are re-evaluated after the frustum update.
    pub fn do_view_zoom_change3(&self, old_zoom: i32, old_rotation: i32, new_zoom: i32, new_rotation: i32) {
        if old_zoom == new_zoom {
            return;
        }
        // This exists only in Avenue. Other zoom models and a new quad grid, but the city is
        // unchanged: every zoom keeps its
        // own retained scene slot ([`port_static_slot_key`]), none is dropped.
        self.port_static_view_changed(port_static_slot_key(self.port_camera_mode(), new_zoom, new_rotation));
        if !self.model_change_queue.borrow().is_empty() {
            self.process_model_change_queue();
        }
        let (limit, limits) = self
            .options
            .borrow()
            .as_ref()
            .map(|o| (o.backing_store_max_zoom(), o.backing_store_zoom_limits()))
            .expect("cSC43DRender +0x88 is null");
        Render3DInterface::set_backing_store_enabled(self, limit > new_zoom);
        self.full_view_update.set(true);
        self.backing_store_valid.set(false);
        self.dc().set_zoom_and_rotation_fields(new_zoom, new_rotation);
        // This exists only in Avenue, for speed in live play: at the same rotation the grid keeps
        // its placement (a replayed scene needs none; queries adjust to it and a CPU static draw
        // places it again), and the backing-store flags are walked only when the zooms' groups
        // differ.
        let live = !framework::clock::deterministic();
        if !(live && old_rotation == new_rotation && self.st.rd(|s| s.port_grid_pitch).is_some()) {
            self.rebuild_quad_grid(old_zoom, old_rotation, new_zoom, new_rotation);
        }
        let r = self.st.rd(|s| s.viewport_rect);
        self.vu().build_draw_frustum_data_from_viewport_rect(&[r[0], r[1]], &[r[2], r[3]]);
        if live && limits.map(|l| old_zoom < l) == limits.map(|l| new_zoom < l) {
            // The dynamic view looks at every quadrant again, as after a walk.
            if let Some(g) = self.quad_grid.borrow_mut().as_mut() {
                g.quadrants.iter_mut().flatten().for_each(|q| q.flags |= 1);
            }
        } else {
            self.reevaluate_backing_store_object_flags();
        }
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
        self.st.borrow_mut().dirty_frame_counter = self.st.rd(|s| s.dirty_frame_counter).wrapping_add(1);
        self.clear_dirty_rectangle_queue();
    }
}

impl Object for Render3D {
    // Interface lookup: 0x681bd529, interface 1 and the class CLSID resolve to this object; 0x452294aa resolves to the message target and 0xe4fda3d4 to the serializable.
    // Adds a reference. Release drops one; when the count is already at its last reference it shuts down and deletes the object, which is the final Rc drop.
    framework::interfaces! { Render3D [ref_count => Render3DInterface::shutdown] {
        dyn Render3DInterface,
        dyn Object,
        id CLSID_3_D_RENDER => |o| framework::answer!(dyn Render3DInterface, o.clone()),
        dyn framework::message2::MessageTarget2Interface,
        dyn Serializable,
    } }
}

// ----------------------------------------------------------------------------------------------
// M-avenue-01: the Render3DInterface slots that were left to other fichas.
// ----------------------------------------------------------------------------------------------

/// Pointer identity of two models (the original compares the ModelInstanceInterface*).
fn same_model(a: &Rc<dyn ModelInstanceInterface>, b: &Rc<dyn ModelInstanceInterface>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

impl Render3D {
    /// Returns the view utilities as the concrete `ViewUtilities`, held in a
    /// `RefCell<ViewUtilities>`.
    fn vu_concrete(&self) -> Rc<crate::view_utilities::ViewUtilitiesCell> {
        self.view_utilities_obj.borrow().clone().expect("cSC43DRender::viewUtilities is null")
    }

    /// The camera control (`camera_control`). The original calls through it unchecked.
    fn cc(&self) -> Rc<dyn RenderCameraControl> {
        self.camera_control.borrow().clone().expect("cSC43DRender::cameraControl is null")
    }

    /// The `push_back` of a `ModelChangeQueueItem` shared by `InsertModel`, `RemoveModel`, `MoveModel` and
    /// `ChangeModel`: the model `AddRef`'d (the Rc), flag 0x10 on the element, and a full view
    /// update (reason 4) when the queue reaches 11200 bytes (200 items of 56 B).
    fn queue_model_change(
        &self,
        ge: &GridElement3DData,
        model: &Rc<dyn ModelInstanceInterface>,
        change: i32,
        old_bounds: BoundingBox,
    ) {
        ge.set_fa(ge.fa() | 0x10);
        let n = {
            let mut q = self.model_change_queue.borrow_mut();
            q.push(ModelChangeQueueItem { model: Some(model.clone()), change, old_bounds });
            q.len()
        };
        let live = !framework::clock::deterministic();
        // This exists only in Avenue, during live play. A change made inside a zoom model swap is
        // classified as one by
        // `process_model_change_queue`; while its slot's swap is pending it reaches no pixel.
        let swap = if live { self.st.rd(|s| s.port_zoom_model_swap) } else { None };
        if let Some(key) = swap {
            self.st.borrow_mut().port_swap_queued.insert(Rc::as_ptr(model).cast::<u8>() as usize, key);
        }
        let on_screen = live
            && !self.port_swap_pending(swap)
            && self.port_model_change_on_screen(ge, &**model, change, &old_bounds);
        self.port_note_model_change(n, live, on_screen);
    }

    /// In deterministic mode (live false), reason 4 is requested when the queue reaches 200 items.
    /// In live play, only changes whose box reaches the viewport (`on_screen`) count, and the 200th such change since the
    /// last process, clear or full update triggers it.
    /// Unlike the original game, off-screen cells loaded in the background after a zoom filled the queue to 200 and forced
    /// 20 consecutive full redraws (25-67 ms each) that changed no visible pixel (measured with `AVENUE_FRAME_LOG=1`,
    /// 128x128 city, 1600x1200 Retina 2x). An off-screen change only ever queues a rectangle that [`add_dirty_rectangle`] drops.
    pub fn port_note_model_change(&self, n: usize, live: bool, on_screen: bool) {
        if !live {
            if n == 200 {
                self.do_full_view_update(4);
            }
            return;
        }
        if !on_screen {
            return;
        }
        let c = self.st.rd(|s| s.port_visible_model_changes).saturating_add(1);
        self.st.borrow_mut().port_visible_model_changes = c;
        if c == 200 {
            // Redraw, but keep the resident scenes: `process_model_change_queue` classifies every
            // one of these changes against each scene (streamed zoom models and a few edits are
            // minor, many edits in a scene's region major), so nothing is blanket-invalidated.
            self.port_camera_full_view_update(|| self.do_full_view_update(4));
        }
    }

    /// This exists only in Avenue, during live play. Whether a queued model change can dirty the
    /// viewport: its old bounds
    /// (remove, move), else the grid element's bounds, else the model's world bounds, projected as
    /// `dirty_box` does and
    /// tested against [`add_dirty_rectangle`]'s viewport check; a move also tests the model's new
    /// bounds. Without view
    /// utilities or a viewport: on screen (as the original counts it).
    fn port_model_change_on_screen(
        &self,
        ge: &GridElement3DData,
        model: &dyn ModelInstanceInterface,
        change: i32,
        old_bounds: &BoundingBox,
    ) -> bool {
        let (w, h) = (self.st.rd(|s| s.viewport_width), self.st.rd(|s| s.viewport_height));
        let Some(vu) = self.view_utilities.borrow().clone() else { return true };
        if w <= 0 || h <= 0 {
            return true;
        }
        let is_empty = |b: &BoundingBox| b.min.x > b.max.x || b.min.y > b.max.y || b.min.z > b.max.z;
        let visible = |b: &BoundingBox| {
            // Rotation outside 0..3 writes nothing: the whole viewport, i.e. on screen.
            let (mut lo, mut hi) = ([0i32; 2], [w, h]);
            vu.project_bounding_box_to_viewport_rectangle(&bbox_min(b), &bbox_max(b), &mut lo, &mut hi);
            port_rect_in_viewport(lo, hi, w, h)
        };
        let mut b = *old_bounds;
        if is_empty(&b) {
            b = ge.bounds.get();
        }
        if is_empty(&b) || change == 2 {
            let mut wb = empty_bounds();
            model.get_world_bounds(&mut wb);
            if !is_empty(&wb) && visible(&wb) {
                return true;
            }
            if is_empty(&b) {
                return is_empty(&wb);
            }
        }
        visible(&b)
    }

    /// Sets the graphics driver, setting the static driver first. With a buffer region extension, the partial-region-write capability is taken from the driver, and the flag is that capability combined with the render properties' setting (negated). With a camera, the driver's video mode info is queried (result unused) and the depth size is set to 65536.0.
    pub fn set_g_driver_impl(&self, drv: Option<&Rc<dyn GDriverInterface>>) {
        Self::static_set_g_driver(drv);
        if let Some(ext) = with_driver_statics(|s| s.buffer_region_extension.clone()) {
            let has_partial = ext.can_do_partial_region_writes();
            self.st.borrow_mut().backing_store_usable = has_partial;
            let backing_flag = if has_partial {
                let o = self.options.borrow().clone().expect("SL::spRenderProperties is null");
                !o.f7d0()
            } else {
                false
            };
            self.partial_backing_store_allowed.set(backing_flag);
        }
        let Some(cam) = self.camera.borrow().clone() else { return };
        let _ = g_driver().get_current_video_mode_info();
        cam.set_depth_size(65536.0);
    }

    /// Sets the camera control. If it is the same one, nothing happens. Otherwise the new one is referenced, the old one released, and the new one kept. When a camera is set, [`ViewUtilities`] updates the camera position.
    pub fn set_camera_control_impl(&self, cc: Option<&Rc<CameraControlImpl>>) {
        let same = match (&*self.camera_control_obj.borrow(), cc) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        *self.camera_control_obj.borrow_mut() = cc.cloned();
        let Some(c) = cc else {
            *self.camera_control.borrow_mut() = None;
            return;
        };
        let concrete =
            camera_control_from_any(c).expect("cSC4CameraControl is not crate::camera_control::SC4CameraControl");
        *self.camera_control.borrow_mut() = Some(concrete.clone() as Rc<dyn RenderCameraControl>);
        let vu = self.vu_concrete();
        vu.borrow_mut().update_camera_position(&*concrete);
    }

    /// Reports whether a model is in the grid. Without a grid element it is false; if it is not queued it is true; if a removal of it is queued it is false. Otherwise it is true, after processing the change queue first when 9 or more changes are queued.
    pub fn is_model_inserted_impl(&self, model: &Rc<dyn ModelInstanceInterface>) -> bool {
        // SAFETY: the custom data of an inserted model is its GridElement3D.
        let Some(ge) = GridElement3DData::of_model(model.as_ref()) else {
            return false;
        };
        if ge.fa() & 0x10 == 0 {
            return true;
        }
        let n = {
            let q = self.model_change_queue.borrow();
            if q.iter().any(|it| it.model.as_ref().is_some_and(|m| same_model(m, model)) && it.change == 1) {
                return false;
            }
            q.len()
        };
        if n >= 9 {
            self.process_model_change_queue();
        }
        true
    }

    /// Inserts a model into the grid. A null model gives false. A model that already has a grid element gives false, unless it is queued and in the queue; then the queue is processed and a new element is made.
    /// The new element (refcount 1, bounds (1,1,1)-(0,0,0)) becomes the custom data, takes the world bounds and its container rectangle at the view rotation, and the model. Its flags are set to 0 and then the object flags are updated. It is added to the grid with flags 1; if that fails the custom data is cleared.
    /// On success the model is referenced, flag 4 is set, and a change 0 is queued when it goes into the backing store. The result is the add result.
    pub fn insert_model_impl(&self, model_instance: Option<&Rc<dyn ModelInstanceInterface>>) -> bool {
        let Some(model) = model_instance else { return false };
        if !model.get_custom_data().is_null() {
            // SAFETY: the custom data of an inserted model is its GridElement3D.
            let ge = GridElement3DData::of_model(model.as_ref());
            let Some(ge) = ge else { return false };
            if ge.fa() & 0x10 == 0 {
                return false;
            }
            let queued = self
                .model_change_queue
                .borrow()
                .iter()
                .any(|it| it.model.as_ref().is_some_and(|m| same_model(m, model)));
            if !queued {
                return false;
            }
            self.process_model_change_queue();
        }
        let new_elem = Rc::new(GridElement3DData {
            base: ::av_lib::quad_grid::GridElementBase::default(),
            model: RefCell::new(None),
            bounds: Cell::new(empty_bounds()),
        });
        new_elem.base.ref_count.set(1);
        model.set_custom_data(Rc::as_ptr(&new_elem) as *mut std::ffi::c_void);
        let mut b = new_elem.bounds.get();
        model.get_world_bounds(&mut b);
        new_elem.bounds.set(b);
        // The first element of an empty grid sets the pitch the grid is placed for.
        if self.quad_grid.borrow().as_ref().is_some_and(|g| g.element_count == 0) {
            self.port_note_grid_pitch();
        }
        let rect = rect_f(self.world_to_container_rect(&bbox_min(&b), &bbox_max(&b), self.vu().rotation()));
        self.quad_grid
            .borrow()
            .as_ref()
            .expect("cSC43DRender +0x188 is null")
            .set_grid_rect_for_element(&rect, &new_elem.base);
        *new_elem.model.borrow_mut() = Some(model.clone());
        let mut fa = 0u16;
        Self::update_grid_element_object_flags(&**model, &mut fa);
        new_elem.set_fa(fa);
        let er: ::av_lib::quad_grid::GridElementRef = new_elem.clone();
        let added = self.quad_grid.borrow_mut().as_mut().expect("cSC43DRender +0x188 is null").add_element(&er, 1);
        if added {
            new_elem.set_fa(new_elem.fa() | 4);
            if self.model_should_go_into_backing_store(new_elem.fa()) {
                if self.port_full_view_bypass() {
                    self.port_insert_bypass(&new_elem, &**model);
                } else {
                    self.queue_model_change(&new_elem, model, 0, empty_bounds());
                }
            }
        } else {
            model.set_custom_data(std::ptr::null_mut());
        }
        new_elem.base.ref_count.set(new_elem.base.ref_count.get().wrapping_sub(1));
        added
    }

    /// Removes a model from the grid. Without a grid element it returns false.
    /// Outside the backing store (flag 8): if queued, the queue is processed first; then the element is removed from the grid (which releases the model) and the custom data cleared. The result is the removal's.
    /// In the backing store: if queued, the queue is processed first (false if that removed the element). Then a change 1 is queued with the element's bounds, and the result is true.
    pub fn remove_model_impl(&self, model_instance: Option<&Rc<dyn ModelInstanceInterface>>) -> bool {
        let model = model_instance.expect("cSC43DRender::RemoveModel: the original calls through null");
        // SAFETY: the custom data of an inserted model is its GridElement3D.
        let Some(mut ge) = GridElement3DData::of_model(model.as_ref()) else {
            return false;
        };
        if ge.fa() & 8 == 0 {
            if ge.fa() & 0x10 != 0 {
                self.process_model_change_queue();
            }
            let er: ::av_lib::quad_grid::GridElementRef = ge.clone();
            let r = self.quad_grid.borrow_mut().as_mut().expect("cSC43DRender +0x188 is null").remove_element(&er);
            // Release of the model when removed: the grid's reference goes with the element.
            model.set_custom_data(std::ptr::null_mut());
            return r;
        }
        if ge.fa() & 0x10 == 0 && self.port_full_view_bypass() {
            return self.port_remove_bypass(&ge, &**model);
        }
        if ge.fa() & 0x10 != 0 {
            self.process_model_change_queue();
            // SAFETY: as above.
            match GridElement3DData::of_model(model.as_ref()) {
                Some(g) => ge = g,
                None => return false,
            }
        }
        let b = ge.bounds.get();
        self.queue_model_change(&ge, model, 1, b);
        true
    }

    /// This exists only in Avenue, for speed in live play: during a full view update, a zoom or rotation commit swaps tens
    /// of thousands of models, so insert and remove apply change 0 or 1 at once instead of queueing it. The queue would
    /// apply it at the next draw's processing, which runs before that draw clears the full view update. Its dirty
    /// rectangles would be skipped (dirty false), so only the flags and the grid change. The immediate path reaches the same
    /// state without the queue item, the Rc clone and the second removal. The deterministic mode keeps the queue.
    fn port_full_view_bypass(&self) -> bool {
        self.full_view_update.get() && !self.st.rd(|s| s.processing_model_changes) && !framework::clock::deterministic()
    }

    /// This exists only in Avenue: change 0 of `process_model_change_queue` (flag 0x10 off, flag 8
    /// on) applied at once
    /// ([`Self::port_full_view_bypass`]).
    fn port_insert_bypass(&self, ge: &GridElement3DData, model: &dyn ModelInstanceInterface) {
        ge.set_fa((ge.fa() & 0xffef) | 8);
        self.port_static_record_model(model, self.st.rd(|s| s.port_zoom_model_swap), true);
    }

    /// This exists only in Avenue: change 1 of `process_model_change_queue` (flags 8 and 0x10 off,
    /// then `RemoveModel` of a
    /// model out of the backing store: removing it from the quad grid (`quad_grid`) and clearing
    /// the custom data) applied
    /// at once ([`Self::port_full_view_bypass`]). The result is `RemoveElement`'s.
    fn port_remove_bypass(&self, ge: &Rc<GridElement3DData>, model: &dyn ModelInstanceInterface) -> bool {
        self.port_static_record(&[ge.bounds.get()], self.st.rd(|s| s.port_zoom_model_swap), true);
        ge.set_fa(ge.fa() & 0xffe7);
        let er: ::av_lib::quad_grid::GridElementRef = ge.clone();
        let r = self.quad_grid.borrow_mut().as_mut().expect("cSC43DRender +0x188 is null").remove_element(&er);
        model.set_custom_data(std::ptr::null_mut());
        r
    }

    /// Moves a model. Without a grid element it is inserted. Outside the backing store (flag 8) the grid element is moved; otherwise a change 2 is queued with the element's bounds. Always returns true.
    pub fn move_model_impl(&self, model_instance: Option<&Rc<dyn ModelInstanceInterface>>) -> bool {
        let model = model_instance.expect("cSC43DRender::MoveModel: the original calls through null");
        // SAFETY: the custom data of an inserted model is its GridElement3D.
        match GridElement3DData::of_model(model.as_ref()) {
            None => {
                Render3DInterface::insert_model(self, Some(model));
            }
            Some(ge) => {
                if ge.fa() & 8 == 0 {
                    self.move_grid_element(&ge, &**model);
                } else {
                    let b = ge.bounds.get();
                    self.queue_model_change(&ge, model, 2, b);
                }
            }
        }
        true
    }

    /// Applies a change to a model. Change 4 is a move. Without a grid element it returns false. Change 1 reads the 0x80 flag from byte 1 of the draw attributes and sets quadrant flags for element 1 when it is set.
    /// Change 5 is always applied; other changes only in the backing store (flag 8), queuing the kind `0x05050403 >> ((c - 2) * 8)` (5 when c - 2 >= 4 unsigned) with bounds (1,1,1)-(0,0,0). Returns true.
    pub fn change_model_impl(&self, model_instance: Option<&Rc<dyn ModelInstanceInterface>>, change: i32) -> bool {
        if change == 4 {
            return Render3DInterface::move_model(self, model_instance);
        }
        let model = model_instance.expect("cSC43DRender::ChangeModel: the original calls through null");
        // SAFETY: the custom data of an inserted model is its GridElement3D.
        let Some(ge) = GridElement3DData::of_model(model.as_ref()) else {
            return false;
        };
        if change == 1 {
            let attrs = model.get_draw_attributes();
            if (attrs[0] >> 8).trailing_zeros() >= 8 {
                ge.set_fa(ge.fa() & 0xff7f);
            } else {
                ge.set_fa(ge.fa() | 0x80);
                self.quad_grid
                    .borrow_mut()
                    .as_mut()
                    .expect("cSC43DRender +0x188 is null")
                    .set_quadrant_flags_for_element(&ge.base, 1);
            }
            return true;
        }
        if change == 5 || ge.fa() & 8 != 0 {
            let shift = (change.cast_unsigned()).wrapping_sub(2);
            let kind = if shift >= 4 { 5 } else { ((0x0505_0403u32 >> (shift << 3)) & 0xff).cast_signed() };
            self.queue_model_change(&ge, model, kind, empty_bounds());
        }
        true
    }

    /// Adds a view object to the list for its kind: kind 0 to the first list, kind 2 to the second, kind 3 to the third and kind 5 to the fourth. Kinds 0 and 2 also clear a pending flag. Other kinds return false.
    pub fn add_view_object_impl(&self, obj: Option<&Rc<dyn ViewObject3DInterface>>, kind: i32, priority: u32) -> bool {
        let idx = match kind {
            0 => 2,
            2 => 3,
            3 => 0,
            5 => 1,
            _ => return false,
        };
        let obj = obj.expect("cSC43DRender::AddViewObject: the original stores null");
        Self::insert_into_view_object_list(&mut self.view_object_lists[idx].borrow_mut(), obj, priority);
        if kind == 0 || kind == 2 {
            self.backing_store_valid.set(false);
            // This exists only in Avenue: a static view object joins the retained scene.
            self.port_mark_static_dirty();
        }
        true
    }

    /// Removes a view object. The terrain view is released if it is this one, and the object is removed from the four lists. Removing from the last two lists clears the pending flag. Returns true when anything was removed.
    pub fn remove_view_object_impl(&self, obj: Option<&Rc<dyn ViewObject3DInterface>>) -> bool {
        let same_terrain = match (&*self.terrain_view.borrow(), obj) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        let was_terrain = if same_terrain {
            if obj.is_some() {
                *self.terrain_view.borrow_mut() = None;
            }
            true
        } else {
            false
        };
        let Some(o) = obj else {
            // RemoveFromViewObjectList never matches a null object.
            return was_terrain;
        };
        let from_list1 = Self::remove_from_view_object_list(&mut self.view_object_lists[1].borrow_mut(), o);
        let from_list0 = Self::remove_from_view_object_list(&mut self.view_object_lists[0].borrow_mut(), o);
        let from_list3 = Self::remove_from_view_object_list(&mut self.view_object_lists[3].borrow_mut(), o);
        let result = if from_list3 {
            self.backing_store_valid.set(false);
            true
        } else {
            from_list0 | was_terrain | from_list1
        };
        let from_list2 = Self::remove_from_view_object_list(&mut self.view_object_lists[2].borrow_mut(), o);
        if from_list3 || from_list2 {
            // A static view object left the retained scene.
            self.port_mark_static_dirty();
        }
        if !from_list2 {
            return result;
        }
        self.backing_store_valid.set(false);
        true
    }

    /// Returns to the render system: resets a field to zero, updates the camera position through the camera control with kind 5, and clears and sets the camera view again (1: 2D, 3: UI, 2: 3D). Then the default render state is set. Returns true.
    pub fn return_render_system_impl(&self) -> bool {
        self.st.borrow_mut().render_system_borrowed = false;
        self.cc().update_camera_position(5);
        let prev_view = self.st.rd(|s| s.camera_view);
        self.st.borrow_mut().camera_view = 0;
        match prev_view {
            1 => Render3DInterface::set_2d_camera_view(self),
            3 => Render3DInterface::set_ui_camera_view(self),
            2 => Render3DInterface::set_3d_camera_view(self),
            _ => {}
        }
        self.dc().set_default_render_state_unilaterally();
        true
    }

    /// The bounds test of the two `IsModelVisible`: the model's world bounds (slot 8, from
    /// (1,1,1)-(0,0,0)), then `ViewUtilities::IsBoundingBoxInViewFrustum` for kind 2,
    /// `IsBoundingBoxInDrawFrustum` otherwise.
    fn model_bounds_visible(&self, model: &dyn ModelInstanceInterface, kind: u32) -> bool {
        let mut b = empty_bounds();
        model.get_world_bounds(&mut b);
        let vu = self.vu_concrete();
        let vu = vu.borrow();
        if kind == 2 {
            vu.is_bounding_box_in_view_frustum(&bbox_min(&b), &bbox_max(&b))
        } else {
            vu.is_bounding_box_in_draw_frustum(&bbox_min(&b), &bbox_max(&b))
        }
    }

    /// Reports whether a model is visible for the given frustum type.
    pub fn is_model_visible_impl(&self, model: Option<&Rc<dyn ModelInstanceInterface>>, kind: u32) -> bool {
        let model = model.expect("cSC43DRender::IsModelVisible: the original calls through null");
        self.model_bounds_visible(&**model, kind)
    }

    /// The same check for a grid element, using the element's model.
    pub fn is_grid_element_visible_impl(&self, ge: &GridElement3D, kind: u32) -> bool {
        let model = ge.model().expect("SC43DGridElement +0x20 is null");
        self.model_bounds_visible(&*model, kind)
    }
}

/// The messages subscribed to at Init (in order) and dropped at Shutdown.
pub const RENDER_MESSAGES: [u32; 11] = [
    <msg::PostViewZoom as MessageId>::ID,
    <msg::ViewChanged as MessageId>::ID,
    <msg::ViewRotated as MessageId>::ID,
    <msg::TerrainRedisplayed as MessageId>::ID,
    <msg::PostViewRefresh as MessageId>::ID,
    <msg::CityPostInit as MessageId>::ID,
    <msg::EffectsParsed as MessageId>::ID,
    <msg::ExemplarChanged as MessageId>::ID,
    <msg::ViewChangeCamera as MessageId>::ID,
    <msg::FlushBufferCaches as MessageId>::ID,
    <msg::GdriverDeviceRestored as MessageId>::ID,
];
/// The order in which Shutdown removes the messages.
const RENDER_MESSAGES_SHUTDOWN: [u32; 11] = [
    <msg::GdriverDeviceRestored as MessageId>::ID,
    <msg::FlushBufferCaches as MessageId>::ID,
    <msg::PostViewZoom as MessageId>::ID,
    <msg::ViewChanged as MessageId>::ID,
    <msg::ViewRotated as MessageId>::ID,
    <msg::TerrainRedisplayed as MessageId>::ID,
    <msg::PostViewRefresh as MessageId>::ID,
    <msg::CityPostInit as MessageId>::ID,
    <msg::EffectsParsed as MessageId>::ID,
    <msg::ExemplarChanged as MessageId>::ID,
    <msg::ViewChangeCamera as MessageId>::ID,
];
/// Per-rotation fixed-view to container base offsets (X and Y), which Init scales by the map scale factor.
pub const FV_TO_CX_BASE: [f32; 4] = [3000.0, 1400.0, 5200.0, 6800.0];

/// The side, in metres, of the largest city the quad grid and the container offsets hold at map scale 1: the
/// original's large city.
pub const MAP_SCALE_CITY_SIDE: f32 = 4096.0;

/// This exists only in Avenue: the map scale factor a city of `size_x` x `size_z` metres needs. The quad grid and
/// the container offsets hold a city of up to [`MAP_SCALE_CITY_SIDE`] at scale 1 and scale linearly, so a larger
/// city takes the next whole factor; every original city keeps 1.
#[must_use]
pub fn city_map_scale_factor(size_x: f32, size_z: f32) -> i32 {
    let side = size_x.max(size_z);
    if side > MAP_SCALE_CITY_SIDE { (side / MAP_SCALE_CITY_SIDE).ceil().trunc_sat::<i32>().max(1) } else { 1 }
}
pub const FV_TO_CY_BASE: [f32; 4] = [4500.0, 6400.0, 7200.0, 5300.0];

/// Static shutdown callback, in the form the app's shutdown-callback registration takes.
fn static_shutdown_callback(_p: *mut std::ffi::c_void) -> bool {
    Render3D::static_shutdown()
}

impl Render3D {
    /// Runs once: registers the static shutdown callback with the app's services. Returns true.
    pub fn static_init_render() -> bool {
        if with_driver_statics(|s| std::mem::replace(&mut s.initialized, true)) {
            return true;
        }
        ctx().sc4().register_shutdown_callback_function(Some(static_shutdown_callback), std::ptr::null_mut());
        true
    }

    /// The renderer as a message target.
    fn target(&self) -> Option<framework::message2::TargetRef> {
        self.me.upgrade().map(|r| r as framework::message2::TargetRef)
    }

    pub fn init_impl(&self) -> bool {
        if self.st.rd(|s| s.initialized) {
            return true;
        }
        // The loader asks this renderer for resident zoom scenes.
        if let Some(me) = self.me.upgrade() {
            set_port_live_render(Some(&me));
        }
        self.st.borrow_mut().port_prebuild_pending = !framework::clock::deterministic();
        Self::static_init_render();
        let grid = self.create_quad_grid();
        *self.quad_grid.borrow_mut() = Some(grid);
        let scale = self.st.rd(|s| s.map_scale_factor).to_f32_lossy();
        let mut cx = [0.0f32; 4];
        let mut cy = [0.0f32; 4];
        for i in 0..4 {
            cx[i] = scale * FV_TO_CX_BASE[i];
            cy[i] = scale * FV_TO_CY_BASE[i];
        }
        self.st.borrow_mut().container_offset_x = cx;
        self.st.borrow_mut().container_offset_y = cy;
        // `options` holds the render properties. The new value is referenced and the old one
        // released.
        let props = ctx().try_render_properties();
        *self.render_properties.borrow_mut() = props.clone();
        *self.options.borrow_mut() = props.map(|p| Rc::new(RenderPropertiesOptions(p)) as Rc<dyn RenderOptions>);
        if let Some(ext) = with_driver_statics(|s| s.buffer_region_extension.clone()) {
            let usable = ext.can_do_partial_region_writes();
            self.st.borrow_mut().backing_store_usable = usable;
            let partial_allowed =
                usable && !self.options.borrow().as_ref().expect("SL::spRenderProperties is null").f7d0();
            self.partial_backing_store_allowed.set(partial_allowed);
        }
        if let (Some(ms2), Some(t)) = (ctx().try_ms2(), self.target()) {
            for m in RENDER_MESSAGES {
                ms2.add_notification(&t, m);
            }
        }
        if self.lighting_manager.borrow().is_none() {
            let lm = crate::lighting_manager::LightingManager::new();
            // AddRef of the new manager: the `Rc` stored below.
            *self.lighting_manager.borrow_mut() = Some(lm as Rc<dyn LightingManagerInterface>);
        }
        // The 2D camera in `camera_2d`: a new 3D camera, referenced, initialized, given the
        // viewport, set orthographic, and reset to identity, with its projection matrix stored in
        // the camera's projection storage.
        let (w, h) =
            (self.st.rd(|s| s.viewport_width).to_f32_lossy(), self.st.rd(|s| s.viewport_height).to_f32_lossy());
        let mut cam = ::av_scene3d::camera::Camera::new();
        cam.init();
        cam.set_viewport(w, h);
        cam.set_ortho(0.0, w, h, 0.0, 0.0, 32767.0);
        cam.make_identity();
        self.st.borrow_mut().ui_matrix = *cam.projection_matrix();
        let cam_any: Rc<std::cell::RefCell<Camera>> = Rc::new(RefCell::new(cam));
        *self.camera_2d.borrow_mut() = Some(camera_from_any(&cam_any));
        *self.camera_2d_obj.borrow_mut() = Some(cam_any);
        let vu = self.vu_concrete();
        {
            let mut v = vu.borrow_mut();
            v.render = self.me.upgrade().map(|r| r as Rc<dyn Render3DInterface>);
            // 1166016512 = 4096.0f.
            v.city_width = 4096.0;
            v.city_depth = 4096.0;
        }
        let cc = self.camera_control_obj.borrow().clone().and_then(|c| camera_control_from_any(&c));
        let cc = cc.expect("cSC43DRender +0xe0 (the camera control) is null");
        vu.borrow_mut().update_camera_position(&*cc);
        let r = self.st.rd(|s| s.viewport_rect);
        vu.borrow_mut().build_draw_frustum_data_from_viewport_rect(&[r[0], r[1]], &[r[2], r[3]]);
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
        let dc = self.draw_context_s3d();
        {
            let mut f4 = dc.view_params.get();
            f4[0] = 0;
            *dc.view_utilities.borrow_mut() =
                Some(vu.clone() as Rc<dyn av_iface::s3dlib::draw_context::DrawViewUtilities>);
            // The graphic-system field holds the UI's graphic-system face, taken from the graphic-system 2 interface kept alongside it. In the original both are faces of one object, so the field is present whenever the other is, and the tiled canvas update reads it without checking.
            // Unlike the original game, in this port the UI's graphic-system type is a different face of the same service (the Window face the region view uses, service ID 0xc416025c), so the field is that face when the second interface is set. The earlier query through the Rc answered the second-interface face and always returned None, which the region screen's 3D view turned into a panic on its first
            // paint.
            *dc.graphic_system.borrow_mut() = self
                .graphic_system
                .borrow()
                .as_ref()
                .and_then(|_| ctx().try_graphic_system_service().or_else(av_win::services::gs));
            *dc.driver.borrow_mut() = with_driver_statics(|s| s.g_driver.clone());
            *dc.renderer.borrow_mut() = self.me.upgrade().map(|r| r as Rc<dyn Render3DInterface>);
            *dc.render_properties.borrow_mut() = self.render_properties.borrow().clone();
            *dc.camera_control.borrow_mut() = self.camera_control_obj.borrow().clone();
            *dc.lighting_manager.borrow_mut() = self.lighting_manager.borrow().clone();
            *dc.terrain.borrow_mut() = None;
            *dc.terrain_view.borrow_mut() = None;
            f4[1] = self.st.rd(|s| s.viewport_width).cast_unsigned();
            f4[2] = self.st.rd(|s| s.viewport_height).cast_unsigned();
            let v = vu.borrow();
            f4[3] = v.zoom.cast_unsigned();
            f4[4] = v.zoom.cast_unsigned();
            f4[5] = v.rotation.cast_unsigned();
            dc.view_params.set(f4);
        }
        dc.init();
        self.read_properties();
        self.lighting_manager.borrow().clone().expect("cSC43DRender +0x178 is null").init();
        self.st.borrow_mut().max_dirty_area = 0x7fff_ffff;
        self.st.borrow_mut().value_320 = 40000;
        self.st.borrow_mut().initialized = true;
        true
    }

    pub fn shutdown_impl(&self) -> bool {
        if !self.st.rd(|s| s.initialized) {
            return true;
        }
        // A member the port does not have (no other reader), set to 0.
        self.clear_model_change_queue();
        // The city closes: its retained scenes go, and the loader no longer asks here.
        self.port_static_forget_all();
        self.st.borrow_mut().port_prebuild_pending = false;
        if port_live_render().is_some_and(|r| std::ptr::eq(Rc::as_ptr(&r), self)) {
            set_port_live_render(None);
        }
        let elements = {
            let mut g = self.quad_grid.borrow_mut();
            match g.as_mut() {
                None => None,
                Some(g) => {
                    let n = g.element_count;
                    let mut v = vec![None; n.max(0).wrap::<usize>()];
                    let mut count = n;
                    g.get_all_elements(&mut v, &mut count);
                    v.truncate(count.max(0).wrap::<usize>());
                    Some(v)
                }
            }
        };
        if let Some(elements) = elements {
            for e in elements.into_iter().flatten() {
                let ge = e.as_3d_grid_element().expect("SC4QuadGrid element is not a SC43DGridElement");
                // `model` is released, then cleared.
                // The model's release is the drop of the taken `Rc`.
                drop(ge.take_model());
            }
            self.quad_grid.borrow_mut().as_mut().expect("cSC43DRender +0x188 is null").remove_all_elements();
        }
        for list in &self.view_object_lists {
            Self::clear_view_object_list(&mut list.borrow_mut());
        }
        self.draw_context_s3d().shutdown();
        // The view utilities point back at this renderer: cut that link so the renderer can be freed.
        if let Some(vu) = self.view_utilities_obj.borrow().as_ref() {
            vu.borrow_mut().render = None;
        }
        // Per-thread render flags must not carry over to the next city.
        with_statics(|s| {
            s.port_zoom_load_batch = false;
            s.port_pan_frame = false;
        });
        if let (Some(ms2), Some(t)) = (ctx().try_ms2(), self.target()) {
            for m in RENDER_MESSAGES_SHUTDOWN {
                ms2.remove_notification(&t, m);
            }
        }
        if let Some(lm) = self.lighting_manager.borrow_mut().take() {
            lm.shutdown();
            // Release: the drop of `lm`.
        }
        // The background picture's Release is the drop of the taken `Rc`.
        drop(self.background_picture.borrow_mut().take());
        self.release_background_texture();
        if self.camera_obj.borrow_mut().take().is_some() {
            *self.camera.borrow_mut() = None;
        }
        if self.camera_control_obj.borrow_mut().take().is_some() {
            *self.camera_control.borrow_mut() = None;
        }
        self.graphic_system_info.borrow_mut().take();
        self.graphic_system.borrow_mut().take();
        self.terrain_view.borrow_mut().take();
        self.terrain.borrow_mut().take();
        if let Some(c) = self.camera_2d_obj.borrow_mut().take() {
            c.borrow_mut().shutdown();
            *self.camera_2d.borrow_mut() = None;
        }
        self.options.borrow_mut().take();
        self.render_properties.borrow_mut().take();
        self.quad_grid.borrow_mut().take();
        self.st.borrow_mut().initialized = false;
        true
    }

    /// The av_scene3d `DrawContext` (the concrete object the constructor made).
    fn draw_context_s3d(&self) -> Rc<::av_scene3d::draw_context::DrawContext> {
        self.draw_context_obj.borrow().clone().expect("cSC43DRender +0x180 (the SC4DrawContext) is null")
    }
}

impl framework::message2::MessageTarget2Interface for Render3D {
    /// Forwards messages to [`Render3D::do_message_impl`].
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl Render3D {
    /// Restores the backing store to the viewport. With no shake, the whole viewport is restored in place. Otherwise only the part that stays on screen after the shake offset is restored, moved by the offset: x = max(-sx, 0), dx = max(sx, 0), width = width - |sx|, and likewise for y. The arithmetic keeps `i32::MIN` as itself. Returns true.
    pub fn restore_backing_store_shaken(&self) -> bool {
        let [sx, sy] = self.st.rd(|s| s.shake_offset);
        if sx == 0 && sy == 0 {
            return self.restore_backing_store(
                0,
                0,
                self.st.rd(|s| s.viewport_width),
                self.st.rd(|s| s.viewport_height),
                0,
                0,
            );
        }
        let ax = sx.wrapping_neg();
        let wx = if ax >= 0 { ax } else { sx };
        let x = (sx >> 31) & ax;
        let dx = sx.max(0);
        let ay = sy.wrapping_neg();
        let wy = if ay >= 0 { ay } else { sy };
        let y = (sy >> 31) & ay;
        let dy = sy.max(0);
        self.restore_backing_store(
            x,
            y,
            self.st.rd(|s| s.viewport_width).wrapping_sub(wx),
            self.st.rd(|s| s.viewport_height).wrapping_sub(wy),
            dx,
            dy,
        );
        true
    }

    /// Draws the static view with the view object lists around it: phase 0, update the first object list, draw the static view, then phase 2, update the second object list.
    /// Whether a prebuild capture already passed its VRAM cap, so drawing the rest of the scene
    /// only feeds a capture the driver declines. Never true outside a live prebuild.
    fn port_prebuild_capture_doomed(&self) -> bool {
        self.st.rd(|s| s.port_prebuilding) && graphic::wgpu_driver::render::retained::capture_over_cap()
    }

    /// This exists only in Avenue: the `endless_horizon` mod's other cities of the region
    /// ([`crate::region_scene`]), captured into their own retained scenes and replayed in one batch
    /// before the city's own scene, so they cover the background grid where the region has land.
    /// Nothing happens while the region scene is off.
    fn port_replay_region_tiles(
        &self,
        dc: &dyn RenderDrawContext,
        drv: &dyn PortStaticSceneDriver,
        cell: &crate::view_utilities::ViewUtilitiesCell,
        view: &[f32; 16],
        proj: &[f32; 16],
    ) {
        if !crate::region_scene::enabled() || !crate::region_scene::is_open() {
            return;
        }
        let night = self.lighting_manager.borrow().as_ref().is_some_and(|lm| lm.is_night());
        let key = crate::region_scene::FrameKey { zoom: dc.zoom(), rotation: dc.port_rotation(), night };
        let mut host = crate::region_scene::LiveTileHost { driver: drv, dc, cell, view: *view, proj: *proj, key };
        crate::region_scene::draw_frame(key, &port_mul4(proj, view), &mut host);
        // The tiles were culled in their own frames: the city's frustum rectangles are worked out again.
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
    }

    /// This exists only in Avenue: in the city's water phase, the water of the `endless_horizon` mod's other cities
    /// drawn live, every frame, so it moves as the city's own does ([`crate::region_scene::draw_live_water`]).
    /// Nothing happens unless the region scene draws its water live.
    fn port_draw_region_water(&self, dc: &dyn RenderDrawContext) {
        if !crate::region_scene::live_water() || !crate::region_scene::is_open() {
            return;
        }
        let cell = self.view_utilities_obj.borrow().clone();
        let (Some(cell), Some((view, proj))) = (cell, self.port_camera_view_and_proj()) else { return };
        if crate::region_scene::draw_live_water(dc, &cell, &view, &proj) > 0 {
            // The tiles were culled in their own frames: the city's frustum rectangles are worked out again.
            self.view_frustum_rect_valid.set(0);
            self.draw_frustum_rect_valid.set(0);
        }
    }

    fn draw_static_with_objects(&self, dc: &dyn RenderDrawContext) {
        use crate::port_zoom_perf::{Bucket, span};
        dc.set_draw_phase(0);
        let perf = span(Bucket::Phase0);
        self.update_view_object_list(dc, 2);
        drop(perf);
        let perf = span(Bucket::StaticView);
        self.draw_static_view();
        drop(perf);
        if self.port_prebuild_capture_doomed() {
            return;
        }
        dc.set_draw_phase(2);
        let _perf = span(Bucket::Phase2);
        self.update_view_object_list(dc, 3);
    }

    /// This exists only in Avenue, for speed: the static view of a full redraw.
    /// Deterministic runs, a host without a [`PortStaticSceneDriver`] and a renderer without a city
    /// ([`Self::port_city_known`]: the region screen's, whose map is a list-2 view object that
    /// changes as the player drags it) draw it as the original
    /// ([`Self::draw_static_with_objects`]) on every redraw. Live
    /// play keeps one retained static scene per camera mode, zoom and rotation
    /// ([`port_static_slot_key`]): while the slot is clean and its captured region covers the
    /// region the frame needs ([`Self::port_static_needed_region`], within
    /// [`PORT_STATIC_REGION_EPSILON`]), the scene is replayed from VRAM with the new camera;
    /// otherwise it is captured again. A Free / Orthographic camera captures the visible region
    /// grown by [`port_static_capture_pad`] (culling against that region instead of the frustum, so
    /// the scene holds what other poses will see); Classic captures its frustum's ground rectangle.
    /// A minor change still replays while the camera moves and within
    /// [`PORT_STATIC_MINOR_COOLDOWN`] of the last capture, except in Classic with the backing store
    /// (its saved pixels would keep the stale scene). A refused replay (readback scope, a texture
    /// dropped) captures again (a pending zoom swap draws normally: its grid is half swapped); a
    /// refused capture (VRAM cap) draws normally until the slot is dirty again. A replay of a scene
    /// captured before a city edit is noted, and [`Self::port_refresh_replayed_edit`] has the
    /// settled view captured again. A large scene due for such a refresh is split into tiles
    /// instead ([`Self::port_split_step`]): from then on a change captures again only the parts it
    /// reached ([`Self::port_draw_split_scene`]). A Free / Orthographic view that left its scene
    /// takes the whole city when the VRAM budget holds it. The retained scenes are not drawn past
    /// the view cutoff ([`Self::port_view_cutoff`]); a moving port camera skips the frame's
    /// backing-store save ([`Self::port_skip_backing_store_save`]).
    fn port_draw_static(&self, dc: &dyn RenderDrawContext) {
        self.st.borrow_mut().port_static_camera_moved = false;
        let live = !framework::clock::deterministic();
        // Only a city's static view is retained.
        let drv = if live && self.port_city_known() { port_static_scene_driver() } else { None };
        let cell = self.view_utilities_obj.borrow().clone();
        let (Some(drv), Some(cell), Some((view, proj))) = (drv, cell, self.port_camera_view_and_proj()) else {
            self.port_draw_static_from_grid(dc);
            return;
        };
        let Some(needed) = self.port_static_needed_region() else {
            self.port_draw_static_from_grid(dc);
            return;
        };
        // The global light a capture is lit with and a replay relights to.
        drv.set_static_scene_light(self.port_static_light());
        // The day/night state the scenes are lit with, seeded by the city's first retained draw so
        // that its first nightfall or dawn counts as a flip.
        if self.st.rd(|s| s.port_last_static_night).is_none() {
            let night = self.lighting_manager.borrow().as_ref().map(|lm| lm.is_night());
            self.st.borrow_mut().port_last_static_night = night;
        }
        // The other cities of the region, drawn before the city's own scene.
        self.port_replay_region_tiles(dc, &*drv, &cell, &view, &proj);
        // The city's scenes stop where nothing is seen.
        drv.set_static_scene_max_distance(self.port_view_cutoff());
        self.port_flush_static_hits();
        let classic = self.port_camera_mode() == CameraMode::Classic;
        let key = self.port_static_slot_key_now();
        let camera_moving = self.st.rd(|s| s.port_last_static_camera).is_some_and(|prev| prev != (view, proj));
        self.st.borrow_mut().port_static_camera_moved = camera_moving;
        if camera_moving {
            self.st.borrow_mut().port_camera_moved_at = Some(std::time::Instant::now());
        }
        self.st.borrow_mut().port_last_static_camera = Some((view, proj));
        let slot = self.port_static_slot(key);
        // The refresh of a replayed city edit captures this slot now; any other draw below shows
        // the city as it is.
        let refresh = self.st.wr(|s| std::mem::take(&mut s.port_edit_refresh)) == Some(key);
        self.st.borrow_mut().port_edit_replayed = None;
        let prebuild = self.st.rd(|s| s.port_prebuild_request);
        if let Some(st) = slot.filter(|st| {
            st.split().is_some()
                && !st.capture_failed
                && prebuild.is_none()
                && port_region_contains_eps(&st.region, &needed, PORT_STATIC_REGION_EPSILON)
        }) {
            self.port_draw_split_scene(dc, &drv, key, st, (&view, &proj), camera_moving, refresh);
            return;
        }
        if let Some(st) = slot.filter(|st| {
            st.split().is_none()
                && !st.dirty
                && port_region_contains_eps(&st.region, &needed, PORT_STATIC_REGION_EPSILON)
                && drv.has_retained_static_scene_slot(key)
        }) {
            if st.swap_pending && !refresh && self.port_edits_hidden(&st) {
                // A zoom's first frames on a scene hiding city edits draw the city as it is from
                // the grid, never captured from it; the settled view refreshes the scene.
                self.st.borrow_mut().port_edit_replayed = Some(key);
                self.port_probe_static_draw(key, true, "edits-hidden");
                self.port_draw_static_from_grid(dc);
                return;
            }
            let mut replay = !refresh
                && port_static_replay_allowed(
                    st.minor_dirty,
                    camera_moving || st.swap_pending,
                    st.last_minor_capture.max(st.last_swap),
                );
            // A large scene due for a refresh is split into parts instead of being captured again
            // whole; while its parts are captured, a few per still draw, the single scene stays on
            // screen.
            if (!replay || st.tiles.is_some()) && !camera_moving && !st.swap_pending && prebuild.is_none() {
                match self.port_split_step(dc, &drv, key, &view) {
                    PortSplitStep::Done => {
                        if let Some(st) = self.port_static_slot(key) {
                            self.port_draw_split_scene(dc, &drv, key, st, (&view, &proj), camera_moving, false);
                            return;
                        }
                    }
                    PortSplitStep::Building => {
                        // The single scene hiding city edits would hide them until the split is
                        // done: the city is drawn as it is instead, for a few still draws.
                        if self.port_static_slot(key).is_some_and(|st| self.port_edits_hidden(&st)) {
                            self.st.borrow_mut().port_edit_replayed = Some(key);
                            self.port_probe_static_draw(key, true, "split-building");
                            self.port_draw_static_from_grid(dc);
                            return;
                        }
                        replay = true;
                    }
                    PortSplitStep::Declined => {}
                }
            }
            let st = self.port_static_slot(key).unwrap_or(st);
            if replay && drv.replay_static_scene_slot(key, port_columns(&view), port_columns(&proj)) {
                // A scene from before a city edit is on screen: refreshed once the view settles.
                self.st.borrow_mut().port_edit_replayed = st.edit_dirty.then_some(key);
                if st.edit_dirty {
                    self.port_draw_edit_overlay(dc, &st.edits);
                }
                self.port_probe_static_draw(key, true, "replay");
                return;
            }
            if st.swap_pending {
                self.port_probe_static_draw(key, false, "half-swapped");
                // The grid is between two zooms: never captured from it, drawn as the original.
                if let Some(st) = self.port_static_slots.borrow_mut().get_mut(&key) {
                    st.swap_pending = false;
                    st.dirty = true;
                }
                self.port_draw_static_from_grid(dc);
                return;
            }
        }
        // This exists only in Avenue, during live play: during a non-blocking proxy zoom swap,
        // replay the resident neighbour VRAM slot with the new zoom's camera matrix on Frame 0..N
        // so there is zero loading freeze while visible occupants stream in the background.
        if let Some(ps) = self.st.rd(|s| s.port_proxy_swap).filter(|ps| ps.target_key == key) {
            let proxy = self
                .port_static_slot(ps.proxy_key)
                .filter(|st| !st.dirty && !st.capture_failed && port_slot_resident(&*drv, ps.proxy_key, st));
            if proxy.is_some_and(|st| self.port_replay_resident(&*drv, ps.proxy_key, &st, (&view, &proj))) {
                self.port_probe_static_draw(key, false, "proxy");
                return;
            }
            self.port_probe_static_draw(key, false, "half-swapped");
            // Proxy slot was invalidated or evicted mid-swap: never capture from the half-swapped
            // grid; draw directly until the swap finishes and schedules a clean capture.
            self.st.borrow_mut().port_proxy_swap = None;
            self.port_draw_static_from_grid(dc);
            return;
        }
        if prebuild.is_none() && slot.is_some_and(|st| st.swap_pending) {
            self.port_probe_static_draw(key, false, "half-swapped");
            // The grid is between two zooms and the scene cannot be replayed (stale, lost or not
            // covering the view): never captured from it, drawn as the original. The slot stays
            // stale with its swap pending, so terrain redisplays stay suppressed, and the swap's end
            // schedules the capture ([`Self::port_end_zoom_swap`]).
            if let Some(st) = self.port_static_slots.borrow_mut().get_mut(&key) {
                st.dirty = true;
            }
            self.port_draw_static_from_grid(dc);
            return;
        }
        let city = self.st.rd(|s| s.city_size);
        // A refused slot is drawn as the original until it is dirty again, or until the view
        // narrows enough that a capture of it may fit ([`port_retry_refused_capture`]).
        let padded = if classic {
            port_classic_capture_region(&needed, city, dc.zoom())
        } else {
            port_static_capture_region(&needed, city)
        };
        if slot.is_some_and(|st| st.capture_failed && !st.dirty && !port_retry_refused_capture(&st.region, &padded)) {
            self.port_probe_static_draw(key, true, "direct");
            self.port_draw_static_from_grid(dc);
            return;
        }
        // Classic culls with its own frustum (`port_capture_overlaps` and the region paths need a
        // port camera); its capture lends the view utilities the Classic camera's `proj * view` and
        // altitude slab for the capture alone, so the padded region below is really drawn (every
        // culling test, the terrain's rows and the grid's container rectangle then read the capture
        // region, as for a Free / Orthographic camera). The drawn region is what the camera sees
        // through the whole slab (tall buildings beyond the ground rectangle) plus the pad; the
        // slot claims the ground rectangle plus the pad, so a view panned within the pad needs
        // nothing the capture culled.
        let classic_vp = if classic { self.port_camera_view_proj() } else { None };
        let pan_miss = prebuild.is_none()
            && slot.is_some_and(|st| {
                !st.dirty
                    && !st.capture_failed
                    && !port_region_contains_eps(&st.region, &needed, PORT_STATIC_REGION_EPSILON)
            });
        let whole_city = classic_vp.is_some()
            && port_classic_whole_city_on_pan(pan_miss, city, dc.zoom())
            && !self.st.borrow().port_whole_city_refused.contains(&key);
        // A Free / Orthographic view that left its scene takes the whole city when the VRAM budget
        // holds it, so later orbits, tilts and zooms replay it instead of capturing again.
        let port_whole_city = !classic
            && pan_miss
            && city[0] > 0.0
            && city[1] > 0.0
            && city[0].max(city[1]) <= PORT_CLASSIC_PAN_CITY_MAX_SIDE
            && !self.st.borrow().port_whole_city_refused.contains(&key);
        let mut drawn = None;
        let region = if let Some(vp) = classic_vp {
            let zoom = dc.zoom();
            cell.borrow_mut().set_port_camera(Some(vp), self.port_altitude_slab());
            let seen = cell.borrow().port_visible_region().map(|v| port_clip_region_to_city(&v, city));
            let base = match seen {
                Some(s) if s[0] <= s[2] && s[1] <= s[3] => {
                    [needed[0].min(s[0]), needed[1].min(s[1]), needed[2].max(s[2]), needed[3].max(s[3])]
                }
                _ => needed,
            };
            let pre = prebuild.and_then(|pb| port_prebuild_regions(&needed, &base, city, pb.loaded, pb.margin));
            if let Some((d, r)) = pre {
                drawn = Some(d);
                r
            } else if whole_city {
                [0.0, 0.0, city[0], city[1]]
            } else {
                let d = port_classic_capture_region(&base, city, zoom);
                drawn = Some(d);
                let r = port_classic_capture_region(&needed, city, zoom);
                // The whole city drawn covers every view.
                if d == [0.0, 0.0, city[0], city[1]] { d } else { r }
            }
        } else if classic {
            needed
        } else if port_whole_city {
            [0.0, 0.0, city[0], city[1]]
        } else {
            // Nothing past the view cutoff is drawn: the capture stops at it too.
            let visible = cell.borrow().port_visible_region().map(|v| self.port_clip_to_view_cutoff(v));
            let padded = visible.map_or(needed, |v| port_static_capture_region(&v, city));
            prebuild.map_or(padded, |pb| port_prebuild_region(&needed, visible, city, pb, padded))
        };
        let drawn = drawn.unwrap_or(region);
        let (major, minor) = slot.map_or((true, false), |st| (st.dirty, st.minor_dirty));
        let t0 = std::time::Instant::now();
        if classic_vp.is_some() || !classic {
            cell.borrow_mut().port_capture_region = Some(drawn);
            self.view_frustum_rect_valid.set(0);
            self.draw_frustum_rect_valid.set(0);
        }
        // The parts of a split scene this capture replaces.
        if let Some(old) = slot {
            port_forget_parts(&*drv, key, &old);
        }
        // The camera's projection as the capture's draws start from it: the driver keeps each
        // draw's depth offset from it (terrain shadows and decals) for the replays.
        drv.set_static_scene_projection(self.port_camera_view_and_proj().map(|(_, p)| port_columns(&p)));
        graphic::wgpu_driver::render::retained::reset_capture_over_cap();
        match prebuild {
            Some(pb) => drv.begin_static_scene_capture_slot_offscreen(key, port_columns(&view), pb.max_bytes),
            // Offscreen, so the VRAM other slots hold is never evicted for it; replayed below.
            None if port_whole_city => {
                drv.invalidate_static_scene_slot(key);
                drv.begin_static_scene_capture_slot_offscreen(key, port_columns(&view), port_free_scene_bytes(&*drv));
            }
            None => drv.begin_static_scene_capture_slot(key, port_columns(&view)),
        }
        self.port_draw_static_from_grid(dc);
        let ok = drv.end_static_scene_capture_slot();
        if classic_vp.is_some() {
            // Back to the classic frustum (`set_port_camera(None)` drops the capture region).
            cell.borrow_mut().set_port_camera(None, [0.0; 2]);
        } else if !classic {
            cell.borrow_mut().port_capture_region = None;
        }
        if classic_vp.is_some() || !classic {
            self.view_frustum_rect_valid.set(0);
            self.draw_frustum_rect_valid.set(0);
        }
        if (whole_city || port_whole_city) && !ok {
            // Too large for the VRAM cap: the next full redraw captures the padded view.
            self.st.borrow_mut().port_whole_city_refused.insert(key);
            self.port_static_slots.borrow_mut().remove(&key);
            if port_whole_city {
                // The offscreen capture drew nothing on screen.
                self.port_draw_static_from_grid(dc);
            }
        } else {
            let mut state = PortStaticSlotState::captured_drawn(region, drawn, ok);
            state.own_models = prebuild.is_some_and(|pb| pb.loaded.is_some())
                || (prebuild.is_none()
                    && !self.port_any_swap_pending()
                    && self.st.rd(|s| s.port_zoom_model_swap).is_none());
            self.port_static_slots.borrow_mut().insert(key, state);
            if port_whole_city && !drv.replay_static_scene_slot(key, port_columns(&view), port_columns(&proj)) {
                self.port_draw_static_from_grid(dc);
            }
        }
        self.port_probe_static_draw(key, true, "capture");
        if framework::perf::enabled() {
            eprintln!(
                "avenue: retained-scene capture {:.1} ms ok={ok} slot={key:#x} major={major} minor={minor} moving={camera_moving} region={:.0}x{:.0} m drawn={:.0}x{:.0} m",
                t0.elapsed().as_secs_f64() * 1000.0,
                region[2] - region[0],
                region[3] - region[1],
                drawn[2] - drawn[0],
                drawn[3] - drawn[1]
            );
        }
    }

    /// Exists only in Avenue (live play): replays slot `key`'s resident scene (state `st`): the
    /// single scene, or every part of a split one in one batch. True when anything was drawn.
    fn port_replay_resident(
        &self,
        drv: &dyn PortStaticSceneDriver,
        key: u64,
        st: &PortStaticSlotState,
        (view, proj): (&[f32; 16], &[f32; 16]),
    ) -> bool {
        let Some(layout) = st.split() else {
            return drv.replay_static_scene_slot(key, port_columns(view), port_columns(proj));
        };
        let replays = port_part_replays(key, &layout, st.parts_empty, view, proj);
        replays.is_empty() || drv.replay_static_scene_slots(&replays).iter().any(|&ok| ok)
    }

    /// Exists only in Avenue (live play): the static draw of slot `key`, split into parts
    /// ([`PortTileLayout`], state `st`). Parts the driver lost are captured at once (from the grid
    /// while a zoom swap is pending); a major change captures every part. Stale parts
    /// ([`PortStaticSlotState::parts_dirty`]) are replayed while the camera moves and captured
    /// again, within [`PORT_TILE_REFRESH_BUDGET`], once it stands still past
    /// [`PORT_STATIC_MINOR_COOLDOWN`] since their last capture and the background loader's last
    /// swap (or when a settled edit refresh asks for it, `refresh`). The
    /// parts are then replayed in one batch in draw order; a part the driver refuses is drawn from
    /// the grid and marked stale, and when it refuses every part (a readback) the whole view is drawn
    /// from the grid. City edits on stale parts are drawn over the replay
    /// ([`Self::port_draw_edit_overlay`]) until those parts are captured again.
    #[allow(clippy::too_many_arguments)]
    fn port_draw_split_scene(
        &self,
        dc: &dyn RenderDrawContext,
        drv: &Rc<dyn PortStaticSceneDriver>,
        key: u64,
        mut st: PortStaticSlotState,
        (view, proj): (&[f32; 16], &[f32; 16]),
        camera_moving: bool,
        refresh: bool,
    ) {
        let Some(layout) = st.split() else { return };
        let (parts, tiles) = (layout.parts(), layout.tiles());
        // A locationless minor mark (a small dirty rectangle) is redrawn by the original's partial
        // update; the parts its changes reached are already marked.
        st.minor_dirty = false;
        let missing = (0..parts)
            .filter(|&p| {
                st.parts_empty & (1 << p) == 0
                    && !drv.has_retained_static_scene_slot(port_scene_part_key(key, p, tiles))
            })
            .fold(0u64, |m, p| m | (1 << p));
        // As a single scene's minor refresh, stale parts wait for the background loader's swaps
        // to pause: a zoom's off-screen tail keeps reaching the margins for a long while.
        let due = refresh
            || (!camera_moving
                && st.last_minor_capture.max(st.last_swap).is_none_or(|t| t.elapsed() >= PORT_STATIC_MINOR_COOLDOWN));
        let (mut must, mut may) =
            if st.dirty { (layout.all_mask(), 0) } else { (missing, if due { st.parts_dirty } else { 0 }) };
        let mut from_grid = 0u64;
        if st.swap_pending {
            // Never captured from a half-swapped grid: a lost part (every part of a stale scene) is
            // drawn from it this time; the scene stays stale until the swap's end schedules its
            // capture ([`Self::port_end_zoom_swap`]).
            from_grid = must;
            st.parts_dirty |= must;
            (must, may) = (0, 0);
        }
        if must | may != 0 {
            let t0 = std::time::Instant::now();
            match self.port_capture_parts(dc, &**drv, key, &layout, &mut st, must, may, view) {
                PortPartsCapture::OverCap => {
                    // Past the VRAM budget: drawn as the original until the scene is dirty again.
                    port_forget_parts(&**drv, key, &st);
                    let mut failed = PortStaticSlotState::captured_drawn(st.region, st.drawn, false);
                    failed.last_minor_capture = st.last_minor_capture;
                    self.port_static_slots.borrow_mut().insert(key, failed);
                    self.port_draw_static_from_grid(dc);
                    return;
                }
                PortPartsCapture::Refused if st.dirty => {
                    self.port_static_slots.borrow_mut().insert(key, st);
                    self.port_draw_static_from_grid(dc);
                    return;
                }
                PortPartsCapture::Refused => from_grid |= must,
                PortPartsCapture::Captured(bits) => {
                    st.parts_dirty &= !bits;
                    st.dirty = false;
                    st.last_minor_capture = Some(std::time::Instant::now());
                    if framework::perf::enabled() {
                        eprintln!(
                            "avenue: retained-scene parts {:.1} ms slot={key:#x} parts={bits:#x} of {parts} left={:#x}",
                            t0.elapsed().as_secs_f64() * 1000.0,
                            st.parts_dirty
                        );
                    }
                }
            }
        }
        if self.port_edits_hidden(&st) && (st.swap_pending || !camera_moving) {
            // Stale parts would hide city edits until captured again: drawn from the grid, on a
            // zoom's first frames and on a still view, while the camera moves they are replayed.
            from_grid |= st.parts_dirty;
        }
        let replays = port_part_replays(key, &layout, st.parts_empty | from_grid, view, proj);
        let answers = drv.replay_static_scene_slots(&replays);
        if !replays.is_empty() && answers.iter().all(|&ok| !ok) {
            // Every part refused (a readback scope): the whole view is drawn as the original.
            self.port_static_slots.borrow_mut().insert(key, st);
            self.port_draw_static_from_grid(dc);
            return;
        }
        let refused = replays.iter().zip(&answers).filter(|&(_, &ok)| !ok).fold(0u64, |m, (r, _)| {
            m | (0..parts).find(|&p| port_scene_part_key(key, p, tiles) == r.slot).map_or(0, |p| 1 << p)
        });
        st.parts_dirty |= refused;
        if st.parts_dirty == 0 {
            st.edit_dirty = false;
            st.edits = PortEditBoxes::default();
        }
        self.port_static_slots.borrow_mut().insert(key, st);
        let grid = from_grid | refused;
        if grid != 0 {
            self.port_resync_quad_grid();
            for p in (0..parts).filter(|&p| grid & (1 << p) != 0) {
                self.port_draw_scene_part(dc, &layout, p);
            }
        }
        // Stale parts from before a city edit are on screen: the edits are drawn over them, and
        // the settled view has them captured again.
        self.st.borrow_mut().port_edit_replayed = st.edit_dirty.then_some(key);
        if st.edit_dirty {
            self.port_draw_edit_overlay(dc, &st.edits);
        }
        self.port_probe_static_draw(key, true, "replay");
    }

    /// Exists only in Avenue (live play): one step of splitting slot `key`'s single scene into parts
    /// ([`PortTileLayout`]). The first step lays the tiles out over the scene's drawn region when its
    /// longer side is past [`PORT_TILED_MIN_SIDE`], no earlier split of the slot ran out of VRAM and
    /// enough driver slots are free ([`Self::port_tile_budget`]); every step, at most one per
    /// [`PORT_TILE_PART_INTERVAL`], captures parts offscreen for up to
    /// [`PORT_TILE_REFRESH_BUDGET`]. Once every part is captured the single scene is dropped and the
    /// parts show the city as it is now. A part past the VRAM budget ends the split for good (the
    /// scene is captured whole from then on).
    fn port_split_step(
        &self,
        dc: &dyn RenderDrawContext,
        drv: &Rc<dyn PortStaticSceneDriver>,
        key: u64,
        view: &[f32; 16],
    ) -> PortSplitStep {
        let Some(mut st) = self.port_static_slot(key) else { return PortSplitStep::Declined };
        let layout = if let Some(l) = st.tiles {
            if self.st.rd(|s| s.port_camera_moved_at).is_some_and(|t| t.elapsed() < PORT_TILE_STILL_DELAY) {
                return PortSplitStep::Building;
            }
            if st.last_minor_capture.is_some_and(|t| t.elapsed() < PORT_TILE_PART_INTERVAL) {
                return PortSplitStep::Building;
            }
            l
        } else {
            let d = st.drawn;
            if (d[2] - d[0]).max(d[3] - d[1]) <= PORT_TILED_MIN_SIDE
                || self.st.borrow().port_split_refused.contains(&key)
            {
                return PortSplitStep::Declined;
            }
            let Some(l) = PortTileLayout::new(d, self.port_tile_budget(&**drv, key)) else {
                return PortSplitStep::Declined;
            };
            (st.tiles, st.parts_unbuilt, st.parts_dirty, st.parts_empty) = (Some(l), l.all_mask(), 0, 0);
            l
        };
        let t0 = std::time::Instant::now();
        let unbuilt = st.parts_unbuilt;
        match self.port_capture_parts(dc, &**drv, key, &layout, &mut st, 0, unbuilt, view) {
            PortPartsCapture::OverCap => {
                port_forget_parts(&**drv, key, &st);
                self.st.borrow_mut().port_split_refused.insert(key);
                (st.tiles, st.parts_unbuilt, st.parts_dirty, st.parts_empty) = (None, 0, 0, 0);
                self.port_static_slots.borrow_mut().insert(key, st);
                return PortSplitStep::Declined;
            }
            PortPartsCapture::Refused => {}
            PortPartsCapture::Captured(bits) => st.parts_unbuilt &= !bits,
        }
        st.last_minor_capture = Some(std::time::Instant::now());
        if framework::perf::enabled() {
            eprintln!(
                "avenue: retained-scene split {:.1} ms slot={key:#x} tiles={}x{} side={:.0} m unbuilt={:#x}",
                t0.elapsed().as_secs_f64() * 1000.0,
                layout.cols,
                layout.rows,
                layout.side,
                st.parts_unbuilt
            );
        }
        if st.parts_unbuilt != 0 {
            self.port_static_slots.borrow_mut().insert(key, st);
            return PortSplitStep::Building;
        }
        drv.invalidate_static_scene_slot(key);
        (st.minor_dirty, st.hits, st.swap_hits) = (false, 0, 0);
        if st.parts_dirty == 0 {
            st.edit_dirty = false;
            st.edits = PortEditBoxes::default();
        }
        self.port_static_slots.borrow_mut().insert(key, st);
        PortSplitStep::Done
    }

    /// Exists only in Avenue: how many tiles a split of slot `key` may take: the driver's city slots
    /// ([`graphic::wgpu_driver::render::retained::MAX_RETAINED_SLOTS`]) less those the other slots'
    /// resident scenes hold, the single scene kept while the split is built and the two ground parts;
    /// at most [`PORT_TILE_MAX`]. Past its slot count the driver would evict the other zooms.
    fn port_tile_budget(&self, drv: &dyn PortStaticSceneDriver, key: u64) -> usize {
        let held = |k: u64, st: &PortStaticSlotState| {
            let parts = st.tiles.map_or(0, |l| {
                (0..l.parts())
                    .filter(|&p| drv.has_retained_static_scene_slot(port_scene_part_key(k, p, l.tiles())))
                    .count()
            });
            parts + usize::from(drv.has_retained_static_scene_slot(k))
        };
        // order-free: a sum.
        let used: usize =
            self.port_static_slots.borrow().iter().filter(|&(&k, _)| k != key).map(|(&k, st)| held(k, st)).sum();
        graphic::wgpu_driver::render::retained::MAX_RETAINED_SLOTS.saturating_sub(used + 3).min(PORT_TILE_MAX)
    }

    /// Exists only in Avenue (live play): captures offscreen the parts `must` of slot `key`'s scene
    /// split as `layout`, then those of `may` while the draw stays within
    /// [`PORT_TILE_REFRESH_BUDGET`] (at least one). Parts are visited in draw order starting at
    /// [`PortStaticSlotState::parts_next`], which then moves past the last part of `may` captured:
    /// a part changed again before every refresh (a tile whose buildings the night lighting wave
    /// keeps lighting) takes its turn instead of starving the parts after it. Each capture may take
    /// what the VRAM budget has left ([`port_free_scene_bytes`]), so no other slot is evicted for
    /// it. A part that draws nothing is noted in [`PortStaticSlotState::parts_empty`].
    #[allow(clippy::too_many_arguments)]
    fn port_capture_parts(
        &self,
        dc: &dyn RenderDrawContext,
        drv: &dyn PortStaticSceneDriver,
        key: u64,
        layout: &PortTileLayout,
        st: &mut PortStaticSlotState,
        must: u64,
        may: u64,
        view: &[f32; 16],
    ) -> PortPartsCapture {
        use graphic::wgpu_driver::render::retained::{capture_over_cap, reset_capture_over_cap};
        self.port_resync_quad_grid();
        drv.set_static_scene_projection(self.port_camera_view_and_proj().map(|(_, p)| port_columns(&p)));
        let t0 = std::time::Instant::now();
        let (mut kept, mut empty) = (0u64, 0u64);
        let parts = layout.parts();
        let (start, mut next) = (st.parts_next % parts, st.parts_next % parts);
        for p in (start..parts).chain(0..start) {
            let bit = 1u64 << p;
            if (must | may) & bit == 0
                || (must & bit == 0 && kept | empty != 0 && t0.elapsed() >= PORT_TILE_REFRESH_BUDGET)
            {
                continue;
            }
            if must & bit == 0 {
                next = (p + 1) % parts;
            }
            let part = port_scene_part_key(key, p, layout.tiles());
            drv.invalidate_static_scene_slot(part);
            reset_capture_over_cap();
            drv.begin_static_scene_capture_slot_offscreen(part, port_columns(view), port_free_scene_bytes(drv));
            let drew = self.port_draw_scene_part(dc, layout, p);
            if drv.end_static_scene_capture_slot() {
                kept |= bit;
            } else if capture_over_cap() {
                return PortPartsCapture::OverCap;
            } else if drew == Some(false) || p + 1 == layout.parts() {
                // Nothing drawn (the late ground may hold objects that draw nothing).
                empty |= bit;
            } else {
                return PortPartsCapture::Refused;
            }
        }
        st.parts_empty = (st.parts_empty & !kept) | empty;
        st.parts_next = next;
        PortPartsCapture::Captured(kept | empty)
    }

    /// Exists only in Avenue: draws part `part` of a scene split as `layout` from the grid, culled to
    /// its region: the ground before the models, one tile's static models, or the ground after them.
    /// The ground after them (the overlays: shadows, decals, then water) and a tile's models (their
    /// lot base textures laid on the terrain) first get the open city's terrain culling for the
    /// whole region ([`Self::port_refresh_terrain_culling`]), as the ground before them would have
    /// left it. Some(false) when it found nothing to draw (a tile owning no static model, an empty
    /// view object list); None when the region could not be applied (nothing drawn).
    fn port_draw_scene_part(&self, dc: &dyn RenderDrawContext, layout: &PortTileLayout, part: usize) -> Option<bool> {
        let tiles = layout.tiles();
        let tile = (1..=tiles).contains(&part);
        let region = if tile { layout.tile_rect(part - 1) } else { layout.region };
        // A lot base texture off a leveled lot is a terrain quad the terrain view culls with the
        // culling its pass computed last: a tile part gets the whole scene region's culling first,
        // as the ground part drawn before it in a whole capture leaves it.
        if tile && !self.port_with_edit_region(layout.region, || self.port_refresh_terrain_culling(dc)) {
            return None;
        }
        let mut found = false;
        let applied = self.port_with_edit_region(region, || {
            if part == 0 || part > tiles {
                let (phase, list) = if part == 0 { (0, 2) } else { (2, 3) };
                found = !self.view_object_lists[list].borrow().is_empty();
                if list == 3 {
                    self.port_refresh_terrain_culling(dc);
                }
                dc.set_draw_phase(phase);
                self.update_view_object_list(dc, list);
            } else {
                self.st.borrow_mut().port_tile_owner = Some((*layout, part - 1));
                self.st.borrow_mut().port_tile_models = 0;
                self.draw_static_view();
                self.st.borrow_mut().port_tile_owner = None;
                found = self.st.rd(|s| s.port_tile_models) > 0;
            }
        });
        applied.then_some(found)
    }

    /// Exists only in Avenue: brings the open city's terrain culling (the rows and per-row column
    /// spans of the draw frustum) up to the draw frustum in force, without drawing the terrain.
    ///
    /// The overlay managers drawn after the static models (list 3) pick their overlays and clip
    /// their shadow and decal meshes with the culling the terrain pass (list 2) computed last. In the
    /// original that pass always runs just before them under the same frustum. A late ground part
    /// drawn on its own (captured in a later split step, lost from VRAM, or refused by the driver)
    /// would otherwise inherit the culling of whatever ran list 2 last, typically a Classic pan strip
    /// or dirty rectangle, and bake the shadows cut along that strip's screen-vertical edge. A tile
    /// part's lot base textures off leveled lots are terrain quads culled the same way: without it
    /// they were baked culled to that strip and lots stood on bare grass.
    /// Recomputing is idempotent when list 2 just ran under the same frustum.
    fn port_refresh_terrain_culling(&self, dc: &dyn RenderDrawContext) {
        let (_, view) = dc.terrain_pair();
        let (Some(view), Some(tdc)) = (view, dc.terrain_render_context()) else { return };
        let Some(com) = av_terrain::terrain_view3_d::TerrainView3DCom::concrete(&view) else { return };
        let Ok(mut view) = com.view.try_borrow_mut() else { return };
        view.compute_draw_frustum_optimization_info(tdc);
    }

    /// This exists only in Avenue, for live play: builds the retained scene of every zoom 0..=4 of
    /// the current rotation while the city loads, so the first visit to each zoom replays its own
    /// scene on its first frame. Visits the starting zoom first (the models just built while the city loaded are still resident for it) and then every other zoom through
    /// `set_zoom` (the camera's zoom-and-rotation call, whose post-zoom step starts the zoom's
    /// model load); `prepare(zoom)` loads the zoom's models and sets the frame up, answering the
    /// region they cover. Each zoom is captured offscreen (nothing reaches the target) over that
    /// whole region when it fits its share of [`PORT_PREBUILD_BUDGET_BYTES`], else over the view
    /// grown by the widest of [`PORT_PREBUILD_MARGINS`] that fits; a zoom that fits none is left to
    /// the live path. Every camera mode builds its own slots (a Free / Orthographic camera over
    /// [`port_prebuild_region`]). Returns the zooms captured, in order. Never in deterministic runs,
    /// without a driver, or for a giant city ([`PORT_PREBUILD_MAX_CITY_SIDE`]).
    pub fn port_prebuild_zoom_scenes_with(
        &self,
        mut set_zoom: impl FnMut(i32),
        mut prepare: impl FnMut(i32) -> Option<[f32; 4]>,
    ) -> Vec<i32> {
        let mut built = Vec::new();
        if framework::clock::deterministic() || self.port_city_too_large_to_prebuild() {
            return built;
        }
        let mode = self.port_camera_mode();
        let Some(drv) = port_static_scene_driver() else { return built };
        let dc = self.dc();
        let (start, rotation) = (dc.zoom(), dc.port_rotation());
        let order = port_prebuild_order(start);
        let base_bytes = drv.retained_static_scene_bytes();
        // Every zoom visited moves the camera, which queues a pixel shift of the saved static view
        // for the next draw. The prebuild ends on the camera it began with, so the move pending
        // before it is put back.
        let pending_move = (self.st.rd(|s| s.camera_move_x), self.st.rd(|s| s.camera_move_y));
        self.st.borrow_mut().port_prebuilding = true;
        for (i, &zoom) in order.iter().enumerate() {
            if dc.zoom() != zoom {
                set_zoom(zoom);
            }
            // The 3D camera is pushed once per frame and skipped while it stays the current view.
            // Every zoom here is a frame of its own, so its setup must push the camera again.
            self.st.borrow_mut().camera_view = 0;
            let loaded = prepare(zoom);
            let key = port_static_slot_key(mode, zoom, rotation);
            let used = drv.retained_static_scene_bytes().saturating_sub(base_bytes);
            let after = (order.len() - i - 1) as u64;
            let total = graphic::wgpu_driver::render::retained::total_budget();
            let max_bytes = PORT_PREBUILD_BUDGET_BYTES
                .min(total)
                .saturating_sub(used)
                .saturating_sub(after * PORT_PREBUILD_MIN_SLOT_BYTES)
                .min(graphic::wgpu_driver::render::retained::retained_scene_cap(total));
            let whole = loaded.is_some().then_some(None);
            for margin in whole.into_iter().chain(PORT_PREBUILD_MARGINS.map(Some)) {
                self.port_static_slots.borrow_mut().remove(&key);
                self.st.borrow_mut().port_prebuild_request = Some(PortPrebuildRequest { loaded, margin, max_bytes });
                self.port_draw_static(&*dc);
                self.st.borrow_mut().port_prebuild_request = None;
                if self.port_static_slot(key).is_some_and(|st| !st.capture_failed) {
                    built.push(zoom);
                    break;
                }
            }
            if !built.contains(&zoom) {
                self.port_static_slots.borrow_mut().remove(&key);
            }
        }
        // Put the camera back on the starting zoom if the prebuild ended elsewhere.
        if dc.zoom() != start {
            set_zoom(start);
        }
        self.st.borrow_mut().port_prebuilding = false;
        // Loading each zoom's models redisplayed the terrain under them; those messages are posted
        // and arrive after this draw. The scenes just captured already show that terrain, so they
        // are dropped like a zoom swap's ([`Self::port_terrain_redisplay_suppressed`]) instead of
        // marking every fresh scene as edited.
        if !built.is_empty() {
            self.port_arm_swap_grace();
        }
        self.st.borrow_mut().port_view_change_probe = None;
        self.st.borrow_mut().camera_move_x = pending_move.0;
        self.st.borrow_mut().camera_move_y = pending_move.1;
        built
    }

    /// This exists only in Avenue, for live play: [`Self::port_prebuild_zoom_scenes_with`] with the
    /// game's camera and model background loader, run once per city on its first draw (the loading
    /// screen is still up). The loader builds each zoom's models over its whole load rectangle
    /// first ([`crate::model_background_loader::ModelBackgroundLoader::port_load_all`]); the
    /// frame is then set up as `Draw` does. Ends with a full redraw that replays the starting
    /// zoom's scene.
    pub fn port_prebuild_zoom_scenes(&self) {
        if self.port_city_too_large_to_prebuild() {
            return;
        }
        let Some(loader) = crate::model_background_loader::port_live_loader() else { return };
        let Some(cc) = self.camera_control.borrow().clone() else { return };
        let rotation = self.dc().port_rotation();
        let t0 = std::time::Instant::now();
        // Every zoom's models are wanted at once: the memo keeps them all until the end.
        let memo = loader.borrow().port_memo.clone();
        let uncapped = memo.uncapped();
        let built = self.port_prebuild_zoom_scenes_with(
            |zoom| {
                cc.set_zoom_and_rotation(zoom, rotation);
            },
            |_| {
                let loaded = loader.borrow_mut().port_load_all(PORT_PREBUILD_LOAD_CAP);
                self.port_prebuild_frame_setup();
                loaded
            },
        );
        drop(uncapped);
        self.port_camera_full_view_update(|| self.do_full_view_update(4));
        if framework::perf::enabled() {
            let mb = port_static_scene_driver().map_or(0, |d| d.retained_static_scene_bytes()) >> 20;
            eprintln!(
                "avenue: zoom-prebuild built={built:?} rot={rotation} time={:.1} ms total_mb={mb}",
                t0.elapsed().as_secs_f64() * 1000.0
            );
        }
    }

    /// The start of a draw, up to the static view, when capturing a prebuild. It applies the zoom
    /// swap's queued model changes to the grid, resets the render state, rebuilds the frustum for the
    /// viewport, and sets the camera, fog and lighting.
    fn port_prebuild_frame_setup(&self) {
        self.port_collapse_zoom_load_dirty_rects(true);
        if !self.model_change_queue.borrow().is_empty() {
            self.process_model_change_queue();
        }
        let dc = self.dc();
        dc.set_default_render_state_unilaterally();
        dc.set_lighting(false);
        let r = self.st.rd(|s| s.viewport_rect);
        self.vu().build_draw_frustum_data_from_viewport_rect(&[r[0], r[1]], &[r[2], r[3]]);
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
        Render3DInterface::set_3d_camera_view(self);
        if self.st.rd(|s| s.view_fog_enabled) {
            let [start, end] = self.st.rd(|s| s.fog_range);
            dc.set_fog(true, Some(&self.st.rd(|s| s.fog_color)), start, end);
        }
        self.turn_on_lighting(true);
    }

    /// Whether the city is ready for the prebuild: a static scene driver, the live loader, a camera
    /// and a view frustum over a known city.
    fn port_prebuild_ready(&self) -> bool {
        !framework::clock::deterministic()
            && port_static_scene_driver().is_some()
            && crate::model_background_loader::port_live_loader().is_some()
            && self.camera_control.borrow().is_some()
            && self.port_camera_view_and_proj().is_some()
            && self.port_city_known()
            && self.port_static_needed_region().is_some()
    }

    /// Exists only in Avenue: whether this renderer knows the size of a loaded city, which it
    /// learns from the city's post-init. The region screen's renderer never loads a city, so it
    /// never does.
    fn port_city_known(&self) -> bool {
        self.st.rd(|s| s.city_size).iter().all(|&v| v > 0.0)
    }

    /// Exists only in Avenue: whether the loaded city is a giant city, wider or deeper than
    /// [`PORT_PREBUILD_MAX_CITY_SIDE`], whose zooms are not prebuilt.
    fn port_city_too_large_to_prebuild(&self) -> bool {
        self.st.rd(|s| s.city_size).iter().any(|&v| v > PORT_PREBUILD_MAX_CITY_SIDE)
    }

    /// Draws one frame. It reads render property flags: 1 (dynamic view), 2 (static view), 22 (shake), 36 (view cleanup); and integers 0, 1 (shake bias) and 18 (dirty-rectangle delay).
    pub fn draw_impl(&self) -> bool {
        // The city's first draw builds every zoom's scene first.
        if self.st.rd(|s| s.port_prebuild_pending) && self.port_prebuild_ready() {
            self.st.borrow_mut().port_prebuild_pending = false;
            self.port_prebuild_zoom_scenes();
        }
        // The real Free / Orthographic camera's frustum for this frame's culling (None in Classic).
        self.port_sync_camera_footprint();
        // One draw less of the post-swap `TerrainRedisplayed` grace.
        let grace = self.st.rd(|s| s.port_swap_grace);
        if grace > 0 {
            self.st.borrow_mut().port_swap_grace = grace - 1;
        }
        // A settled view still showing a scene from before a city edit is redrawn.
        self.port_refresh_replayed_edit();
        if self.take_camera_move() {
            return true;
        }
        if self.st.rd(|s| s.in_translated_update) {
            return false;
        }
        self.st.borrow_mut().in_translated_update = true;
        let bias = self.st.rd(|s| s.subpixel_bias);
        let [sx, sy] = self.st.rd(|s| s.shake_offset);
        self.cc().set_camera_position_tweak_add(
            (0i32.wrapping_sub(sx)).to_f32_lossy() + bias[0],
            sy.to_f32_lossy() + bias[1],
        );
        self.st.borrow_mut().draw_frame_counter = self.st.rd(|s| s.draw_frame_counter).wrapping_add(1);
        let perf_t0 = framework::perf::enabled().then(std::time::Instant::now);
        // Collapse a zoom-load batch (B0444) BEFORE `process_model_change_queue` so
        // `full_view_update` is
        // already set and thousands of swapped models skip wasted bounding-box projections and
        // dirty-rect merges.
        self.port_collapse_zoom_load_dirty_rects(!framework::clock::deterministic());
        let perf_qlen = self.model_change_queue.borrow().len();
        let perf_q0 = perf_t0.map(|_| std::time::Instant::now());
        if perf_qlen != 0 {
            let _perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::ChangeQueue);
            self.process_model_change_queue();
        }
        let perf_q_ms = perf_q0.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
        let perf_full = self.full_view_update.get();
        let dc = self.dc();
        dc.set_default_render_state_unilaterally();
        dc.set_lighting(false);
        let backing = || with_driver_statics(|s| s.backing_store_enabled);
        let (restored, partial);
        if backing() && self.backing_store_valid.get() {
            self.restore_backing_store_shaken();
            restored = true;
            partial = true;
        } else {
            let r = self.st.rd(|s| s.viewport_rect);
            self.vu().build_draw_frustum_data_from_viewport_rect(&[r[0], r[1]], &[r[2], r[3]]);
            self.view_frustum_rect_valid.set(0);
            self.draw_frustum_rect_valid.set(0);
            if self.st.rd(|s| s.clear_color_applied) == 0 {
                self.st.borrow_mut().clear_color_applied = 1;
                let c = self.st.rd(|s| s.viewport_clear_color);
                g_driver().clear_color(c[0], c[1], c[2], c[3]);
                g_driver().clear_depth(f64::from(self.st.rd(|s| s.clear_depth_value)));
            }
            if !self.st.rd(|s| s.background_flag) {
                let slot = backing() && !self.backing_store_valid.get();
                Render3DInterface::clear_viewport(self, slot);
            }
            restored = false;
            partial = false;
        }
        Render3DInterface::set_3d_camera_view(self);
        if self.st.rd(|s| s.view_fog_enabled) {
            let [start, end] = self.st.rd(|s| s.fog_range);
            dc.set_fog(true, Some(&self.st.rd(|s| s.fog_color)), start, end);
        }
        self.turn_on_lighting(true);
        if !restored && self.st.rd(|s| s.background_flag) {
            let count = backing() && !self.backing_store_valid.get();
            if self.st.rd(|s| s.clear_to_sky_color) {
                g_driver().clear_color(0.6, 0.6, 0.7, 1.0);
                g_driver().clear(0x4000);
            }
            Render3DInterface::clear_viewport(self, count);
            Render3DInterface::set_3d_camera_view(self);
        }
        let props = || ctx().render_properties();
        let mut tail = partial;
        let mut perf_static_ms = 0.0f64;
        if backing() && !self.backing_store_valid.get() {
            if props().bool_value(2) {
                let st0 = perf_t0.map(|_| std::time::Instant::now());
                let _perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::DrawStatic);
                self.port_draw_static(&*dc);
                if let Some(st0) = st0 {
                    perf_static_ms = st0.elapsed().as_secs_f64() * 1000.0;
                }
            }
            if self.port_skip_backing_store_save() {
                // Exists only in Avenue (live play): a moving port camera redraws its whole view
                // next frame anyway; the first still frame saves it.
                self.backing_store_valid.set(false);
            } else {
                self.backing_store_valid.set(self.save_backing_store_all());
            }
            tail = true;
        } else if !partial {
            if !self.dirty_rectangle_queue.borrow().is_empty() {
                self.clear_dirty_rectangle_queue();
            }
            self.full_view_update.set(false);
            Render3DInterface::set_3d_camera_view(self);
            if props().bool_value(2) {
                let st0 = perf_t0.map(|_| std::time::Instant::now());
                let _perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::DrawStatic);
                self.port_draw_static(&*dc);
                if let Some(st0) = st0 {
                    perf_static_ms = st0.elapsed().as_secs_f64() * 1000.0;
                }
            }
        }
        if tail {
            if self.st.rd(|s| s.view_cleanup_pending)
                && self.render_properties.borrow().as_ref().expect("cSC43DRender +0x88 is null").bool_value(36)
            {
                self.do_view_cleanup();
            }
            if !self.dirty_rectangle_queue.borrow().is_empty() {
                let (f1f8, f324) = (self.st.rd(|s| s.draw_frame_counter), self.st.rd(|s| s.dirty_rect_frame_base));
                let delay = self.render_properties.borrow().as_ref().expect("cSC43DRender +0x88 is null").int_value(18);
                // Intentional divergence (live play only): flush dirty rects immediately instead of
                // delaying newly built lots/roads by 2-4 frames for 2003 software merge batching.
                if !framework::clock::deterministic() || f1f8 < f324 || f1f8 > f324.wrapping_add(delay) {
                    self.process_dirty_rectangle_queue();
                }
            }
            self.full_view_update.set(false);
            Render3DInterface::set_3d_camera_view(self);
        }
        if props().bool_value(1) {
            dc.set_draw_phase(3);
            self.update_view_object_list(&*dc, 0);
            self.port_draw_region_water(&*dc);
            self.draw_dynamic_view();
            dc.set_draw_phase(5);
            self.update_view_object_list(&*dc, 1);
        }
        dc.set_lighting(false);
        dc.set_fog(false, None, f32::MAX, f32::MAX);
        Render3DInterface::set_ui_camera_view(self);
        let rp = self.render_properties.borrow().clone().expect("cSC43DRender +0x88 is null");
        let (fx, y) = if rp.bool_value(22) {
            self.set_shake_offsets();
            let [sx, sy] = self.st.rd(|s| s.shake_offset);
            let x = sx.wrapping_add(rp.int_value(1));
            let y = sy.wrapping_add(rp.int_value(0));
            self.st.borrow_mut().shake_offset = [x, sy];
            (x.wrapping_neg().to_f32_lossy(), y)
        } else {
            let [_, sy] = self.st.rd(|s| s.shake_offset);
            self.st.borrow_mut().shake_offset = [0, sy];
            (0.0, 0)
        };
        let [sx, _] = self.st.rd(|s| s.shake_offset);
        self.st.borrow_mut().shake_offset = [sx, y];
        self.cc().set_camera_position_tweak_add(fx + bias[0], y.to_f32_lossy() + bias[1]);
        dc.set_view_update_reason(0);
        self.st.borrow_mut().in_translated_update = false;
        crate::port_zoom_perf::flush_marked();
        if let Some(t0) = perf_t0 {
            let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
            if total_ms >= 15.0 {
                let rest_ms = (total_ms - perf_q_ms - perf_static_ms).max(0.0);
                eprintln!(
                    "avenue: draw3d-spike {total_ms:.1} ms (queue={perf_q_ms:.1} static={perf_static_ms:.1} rest={rest_ms:.1} full={perf_full} qlen={perf_qlen})"
                );
            }
        }
        true
    }
}

impl Serializable for Render3D {
    fn write(&self, stream: &dyn OStream) -> bool {
        self.write_impl(stream)
    }
    fn read(&self, stream: &dyn IStream) -> bool {
        self.read_impl(stream)
    }
    framework::gzclsid! {
        /// The class ID is 0xe9c622d8.
        return CLSID_3_D_RENDER
    }
}

/// The Render3DInterface slots: they delegate to the methods above (`ClearViewport`, `PickTerrain` and
/// the ray Pick still pending, see their messages).
impl Render3DInterface for Render3D {
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Stores the map scale factor.
    fn set_map_scale_factor(&self, scale: i32) {
        self.st.borrow_mut().map_scale_factor = scale;
    }
    fn set_graphic_system(&self, graphic_system: Option<&Rc<dyn GraphicSystem2Interface>>) {
        self.set_graphic_system_impl(graphic_system);
    }
    fn set_g_driver(&self, g_driver: Option<&Rc<dyn GDriverInterface>>) {
        self.set_g_driver_impl(g_driver);
    }
    /// Returns the view utilities object held by this render.
    fn get_view_utilities(&self) -> Option<Rc<ViewUtilities>> {
        self.view_utilities_obj.borrow().clone().map(|v| v as Rc<ViewUtilities>)
    }
    /// Returns the lighting manager held by this render.
    fn get_lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>> {
        self.lighting_manager.borrow().clone()
    }
    /// Returns the draw context field.
    fn get_draw_context(&self) -> Option<Rc<DrawContext>> {
        self.draw_context_obj.borrow().clone()
    }
    /// Reads the viewport width and height fields.
    fn get_viewport_size(&self, out_width: &mut u32, out_height: &mut u32) {
        *out_width = self.st.rd(|s| s.viewport_width).cast_unsigned();
        *out_height = self.st.rd(|s| s.viewport_height).cast_unsigned();
    }
    /// Sets the viewport size, updating the stored viewport fields and the second pair of size fields.
    fn set_viewport_size(&self, width: u32, height: u32) {
        self.st.borrow_mut().viewport_width = width.cast_signed();
        self.st.borrow_mut().viewport_height = height.cast_signed();
        let mut r = self.st.rd(|s| s.viewport_rect);
        r[2] = width.cast_signed();
        r[3] = height.cast_signed();
        self.st.borrow_mut().viewport_rect = r;
    }
    /// Stores the subpixel image bias x and y values.
    fn set_subpixel_image_bias(&self, x: f32, y: f32) {
        self.st.borrow_mut().subpixel_bias = [x, y];
    }
    /// Returns the camera field.
    fn get_camera(&self) -> Option<Rc<std::cell::RefCell<Camera>>> {
        self.camera_obj.borrow().clone()
    }
    fn set_camera(&self, camera: Option<&Rc<std::cell::RefCell<Camera>>>) {
        *self.camera_obj.borrow_mut() = camera.cloned();
        self.set_camera_obj(camera.map(camera_from_any));
    }
    /// Returns the camera control field.
    fn get_camera_control(&self) -> Option<Rc<CameraControlImpl>> {
        self.camera_control_obj.borrow().clone()
    }
    fn set_camera_control(&self, camera_control: Option<&Rc<CameraControlImpl>>) {
        self.set_camera_control_impl(camera_control);
    }
    /// Always returns null; no projection matrix entries are exposed.
    fn get_projection_matrix_entries(&self) -> *const f32 {
        std::ptr::null()
    }
    /// Always returns null; no view matrix entries are exposed.
    fn get_view_matrix_entries(&self) -> *const f32 {
        std::ptr::null()
    }
    /// Forces a full view update with code 10.
    fn force_full_redraw(&self) {
        self.do_full_view_update(10);
    }
    fn draw(&self) -> bool {
        self.draw_impl()
    }
    fn take_snapshot(&self, _flag: bool) -> Option<Rc<dyn BufferInterface>> {
        self.take_snapshot_impl()
    }
    fn take_snapshot_to_file(&self, out_string: &mut EngineString, overwrite: bool) -> bool {
        self.take_snapshot_to_file_impl(out_string, overwrite)
    }
    fn set_3d_camera_view(&self) {
        self.set_3d_camera_view_impl();
    }
    fn set_2d_camera_view(&self) {
        self.set_2d_camera_view_impl();
    }
    fn set_ui_camera_view(&self) {
        self.set_ui_camera_view_impl();
    }
    fn is_model_inserted(&self, model_instance: Option<&Rc<dyn ModelInstanceInterface>>) -> bool {
        self.is_model_inserted_impl(
            model_instance.expect("cSC43DRender::IsModelInserted: the original calls through null"),
        )
    }
    fn insert_model(&self, model_instance: Option<&Rc<dyn ModelInstanceInterface>>) -> bool {
        self.insert_model_impl(model_instance)
    }
    fn remove_model(&self, model_instance: Option<&Rc<dyn ModelInstanceInterface>>) -> bool {
        self.remove_model_impl(model_instance)
    }
    fn move_model(&self, model_instance: Option<&Rc<dyn ModelInstanceInterface>>) -> bool {
        self.move_model_impl(model_instance)
    }
    fn change_model(&self, model_instance: Option<&Rc<dyn ModelInstanceInterface>>, model_value: i32) -> bool {
        self.change_model_impl(model_instance, model_value)
    }
    fn add_view_object(&self, view_object: Option<&Rc<dyn ViewObject3DInterface>>, layer: i32, flags: u32) -> bool {
        self.add_view_object_impl(view_object, layer, flags)
    }
    fn remove_view_object(&self, view_object: Option<&Rc<dyn ViewObject3DInterface>>) -> bool {
        self.remove_view_object_impl(view_object)
    }
    fn find_view_object(&self, view_object: Option<&Rc<dyn ViewObject3DInterface>>) -> bool {
        self.find_view_object_impl(view_object)
    }
    /// Sets the zoom level, passing it to the camera control as a float.
    fn set_zoom(&self, zoom: i32) {
        self.cc().set_zoom(zoom.to_f32_lossy());
    }
    /// Zooms the camera control in.
    fn zoom_in(&self) {
        self.cc().zoom_in();
    }
    /// Zooms the camera control out.
    fn zoom_out(&self) {
        self.cc().zoom_out();
    }
    framework::delegate! { to self.cc();
        /// Sets the camera rotation through the camera control.
        /// `fn set_rotation(&self, a0: i32) -> bool;`
        fn set_rotation(&self, rotation: i32) -> bool;
        /// Rotates the camera left through the camera control.
        fn rotate_left(&self) -> bool;
        /// Rotates the camera right through the camera control.
        fn rotate_right(&self) -> bool;
    }
    /// Sets zoom and rotation together through the camera control.
    fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) {
        self.cc().set_zoom_and_rotation(zoom, rotation);
    }
    fn start_screen_shake(&self, intensity: f32, duration: f32) -> u32 {
        self.start_screen_shake_simple(intensity, duration)
    }
    fn start_screen_shake_description(&self, shake_description: &FxShakeDescription, vector: Option<&Vector2>) -> u32 {
        self.start_screen_shake_desc(shake_description, vector)
    }
    fn stop_screen_shake(&self, shake_id: u32) {
        self.stop_screen_shake_impl(shake_id);
    }
    /// Returns the camera shake offsets as pixel offsets in floats.
    fn get_shake_offsets(&self, out_x: &mut f32, out_y: &mut f32) {
        let [x, y] = self.st.rd(|s| s.shake_offset);
        *out_x = x.to_f32_lossy();
        *out_y = y.to_f32_lossy();
    }
    /// Resets a flag to 0 and copies the colour into the stored viewport clear colour.
    fn set_viewport_clear_color(&self, clear_color: &[f32; 4]) {
        self.st.borrow_mut().clear_color_applied = 0;
        self.st.borrow_mut().viewport_clear_color = *clear_color;
    }
    fn clear_viewport(&self, clear_flag: bool) {
        self.clear_viewport_impl(clear_flag);
    }
    fn clear_viewport_with_solid_color(&self, clear_color: &[f32; 4], clear_flag: bool, unused_flag: bool) {
        let _ = unused_flag;
        self.clear_viewport_with_solid_color_impl(clear_color, clear_flag);
    }
    fn draw_viewport_rectangle(&self, rz_rect: &IntRect, clear_color: &[f32; 4], draw_fill: bool, draw_border: bool) {
        self.draw_viewport_rectangle_impl(rect_ltrb(rz_rect), clear_color, draw_fill, draw_border);
    }
    fn draw_textured_viewport_rectangle(
        &self,
        rz_rect: &IntRect,
        texture_id: u32,
        alpha: f32,
        stretch: bool,
        wrap: bool,
    ) {
        self.draw_textured_viewport_rectangle_impl(rect_ltrb(rz_rect), texture_id, alpha, stretch, wrap);
    }
    /// Sets the background picture enable flag.
    fn enable_background_picture(&self, enabled: bool) {
        self.st.borrow_mut().background_picture_enabled = enabled;
    }
    /// Returns the background picture buffer; when a flag pointer is given, also writes the flag through it.
    fn get_background_picture(&self, out_background_flag: Option<&mut bool>) -> Option<Rc<dyn BufferInterface>> {
        if let Some(p) = out_background_flag {
            *p = self.st.rd(|s| s.background_flag);
        }
        self.background_picture.borrow().clone()
    }
    fn set_background_picture(&self, buffer: Option<&Rc<dyn BufferInterface>>, background_picture: bool) -> bool {
        self.set_background_picture_impl(buffer, background_picture)
    }
    fn set_background_picture_texture(&self, texture_id: u32, offset_x: i32, offset_y: i32, tiled: bool) -> bool {
        self.set_background_picture_texture_impl(texture_id, offset_x, offset_y, tiled)
    }
    /// Sets the transparent background flag.
    fn enable_transparent_background(&self, transparent: bool) {
        self.st.borrow_mut().transparent_background = transparent;
    }
    /// Returns whether the backing store is enabled.
    fn get_backing_store_enabled(&self) -> bool {
        with_driver_statics(|s| s.backing_store_enabled)
    }
    /// Enables the backing store only when a backing store framebuffer is available.
    fn set_backing_store_enabled(&self, enabled: bool) {
        with_driver_statics(|s| {
            let v = s.backing_store_fbo != 0 && enabled;
            if s.backing_store_enabled != v {
                s.backing_store_enabled = v;
            }
        });
    }
    /// Marks the render system as borrowed and returns true.
    fn borrow_render_system(&self) -> bool {
        self.st.borrow_mut().render_system_borrowed = true;
        true
    }
    fn return_render_system(&self) -> bool {
        self.return_render_system_impl()
    }
    fn pick_terrain(
        &self,
        ray_origin: &[f32; 3],
        ray_dir: &[f32; 3],
        out_hit: &mut [f32; 3],
        use_screen_space: bool,
        ignore_water: bool,
    ) -> bool {
        self.pick_terrain_impl(ray_origin, ray_dir, out_hit, use_screen_space, ignore_water)
    }
    fn pick_terrain_screen(
        &self,
        screen_x: i32,
        screen_y: i32,
        out_hit: &mut [f32; 3],
        use_screen_space: bool,
        ignore_water: bool,
    ) -> bool {
        self.pick_terrain_screen_impl(screen_x, screen_y, out_hit, use_screen_space, ignore_water)
    }
    fn pick_terrain_always(
        &self,
        ray_origin: &[f32; 3],
        ray_dir: &[f32; 3],
        out_hit: &mut [f32; 3],
        ignore_water: bool,
    ) -> bool {
        self.pick_terrain_always_impl(ray_origin, ray_dir, out_hit, ignore_water)
    }
    fn pick_terrain_always_screen(
        &self,
        screen_x: i32,
        screen_y: i32,
        out_hit: &mut [f32; 3],
        ignore_water: bool,
    ) -> bool {
        self.pick_terrain_always_screen_impl(screen_x, screen_y, out_hit, ignore_water)
    }
    fn pick(
        &self,
        x: i32,
        y: i32,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        out_model_instance: &mut Option<Rc<dyn ModelInstanceInterface>>,
    ) -> bool {
        self.pick_impl(x, y, occupant_filter, out_model_instance)
    }
    fn pick_ray(
        &self,
        x: i32,
        y: i32,
        origin: &[f32; 3],
        direction: &[f32; 3],
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        out_model_instance: &mut Option<Rc<dyn ModelInstanceInterface>>,
    ) -> bool {
        self.pick_ray_impl(x, y, origin, direction, occupant_filter, out_model_instance)
    }
    /// Always returns false; no models are reported in the volume.
    fn get_models_in_volume(
        &self,
        bounding_box: &BoundingBox,
        out_values: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        out_models_in_volume: &mut u32,
    ) -> bool {
        let _ = (bounding_box, out_values, out_models_in_volume);
        false
    }
    fn is_model_visible(
        &self,
        model_instance: Option<&Rc<dyn ModelInstanceInterface>>,
        frustum_type: FrustumType,
    ) -> bool {
        self.is_model_visible_impl(model_instance, frustum_type.0)
    }
    fn is_model_visible_grid_element(&self, grid_element: &GridElement3D, frustum_type: FrustumType) -> bool {
        self.is_grid_element_visible_impl(grid_element, frustum_type.0)
    }
    /// Returns the view fog enabled flag.
    fn get_view_fog_enabled(&self) -> bool {
        self.st.rd(|s| s.view_fog_enabled)
    }
    /// Sets view fog enabled. When the value changes, stores it and forces a full redraw. Always returns true.
    fn set_view_fog_enabled(&self, view_fog_enabled: bool) -> bool {
        if self.st.rd(|s| s.view_fog_enabled) == view_fog_enabled {
            return true;
        }
        self.st.borrow_mut().view_fog_enabled = view_fog_enabled;
        Render3DInterface::force_full_redraw(self);
        true
    }
    /// Returns the lighting enabled flag.
    fn get_lighting_enabled(&self) -> bool {
        self.st.rd(|s| s.lighting_enabled)
    }
    /// Sets lighting enabled. On a change, forces a full redraw before storing the new value. Always returns true.
    fn set_lighting_enabled(&self, lighting_enabled: bool) -> bool {
        if self.st.rd(|s| s.lighting_enabled) == lighting_enabled {
            return true;
        }
        Render3DInterface::force_full_redraw(self);
        self.st.borrow_mut().lighting_enabled = lighting_enabled;
        true
    }
    /// Writes the first statistics string from a set of counters and a profiling time formatted to one decimal place.
    fn get_stats_string1(&self, out_string: &mut EngineString) {
        *out_string = EngineString::from_str(&self.stats_string1());
    }
    /// Writes the second statistics string from ten further counters.
    fn get_stats_string2(&self, out_string: &mut EngineString) {
        *out_string = EngineString::from_str(&self.stats_string2());
    }
}

// ---- R-O1-05b ----

/// Computes the viewport z plane used to build model sort keys. From the z values of the origin and three unit points, it returns (z(x) - z0, z(y) - z0, z(z) - z0, z0 + 1).
pub fn compute_viewport_z_projection(vu: &dyn RenderViewUtilities) -> [f32; 4] {
    let z0 = vu.project_point_to_viewport_z(&[0.0, 0.0, 0.0]);
    let zx = vu.project_point_to_viewport_z(&[1.0, 0.0, 0.0]);
    let zy = vu.project_point_to_viewport_z(&[0.0, 1.0, 0.0]);
    let zz = vu.project_point_to_viewport_z(&[0.0, 0.0, 1.0]);
    [zx - z0, zy - z0, zz - z0, z0 + 1.0]
}

/// Sort key for a model's bounding box. Takes the viewport z of the box's far corner along the plane (centre plus half the projected extent), multiplies by 65535, and rounds using the float add-magic trick. The operation order is fixed.
fn model_sort_key(b: &BoundingBox, z: &[f32; 4]) -> u32 {
    let (mn, mx) = (bbox_min(b), bbox_max(b));
    let (max_x, min_x, min_y, max_y, min_z, max_z) = (mx[0], mn[0], mn[1], mx[1], mn[2], mx[2]);
    let mid_x = f32::midpoint(min_x, max_x);
    let mid_y = f32::midpoint(min_y, max_y);
    let mid_z = f32::midpoint(min_z, max_z);
    let ext_x = max_x - min_x;
    let ext_y = max_y - min_y;
    let ext_z = max_z - min_z;
    let dot_xy = mid_x * z[0] + mid_y * z[1];
    let centre_z = mid_z * z[2] + dot_xy + z[3];
    let abs_x = (ext_x * z[0]).abs();
    let abs_xy = (ext_y * z[1]).abs() + abs_x;
    let key_f = (f32::midpoint((ext_z * z[2]).abs(), abs_xy) + centre_z) * 65535.0f32 + 12582912.0f32;
    key_f.to_bits().wrapping_sub(0x4b40_0000)
}

/// The priority `GetSortValue` gives, folded into the key: `(p << 16) + (p & 0xffff0000)`.
fn add_sort_value(key: u32, p: u32) -> u32 {
    key.wrapping_add((p << 16).wrapping_add(p & 0xffff_0000))
}

/// The `GridElement3D` behind a quadrant's element.
fn grid_data(e: &::av_lib::quad_grid::GridElementRef) -> Option<&dyn av_iface::GridElement3DInterface> {
    e.as_3d_grid_element()
}

/// A model sort list: ModelSortElement with `model` as the index into `models` (the sorter
/// only reads the key, so the order is the original's).
#[derive(Default)]
struct SortList {
    elements: Vec<crate::model_sort::ModelSortElement>,
    models: Vec<Rc<dyn ModelInstanceInterface>>,
}

/// The lists of the dynamic view draw: the plain, flag 0x100 and flag 1 sort lists, then the overlays.
#[derive(Default)]
struct DynamicDrawScratch {
    lists: [SortList; 3],
    overlays: Vec<::av_lib::quad_grid::GridElementRef>,
}

impl DynamicDrawScratch {
    /// Drops every reference the draw took, in the order the draw's local lists used to go out of scope (the overlays,
    /// then each sort list's keys and models in turn), keeping the storage for the next frame.
    fn release(&mut self) {
        self.overlays.clear();
        for list in &mut self.lists {
            list.elements.clear();
            list.models.clear();
        }
    }
}

impl SortList {
    fn push(&mut self, model: Rc<dyn ModelInstanceInterface>, key: u32) {
        let i = self.models.len() as u64;
        self.models.push(model);
        self.elements.push(crate::model_sort::ModelSortElement { model: i, key, extra: 0 });
    }
    fn model(&self, k: usize) -> Rc<dyn ModelInstanceInterface> {
        self.models[self.elements[k].model.wrap::<usize>()].clone()
    }
}

/// Draws the sorted list `lists[0]` in up to 12 passes, starting at pass 0: a model that answers 2 is kept, with its
/// key, for the next pass, and the drawing stops once a pass leaves nothing behind. `doomed` is asked before each
/// model and stops the drawing when it answers true.
fn draw_sorted_passes(dc: &dyn RenderDrawContext, lists: &mut [SortList; 2], doomed: &dyn Fn() -> bool) {
    dc.set_pass(0);
    let mut cur = 0usize;
    loop {
        let n = lists[cur].elements.len();
        for k in 0..n {
            if doomed() {
                return;
            }
            let model = lists[cur].model(k);
            if dc.draw_model(&model, false) == 2 {
                let key = lists[cur].elements[k].key;
                lists[1 - cur].push(model, key);
            }
        }
        lists[cur] = SortList::default();
        cur = 1 - cur;
        let pass = dc.pass().wrapping_add(1);
        dc.set_pass(pass);
        if lists[cur].elements.is_empty() || pass >= 12 {
            return;
        }
    }
}

/// This exists only in Avenue: draws `models`, which are in no quadrant of the open city (the saved occupants of a
/// neighbouring tile), exactly as the static view draws its own: each keyed by its world bounds against the viewport
/// z plane `z` plus its sort value, sorted front to back, then drawn in the same passes.
pub fn draw_model_list(dc: &dyn RenderDrawContext, models: &[Rc<dyn ModelInstanceInterface>], z: &[f32; 4]) {
    if models.is_empty() {
        return;
    }
    let mut lists = [SortList::default(), SortList::default()];
    for model in models {
        let mut bounds = BoundingBox::default();
        model.get_world_bounds(&mut bounds);
        let mut p = 0u32;
        model.get_sort_value(&mut p);
        lists[0].push(model.clone(), add_sort_value(model_sort_key(&bounds, z), p));
    }
    crate::model_sort::sort_front_to_back(&mut lists[0].elements);
    draw_sorted_passes(dc, &mut lists, &|| false);
}

/// The quadrants a draw walks: `GetQuadrantsOfScreenRect`, then every element seen first in this
/// range (`((x - 1 - e.x1) | (x - x0 - 1)) & ((y - 1 - e.y1) | (y - y0 - 1)) < 0`).
fn first_in_range(x: i32, y: i32, x0: i32, y0: i32, ge: &::av_lib::quad_grid::GridElementBase) -> bool {
    let a = (x.wrapping_sub(1).wrapping_sub(ge.x1.get())) | (x.wrapping_sub(x0).wrapping_sub(1));
    let b = (y.wrapping_sub(1).wrapping_sub(ge.y1.get())) | (y.wrapping_sub(y0).wrapping_sub(1));
    (a & b) < 0
}

impl Render3D {
    /// Updates the visible terrain centre and half size in the view utilities. Terrain is picked through the render interface's terrain pick.
    pub fn update_visible_terrain_metrics(&self) {
        self.update_visible_terrain_metrics_with(&mut |x, y, out| {
            Render3DInterface::pick_terrain_screen(self, x, y, out, true, false);
        });
    }

    /// Body of the terrain metrics update, using `pick(x, z, out)` for terrain picks. The pick's result is ignored.
    /// 1. Calls the terrain minimum-height query first, ignoring its result.
    /// 2. Takes five picks (centre, and +/-100 in x and y), with output buffers pre-filled with zero. A pick counts when its y is greater than 1.0; the x, y, z of counted picks are summed.
    /// 3. If n > 0: the centre is the sum divided by n. The half size is the larger of the x and z distances to the centre, from a pick at the viewport corner (width, height).
    /// 4. If n == 0: walks the vertex grid, taking the first and last rows every 4th vertex and only the ends of the rows between (step of the cell count divided by four when maxI > 1). Each vertex's altitude is projected to the viewport, and the on-screen vertex nearest the viewport centre wins (strict comparison). Half size is (16 << zoom) / 2 if any vertex was on screen, else 1.0.
    /// 5. The rectangle is centre +/- half size, at least 1 wide. The centre is clipped to the city and then clamped to [0, city size].
    pub fn update_visible_terrain_metrics_with(&self, pick: &mut dyn FnMut(i32, i32, &mut [f32; 3])) {
        const K_ZERO: f32 = 0.0; // Float constant zero.
        const K_ONE: f32 = 1.0; // Float constant one.
        let terrain = self.terrain.borrow().clone().expect("cSC43DRender +0x290 is null");
        terrain.min_height();
        let vu = self.vu();
        let (w, h) = (self.st.rd(|s| s.viewport_width), self.st.rd(|s| s.viewport_height));
        let (cx, cy) = (w / 2, h / 2);
        let mut corner = [K_ZERO; 3];
        let (mut sx, mut sy, mut sz) = (K_ZERO, K_ZERO, K_ZERO);
        let mut n = 0i32;
        for (x, y) in [(cx, cy), (cx + 100, cy), (cx, cy + 100), (cx - 100, cy), (cx, cy - 100)] {
            let mut p = [K_ZERO; 3];
            pick(x, y, &mut p);
            if p[1] > 1.0 {
                // The first pick is added to zero; later picks are added to the running sum.
                sx += p[0];
                sy += p[1];
                sz += p[2];
                n += 1;
            }
        }
        let mut m = vu.visible_terrain_metrics();
        if n != 0 {
            let inv = K_ONE / n.to_f32_lossy();
            m[0] = sx * inv;
            m[1] = sy * inv;
            m[2] = sz * inv;
            vu.set_visible_terrain_metrics(m);
            pick(w, h, &mut corner);
            m = vu.visible_terrain_metrics();
            let dx = (corner[0] - m[0]).abs();
            let dz = (corner[2] - m[2]).abs();
            m[3] = if dz > dx { dz } else { dx };
        } else {
            let half = [w / 2, h / 2];
            let (fcx, fcy) = (half[0].to_f32_lossy(), half[1].to_f32_lossy());
            let nx = terrain.cell_count_x() / 4;
            let nz = terrain.cell_count_z() / 4;
            let max_i = nx.max(0);
            let max_j = nz.max(0);
            let (mut i, mut j, mut step) = (0i32, 0i32, 1i32);
            let mut best = [0.0f32; 3];
            let mut best_d = f32::MAX; // Initial best distance: the largest finite f32.
            let mut found = false;
            let mut first = true;
            loop {
                if first {
                    first = false;
                } else {
                    i += step;
                    if i > max_i {
                        if j >= max_j {
                            break;
                        }
                        j += 1;
                        step = if max_i > 1 { nx } else { 1 };
                        if j >= max_j {
                            step = 1;
                        }
                        i = 0;
                    }
                }
                let x = (i << 6).to_f32_lossy();
                let y = terrain.get_altitude_at_vertex(i * 4, j * 4);
                let z = (j << 6).to_f32_lossy();
                let mut p = [x, y, z];
                vu.project_point_to_viewport_coordinates(&mut p);
                if p[0] > 0.0 && w.to_f32_lossy() > p[0] && p[1] > 0.0 && h.to_f32_lossy() > p[1] {
                    let ddx = p[0] - fcx;
                    let ddy = p[1] - fcy;
                    let d = ddy * ddy + ddx * ddx;
                    found = true;
                    if best_d > d {
                        best = [x, y, z];
                        best_d = d;
                    }
                }
            }
            m[0] = best[0];
            m[1] = best[1];
            m[2] = best[2];
            m[3] = if found { (16i32.wrapping_shl(vu.zoom().cast_unsigned()) / 2).to_f32_lossy() } else { 1.0 };
        }
        // Layout of the half-size and bounds slots: [3] half size, [4] min x, [5] min z, [6] max x, [7] max z.
        m[4] = m[0] - m[3];
        m[6] = m[0] + m[3];
        m[5] = m[2] - m[3];
        m[7] = m[2] + m[3];
        if m[4] >= m[6] {
            m[6] = m[4] + 1.0;
        }
        if m[5] >= m[7] {
            m[7] = m[5] + 1.0;
        }
        vu.set_visible_terrain_metrics(m);
        let mut c = [m[0], m[1], m[2]];
        vu.clip_world_position_to_city_position(&mut c);
        m = vu.visible_terrain_metrics();
        m[0] = c[0];
        m[1] = c[1];
        m[2] = c[2];
        if 0.0 > m[4] {
            m[4] = 0.0;
        }
        if 0.0 > m[5] {
            m[5] = 0.0;
        }
        let [sxz, szz] = self.st.rd(|s| s.city_size);
        if m[6] >= sxz {
            m[6] = sxz;
        }
        if m[7] >= szz {
            m[7] = szz;
        }
        // Exists only in Avenue (live play): a Free / Orthographic camera loads models over all it
        // sees, not only around the picked focus.
        if let Some(r) = self.port_load_rect() {
            m[4..8].copy_from_slice(&r);
        }
        vu.set_visible_terrain_metrics(m);
    }

    /// Exists only in Avenue (live play): the model-load rectangle `[min_x, min_z, max_x, max_z]` of
    /// a Free / Orthographic camera: what it sees through its frustum cut by the altitude slab
    /// ([`crate::view_utilities::ViewUtilities::port_visible_region`]), cut to the city. None in
    /// Classic, in deterministic runs and when the cut is empty: the original rectangle around the
    /// focus is kept.
    pub fn port_load_rect(&self) -> Option<[f32; 4]> {
        if framework::clock::deterministic() {
            return None;
        }
        let cell = self.view_utilities_obj.borrow().clone()?;
        let vu = cell.borrow();
        vu.port_camera_view_proj?;
        let r = port_clip_region_to_city(&vu.port_visible_region()?, self.st.rd(|s| s.city_size));
        (r[0] <= r[2] && r[1] <= r[3]).then_some(r)
    }

    /// Exists only in Avenue (live play): whether this frame skips saving the backing store: its
    /// static draw saw a Free / Orthographic camera move. Such a camera redraws its whole view on
    /// every frame it moves, so the saved pixels would never be restored; the first still frame
    /// redraws (a replay) and saves them. Never in Classic or in deterministic runs.
    pub fn port_skip_backing_store_save(&self) -> bool {
        !framework::clock::deterministic()
            && self.port_camera_mode() != CameraMode::Classic
            && self.st.rd(|s| s.port_static_camera_moved)
    }

    /// Exists only in Avenue (live play): the distance from a perspective port camera's eye past
    /// which nothing is seen: the host's cutoff ([`set_port_view_cutoff`]), else the end of the
    /// renderer's linear fog when the fog is on. None for Classic and orthographic cameras and in
    /// deterministic runs.
    pub fn port_view_cutoff(&self) -> Option<f32> {
        if framework::clock::deterministic() {
            return None;
        }
        let vp = self.view_utilities_obj.borrow().as_ref().and_then(|c| c.borrow().port_camera_view_proj)?;
        port_perspective_eye(&vp)?;
        PORT_VIEW_CUTOFF.with(Cell::get).or_else(|| {
            let end = self.st.rd(|s| s.fog_range)[1];
            (self.st.rd(|s| s.view_fog_enabled) && end.is_finite() && end > 0.0).then_some(end)
        })
    }

    /// Exists only in Avenue (live play): `region` (`[min_x, min_z, max_x, max_z]`) cut to the
    /// ground square of half side the view cutoff ([`Self::port_view_cutoff`]) around a perspective
    /// port camera's eye, the square the dynamic view also stops at; `region` itself without a
    /// cutoff. The cut may be empty (an inverted rectangle).
    fn port_clip_to_view_cutoff(&self, region: [f32; 4]) -> [f32; 4] {
        let Some(d) = self.port_view_cutoff() else { return region };
        let vp = self.view_utilities_obj.borrow().as_ref().and_then(|c| c.borrow().port_camera_view_proj);
        let Some(eye) = vp.as_ref().and_then(port_perspective_eye) else { return region };
        [region[0].max(eye[0] - d), region[1].max(eye[2] - d), region[2].min(eye[0] + d), region[3].min(eye[2] + d)]
    }

    /// Exists only in Avenue: the container rectangle the dynamic view walks: the visible one
    /// ([`Self::get_visible_container_rect`]), and in live play with a perspective port camera only
    /// its part within the nearer of the view cutoff ([`Self::port_view_cutoff`]) and the vehicle
    /// fade distance ([`set_port_vehicle_fade_distance`]) of the eye: the ground square of that
    /// half side around the eye, through the altitude slab, converted as model bounds are. Nothing
    /// past either is seen, and at a low pitch the visible rectangle is the whole city.
    pub fn port_dynamic_view_rect(&self) -> [f32; 4] {
        let full = self.get_visible_container_rect(2);
        if framework::clock::deterministic() {
            return full;
        }
        let Some(cell) = self.view_utilities_obj.borrow().clone() else { return full };
        let Some(eye) = cell.borrow().port_camera_view_proj.as_ref().and_then(port_perspective_eye) else {
            return full;
        };
        let fade = PORT_VEHICLE_FADE.with(Cell::get);
        let Some(d) = [fade, self.port_view_cutoff()].into_iter().flatten().reduce(f32::min) else { return full };
        let vu = cell.borrow();
        let [y0, y1] = vu.port_camera_slab;
        let ri = (vu.rotation & 3).wrap::<usize>();
        let (ox, oy) = (self.st.rd(|s| s.container_offset_x)[ri], self.st.rd(|s| s.container_offset_y)[ri]);
        let mut r = [f32::MAX, f32::MAX, -f32::MAX, -f32::MAX];
        for y in [y0, y1] {
            for (x, z) in [(-d, -d), (d, -d), (-d, d), (d, d)] {
                let mut q = [eye[0] + x, y, eye[2] + z];
                vu.project_point_to_fixed_view_coordinates(&mut q);
                let (cx, cy) = (ox + q[0], oy - q[1]);
                r = [r[0].min(cx), r[1].min(cy), r[2].max(cx), r[3].max(cy)];
            }
        }
        let c = [full[0].max(r[0] - 2.0), full[1].max(r[1] - 2.0), full[2].min(r[2] + 2.0), full[3].min(r[3] + 2.0)];
        if c[0] <= c[2] && c[1] <= c[3] { c } else { full }
    }

    /// Saves the whole viewport to the backing store.
    /// Right after a zoom (`g_MacJustZoomed`) with shake offsets set, it first saves once with the offsets zeroed, restores them and clears the flag.
    pub fn save_backing_store_all(&self) -> bool {
        if crate::camera_control::mac_just_zoomed() {
            let s = self.st.rd(|s| s.shake_offset);
            if s != [0, 0] {
                self.st.borrow_mut().shake_offset = [0, 0];
                self.save_backing_store(0, 0, self.st.rd(|s| s.viewport_width), self.st.rd(|s| s.viewport_height));
                self.st.borrow_mut().shake_offset = s;
                crate::camera_control::set_mac_just_zoomed(false);
            }
        }
        self.save_backing_store(0, 0, self.st.rd(|s| s.viewport_width), self.st.rd(|s| s.viewport_height))
    }

    /// The (zoom, rotation) pair a view message carries in its data slot `n`.
    fn view_state(msg: &framework::message2::MessageRef, n: usize) -> [i32; 2] {
        let p = msg.get_data(n).wrap::<usize>() as *const i32;
        // SAFETY: the sender (View3DWin) puts a pointer to its live (zoom, rotation) pair in
        // the void slot for the length of the Send, as the original reads it (GetVoid1/GetVoid2).
        let zoom = unsafe { *p };
        // SAFETY: as above, the rotation int follows the zoom int.
        let p1 = unsafe { p.add(1) };
        // SAFETY: as above.
        let rot = unsafe { *p1 };
        [zoom, rot]
    }

    /// Always returns true.
    pub fn do_message_impl(&self, msg: &framework::message2::MessageRef) -> bool {
        match msg.get_type() {
            <msg::EffectsParsed as MessageId>::ID => {
                let o = self.options.borrow().clone().expect("cSC43DRender +0x88 is null");
                self.partial_backing_store_allowed.set(self.st.rd(|s| s.backing_store_usable) && !o.f7d0());
                let z = self.dc().zoom();
                self.set_backing_store_enabled(z < o.backing_store_max_zoom());
                return true;
            }
            <msg::ViewRotated as MessageId>::ID => {
                let cc = self.camera_control.borrow().clone().expect("cSC43DRender +0xe0 is null");
                let f = cc.position_fields();
                let dx = f[0] - f[2];
                let dy = f[1] - f[3];
                let ix = (dx + 12582912.0f32).to_bits().cast_signed();
                let iy = (dy + 12582912.0f32).to_bits().cast_signed();
                self.st.borrow_mut().camera_move_x =
                    ix.wrapping_add(self.st.rd(|s| s.camera_move_x)).wrapping_sub(0x4b40_0000);
                self.st.borrow_mut().camera_move_y =
                    iy.wrapping_add(self.st.rd(|s| s.camera_move_y)).wrapping_sub(0x4b40_0000);
                self.st.borrow_mut().dirty_frame_counter = self.st.rd(|s| s.dirty_frame_counter).wrapping_add(1);
                return true;
            }
            <msg::ViewChangeCamera as MessageId>::ID => {
                if self.terrain.borrow().is_some() {
                    self.update_visible_terrain_metrics();
                    return true;
                }
            }
            <msg::FlushBufferCaches as MessageId>::ID => {
                let buf = self.background_picture.borrow().clone();
                let Some(buf) = buf else { return true };
                if self.st.rd(|s| s.background_texture) == 0 {
                    return true;
                }
                let flag = self.st.rd(|s| s.background_flag);
                self.set_background_picture_impl(None, false);
                self.set_background_picture_impl(Some(&buf), flag);
                return true;
            }
            <msg::PostViewRefresh as MessageId>::ID if msg.get_data(1) != 0 => {
                // Camera updates (post-view-change message 4, which always carries the camera
                // control's zoom pointers, so `data1 != 0`) leave the static city unchanged in
                // every camera mode: the retained static scenes stay valid and the redraw replays
                // them. `MSG_NIGHT_CHANGE_DONE` shares the id with `data1 == 0` and falls through
                // to mark every slot stale in every camera mode: the buildings were just lit for
                // night or day.
                self.port_camera_full_view_update(|| self.force_full_redraw());
                return true;
            }
            <msg::GdriverDeviceRestored as MessageId>::ID | <msg::PostViewRefresh as MessageId>::ID => {
                self.force_full_redraw();
                return true;
            }
            <msg::TerrainRedisplayed as MessageId>::ID => {
                // Dropped while a resident zoom's swap catches up (see
                // `port_terrain_redisplay_suppressed`):
                // no dirty rectangle, no slot classified.
                if self.port_terrain_redisplay_suppressed() {
                    let mut st = self.st.rd(|s| s.port_swap_stats);
                    st.terrain_suppressed = st.terrain_suppressed.saturating_add(1);
                    self.st.borrow_mut().port_swap_stats = st;
                    return true;
                }
            }
            <msg::ViewChanged as MessageId>::ID => {
                let old = Self::view_state(msg, 1);
                let new = Self::view_state(msg, 2);
                self.st.borrow_mut().camera_move_x = 0;
                self.st.borrow_mut().camera_move_y = 0;
                if old[0] != new[0] {
                    let _perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::Render);
                    crate::port_zoom_perf::mark(new[0]);
                    self.do_view_zoom_change3(old[0], old[1], new[0], new[1]);
                }
                if old[1] == new[1] || self.model_change_queue.borrow().is_empty() {
                    return true;
                }
                self.process_model_change_queue();
                return true;
            }
            <msg::ExemplarChanged as MessageId>::ID => {
                self.read_properties();
                return true;
            }
            <msg::PostViewZoom as MessageId>::ID => {
                let old = Self::view_state(msg, 1);
                let new = Self::view_state(msg, 2);
                if old[1] != new[1] {
                    self.do_view_rotation_change2(old[0], old[1], new[0], new[1]);
                }
                return true;
            }
            <msg::CityPostInit as MessageId>::ID => {
                if let Some(city) = ctx().try_city() {
                    let (x, z) = (city.size_x(), city.size_z());
                    self.st.borrow_mut().city_size = [x, z];
                    self.vu().set_city_size(x, z);
                    self.fit_map_scale_to_city(x, z);
                }
                let had = self.terrain.borrow().clone();
                match had {
                    None => {
                        let t = ctx().terrain();
                        *self.terrain.borrow_mut() = Some(t.clone());
                        t.do_post_city_init();
                    }
                    Some(t) => t.do_post_city_init(),
                }
                let t = self.terrain.borrow().clone().expect("cSC43DRender +0x290");
                if self.terrain_view.borrow().is_none()
                    && let Some(v) = t.get_view()
                {
                    let tv = framework::concrete_slot::role_of::<dyn ViewObject3DInterface, _>(&v);
                    if let Some(tv) = tv {
                        *self.terrain_view.borrow_mut() = Some(tv);
                    }
                }
                self.dc().set_terrain(Some(t.clone()), t.get_view());
                self.update_visible_terrain_metrics();
                return true;
            }
            _ => return true,
        }
        // 0x870bc918 (and 0x4a9f2ffe without terrain): the changed terrain cells as a dirty rectangle.
        let t = self.terrain.borrow().clone();
        let Some(t) = t else { return true };
        if !t.is_initialized() {
            return true;
        }
        let px = msg.get_data(1).trunc::<u32>();
        let py = msg.get_data(2).trunc::<u32>();
        let pz = msg.get_data(3).trunc::<u32>();
        let pw = msg.get_data(4).trunc::<i32>();
        let count = t.cell_width();
        let min = [
            ((px >> 16).cast_signed().to_f32_lossy()) * count,
            (pz >> 16).cast_signed().to_f32_lossy(),
            ((py >> 16).cast_signed().to_f32_lossy()) * count,
        ];
        let max = [
            ((px & 0xffff).to_f32_lossy()) * count,
            (pz & 0xffff).to_f32_lossy(),
            ((py & 0xffff).to_f32_lossy()) * count,
        ];
        let mut lo = [0i32; 2];
        let mut hi = [0i32; 2];
        self.vu().project_bounding_box_to_viewport_rectangle(&min, &max, &mut lo, &mut hi);
        let idx = if pw == 1 || pw == 2 || pw == 3 { 8 } else { 0 };
        let world = [min[0], min[1], min[2], max[0], max[1], max[2]];
        self.port_terrain_edit([lo[0], lo[1], hi[0], hi[1]], idx, Some(world));
        true
    }

    /// The shared tail of GetViewFrustumContainerRect/GetDrawFrustumContainerRect: both corners
    /// to fixed view coordinates, then moved by the rotation's container offsets.
    fn frustum_container_rect(&self, mut a: [f32; 3], mut b: [f32; 3]) -> [f32; 4] {
        let vu = self.vu();
        vu.project_point_from_viewport_coordinates_to_fixed_view_coordinates(&mut a);
        let (ox, oy) = (self.st.rd(|s| s.container_offset_x), self.st.rd(|s| s.container_offset_y));
        let r = vu.rotation().wrap::<usize>();
        a[0] += ox[r];
        a[1] = oy[r] - a[1];
        vu.project_point_from_viewport_coordinates_to_fixed_view_coordinates(&mut b);
        let r = vu.rotation().wrap::<usize>();
        let end_x = ox[r] + b[0];
        let end_y = oy[r] - b[1];
        [a[0], a[1], end_x, end_y]
    }

    /// Returns the viewport as the rectangle (0, 0)..(w, h) in container coordinates.
    /// The integer viewport size is converted to float.
    pub fn get_view_frustum_container_rect(&self) -> [f32; 4] {
        let s = self.vu().viewport_size();
        self.frustum_container_rect([0.0, 0.0, 0.0], [s[0].to_f32_lossy(), s[1].to_f32_lossy(), 0.0])
    }

    /// Returns the draw frustum's viewport rectangle in container coordinates, the same way.
    pub fn get_draw_frustum_container_rect(&self) -> [f32; 4] {
        let r = self.vu().draw_frustum_viewport_rect();
        self.frustum_container_rect(
            [r[0].to_f32_lossy(), r[1].to_f32_lossy(), 0.0],
            [r[2].to_f32_lossy(), r[3].to_f32_lossy(), 0.0],
        )
    }

    /// Types 0 and 1 select the draw frustum; any other value, including negative ones (the comparison is unsigned), selects the view frustum.
    /// Computed once, then clamped to [0, grid width - 1] in the cache.
    /// With a port camera (Free / Orthographic) both types come from [`Self::port_camera_container_rect`], the real camera's frustum, instead of the classic rotation's viewport corners (which clipped half a perspective view and every building of a yawed orthographic one).
    pub fn get_visible_container_rect(&self, ty: i32) -> [f32; 4] {
        let draw = (ty.cast_unsigned()) <= 1;
        let (cache, flag) = if draw {
            (&self.draw_frustum_rect, &self.draw_frustum_rect_valid)
        } else {
            (&self.view_frustum_rect, &self.view_frustum_rect_valid)
        };
        if flag.get() != 0 {
            return cache.get();
        }
        let mut r = if let Some(r) = self.port_camera_container_rect() {
            r
        } else if draw {
            self.get_draw_frustum_container_rect()
        } else {
            self.get_view_frustum_container_rect()
        };
        flag.set(1);
        r = self.port_grid_query_rect(r);
        if r[0] < 0.0 {
            r[0] = 0.0;
        }
        if r[1] < 0.0 {
            r[1] = 0.0;
        }
        let edge_x = -1.0f32 + self.st.rd(|s| s.quad_grid_width);
        if r[2] > edge_x {
            r[2] = edge_x;
        }
        let edge_y = self.st.rd(|s| s.quad_grid_width) + -1.0f32;
        if r[3] > edge_y {
            r[3] = edge_y;
        }
        cache.set(r);
        r
    }

    /// The container rectangle of what a port camera sees. The world points of its frustum cut by the altitude slab (the capture region during a retained-scene capture) are converted to container coordinates the same way model bounds are, then their bounding box grows by 2 units. `None` in Classic.
    fn port_camera_container_rect(&self) -> Option<[f32; 4]> {
        let cell = self.view_utilities_obj.borrow().clone()?;
        let vu = cell.borrow();
        let pts = vu.port_camera_slab_points()?;
        let ri = (vu.rotation & 3).wrap::<usize>();
        let (ox, oy) = (self.st.rd(|s| s.container_offset_x)[ri], self.st.rd(|s| s.container_offset_y)[ri]);
        let mut r = [f32::MAX, f32::MAX, -f32::MAX, -f32::MAX];
        for p in &pts {
            let mut q = *p;
            vu.project_point_to_fixed_view_coordinates(&mut q);
            let (x, y) = (ox + q[0], oy - q[1]);
            r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
        }
        if r[0] > r[2] || r[1] > r[3] {
            let w = self.st.rd(|s| s.quad_grid_width);
            return Some([0.0, 0.0, w, w]);
        }
        Some([r[0] - 2.0, r[1] - 2.0, r[2] + 2.0, r[3] + 2.0])
    }

    /// Draws a sort list in passes: each pass keeps the models that answered 2; stops when none is left (the list is emptied) or at pass 12 (returning true to stop all).
    fn draw_sort_list_passes(&self, dc: &dyn RenderDrawContext, list: &mut SortList) -> bool {
        let mut end = list.elements.len();
        loop {
            let mut w = 0;
            for r in 0..end {
                if dc.draw_model(&list.model(r), false) == 2 {
                    list.elements[w] = list.elements[r];
                    w += 1;
                }
            }
            let pass = dc.pass().wrapping_add(1);
            dc.set_pass(pass);
            if pass >= 12 {
                return true;
            }
            if w == 0 {
                break;
            }
            end = w;
        }
        list.elements.clear();
        false
    }

    /// Phase 1: every backing-store element (flag 8) of the visible quadrants goes into a sort list with its key plus `GetSortValue`, front to back. It is drawn in up to 12 passes; models that answer 2 go to a second list for the next pass.
    /// The lists are locals: both are emptied on entry and nothing else reads them here.
    pub fn draw_static_view(&self) {
        // Exists only in Avenue (mod shaders): the static models (buildings, props, flora, networks) cast the mod
        // shadows.
        let _class = graphic::wgpu_driver::tag_draws(graphic::wgpu_driver::DrawClass::Building);
        let dc = self.dc();
        dc.set_draw_phase(1);
        let rect = self.get_visible_container_rect(1);
        let z = compute_viewport_z_projection(&*self.vu());
        let mut lists = [SortList::default(), SortList::default()];
        // Exists only in Avenue: a tile part of a split retained scene draws only its own models.
        let owner = self.st.rd(|s| s.port_tile_owner);
        {
            let g = self.quad_grid.borrow();
            if let Some(g) = g.as_ref() {
                let (mut x0, mut y0, mut x1, mut y1) = (0, 0, 0, 0);
                g.get_quadrant_bounds_of_screen_rect(&rect_f(rect), &mut x0, &mut y0, &mut x1, &mut y1);
                let mut x = x0;
                while x <= x1 {
                    let mut y = y0;
                    while y <= y1 {
                        for e in g.quadrants[x.wrap::<usize>()][y.wrap::<usize>()].elements() {
                            let ge = e.grid_element();
                            if ge.flags() & 8 == 0 || !first_in_range(x, y, x0, y0, ge) {
                                continue;
                            }
                            let d = grid_data(e).expect("SC43DGridElement");
                            if let Some((layout, tile)) = owner
                                && layout.box_bit(&d.bounds()) != 1 << (1 + tile)
                            {
                                continue;
                            }
                            let model = d.model().expect("SC43DGridElement +0x20");
                            let mut key = model_sort_key(&d.bounds(), &z);
                            let mut p = 0u32;
                            model.get_sort_value(&mut p);
                            key = add_sort_value(key, p);
                            lists[0].push(model, key);
                        }
                        y += 1;
                    }
                    x += 1;
                }
            }
        }
        if owner.is_some() {
            self.st.borrow_mut().port_tile_models = lists[0].elements.len();
        }
        if !lists[0].elements.is_empty() {
            crate::model_sort::sort_front_to_back(&mut lists[0].elements);
        }
        draw_sorted_passes(&*dc, &mut lists, &|| self.port_prebuild_capture_doomed());
    }

    /// Phase 4: in the visible quadrants whose flag 1 is set, every element not in the backing store (or with flag 0x80) is sorted into lists. Plain elements go front to back with key plus `GetSortValue`. Flag 0x100 and flag 1 elements go back to front with key only. Flag 0x80 elements go to a separate list.
    /// The quadrant keeps flag 1 only while it has such elements.
    /// The three lists (plain, 0x100 and flag 1) are drawn in passes, with the pass counter running across them up to 12. Then the 0x80 ones are drawn with depth offset 4 and Draw(dc, true).
    /// Each quadrant hands over just those elements, in list order, without the walk reading its static ones
    /// (`QuadGrid::for_each_dynamic_element`). The lists keep their storage between frames and drop their references
    /// when the draw ends.
    pub fn draw_dynamic_view(&self) {
        // Exists only in Avenue (mod shaders): what moves is drawn every frame and stays out of the kept shadow map.
        let _class = graphic::wgpu_driver::tag_draws(graphic::wgpu_driver::DrawClass::Dynamic);
        let dc = self.dc();
        dc.set_draw_phase(4);
        let rect = self.port_dynamic_view_rect();
        let z = compute_viewport_z_projection(&*self.vu());
        let mut scratch = self.dynamic_draw_scratch.take();
        let DynamicDrawScratch { lists, overlays } = &mut scratch;
        {
            let mut g = self.quad_grid.borrow_mut();
            if let Some(g) = g.as_mut() {
                let (mut x0, mut y0, mut x1, mut y1) = (0, 0, 0, 0);
                g.get_quadrant_bounds_of_screen_rect(&rect_f(rect), &mut x0, &mut y0, &mut x1, &mut y1);
                let mut x = x0;
                while x <= x1 {
                    let mut y = y0;
                    while y <= y1 {
                        let (xi, yi) = (x.wrap::<usize>(), y.wrap::<usize>());
                        let q = &g.quadrants[xi][yi];
                        if !q.elements().is_empty() && q.flags & 1 != 0 {
                            let visited = g.for_each_dynamic_element(xi, yi, |e| {
                                let ge = e.grid_element();
                                let fa = ge.flags();
                                if first_in_range(x, y, x0, y0, ge) {
                                    let d = grid_data(e).expect("SC43DGridElement");
                                    if fa & 8 == 0 {
                                        let model = d.model().expect("SC43DGridElement +0x20");
                                        let key = model_sort_key(&d.bounds(), &z);
                                        if fa & 1 != 0 {
                                            lists[2].push(model, key);
                                        } else if fa & 0x100 != 0 {
                                            lists[1].push(model, key);
                                        } else {
                                            let mut p = 0u32;
                                            model.get_sort_value(&mut p);
                                            lists[0].push(model, add_sort_value(key, p));
                                        }
                                    }
                                    if ge.flags() & 0x80 != 0 {
                                        overlays.push(e.clone());
                                    }
                                }
                            });
                            let q = &mut g.quadrants[xi][yi];
                            q.flags = (q.flags & 0xfffe) | u16::from(visited != 0);
                        }
                        y += 1;
                    }
                    x += 1;
                }
            }
        }
        if !lists[2].elements.is_empty() {
            crate::model_sort::sort_back_to_front(&mut lists[2].elements);
        }
        if !lists[1].elements.is_empty() {
            crate::model_sort::sort_back_to_front(&mut lists[1].elements);
        }
        if !lists[0].elements.is_empty() {
            crate::model_sort::sort_front_to_back(&mut lists[0].elements);
        }
        dc.set_pass(0);
        for list in lists.iter_mut() {
            if !list.elements.is_empty() && self.draw_sort_list_passes(&*dc, list) {
                break;
            }
        }
        if !overlays.is_empty() {
            dc.set_pass(0);
            dc.set_depth_offset(4);
            for d in overlays.iter() {
                let model = grid_data(d).expect("SC43DGridElement").model().expect("SC43DGridElement +0x20");
                dc.draw_model(&model, true);
            }
            dc.set_depth_offset(0);
        }
        scratch.release();
        self.dynamic_draw_scratch.set(scratch);
    }

    /// Update(drawContext) on every object of view object list `k`, front to back.
    fn update_view_object_list(&self, dc: &dyn RenderDrawContext, k: usize) {
        // Exists only in Avenue (mod shaders): list 2 is the terrain's (its surface and overlays); see
        // `tag_draws`.
        let _class =
            (k == 2).then(|| graphic::wgpu_driver::tag_draws(graphic::wgpu_driver::DrawClass::Terrain)).flatten();
        // The list may change while an object updates, so the objects are visited from a snapshot
        // held in a buffer reused across frames.
        let mut scratch = self.view_object_scratch.take();
        visit_snapshot(&mut scratch, self.view_object_lists[k].borrow().iter().map(|i| i.object.clone()), |o| {
            dc.update_view_object(o);
        });
        self.view_object_scratch.set(scratch);
    }

    /// A non-empty rectangle becomes the draw frustum and the clip rect, and is cleared.
    /// When render property bool 2 is set, the first object group, the static view draw and the second object group are also run.
    pub fn update_viewport_rect(&self, r: [i32; 4]) {
        if r[2] <= r[0] || r[3] <= r[1] {
            return;
        }
        self.vu().build_draw_frustum_data_from_viewport_rect(&[r[0], r[1]], &[r[2], r[3]]);
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
        self.set_clip_rect_impl(r);
        self.clear_viewport(false);
        self.set_3d_camera_view_impl();
        // SL::spRenderProperties->f18[184]: bool 2 (2 * 0x40 + 0x38, render_properties.rs:9).
        let rp = ctx().render_properties();
        if !rp.bool_value(2) {
            return;
        }
        let dc = self.dc();
        dc.set_draw_phase(0);
        self.update_view_object_list(&*dc, 2);
        self.draw_static_view();
        dc.set_draw_phase(2);
        self.update_view_object_list(&*dc, 3);
    }

    /// Not re-entrant. The backing store is blitted shifted by (dx, dy); the one or two uncovered strips are redrawn via `UpdateViewportRect`; the cleanup rectangle starts; the backing store is saved; and the dynamic view is drawn over it.
    /// When dx = dy = 0 (cases 0, 3 and 7) the strips are zeroed here, which `UpdateViewportRect` ignores.
    pub fn do_translated_view_update(&self, dx: i32, dy: i32) {
        if self.st.rd(|s| s.in_translated_update) {
            return;
        }
        self.st.borrow_mut().in_translated_update = true;
        // Read only by the live loader (B0444), never in the deterministic mode.
        port_note_pan_frame();
        let mut a2 = dx;
        let mut a3 = dy;
        let dir_x = if a2 > 0 { 2 } else { ((a2.cast_unsigned()) >> 31).cast_signed() };
        let dir = match a3.cmp(&0) {
            std::cmp::Ordering::Greater => dir_x | 4,
            std::cmp::Ordering::Equal => dir_x,
            std::cmp::Ordering::Less => dir_x | 8,
        };
        let w = self.st.rd(|s| s.viewport_width);
        let h = self.st.rd(|s| s.viewport_height);
        let (mut view_w, mut view_h) = (w, h);
        let dc = self.dc();
        dc.set_view_update_reason(3);
        self.st.borrow_mut().shake_offset = [0, 0];
        let cc = self.camera_control.borrow().clone().expect("cSC43DRender +0xe0 is null");
        cc.set_camera_position_tweak_add(0.0, self.st.rd(|s| s.subpixel_bias)[1]);
        dc.set_default_render_state_unilaterally();
        self.set_3d_camera_view_impl();
        if self.st.rd(|s| s.view_fog_enabled) {
            let c = self.st.rd(|s| s.fog_color);
            let [start, end] = self.st.rd(|s| s.fog_range);
            dc.set_fog(true, Some(&c), start, end);
        }
        self.turn_on_lighting(true);
        // The edge values and the two uncovered strips are worked out per scroll direction.
        let neg = |v: i32| v.wrapping_neg();
        let (edge_x, strip_h, strip_x, strip_y, l88, l72);
        match dir {
            1 => {
                edge_x = w.wrapping_add(a2);
                strip_h = h;
                strip_x = neg(a2);
                strip_y = 0;
                l88 = [0, 0, neg(a2), h];
                l72 = [0; 4];
                a2 = 0;
                a3 = 0;
            }
            2 => {
                edge_x = w.wrapping_sub(a2);
                strip_h = h;
                strip_x = 0;
                strip_y = 0;
                view_w = edge_x;
                l88 = [edge_x, 0, w, h];
                l72 = [0; 4];
                a3 = 0;
            }
            4 => {
                edge_x = w;
                strip_h = h.wrapping_sub(a3);
                strip_x = 0;
                strip_y = 0;
                l88 = [0, 0, w, a3];
                l72 = [0; 4];
                a2 = 0;
            }
            5 => {
                edge_x = w.wrapping_add(a2);
                strip_h = h.wrapping_sub(a3);
                strip_x = neg(a2);
                strip_y = 0;
                l88 = [0, 0, neg(a2), h];
                l72 = [neg(a2), 0, w, a3];
                a2 = 0;
            }
            6 => {
                edge_x = w.wrapping_sub(a2);
                strip_h = h.wrapping_sub(a3);
                strip_x = 0;
                strip_y = 0;
                view_w = edge_x;
                l88 = [edge_x, 0, w, h];
                l72 = [0, 0, edge_x, a3];
            }
            8 => {
                edge_x = w;
                strip_h = h.wrapping_add(a3);
                strip_y = neg(a3);
                strip_x = 0;
                view_h = strip_h;
                l88 = [0, strip_h, w, h];
                l72 = [0; 4];
                a2 = 0;
                a3 = 0;
            }
            9 => {
                edge_x = w.wrapping_add(a2);
                strip_h = h.wrapping_add(a3);
                strip_y = neg(a3);
                strip_x = neg(a2);
                view_h = strip_h;
                l88 = [0, 0, neg(a2), h];
                l72 = [neg(a2), strip_h, w, h];
                a2 = 0;
                a3 = 0;
            }
            10 => {
                edge_x = w.wrapping_sub(a2);
                strip_h = h.wrapping_add(a3);
                strip_y = neg(a3);
                strip_x = 0;
                view_w = edge_x;
                view_h = strip_h;
                l88 = [edge_x, 0, w, h];
                l72 = [0, strip_h, edge_x, h];
                a3 = 0;
            }
            _ => {
                edge_x = 0;
                strip_h = 0;
                strip_x = 0;
                strip_y = 0;
                l88 = [0; 4];
                l72 = [0; 4];
                a2 = 0;
                a3 = 0;
            }
        }
        let strip_w = a2.wrapping_add(edge_x);
        let strip_len = edge_x.wrapping_add(strip_x);
        let fbo = with_driver_statics(|s| s.backing_store_fbo);
        let ops = with_driver_statics(|s| s.framebuffer_ops.clone());
        if let Some(ops) = ops {
            let src = [a2, h.wrapping_sub(strip_y.wrapping_add(strip_h)), strip_w, h.wrapping_sub(strip_y)];
            let dst = [strip_x, h.wrapping_sub(strip_h.wrapping_add(a3)), strip_len, h.wrapping_sub(a3)];
            ops.blit_from_backing_store(fbo, src, dst);
        }
        self.update_viewport_rect(l88);
        self.update_viewport_rect(l72);
        self.unset_clip_rect();
        self.st.borrow_mut().view_cleanup_pending = true;
        self.st.borrow_mut().cleanup_rect = [strip_x, a3, view_w, view_h];
        self.st.borrow_mut().cleanup_timer.reset();
        self.backing_store_valid.set(self.save_backing_store_all());
        let o = self.options.borrow().clone().expect("cSC43DRender +0x88 is null");
        if !o.f450() {
            let vr = self.st.rd(|s| s.viewport_rect);
            self.vu().build_draw_frustum_data_from_viewport_rect(&[vr[0], vr[1]], &[vr[2], vr[3]]);
            self.view_frustum_rect_valid.set(0);
            self.draw_frustum_rect_valid.set(0);
        }
        self.set_3d_camera_view_impl();
        // SL::spRenderProperties->f18[120]: bool 1 (1 * 0x40 + 0x38).
        let rp = ctx().render_properties();
        if rp.bool_value(1) {
            dc.set_draw_phase(3);
            self.update_view_object_list(&*dc, 0);
            self.port_draw_region_water(&*dc);
            self.draw_dynamic_view();
            dc.set_draw_phase(5);
            self.update_view_object_list(&*dc, 1);
        }
        dc.set_lighting(false);
        // Both floats are the largest finite f32 value.
        dc.set_fog(false, None, f32::MAX, f32::MAX);
        self.set_ui_camera_view_impl();
        dc.set_view_update_reason(0);
        self.st.borrow_mut().in_translated_update = false;
    }

    /// With the backing store on and a non-empty rectangle, redraws it and, when the store is valid, saves it back.
    pub fn do_partial_view_update(&self, r: [i32; 4], reason: i32) {
        if !with_driver_statics(|s| s.backing_store_enabled) || r[2] <= r[0] || r[3] <= r[1] {
            return;
        }
        let dc = self.dc();
        dc.set_view_update_reason(reason);
        self.update_viewport_rect(r);
        self.unset_clip_rect();
        if self.backing_store_valid.get() {
            self.backing_store_valid.set(self.save_backing_store(r[0], r[1], r[2] - r[0], r[3] - r[1]));
        }
        dc.set_view_update_reason(0);
    }

    /// Reason 8: the model is drawn while it answers 2 (at most 12 passes), then the rectangle is saved to the backing store.
    pub fn do_single_model_static_draw_addition(&self, model: &Rc<dyn ModelInstanceInterface>, r: [i32; 4]) {
        if r[2] <= r[0] || r[3] <= r[1] {
            return;
        }
        let dc = self.dc();
        dc.set_view_update_reason(8);
        self.set_3d_camera_view_impl();
        dc.set_pass(0);
        loop {
            if dc.pass() > 11 {
                break;
            }
            let result = dc.draw_model(model, false);
            dc.set_pass(dc.pass().wrapping_add(1));
            if result != 2 {
                break;
            }
        }
        if self.backing_store_valid.get() {
            self.backing_store_valid.set(self.save_backing_store(r[0], r[1], r[2] - r[0], r[3] - r[1]));
        }
        dc.set_view_update_reason(0);
    }

    /// A move under 14/16 of the viewport with a valid backing store shifts the queued dirty rectangles and runs the translated update (true); otherwise a full view update is pending.
    /// The queued rectangles move by (-dx, +dy) in integer arithmetic.
    pub fn attempt_translated_view_update(&self, dx: i32, dy: i32) -> bool {
        let abs_dx = if dx > 0 { dx } else { dx.wrapping_neg() };
        let width = self.st.rd(|s| s.viewport_width);
        if abs_dx < width.wrapping_add(width.wrapping_mul(12)).wrapping_add(width) / 16 {
            let abs_dy = if dy > 0 { dy } else { dy.wrapping_neg() };
            let height = self.st.rd(|s| s.viewport_height);
            let (enabled, fbo) = with_driver_statics(|s| (s.backing_store_enabled, s.backing_store_fbo));
            if abs_dy < height.wrapping_add(height.wrapping_mul(12)).wrapping_add(height) / 16
                && self.partial_backing_store_allowed.get()
                && enabled
                && self.backing_store_valid.get()
                && fbo != 0
            {
                for it in self.dirty_rectangle_queue.borrow_mut().iter_mut() {
                    let [l, t, r, b] = it.rect;
                    it.rect = [l.wrapping_sub(dx), t.wrapping_add(dy), r.wrapping_sub(dx), b.wrapping_add(dy)];
                }
                self.do_translated_view_update(dx, dy);
                return true;
            }
        }
        self.full_view_update_for_camera_move();
        false
    }

    /// Applies the camera's pending pixel move (accumulated from `ViewRotated`) and clears it. True
    /// when the translated view update drew the frame; otherwise a move too large to shift asks for
    /// a full view update. A port camera never shifts the backing store (every move of it is a full
    /// view update, see `set_3d_camera_view_port`): its move is dropped. In live play a Classic pan
    /// over a resident scene redraws the whole view from it
    /// ([`Self::port_classic_pan_replays`]), as a move too large to shift does.
    fn take_camera_move(&self) -> bool {
        let (mx, my) = (self.st.rd(|s| s.camera_move_x), self.st.rd(|s| s.camera_move_y));
        if mx | my == 0 {
            return false;
        }
        let done = if self.port_camera_mode() != CameraMode::Classic {
            false
        } else if self.port_classic_pan_replays() {
            port_note_pan_frame();
            self.full_view_update_for_camera_move();
            false
        } else {
            self.attempt_translated_view_update(mx, my)
        };
        self.st.borrow_mut().camera_move_x = 0;
        self.st.borrow_mut().camera_move_y = 0;
        done
    }

    /// A camera move redrawn whole (reason 3): the backing store is invalid, the draw frustum is
    /// rebuilt for the viewport and the dirty rectangle queue is cleared. The retained static scenes
    /// keep their state: the static city did not change.
    fn full_view_update_for_camera_move(&self) {
        self.dc().set_view_update_reason(3);
        self.full_view_update.set(true);
        self.backing_store_valid.set(false);
        let vr = self.st.rd(|s| s.viewport_rect);
        self.vu().build_draw_frustum_data_from_viewport_rect(&[vr[0], vr[1]], &[vr[2], vr[3]]);
        self.view_frustum_rect_valid.set(0);
        self.draw_frustum_rect_valid.set(0);
        self.clear_dirty_rectangle_queue();
    }

    /// Exists only in Avenue (live play): whether this frame's Classic pan redraws the whole view by
    /// replaying the current slot's retained scene instead of shifting the backing store and drawing
    /// the uncovered strips from the grid (`DoTranslatedViewUpdate`). It does when that scene may be
    /// replayed while the camera moves (not major-dirty, not failed, no zoom swap or prebuild under
    /// way), the driver holds it and it covers the region the moved camera needs. Measured on a dense
    /// 4 km city at a far zoom: a keyboard scroll's strips walked thousands of models from the grid
    /// (28-47 ms frames), while a replay takes a few milliseconds. The picture is the same: the
    /// replay shows the static city the strips would draw, and the dynamic view is drawn over both.
    /// Never in deterministic runs or without a driver.
    fn port_classic_pan_replays(&self) -> bool {
        if framework::clock::deterministic() || self.port_camera_mode() != CameraMode::Classic {
            return false;
        }
        let Some(drv) = port_static_scene_driver() else { return false };
        let key = self.port_static_slot_key_now();
        let Some(st) = self.port_static_slot(key) else { return false };
        if st.dirty
            || st.capture_failed
            || st.swap_pending
            || self.st.rd(|s| s.port_proxy_swap).is_some()
            || self.st.rd(|s| s.port_prebuild_request).is_some()
        {
            return false;
        }
        let Some(needed) = self.port_static_needed_region() else { return false };
        port_region_contains_eps(&st.region, &needed, PORT_STATIC_REGION_EPSILON) && port_slot_resident(&*drv, key, &st)
    }

    /// On each cleanup interval (ms), the next column of the cleanup rectangle, of configured width, is redrawn (reason 9) until the whole rectangle is done.
    pub fn do_view_cleanup(&self) {
        if !self.st.rd(|s| s.view_cleanup_pending) || !self.st.rd(|s| s.view_cleanup_on) {
            return;
        }
        {
            let delay = self.st.rd(|s| s.cleanup_delay);
            let mut st = self.st.borrow_mut();
            let t = &mut st.cleanup_timer;
            if t.start == 0 {
                t.restart();
                return;
            }
            if t.get_elapsed_time() <= delay {
                return;
            }
        }
        let mut l48 = self.st.rd(|s| s.cleanup_rect);
        let right = l48[2];
        let next_left = l48[0].wrapping_add(self.st.rd(|s| s.cleanup_step));
        l48[2] = if next_left > right { right } else { next_left };
        self.do_partial_view_update(l48, 9);
        let mut c = self.st.rd(|s| s.cleanup_rect);
        c[0] = l48[2];
        self.st.borrow_mut().cleanup_rect = c;
        if l48[2] < c[2] {
            return;
        }
        self.st.borrow_mut().view_cleanup_pending = false;
        self.st.borrow_mut().cleanup_timer.reset();
    }

    /// The dirty rectangle clipped to the viewport, or None when it is outside.
    fn clip_to_viewport(&self, r: [i32; 4]) -> Option<[i32; 4]> {
        let (w, h) = (self.st.rd(|s| s.viewport_width), self.st.rd(|s| s.viewport_height));
        let mut l = r;
        if !(l[2] > 0 && l[0] < w && l[3] > 0 && l[1] < h) {
            return None;
        }
        if l[0] < 0 {
            l[0] = 0;
        }
        if l[2] > w {
            l[2] = w;
        }
        if l[1] < 0 {
            l[1] = 0;
        }
        if l[3] > h {
            l[3] = h;
        }
        Some(l)
    }

    /// Each queued rectangle is clipped to the viewport. Kind 0 draws its model into the backing store, kind 1 is a partial update with reason 8, and other kinds use reason 7. Models are released and the queue is emptied.
    /// Then the backing store is saved if it is not valid.
    pub fn process_dirty_rectangle_queue(&self) {
        self.st.borrow_mut().processing_dirty_rects = true;
        if !self.dirty_rectangle_queue.borrow().is_empty() {
            let mut i = 0;
            loop {
                let item = {
                    let q = self.dirty_rectangle_queue.borrow();
                    if i >= q.len() {
                        break;
                    }
                    q[i].clone()
                };
                if item.kind == 0 {
                    if let Some(m) = item.object.as_ref()
                        && let Some(r) = self.clip_to_viewport(item.rect)
                    {
                        // A clean resident-zoom swap redraws nothing; this is counted for the perf
                        // log.
                        self.port_count_swap(|st| st.partial_updates = st.partial_updates.saturating_add(1));
                        self.do_single_model_static_draw_addition(m, r);
                    }
                } else if let Some(r) = self.clip_to_viewport(item.rect) {
                    self.port_count_swap(|st| st.partial_updates = st.partial_updates.saturating_add(1));
                    self.do_partial_view_update(r, if item.kind == 1 { 8 } else { 7 });
                }
                // The node's model Release is the Rc drop when the queue is cleared below.
                i += 1;
            }
            self.dirty_rectangle_queue.borrow_mut().clear();
            self.st.borrow_mut().dirty_rects.clear();
            self.st.borrow_mut().dirty_rect_count = 0;
            self.st.borrow_mut().dirty_area = 0;
        }
        if !self.backing_store_valid.get() {
            self.backing_store_valid.set(self.save_backing_store_all());
        }
        self.st.borrow_mut().processing_dirty_rects = false;
    }

    /// Returns the 2x2 container rectangle under the viewport point, kept inside [0, grid width - 2] and at least 1 wide.
    pub fn get_viewport_ray_container_rect(&self, x: i32, y: i32) -> [f32; 4] {
        let vu = self.vu();
        let mut l60 = [x.to_f32_lossy(), y.to_f32_lossy(), 0.0];
        vu.unproject_point_from_viewport_coordinates_to_world_coordinates(&mut l60);
        let rot = vu.rotation().wrap::<usize>();
        vu.project_point_to_fixed_view_coordinates(&mut l60);
        let mut px = self.st.rd(|s| s.container_offset_x)[rot] + l60[0];
        let mut py = self.st.rd(|s| s.container_offset_y)[rot] - l60[1];
        let mut a4 = [px, py, 0.0, 0.0];
        let x_end = px + 2.0f32;
        a4[2] = x_end;
        let y_end = 2.0f32 + py;
        a4[3] = y_end;
        if px < 0.0 {
            a4[0] = 0.0;
            px = 0.0;
        }
        let max_x = self.st.rd(|s| s.quad_grid_width) + -2.0f32;
        if px > max_x {
            a4[0] = max_x;
            px = max_x;
        }
        let right_x = px + 1.0f32;
        if right_x > x_end {
            a4[2] = right_x;
        }
        if py < 0.0 {
            a4[1] = 0.0;
            py = 0.0;
        }
        let max_y = self.st.rd(|s| s.quad_grid_width) + -2.0f32;
        if py > max_y {
            a4[1] = max_y;
            py = max_y;
        }
        let bottom_y = py + 1.0f32;
        if bottom_y > y_end {
            a4[3] = bottom_y;
        }
        if self.port_grid_pitch_mismatch().is_some() {
            a4 = self.port_grid_query_rect(a4);
            a4[1] = a4[1].max(0.0);
            a4[3] = a4[3].min(self.st.rd(|s| s.quad_grid_width) - 1.0);
        }
        a4
    }
}

#[cfg(test)]
mod clear_viewport_tests {
    use super::Render3D;

    /// `ClearViewport`: ceil by signed divide plus one when the product falls short. Vertices are in the order (0,0), (0,H), (W,0), (W,H) at z = -32500, with uv 0..tiles.
    #[test]
    fn background_picture_quad_tiles_up() {
        let q = Render3D::background_picture_quad(800, 600, 256, 256);
        assert_eq!(q[0], [0.0, 0.0, -32500.0, 0.0, 0.0]);
        assert_eq!(q[1], [0.0, 768.0, -32500.0, 0.0, 3.0]);
        assert_eq!(q[2], [1024.0, 0.0, -32500.0, 4.0, 0.0]);
        assert_eq!(q[3], [1024.0, 768.0, -32500.0, 4.0, 3.0]);
        let q = Render3D::background_picture_quad(512, 512, 256, 256);
        assert_eq!(q[3], [512.0, 512.0, -32500.0, 2.0, 2.0]);
    }

    /// Ground tile loop: tiles inside the city (x > -5, z >= -4, x < size - 4, z < size - 4) are skipped unless forced. The rectangle is rounded out to the tile using the RoundDown/RoundUp helpers in `view_utilities`.
    #[test]
    fn background_ground_tiles_skip_city() {
        let t = Render3D::background_ground_tiles([-100.0, 0.0, -10.0], [100.0, 0.0, 50.0], 64, [64.0, 64.0], false);
        // x columns -128, -64, 0, 64; z rows -64, 0. Only (0, 0) lies inside the 64 m city.
        assert_eq!(t.len(), 7);
        assert!(!t.contains(&[0.0, 0.0, 64.0, 64.0]));
        assert_eq!(t[0], [-128.0, -64.0, -64.0, 0.0]);
        let all = Render3D::background_ground_tiles([-100.0, 0.0, -10.0], [100.0, 0.0, 50.0], 64, [64.0, 64.0], true);
        assert_eq!(all.len(), 8);
    }
}

/// Visits `items` from a snapshot kept in `scratch`: the buffer is refilled (its allocation reused,
/// nothing allocated once it is big enough) and emptied again after the visit, so no item outlives
/// it. A change to the source while `f` runs does not affect the visit.
fn visit_snapshot<T>(scratch: &mut Vec<T>, items: impl Iterator<Item = T>, mut f: impl FnMut(&T)) {
    scratch.clear();
    scratch.extend(items);
    for item in scratch.iter() {
        f(item);
    }
    scratch.clear();
}

/// The zooms the city-load prebuild visits: the others ascending, then the starting zoom last, so
/// the model maker ends up holding exactly the models the starting zoom shows and nothing has to
/// be swapped (and recaptured) once the camera is back on it.
fn port_prebuild_order(start: i32) -> Vec<i32> {
    (0..=4).filter(|&z| z != start).chain((0..=4).filter(|&z| z == start)).collect()
}

#[cfg(test)]
mod tests_pass_loops;

#[cfg(test)]
mod tests_zoom_batch;

#[cfg(test)]
mod tests_port_frame;

#[cfg(test)]
mod tests_port_scene;
#[cfg(test)]
mod tests_vanilla_background;

/// Phase 4 against the original full scan of the visible quadrants.
#[cfg(test)]
mod tests_dynamic_view;

#[cfg(test)]
mod tests_edit_region {
    use super::*;

    fn renderer_with_classic_camera() -> Rc<Render3D> {
        let r = Render3D::new();
        let mut cam = ::av_scene3d::camera::Camera::new();
        cam.init();
        cam.set_viewport(1280.0, 720.0);
        cam.set_ortho(-400.0, 400.0, -300.0, 300.0, 10.0, 9000.0);
        cam.set_position([1500.0, 1400.0, 1500.0]);
        cam.look_at([500.0, 0.0, 500.0], [0.0, 1.0, 0.0]);
        *r.camera.borrow_mut() = Some(camera_from_any(&Rc::new(std::cell::RefCell::new(cam))));
        r
    }

    /// Behaviour: in Classic the edit overlay sees only what overlaps the edit region, and leaves the classic frustum as it was.
    /// Why: without a lent camera the region was ignored and the whole view was drawn over every replay.
    #[test]
    fn edit_overlay_classic_draws_only_edit_region() {
        let r = renderer_with_classic_camera();
        assert_eq!(r.port_camera_mode(), CameraMode::Classic);
        let cell = r.view_utilities_obj.borrow().clone().unwrap();
        let mut drew = false;
        let applied = r.port_with_edit_region([480.0, 480.0, 520.0, 520.0], || {
            let v = cell.borrow();
            let (near, far) =
                (([500.0, 0.0, 500.0], [510.0, 10.0, 510.0]), ([900.0, 0.0, 900.0], [910.0, 10.0, 910.0]));
            assert!(v.is_bounding_box_in_view_frustum(&near.0, &near.1));
            assert!(v.is_bounding_box_in_draw_frustum(&near.0, &near.1));
            assert!(!v.is_bounding_box_in_view_frustum(&far.0, &far.1));
            assert!(!v.is_bounding_box_in_draw_frustum(&far.0, &far.1));
            drew = true;
        });
        assert!(applied && drew);
        let v = cell.borrow();
        assert!(v.port_camera_view_proj.is_none() && v.port_capture_region.is_none());
    }

    /// Behaviour: terrain edited off screen but inside a retained scene's drawn region makes that scene stale; one farther away leaves it alone.
    /// Why: panning into the margin replayed the terrain from before the edit.
    #[test]
    fn terrain_edit_in_a_scene_margin_marks_the_scene() {
        framework::clock::set_deterministic(false);
        let r = Render3D::new();
        r.st.borrow_mut().viewport_width = 1280;
        r.st.borrow_mut().viewport_height = 720;
        let state = PortStaticSlotState::captured([0.0, 0.0, 1000.0, 1000.0], true);
        r.port_static_slots.borrow_mut().insert(1, state);
        let off_screen = [-500, -500, -400, -400];
        r.port_terrain_edit(off_screen, 0, Some([3000.0, 0.0, 3000.0, 3016.0, 10.0, 3016.0]));
        let st = r.port_static_slot(1).unwrap();
        assert!(!st.edit_dirty && !st.minor_dirty);
        r.port_terrain_edit(off_screen, 0, Some([900.0, 0.0, 900.0, 916.0, 10.0, 916.0]));
        let st = r.port_static_slot(1).unwrap();
        assert!(st.edit_dirty && st.minor_dirty && !st.dirty);
        assert_eq!(st.edits.known().map(<[_]>::len), Some(1));
    }
}

#[cfg(test)]
mod tests_zoom_cost {
    use super::*;

    /// A model that only has a place.
    struct Placed {
        data: Cell<*mut std::ffi::c_void>,
        bounds: BoundingBox,
    }

    impl Object for Placed {}

    impl ModelInstanceInterface for Placed {
        fn get_owner(&self) -> Option<Rc<dyn Object>> {
            None
        }
        fn set_owner(&self, _: Option<&Rc<dyn Object>>) {}
        fn get_custom_data(&self) -> *mut std::ffi::c_void {
            self.data.get()
        }
        fn set_custom_data(&self, v: *mut std::ffi::c_void) {
            self.data.set(v);
        }
        fn get_bounds(&self, b: &mut BoundingBox) {
            *b = self.bounds;
        }
        fn get_world_bounds(&self, b: &mut BoundingBox) {
            *b = self.bounds;
        }
        fn get_transform(&self, _: &mut av_api::Transform) {}
        fn set_transform(&self, _: &av_api::Transform) {}
        fn pick(&self, _: &mut av_api::PickContext) -> bool {
            false
        }
        fn draw(&self, _: &av_api::DrawContext, _: bool) -> bool {
            true
        }
        fn get_properties(&self) -> i32 {
            0
        }
        fn set_properties(&self, _: i32) {}
        fn get_draw_attributes(&self) -> [u32; 5] {
            [0; 5]
        }
        fn set_draw_attributes(&self, _: &mut av_api::DrawAttributeWords) {}
        fn get_sort_value(&self, v: &mut u32) {
            *v = 0;
        }
        fn get_res_model(&self) -> Option<Rc<dyn av_api::ResModelInterface>> {
            None
        }
    }

    /// What one quadrant lists, in order: (model, element flags, element rectangle).
    type Listing = Vec<(usize, u16, [i32; 4])>;

    fn model_of(e: &::av_lib::quad_grid::GridElementRef) -> usize {
        let m = e.as_3d_grid_element().unwrap().model().unwrap();
        Rc::as_ptr(&m).cast::<u8>() as usize
    }

    fn listing(g: &::av_lib::quad_grid::QuadGrid) -> Vec<(usize, u16, Listing)> {
        let mut out = Vec::new();
        for (i, q) in g.quadrants.iter().flatten().enumerate() {
            if q.elements().is_empty() && q.flags == 0 {
                continue;
            }
            let list = q.elements().iter().map(|e| {
                let b = e.grid_element();
                (model_of(e), b.flags(), [b.x1.get(), b.y1.get(), b.x2.get(), b.y2.get()])
            });
            out.push((i, q.flags, list.collect()));
        }
        out
    }

    /// The grid a rebuild into freshly made storage and elements gives.
    fn fresh_rebuild(r: &Render3D, rotation: i32) -> ::av_lib::quad_grid::QuadGrid {
        let mut elements = {
            let mut g = r.quad_grid.borrow_mut();
            let g = g.as_mut().unwrap();
            let mut count = g.element_count;
            let mut v = vec![None; count.wrap::<usize>()];
            g.get_all_elements(&mut v, &mut count);
            v
        };
        let mut grid = r.create_quad_grid();
        for e in elements.drain(..).flatten() {
            let old = e.as_3d_grid_element().unwrap();
            let model = old.model().unwrap();
            let copy = Rc::new(GridElement3DData {
                base: ::av_lib::quad_grid::GridElementBase::default(),
                model: RefCell::new(Some(model.clone())),
                bounds: Cell::new(old.bounds()),
            });
            copy.set_fa(e.grid_element().flags());
            let mut b = empty_bounds();
            model.get_world_bounds(&mut b);
            let rect = rect_f(r.world_to_container_rect(&bbox_min(&b), &bbox_max(&b), rotation));
            grid.set_grid_rect_for_element(&rect, &copy.base);
            let flags = grid_add_flags(copy.fa());
            let copy: ::av_lib::quad_grid::GridElementRef = copy;
            assert!(grid.add_element(&copy, flags));
        }
        grid
    }

    fn set_view(r: &Render3D, pitch: f32) {
        let cell = r.view_utilities_obj.borrow().clone().unwrap();
        let mut vu = cell.borrow_mut();
        (vu.cos_yaw, vu.sin_yaw) = (0.923_879_5, 0.382_683_43);
        (vu.cos_pitch, vu.sin_pitch) = (pitch.cos(), pitch.sin());
    }

    /// Behaviour: rebuilding the quad grid in its own storage lists the same models in the same
    /// order with the same rectangles and flags as a rebuild into a new grid, and the pitch of
    /// another zoom does move elements (so a zoom change cannot skip the rebuild).
    #[test]
    fn rebuilding_in_place_matches_a_fresh_grid() {
        let r = Render3D::new();
        *r.quad_grid.borrow_mut() = Some(r.create_quad_grid());
        set_view(&r, 0.523_598_8);
        let mut kept = Vec::new();
        for i in 0..60u16 {
            let (x, z) = (f32::from(i * 37 % 61) * 9.0 + 300.0, f32::from(i * 23 % 59) * 7.0 + 300.0);
            let min = Vector3 { x, y: 0.0, z };
            let max = Vector3 { x: x + 40.0, y: 30.0, z: z + 40.0 };
            let bounds = BoundingBox { min, max };
            let model: Rc<dyn ModelInstanceInterface> =
                Rc::new(Placed { data: Cell::new(std::ptr::null_mut()), bounds });
            let ge = Rc::new(GridElement3DData {
                base: ::av_lib::quad_grid::GridElementBase::default(),
                model: RefCell::new(Some(model.clone())),
                bounds: Cell::new(bounds),
            });
            ge.set_fa(if i % 3 == 0 { 0x48 } else { 0x40 });
            let rect = rect_f(r.world_to_container_rect(&bbox_min(&bounds), &bbox_max(&bounds), 0));
            let mut g = r.quad_grid.borrow_mut();
            let g = g.as_mut().unwrap();
            g.set_grid_rect_for_element(&rect, &ge.base);
            model.set_custom_data(Rc::as_ptr(&ge) as *mut std::ffi::c_void);
            let e: ::av_lib::quad_grid::GridElementRef = ge.clone();
            assert!(g.add_element(&e, grid_add_flags(ge.fa())));
            kept.push(model);
        }
        let before = listing(r.quad_grid.borrow().as_ref().unwrap());
        set_view(&r, 0.698_131_7);
        for (old_zoom, new_zoom) in [(0, 2), (2, 3), (3, 4)] {
            let expected = fresh_rebuild(&r, 0);
            let expected_list = listing(&expected);
            drop(expected);
            // Dropping the reference grid released its own copies only; the live elements are
            // still the ones the models point at.
            r.rebuild_quad_grid(old_zoom, 0, new_zoom, 0);
            let g = r.quad_grid.borrow();
            let g = g.as_ref().unwrap();
            assert_eq!(listing(g), expected_list, "zoom {old_zoom} to {new_zoom}");
            assert_eq!(g.element_count, 60);
            for e in g.quadrants.iter().flatten().flat_map(|q| q.elements()) {
                let m = e.as_3d_grid_element().unwrap().model().unwrap();
                assert_eq!(m.get_custom_data() as usize, Rc::as_ptr(e).cast::<u8>() as usize);
                let b = e.grid_element();
                let covered = (b.x2.get() - b.x1.get() + 1) * (b.y2.get() - b.y1.get() + 1);
                assert_eq!(i32::from(b.ref_count.get()), covered);
            }
        }
        assert_ne!(listing(r.quad_grid.borrow().as_ref().unwrap()), before, "the pitch moves elements");
    }

    /// Behaviour: a whole large city is taken only when a pan left the resident scene, zoomed
    /// out, on a city past the always-whole size and up to 4096 m.
    #[test]
    fn a_large_city_is_taken_whole_only_on_a_zoomed_out_pan_miss() {
        let big = [4096.0, 4096.0];
        for zoom in 0..=2 {
            assert!(port_classic_whole_city_on_pan(true, big, zoom));
        }
        assert!(!port_classic_whole_city_on_pan(false, big, 1), "first capture or a changed scene");
        assert!(!port_classic_whole_city_on_pan(true, big, 3), "close zooms stay padded");
        assert!(!port_classic_whole_city_on_pan(true, [2048.0, 2048.0], 1), "already always whole");
        assert!(!port_classic_whole_city_on_pan(true, [8192.0, 8192.0], 1), "too large");
    }

    /// Behaviour: the redraw forced by the 200th visible model change keeps the resident scenes
    /// (each change is classified on its own afterwards), and streamed zoom swaps hold back the
    /// minor refresh of a scene until they pause.
    #[test]
    fn streamed_changes_never_invalidate_a_resident_scene_wholesale() {
        let r = Render3D::new();
        r.port_static_slots.borrow_mut().insert(7, PortStaticSlotState::captured([0.0, 0.0, 100.0, 100.0], true));
        for n in 1..=200 {
            r.port_note_model_change(n, true, true);
        }
        assert!(r.full_view_update.get(), "the view is redrawn");
        assert!(!r.port_static_slot(7).unwrap().dirty, "the scene is replayed, not captured again");

        assert!(r.port_static_slot(7).unwrap().last_swap.is_none());
        r.port_static_slots.borrow_mut().get_mut(&7).unwrap().swap_hits = 500;
        r.port_flush_static_hits();
        let st = r.port_static_slot(7).unwrap();
        assert!(st.minor_dirty && !st.dirty && st.last_swap.is_some());
        let long_ago = std::time::Instant::now().checked_sub(PORT_STATIC_MINOR_COOLDOWN * 2);
        assert!(port_static_replay_allowed(true, false, long_ago.max(st.last_swap)), "still streaming");
    }
}

#[cfg(test)]
mod tests_render_state {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    /// The plain-data state must stay thread-safe: no `Cell`, `RefCell` or `Rc` inside.
    #[test]
    fn render_state_is_send_and_sync() {
        assert_send_sync::<RenderState>();
    }

    /// A fresh state is the zeroed state the constructor always started from.
    #[test]
    fn default_state_is_zeroed() {
        let s = RenderState::default();
        assert!(!s.initialized && !s.backing_store_usable && !s.in_translated_update);
        assert_eq!((s.viewport_width, s.viewport_height), (0, 0));
        assert_eq!(s.viewport_rect, [0; 4]);
        assert_eq!(s.stats, [0; 19]);
        assert!(s.shakes.is_empty() && s.dirty_rects.is_empty() && s.port_swap_queued.is_empty());
        assert!(s.port_edit_patch_pending.is_empty() && s.port_whole_city_refused.is_empty());
        assert_eq!(s.port_swap_stats, PortSwapStats::default());
        assert!(s.port_pushed_camera_states.is_none() && s.port_proxy_swap.is_none());
    }

    /// Reads, writes, takes and replaces round-trip through the single state cell, and a
    /// guard never outlives one access (nested accesses in one expression must not panic).
    #[test]
    fn accessors_round_trip_without_double_borrows() {
        let r = Render3D::new_zeroed();
        assert_eq!(r.st.rd(|s| s.viewport_width), 0);
        r.st.borrow_mut().viewport_width = 640;
        r.st.borrow_mut().viewport_height = r.st.rd(|s| s.viewport_width) / 2;
        assert_eq!((r.st.rd(|s| s.viewport_width), r.st.rd(|s| s.viewport_height)), (640, 320));
        r.st.borrow_mut().port_edit_refresh = Some(7);
        assert_eq!(r.st.wr(|s| std::mem::take(&mut s.port_edit_refresh)), Some(7));
        assert_eq!(r.st.rd(|s| s.port_edit_refresh), None);
        assert!(!r.st.wr(|s| std::mem::replace(&mut s.port_located_dirty, true)));
        assert!(r.st.rd(|s| s.port_located_dirty));
    }

    /// Empty queues and out-of-range lookups are harmless.
    #[test]
    fn empty_state_helpers_do_not_panic() {
        let r = Render3D::new_zeroed();
        r.clear_dirty_rectangle_queue();
        r.st.borrow_mut().dirty_rects.clear();
        assert!(r.st.borrow().shakes.iter().position(|s| s.id == 9).is_none());
        r.stop_screen_shake_impl(9);
        assert_eq!(r.st.rd(|s| s.dirty_rect_count), 0);
        assert!(r.st.rd(|s| s.stats.get(40).copied()).is_none());
    }
}
