//! State lives in Cell/RefCell because methods take &self; only the members the functions here use have fields.
//! Other crates see the control through the typed interface [`av_iface::CameraControlInterface`]; `as_any`/`into_any_rc` lead back to the concrete type.
//! The camera is reached through the [`ControlCamera`] trait, implemented for `av_scene3d::camera::Camera`.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::load_save_help::LoadError;

use av_iface::*;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};

pub use crate::free_camera::{
    CameraMode, FreeCameraLens, FreeCameraLimits, FreeCameraPose, FreeCameraState, FreeFrustum, OrthoCameraPose,
    OrthoCameraState,
};

/// A terrain height query: world `(x, z)` to the ground height in meters.
pub type TerrainHeightFn = Rc<dyn Fn(f32, f32) -> f32>;

/// Returns the COM class ID (CLSID) of the camera control.
pub use av_iface::CLSID_CAMERA_CONTROL;

/// Message IDs for the view-change notifications sent before and after a view change.
pub const MSG_PRE_VIEW_ZOOM: u32 = <msg::PreViewZoom as MessageId>::ID;
pub const MSG_POST_VIEW_ZOOM: u32 = <msg::PostViewZoom as MessageId>::ID;
pub const MSG_POST_VIEW_ZOOM_2: u32 = <msg::ViewChanged as MessageId>::ID;
pub const MSG_POST_VIEW_SCROLL: u32 = <msg::PostViewScroll as MessageId>::ID;
pub const MSG_POST_VIEW_ROTATE: u32 = <msg::PostViewRotate as MessageId>::ID;
pub const MSG_POST_VIEW_ROTATE_2: u32 = <msg::ViewRotated as MessageId>::ID;
pub const MSG_POST_VIEW_4: u32 = <msg::PostViewRefresh as MessageId>::ID;
/// Sent before the zoom/rotation ones with the CameraControlImpl in Void1 (0x4a9f2ffe).
pub const MSG_VIEW_CHANGE_CAMERA: u32 = <msg::ViewChangeCamera as MessageId>::ID;

/// This exists only in Avenue: the side (metres) of the original's largest city, 256 cells. The classic camera's
/// distances are the original's up to it ([`CameraControlImpl::large_city_clearance`]).
const ORIGINAL_MAX_CITY_SIDE: f32 = 4096.0;

/// This exists only in Avenue: the side (metres) of one city cell.
const CELL_SIDE: f32 = 16.0;

/// This exists only in Avenue: how many zoomed-out levels below the original's farthest zoom (zoom 1, index 0) an
/// open city whose longer side has `side` cells gets. None up to the original's largest city
/// ([`framework::city_limits::ORIGINAL_MAX_CITY_CELLS`], 256 cells), so every original city keeps the original's
/// zooms; one up to twice that (512 cells); two past it (a whole-region city). Each level shows twice the width of
/// the one above it.
#[must_use]
pub fn overview_levels_for_city_side(side: u32) -> i32 {
    let original = framework::city_limits::ORIGINAL_MAX_CITY_CELLS;
    i32::from(side > original) + i32::from(side > original * 2)
}

/// This exists only in Avenue: [`overview_levels_for_city_side`] for an open city of `width` x `depth` metres, its
/// longer side rounded up to whole cells (a side that is not a number has none).
#[must_use]
pub fn large_city_overview_levels(width: f32, depth: f32) -> i32 {
    let cells = (width.max(depth) / CELL_SIDE).ceil().trunc_sat::<u32>();
    overview_levels_for_city_side(cells)
}

/// The index of the per-zoom tables (cell pixel width, pitch, scroll speed) for `zoom`: the zoom itself for the
/// original's five zooms (0 to 4). Any other zoom reads the nearest one's entries, so a zoomed-out level below zoom 1
/// reads zoom 1's and no zoom indexes past a table.
pub fn zoom_table_index(zoom: i32) -> usize {
    zoom.clamp(0, 4).wrap::<usize>()
}

/// The camera in `camera`, only what `CameraControlImpl` uses. The real camera is the
/// `av_scene3d::camera::Camera` (impl below, in a `RefCell` because its methods are `&mut`).
pub trait ControlCamera {
    /// Returns the view transform as nine rotation values, one row after another, and the scale.
    fn view_xform(&self) -> ([f32; 9], f32);
    /// Sets the camera viewport width and height.
    fn set_viewport(&self, w: f32, h: f32);
    /// Sets an orthographic projection from the left, right, bottom, top, near and far planes.
    fn set_ortho(&self, l: f32, r: f32, b: f32, t: f32, n: f32, f: f32);
    /// Sets the camera position from a 3D point.
    fn set_position(&self, p: &[f32; 3]);
    /// Orients the camera to look at the target point, using the up vector.
    fn look_at(&self, target: &[f32; 3], up: &[f32; 3]);
    /// Sets the camera's viewport offset from a 2D vector.
    fn set_viewport_offset(&self, o: &[f32; 2]);
    /// Projects a 3D point to screen space.
    fn project(&self, p: &[f32; 3], out: &mut [f32; 3]);
    /// Exists only in Avenue, for the free camera. Sets the view matrix. No-op for cameras without
    /// it.
    fn set_port_view_matrix(&self, _view: &[f32; 16], _target: &[f32; 3]) {}
    /// Exists only in Avenue, for the free camera. Sets the perspective. No-op for cameras without
    /// it.
    fn set_port_perspective(&self, _fov_y_rad: f32, _aspect: f32, _near: f32, _far: f32) {}
    /// Exists only in Avenue, for the free camera. Clears the perspective. No-op for cameras
    /// without it.
    fn clear_port_perspective(&self) {}
}

/// The port's Camera (av_scene3d): each method forwards to the method of the same address.
impl ControlCamera for RefCell<::av_scene3d::camera::Camera> {
    fn view_xform(&self) -> ([f32; 9], f32) {
        let mut c = self.borrow_mut();
        let x = c.view_xform();
        (x.rot, x.scale)
    }
    fn set_viewport(&self, w: f32, h: f32) {
        self.borrow_mut().set_viewport(w, h);
    }
    /// The boolean result (always true) is ignored by the camera control.
    fn set_ortho(&self, l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) {
        self.borrow_mut().set_ortho(l, r, b, t, n, f);
    }
    fn set_position(&self, p: &[f32; 3]) {
        self.borrow_mut().set_position(*p);
    }
    fn look_at(&self, target: &[f32; 3], up: &[f32; 3]) {
        self.borrow_mut().look_at(*target, *up);
    }
    fn set_viewport_offset(&self, o: &[f32; 2]) {
        self.borrow_mut().set_viewport_offset(*o);
    }
    /// Projects a point; returns false without writing the output when |w| is below 0.0001.
    fn project(&self, p: &[f32; 3], out: &mut [f32; 3]) {
        if let Some(v) = self.borrow_mut().project(*p) {
            *out = v;
        }
    }
    fn set_port_view_matrix(&self, view: &[f32; 16], target: &[f32; 3]) {
        self.borrow_mut().set_port_view_matrix(view, *target);
    }
    fn set_port_perspective(&self, fov_y_rad: f32, aspect: f32, near: f32, far: f32) {
        self.borrow_mut().set_port_perspective(fov_y_rad, aspect, near, far);
    }
    fn clear_port_perspective(&self) {
        self.borrow_mut().clear_port_perspective();
    }
}

/// Destruction only frees the vector; here the `Vec` is dropped with the struct.
/// `repr(C)` layout: the view-change messages carry raw pointers to the zoom and rotation pairs (Void1/Void2), and receivers read the two words in sequence.
#[repr(C)]
pub struct CameraControlImpl {
    /// Init has already run.
    pub initialized: Cell<u8>,
    /// Read ran (Init then keeps the zoom/rotation read instead of the target).
    pub read_done: Cell<u8>,
    /// The camera.
    pub camera: RefCell<Option<Rc<dyn ControlCamera>>>,
    /// The view target (a vector of three floats).
    pub target: Cell<[f32; 3]>,
    /// The target velocity.
    pub velocity: Cell<[f32; 3]>,
    /// The magnification override value.
    pub custom_magnification: Cell<f32>,
    /// Start of the block that the messages carry in Void1.
    pub prev_zoom: Cell<u32>,
    pub prev_rotation: Cell<u32>,
    /// Zoom.
    pub zoom: Cell<i32>,
    /// The rotation.
    pub rotation: Cell<i32>,
    /// Start of the block that the messages carry in Void2.
    pub new_zoom: Cell<u32>,
    /// The rotation copied with `new_zoom` (the 8 bytes starting at `zoom`).
    pub new_rotation: Cell<u32>,
    /// The scroll speed per zoom (the constructor sets 100 / 2^zoom).
    pub scroll_speed: Cell<[f32; 5]>,
    /// Six floats that the constructor sets to `FLT_MAX` (no ported function reads them).
    pub flt_max_values_e0: Cell<[f32; 6]>,
    /// The minimum zoom.
    pub min_zoom: Cell<f32>,
    /// The maximum integer zoom.
    pub max_int_zoom: Cell<f32>,
    /// The maximum virtual zoom (above `max_int_zoom` it becomes `custom_magnification`).
    pub max_virtual_zoom: Cell<f32>,
    /// Distances to the clip planes.
    pub near_clip_distance: Cell<f32>,
    pub far_clip_distance: Cell<f32>,
    /// Viewport size.
    pub viewport_width: Cell<i32>,
    pub viewport_height: Cell<i32>,
    /// Width and depth of the city in meters.
    pub city_width: Cell<f32>,
    pub city_depth: Cell<f32>,
    /// The base position of the rotation target.
    pub base_target_position: Cell<[f32; 3]>,
    /// The camera's position.
    pub camera_position: Cell<[f32; 3]>,
    /// The point the camera looks at.
    pub view_target_position: Cell<[f32; 3]>,
    /// The view direction (row 2 of the `view_xform` matrix, negated).
    pub view_direction: Cell<[f32; 3]>,
    /// Row 1 of the `view_xform` matrix.
    pub view_row1: Cell<[f32; 3]>,
    /// Row 0 of the `view_xform` matrix.
    pub view_row0: Cell<[f32; 3]>,
    /// The camera's plane.
    pub camera_plane: Cell<[f32; 4]>,
    /// The camera's position on the camera plane.
    pub camera_plane_position: Cell<[f32; 2]>,
    pub camera_screen_position: Cell<[f32; 2]>,
    /// Copy of the 16 bytes that hold the camera's position on the camera plane, before
    /// recomputing.
    pub saved_plane_position: Cell<[f32; 4]>,
    /// Viewport offset.
    pub viewport_offset_x: Cell<f32>,
    pub viewport_offset_y: Cell<f32>,
    /// The extra rotation angle.
    pub extra_rotation_angle: Cell<f32>,
    /// The view pitch.
    pub pitch: Cell<f32>,
    /// The distance from the camera to the target.
    pub target_distance: Cell<f32>,
    /// Meters per pixel and pixels per meter.
    pub meters_per_pixel: Cell<f32>,
    pub pixels_per_meter: Cell<f32>,
    /// The camera's offset from the target.
    pub offset_x: Cell<f32>,
    pub offset_y: Cell<f32>,
    pub offset_z: Cell<f32>,
    /// Scroll limits enabled.
    pub scroll_bounds_enabled: Cell<u8>,
    /// A list of `Vector2` values: the polygon of the scroll limits.
    pub scroll_bounds_polygon: RefCell<Vec<Vector2>>,
    /// This exists only in Avenue and is not in the original object, after its last member: the
    /// free camera state.
    pub free_camera: RefCell<FreeCameraState>,
    /// This exists only in Avenue: it selects which camera drives the view; `Classic` (the default)
    /// is the original, untouched.
    pub camera_mode: Cell<CameraMode>,
    /// This exists only in Avenue: the [`CameraMode::Orthographic`] state.
    pub ortho_camera: RefCell<OrthoCameraState>,
    /// This exists only in Avenue: the terrain height query (`(x, z)` to meters) the free camera
    /// keeps its eye above; `None` leaves the eye unclamped.
    pub terrain_height: RefCell<Option<TerrainHeightFn>>,
    /// This exists only in Avenue: the world the view must reach (`[x0, z0, x1, z1]` metres), set while the
    /// neighbouring cities are drawn around the open city; `None` keeps the original clip planes.
    pub world_extent: Cell<Option<[f32; 4]>>,
    /// This exists only in Avenue: the world extent the current classic and orthographic clip planes were widened
    /// for; `None` when they are the original's (no extent, or the region horizon was not drawn when they were
    /// computed: a deterministic run, a thumbnail, a readback).
    planes_extent: Cell<Option<[f32; 4]>>,
    /// This exists only in Avenue: whether the camera shows an open city, whose view target scrolls over the city's
    /// ground ([`Self::set_open_city_size`]). The region view's camera scrolls its target in the screen plane, which
    /// keeps it a fixed distance in front of the eye, and stays at the original's place.
    shows_open_city: Cell<bool>,
    /// This exists only in Avenue: how far (metres) the classic and orthographic cameras stand back along their view
    /// axis past the original's place, set with their clip planes ([`Self::large_city_clearance`]); 0 for every city
    /// up to the original's largest.
    plane_clearance: Cell<f32>,
}

impl Default for CameraControlImpl {
    fn default() -> Self {
        Self::blank()
    }
}

/// `SL::spMS2` as MessageServer2Interface (the original asks the framework for the same service: SID 0x4fa845b,
/// IID 0x652294c7).
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Intersects the ray `origin + t * dir` with the ground plane y = 0.
/// Returns false and leaves `out` untouched when |dir.y| is below 0.0001 or t is negative.
pub fn intersect_with_ground_plane(origin: &Vector3, dir: &Vector3, out: &mut Vector3) -> bool {
    let dir_y = dir.y;
    if (if dir_y < 0.0 { -dir_y } else { dir_y }) < 0.0001f32 {
        return false;
    }
    let origin_y = origin.y;
    let t = -origin_y / dir_y;
    if t < 0.0 {
        return false;
    }
    let x_hit = dir.x * t;
    let y_hit = dir_y * t;
    let z_hit = t * dir.z;
    out.x = x_hit + origin.x;
    out.y = origin_y + y_hit;
    out.z = z_hit + origin.z;
    true
}

/// The float is NaN (full exponent and non-null mantissa), by the bits as the original does.
fn is_nan_bits(f: f32) -> bool {
    let b = f.to_bits();
    b & 0x7f80_0000 == 0x7f80_0000 && b & 0x7f_ffff != 0
}

impl CameraControlImpl {
    /// Returns a zeroed state.
    pub fn blank() -> Self {
        Self {
            initialized: Cell::new(0),
            read_done: Cell::new(0),
            new_rotation: Cell::new(0),
            scroll_speed: Cell::new([0.0; 5]),
            flt_max_values_e0: Cell::new([0.0; 6]),
            min_zoom: Cell::new(0.0),
            max_int_zoom: Cell::new(0.0),
            max_virtual_zoom: Cell::new(0.0),
            camera: RefCell::new(None),
            target: Cell::new([0.0; 3]),
            velocity: Cell::new([0.0; 3]),
            custom_magnification: Cell::new(0.0),
            prev_zoom: Cell::new(0),
            prev_rotation: Cell::new(0),
            zoom: Cell::new(0),
            rotation: Cell::new(0),
            new_zoom: Cell::new(0),
            near_clip_distance: Cell::new(0.0),
            far_clip_distance: Cell::new(0.0),
            viewport_width: Cell::new(0),
            viewport_height: Cell::new(0),
            city_width: Cell::new(0.0),
            city_depth: Cell::new(0.0),
            base_target_position: Cell::new([0.0; 3]),
            camera_position: Cell::new([0.0; 3]),
            view_target_position: Cell::new([0.0; 3]),
            view_direction: Cell::new([0.0; 3]),
            view_row1: Cell::new([0.0; 3]),
            view_row0: Cell::new([0.0; 3]),
            camera_plane: Cell::new([0.0; 4]),
            camera_plane_position: Cell::new([0.0; 2]),
            camera_screen_position: Cell::new([0.0; 2]),
            saved_plane_position: Cell::new([0.0; 4]),
            viewport_offset_x: Cell::new(0.0),
            viewport_offset_y: Cell::new(0.0),
            extra_rotation_angle: Cell::new(0.0),
            pitch: Cell::new(0.0),
            target_distance: Cell::new(0.0),
            meters_per_pixel: Cell::new(0.0),
            pixels_per_meter: Cell::new(0.0),
            offset_x: Cell::new(0.0),
            offset_y: Cell::new(0.0),
            offset_z: Cell::new(0.0),
            scroll_bounds_enabled: Cell::new(0),
            scroll_bounds_polygon: RefCell::new(Vec::new()),
            free_camera: RefCell::new(FreeCameraState::new()),
            camera_mode: Cell::new(CameraMode::Classic),
            ortho_camera: RefCell::new(OrthoCameraState::new()),
            terrain_height: RefCell::new(None),
            world_extent: Cell::new(None),
            planes_extent: Cell::new(None),
            shows_open_city: Cell::new(false),
            plane_clearance: Cell::new(0.0),
        }
    }

    fn camera(&self) -> Rc<dyn ControlCamera> {
        self.camera.borrow().clone().expect("+0x10 cS3DCamera (the original does not test)")
    }

    /// Converts a world point to camera-plane coordinates: the point relative to the target, projected through rows 0 and 1 of the view rotation, times the scale.
    pub fn convert_world_point_to_camera_plane_point(&self, p: &Vector3, out: &mut Vector2) {
        let t = self.target.get();
        let dx = p.x - t[0];
        let dy = p.y - t[1];
        let dz = p.z - t[2];
        let (m, s) = self.camera().view_xform();
        let u = m[0] * dx + m[1] * dy + m[2] * dz;
        let v = dx * m[3] + dy * m[4] + dz * m[5];
        out.x = u * s;
        out.y = v * s;
    }

    /// Converts a camera-plane point to a world point: the inverse (rotation columns, z = 0, divided by the scale) plus the target.
    pub fn convert_camera_plane_point_to_world_point(&self, p: &Vector2, out: &mut Vector3) {
        let px = p.x;
        let py = p.y;
        let (m, s) = self.camera().view_xform();
        let x = m[0] * px + m[3] * py + m[6] * 0.0f32;
        let y = m[1] * px + m[4] * py + m[7] * 0.0f32;
        let z = px * m[2] + py * m[5] + 0.0f32 * m[8];
        let inv_s = 1.0f32 / s;
        let t = self.target.get();
        out.x = x * inv_s + t[0];
        out.y = y * inv_s + t[1];
        out.z = inv_s * z + t[2];
    }

    /// Returns the zoom level, plus 1 if the custom magnification exceeds 1.5; a NaN magnification does not add.
    /// This exists only in Avenue: plus the zoomed-out level below zoom 1 the view is at ([`Self::overview_level`],
    /// 0 for every camera of an original city).
    pub fn get_virtual_zoom(&self) -> i32 {
        self.zoom
            .get()
            .wrapping_add(i32::from(self.custom_magnification.get() > 1.5f32))
            .wrapping_add(self.overview_level())
    }

    /// This exists only in Avenue: the zoomed-out level below zoom 1 the view is at: 0, or -1 (twice zoom 1's width)
    /// and -2 (four times) on a camera whose `min_zoom` is below 0 (an open giant city's,
    /// [`Self::set_open_city_size`]).
    ///
    /// Such a level is zoom 1 (index 0) drawn at magnification `2^level`, the way the original draws its virtual
    /// zoom 6 as zoom 5 at magnification 2: every per-zoom table, level of detail and zoom message keeps reading
    /// zoom 1. The level is read off the magnification with the thresholds halfway between levels (0.75 and 0.375),
    /// as the original's 1.5 sits between magnifications 1 and 2, and never goes below `min_zoom`.
    pub fn overview_level(&self) -> i32 {
        let min_zoom = self.min_zoom.get();
        if !(min_zoom < 0.0f32) {
            return 0;
        }
        let mag = self.custom_magnification.get();
        let level = -(i32::from(mag < 0.75f32) + i32::from(mag < 0.375f32));
        level.max(cvttss2si(min_zoom))
    }

    /// This exists only in Avenue: the lowest zoom [`Self::zoom_out`] steps to: `min_zoom`, and never above zoom 1
    /// (0), the original's floor. 0 on every camera of an original city.
    pub fn lowest_zoom(&self) -> i32 {
        let min_zoom = self.min_zoom.get();
        if min_zoom < 0.0f32 { cvttss2si(min_zoom) } else { 0 }
    }

    /// Returns the custom magnification.
    pub fn get_custom_magnification(&self) -> f32 {
        self.custom_magnification.get()
    }

    /// Stores the view target velocity and returns true; returns false without storing if any component is NaN.
    pub fn set_view_target_velocity(&self, v: &Vector3) -> bool {
        if is_nan_bits(v.x) || is_nan_bits(v.y) || is_nan_bits(v.z) {
            return false;
        }
        self.velocity.set([v.x, v.y, v.z]);
        true
    }

    pub fn get_viewport_size(&self, w: &mut i32, h: &mut i32) {
        *w = self.viewport_width.get();
        *h = self.viewport_height.get();
    }

    /// Stores the viewport size and, when a camera is present, sets the camera viewport to the same width and height.
    pub fn set_viewport_size(&self, w: i32, h: i32) {
        self.viewport_width.set(w);
        self.viewport_height.set(h);
        if let Some(c) = self.camera.borrow().clone() {
            c.set_viewport(w.to_f32_lossy(), h.to_f32_lossy());
        }
    }

    /// Returns the near and far clip plane distances.
    pub fn get_distances_to_clip_planes(&self, near: &mut f32, far: &mut f32) {
        *near = self.near_clip_distance.get();
        *far = self.far_clip_distance.get();
    }

    /// Writes the city corner position for the given rotation (0..3), with y always 0.
    /// For rotations outside 0..3 only y is zeroed.
    pub fn get_base_target_position_for_rotation(&self, out: &mut [f32; 3], rotation: i32) {
        out[1] = 0.0;
        let (x, z) = match rotation {
            0 => (0.0, 0.0),
            1 => (self.city_width.get(), 0.0),
            2 => (self.city_width.get(), self.city_depth.get()),
            3 => (0.0, self.city_depth.get()),
            _ => return,
        };
        out[0] = x;
        out[2] = z;
    }

    /// Returns the COM class ID of the camera control.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_CAMERA_CONTROL
    }

    /// The message with Void1 = `prev_zoom` and Void2 = `new_zoom` (the pointers the original
    /// passes).
    fn view_message(&self, msg: &StandardMessage) {
        msg.set_data(1, self.prev_zoom.as_ptr() as u64);
        msg.set_data(2, self.new_zoom.as_ptr() as u64);
    }

    /// Sends the pre-view-change message, but only for kind 2 (zoom).
    /// It is a standard two-pointer message with Void1 and Void2 pointing at the two zoom/rotation pairs, sent through the message server.
    pub fn send_pre_view_change_message(&self, kind: u32) {
        if kind != 2 {
            return;
        }
        let ms2 = ms2();
        let msg = StandardMessage::new();
        msg.set_type(MSG_PRE_VIEW_ZOOM);
        self.view_message(&msg);
        let m: MessageRef = msg;
        ms2.expect("cIGZMessageServer2 (the original does not test)").message_send(&m);
    }

    /// Sends the post-view-change messages for kinds 0, 2, 3 and 4.
    /// For kinds 2 and 3 a first message carrying this control as Void1 is sent before the change message.
    /// The change message for each kind carries the two zoom/rotation pairs as Void1/Void2; for kinds 2 and 3 a separate follow-up message is then sent.
    pub fn send_post_view_change_message(&self, kind: u32) {
        if kind != 0 && kind != 2 && kind != 3 && kind != 4 {
            return;
        }
        let ms2 = ms2().expect("cIGZMessageServer2 (the original does not test)");
        let msg = StandardMessage::new();
        let m: MessageRef = msg.clone();
        let is_zoom_pair = kind | 1;
        if is_zoom_pair == 3 {
            msg.set_type(MSG_VIEW_CHANGE_CAMERA);
            msg.set_data(1, std::ptr::from_ref::<Self>(self).addr() as u64);
            ms2.message_send(&m);
        }
        match kind {
            2 => msg.set_type(MSG_POST_VIEW_ZOOM),
            0 => msg.set_type(MSG_POST_VIEW_SCROLL),
            3 => msg.set_type(MSG_POST_VIEW_ROTATE),
            4 => msg.set_type(MSG_POST_VIEW_4),
            _ => {}
        }
        self.view_message(&msg);
        let _perf = (kind == 2).then(|| crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::PostViewZoom));
        ms2.message_send(&m);
        if is_zoom_pair == 3 {
            msg.set_type(if kind == 2 { MSG_POST_VIEW_ZOOM_2 } else { MSG_POST_VIEW_ROTATE_2 });
            ms2.message_send(&m);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// R9-O0-22a: zoom/rotation, position, scroll limits and UpdateCameraPosition.
// ---------------------------------------------------------------------------------------------

/// Pixels of one cell at each zoom level.
pub const K_VIEWPORT_CELL_PIXEL_WIDTH: [i32; 5] = [8, 16, 32, 73, 146];
/// Pitch angle at each zoom level.
pub const K_PITCH_VIEW_ANGLE: [f32; 5] = [0.523_598_8, 0.610_865_24, 0.698_131_7, 0.785_398_2, 0.785_398_2];

/// Computes sine and cosine of x, matching the `x86_64` libm results bit for bit (via `framework::x86_libm`).
fn sincosf_x86(x: f32) -> (f32, f32) {
    framework::x86_libm::sincosf(x)
}

/// What CameraControlImpl calls on the `SL::spViewUtilities`.
pub trait CameraViewUtilities {
    /// Writes the position of the given city corner into `out`.
    fn get_city_corner_position(&self, corner: i32, out: &mut [f32; 3]);
    /// `ViewUtilities::UpdateCameraPosition(CameraControlImpl`*).
    fn update_camera_position(&self, cc: &CameraControlImpl);
    /// This exists only in Avenue (free camera): `ViewUtilities::set_free_frustum`. No-op by
    /// default.
    fn set_free_frustum(&self, _frustum: Option<FreeFrustum>) {}
    /// This exists only in Avenue: the city width and depth (metres) the corners are read from; `None` when not
    /// known (the default).
    fn city_size(&self) -> Option<[f32; 2]> {
        None
    }
}

impl CameraViewUtilities for RefCell<crate::view_utilities::ViewUtilities> {
    fn get_city_corner_position(&self, corner: i32, out: &mut [f32; 3]) {
        self.borrow().get_city_corner_position(corner, out);
    }
    fn city_size(&self) -> Option<[f32; 2]> {
        let v = self.borrow();
        Some([v.city_width, v.city_depth])
    }
    fn update_camera_position(&self, cc: &CameraControlImpl) {
        self.borrow_mut().update_camera_position(cc);
    }
    fn set_free_frustum(&self, frustum: Option<FreeFrustum>) {
        self.borrow_mut().set_free_frustum(frustum);
    }
}

impl crate::view_utilities::ViewCameraControl for CameraControlImpl {
    fn zoom(&self) -> i32 {
        self.zoom.get()
    }
    fn rotation(&self) -> i32 {
        self.rotation.get()
    }
    fn get_viewport_size(&self, width: &mut i32, height: &mut i32) {
        CameraControlImpl::get_viewport_size(self, width, height);
    }
    fn get_distances_to_clip_planes(&self, near: &mut f32, far: &mut f32) {
        CameraControlImpl::get_distances_to_clip_planes(self, near, far);
    }
    fn f13c(&self) -> f32 {
        self.meters_per_pixel.get()
    }
    fn f140(&self) -> f32 {
        self.pixels_per_meter.get()
    }
}

/// The shared view-utilities handle the camera control reads: the global set up during 3D view initialisation.
/// The city-corner lookup and the camera position update the control calls are methods of this same object.
pub(crate) fn view_utilities() -> Option<Rc<dyn CameraViewUtilities>> {
    crate::view_utilities::ViewUtilitiesCell::concrete(&ctx().try_view_utilities()?)
        .map(|c| c as Rc<dyn CameraViewUtilities>)
}

impl CameraViewUtilities for crate::view_utilities::ViewUtilitiesCell {
    fn get_city_corner_position(&self, corner: i32, out: &mut [f32; 3]) {
        self.borrow().get_city_corner_position(corner, out);
    }
    fn city_size(&self) -> Option<[f32; 2]> {
        let v = self.borrow();
        Some([v.city_width, v.city_depth])
    }
    fn update_camera_position(&self, cc: &CameraControlImpl) {
        self.borrow_mut().update_camera_position(cc);
    }
    fn set_free_frustum(&self, frustum: Option<FreeFrustum>) {
        self.borrow_mut().set_free_frustum(frustum);
    }
}

/// Computes `x - nearbyint(x)` for a projected coordinate: adds 12582912.0 to `x - 0.5`, and the integer goes up by one when it comes back exact to `x`.
fn frac_of_projected(x: f32, minus_half_first: bool) -> f32 {
    // The operand order is kept: it picks the NaN payload that propagates.
    #[allow(clippy::if_same_then_else)]
    let t = if minus_half_first { x + -0.5f32 } else { -0.5f32 + x };
    let bits = (t + 12582912.0f32).to_bits().cast_signed();
    let n_lo = bits.wrapping_sub(0x4b40_0000);
    let n_hi = bits.wrapping_sub(0x4b3f_ffff);
    let n_hi_f = n_hi.to_f32_lossy();
    let n = if n_hi_f == x { n_hi } else { n_lo };
    x - n.to_f32_lossy()
}

impl CameraControlImpl {
    /// Clamps the scroll movement from `from` to `to` so it stays within the bounds polygon.
    /// With no bounds polygon, or an empty one, `out = to`.
    /// Otherwise the segment slides along the polygon's edges, at most once per vertex: each step finds the smallest `t` at which the current segment `S -> E` leaves through an edge (prev, cur), with prev starting at the last vertex.
    /// With no exit, `out = E`.
    /// With an exit, it backs up to P = E - k(E - S), where k = 1 when t < 0.001 and otherwise 1 - (t - 0.0001).
    /// If that edge has already been seen on both sides relative to `to - from` (flags "dot < 0" and "dot >= 0" accumulated), `out = P`.
    /// Otherwise it projects the rest of the movement onto the edge (E = P + ((E - P) . u) u) and repeats from S = P.
    /// When the steps run out, `out = from`.
    pub fn clamp_scroll_to_bounds(&self, from: &Vector2, to: &Vector2, out: &mut Vector2) {
        let poly = self.scroll_bounds_polygon.borrow();
        if self.scroll_bounds_enabled.get() == 0 || poly.is_empty() {
            *out = Vector2 { x: to.x, y: to.y };
            return;
        }
        let n = poly.len();
        let (fx, fy) = (from.x, from.y);
        // -0x60: the original direction to - from.
        let (dx, dy) = (to.x - fx, to.y - fy);
        // -0x2c: x of the last vertex (the prev of the first edge, at each step).
        let last_x = poly[n - 1].x;
        let (mut sx, mut sy) = (fx, fy);
        let (mut ex, mut ey) = (to.x, to.y);
        let mut seen_neg = false; // r15b / v26
        let mut seen_pos = false; // r11b / v27
        let mut steps = 0usize; // r12
        loop {
            // -0x50: the exit candidate is the current end.
            let cand = (ex, ey);
            let mut tmin = 1.0f32;
            let mut hit: Option<(usize, usize)> = None; // (rax = prev, r13 = cur)
            let mut prev = n - 1;
            let mut prev_x = last_x;
            for cur in 0..n {
                let prev_y = poly[prev].y;
                let (cx, cy) = (poly[cur].x, poly[cur].y);
                let ax = prev_x - cx;
                let ay = prev_y - cy;
                let len = (ay * ay + ax * ax).sqrt();
                if !(1e-8f64 > f64::from(len)) {
                    let nx = ax / -len;
                    let ny = ay / len;
                    let d_prev = prev_y * nx + prev_x * ny;
                    let d_e = (ey * nx + ex * ny) - d_prev;
                    if !(d_e > 0.0f32) {
                        let d_s = (ny * sx + nx * sy) - d_prev;
                        if !(d_e >= d_s) {
                            let t = d_s / (d_s - d_e);
                            if tmin > t {
                                hit = Some((prev, cur));
                            }
                            tmin = if t < tmin { t } else { tmin };
                        }
                    }
                }
                prev = cur;
                prev_x = cx;
            }
            let Some((a, b)) = hit else {
                *out = Vector2 { x: cand.0, y: cand.1 };
                return;
            };
            let k = if tmin < 0.001f32 { 1.0f32 } else { 1.0f32 - (tmin + -0.0001f32) };
            let wx = k * (ex - sx);
            let wy = k * (ey - sy);
            let gx = poly[b].x - poly[a].x;
            let gy = poly[b].y - poly[a].y;
            let dot = gy * dy + gx * dx;
            if dot < 0.0f32 {
                seen_neg = true;
            } else {
                seen_pos = true;
            }
            let px = ex - wx;
            let py = ey - wy;
            if seen_neg && seen_pos {
                *out = Vector2 { x: px, y: py };
                return;
            }
            let inv = 1.0f32 / (gy * gy + gx * gx).sqrt();
            let ux = inv * gx;
            let uy = inv * gy;
            let proj = uy * wy + wx * ux;
            steps += 1;
            sx = px;
            sy = py;
            ex = proj * ux + px;
            ey = proj * uy + py;
            if steps >= n {
                *out = Vector2 { x: fx, y: fy };
                return;
            }
        }
    }

    /// Recomputes the zoom and rotation parameters.
    /// The scale is metres per pixel and its inverse, from the city's width in the zoom's orthographic view; the pitch is set from the zoom.
    /// Clip planes: near is 0.95 of the distance minus the city's diagonal, at least 4096 per side, divided by cos(pitch); far is 1.5 times the distance. They are applied with `set_ortho`.
    /// The camera offset follows the base yaw plus pi/2 plus rotation * pi/2, and the pitch.
    pub fn update_camera_zoom_and_rotation_params(&self) {
        let zoom_idx = self.zoom.get();
        let cell_px =
            K_VIEWPORT_CELL_PIXEL_WIDTH[zoom_table_index(zoom_idx)].to_f32_lossy() * self.custom_magnification.get();
        let city_w = crate::view_utilities::ViewUtilities::get_city_width_from_ortho_view(16.0, zoom_idx);
        let scale = city_w / cell_px;
        self.meters_per_pixel.set(scale);
        self.pixels_per_meter.set(cell_px / city_w);
        let yaw = self.extra_rotation_angle.get() + 1.5707964f32 + self.rotation.get().to_f32_lossy() * 1.5707964f32;
        let pitch = K_PITCH_VIEW_ANGLE[zoom_table_index(zoom_idx)];
        let w_clamped = if self.city_width.get() > 4096.0f32 { self.city_width.get() } else { 4096.0 };
        let d_clamped = if self.city_depth.get() > 4096.0f32 { self.city_depth.get() } else { 4096.0 };
        let diag = (w_clamped * w_clamped + d_clamped * d_clamped).sqrt();
        let (s7, c7) = sincosf_x86(pitch);
        let dist_cos = diag / c7;
        let dist_scaled = self.target_distance.get() / c7;
        let depth_range = dist_scaled - dist_cos;
        self.pitch.set(pitch);
        let near = (f64::from(depth_range) * 0.95).to_f32_lossy();
        let far = 1.5f32 * dist_scaled;
        let (near, far, eye_dist) = self.set_plane_clearance((near, far), dist_scaled, c7);
        let (near, far) = self.extent_clip_planes((near, far), pitch, yaw, eye_dist, None);
        self.near_clip_distance.set(near);
        self.far_clip_distance.set(far);
        let half_w = f64::from(self.viewport_width.get()) * 0.5;
        let scale_f64 = f64::from(scale);
        let half_w_px = (half_w * scale_f64).to_f32_lossy();
        let half_h_px = (f64::from(self.viewport_height.get()) * 0.5 * scale_f64).to_f32_lossy();
        self.camera().set_ortho(-half_w_px, half_w_px, -half_h_px, half_h_px, near, far);
        let dist = self.target_distance.get();
        let (s6, c6) = sincosf_x86(yaw);
        self.offset_x.set(c6 * dist);
        self.offset_y.set(dist_scaled * s7);
        self.offset_z.set(dist * s6);
    }

    /// Computes the camera's position parameters. The rotation's base plus the offset gives the camera's distance value, and the camera sits at the viewpoint projected onto the offset's line.
    /// Sets the position, looks at the viewpoint with up vector (0, 1, 0), zeroes the offset and projects the base.
    /// The viewport offset is the fractional part of x (x minus its nearest integer) plus the first tweak value, minus the same for y with the second tweak.
    /// Reads values from the view transform's rows (the second row negated), sets the camera plane, and saves the camera's point on that plane, plus its pixel position with the offset.
    pub fn update_camera_position_params(&self) {
        let mut base = [0f32; 3];
        self.get_base_target_position_for_rotation(&mut base, self.rotation.get());
        self.base_target_position.set(base);
        let [bx, by, bz] = base;
        let ox = self.offset_x.get();
        let (o0, o1) = (self.offset_y.get(), self.offset_z.get());
        let mut anchor = [bx + ox, by + o0, o1 + bz];
        let [vx, vy, vz] = self.view_target_position.get();
        let len_sq = o1 * o1 + (ox * ox + o0 * o0);
        let t_proj = if len_sq > 0.0f32 {
            let dz = vz - bz;
            let dy = vy - by;
            let dx = vx - bx;
            1.0f32 - (dx * ox + dy * o0 + dz * o1) / len_sq
        } else {
            0.0
        };
        let mut pos = [vx + ox * t_proj, vy + o0 * t_proj, vz + t_proj * o1];
        // This exists only in Avenue: over a city larger than the original's largest, the plane and the eye on it
        // stand back along the offset by the clearance, so the target stays in front of the eye.
        let clearance = self.plane_clearance.get();
        if clearance > 0.0 && len_sq > 0.0 {
            let k = clearance / len_sq.sqrt();
            for (i, o) in [ox, o0, o1].into_iter().enumerate() {
                anchor[i] += o * k;
                pos[i] += o * k;
            }
        }
        self.target.set(anchor);
        self.camera_position.set(pos);
        let cam = self.camera();
        cam.set_position(&pos);
        cam.look_at(&self.view_target_position.get(), &[0.0, 1.0, 0.0]);
        cam.set_viewport_offset(&[0.0, 0.0]);
        let mut pr = [0f32; 3];
        cam.project(&base, &mut pr);
        let fx = frac_of_projected(pr[0], true);
        let fy = frac_of_projected(pr[1], false);
        let off = [fx + self.viewport_offset_x.get(), self.viewport_offset_y.get() - fy];
        cam.set_viewport_offset(&off);
        let (m, _) = cam.view_xform();
        let fwd = [-m[6], -m[7], -m[8]];
        self.view_direction.set(fwd);
        self.view_row0.set([m[0], m[1], m[2]]);
        self.view_row1.set([m[3], m[4], m[5]]);
        let mut plane = [0f32; 4];
        ::av_lib::geometry_utilities::GeometryUtilities::point_and_vector_to_plane_equation(&pos, &fwd, &mut plane);
        self.camera_plane.set(plane);
        let old = self.camera_plane_position.get();
        let fa0 = self.camera_screen_position.get();
        self.saved_plane_position.set([old[0], old[1], fa0[0], fa0[1]]);
        let mut p2 = Vector2 { x: 0.0, y: 0.0 };
        self.convert_world_point_to_camera_plane_point(&Vector3 { x: pos[0], y: pos[1], z: pos[2] }, &mut p2);
        self.camera_plane_position.set([p2.x, p2.y]);
        let ppm = self.pixels_per_meter.get();
        self.camera_screen_position.set([p2.x * ppm + off[0], ppm * p2.y + off[1]]);
    }

    /// Rebuilds the scroll-bound polygon on the camera plane from the city's corners 1, 0, 2 and 3: 0 and 500 on the left, 2 and 500 on the right.
    /// Corners 1, 0 and 2 get a y margin of half the viewport height in meters minus 0.48 times the scale over the zoom factor, giving the polygon `(1+m, 0+m, 0, 3, 2, 2+m)`.
    pub fn update_scroll_bounds(&self) {
        if self.scroll_bounds_enabled.get() == 0 {
            return;
        }
        let vu = view_utilities().expect("SL::spViewUtilities (the original does not test)");
        self.scroll_bounds_polygon.borrow_mut().clear();
        let mut c = [[0f32; 3]; 4];
        // This exists only in Avenue: see `own_corner_size`.
        let own = self.own_corner_size(vu.city_size());
        for (out, corner) in c.iter_mut().zip([1, 0, 2, 3]) {
            match own {
                Some(size) => {
                    crate::view_utilities::ViewUtilities::city_corner_position(size, self.rotation.get(), corner, out);
                }
                None => vu.get_city_corner_position(corner, out),
            }
        }
        let mut p = [
            Vector2 { x: 0.0, y: 0.0 },
            Vector2 { x: 0.0, y: 0.0 },
            Vector2 { x: 0.0, y: 0.0 },
            Vector2 { x: 0.0, y: 0.0 },
        ];
        for i in 0..4 {
            let w = Vector3 { x: c[i][0], y: c[i][1], z: c[i][2] };
            self.convert_world_point_to_camera_plane_point(&w, &mut p[i]);
        }
        let [l152, mut l72, mut l64, l88] = p;
        let tilt = (f64::from(self.offset_y.get()) * 0.48 / f64::from(self.view_row1.get()[1])).to_f32_lossy();
        let scale_m = f64::from(self.meters_per_pixel.get());
        let y_margin = (scale_m * -0.5 * f64::from(self.viewport_height.get()) + f64::from(tilt)).to_f32_lossy();
        // This exists only in Avenue: on an open giant city's camera (one with zoomed-out levels below zoom 1), the
        // room above the city never goes below 0. At those levels half the screen spans more metres than the tilt
        // allows, and a negative room would drop the polygon's back half below its front half, folding it over
        // itself so every scroll is clamped onto the city's diagonal edges. Every original city keeps the room as
        // computed above.
        let y_margin = if self.min_zoom.get() < 0.0f32 { y_margin.max(0.0f32) } else { y_margin };
        l72.x += -500.0f32;
        l64.x += 500.0f32;
        l64.y += 0.0f32;
        let mut b = self.scroll_bounds_polygon.borrow_mut();
        b.push(Vector2 { x: 0.0f32 + l152.x, y: l152.y + y_margin });
        b.push(Vector2 { x: 0.0f32 + l72.x, y: l72.y + y_margin });
        b.push(Vector2 { x: l72.x, y: l72.y });
        b.push(Vector2 { x: l88.x, y: l88.y });
        b.push(Vector2 { x: l64.x, y: l64.y });
        b.push(Vector2 { x: 0.0f32 + l64.x, y: y_margin + l64.y });
    }

    /// Puts the base and viewpoint on the camera plane and clamps them to the scroll bounds.
    /// If the point moved by more than 0.0001 in x or y, it returns to the world at the viewpoint, drops to the ground along the view direction when it crosses the ground (velocity zeroed), and updates the camera position with kind 3.
    pub fn clamp_target_to_scroll_bounds(&self) {
        let b = self.base_target_position.get();
        let mut l96 = Vector2 { x: 0.0, y: 0.0 };
        self.convert_world_point_to_camera_plane_point(&Vector3 { x: b[0], y: b[1], z: b[2] }, &mut l96);
        let t = self.view_target_position.get();
        let mut l88 = Vector2 { x: 0.0, y: 0.0 };
        self.convert_world_point_to_camera_plane_point(&Vector3 { x: t[0], y: t[1], z: t[2] }, &mut l88);
        let mut l56 = Vector2 { x: 0.0, y: 0.0 };
        self.clamp_scroll_to_bounds(&l96, &l88, &mut l56);
        let dx = l56.x - l88.x;
        if (if dx < 0.0 { -dx } else { dx }) < 0.0001f32 {
            let dy = l56.y - l88.y;
            if (if dy < 0.0 { -dy } else { dy }) < 0.0001f32 {
                return;
            }
        }
        let mut w = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        self.convert_camera_plane_point_to_world_point(&l56, &mut w);
        self.view_target_position.set([w.x, w.y, w.z]);
        let f = self.view_direction.get();
        let mut hit = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        if intersect_with_ground_plane(&w, &Vector3 { x: f[0], y: f[1], z: f[2] }, &mut hit) {
            self.view_target_position.set([hit.x, hit.y, hit.z]);
            self.velocity.set([0.0; 3]);
        }
        self.update_camera_position(3);
    }

    /// Does nothing without a camera. Otherwise sends the before message, updates zoom and rotation
    /// (except in type 3), updates the position, updates the view utilities if present, and updates the
    /// scroll bounds.
    /// Outside types 1 and 2, the scroll bounds are skipped when they already exist, and the function
    /// sends the after message and returns early.
    /// Otherwise it sends the after message and, in type 2, clamps the target to the bounds.
    /// This exists only in Avenue: in [`CameraMode::Free`] the free camera rebuilds the view instead
    /// ([`Self::update_free_camera_position`]), and in [`CameraMode::Orthographic`]
    /// [`Self::update_ortho_camera_position`] runs. Classic runs the body below unchanged.
    pub fn update_camera_position(&self, kind: u32) {
        match self.camera_mode.get() {
            CameraMode::Classic => {}
            CameraMode::Free => {
                self.update_free_camera_position(kind);
                return;
            }
            CameraMode::Orthographic => {
                self.update_ortho_camera_position(kind);
                return;
            }
        }
        if self.camera.borrow().is_none() {
            return;
        }
        self.send_pre_view_change_message(kind);
        if kind != 3 {
            self.update_camera_zoom_and_rotation_params();
        }
        self.update_camera_position_params();
        if let Some(vu) = view_utilities() {
            vu.update_camera_position(self);
            if kind.wrapping_sub(1) >= 2 && !self.scroll_bounds_polygon.borrow().is_empty() {
                self.send_post_view_change_message(kind);
                return;
            }
            self.update_scroll_bounds();
        }
        self.send_post_view_change_message(kind);
        if kind != 2 {
            return;
        }
        self.clamp_target_to_scroll_bounds();
    }
}

// ---------------------------------------------------------------------------------------------
// R10-O0-08a: ctor, COM and serialization, Init/AttachToCamera, zoom, rotation, target, scroll.
// ---------------------------------------------------------------------------------------------

thread_local! {
    /// Set by `set_zoom`; the 3D renderer reads and clears it.
    static MAC_JUST_ZOOMED: Cell<bool> = const { Cell::new(false) };
}

/// Returns the just-zoomed flag.
pub fn mac_just_zoomed() -> bool {
    MAC_JUST_ZOOMED.with(std::cell::Cell::get)
}

/// Sets the just-zoomed flag.
pub fn set_mac_just_zoomed(b: bool) {
    MAC_JUST_ZOOMED.with(|c| c.set(b));
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// `exp2f` of the original's `x86_64` libm: the computation in double rounded to float (like
/// `sincosf_x86`; arm64's `f32::exp2` is not the same routine).
fn exp2f_x86(x: f32) -> f32 {
    f64::from(x).exp2().to_f32_lossy()
}

impl CameraControlImpl {
    /// Starts with all state zeroed, except: a flag at 1, the four limit values at `f32::MAX`, custom magnification 1, zoom 0 (up to 4, or 5 virtually), yaw at -pi/8, pitch 0.5235988, distance 8192, viewport 800x600, scales 1, scroll limits enabled, city 4096 x 4096, and scroll speed 100 / 2^zoom.
    pub fn new() -> Rc<Self> {
        let cc = Rc::new(Self::blank());
        cc.view_row1.set([0.0, 1.0, 0.0]);
        cc.flt_max_values_e0.set([3.4028235e38f32; 6]);
        cc.custom_magnification.set(1.0);
        cc.min_zoom.set(0.0);
        cc.max_int_zoom.set(4.0);
        cc.max_virtual_zoom.set(5.0);
        cc.extra_rotation_angle.set(-0.3926991f32);
        cc.pitch.set(0.5235988f32);
        cc.target_distance.set(8192.0);
        cc.viewport_width.set(800);
        cc.viewport_height.set(600);
        cc.meters_per_pixel.set(1.0);
        cc.pixels_per_meter.set(1.0);
        cc.scroll_bounds_enabled.set(1);
        cc.city_width.set(4096.0);
        cc.city_depth.set(4096.0);
        let mut sp = [0f32; 5];
        for (i, v) in sp.iter_mut().enumerate() {
            *v = 100.0f32 / (1i32 << i).to_f32_lossy();
        }
        cc.scroll_speed.set(sp);
        CAMERA_CONTROLS.with(|s| s.publish(&cc));
        cc
    }

    /// The camera control behind any handle to it (its interface, its serializable or unknown
    /// face, a view's zoom seam), read from this crate's typed slot. None for an object this
    /// crate did not create (a test double).
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<CameraControlImpl>> {
        CAMERA_CONTROLS.with(|s| s.get(handle))
    }

    /// Releases the camera.
    pub fn shutdown(&self) {
        self.camera.borrow_mut().take();
    }

    /// `prev_zoom = new_zoom = *(u64*)&zoom` (the zoom and the rotation from before and from now, 8 bytes each).
    fn copy_zoom_rotation_to(&self, lo: &Cell<u32>, hi: &Cell<u32>) {
        lo.set(self.zoom.get().cast_unsigned());
        hi.set(self.rotation.get().cast_unsigned());
    }

    /// Does nothing if it is the same camera. Otherwise it takes a reference to the new camera, releases the old one, and sets the viewport to the stored width and height.
    /// The viewport call has no null check, so a missing camera is not handled.
    /// If already initialized, updates the camera position with kind 0.
    pub fn attach_to_camera(&self, cam: Option<Rc<dyn ControlCamera>>) {
        let same = match (self.camera.borrow().as_ref(), cam.as_ref()) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        *self.camera.borrow_mut() = cam.clone();
        cam.expect("cS3DCamera null (the original crashes in SetViewport)")
            .set_viewport(self.viewport_width.get().to_f32_lossy(), self.viewport_height.get().to_f32_lossy());
        if self.initialized.get() == 0 {
            return;
        }
        self.update_camera_position(0);
    }

    /// Runs only once. Without a prior read, the point becomes the target; with a prior read, the zoom and rotation values read earlier are kept in the saved fields.
    /// Then attaches the camera and updates the camera position with kind 0.
    pub fn init(&self, p: &Vector3, cam: Option<Rc<dyn ControlCamera>>) -> bool {
        if self.initialized.get() != 0 {
            return true;
        }
        if self.read_done.get() == 0 {
            self.view_target_position.set([p.x, p.y, p.z]);
        } else {
            self.copy_zoom_rotation_to(&self.new_zoom, &self.new_rotation);
        }
        self.attach_to_camera(cam);
        self.update_camera_position(0);
        self.initialized.set(1);
        true
    }

    /// Moves by distance times the per-zoom speed in the direction of the angle on the camera plane (x += cos, y -= sin), keeping within the scroll bounds.
    /// Returns the viewpoint to the world and drops it to the terrain along the view direction. A pick with no hit uses ground y = 0; with no terrain view, the viewpoint stays where it is.
    /// Then updates the camera position with kind 3. Returns nothing.
    pub fn scroll_by_viewport_angle(&self, angle: f32, dist: f32) {
        let (s, c) = sincosf_x86(angle);
        let step = dist * self.current_scroll_speed();
        let dx = c * step;
        let dy = step * s;
        let t = self.view_target_position.get();
        let mut l112 = Vector2 { x: 0.0, y: 0.0 };
        self.convert_world_point_to_camera_plane_point(&Vector3 { x: t[0], y: t[1], z: t[2] }, &mut l112);
        let l104 = Vector2 { x: dx + l112.x, y: l112.y - dy };
        let mut l96 = Vector2 { x: 0.0, y: 0.0 };
        self.clamp_scroll_to_bounds(&l112, &l104, &mut l96);
        let mut w = Vector3 { x: t[0], y: t[1], z: t[2] };
        self.convert_camera_plane_point_to_world_point(&l96, &mut w);
        self.view_target_position.set([w.x, w.y, w.z]);
        let f = self.view_direction.get();
        let dir = Vector3 { x: f[0], y: f[1], z: f[2] };
        let mut l64 = [0f32; 3];
        let tv = ::av_lib::sl_accessor::terrain_view().expect("SL::TerrainView (the original does not test)");
        if !tv.pick(&w, &dir, None, Some(&mut l64), true) {
            let mut hit = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            if !intersect_with_ground_plane(&w, &dir, &mut hit) {
                self.update_camera_position(3);
                return;
            }
            l64 = [hit.x, hit.y, hit.z];
        }
        self.view_target_position.set(l64);
        self.update_camera_position(3);
    }

    /// The per-zoom scroll speed (the constructor's `100 / 2^zoom`).
    /// This exists only in Avenue: at a zoomed-out level below zoom 1 ([`Self::overview_level`]) the series goes on
    /// (200 at -1, 400 at -2), so a scroll crosses as much of the wider view as it does at zoom 1.
    fn current_scroll_speed(&self) -> f32 {
        let speed = self.scroll_speed.get()[zoom_table_index(self.zoom.get())];
        match self.overview_level() {
            0 => speed,
            level => speed * exp2f_x86(level.wrapping_neg().to_f32_lossy()),
        }
    }

    /// Sets the just-zoomed flag. A zoom between the upper limit and the upper limit plus 4 becomes the upper limit, with magnification `exp2(zoom - upper)`; otherwise magnification is 1.
    /// This exists only in Avenue: a zoom from `min_zoom` up to 0 (only an open giant city's camera has `min_zoom`
    /// below 0) becomes zoom 0 with magnification `exp2(zoom)`, a zoomed-out level ([`Self::overview_level`]).
    /// Returns false for zooms outside the limits, or equal to the current zoom and magnification.
    /// Otherwise it sets the magnification (updating the position with kind 4 if it changes), stores the previous zoom and rotation, then the integer zoom, then the current zoom and rotation, and updates with kind 2.
    /// Returns true after the update.
    pub fn set_zoom(&self, z: f32) -> bool {
        set_mac_just_zoomed(true);
        let min_z = self.min_zoom.get();
        let (zoom, mag) = if z >= min_z && self.max_virtual_zoom.get() >= z && z > self.max_int_zoom.get() {
            let upper = self.max_int_zoom.get();
            (upper, exp2f_x86(z - upper))
        } else if z >= min_z && z < 0.0f32 {
            (0.0f32, exp2f_x86(z))
        } else {
            (z, 1.0f32)
        };
        if !(zoom >= min_z) || !(self.max_int_zoom.get() >= zoom) {
            return false;
        }
        let cur_zoom = self.zoom.get().to_f32_lossy();
        let cur_mag = self.custom_magnification.get();
        if zoom == cur_zoom && mag == cur_mag {
            return false;
        }
        if cur_mag < 1000.0f32 && cur_mag != mag && cur_mag > 0.0f32 {
            self.custom_magnification.set(mag);
            self.update_camera_position(4);
        }
        self.copy_zoom_rotation_to(&self.prev_zoom, &self.prev_rotation);
        self.zoom.set(cvttss2si(zoom));
        self.copy_zoom_rotation_to(&self.new_zoom, &self.new_rotation);
        self.update_camera_position(2);
        true
    }

    /// Steps the virtual zoom ([`Self::get_virtual_zoom`]) up by 1, if it is below the upper limit, via `set_zoom`. Otherwise returns false.
    /// The original steps from the zoom plus 1 when magnification exceeds 1.5; this exists only in Avenue: from a
    /// zoomed-out level below zoom 1, from that level.
    pub fn zoom_in(&self) -> bool {
        let cur = self.get_virtual_zoom();
        if self.max_virtual_zoom.get() > cur.to_f32_lossy() {
            return self.set_zoom((cur + 1).to_f32_lossy());
        }
        false
    }

    /// Steps the virtual zoom ([`Self::get_virtual_zoom`]) down by 1, if it is above the lowest zoom, via `set_zoom`. Otherwise returns false.
    /// The original's lowest zoom is 0; this exists only in Avenue: an open giant city's camera steps on down to its
    /// zoomed-out levels ([`Self::lowest_zoom`]).
    pub fn zoom_out(&self) -> bool {
        let next = self.get_virtual_zoom();
        if next <= self.lowest_zoom() {
            return false;
        }
        self.set_zoom((next - 1).to_f32_lossy())
    }

    /// Sets the custom magnification only if the current one is in (0, 1000) and the new one differs (NaN counts as different), then updates the camera position with kind 4.
    pub fn set_custom_magnification(&self, m: f32) {
        let cur_mag = self.custom_magnification.get();
        if cur_mag < 1000.0f32 && cur_mag != m && cur_mag > 0.0f32 {
            self.custom_magnification.set(m);
            self.update_camera_position(4);
        }
    }

    /// Rotations above 3 (as unsigned) or equal to the current one return true without change.
    /// Otherwise it stores the previous zoom and rotation, then the new rotation and current zoom and rotation, updates with kind 2, and returns true.
    pub fn set_rotation(&self, r: i32) -> bool {
        if r.cast_unsigned() > 3 || self.rotation.get() == r {
            return true;
        }
        self.copy_zoom_rotation_to(&self.prev_zoom, &self.prev_rotation);
        self.rotation.set(r);
        self.copy_zoom_rotation_to(&self.new_zoom, &self.new_rotation);
        self.update_camera_position(2);
        true
    }

    /// Sets the rotation to `(rotation + 1) % 4`, using C-style remainder.
    pub fn rotate_left(&self) -> bool {
        self.set_rotation(self.rotation.get().wrapping_add(1).wrapping_rem(4))
    }

    /// Sets the rotation to `(rotation + 3) % 4`.
    pub fn rotate_right(&self) -> bool {
        self.set_rotation(self.rotation.get().wrapping_add(3).wrapping_rem(4))
    }

    /// Sets zoom and rotation together. Zoom works as in `set_zoom`: above the upper limit and up to the upper limit plus 4 it becomes the upper limit, with `exp2` magnification.
    /// Zoom must be within the limits and rotation at most 3 (unsigned). The custom magnification is set inline.
    /// If zoom or rotation changes, the previous and current values are stored and the position is updated with kind 2.
    /// Returns false when nothing changes or limits fail; otherwise returns true.
    pub fn set_zoom_and_rotation(&self, zoom: i32, rot: i32) -> bool {
        let mut a2 = zoom;
        let zoom_f = a2.to_f32_lossy();
        let min_zoom = self.min_zoom.get();
        let mut mag = 1.0f32;
        if zoom_f >= min_zoom && self.max_virtual_zoom.get() >= zoom_f {
            let max_int = self.max_int_zoom.get();
            if zoom_f > max_int {
                mag = exp2f_x86(zoom_f - max_int);
                a2 = cvttss2si(max_int);
            } else if zoom_f < 0.0f32 {
                // This exists only in Avenue: a zoomed-out level of a giant city, as in `set_zoom`.
                mag = exp2f_x86(zoom_f);
                a2 = 0;
            }
        }
        let zoom_clamped_f = a2.to_f32_lossy();
        if zoom_clamped_f >= min_zoom && rot.cast_unsigned() <= 3 && self.max_int_zoom.get() >= zoom_clamped_f {
            let custom_mag = self.custom_magnification.get();
            if custom_mag < 1000.0f32 && custom_mag != mag && custom_mag > 0.0f32 {
                self.custom_magnification.set(mag);
                self.update_camera_position(4);
            }
            if a2 == self.zoom.get() && self.rotation.get() == rot {
                return false;
            }
            self.copy_zoom_rotation_to(&self.prev_zoom, &self.prev_rotation);
            self.zoom.set(a2);
            self.rotation.set(rot);
            self.copy_zoom_rotation_to(&self.new_zoom, &self.new_rotation);
            self.update_camera_position(2);
            return true;
        }
        false
    }

    /// Returns false if any axis is NaN or outside [-100000, 100000].
    /// Otherwise sets the viewpoint to the point, zeroes velocity, updates the position with kind 3, and returns true.
    pub fn set_view_target_position(&self, p: &Vector3) -> bool {
        if is_nan_bits(p.x) || is_nan_bits(p.y) || is_nan_bits(p.z) {
            return false;
        }
        for v in [p.x, p.y, p.z] {
            if !(-100000.0f32..=100000.0f32).contains(&v) {
                return false;
            }
        }
        self.view_target_position.set([p.x, p.y, p.z]);
        self.velocity.set([0.0; 3]);
        self.update_camera_position(3);
        true
    }

    /// Does nothing if the values equal the stored tweak values. Otherwise stores them and updates the camera position with kind 5.
    /// Returns nothing.
    pub fn set_camera_position_tweak_add(&self, x: f32, y: f32) {
        if self.viewport_offset_x.get() == x && self.viewport_offset_y.get() == y {
            return;
        }
        self.viewport_offset_x.set(x);
        self.viewport_offset_y.set(y);
        self.update_camera_position(5);
    }

    /// Sends the post-view-change message with 0.
    pub fn send_view_change_message(&self) {
        self.send_post_view_change_message(0);
    }

    /// This exists only in Avenue: sets the world the view must reach, `[x0, z0, x1, z1]` metres (the open city and
    /// the neighbouring cities drawn around it), for the classic and orthographic clip planes and the free camera's
    /// far plane; `None` gives the original planes back. An extent that is not finite or is empty is taken as
    /// `None`. When the planes of an initialised camera do not reach the extent the horizon wants now
    /// ([`Self::reached_extent`]), the view is updated at once: a new extent, or the same one again after planes
    /// computed while the horizon was not drawn (a thumbnail writes the original's planes).
    pub fn set_world_extent(&self, extent: Option<[f32; 4]>) {
        self.free_camera.borrow_mut().set_world_extent(extent);
        let extent = self.free_camera.borrow().world_extent();
        self.world_extent.set(extent);
        let wanted = Self::reached_extent(extent);
        if self.initialized.get() == 0 || self.planes_extent.get() == wanted {
            return;
        }
        self.update_camera_position(1);
        self.planes_extent.set(wanted);
    }

    /// This exists only in Avenue: the world extent the classic and orthographic clip planes reach, `extent` while
    /// the region horizon is drawn ([`crate::horizon_rules::active`]: the legacy horizon or a rule asks for it); `None` (the original's planes) in deterministic runs and inside thumbnail and
    /// readback scopes, which must look as the original's.
    fn reached_extent(extent: Option<[f32; 4]>) -> Option<[f32; 4]> {
        extent.filter(|_| crate::horizon_rules::active())
    }

    /// This exists only in Avenue: how far (metres) the classic and orthographic cameras stand back along their view
    /// axis past the original's place, for a view whose pitch has the cosine `cos_pitch`.
    ///
    /// The original puts the camera plane `target_distance / cos(pitch)` from the rotation's base corner and looks
    /// from the view target's projection on that plane at the target. Up to its largest city (4096 m a side) every
    /// point of the city lies well in front of the plane. A larger city reaches past it: a view target there lies
    /// behind the eye, which turns around to face it and looks up from under the ground, so nothing of the view is
    /// drawn. The camera backs off by as much as the city's diagonal exceeds the 4096 m city's, over `cos_pitch`,
    /// which keeps every target at least as far in front of the eye as the original keeps its largest city's. Zero
    /// for every city up to 4096 m a side, and for a camera that does not show an open city (the region view's,
    /// whose target always stands `target_distance / cos(pitch)` in front of the eye).
    fn large_city_clearance(&self, cos_pitch: f32) -> f32 {
        let (w, d) = (self.city_width.get(), self.city_depth.get());
        if !self.shows_open_city.get() || !(w > ORIGINAL_MAX_CITY_SIDE || d > ORIGINAL_MAX_CITY_SIDE) {
            return 0.0;
        }
        let diag = w.max(ORIGINAL_MAX_CITY_SIDE).hypot(d.max(ORIGINAL_MAX_CITY_SIDE));
        let clearance = (diag - ORIGINAL_MAX_CITY_SIDE * std::f32::consts::SQRT_2) / cos_pitch;
        if clearance.is_finite() && clearance > 0.0 { clearance } else { 0.0 }
    }

    /// This exists only in Avenue: the city size the scroll bounds take their corners from instead of the view
    /// utilities' (whose size is `vu_size`), or `None` to read the view utilities' corners as the original does.
    ///
    /// An open city's view sets the camera's size on `CityPostInit` before the renderer gives the view utilities the
    /// new city's size, so the bounds built then read the size the view utilities still hold: the 4096 m they start
    /// with, or the previous city's. The bounds are kept until a zoom or a turn, and over a giant city they held the
    /// view target inside the original's largest city: the view could not scroll on toward the giant city's near
    /// edge. Whenever either size is past the original's largest, the camera's own size (the open city's) is taken;
    /// otherwise every number is the original's.
    fn own_corner_size(&self, vu_size: Option<[f32; 2]>) -> Option<[f32; 2]> {
        if !self.shows_open_city.get() {
            return None;
        }
        let own = [self.city_width.get(), self.city_depth.get()];
        let past_original = |s: [f32; 2]| s[0] > ORIGINAL_MAX_CITY_SIDE || s[1] > ORIGINAL_MAX_CITY_SIDE;
        (past_original(own) || vu_size.is_some_and(past_original)).then_some(own)
    }

    /// This exists only in Avenue: stores [`Self::large_city_clearance`] for [`Self::update_camera_position_params`]
    /// and moves the original's clip planes `(near, far)` and the eye's distance `eye_dist` from the base corner back
    /// by it. An orthographic view draws the same picture when its eye and both planes move along its axis. Answers
    /// them unchanged when the clearance is 0.
    fn set_plane_clearance(&self, (near, far): (f32, f32), eye_dist: f32, cos_pitch: f32) -> (f32, f32, f32) {
        let clearance = self.large_city_clearance(cos_pitch);
        self.plane_clearance.set(clearance);
        if clearance > 0.0 { (near + clearance, far + clearance, eye_dist + clearance) } else { (near, far, eye_dist) }
    }

    /// This exists only in Avenue: the classic and orthographic clip planes, `vanilla` (the original's near and
    /// far), widened while a world extent is set and the horizon is drawn ([`Self::reached_extent`]) so every corner
    /// of the extent's world box lies [`WORLD_EXTENT_MARGIN_M`](crate::free_camera::WORLD_EXTENT_MARGIN_M) inside
    /// them. A point's depth is its distance along the view direction from the plane the camera moves in, which lies
    /// `center_dist` before the rotation's base target, so the planes hold wherever the view scrolls. Otherwise,
    /// `vanilla` exactly.
    ///
    /// `ortho_top` is the orthographic camera's view target and the half height of its view (metres). Its planes are
    /// worked out again whenever the view moves, and the far plane also reaches the ground (y = 0) under the top
    /// edge of the view: at a low pitch the view looks out past the region's edge, and the background grid must
    /// reach the top of the screen instead of ending in a straight line with nothing drawn above it.
    fn extent_clip_planes(
        &self,
        vanilla: (f32, f32),
        pitch: f32,
        yaw: f32,
        center_dist: f32,
        ortho_top: Option<([f32; 3], f32)>,
    ) -> (f32, f32) {
        let reached = Self::reached_extent(self.world_extent.get());
        self.planes_extent.set(reached);
        let Some(extent) = reached else { return vanilla };
        let (sp, cp) = sincosf_x86(pitch);
        let (sy, cy) = sincosf_x86(yaw);
        let forward = [-(f64::from(cy) * f64::from(cp)), -f64::from(sp), -(f64::from(sy) * f64::from(cp))];
        let mut base = [0f32; 3];
        self.get_base_target_position_for_rotation(&mut base, self.rotation.get());
        let depth_of = |c: [f32; 3]| {
            f64::from(center_dist) + (0..3).map(|i| (f64::from(c[i]) - f64::from(base[i])) * forward[i]).sum::<f64>()
        };
        let depths = crate::free_camera::world_extent_corners(extent).map(depth_of);
        // The top edge's rays start `half_height` above the target's ray in the camera's plane, at the target's
        // depth, and run down at the pitch until they meet the ground.
        let top_ground = ortho_top.filter(|_| sp > 1e-4).map(|(target, half_height)| {
            depth_of(target) + (f64::from(target[1]) + f64::from(half_height) * f64::from(cp)) / f64::from(sp)
        });
        let margin = f64::from(crate::free_camera::WORLD_EXTENT_MARGIN_M);
        let deepest = depths.iter().copied().chain(top_ground).fold(f64::NEG_INFINITY, f64::max);
        let near = (depths.iter().copied().fold(f64::INFINITY, f64::min) - margin).to_f32_lossy();
        let far = (deepest + margin).to_f32_lossy();
        if !(near.is_finite() && far.is_finite()) {
            return vanilla;
        }
        (vanilla.0.min(near), vanilla.1.max(far))
    }

    /// Stores the city width and height. If already initialized, clears the scroll bounds and updates the camera position with kind 1.
    pub fn set_city_size(&self, w: f32, h: f32) {
        self.city_width.set(w);
        self.city_depth.set(h);
        if self.initialized.get() == 0 {
            return;
        }
        self.scroll_bounds_polygon.borrow_mut().clear();
        self.update_camera_position(1);
    }

    /// This exists only in Avenue: [`Self::set_city_size`] for the camera of an open city's view, whose target
    /// scrolls over the city's ground. Over a city larger than the original's largest the camera then stands back
    /// far enough to keep the whole city in front of it ([`Self::large_city_clearance`]), and `min_zoom` drops below 0
    /// by the city's zoomed-out levels ([`large_city_overview_levels`]); up to 4096 m a side it is `set_city_size`
    /// exactly, `min_zoom` staying the original's 0. A view at a zoomed-out level the new size does not have comes
    /// back to the lowest one it has.
    pub fn set_open_city_size(&self, w: f32, h: f32) {
        self.shows_open_city.set(true);
        let level = self.overview_level();
        let lowest = large_city_overview_levels(w, h).wrapping_neg();
        self.min_zoom.set(lowest.to_f32_lossy());
        if level < lowest {
            self.custom_magnification.set(exp2f_x86(lowest.to_f32_lossy()));
        }
        self.set_city_size(w, h);
    }
}

// This section exists only in Avenue (free camera, Phase 2B-2). Nothing below exists in the
// original game; in Classic mode none of it runs, and `restore_classic` hands the view back to the
// original code path.

impl CameraControlImpl {
    /// Which camera drives the view.
    pub fn camera_mode(&self) -> CameraMode {
        self.camera_mode.get()
    }

    /// True in [`CameraMode::Free`].
    pub fn free_camera_active(&self) -> bool {
        self.camera_mode.get() == CameraMode::Free
    }

    /// True in [`CameraMode::Orthographic`].
    pub fn ortho_camera_active(&self) -> bool {
        self.camera_mode.get() == CameraMode::Orthographic
    }

    /// Switches the camera. Entering Free seeds the pose from the classic view (target, the zoom's
    /// distance and pitch, the rotation's yaw) so the switch does not jump; entering Orthographic
    /// seeds its pose the same way (the stage of the zoom, multiplier 1). Leaving Free is
    /// [`Self::restore_classic`]; leaving Orthographic rebuilds the original view from the zoom and
    /// rotation it kept in sync. False when the mode was already `mode`.
    pub fn set_camera_mode(&self, mode: CameraMode) -> bool {
        let from = self.camera_mode.get();
        if from == mode {
            return false;
        }
        match from {
            CameraMode::Free => {
                self.restore_classic();
            }
            CameraMode::Orthographic => {
                self.camera_mode.set(CameraMode::Classic);
                if mode == CameraMode::Classic {
                    self.update_camera_position(0);
                }
            }
            CameraMode::Classic => {}
        }
        match mode {
            CameraMode::Classic => true,
            CameraMode::Free => {
                self.sync_free_projection_inputs();
                {
                    let mut fc = self.free_camera.borrow_mut();
                    let (z, r) = (self.zoom.get().clamp(0, 4), self.rotation.get().rem_euclid(4));
                    fc.cancel_animation();
                    let pose = FreeCameraPose { target: self.view_target_position.get(), ..fc.pose() };
                    fc.set_pose(pose);
                    fc.snap_to_bucket(z, r);
                }
                self.camera_mode.set(CameraMode::Free);
                self.apply_free_camera(0);
                true
            }
            CameraMode::Orthographic => {
                let (z, r) = (self.zoom.get().clamp(0, 4), self.rotation.get().rem_euclid(4));
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let pose = OrthoCameraPose {
                    target: self.view_target_position.get(),
                    yaw: self.classic_yaw_f32(r),
                    pitch: crate::free_camera::classic_pitch(z),
                    zoom_stage: Some((z + 1) as u8),
                    zoom_mult: 1.0,
                };
                self.ortho_camera.borrow_mut().set_pose(pose);
                self.camera_mode.set(CameraMode::Orthographic);
                self.update_camera_position(0);
                true
            }
        }
    }

    /// Leaves Free mode: the target becomes the classic view target, the zoom and rotation snap to
    /// the free camera's committed bucket, the port perspective and free frustum are dropped and the
    /// original `UpdateCameraPosition` rebuilds the exact original ortho view (type 2 when the
    /// bucket differs from the current zoom/rotation, so the zoom messages go out; type 0 otherwise).
    /// False when not in Free mode.
    pub fn restore_classic(&self) -> bool {
        if self.camera_mode.get() != CameraMode::Free {
            return false;
        }
        let (z, r, target) = {
            let mut fc = self.free_camera.borrow_mut();
            fc.cancel_animation();
            fc.update_bucket();
            let (z, r) = fc.bucket();
            (z, r, fc.pose().target)
        };
        self.camera_mode.set(CameraMode::Classic);
        self.view_target_position.set(target);
        self.velocity.set([0.0; 3]);
        if let Some(cam) = self.camera.borrow().clone() {
            cam.clear_port_perspective();
        }
        if let Some(vu) = view_utilities() {
            vu.set_free_frustum(None);
        }
        if z != self.zoom.get() || r != self.rotation.get() {
            self.copy_zoom_rotation_to(&self.prev_zoom, &self.prev_rotation);
            self.zoom.set(z);
            self.rotation.set(r);
            self.copy_zoom_rotation_to(&self.new_zoom, &self.new_rotation);
            self.update_camera_position(2);
        } else {
            self.update_camera_position(0);
        }
        true
    }

    /// Sets the free pose (clamped; cancels a running animation) and, in Free mode, applies it.
    /// False and nothing changed on NaN/Inf.
    pub fn set_free_pose(&self, pose: FreeCameraPose) -> bool {
        let ok = {
            let mut fc = self.free_camera.borrow_mut();
            let ok = fc.set_pose(pose);
            if ok {
                fc.cancel_animation();
            }
            ok
        };
        if ok && self.free_camera_active() {
            self.apply_free_camera(3);
        }
        ok
    }

    /// The free pose.
    pub fn free_pose(&self) -> FreeCameraPose {
        self.free_camera.borrow().pose()
    }

    /// A copy of the whole free camera state.
    pub fn free_camera_state(&self) -> FreeCameraState {
        self.free_camera.borrow().clone()
    }

    /// Sets the free lens (see `FreeCameraState::set_lens`) and, in Free mode, applies it.
    ///
    /// A changed field of view changes which ground is visible, so it goes out as a view-rotate
    /// change (kind 3) and the visible terrain metrics and the model load rect are rebuilt; a change
    /// of only the clip planes goes out as the plain lens refresh (kind 4).
    pub fn set_free_lens(&self, lens: FreeCameraLens) -> bool {
        let before = self.free_camera.borrow().lens();
        let ok = self.free_camera.borrow_mut().set_lens(lens);
        if ok && self.free_camera_active() {
            let after = self.free_camera.borrow().lens();
            self.apply_free_camera(if after.fov_y_deg != before.fov_y_deg { 3 } else { 4 });
        }
        ok
    }

    /// Turns the pitch-adaptive telephoto lens on or off (see `free_camera::effective_fov_deg`)
    /// and, in Free mode, applies it as a view-rotate change (the visible ground changes).
    pub fn set_free_telephoto(&self, on: bool) {
        let changed = {
            let mut fc = self.free_camera.borrow_mut();
            let changed = fc.telephoto() != on;
            fc.set_telephoto(on);
            changed
        };
        if changed && self.free_camera_active() {
            self.apply_free_camera(3);
        }
    }

    /// Sets the least eye height above the terrain (see `FreeCameraState::set_ground_clearance`)
    /// and, in Free mode, applies it. False on NaN/Inf or a negative value.
    pub fn set_free_ground_clearance(&self, meters: f32) -> bool {
        let ok = self.free_camera.borrow_mut().set_ground_clearance(meters);
        if ok && self.free_camera_active() {
            self.apply_free_camera(3);
        }
        ok
    }

    /// Installs (or removes, with `None`) the terrain height query the free camera keeps its eye above.
    pub fn set_terrain_height_query(&self, query: Option<TerrainHeightFn>) {
        *self.terrain_height.borrow_mut() = query;
        if self.free_camera_active() {
            self.apply_free_camera(3);
        }
    }

    /// Sets the free limits (see `FreeCameraState::set_limits`) and, in Free mode, applies them.
    pub fn set_free_limits(&self, limits: FreeCameraLimits) -> bool {
        let ok = self.free_camera.borrow_mut().set_limits(limits);
        if ok && self.free_camera_active() {
            self.apply_free_camera(3);
        }
        ok
    }

    /// `AnimateTo` with cubic ease-in-out over `seconds` (a camera bookmark); advanced by
    /// [`Self::tick_free_camera`]. False and nothing changed on NaN/Inf.
    pub fn animate_free_to(&self, pose: FreeCameraPose, seconds: f32) -> bool {
        let ok =
            self.free_camera.borrow_mut().animate_to(pose, seconds, crate::free_camera::FreeCameraEase::CubicInOut);
        if ok && seconds <= 0.0 && self.free_camera_active() {
            self.apply_free_camera(3);
        }
        ok
    }

    /// Advances the free camera animation by `dt_secs` (call once per displayed frame); in Free
    /// mode applies the new pose. True when the pose changed.
    pub fn tick_free_camera(&self, dt_secs: f32) -> bool {
        if !self.free_camera_active() {
            return false;
        }
        let changed = self.free_camera.borrow_mut().tick(dt_secs);
        if changed {
            self.apply_free_camera(3);
        }
        changed
    }

    /// The free camera's aspect and classic zoom distances follow the viewport.
    fn sync_free_projection_inputs(&self) {
        let (w, h) = (self.viewport_width.get().to_f32_lossy(), self.viewport_height.get().to_f32_lossy());
        let mut fc = self.free_camera.borrow_mut();
        if w > 0.0 && h > 0.0 {
            fc.set_aspect(w / h);
        }
        let d = crate::free_camera::classic_zoom_distances(h, fc.lens().fov_y_deg);
        fc.set_zoom_distances(d);
    }

    /// The Free branch of `UpdateCameraPosition`: type 2 (an outside `SetZoom`/`SetRotation`/
    /// `SetZoomAndRotation` already wrote `zoom`/`rotation`) moves the free pose to that bucket's
    /// nominal distance and yaw; type 3 (`SetViewTargetPosition`, scrolling) moves its target to
    /// the view target position. Then [`Self::apply_free_camera`].
    fn update_free_camera_position(&self, kind: u32) {
        self.sync_free_projection_inputs();
        {
            let mut fc = self.free_camera.borrow_mut();
            let (z, r) = (self.zoom.get(), self.rotation.get());
            if kind == 2 && fc.bucket() != (z, r) {
                fc.snap_to_bucket(z, r);
            }
            if kind == 3 {
                let pose = FreeCameraPose { target: self.view_target_position.get(), ..fc.pose() };
                fc.set_pose(pose);
            }
        }
        self.apply_free_camera(kind);
    }

    /// Pushes the free pose onto the control's view members, the 3D camera (port view matrix and
    /// perspective) and the view utilities (classic update, then the 6-plane frustum). A bucket
    /// change from the hysteresis updates `prev_zoom` through `new_zoom` as `SetZoomAndRotation`
    /// does and goes out as a type-2 (zoom) change; otherwise the messages are those of `kind`.
    fn apply_free_camera(&self, kind: u32) {
        let terrain = self.terrain_height.borrow().clone();
        let (bucket_changed, pose, basis, view, lens, aspect, frustum, fov_y_deg, near, lifted) = {
            let mut fc = self.free_camera.borrow_mut();
            // The eye never ends under the terrain (a blank screen on hills at low pitch).
            let lifted = terrain.as_ref().is_some_and(|height| fc.clamp_eye_above_terrain(&**height));
            let changed = fc.update_bucket();
            (
                changed,
                fc.pose(),
                fc.basis(),
                fc.view_matrix(),
                fc.lens(),
                fc.aspect(),
                fc.frustum(),
                fc.effective_fov_deg(),
                fc.effective_near(),
                lifted,
            )
        };
        let mut kind = kind;
        if lifted && kind == 4 {
            // The visible ground moved, not only the clip planes.
            kind = 3;
        }
        if bucket_changed {
            let (z, r) = self.free_camera.borrow().bucket();
            if (z, r) != (self.zoom.get(), self.rotation.get()) {
                self.copy_zoom_rotation_to(&self.prev_zoom, &self.prev_rotation);
                self.zoom.set(z);
                self.rotation.set(r);
                self.copy_zoom_rotation_to(&self.new_zoom, &self.new_rotation);
                kind = 2;
            }
        }
        // The members the classic helpers (plane conversions, scrolling, picking) read.
        self.view_target_position.set(pose.target);
        self.camera_position.set(basis.eye);
        self.target.set(basis.eye);
        self.view_direction.set(basis.forward);
        self.view_row0.set(basis.right);
        self.view_row1.set(basis.up);
        self.pitch.set(pose.pitch);
        self.near_clip_distance.set(near);
        self.far_clip_distance.set(lens.far);
        let mut plane = [0f32; 4];
        ::av_lib::geometry_utilities::GeometryUtilities::point_and_vector_to_plane_equation(
            &basis.eye,
            &basis.forward,
            &mut plane,
        );
        self.camera_plane.set(plane);
        let Some(cam) = self.camera.borrow().clone() else { return };
        self.send_pre_view_change_message(kind);
        cam.set_port_view_matrix(&view, &pose.target);
        cam.set_port_perspective(fov_y_deg.to_radians(), aspect, near, lens.far);
        if let Some(vu) = view_utilities() {
            vu.update_camera_position(self);
            vu.set_free_frustum(Some(frustum));
        }
        self.send_post_view_change_message(kind);
    }

    /// The orthographic pose.
    pub fn ortho_pose(&self) -> OrthoCameraPose {
        self.ortho_camera.borrow().pose()
    }

    /// A copy of the orthographic camera state.
    pub fn ortho_camera_state(&self) -> OrthoCameraState {
        *self.ortho_camera.borrow()
    }

    /// Sets the orthographic pose (clamped) and, in Orthographic mode, applies it. False and nothing
    /// changed on NaN/Inf.
    pub fn set_ortho_pose(&self, pose: OrthoCameraPose) -> bool {
        let ok = self.ortho_camera.borrow_mut().set_pose(pose);
        if ok && self.ortho_camera_active() {
            self.view_target_position.set(self.ortho_camera.borrow().pose().target);
            self.update_camera_position(4);
        }
        ok
    }

    /// Sets the orthographic target clamp `[min_x, min_z, max_x, max_z]` (see
    /// `OrthoCameraState::set_target_bounds`) and, in Orthographic mode, applies it.
    pub fn set_ortho_target_bounds(&self, bounds: Option<[f32; 4]>) -> bool {
        let ok = self.ortho_camera.borrow_mut().set_target_bounds(bounds);
        if ok && self.ortho_camera_active() {
            self.view_target_position.set(self.ortho_camera.borrow().pose().target);
            self.update_camera_position(3);
        }
        ok
    }

    /// Orbits the orthographic camera by `d_yaw` / `d_pitch` radians and, in Orthographic mode,
    /// applies it.
    pub fn ortho_orbit(&self, d_yaw: f32, d_pitch: f32) -> bool {
        let ok = self.ortho_camera.borrow_mut().orbit(d_yaw, d_pitch);
        if ok && self.ortho_camera_active() {
            self.update_camera_position(4);
        }
        ok
    }

    /// Smooth orthographic zoom (see `OrthoCameraState::zoom_by`; `< 1` zooms in) and, in
    /// Orthographic mode, applies it.
    pub fn ortho_zoom_by(&self, factor: f32) -> bool {
        let (z, mag) = (self.zoom.get(), self.custom_magnification.get());
        let ok = self.ortho_camera.borrow_mut().zoom_by(factor, z, mag);
        if ok && self.ortho_camera_active() {
            self.update_camera_position(4);
        }
        ok
    }

    /// The classic yaw for rotation `r`, computed in f32 as the base yaw plus pi/2 plus `r * pi/2`, so an orthographic pose seeded from it reproduces the classic view bit for bit.
    fn classic_yaw_f32(&self, r: i32) -> f32 {
        self.extra_rotation_angle.get() + 1.5707964f32 + r.to_f32_lossy() * 1.5707964f32
    }

    /// The orthographic branch of the position update. It runs the same steps in order (before message, zoom and rotation params, position params, view utilities, scroll bounds, after message), with three differences.
    /// The yaw and pitch come from the [`OrthoCameraPose`] instead of the classic rotation-based yaw and per-zoom pitch, and meters per pixel come from the stage's value over `zoom_mult`.
    /// The control's zoom and rotation follow the stage and the nearest classic rotation. A yaw change, with hysteresis, goes out as a type-2 change (posting the zoom and view-changed messages, which the renderer turns into rotation and zoom changes), so LOD, picking and zoom tables stay consistent.
    /// Type 2 from outside (`set_zoom` or `set_rotation`) moves the pose to that stage with multiplier 1 and, if the rotation differs, to the classic yaw. Type 3 (`set_view_target_position`, scrolling) takes the target from the viewpoint.
    /// The target is clamped to the pose's bounds instead of the classic scroll polygon.
    fn update_ortho_camera_position(&self, kind: u32) {
        let mut kind = kind;
        let pose = {
            let mut oc = self.ortho_camera.borrow_mut();
            let mut pose = oc.pose();
            let (z, r) = (self.zoom.get().clamp(0, 4), self.rotation.get().rem_euclid(4));
            if kind == 2 {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let stage = Some((z + 1) as u8);
                if pose.zoom_stage != stage {
                    pose.zoom_stage = stage;
                    pose.zoom_mult = 1.0;
                }
                if crate::free_camera::rotation_of_yaw(pose.yaw) != r {
                    pose.yaw = self.classic_yaw_f32(r);
                }
            }
            if kind == 3 || kind == 2 {
                pose.target = self.view_target_position.get();
            }
            oc.set_pose(pose);
            oc.pose()
        };
        let z = self.ortho_camera.borrow().zoom_index(self.zoom.get().clamp(0, 4));
        // The committed rotation holds within the free camera's yaw deadzone past each 45-degree
        // midpoint, so an orbit hovering at a quadrant edge does not swap every model each frame.
        // (The zoom needs none: the stage only steps when the multiplier leaves its range.)
        let r = crate::free_camera::rotation_of_yaw_with_hysteresis(
            pose.yaw,
            self.rotation.get(),
            crate::free_camera::FreeCameraHysteresis::default().yaw_deg,
        );
        if (z, r) != (self.zoom.get(), self.rotation.get()) {
            self.copy_zoom_rotation_to(&self.prev_zoom, &self.prev_rotation);
            self.zoom.set(z);
            self.rotation.set(r);
            self.copy_zoom_rotation_to(&self.new_zoom, &self.new_rotation);
            kind = 2;
        }
        self.view_target_position.set(pose.target);
        if self.camera.borrow().is_none() {
            return;
        }
        self.send_pre_view_change_message(kind);
        self.update_ortho_zoom_and_rotation_params(&pose);
        self.update_camera_position_params();
        if let Some(vu) = view_utilities() {
            vu.update_camera_position(self);
            if kind.wrapping_sub(1) >= 2 && !self.scroll_bounds_polygon.borrow().is_empty() {
                self.send_post_view_change_message(kind);
                return;
            }
            self.update_scroll_bounds();
        }
        self.send_post_view_change_message(kind);
    }

    /// Sets the orthographic zoom and rotation params from the pose's pitch, yaw and scale, using the same clip planes (derived from the pitch), ortho projection and offset formulas as the classic version.
    fn update_ortho_zoom_and_rotation_params(&self, pose: &OrthoCameraPose) {
        let (mpp, ppm) = {
            let oc = self.ortho_camera.borrow();
            let (z, mag) = (self.zoom.get(), self.custom_magnification.get());
            (oc.meters_per_pixel(z, mag), oc.pixels_per_meter(z, mag))
        };
        self.meters_per_pixel.set(mpp);
        self.pixels_per_meter.set(ppm);
        let width = if self.city_width.get() > 4096.0f32 { self.city_width.get() } else { 4096.0 };
        let depth = if self.city_depth.get() > 4096.0f32 { self.city_depth.get() } else { 4096.0 };
        let diag = (width * width + depth * depth).sqrt();
        let (s7, c7) = sincosf_x86(pose.pitch);
        let center_dist = self.target_distance.get() / c7;
        self.pitch.set(pose.pitch);
        let near = (f64::from(center_dist - diag / c7) * 0.95).to_f32_lossy();
        let far = 1.5f32 * center_dist;
        let (near, far, eye_dist) = self.set_plane_clearance((near, far), center_dist, c7);
        let hw = (f64::from(self.viewport_width.get()) * 0.5 * f64::from(mpp)).to_f32_lossy();
        let hh = (f64::from(self.viewport_height.get()) * 0.5 * f64::from(mpp)).to_f32_lossy();
        let top = Some((pose.target, hh));
        let (near, far) = self.extent_clip_planes((near, far), pose.pitch, pose.yaw, eye_dist, top);
        self.near_clip_distance.set(near);
        self.far_clip_distance.set(far);
        self.camera().set_ortho(-hw, hw, -hh, hh, near, far);
        let d = self.target_distance.get();
        let (s6, c6) = sincosf_x86(pose.yaw);
        self.offset_x.set(c6 * d);
        self.offset_y.set(center_dist * s7);
        self.offset_z.set(d * s6);
    }
}

thread_local! {
    /// The camera controls this crate created, kept typed next to the interfaces they are held through.
    static CAMERA_CONTROLS: av_iface::concrete_slot::ConcreteSlot<CameraControlImpl> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

impl Object for CameraControlImpl {
    // Reference counting uses `Rc`, with no release action.
    // The COM-style query returns the class itself under its typed interface ID, the serializable interface, and the unknown interface, all pointing to this. The legacy `query_interface` stays the trait default (None).
    framework::interfaces! { CameraControlImpl {
        dyn CameraControlInterface,
        dyn Serializable,
        dyn Object,
        // This exists only in Avenue: the class itself answers a port-specific IID. App code that holds the
        // camera control through the 3D render accessor calls the class's non-virtual functions directly.
        struct CameraControlImpl,
    } }
}

/// Exists only in Avenue: IID of the concrete `CameraControlImpl` face (see its interface lookup), not
/// in the original binary.
pub const IID_PORT_CAMERA_CONTROL: u32 = 0xffff_0d02;

impl framework::object::InterfaceId for CameraControlImpl {
    const IID: u32 = IID_PORT_CAMERA_CONTROL;
}
framework::role_slot!(CameraControlImpl);

impl CameraControlImpl {
    /// Reads from `s`, returning an error when the version is not 1, the stream fails, or the
    /// stored zoom/rotation is outside its valid range. Commits only on success. Called from
    /// `Serializable::read`; callers that need a `bool` use `.is_ok()`.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 1 {
            return Err(LoadError::UnsupportedVersion { expected: 1, got: u32::from(ver) });
        }
        let t = self.view_target_position.get();
        let mut v = Vector3 { x: t[0], y: t[1], z: t[2] };
        ::av_lib::load_save_help::read_s3d_vector3(s, &mut v);
        let read_i32 = |init: i32| {
            let mut x = init;
            s.get_sint32(&mut x);
            x
        };
        let prev_zoom = read_i32(self.prev_zoom.get().cast_signed());
        let prev_rotation = read_i32(self.prev_rotation.get().cast_signed());
        let z = read_i32(self.zoom.get());
        let r = read_i32(self.rotation.get());
        let new_zoom = read_i32(self.new_zoom.get().cast_signed());
        let new_rotation = read_i32(self.new_rotation.get().cast_signed());
        if s.get_error() {
            return Err(LoadError::StreamError);
        }
        // Zoom levels are 0..=4 and rotations 0..=3; a stored value outside them cannot index the
        // view tables, so the whole read is rejected.
        if !(0..=4).contains(&z) {
            return Err(LoadError::InvalidData("zoom"));
        }
        if !(0..=3).contains(&r) {
            return Err(LoadError::InvalidData("rotation"));
        }
        self.view_target_position.set([v.x, v.y, v.z]);
        self.prev_zoom.set(prev_zoom.cast_unsigned());
        self.prev_rotation.set(prev_rotation.cast_unsigned());
        self.zoom.set(z);
        self.rotation.set(r);
        self.new_zoom.set(new_zoom.cast_unsigned());
        self.new_rotation.set(new_rotation.cast_unsigned());
        Ok(())
    }
}

impl Serializable for CameraControlImpl {
    /// Writes version 1 as a 16-bit value, then the target point and six 32-bit ints.
    /// Returns whether the stream has no error.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        let t = self.view_target_position.get();
        ::av_lib::load_save_help::write_s3d_vector3(s, &Vector3 { x: t[0], y: t[1], z: t[2] });
        s.set_sint32(self.prev_zoom.get().cast_signed());
        s.set_sint32(self.prev_rotation.get().cast_signed());
        s.set_sint32(self.zoom.get());
        s.set_sint32(self.rotation.get());
        s.set_sint32(self.new_zoom.get().cast_signed());
        s.set_sint32(self.new_rotation.get().cast_signed());
        !s.get_error()
    }
    /// Sets the read flag and delegates to `read_checked`. Returns true on success.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_done.set(1);
        self.read_checked(s).is_ok()
    }
    framework::gzclsid! {
        /// Returns the class ID constant.
        return CLSID_CAMERA_CONTROL
    }
}

/// The CameraControlImpl as the other crates see it (`av_iface::CameraControlInterface`): each method
/// is the class's own function (addresses on the inherent methods).
impl ::av_iface::CameraControlInterface for CameraControlImpl {
    /// The camera is the shared `Rc<RefCell<Camera>>` handed over during pre-city setup.
    fn init(&self, target: &Vector3, camera: Option<&Rc<std::cell::RefCell<::av_iface::Camera>>>) -> bool {
        let cam = camera.map(|c| c.clone() as Rc<dyn ControlCamera>);
        CameraControlImpl::init(self, target, cam)
    }
    fn shutdown(&self) {
        CameraControlImpl::shutdown(self);
    }
    fn set_zoom(&self, zoom: f32) -> bool {
        CameraControlImpl::set_zoom(self, zoom)
    }
    fn get_custom_magnification(&self) -> f32 {
        CameraControlImpl::get_custom_magnification(self)
    }
    fn set_custom_magnification(&self, magnification: f32) {
        CameraControlImpl::set_custom_magnification(self, magnification);
    }
    fn set_rotation(&self, rotation: i32) -> bool {
        CameraControlImpl::set_rotation(self, rotation)
    }
    fn set_view_target_position(&self, position: &Vector3) -> bool {
        CameraControlImpl::set_view_target_position(self, position)
    }
    fn set_view_target_velocity(&self, velocity: &Vector3) -> bool {
        CameraControlImpl::set_view_target_velocity(self, velocity)
    }
    fn get_viewport_size(&self, width: &mut i32, height: &mut i32) {
        CameraControlImpl::get_viewport_size(self, width, height);
    }
    fn set_viewport_size(&self, width: i32, height: i32) {
        CameraControlImpl::set_viewport_size(self, width, height);
    }
    fn set_city_size(&self, width: f32, depth: f32) {
        CameraControlImpl::set_city_size(self, width, depth);
    }
    fn send_view_change_message(&self) {
        CameraControlImpl::send_view_change_message(self);
    }
    fn get_rotation(&self) -> i32 {
        self.rotation.get()
    }
    fn get_zoom(&self) -> i32 {
        self.zoom.get()
    }
    fn screen_target_position(&self) -> (f32, f32) {
        let p = self.camera_screen_position.get();
        (p[0], p[1])
    }
    fn view_target_position(&self) -> Vector3 {
        let p = self.view_target_position.get();
        Vector3 { x: p[0], y: p[1], z: p[2] }
    }
}

#[cfg(test)]
mod tests_sp_view_utilities {
    use super::*;
    use crate::view_utilities::{ViewUtilities, ViewUtilitiesCell};
    use av_iface::prelude::ctx;

    /// Returns the view utilities if they were set, otherwise None.
    /// The city-corner position calculation that uses them takes its width, height and rotation from that object.
    #[test]
    fn reads_the_sl_global() {
        ctx().set_view_utilities(None);
        assert!(view_utilities().is_none());
        let mut v = ViewUtilities::new();
        v.rotation = 0;
        v.city_width = 1024.0;
        v.city_depth = 512.0;
        let cell = ViewUtilitiesCell::new_rc(v);
        ctx().set_view_utilities(Some(cell.clone()));
        let got = view_utilities().expect("SL::spViewUtilities");
        assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&cell)));
        let mut out = [9.0f32; 3];
        got.get_city_corner_position(3, &mut out);
        assert_eq!(out, [1024.0, 0.0, 512.0]);
        let mut out = [9.0f32; 3];
        got.get_city_corner_position(7, &mut out);
        assert_eq!(out, [9.0, 0.0, 9.0]);
        ctx().set_view_utilities(None);
    }
}

#[cfg(test)]
mod tests_extent;
#[cfg(test)]
mod tests_free_optics;
#[cfg(test)]
mod tests_large_city;
#[cfg(test)]
mod tests_ortho;

#[cfg(test)]
mod tests_read_validation {
    use super::*;
    use av_testkit::RamSegment;

    fn record(zoom: i32, rotation: i32) -> Vec<u8> {
        let mut b = 1u16.to_le_bytes().to_vec();
        for _ in 0..3 {
            b.extend(0.0f32.to_le_bytes());
        }
        for v in [0, 0, zoom, rotation, 0, 0] {
            b.extend(i32::to_le_bytes(v));
        }
        b
    }

    fn load(zoom: i32, rotation: i32) -> (bool, Rc<CameraControlImpl>) {
        let seg = RamSegment::new();
        seg.set_record(1, 2, 3, record(zoom, rotation));
        let cc = CameraControlImpl::new();
        (seg.read(&*cc, 1, 2, 3), cc)
    }

    /// Behaviour: a saved zoom or rotation outside the valid range fails the read and leaves the camera as it was. Why: both values index the view tables, and the setters already reject such values.
    #[test]
    fn out_of_range_zoom_or_rotation_is_rejected() {
        for (z, r) in [(5, 0), (-1, 0), (0, 4), (0, -1), (i32::MAX, 0), (0, i32::MIN)] {
            let (ok, cc) = load(z, r);
            assert!(!ok, "zoom {z} rotation {r}");
            assert_eq!(
                (cc.zoom.get(), cc.rotation.get()),
                (CameraControlImpl::new().zoom.get(), CameraControlImpl::new().rotation.get())
            );
        }
    }

    /// Behaviour: every valid zoom and rotation reads back unchanged. Why: valid saves must load identically.
    #[test]
    fn valid_zoom_and_rotation_load() {
        for z in 0..=4 {
            for r in 0..=3 {
                let (ok, cc) = load(z, r);
                assert!(ok);
                assert_eq!((cc.zoom.get(), cc.rotation.get()), (z, r));
            }
        }
    }
}
