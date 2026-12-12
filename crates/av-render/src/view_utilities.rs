//! View-utilities state for the camera and projection math. It is 1144 bytes and holds only the fields that the methods here read; other methods will add theirs.
//! Methods that call into another subsystem have a `_with` variant that takes that call as a closure, so tests can substitute it. The public method passes the real call.
//! Operation order and values are kept exactly.

#![allow(clippy::too_many_arguments)]

use std::rc::Rc;

use av_iface::{Camera, Render3DInterface, Vector2, Vector3};

use crate::render_3d::{CameraRef, RenderCamera};

/// Holds only the members that the methods here read.
/// Dropping needs no custom cleanup; Rust's default drop is enough.
#[derive(Clone, Default)]
pub struct ViewUtilities {
    /// Whether the view is ready.
    pub is_ready: bool,
    /// Handle to the 3D renderer. `ViewportPositionToRay` asks it for the camera (`GetCamera`).
    pub render: Option<Rc<dyn Render3DInterface>>,
    /// Camera zoom as a float.
    pub zoom_float: f32,
    /// Zoom level.
    pub zoom: i32,
    /// Rotation, 0..3.
    pub rotation: i32,
    /// The yaw angle: the zoom's yaw angle (`kYViewAngle[zoom]`) plus rotation times pi/2
    /// (`UpdateCameraPosition`).
    pub view_yaw: f32,
    /// The pitch angle, taken from the zoom's table entry (`kPitchViewAngle[zoom]`).
    pub view_pitch: f32,
    /// Rotation times pi/2.
    pub rotation_angle: f32,
    /// City width in meters (`ClipWorldPositionToCityPosition`, `GetCityCornerPosition`).
    pub city_width: f32,
    /// City depth in meters.
    pub city_depth: f32,
    /// Viewport width.
    pub viewport_width: i32,
    /// Viewport height.
    pub viewport_height: i32,
    /// Viewport width as a float.
    pub viewport_width_f: f32,
    /// Viewport height as a float.
    pub viewport_height_f: f32,
    /// Viewport depth, set to 1.0 when the camera position is updated.
    pub viewport_depth: f32,
    /// Camera position, as a 3D vector.
    pub camera_x: f32,
    /// Camera position, y component.
    pub camera_y: f32,
    /// Camera position, z component.
    pub camera_z: f32,
    /// Point the camera looks at.
    pub look_at: [f32; 3],
    /// View direction, normalized.
    pub view_dir: [f32; 3],
    /// View right vector (dir x (0, 1, 0)), normalized.
    pub view_right: [f32; 3],
    /// View up vector (right x dir), normalized.
    pub view_up: [f32; 3],
    /// Minimum corner of the view frustum bounding box.
    pub view_box_min: [f32; 3],
    /// Maximum of the view frustum box.
    pub view_box_max: [f32; 3],
    /// Minimum of the view frustum's box clipped by the city (`GetFrustumAABBCityClipped`).
    pub view_box_city_min: Vector3,
    /// Maximum of the clipped box.
    pub view_box_city_max: Vector3,
    /// The 8 corners of the view frustum, followed by the view bounds from `view_left` onward.
    pub view_corners: [[f32; 3]; 8],
    /// Viewport x origin in view coordinates.
    pub view_left: f32,
    /// Right limit of the frustum in view coordinates (`IsPointInViewFrustum`).
    pub view_right_limit: f32,
    /// Bottom limit of the frustum in view coordinates.
    pub view_bottom: f32,
    /// Viewport y origin in view coordinates.
    pub view_top: f32,
    /// View z offset.
    pub view_near: f32,
    /// Far z limit (`IsPointInViewFrustum`).
    pub view_far: f32,
    /// Intersections with the ground of the four viewport corners (cache of
    /// `GetViewportLimitsGroundPlanePositions`, valid only while the cache-valid flag is set).
    pub viewport_ground_positions: [[f32; 3]; 4],
    /// Meters per viewport unit.
    pub meters_per_viewport_unit: f32,
    /// Copied from the camera control's view scale when the camera position is updated.
    pub view_scale: f32,
    /// Distance to the near clip plane.
    pub near_clip_distance: f32,
    /// Distance to the far clip plane.
    pub far_clip_distance: f32,
    /// Plane (a, b, c, d) of the view frustum: the right one through corner 3.
    pub view_plane_right: [f32; 4],
    /// Plane opposite the right plane above, through corner 0.
    pub view_plane_left: [f32; 4],
    /// Plane (a, b, c, d) of the view frustum (`IsBoundingBoxInViewFrustum`).
    pub view_plane_up: [f32; 4],
    /// Plane (a, b, c, d) of the view frustum.
    pub view_plane_down: [f32; 4],
    /// Near plane (a, b, c, d): the view direction through corner 3.
    pub view_plane_near: [f32; 4],
    /// Far plane: the negated view direction, with d = -(view direction . corner 7) (the original's
    /// sign).
    pub view_plane_far: [f32; 4],
    /// Side-plane parameters as (x, z, d) and (-x, -z, d), set when the camera position is updated.
    pub view_side_plane_xzd: [f32; 6],
    /// 48 bytes zeroed when the camera position is updated.
    pub view_zeroed_block: [u32; 12],
    /// Point (x, z) of the first 2D edge of the view frustum.
    pub view_edge1_origin: [f32; 2],
    /// X direction of the first 2D edge.
    pub view_edge1_dir_x: f32,
    /// Z direction of the first 2D edge.
    pub view_edge1_dir_z: f32,
    /// Point (x, z) of the second 2D edge.
    pub view_edge2_origin: [f32; 2],
    /// X direction of the second 2D edge.
    pub view_edge2_dir_x: f32,
    /// Z direction of the second 2D edge.
    pub view_edge2_dir_z: f32,
    /// 1 when the draw frustum is a clip of the viewport, as set when building the draw frustum from a viewport rectangle.
    /// 0 when the rectangle is the whole viewport and the draw frustum is the view frustum.
    pub draw_is_clipped: u8,
    /// Minimum corner (x, y) of the draw rectangle in the viewport.
    pub draw_rect_min: [i32; 2],
    /// Maximum corner (x, y) of the draw rectangle.
    pub draw_rect_max: [i32; 2],
    /// Minimum of the draw frustum box (a copy of an earlier box minimum, or
    /// the bounding box of the frustum vertices).
    pub draw_box_min: [f32; 3],
    /// Maximum of the draw frustum box.
    pub draw_box_max: [f32; 3],
    /// Minimum of the draw box clipped by the city (computed by clipping the
    /// frustum box to the city, with the flag set to false).
    pub draw_box_city_min: Vector3,
    /// Maximum of the clipped draw box.
    pub draw_box_city_max: Vector3,
    /// The 8 corners of the draw frustum.
    pub draw_corners: [[f32; 3]; 8],
    /// Limits of the draw frustum in view coordinates (those of `view_left` through `view_far`):
    /// left, right, bottom, top, near z, far z.
    pub draw_left: f32,
    pub draw_right: f32,
    pub draw_bottom: f32,
    pub draw_top: f32,
    pub draw_near: f32,
    pub draw_far: f32,
    /// The 4 positions of the draw frustum on the ground plane.
    pub draw_ground_positions: [[f32; 3]; 4],
    /// Plane (a, b, c, d) of the draw frustum: the right one through corner 3.
    pub draw_plane_right: [f32; 4],
    /// Plane opposite the right plane, through corner 0.
    pub draw_plane_left: [f32; 4],
    /// Plane (a, b, c, d) of the draw frustum, used by the in-frustum bounding box test:
    /// the top plane, through corner 2.
    pub draw_plane_up: [f32; 4],
    /// Draw frustum plane: the negated up plane, through corner 3.
    pub draw_plane_down: [f32; 4],
    /// Near plane: the view direction through corner 3 of the view frustum.
    pub draw_plane_near: [f32; 4],
    /// Far plane: the negated view direction through corner 7 of the view frustum.
    pub draw_plane_far: [f32; 4],
    /// (x, z, d) and (-x, -z, d) of the right and left planes.
    pub draw_side_plane_xzd: [f32; 6],
    /// 48 bytes zeroed.
    pub draw_zeroed_block: [u32; 12],
    /// Point (x, z) of the first 2D edge of the draw frustum.
    pub draw_edge1_origin: [f32; 2],
    /// X direction of the first 2D edge of the draw frustum.
    pub draw_edge1_dir_x: f32,
    /// Z direction of the first 2D edge of the draw frustum.
    pub draw_edge1_dir_z: f32,
    /// Point (x, z) of the second 2D draw edge.
    pub draw_edge2_origin: [f32; 2],
    /// X direction of the second 2D edge of the draw frustum.
    pub draw_edge2_dir_x: f32,
    /// Z direction of the second 2D edge of the draw frustum.
    pub draw_edge2_dir_z: f32,
    /// Visible terrain center (x, y, z), half width, minimum x and minimum z.
    /// The maximum x and z are stored in separate fields.
    pub visible_terrain_metrics: [f32; 6],
    // Maximum x of the visible terrain; starts at 1.0, while the other metrics start at 0.
    // The model-load rectangle update reads the metrics at indices 0, 2, 4 and 5 of `visible_terrain_metrics`.
    pub visible_terrain_max_x: f32,
    /// (1.0 with no constructor).
    pub visible_terrain_max_z: f32,
    /// (0.3 with no constructor, 0x3e99999a).
    pub value_418: f32,
    /// Cache of the ground plane visible area rectangle (valid with the cache-valid flag):
    /// minimum and maximum of the midpoints of the edges, and minimum and maximum of the
    /// corners rounded to 64.
    pub visible_edge_mid_min: [f32; 3],
    pub visible_edge_mid_max: [f32; 3],
    pub visible_corner_min: [f32; 3],
    pub visible_corner_max: [f32; 3],
    /// Cache-valid flag for the visible area; cleared together with the byte after it when the camera position is updated.
    pub visible_area_cache_valid: u8,
    pub ground_positions_cache_valid: u8,
    /// Sine of the view yaw.
    pub sin_yaw: f32,
    /// Cosine of the view yaw.
    pub cos_yaw: f32,
    /// Sine of the view pitch.
    pub sin_pitch: f32,
    /// Cosine of the view pitch.
    pub cos_pitch: f32,
    /// X scale view -> viewport.
    pub view_to_viewport_scale_x: f32,
    /// Y scale view -> viewport.
    pub view_to_viewport_scale_y: f32,
    /// Z scale view -> viewport.
    pub view_to_viewport_scale_z: f32,
    /// X scale viewport -> view.
    pub viewport_to_view_scale_x: f32,
    /// Y scale viewport -> view.
    pub viewport_to_view_scale_y: f32,
    /// Z scale viewport -> view.
    pub viewport_to_view_scale_z: f32,
    /// This exists only in Avenue, not in the original object: the free camera's 6-plane frustum
    /// and basis, set by the camera controller only in `CameraMode::Free`. `None` (always in
    /// Classic) leaves every original test as it was.
    pub free_frustum: Option<crate::free_camera::FreeFrustum>,
    /// This exists only in Avenue: row-major `proj * view` (OpenGL clip space) of the active port
    /// camera (`CameraMode::Free` / `CameraMode::Orthographic`), refreshed by the 3D render pass
    /// every frame. `None` in Classic (always in deterministic runs) leaves every original path as
    /// it was.
    pub port_camera_view_proj: Option<[f32; 16]>,
    /// This exists only in Avenue: the altitude slab `[min, max]` (terrain plus building headroom)
    /// the port camera's frustum is cut with ([`Self::port_camera_slab_points`]).
    pub port_camera_slab: [f32; 2],
    /// This exists only in Avenue: while the 3D render pass captures the retained static scene, the
    /// world rectangle `[min_x, min_z, max_x, max_z]` drawn whole (instead of the frustum), so the
    /// scene can be replayed from other camera poses.
    pub port_capture_region: Option<[f32; 4]>,
}

/// This exists only in Avenue: what the view utilities cull with, swapped as one piece while a
/// neighbouring city of the region is drawn in its own local frame ([`enter_tile_frame`]).
#[derive(Clone)]
struct TileFrame {
    /// The city width and depth in metres.
    city_size: [f32; 2],
    /// The port camera's `proj * view` ([`ViewUtilities::port_camera_view_proj`]).
    view_proj: Option<[f32; 16]>,
    /// The altitude slab ([`ViewUtilities::port_camera_slab`]).
    slab: [f32; 2],
    /// The capture region ([`ViewUtilities::port_capture_region`]).
    capture_region: Option<[f32; 4]>,
    /// The free camera's frustum ([`ViewUtilities::free_frustum`]).
    free_frustum: Option<crate::free_camera::FreeFrustum>,
}

/// This exists only in Avenue: while alive, the view utilities cull in a neighbouring tile's own
/// frame; dropping it (panic included) restores the active city's frame exactly. See
/// [`enter_tile_frame`].
#[must_use = "the tile frame ends when the guard is dropped"]
pub struct TileFrameGuard<'a> {
    cell: &'a std::cell::RefCell<ViewUtilities>,
    saved: Option<TileFrame>,
}

impl Drop for TileFrameGuard<'_> {
    fn drop(&mut self) {
        if let Some(saved) = self.saved.take() {
            let _ = self.cell.borrow_mut().swap_tile_frame(saved);
        }
    }
}

/// This exists only in Avenue: makes the view utilities cull in the local frame of a neighbouring
/// tile of the region, `size` metres wide and deep, for as long as the returned guard lives.
///
/// The tile is drawn whole into its own retained scene, the same way the active city's whole-city
/// capture draws it: the city size becomes the tile's, the capture region the whole tile, the port
/// camera `view_proj` (the camera's `proj * view * T(origin)`, in the tile's metres) with altitude
/// slab `slab`, and the free camera's world-space frustum is set aside. Every frustum box, row span
/// and visibility test the terrain and the models read is therefore the tile's, and nothing is
/// clipped to the active city's bounds, even where the tile is larger than the active city.
pub fn enter_tile_frame(
    cell: &std::cell::RefCell<ViewUtilities>,
    size: [f32; 2],
    view_proj: [f32; 16],
    slab: [f32; 2],
) -> TileFrameGuard<'_> {
    let frame = TileFrame {
        city_size: size,
        view_proj: Some(view_proj),
        slab,
        capture_region: Some([0.0, 0.0, size[0], size[1]]),
        free_frustum: None,
    };
    let saved = cell.borrow_mut().swap_tile_frame(frame);
    TileFrameGuard { cell, saved: Some(saved) }
}

/// This exists only in Avenue: the vertices of the convex polytope `frustum ∩ {slab[0] <= y <=
/// slab[1]}` of a row-major `view_proj` (OpenGL clip space): the frustum corners inside the slab
/// plus the crossings of its 12 edges with the two slab planes. Empty when the matrix is singular
/// or a corner does not unproject (w ~ 0); the caller then takes the whole city.
pub fn port_frustum_slab_points(view_proj: &[f32; 16], slab: [f32; 2]) -> Vec<[f32; 3]> {
    let Some(inv) = crate::free_camera::invert4(&view_proj.map(f64::from)) else { return Vec::new() };
    let mut corners = [[0f64; 3]; 8];
    for (i, c) in corners.iter_mut().enumerate() {
        let ndc = [0, 1, 2].map(|k| if i >> k & 1 == 0 { -1.0 } else { 1.0 });
        let v = [ndc[0], ndc[1], ndc[2], 1.0];
        let row = |r: usize| (0..4).map(|k| inv[4 * r + k] * v[k]).sum::<f64>();
        let w = row(3);
        if !(w.abs() > 1e-12) {
            return Vec::new();
        }
        *c = [row(0) / w, row(1) / w, row(2) / w];
    }
    let (lo, hi) = (f64::from(slab[0].min(slab[1])), f64::from(slab[0].max(slab[1])));
    let mut out = Vec::with_capacity(32);
    #[allow(clippy::cast_possible_truncation)]
    let f = |p: [f64; 3]| p.map(|v| v as f32);
    for c in &corners {
        if (lo..=hi).contains(&c[1]) {
            out.push(f(*c));
        }
    }
    for a in 0..8usize {
        for k in 0..3 {
            let b = a | 1 << k;
            if b == a {
                continue;
            }
            let (p, q) = (corners[a], corners[b]);
            for h in [lo, hi] {
                let (dp, dq) = (p[1] - h, q[1] - h);
                if dp * dq < 0.0 {
                    let t = dp / (dp - dq);
                    out.push(f([0, 1, 2].map(|i| p[i] + (q[i] - p[i]) * t)));
                }
            }
        }
    }
    if out.iter().any(|p| !p.iter().all(|v| v.is_finite())) {
        return Vec::new();
    }
    out
}

/// Yaw for each zoom level; the last three entries are padding.
const K_Y_VIEW_ANGLE: [u32; 8] = [0xbec90fdb, 0xbec90fdb, 0xbec90fdb, 0xbec90fdb, 0xbec90fdb, 0, 0, 0];
/// Pitch for each zoom level (30, 35, 40, 45, 45 degrees).
const K_PITCH_VIEW_ANGLE: [f32; 8] = [0.523_598_8, 0.610_865_24, 0.698_131_7, 0.785_398_2, 0.785_398_2, 0.0, 0.0, 0.0];
/// tanf of each pitch angle, precomputed as float bits.
/// The platform's tanf is one ulp off at zoom 0 (0x3f13cd3b where the correctly rounded value is 0x3f13cd3a), so these values are used instead of calling tanf.
const TANF_PITCH: [u32; 8] = [0x3f13cd3b, 0x3f3340cd, 0x3f56cf3b, 0x3f800000, 0x3f800000, 0, 0, 0];
/// Ground plane equation: the plane y = 0.
const GROUND_PLANE: [f32; 4] = [0.0, 1.0, 0.0, 0.0];
/// Edge direction vector x components, as float bits; paired with the z table.
const EDGE_X: [u32; 4] = [0x00000000, 0x3f800000, 0x00000000, 0xbf800000];
const EDGE_Z: [u32; 4] = [0xbf800000, 0x00000000, 0x3f800000, 0x00000000];
/// pi/2 as a float.
const HALF_PI: f32 = 1.5707964;

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si;

/// Result of `mulss`/`divss`/`addss`/`subss` with the NaN the x86 generates (0xffc00000 when the
/// inputs are not NaN; arm64 generates 0x7fc00000).
#[inline]
fn x86(r: f32, a: f32, b: f32) -> f32 {
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}
#[inline]
fn mul(a: f32, b: f32) -> f32 {
    x86(a * b, a, b)
}
#[inline]
fn div(a: f32, b: f32) -> f32 {
    x86(a / b, a, b)
}
#[inline]
fn add(a: f32, b: f32) -> f32 {
    x86(a + b, a, b)
}

/// The part of the pick context that `TrianglePick` reads and writes: the ray origin,
/// direction, and smallest distance of [`av_iface::PickContext`].
#[derive(Debug, Clone, Copy, Default)]
pub struct PickRay {
    /// The ray's starting point.
    pub origin: [f32; 3],
    /// The ray's direction.
    pub dir: [f32; 3],
    /// Smallest distance found so far.
    pub best_distance: f32,
}

/// The av_scene3d ModelMesh behind a `av_iface::ModelMesh` (each pointer is an `Arc::into_raw` that
/// owns a strong count, the `av_iface::ModelMesh` contract; see `av_scene3d::res_com::MeshSlots`): one
/// more reference of each.
pub fn res_mesh_of(m: &av_iface::ModelMesh) -> ::av_scene3d::res_model::ModelMesh {
    /// One more reference of the `Arc<T>` behind `p`; `None` for a null slot.
    fn arc_of<T>(p: *mut std::ffi::c_void) -> Option<std::sync::Arc<T>> {
        if p.is_null() {
            return None;
        }
        let p = p.cast::<T>().cast_const();
        // SAFETY: a non-null slot of a `av_iface::ModelMesh` is an `Arc::into_raw` of this array type that owns a
        // strong count (the contract in the doc above), so `p` points at a live `T` inside an `Arc` allocation.
        // The count is raised first, so the `Arc` built from the pointer owns its own count and the slot's stays.
        Some(unsafe {
            std::sync::Arc::increment_strong_count(p);
            std::sync::Arc::from_raw(p)
        })
    }
    ::av_scene3d::res_model::ModelMesh {
        vertices: arc_of(m.vertices),
        indices: arc_of(m.indices),
        prims: arc_of(m.primitives),
    }
}

/// The [`PickRay`] of PickContext (origin, direction, distance); returns the distance at the end.
pub fn with_pick_ray<R>(c: &mut av_iface::PickContext, f: impl FnOnce(&mut PickRay) -> R) -> R {
    let mut r = PickRay { origin: c.origin, dir: c.dir, best_distance: c.dist };
    let out = f(&mut r);
    c.dist = r.best_distance;
    out
}

/// The Camera of Render3DInterface slot 14 as the camera of `sc43_d_render.rs` ([`CameraRef`]).
fn camera_from_any(c: &Rc<std::cell::RefCell<Camera>>) -> Rc<dyn RenderCamera> {
    Rc::new(CameraRef(c.clone()))
}

/// Rounds `v` to an integer by adding 1.5 * 2^23 and reading the low bits, then subtracts 1262485504 from the bit pattern.
/// Values outside ±2^22 give meaningless results.
#[inline]
fn magic_round(v: f32) -> i32 {
    (v + 12582912.0f32).to_bits().wrapping_add(0xb4c0_0000).cast_signed()
}

impl ViewUtilities {
    // ---- R7-O0-16 ----

    /// Creates a view with zeroed state, except the visible terrain maximum x and z, which start at 1.0, and a field that starts at 0.3 (0x3e99999a).
    pub fn new() -> Self {
        ViewUtilities {
            visible_terrain_max_x: 1.0,
            visible_terrain_max_z: 1.0,
            value_418: f32::from_bits(0x3e99_999a),
            ..Default::default()
        }
    }

    /// Returns whether the view is ready.
    pub fn is_ready(&self) -> bool {
        self.is_ready
    }

    /// Clamps the x and z of a world position to the city range [0, size - 1].
    /// A negative value becomes +0.0; NaN passes through unchanged.
    pub fn clip_world_position_to_city_position(&self, p: &mut [f32; 3]) {
        let mut x = p[0];
        if x < 0.0 {
            x = 0.0;
        } else if x >= self.city_width {
            x = self.city_width + -1.0;
        }
        let mut z = p[2];
        if z < 0.0 {
            z = 0.0;
        } else if z >= self.city_depth {
            z = self.city_depth + -1.0;
        }
        p[0] = x;
        p[2] = z;
    }

    pub fn viewport_units_to_world_units(&self, units: f32) -> f32 {
        units * self.meters_per_viewport_unit
    }

    /// Gives the two edges visible from the current rotation: (rotation + 1) % 4 and the next one.
    /// The remainder keeps the sign of its dividend, so a negative rotation yields negative edge numbers.
    pub fn get_visible_edges(&self, edge1: &mut i32, edge2: &mut i32) {
        let a = self.rotation.wrapping_add(1).wrapping_rem(4);
        *edge1 = a;
        *edge2 = (a + 1) % 4;
    }

    /// Computes the camera yaw and pitch for a rotation and zoom, plus a third angle.
    /// Yaw is rotation * pi/2 plus the zoom's yaw offset; pitch is the zoom's pitch; the third is atan(tan(pitch) / cos(yaw)).
    /// Zoom is clamped into 0..=7.
    pub fn get_camera_view_angles_for_rotation(&self, rotation: i32, zoom: i32, a: &mut f32, b: &mut f32, c: &mut f32) {
        let zi = zoom.clamp(0, 7) as usize;
        let yaw = f32::from_bits(K_Y_VIEW_ANGLE[zi]);
        *a = rotation.to_f32_lossy() * HALF_PI + yaw;
        let pitch = K_PITCH_VIEW_ANGLE[zi];
        *b = pitch;
        // tanf comes from the precomputed table; cosf and atanf use the framework's x86_64 libm routines, so results are bit-identical to x86_64 libm.
        let t = f32::from_bits(TANF_PITCH[zi]) / framework::x86_libm::cosf(yaw);
        *c = framework::x86_libm::atanf(t);
    }

    /// Projects a point into view coordinates: translates by the camera position, then rotates by the yaw and then by the pitch.
    pub fn project_point_to_view_coordinates(&self, p: &mut [f32; 3]) {
        let dx = p[0] - self.camera_x;
        let dy = p[1] - self.camera_y;
        let dz = p[2] - self.camera_z;
        p[0] = self.cos_yaw * dx - self.sin_yaw * dz;
        let yawed_z = dx * self.sin_yaw + dz * self.cos_yaw;
        p[1] = self.cos_pitch * dy - self.sin_pitch * yawed_z;
        p[2] = dy * self.sin_pitch + yawed_z * self.cos_pitch;
    }

    pub fn project_point_from_view_coordinates_to_viewport_coordinates(&self, p: &mut [f32; 3]) {
        let z = p[2];
        p[0] = (p[0] - self.view_left) * self.view_to_viewport_scale_x;
        p[1] = (self.view_top - p[1]) * self.view_to_viewport_scale_y;
        p[2] = (z + self.view_near) * self.view_to_viewport_scale_z;
    }

    /// Returns only the z component of the point's projection onto the viewport.
    pub fn project_point_to_viewport_z(&self, p: &[f32; 3]) -> f32 {
        let dy = p[1] - self.camera_y;
        let dz = p[2] - self.camera_z;
        let dx = p[0] - self.camera_x;
        let depth = self.sin_yaw * dx + self.cos_yaw * dz;
        let pitch_y = dy * self.sin_pitch;
        (depth * self.cos_pitch + pitch_y + self.view_near) * self.view_to_viewport_scale_z
    }

    /// Like the view-coordinate projection, but applies only the rotation, without the camera translation.
    pub fn project_point_to_fixed_view_coordinates(&self, p: &mut [f32; 3]) {
        let (x, y, z) = (p[0], p[1], p[2]);
        p[0] = self.cos_yaw * x - self.sin_yaw * z;
        let yawed_z = x * self.sin_yaw + z * self.cos_yaw;
        p[1] = self.cos_pitch * y - self.sin_pitch * yawed_z;
        p[2] = y * self.sin_pitch + yawed_z * self.cos_pitch;
    }

    pub fn unproject_point_from_view_coordinates_to_world_coordinates(&self, p: &mut [f32; 3]) {
        let (x, y, z) = (p[0], p[1], p[2]);
        let rot_y = self.sin_pitch * z + self.cos_pitch * y;
        let rot_z = z * self.cos_pitch - y * self.sin_pitch;
        let world_x = self.cos_yaw * x + self.sin_yaw * rot_z;
        let world_z = rot_z * self.cos_yaw - x * self.sin_yaw;
        p[0] = world_x + self.camera_x;
        p[1] = rot_y + self.camera_y;
        p[2] = world_z + self.camera_z;
    }

    pub fn get_view_frustum_bounding_box(&self, min: &mut [f32; 3], max: &mut [f32; 3]) {
        *min = self.view_box_min;
        *max = self.view_box_max;
    }

    /// Common body of IsBoundingBoxInViewFrustum/IsBoundingBoxInDrawFrustum: two 2D edges in (x, z) and
    /// two planes, with the vertex picked by the normal of the first plane for both (as in the original).
    fn bbox_in_frustum(
        a: &[f32; 3],
        b: &[f32; 3],
        e1: [f32; 2],
        d1: [f32; 2],
        e2: [f32; 2],
        d2: [f32; 2],
        near: &[f32; 4],
        far: &[f32; 4],
    ) -> bool {
        let (d1_x, z1) = (d1[0], d1[1]);
        let (corner1, corner2) = if z1 < -0.0 { (a, b) } else { (b, a) };
        let (corner3, corner4) = if d1_x > 0.0 { (a, b) } else { (b, a) };
        if !(z1 * (corner2[0] - e1[0]) - d1_x * (corner4[2] - e1[1]) < 0.0) {
            return false;
        }
        if !(d2[1] * (corner1[0] - e2[0]) - d2[0] * (corner3[2] - e2[1]) > 0.0) {
            return false;
        }
        let mut l28 = [0f32; 3];
        let mut l40 = [0f32; 3];
        // The source slice of each element depends on `near[i]`, so this is not a plain copy.
        #[allow(clippy::manual_memcpy)]
        for i in 0..3 {
            let (p, n) = if near[i] > 0.0 { (a, b) } else { (b, a) };
            l28[i] = p[i];
            l40[i] = n[i];
        }
        if !(far[0] * l28[0] + l28[1] * far[1] + l28[2] * far[2] + far[3] > 0.0) {
            return false;
        }
        near[0] * l40[0] + l40[1] * near[1] + l40[2] * near[2] + near[3] > 0.0
    }

    /// This exists only in Avenue: it installs (free camera) or drops (Classic) the 6-plane frustum.
    /// Installing it also overwrites the camera position (`camera_x`, `camera_y`, `camera_z`) and
    /// basis with the free camera's, which carries the roll the classic `dir x (0, 1, 0)` rebuild
    /// loses.
    pub fn set_free_frustum(&mut self, frustum: Option<crate::free_camera::FreeFrustum>) {
        if let Some(f) = &frustum {
            let b = f.basis;
            (self.camera_x, self.camera_y, self.camera_z) = (b.eye[0], b.eye[1], b.eye[2]);
            self.view_dir = b.forward;
            self.view_right = b.right;
            self.view_up = b.up;
            self.align_view_angles_with_free_basis(&b);
        }
        self.free_frustum = frustum;
    }

    /// This exists only in Avenue: points the classic view angles (the yaw and pitch, and their sines and
    /// cosines, that `project_point_to_view_coordinates` and `project_point_to_viewport_z` rotate by)
    /// at the free camera's view direction, so those projections and the translucent sort keys built
    /// on them give the free camera's eye-space coordinates instead of the stale classic ortho axes.
    /// The classic yaw is the free yaw turned a quarter (the classic rotation 0 is `-pi/8`, the
    /// free camera's `-pi/8 + pi/2`). The roll is not part of the classic axes.
    fn align_view_angles_with_free_basis(&mut self, b: &crate::free_camera::FreeCameraBasis) {
        let f = b.forward.map(f64::from);
        let free_yaw = (-f[2]).atan2(-f[0]);
        let pitch = (-f[1]).clamp(-1.0, 1.0).asin();
        let yaw = free_yaw - std::f64::consts::FRAC_PI_2;
        #[allow(clippy::cast_possible_truncation)]
        let (yaw, pitch) = (yaw as f32, pitch as f32);
        self.view_yaw = yaw;
        self.view_pitch = pitch;
        self.sin_yaw = (-yaw).sin();
        self.cos_yaw = yaw.cos();
        self.sin_pitch = pitch.sin();
        self.cos_pitch = pitch.cos();
    }

    /// This exists only in Avenue: the active port camera's `proj * view` (row-major) and altitude
    /// slab, or `None` back in Classic. See [`Self::port_camera_view_proj`].
    pub fn set_port_camera(&mut self, view_proj: Option<[f32; 16]>, slab: [f32; 2]) {
        self.port_camera_view_proj = view_proj;
        self.port_camera_slab = slab;
        if view_proj.is_none() {
            self.port_capture_region = None;
        }
    }

    /// This exists only in Avenue: the world points bounding what a port camera can see: during a
    /// static scene capture the capture region times the slab, otherwise
    /// [`port_frustum_slab_points`] of the camera (the whole city times the slab when that is
    /// empty: rays toward the horizon, a singular matrix). `None` in Classic.
    pub fn port_camera_slab_points(&self) -> Option<Vec<[f32; 3]>> {
        let vp = self.port_camera_view_proj?;
        let [y0, y1] = self.port_camera_slab;
        let region = |r: [f32; 4]| -> Vec<[f32; 3]> {
            let mut v = Vec::with_capacity(8);
            for y in [y0, y1] {
                for (x, z) in [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])] {
                    v.push([x, y, z]);
                }
            }
            v
        };
        if let Some(r) = self.port_capture_region {
            return Some(region(r));
        }
        let pts = port_frustum_slab_points(&vp, self.port_camera_slab);
        if pts.is_empty() {
            return Some(region([0.0, 0.0, self.city_width.max(1.0), self.city_depth.max(1.0)]));
        }
        Some(pts)
    }

    /// This exists only in Avenue: the world `[min_x, min_z, max_x, max_z]` a port camera can see
    /// (the capture region while capturing), from [`Self::port_camera_slab_points`]. `None` in
    /// Classic.
    pub fn port_visible_region(&self) -> Option<[f32; 4]> {
        if let Some(r) = self.port_capture_region
            && self.port_camera_view_proj.is_some()
        {
            return Some(r);
        }
        let pts = self.port_camera_slab_points()?;
        let mut r = [f32::MAX, f32::MAX, -f32::MAX, -f32::MAX];
        for p in &pts {
            r = [r[0].min(p[0]), r[1].min(p[2]), r[2].max(p[0]), r[3].max(p[2])];
        }
        Some(r)
    }

    /// This exists only in Avenue: the frustum box the terrain reads for a port camera:
    /// [`Self::port_visible_region`] clipped to the city (as the classic frustum box is clipped), y
    /// from 0 to the slab top.
    fn port_region_box(&self, r: [f32; 4]) -> ([f32; 3], [f32; 3]) {
        let (w, d) = (self.city_width, self.city_depth);
        let (x0, z0) = (r[0].max(0.0), r[1].max(0.0));
        let (x1, z1) = (if w > 0.0 { r[2].min(w) } else { r[2] }, if d > 0.0 { r[3].min(d) } else { r[3] });
        if x0 > x1 || z0 > z1 {
            return ([0.0; 3], [0.0; 3]);
        }
        ([x0, 0.0, z0], [x1, self.port_camera_slab[1], z1])
    }

    /// This exists only in Avenue: the 2D edges and plane the terrain reads for a port camera: two
    /// lines x = `min_x` and x = `max_x` of the visible region (the row drawing cuts every row line
    /// with both and keeps the span between), and a plane every point is above (no row is culled by
    /// height).
    fn port_region_edges(r: [f32; 4]) -> av_iface::FrustumEdges2D {
        av_iface::FrustumEdges2D {
            edge1_origin: [r[0], 0.0],
            edge1_dir: [0.0, 1.0],
            edge2_origin: [r[2], 0.0],
            edge2_dir: [0.0, 1.0],
            plane: [0.0, 1.0, 0.0, 1.0e30],
        }
    }

    /// This exists only in Avenue: while capturing the retained static scene, everything
    /// overlapping the
    /// capture region in (x, z) counts as visible.
    fn port_capture_overlaps(&self, min: &[f32; 3], max: &[f32; 3]) -> Option<bool> {
        let r = self.port_capture_region?;
        self.port_camera_view_proj?;
        Some(max[0] >= r[0] && min[0] <= r[2] && max[2] >= r[1] && min[2] <= r[3])
    }

    /// This exists only in Avenue: swaps in `frame` and answers the frame it replaced. See
    /// [`enter_tile_frame`].
    fn swap_tile_frame(&mut self, frame: TileFrame) -> TileFrame {
        let previous = TileFrame {
            city_size: [self.city_width, self.city_depth],
            view_proj: self.port_camera_view_proj,
            slab: self.port_camera_slab,
            capture_region: self.port_capture_region,
            free_frustum: self.free_frustum.take(),
        };
        [self.city_width, self.city_depth] = frame.city_size;
        self.port_camera_view_proj = frame.view_proj;
        self.port_camera_slab = frame.slab;
        self.port_capture_region = frame.capture_region;
        self.free_frustum = frame.free_frustum;
        previous
    }

    /// This exists only in Avenue: the free camera's frustum while it is active.
    pub fn free_frustum(&self) -> Option<&crate::free_camera::FreeFrustum> {
        self.free_frustum.as_ref()
    }

    /// This exists only in Avenue: the free camera's basis (eye, right, up, forward) while it is
    /// active.
    pub fn free_camera_basis(&self) -> Option<crate::free_camera::FreeCameraBasis> {
        self.free_frustum.as_ref().map(|f| f.basis)
    }

    /// Tests whether an axis-aligned box is inside the view frustum. This is not a plain frustum test:
    /// with the free camera active, the six-plane test is used instead; while a port camera captures the retained static scene, the capture region is tested.
    pub fn is_bounding_box_in_view_frustum(&self, min: &[f32; 3], max: &[f32; 3]) -> bool {
        if let Some(v) = self.port_capture_overlaps(min, max) {
            return v;
        }
        if let Some(f) = &self.free_frustum {
            return f.aabb_in_frustum(min, max);
        }
        Self::bbox_in_frustum(
            min,
            max,
            self.view_edge1_origin,
            [self.view_edge1_dir_x, self.view_edge1_dir_z],
            self.view_edge2_origin,
            [self.view_edge2_dir_x, self.view_edge2_dir_z],
            &self.view_plane_up,
            &self.view_plane_down,
        )
    }

    /// With the free camera active, tests against the six planes of the whole view instead; while a capture camera renders the retained static scene, tests against the capture region.
    pub fn is_bounding_box_in_draw_frustum(&self, min: &[f32; 3], max: &[f32; 3]) -> bool {
        if let Some(v) = self.port_capture_overlaps(min, max) {
            return v;
        }
        if let Some(f) = &self.free_frustum {
            return f.aabb_in_frustum(min, max);
        }
        Self::bbox_in_frustum(
            min,
            max,
            self.draw_edge1_origin,
            [self.draw_edge1_dir_x, self.draw_edge1_dir_z],
            self.draw_edge2_origin,
            [self.draw_edge2_dir_x, self.draw_edge2_dir_z],
            &self.draw_plane_up,
            &self.draw_plane_down,
        )
    }

    /// Tests the point in view coordinates against the view frustum bounds; NaN passes the x and y tests.
    /// With the free camera active, uses the six-plane test instead.
    pub fn is_point_in_view_frustum(&self, p: &[f32; 3]) -> bool {
        if let Some(f) = &self.free_frustum {
            return f.contains_point(p);
        }
        let dx = p[0] - self.camera_x;
        let dz = p[2] - self.camera_z;
        let (cos_y, sin_y) = (self.cos_yaw, self.sin_yaw);
        let view_x = dx * cos_y - dz * sin_y;
        if self.view_left > view_x || view_x > self.view_right_limit {
            return false;
        }
        let dy = p[1] - self.camera_y;
        let view_z = dx * sin_y + dz * cos_y;
        let (cos_p, sin_p) = (self.cos_pitch, self.sin_pitch);
        let view_y = dy * cos_p - view_z * sin_p;
        if self.view_bottom > view_y || view_y > self.view_top {
            return false;
        }
        let depth = -(dy * sin_p + view_z * cos_p);
        if depth > self.view_near {
            return self.view_far > depth;
        }
        false
    }

    /// Computes the (x, z) quadrilateral of the frustum (view or draw) projected down to the ground, clipped by the city rectangle. The minimum's y is 0 and the maximum's y is the y of corner 3.
    pub fn get_frustum_aabb_city_clipped(&self, view: bool, min: &mut Vector3, max: &mut Vector3) {
        let c = if view { &self.view_corners } else { &self.draw_corners };
        let mut l240 = [0f32; 3];
        let mut l88 = [[0f32; 2]; 4];
        l88[0] = [c[3][0], c[3][2]];
        l88[1] = [c[0][0], c[0][2]];
        let dir = [c[4][0] - c[0][0], c[4][1] - c[0][1], c[4][2] - c[0][2]];
        ::av_lib::geometry_utilities::GeometryUtilities::ray_intersects_plane(
            &c[0],
            &dir,
            &GROUND_PLANE,
            Some(&mut l240),
        );
        l88[2] = [l240[0], l240[2]];
        let dir = [c[7][0] - c[3][0], c[7][1] - c[3][1], c[7][2] - c[3][2]];
        ::av_lib::geometry_utilities::GeometryUtilities::ray_intersects_plane(
            &c[3],
            &dir,
            &GROUND_PLANE,
            Some(&mut l240),
        );
        l88[3] = [l240[0], l240[2]];
        let l200 = [[0.0, 0.0], [0.0, self.city_depth], [self.city_width, self.city_depth], [self.city_width, 0.0]];
        let mut l168 = [[0f32; 2]; 10];
        let mut n = 0i32;
        ::av_lib::geometry_utilities::GeometryUtilities::clip_polygon_to_polygon_2d(
            &l88, 4, &l200, 4, &mut l168, 10, &mut n,
        );
        if n > 0 {
            let (mut lo, mut hi) = ([0f32; 2], [0f32; 2]);
            ::av_lib::geometry_utilities::GeometryUtilities::get_bounding_box_of_vertices_2d(
                &l168, n, &mut lo, &mut hi,
            );
            min.x = lo[0];
            min.z = lo[1];
            max.x = hi[0];
            max.z = hi[1];
        } else {
            max.z = 0.0;
            max.x = 0.0;
            min.z = 0.0;
            min.x = 0.0;
        }
        min.y = 0.0;
        max.y = c[3][1];
    }

    /// Intersects the ray with the ground plane at y = 0 by delegating to the plane intersection routine.
    pub fn ray_intersects_ground_plane(&self, origin: &[f32; 3], dir: &[f32; 3], out: &mut [f32; 3]) -> bool {
        ::av_lib::geometry_utilities::GeometryUtilities::ray_intersects_plane(origin, dir, &GROUND_PLANE, Some(out))
    }

    /// Computes the eye ray of the render's camera through the viewport point, with the direction normalized.
    /// Without a render or camera, or if the eye-ray query fails, returns false without writing the outputs.
    pub fn viewport_position_to_ray(&self, x: i32, y: i32, origin: &mut [f32; 3], direction: &mut [f32; 3]) -> bool {
        let Some(render) = self.render.as_ref() else { return false };
        let camera = render.get_camera().map(|c| camera_from_any(&c));
        Self::ray_from_camera(camera.as_deref(), x, y, origin, direction)
    }

    /// The remainder of the viewport ray computation after fetching the camera.
    fn ray_from_camera(
        camera: Option<&dyn RenderCamera>,
        x: i32,
        y: i32,
        origin: &mut [f32; 3],
        direction: &mut [f32; 3],
    ) -> bool {
        let Some(camera) = camera else { return false };
        let mut l72 = Vector3::default();
        let mut l56 = Vector3::default();
        let screen = Vector2 { x: x.to_f32_lossy(), y: y.to_f32_lossy() };
        if !camera.get_eye_ray(&screen, &mut l72, &mut l56) {
            return false;
        }
        let (ray_x, ray_y, v12z) = (l56.x, l56.y, l56.z);
        let sq = add(add(mul(ray_x, ray_x), mul(ray_y, ray_y)), mul(v12z, v12z));
        let inv = div(1.0, sq.sqrt());
        *origin = [l72.x, l72.y, l72.z];
        *direction = [mul(ray_x, inv), mul(ray_y, inv), mul(inv, v12z)];
        true
    }

    /// Static. Intersects the ray with the ground plane at y = 0 without checking for parallel rays; infinite or NaN results are returned as-is.
    pub fn get_ray_intersection_with_ground_plane(origin: &[f32; 3], dir: &[f32; 3], out: &mut [f32; 3]) {
        let t = div(-origin[1], dir[1]);
        out[0] = add(mul(dir[0], t), origin[0]);
        out[1] = add(mul(dir[1], t), origin[1]);
        out[2] = add(mul(t, dir[2]), origin[2]);
    }

    /// Static. If the ray hits the triangle nearer than the context's best distance, stores the new distance and returns true.
    pub fn triangle_pick(ctx: &mut PickRay, p0: &[f32; 3], p1: &[f32; 3], p2: &[f32; 3]) -> bool {
        let mut hit = [0f32; 3];
        let g = ::av_lib::geometry_utilities::GeometryUtilities::ray_intersects_triangle;
        if !g(&ctx.origin, &ctx.dir, p0, p1, p2, Some(&mut hit)) {
            return false;
        }
        let d = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line(&ctx.origin, &hit);
        if ctx.best_distance > d {
            ctx.best_distance = d;
            return true;
        }
        false
    }

    /// Static. Returns false if the mesh has no vertex array or zero vertices.
    /// For each primitive and triangle, transforms the points and tests the ray. The first hit nearer than the best distance stores it and returns true immediately, so later triangles are not tested.
    pub fn mesh_pick(ctx: &mut PickRay, mesh: &::av_scene3d::res_model::ModelMesh, xf: &av_iface::Transform) -> bool {
        match mesh.vertices.as_deref() {
            Some(va) if va.count != 0 => {}
            _ => return false,
        }
        let Some(prims) = mesh.prims.as_deref() else { return false };
        let g = ::av_lib::geometry_utilities::GeometryUtilities::ray_intersects_triangle;
        for p in 0..prims.prims.len() {
            let Some(mut it) = ::av_scene3d::triangle_iterator::TriangleIterator::new(mesh, p) else { continue };
            while let Some(t) = it.next_triangle_points() {
                let src = t.map(|q| Vector3::new(q[0], q[1], q[2]));
                let mut dst = [Vector3::new(0.0, 0.0, 0.0); 3];
                xf.transform_points(&src, &mut dst, 3);
                let w = dst.map(|v| [v.x, v.y, v.z]);
                let mut hit = [0f32; 3];
                if !g(&ctx.origin, &ctx.dir, &w[0], &w[1], &w[2], Some(&mut hit)) {
                    continue;
                }
                let d = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line(&ctx.origin, &hit);
                if ctx.best_distance > d {
                    ctx.best_distance = d;
                    return true;
                }
            }
        }
        false
    }

    /// Static. For each mesh, uses the identity transform filled by the instance's transform query and runs the mesh pick. Returns true if any mesh is hit; all meshes are tested.
    pub fn model_pick(
        ctx: &mut PickRay,
        inst: &dyn av_iface::ModelInstanceInterface,
        mm: &dyn av_iface::MeshAndMaterialInterface,
    ) -> bool {
        Self::model_pick_with(
            ctx,
            mm.mesh_count().max(0).cast_unsigned(),
            |i| {
                // SAFETY: `mesh(i)` is an interior pointer of the MeshAndMaterial, alive while the instance
                // lives and not written during the pick; `as_ref` maps a null pointer to `None`.
                match unsafe { mm.mesh(i).as_ref() } {
                    Some(mesh) => res_mesh_of(mesh),
                    None => ::av_scene3d::res_model::ModelMesh { vertices: None, indices: None, prims: None },
                }
            },
            |xf| inst.get_transform(xf),
        )
    }

    /// The per-mesh loop of the model pick, fetching each mesh's transform from the instance.
    pub fn model_pick_with(
        ctx: &mut PickRay,
        n: u32,
        mut mesh: impl FnMut(u32) -> ::av_scene3d::res_model::ModelMesh,
        mut get_transform: impl FnMut(&mut av_iface::Transform),
    ) -> bool {
        let mut hit = false;
        for i in 0..n {
            let m = mesh(i);
            let mut xf = av_iface::Transform::default();
            xf.rot.rows = [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)];
            xf.trans_scale = [0.0, 0.0, 0.0, 1.0];
            get_transform(&mut xf);
            if Self::mesh_pick(ctx, &m, &xf) {
                hit = true;
            }
        }
        hit
    }

    /// Static. Truncates x to an integer and integer-divides by the block size, rounding down to a block boundary.
    /// A block of 0, and the `INT_MIN` / -1 case, fault.
    pub fn round_down_to_nearest_block_boundary(x: f32, block: i32) -> f32 {
        let mut n = cvttss2si(x);
        let mut rem = n.wrapping_rem(block);
        if n <= 0 {
            n = n.wrapping_sub(if rem != 0 { block } else { rem });
            rem = n.wrapping_rem(block);
        }
        n.wrapping_sub(rem).to_f32_lossy()
    }

    /// Static. Rounds x up to the next block boundary.
    pub fn round_up_to_nearest_block_boundary(x: f32, block: i32) -> f32 {
        let n = cvttss2si(x);
        let rem = n.wrapping_rem(block);
        if n < 0 {
            return n.wrapping_sub(rem).to_f32_lossy();
        }
        let rounded = (if rem != 0 { block } else { rem }).wrapping_add(n);
        rounded.wrapping_sub(rounded.wrapping_rem(block)).to_f32_lossy()
    }

    /// Writes the (x, z) of the four draw-frustum ground positions.
    pub fn get_draw_frustum_ground_plane_positions(
        &self,
        a: &mut [f32; 2],
        b: &mut [f32; 2],
        c: &mut [f32; 2],
        d: &mut [f32; 2],
    ) {
        *a = [self.draw_ground_positions[0][0], self.draw_ground_positions[0][2]];
        *b = [self.draw_ground_positions[1][0], self.draw_ground_positions[1][2]];
        *c = [self.draw_ground_positions[2][0], self.draw_ground_positions[2][2]];
        *d = [self.draw_ground_positions[3][0], self.draw_ground_positions[3][2]];
    }

    /// Writes the city corner position for the given corner; y is always 0.
    /// A corner or rotation outside 0..3 only writes y. At each rotation the four corners are the city's four corners.
    pub fn get_city_corner_position(&self, corner: i32, out: &mut [f32; 3]) {
        Self::city_corner_position([self.city_width, self.city_depth], self.rotation, corner, out);
    }

    /// This exists only in Avenue: [`Self::get_city_corner_position`] for a city of `size` (width and depth, metres)
    /// seen at `rotation`, whatever size and rotation the view utilities hold.
    pub fn city_corner_position(size: [f32; 2], rotation: i32, corner: i32, out: &mut [f32; 3]) {
        out[1] = 0.0;
        let [w, h] = size;
        let (x, z) = match (corner, rotation) {
            (0, 3) | (1, 2) | (2, 1) | (3, 0) => (w, h),
            (0, 0) | (1, 3) | (2, 2) | (3, 1) => (0.0, h),
            (0, 1) | (1, 0) | (2, 3) | (3, 2) => (0.0, 0.0),
            (0, 2) | (1, 1) | (2, 0) | (3, 3) => (w, 0.0),
            _ => return,
        };
        out[0] = x;
        out[2] = z;
    }

    /// Static. Scales the box by the transform's scale, then for each axis i computes translation[i] plus, summed over j, the minimum and maximum of min[j] * R[i][j] and R[i][j] * max[j], in that order (R being the rotation rows).
    pub fn transform_bounding_box(t: &av_iface::Transform, b: &mut av_iface::BoundingBox) {
        let s = t.trans_scale[3];
        let lo = [b.min.x * s, b.min.y * s, b.min.z * s];
        let hi = [b.max.x * s, b.max.y * s, b.max.z * s];
        let mut out_lo = [0.0f32; 3];
        let mut out_hi = [0.0f32; 3];
        for i in 0..3 {
            let r = &t.rot.rows[i];
            let row = [r.x, r.y, r.z];
            let mut mn = t.trans_scale[i];
            let mut mx = t.trans_scale[i];
            for j in 0..3 {
                let a = lo[j] * row[j];
                let c = row[j] * hi[j];
                mn += if a < c { a } else { c };
                mx += if c > a { c } else { a };
            }
            out_lo[i] = mn;
            out_hi[i] = mx;
        }
        b.min = Vector3 { x: out_lo[0], y: out_lo[1], z: out_lo[2] };
        b.max = Vector3 { x: out_hi[0], y: out_hi[1], z: out_hi[2] };
    }

    /// Static. Returns rotation * -pi/2.
    pub fn get_object_y_rotation_angle(rotation: i32) -> f32 {
        rotation.to_f32_lossy() * -HALF_PI
    }

    /// Static. Returns atan2(-x, -z).
    /// Unlike the original game, this rounds an f64 atan2, while the target's libm atan2f differs by one ulp for roughly 3 in 50 random arguments. The result ±pi matches. Bit-exact results would need porting
    /// Apple's atan2f.
    pub fn get_yaw_angle_2d(x: f32, z: f32) -> f32 {
        let r = f64::from(-x).atan2(f64::from(-z)).to_f32_lossy();
        if r.abs().to_bits() == 0x4049_0fdb { f32::from_bits(0x4049_0fda).copysign(r) } else { r }
    }

    /// Static. Rotates (x, z) in 90-degree steps by the remainder of rotation divided by 4; a negative remainder does not rotate.
    pub fn rotate_vector(v: &mut [f32; 3], rotation: i32) {
        match rotation.wrapping_rem(4) {
            1 => {
                let x = v[0];
                v[0] = -v[2];
                v[2] = x;
            }
            3 => {
                let (z, x) = (v[2], v[0]);
                v[0] = z;
                v[2] = -x;
            }
            2 => {
                v[0] = -v[0];
                v[2] = -v[2];
            }
            _ => {}
        }
    }

    /// Static. y is always 0; x and z come from lookup tables indexed by edge. A negative remainder writes nothing.
    pub fn get_vector_for_edge(out: &mut [f32; 3], edge: i32) {
        let idx = edge.wrapping_rem(4);
        out[1] = 0.0;
        if (idx.cast_unsigned()) <= 3 {
            out[0] = f32::from_bits(EDGE_X[idx.wrap::<usize>()]);
            out[2] = f32::from_bits(EDGE_Z[idx.wrap::<usize>()]);
        }
    }

    /// Static. Returns cos(yaw) * width - sin(yaw) * width for the zoom's yaw, computed with a combined sin/cos.
    pub fn get_city_width_from_ortho_view(width: f32, zoom: i32) -> f32 {
        let yaw = f32::from_bits(K_Y_VIEW_ANGLE[zoom.clamp(0, 7) as usize]);
        let (s, c) = framework::x86_libm::sincosf(yaw);
        c * width - s * width
    }

    // ---- R8-O0-23 ----

    /// Forwards to the rotation-based view-angle lookup, passing the current rotation and zoom.
    pub fn get_camera_view_angles(&self, a: &mut f32, b: &mut f32, c: &mut f32) {
        self.get_camera_view_angles_with(a, b, c, |r, z, a, b, c| {
            self.get_camera_view_angles_for_rotation(r, z, a, b, c);
        });
    }

    fn get_camera_view_angles_with(
        &self,
        a: &mut f32,
        b: &mut f32,
        c: &mut f32,
        for_rotation: impl FnOnce(i32, i32, &mut f32, &mut f32, &mut f32),
    ) {
        // Passes the rotation and zoom fields to the lookup.
        for_rotation(self.rotation, self.zoom, a, b, c);
    }

    /// Projects the point to viewport coordinates in place.
    pub fn project_point_to_viewport_coordinates(&self, p: &mut [f32; 3]) {
        self.project_point_to_viewport_coordinates_with(p, |p| self.project_point_to_view_coordinates(p));
    }

    fn project_point_to_viewport_coordinates_with(&self, p: &mut [f32; 3], view: impl FnOnce(&mut [f32; 3])) {
        view(p);
        let z = p[2];
        p[0] = (p[0] - self.view_left) * self.view_to_viewport_scale_x;
        p[1] = (self.view_top - p[1]) * self.view_to_viewport_scale_y;
        p[2] = (z + self.view_near) * self.view_to_viewport_scale_z;
    }

    /// Projects the point to 2D viewport coordinates; the z component is left as the view projection produced it.
    pub fn project_point_to_viewport_coordinates_2d(&self, p: &mut [f32; 3]) {
        self.project_point_to_viewport_coordinates_2d_with(p, |p| self.project_point_to_view_coordinates(p));
    }

    fn project_point_to_viewport_coordinates_2d_with(&self, p: &mut [f32; 3], view: impl FnOnce(&mut [f32; 3])) {
        view(p);
        p[0] = (p[0] - self.view_left) * self.view_to_viewport_scale_x;
        p[1] = (self.view_top - p[1]) * self.view_to_viewport_scale_y;
    }

    /// Converts viewport coordinates back to world coordinates, unprojecting z, then y, then x, and delegating to the view-coordinate variant.
    pub fn unproject_point_from_viewport_coordinates_to_world_coordinates(&self, p: &mut [f32; 3]) {
        self.unproject_point_from_viewport_coordinates_to_world_coordinates_with(p, |p| {
            self.unproject_point_from_view_coordinates_to_world_coordinates(p);
        });
    }

    fn unproject_point_from_viewport_coordinates_to_world_coordinates_with(
        &self,
        p: &mut [f32; 3],
        unview: impl FnOnce(&mut [f32; 3]),
    ) {
        p[2] = self.viewport_to_view_scale_z * p[2] - self.view_near;
        p[1] = self.view_top - self.viewport_to_view_scale_y * p[1];
        p[0] = self.viewport_to_view_scale_x * p[0] + self.view_left;
        unview(p);
    }

    /// Projects the four corners that define the rectangle's edges for the current rotation and rounds them: minimum edges by -0.5, maximum edges by +0.5.
    /// Rotations outside 0..3 write nothing.
    pub fn project_bounding_box_to_viewport_rectangle(
        &self,
        min: &[f32; 3],
        max: &[f32; 3],
        lo: &mut [i32; 2],
        hi: &mut [i32; 2],
    ) {
        self.project_bounding_box_to_viewport_rectangle_with(min, max, lo, hi, |p| {
            self.project_point_to_view_coordinates(p);
        });
    }

    fn project_bounding_box_to_viewport_rectangle_with(
        &self,
        a: &[f32; 3],
        b: &[f32; 3],
        lo: &mut [i32; 2],
        hi: &mut [i32; 2],
        mut view: impl FnMut(&mut [f32; 3]),
    ) {
        // Corners by rotation: left edge, top edge, right edge, bottom edge. a = minimum, b = maximum.
        let corners: [[f32; 3]; 4] = match self.rotation {
            0 => [[a[0], b[1], b[2]], [a[0], b[1], a[2]], [b[0], b[1], a[2]], [b[0], a[1], b[2]]],
            1 => [[a[0], b[1], a[2]], [b[0], b[1], a[2]], [b[0], b[1], b[2]], [a[0], a[1], b[2]]],
            2 => [[b[0], b[1], a[2]], [b[0], b[1], b[2]], [a[0], b[1], b[2]], [a[0], a[1], a[2]]],
            3 => [[b[0], b[1], b[2]], [a[0], b[1], b[2]], [a[0], b[1], a[2]], [b[0], a[1], a[2]]],
            _ => return,
        };
        let mut p = corners[0];
        view(&mut p);
        lo[0] = magic_round((p[0] - self.view_left) * self.view_to_viewport_scale_x + -0.5f32);
        p = corners[1];
        view(&mut p);
        lo[1] = magic_round((self.view_top - p[1]) * self.view_to_viewport_scale_y + -0.5f32);
        p = corners[2];
        view(&mut p);
        hi[0] = magic_round((p[0] - self.view_left) * self.view_to_viewport_scale_x + 0.5f32);
        p = corners[3];
        view(&mut p);
        // The original also computes (x - view_left) * view_to_viewport_scale_x into the stack temporary and does not use it.
        hi[1] = magic_round((self.view_top - p[1]) * self.view_to_viewport_scale_y + 0.5f32);
    }

    /// Intersects the viewport ray with the ground plane at y = 0. Ignores the result of the ray query and always returns true; a zero y direction yields inf/NaN.
    pub fn get_viewport_point_intersection_with_ground_plane(&self, x: i32, y: i32, out: &mut [f32; 3]) -> bool {
        self.get_viewport_point_intersection_with_ground_plane_with(x, y, out, |x, y, o, d| {
            self.viewport_position_to_ray(x, y, o, d)
        })
    }

    fn get_viewport_point_intersection_with_ground_plane_with(
        &self,
        x: i32,
        y: i32,
        out: &mut [f32; 3],
        ray: impl FnOnce(i32, i32, &mut [f32; 3], &mut [f32; 3]) -> bool,
    ) -> bool {
        let mut origin = [0.0f32; 3];
        let mut dir = [0.0f32; 3];
        let _ = ray(x, y, &mut origin, &mut dir);
        if let Some(far) = self.free_far_distance() {
            *out = Self::horizon_safe_ground_hit(&origin, &dir, far);
            return true;
        }
        let t = -origin[1] / dir[1];
        out[0] = dir[0] * t + origin[0];
        out[1] = dir[1] * t + origin[1];
        out[2] = t * dir[2] + origin[2];
        true
    }

    /// This exists only in Avenue: the distance from the eye to the far plane while the free
    /// (perspective) camera is active; `None` in Classic and Orthographic, which keep the original
    /// ground intersection untouched.
    fn free_far_distance(&self) -> Option<f32> {
        let f = self.free_frustum.as_ref()?;
        let (p, e) = (f.planes[5], f.basis.eye);
        let far = p[0] * e[0] + p[1] * e[1] + p[2] * e[2] + p[3];
        (far.is_finite() && far > 0.0).then_some(far)
    }

    /// This exists only in Avenue: the ground (y = 0) point of a perspective ray. A ray that points
    /// at or above the horizon, or hits the ground beyond the far plane's reach, lands on the far
    /// horizon ring instead: `far` meters from the eye along the ray's horizontal direction, at y = 0.
    /// The result is always finite and ahead of the eye, never behind it or at infinity.
    fn horizon_safe_ground_hit(origin: &[f32; 3], dir: &[f32; 3], far: f32) -> [f32; 3] {
        let horizontal = dir[0].hypot(dir[2]);
        let ring = |scale: f32| [origin[0] + dir[0] * scale, 0.0, origin[2] + dir[2] * scale];
        if !(horizontal > 1e-9) {
            // Straight up or down: the ground point under the eye.
            return [origin[0], 0.0, origin[2]];
        }
        let ring_scale = far / horizontal;
        if dir[1] < -1e-4 {
            let t = -origin[1] / dir[1];
            if t.is_finite() && t > 0.0 && t * horizontal <= far {
                return [dir[0] * t + origin[0], dir[1] * t + origin[1], t * dir[2] + origin[2]];
            }
        }
        ring(ring_scale)
    }
}

// ---- R-O0-22 ----

/// minss/maxss as the original writes them (`a < b ? a : b`): with NaN the second operand stays.
#[inline]
fn lt_pick(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}
#[inline]
fn gt_pick(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

impl ViewUtilities {
    /// Unprojects the point to world coordinates, then projects it to fixed view coordinates.
    pub fn project_point_from_viewport_coordinates_to_fixed_view_coordinates(&self, p: &mut [f32; 3]) {
        self.project_point_from_viewport_coordinates_to_fixed_view_coordinates_with(
            p,
            |p| self.unproject_point_from_viewport_coordinates_to_world_coordinates(p),
            |p| self.project_point_to_fixed_view_coordinates(p),
        );
    }

    fn project_point_from_viewport_coordinates_to_fixed_view_coordinates_with(
        &self,
        p: &mut [f32; 3],
        unproject: impl FnOnce(&mut [f32; 3]),
        fixed: impl FnOnce(&mut [f32; 3]),
    ) {
        unproject(p);
        fixed(p);
    }

    /// With the visible-area cache flag cleared, stores the ground intersections of the viewport corners (0,0), (w,0), (0,h), (w,h) in the cache, where w and h are the viewport width and height, then sets the cache flag.
    /// Copies (x, z) of each intersection to the non-null outputs.
    pub fn get_viewport_limits_ground_plane_positions(
        &mut self,
        a: Option<&mut [f32; 2]>,
        b: Option<&mut [f32; 2]>,
        c: Option<&mut [f32; 2]>,
        d: Option<&mut [f32; 2]>,
    ) {
        self.get_viewport_limits_ground_plane_positions_with(a, b, c, d, |vu, x, y, o| {
            vu.get_viewport_point_intersection_with_ground_plane(x, y, o);
        });
    }

    fn get_viewport_limits_ground_plane_positions_with(
        &mut self,
        a: Option<&mut [f32; 2]>,
        b: Option<&mut [f32; 2]>,
        c: Option<&mut [f32; 2]>,
        d: Option<&mut [f32; 2]>,
        mut hit: impl FnMut(&Self, i32, i32, &mut [f32; 3]),
    ) {
        if self.ground_positions_cache_valid == 0 {
            let (w, h) = (self.viewport_width, self.viewport_height);
            let mut p = self.viewport_ground_positions;
            hit(self, 0, 0, &mut p[0]);
            self.viewport_ground_positions[0] = p[0];
            hit(self, w, 0, &mut p[1]);
            self.viewport_ground_positions[1] = p[1];
            hit(self, 0, h, &mut p[2]);
            self.viewport_ground_positions[2] = p[2];
            hit(self, w, h, &mut p[3]);
            self.viewport_ground_positions[3] = p[3];
            self.ground_positions_cache_valid = 1;
        }
        for (i, out) in [a, b, c, d].into_iter().enumerate() {
            if let Some(o) = out {
                *o = [self.viewport_ground_positions[i][0], self.viewport_ground_positions[i][2]];
            }
        }
    }

    /// Computes (x, z) ground positions for the corners (p0.x, p0.y), (p1.x, p0.y), (p0.x, p1.y), (p1.x, p1.y), without caching and without checking the outputs for null.
    pub fn calculate_viewport_ground_plane_positions(
        &self,
        a: &mut [f32; 2],
        b: &mut [f32; 2],
        c: &mut [f32; 2],
        d: &mut [f32; 2],
        p0: &[i32; 2],
        p1: &[i32; 2],
    ) {
        self.calculate_viewport_ground_plane_positions_with(a, b, c, d, *p0, *p1, |x, y, o| {
            self.get_viewport_point_intersection_with_ground_plane(x, y, o);
        });
    }

    fn calculate_viewport_ground_plane_positions_with(
        &self,
        a: &mut [f32; 2],
        b: &mut [f32; 2],
        c: &mut [f32; 2],
        d: &mut [f32; 2],
        p0: [i32; 2],
        p1: [i32; 2],
        mut hit: impl FnMut(i32, i32, &mut [f32; 3]),
    ) {
        // The stack slot l68 is the same in the four calls (the hook only writes to it).
        let mut l = [0.0f32; 3];
        hit(p0[0], p0[1], &mut l);
        *a = [l[0], l[2]];
        hit(p1[0], p0[1], &mut l);
        *b = [l[0], l[2]];
        hit(p0[0], p1[1], &mut l);
        *c = [l[0], l[2]];
        hit(p1[0], p1[1], &mut l);
        *d = [l[0], l[2]];
    }

    /// Clears the visible-area cache flag, then computes from the four viewport corners on the ground.
    /// The minimum and maximum of the midpoints of the top and bottom edges form the first pair (z repeats the two points). The minimum and maximum of the corners, rounded down and up to 64, form the second pair. y is 0.
    /// Sets the cache flag and copies the vectors to the non-null outputs.
    pub fn get_ground_plane_visible_area_rectangle(
        &mut self,
        a: Option<&mut [f32; 3]>,
        b: Option<&mut [f32; 3]>,
        c: Option<&mut [f32; 3]>,
        d: Option<&mut [f32; 3]>,
    ) {
        self.get_ground_plane_visible_area_rectangle_with(a, b, c, d, |vu, x, y, o| {
            vu.get_viewport_point_intersection_with_ground_plane(x, y, o);
        });
    }

    fn get_ground_plane_visible_area_rectangle_with(
        &mut self,
        a: Option<&mut [f32; 3]>,
        b: Option<&mut [f32; 3]>,
        c: Option<&mut [f32; 3]>,
        d: Option<&mut [f32; 3]>,
        mut hit: impl FnMut(&Self, i32, i32, &mut [f32; 3]),
    ) {
        if self.visible_area_cache_valid == 0 {
            let (w, h) = (self.viewport_width, self.viewport_height);
            let mut l = [0.0f32; 3];
            let (x0, z0, x1, z1, x2, z2, x3, z3);
            // The free camera's footprint is the frustum cut by the altitude slab (conservative and
            // finite even when the top of the view is above the horizon), as the corners of that rectangle.
            if self.free_far_distance().is_some()
                && let Some([min_x, min_z, max_x, max_z]) = self.port_visible_region()
                && [min_x, min_z, max_x, max_z].iter().all(|v| v.is_finite())
            {
                (x0, z0, x1, z1, x2, z2, x3, z3) = (min_x, min_z, max_x, min_z, min_x, max_z, max_x, max_z);
            } else {
                hit(self, 0, 0, &mut l);
                (x0, z0) = (l[0], l[2]);
                hit(self, w, 0, &mut l);
                (x1, z1) = (l[0], l[2]);
                hit(self, 0, h, &mut l);
                (x2, z2) = (l[0], l[2]);
                hit(self, w, h, &mut l);
                (x3, z3) = (l[0], l[2]);
            }
            let mid_x_top = f32::midpoint(x0, x1);
            let mid_z_top = f32::midpoint(z0, z1);
            let mid_x_bot = f32::midpoint(x2, x3);
            let mid_z_bot = f32::midpoint(z2, z3);
            let min_x = lt_pick(x3, lt_pick(x2, lt_pick(x1, lt_pick(x0, f32::MAX))));
            let min_z = lt_pick(z3, lt_pick(z2, lt_pick(z1, lt_pick(z0, f32::MAX))));
            let max_x = gt_pick(x3, gt_pick(x2, gt_pick(x1, gt_pick(x0, -f32::MAX))));
            let max_z = gt_pick(z3, gt_pick(z2, gt_pick(z1, gt_pick(z0, -f32::MAX))));
            self.visible_edge_mid_min = [
                lt_pick(mid_x_bot, lt_pick(mid_x_top, f32::MAX)),
                0.0,
                lt_pick(mid_z_bot, lt_pick(mid_z_top, lt_pick(mid_z_bot, lt_pick(mid_z_top, f32::MAX)))),
            ];
            self.visible_edge_mid_max = [
                gt_pick(mid_x_bot, gt_pick(mid_x_top, -f32::MAX)),
                0.0,
                gt_pick(mid_z_bot, gt_pick(mid_z_top, gt_pick(mid_z_bot, gt_pick(mid_z_top, -f32::MAX)))),
            ];
            self.visible_corner_min = [
                Self::round_down_to_nearest_block_boundary(min_x, 64),
                0.0,
                Self::round_down_to_nearest_block_boundary(min_z, 64),
            ];
            self.visible_corner_max = [
                Self::round_up_to_nearest_block_boundary(max_x, 64),
                0.0,
                Self::round_up_to_nearest_block_boundary(max_z, 64),
            ];
            self.visible_area_cache_valid = 1;
        }
        let src =
            [self.visible_edge_mid_min, self.visible_edge_mid_max, self.visible_corner_min, self.visible_corner_max];
        for (i, out) in [a, b, c, d].into_iter().enumerate() {
            if let Some(o) = out {
                *o = src[i];
            }
        }
    }

    /// Builds the draw frustum for the viewport rectangle p0..p1.
    /// For the full viewport it copies the view frustum, shifted by the view's offsets. Otherwise it builds the eight corners from the rectangle's center, the box, the six planes and the 2D edges.
    /// The near and far planes use corners 3 and 7 of the view frustum.
    /// Quirk kept: in perspective the far corners are not recomputed; the previous call's far corners are scaled by far/near from the center.
    /// Without a render there is no camera, so this is treated as having no camera data.
    pub fn build_draw_frustum_data_from_viewport_rect(&mut self, p0: &[i32; 2], p1: &[i32; 2]) {
        let render = self.render.clone();
        self.build_draw_frustum_data_from_viewport_rect_with(
            *p0,
            *p1,
            move || render.and_then(|r| r.get_camera()).map(|c| view_camera_from_any(&c)),
            |vu, x, y, o| {
                vu.get_viewport_point_intersection_with_ground_plane(x, y, o);
            },
        );
    }

    fn build_draw_frustum_data_from_viewport_rect_with(
        &mut self,
        p0: [i32; 2],
        p1: [i32; 2],
        camera: impl FnOnce() -> Option<Rc<dyn ViewCamera>>,
        hit: impl Fn(&Self, i32, i32, &mut [f32; 3]),
    ) {
        // Clears the visible-area cache flag.
        self.visible_area_cache_valid = 0;
        self.ground_positions_cache_valid = 0;
        self.draw_rect_min = p0;
        self.draw_rect_max = p1;
        if p0[0] == 0 && p0[1] == 0 && p1[0] == self.viewport_width && p1[1] == self.viewport_height {
            // The draw frustum is the view frustum, so it is not clipped.
            self.draw_is_clipped = 0;
            self.draw_box_min = self.view_box_min;
            self.draw_box_max = self.view_box_max;
            self.draw_box_city_min = self.view_box_city_min;
            self.draw_box_city_max = self.view_box_city_max;
            self.draw_corners = self.view_corners;
            self.draw_left = self.view_left;
            self.draw_right = self.view_right_limit;
            self.draw_bottom = self.view_bottom;
            self.draw_top = self.view_top;
            self.draw_near = self.view_near;
            self.draw_far = self.view_far;
            self.get_viewport_limits_ground_plane_positions_with(None, None, None, None, |vu, x, y, o| {
                hit(vu, x, y, o);
            });
            self.draw_ground_positions = self.viewport_ground_positions;
            self.draw_plane_right = self.view_plane_right;
            self.draw_plane_left = self.view_plane_left;
            self.draw_plane_up = self.view_plane_up;
            self.draw_plane_down = self.view_plane_down;
            self.draw_plane_near = self.view_plane_near;
            self.draw_plane_far = self.view_plane_far;
            self.draw_side_plane_xzd = self.view_side_plane_xzd;
            self.draw_zeroed_block = self.view_zeroed_block;
            self.draw_edge1_origin = self.view_edge1_origin;
            self.draw_edge1_dir_x = self.view_edge1_dir_x;
            self.draw_edge1_dir_z = self.view_edge1_dir_z;
            self.draw_edge2_origin = self.view_edge2_origin;
            self.draw_edge2_dir_x = self.view_edge2_dir_x;
            self.draw_edge2_dir_z = self.view_edge2_dir_z;
            return;
        }
        // Fetches the render's camera; returns early if there is none.
        let Some(cam) = camera() else { return };
        let sx = p1[0].wrapping_add(p0[0]);
        let sy = p1[1].wrapping_add(p0[1]);
        self.draw_is_clipped = 1;
        self.draw_near = self.view_near;
        self.draw_far = self.view_far;
        if p0[0] == 0 && p1[0] == self.viewport_width {
            self.draw_left = self.view_left;
            self.draw_right = self.view_right_limit;
        } else {
            let h = sx / 2;
            self.draw_left = xmul(p0[0].wrapping_sub(h).to_f32_lossy(), self.meters_per_viewport_unit);
            self.draw_right = xmul(p1[0].wrapping_sub(h).to_f32_lossy(), self.meters_per_viewport_unit);
        }
        if p0[1] == 0 && p1[1] == self.viewport_height {
            self.draw_top = self.view_top;
            self.draw_bottom = self.view_bottom;
        } else {
            let h = sy / 2;
            self.draw_top = xmul(h.wrapping_sub(p0[1]).to_f32_lossy(), self.meters_per_viewport_unit);
            self.draw_bottom = xmul(h.wrapping_sub(p1[1]).to_f32_lossy(), self.meters_per_viewport_unit);
        }
        let mut l = [[0.0f32; 2]; 4];
        {
            let [a, b, c, d] = &mut l;
            self.calculate_viewport_ground_plane_positions_with(a, b, c, d, p0, p1, |x, y, o| hit(self, x, y, o));
        }
        for (i, q) in l.iter().enumerate() {
            self.draw_ground_positions[i] = [q[0], 0.0, q[1]];
        }
        let (dv, rv, uv) = (self.view_dir, self.view_right, self.view_up);
        let mut ctr = [(sx / 2).to_f32_lossy(), (sy / 2).to_f32_lossy(), 0.0];
        // Near and far are both set along the view direction.
        let (mut near, mut far) = (dv, dv);
        let len = len2(&dv, true);
        if len > 0.0 {
            let s = len.sqrt();
            let a = xdiv(self.draw_near, s);
            near = [xmul(a, dv[0]), xmul(a, dv[1]), xmul(a, dv[2])];
            let b = xdiv(self.draw_far, s);
            far = [xmul(dv[0], b), xmul(dv[1], b), xmul(b, dv[2])];
        }
        // Right and up are scaled to half the rectangle's width and height.
        let half = |hi: f32, lo: f32, v: &[f32; 3]| -> [f32; 3] {
            let len = len2(v, true);
            if len > 0.0 {
                let k = xdiv(xmul(xsub(hi, lo), 0.5), len.sqrt());
                [xmul(v[0], k), xmul(v[1], k), xmul(k, v[2])]
            } else {
                *v
            }
        };
        let r = half(self.draw_right, self.draw_left, &rv);
        let u = half(self.draw_top, self.draw_bottom, &uv);
        self.unproject_point_from_viewport_coordinates_to_world_coordinates(&mut ctr);
        let c: [f32; 3] = std::array::from_fn(|i| xsub(ctr[i], near[i]));
        let n: [f32; 3] = std::array::from_fn(|i| xadd(near[i], c[i]));
        let face = frustum_face(n, r, u);
        self.draw_corners[..4].copy_from_slice(&face);
        // Checks for orthographic projection (projection type 1).
        if cam.get_projection_type() == 1 {
            let fv: [f32; 3] = std::array::from_fn(|i| xadd(c[i], far[i]));
            let face = frustum_face(fv, r, u);
            self.draw_corners[4..].copy_from_slice(&face);
        } else {
            // Scales the previous far corners by far/near, starting from `c`.
            let t = xdiv(self.draw_far, self.draw_near);
            for k in 4..8 {
                for (i, ci) in c.iter().enumerate() {
                    let m = xmul(xsub(self.draw_corners[k][i], *ci), t);
                    self.draw_corners[k][i] = if k == 7 && i == 2 { xadd(*ci, m) } else { xadd(m, *ci) };
                }
            }
        }
        let corners = self.draw_corners;
        ::av_lib::geometry_utilities::GeometryUtilities::get_bounding_box_of_vertices(
            &corners,
            8,
            &mut self.draw_box_min,
            &mut self.draw_box_max,
        );
        let neg = |v: &[f32; 3]| -> [f32; 3] { [-v[0], -v[1], -v[2]] };
        let plane = |nv: [f32; 3], d: f32| -> [f32; 4] { [nv[0], nv[1], nv[2], d] };
        let (nr, nu, nd) = (neg(&rv), neg(&uv), neg(&dv));
        self.draw_plane_right = plane(rv, neg_dot(&rv, &corners[3], true));
        self.draw_plane_left = plane(nr, neg_dot(&nr, &corners[0], false));
        self.draw_plane_up = plane(uv, neg_dot(&uv, &corners[2], true));
        self.draw_plane_down = plane(nu, neg_dot(&nu, &corners[3], false));
        self.draw_plane_near = plane(dv, neg_dot(&dv, &self.view_corners[3], true));
        self.draw_plane_far = plane(nd, neg_dot(&nd, &self.view_corners[7], false));
        self.draw_side_plane_xzd = [
            rv[0],
            rv[2],
            self.draw_plane_right[3],
            self.draw_plane_left[0],
            self.draw_plane_left[2],
            self.draw_plane_left[3],
        ];
        self.draw_zeroed_block = [0; 12];
        self.draw_edge1_origin = [corners[3][0], corners[3][2]];
        self.draw_edge1_dir_x = xsub(corners[7][0], corners[3][0]);
        self.draw_edge1_dir_z = xsub(corners[7][2], corners[3][2]);
        self.draw_edge2_origin = [corners[0][0], corners[0][2]];
        self.draw_edge2_dir_x = xsub(corners[4][0], corners[0][0]);
        self.draw_edge2_dir_z = xsub(corners[4][2], corners[0][2]);
        let (mut lo, mut hi) = (self.draw_box_city_min, self.draw_box_city_max);
        self.get_frustum_aabb_city_clipped(false, &mut lo, &mut hi);
        self.draw_box_city_min = lo;
        self.draw_box_city_max = hi;
    }
}

// ---- R8-O1-04 ----

/// Camera as `UpdateCameraPosition` reads it (non-virtual methods), implemented by
/// [`CameraRef`] over the shared camera (`view_camera_from_any`) and by the tests' fakes.
pub trait ViewCamera {
    fn get_position(&self, out: &mut [f32; 3]);
    fn get_look_at(&self, out: &mut [f32; 3]);
    /// Returns the view volume as left, right, bottom, top, near, far.
    fn get_view_volume(&self, l: &mut f32, r: &mut f32, b: &mut f32, t: &mut f32, n: &mut f32, f: &mut f32);
    /// Returns the projection type, where 1 means orthographic.
    fn get_projection_type(&self) -> i32;
}

/// CameraControlImpl as `UpdateCameraPosition` reads it (the class is in `camera_control.rs`, sheet R8-O0-22a,
/// still without a struct): whoever ports it implements this trait.
pub trait ViewCameraControl {
    /// Zoom level, as an integer.
    fn zoom(&self) -> i32;
    /// Rotation.
    fn rotation(&self) -> i32;
    /// Returns the viewport width and height.
    fn get_viewport_size(&self, width: &mut i32, height: &mut i32);
    /// Returns the distances to the near and far clip planes.
    fn get_distances_to_clip_planes(&self, near: &mut f32, far: &mut f32);
    fn f13c(&self) -> f32;
    fn f140(&self) -> f32;
}

/// Returns the concrete `ViewUtilities` behind the view-utilities handle, via the [`ViewUtilitiesCell`] held by the 3D render.
/// The handle is a concrete `ViewUtilities`, so callers read the type directly.
pub fn with_view_utilities<R>(vu: &Rc<dyn av_iface::ViewUtilitiesInterface>, f: impl FnOnce(&ViewUtilities) -> R) -> R {
    let cell =
        ViewUtilitiesCell::concrete(vu).expect("SC4ViewUtilities* is the avenue SC4ViewUtilities (port plumbing)");
    let v = cell.0.borrow();
    f(&v)
}

/// The render's camera at slot 14 of Render3DInterface as a `ViewCamera` (the same [`CameraRef`] as
/// `camera_from_any`).
fn view_camera_from_any(c: &Rc<std::cell::RefCell<Camera>>) -> Rc<dyn ViewCamera> {
    Rc::new(CameraRef(c.clone()))
}

/// The av_scene3d `Camera` as `UpdateCameraPosition` reads it.
impl ViewCamera for CameraRef {
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = scene_camera(self).borrow().position();
    }
    /// Refreshes the camera's stamp and copies out the look-at target.
    fn get_look_at(&self, out: &mut [f32; 3]) {
        *out = scene_camera(self).borrow_mut().look_at_target();
    }
    fn get_view_volume(&self, l: &mut f32, r: &mut f32, b: &mut f32, t: &mut f32, n: &mut f32, f: &mut f32) {
        let v = scene_camera(self).borrow().view_volume();
        (*l, *r, *b, *t, *n, *f) = (v[0], v[1], v[2], v[3], v[4], v[5]);
    }
    fn get_projection_type(&self) -> i32 {
        scene_camera(self).borrow().projection_type().cast_signed()
    }
}

fn scene_camera(c: &CameraRef) -> &std::cell::RefCell<::av_scene3d::camera::Camera> {
    &c.0
}

/// Scalar SSE operation with the x86 NaN rule: the first operand is the destination of the
/// `addss`/`subss`/`mulss`/`divss`; a NaN in the destination wins, otherwise the source's one (both
/// quieted), and the generated NaN is 0xffc00000. arm64 (and LLVM, which may swap operands) does not
/// guarantee this, and `UpdateCameraPosition` propagates NaNs of different signs (the vectors negated by
/// `xorps`) when the view direction is null or vertical.
#[inline]
fn sse(r: f32, a: f32, b: f32) -> f32 {
    if a.is_nan() {
        f32::from_bits(a.to_bits() | 0x0040_0000)
    } else if b.is_nan() {
        f32::from_bits(b.to_bits() | 0x0040_0000)
    } else if r.is_nan() {
        f32::from_bits(0xffc0_0000)
    } else {
        r
    }
}
#[inline]
fn xadd(a: f32, b: f32) -> f32 {
    sse(a + b, a, b)
}
#[inline]
fn xsub(a: f32, b: f32) -> f32 {
    sse(a - b, a, b)
}
#[inline]
fn xmul(a: f32, b: f32) -> f32 {
    sse(a * b, a, b)
}
#[inline]
fn xdiv(a: f32, b: f32) -> f32 {
    sse(a / b, a, b)
}

/// `sinf`, `cosf` and `__sincosf_stret` come from `framework::x86_libm`, which matches the x86 system libm bit for bit.
/// The arm64 libm's double-precision arithmetic differs by 1 ulp at some angles.
#[inline]
fn sinf_x86(x: f32) -> f32 {
    framework::x86_libm::sinf(x)
}
#[inline]
fn cosf_x86(x: f32) -> f32 {
    framework::x86_libm::cosf(x)
}

/// The squares `x*x`, `y*y` and `z*z` are summed as `z² + (a + b)`.
/// The `yx` flag selects whether the pair is `y² + x²` (for the direction) or `x² + y²` (for right and up scaled), to keep the rounding order.
#[inline]
fn len2(v: &[f32; 3], yx: bool) -> f32 {
    let (x, y, z) = (xmul(v[0], v[0]), xmul(v[1], v[1]), xmul(v[2], v[2]));
    xadd(z, if yx { xadd(y, x) } else { xadd(x, y) })
}

/// `-(z + (y + x))` of the products of a plane: `c_first` says whether the corner is the destination of
/// the multiply or the normal.
#[inline]
fn neg_dot(n: &[f32; 3], c: &[f32; 3], c_first: bool) -> f32 {
    let m = |i: usize| if c_first { xmul(c[i], n[i]) } else { xmul(n[i], c[i]) };
    -xadd(m(2), xadd(m(1), m(0)))
}

/// The four corners of a frustum face are (c+r+u, c+r-u, c-r-u, c-r+u).
fn frustum_face(c: [f32; 3], r: [f32; 3], u: [f32; 3]) -> [[f32; 3]; 4] {
    let cr: [f32; 3] = std::array::from_fn(|i| xadd(c[i], r[i]));
    let cl: [f32; 3] = std::array::from_fn(|i| xsub(c[i], r[i]));
    [
        std::array::from_fn(|i| xadd(cr[i], u[i])),
        std::array::from_fn(|i| xsub(cr[i], u[i])),
        std::array::from_fn(|i| xsub(cl[i], u[i])),
        std::array::from_fn(|i| xadd(cl[i], u[i])),
    ]
}

/// Normalizes `v` by `1/sqrt(z² + (y² + x²))`.
/// `x` is always `x * inv` and `z` always `inv * z`.
/// `y` is `y * inv` for the direction and `inv * y` for right and up, which keeps the operand order used there.
fn normalize(v: &mut [f32; 3], inv_y_first: bool) {
    let inv = xdiv(1.0, len2(v, true).sqrt());
    v[0] = xmul(v[0], inv);
    v[1] = if inv_y_first { xmul(inv, v[1]) } else { xmul(v[1], inv) };
    v[2] = xmul(inv, v[2]);
}

impl ViewUtilities {
    /// Recomputes the view state from the camera and its control: zoom, rotation, angles, view/viewport scales, the 8 corners of the view frustum, its box, planes and 2D edges.
    /// Without a render or a camera it only zeroes one internal field and clears `is_ready`.
    /// Known quirk kept: in perspective projection the far corners are not recomputed. The previous call's corners are scaled by far/near from the camera position instead.
    /// A zoom index outside 0..7 panics here.
    pub fn update_camera_position(&mut self, camera_control: &dyn ViewCameraControl) {
        let render = self.render.clone();
        self.update_camera_position_with(camera_control, move || {
            render?.get_camera().map(|c| view_camera_from_any(&c))
        });
    }

    fn update_camera_position_with(
        &mut self,
        cc: &dyn ViewCameraControl,
        camera: impl FnOnce() -> Option<Rc<dyn ViewCamera>>,
    ) {
        self.visible_area_cache_valid = 0;
        self.ground_positions_cache_valid = 0;
        self.is_ready = false;
        let Some(cam) = camera() else { return };
        let mut pos = [0f32; 3];
        cam.get_position(&mut pos);
        (self.camera_x, self.camera_y, self.camera_z) = (pos[0], pos[1], pos[2]);
        cam.get_look_at(&mut self.look_at);
        self.view_dir = [
            xsub(self.look_at[0], self.camera_x),
            xsub(self.look_at[1], self.camera_y),
            xsub(self.look_at[2], self.camera_z),
        ];

        // Takes zoom as a float and derives the integer index by rounding `zoom - 0.5` with a magic-constant trick.
        let zoom_f = cc.zoom().to_f32_lossy();
        self.zoom_float = zoom_f;
        let bits = xadd(xadd(-0.5, zoom_f), 12582912.0).to_bits().cast_signed();
        let lo = bits.wrapping_sub(0x4b40_0000);
        let hi = bits.wrapping_add(0xb4c0_0001u32.cast_signed());
        self.zoom = if hi.to_f32_lossy() == zoom_f { hi } else { lo };
        self.rotation = cc.rotation();

        let (mut w, mut h) = (0i32, 0i32);
        cc.get_viewport_size(&mut w, &mut h);
        self.viewport_width = w;
        self.viewport_height = h;
        self.viewport_width_f = w.to_f32_lossy();
        self.viewport_height_f = h.to_f32_lossy();
        self.viewport_depth = 1.0;
        cc.get_distances_to_clip_planes(&mut self.near_clip_distance, &mut self.far_clip_distance);
        cam.get_view_volume(
            &mut self.view_left,
            &mut self.view_right_limit,
            &mut self.view_bottom,
            &mut self.view_top,
            &mut self.view_near,
            &mut self.view_far,
        );

        let sx = xdiv(self.viewport_width_f, xsub(self.view_right_limit, self.view_left));
        self.view_to_viewport_scale_x = sx;
        let sy = xdiv(self.viewport_height_f, xsub(self.view_top, self.view_bottom));
        self.view_to_viewport_scale_y = sy;
        let sz = xdiv(1.0, xsub(self.view_far, self.view_near));
        self.view_to_viewport_scale_z = sz;
        self.viewport_to_view_scale_x = xdiv(1.0, sx);
        self.viewport_to_view_scale_y = xdiv(1.0, sy);
        self.viewport_to_view_scale_z = xdiv(1.0, sz);
        self.view_scale = cc.f140();
        self.meters_per_viewport_unit = cc.f13c();

        // Computes the view angles and their sines and cosines.
        let z = self.zoom.wrap::<usize>();
        let rot = xmul(self.rotation.to_f32_lossy(), HALF_PI);
        let yaw = xadd(f32::from_bits(K_Y_VIEW_ANGLE[z]), rot);
        let pitch = K_PITCH_VIEW_ANGLE[z];
        self.view_yaw = yaw;
        self.view_pitch = pitch;
        self.rotation_angle = rot;
        self.sin_yaw = sinf_x86(-yaw);
        self.cos_yaw = cosf_x86(yaw);
        self.sin_pitch = sinf_x86(pitch);
        self.cos_pitch = cosf_x86(pitch);

        // Normalizes the view direction, then sets right = dir × (0, 1, 0) and up = right × dir.
        normalize(&mut self.view_dir, false);
        let mut right = [0f32; 3];
        ::av_lib::geometry_utilities::GeometryUtilities::cross_product(&self.view_dir, &[0.0, 1.0, 0.0], &mut right);
        self.view_right = right;
        let mut up = [0f32; 3];
        ::av_lib::geometry_utilities::GeometryUtilities::cross_product(&self.view_right, &self.view_dir, &mut up);
        self.view_up = up;
        normalize(&mut self.view_right, true);
        normalize(&mut self.view_up, true);

        // Computes the offsets to the near and far planes along the view direction.
        let d = self.view_dir;
        let l = len2(&d, true);
        let (near, far) = if l > 0.0 {
            let s = l.sqrt();
            let kn = xdiv(self.view_near, s);
            let kf = xdiv(self.view_far, s);
            (d.map(|x| xmul(kn, x)), [xmul(d[0], kf), xmul(d[1], kf), xmul(kf, d[2])])
        } else {
            (d, d)
        };
        // Computes the half width and half height of the view volume.
        let mut r = self.view_right;
        let l = len2(&r, false);
        if l > 0.0 {
            let k = xdiv(xmul(xsub(self.view_right_limit, self.view_left), 0.5), l.sqrt());
            r = r.map(|x| xmul(x, k));
        }
        let mut u = self.view_up;
        let l = len2(&u, false);
        if l > 0.0 {
            let k = xdiv(xmul(xsub(self.view_top, self.view_bottom), 0.5), l.sqrt());
            u = u.map(|x| xmul(x, k));
        }

        let near_c = [xadd(near[0], self.camera_x), xadd(near[1], self.camera_y), xadd(near[2], self.camera_z)];
        let face = frustum_face(near_c, r, u);
        self.view_corners[..4].copy_from_slice(&face);
        if cam.get_projection_type() == 1 {
            let far_c = [xadd(far[0], self.camera_x), xadd(far[1], self.camera_y), xadd(far[2], self.camera_z)];
            let face = frustum_face(far_c, r, u);
            self.view_corners[4..].copy_from_slice(&face);
        } else {
            // Scales the previous far corners from the camera position by the far/near ratio.
            let k = xdiv(self.view_far, self.view_near);
            let p = [self.camera_x, self.camera_y, self.camera_z];
            for c in &mut self.view_corners[4..] {
                for i in 0..3 {
                    c[i] = xadd(xmul(xsub(c[i], p[i]), k), p[i]);
                }
            }
        }

        let corners = self.view_corners;
        ::av_lib::geometry_utilities::GeometryUtilities::get_bounding_box_of_vertices(
            &corners,
            8,
            &mut self.view_box_min,
            &mut self.view_box_max,
        );
        let (mut lo, mut hi) = (self.view_box_city_min, self.view_box_city_max);
        self.get_frustum_aabb_city_clipped(true, &mut lo, &mut hi);
        self.view_box_city_min = lo;
        self.view_box_city_max = hi;

        // Builds the side, top/bottom and near/far planes.
        let c = self.view_corners;
        let n1 = self.view_right;
        let m1 = n1.map(|x| -x);
        self.view_plane_right = [n1[0], n1[1], n1[2], neg_dot(&n1, &c[3], true)];
        self.view_plane_left = [m1[0], m1[1], m1[2], neg_dot(&m1, &c[0], false)];
        let n2 = self.view_up;
        let m2 = n2.map(|x| -x);
        self.view_plane_up = [n2[0], n2[1], n2[2], neg_dot(&n2, &c[2], true)];
        self.view_plane_down = [m2[0], m2[1], m2[2], neg_dot(&m2, &c[3], false)];
        let n3 = self.view_dir;
        let m3 = n3.map(|x| -x);
        self.view_plane_near = [n3[0], n3[1], n3[2], neg_dot(&n3, &c[3], true)];
        // The far plane's d uses +n3 rather than -n3 as the other planes do, so its sign comes out swapped.
        // This sign swap is kept deliberately to preserve existing behaviour.
        self.view_plane_far = [m3[0], m3[1], m3[2], neg_dot(&n3, &c[7], false)];
        self.view_side_plane_xzd = [
            n1[0],
            n1[2],
            self.view_plane_right[3],
            self.view_plane_left[0],
            self.view_plane_left[2],
            self.view_plane_left[3],
        ];
        self.view_zeroed_block = [0; 12];
        // Computes the 2D edges (point and direction) of the view frustum in the xz plane.
        self.view_edge1_origin = [c[3][0], c[3][2]];
        self.view_edge1_dir_x = xsub(c[7][0], c[3][0]);
        self.view_edge1_dir_z = xsub(c[7][2], c[3][2]);
        self.view_edge2_origin = [c[0][0], c[0][2]];
        self.view_edge2_dir_x = xsub(c[4][0], c[0][0]);
        self.view_edge2_dir_z = xsub(c[4][2], c[0][2]);
        self.is_ready = true;
    }
}

/// The `ViewUtilities` the 3D renderer keeps behind a `RefCell`. Port plumbing: a newtype only
/// so this crate can implement the av_iface face (orphan rule, E0117); it derefs to the `RefCell`.
pub struct ViewUtilitiesCell(pub std::cell::RefCell<ViewUtilities>);

impl ViewUtilitiesCell {
    /// `v` in a new cell (the `Rc` the renderer and `SL::spViewUtilities` share).
    pub fn new_rc(v: ViewUtilities) -> Rc<Self> {
        let cell = Rc::new(ViewUtilitiesCell(std::cell::RefCell::new(v)));
        THREAD_STATE.with(|tls| tls.cells.publish(&cell));
        cell
    }

    /// The cell behind a view-utilities interface handle, read from this crate's typed slot. None
    /// for view utilities this crate did not create (a test double).
    pub fn concrete(vu: &Rc<dyn av_iface::ViewUtilitiesInterface>) -> Option<Rc<ViewUtilitiesCell>> {
        THREAD_STATE.with(|tls| tls.cells.get(vu))
    }
}

/// This IID exists only in Avenue; it identifies the concrete `ViewUtilitiesCell` face. Unlike the
/// original game, `ViewUtilities` is not a COM class and the original's view-utilities smart
/// pointer is a `ViewUtilities*`; the port's slot holds the `dyn ViewUtilitiesInterface` face, and
/// this IID gives the owning crate its class back.
pub const IID_VIEW_UTILITIES_CELL: u32 = 0xffff_0d01;

impl framework::object::InterfaceId for ViewUtilitiesCell {
    const IID: u32 = IID_VIEW_UTILITIES_CELL;
}
framework::role_slot!(ViewUtilitiesCell);

impl framework::Object for ViewUtilitiesCell {
    // No interface lookup in the original (a plain class): the port's faces only.
    framework::interfaces! { ViewUtilitiesCell {
        struct ViewUtilitiesCell,
    } }
}

/// A bare `ViewUtilities` (what the tests put in the draw context).
impl av_iface::s3dlib::draw_context::DrawViewUtilities for ViewUtilities {
    fn f158(&self) -> f32 {
        self.meters_per_viewport_unit
    }
    fn f15c(&self) -> f32 {
        self.view_scale
    }
    fn is_point_in_view_frustum(&self, point: &[f32; 3]) -> bool {
        ViewUtilities::is_point_in_view_frustum(self, point)
    }
}

impl av_iface::s3dlib::draw_context::DrawViewUtilities for ViewUtilitiesCell {
    fn f158(&self) -> f32 {
        self.0.borrow().meters_per_viewport_unit
    }
    fn f15c(&self) -> f32 {
        self.0.borrow().view_scale
    }
    /// Answers for the render's own view utilities.
    fn is_point_in_view_frustum(&self, point: &[f32; 3]) -> bool {
        self.0.borrow().is_point_in_view_frustum(point)
    }
    fn view_utilities(&self) -> Option<&dyn av_iface::ViewUtilitiesInterface> {
        Some(self)
    }
}

impl std::ops::Deref for ViewUtilitiesCell {
    type Target = std::cell::RefCell<ViewUtilities>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// The av_iface face of the `ViewUtilities` the 3D renderer keeps (a `RefCell`): field reads and
/// the non-virtual methods the other crates call.
impl av_iface::ViewUtilitiesInterface for ViewUtilitiesCell {
    fn project_point_to_view_coordinates(&self, point: &mut [f32; 3]) {
        self.borrow().project_point_to_view_coordinates(point);
    }
    fn transform_bounding_box(&self, transform: &av_iface::Transform, bbox: &mut av_iface::BoundingBox) {
        ViewUtilities::transform_bounding_box(transform, bbox);
    }
    fn zoom(&self) -> i32 {
        self.borrow().zoom
    }
    fn rotation(&self) -> i32 {
        self.borrow().rotation
    }
    fn pitch(&self) -> f32 {
        self.borrow().view_pitch
    }
    fn yaw(&self) -> f32 {
        self.borrow().rotation_angle
    }
    fn view_size(&self) -> (i32, i32) {
        let v = self.borrow();
        (v.viewport_width, v.viewport_height)
    }
    fn eye(&self) -> [f32; 3] {
        let v = self.borrow();
        [v.camera_x, v.camera_y, v.camera_z]
    }
    fn look_at(&self) -> [f32; 3] {
        self.borrow().look_at
    }
    fn view_dir(&self) -> [f32; 3] {
        self.borrow().view_dir
    }
    fn right(&self) -> [f32; 3] {
        self.borrow().view_right
    }
    fn up(&self) -> [f32; 3] {
        self.borrow().view_up
    }
    fn view_scale(&self) -> f32 {
        self.borrow().view_scale
    }
    fn view_rect(&self) -> av_iface::GridRect<f32> {
        let v = self.borrow();
        av_iface::GridRect {
            x1: v.visible_terrain_metrics[4],
            y1: v.visible_terrain_metrics[5],
            x2: v.visible_terrain_max_x,
            y2: v.visible_terrain_max_z,
        }
    }
    framework::delegate! { to self.borrow();
        fn viewport_units_to_world_units(&self, units: f32) -> f32;
        fn is_point_in_view_frustum(&self, p: &[f32; 3]) -> bool;
    }
    /// Backed by `view_box_city_min` and `view_box_city_max`. This exists only in Avenue: for a
    /// port camera (Free / Orthographic) the box of its real frustum (`port_visible_region`), not
    /// the classic rotation's.
    fn view_frustum_box(&self) -> ([f32; 3], [f32; 3]) {
        let v = self.borrow();
        if let Some(r) = v.port_visible_region() {
            return v.port_region_box(r);
        }
        (
            [v.view_box_city_min.x, v.view_box_city_min.y, v.view_box_city_min.z],
            [v.view_box_city_max.x, v.view_box_city_max.y, v.view_box_city_max.z],
        )
    }
    /// Backed by `draw_box_city_min` and `draw_box_city_max`. This exists only in Avenue: for a
    /// port camera as [`Self::view_frustum_box`].
    fn draw_frustum_box(&self) -> ([f32; 3], [f32; 3]) {
        let v = self.borrow();
        if let Some(r) = v.port_visible_region() {
            return v.port_region_box(r);
        }
        (
            [v.draw_box_city_min.x, v.draw_box_city_min.y, v.draw_box_city_min.z],
            [v.draw_box_city_max.x, v.draw_box_city_max.y, v.draw_box_city_max.z],
        )
    }
    /// Backed by `view_edge1_dir_x`, `view_edge1_dir_z`, `view_edge2_dir_x` and `view_edge2_dir_z`.
    /// This exists only in Avenue: for a port camera the edges of its real frustum's region
    /// (`port_region_edges`).
    fn view_frustum_edges(&self) -> av_iface::FrustumEdges2D {
        let v = self.borrow();
        if let Some(r) = v.port_visible_region() {
            return ViewUtilities::port_region_edges(r);
        }
        av_iface::FrustumEdges2D {
            edge1_origin: v.view_edge1_origin,
            edge1_dir: [v.view_edge1_dir_x, v.view_edge1_dir_z],
            edge2_origin: v.view_edge2_origin,
            edge2_dir: [v.view_edge2_dir_x, v.view_edge2_dir_z],
            plane: v.view_plane_up,
        }
    }
    /// Backed by `draw_edge1_dir_x`, `draw_edge1_dir_z`, `draw_edge2_dir_x` and `draw_edge2_dir_z`.
    /// This exists only in Avenue: for a port camera as [`Self::view_frustum_edges`].
    fn draw_frustum_edges(&self) -> av_iface::FrustumEdges2D {
        let v = self.borrow();
        if let Some(r) = v.port_visible_region() {
            return ViewUtilities::port_region_edges(r);
        }
        av_iface::FrustumEdges2D {
            edge1_origin: v.draw_edge1_origin,
            edge1_dir: [v.draw_edge1_dir_x, v.draw_edge1_dir_z],
            edge2_origin: v.draw_edge2_origin,
            edge2_dir: [v.draw_edge2_dir_x, v.draw_edge2_dir_z],
            plane: v.draw_plane_up,
        }
    }
    fn visible_edges(&self) -> (i32, i32) {
        let (mut a, mut b) = (0, 0);
        self.borrow().get_visible_edges(&mut a, &mut b);
        (a, b)
    }
    fn is_bounding_box_in_view_frustum(&self, min: &[f32; 3], max: &[f32; 3]) -> bool {
        self.borrow().is_bounding_box_in_view_frustum(min, max)
    }
    fn viewport_position_to_ray(&self, x: i32, y: i32, origin: &mut [f32; 3], direction: &mut [f32; 3]) -> bool {
        self.borrow().viewport_position_to_ray(x, y, origin, direction)
    }
    fn visible_terrain_center(&self) -> [f32; 3] {
        let v = self.borrow();
        [v.visible_terrain_metrics[0], v.visible_terrain_metrics[1], v.visible_terrain_metrics[2]]
    }
    fn project_point_to_viewport_coordinates_2d(&self, point: &mut [f32; 3]) {
        self.borrow().project_point_to_viewport_coordinates_2d(point);
    }
}

#[cfg(test)]
mod marked_cell_frustum_tests {
    use ::av_ui::marked_cell_view::MarkedCellDrawContext;

    /// The draw context's view-utilities handle is the `Rc<ViewUtilitiesCell>` stored by the 3D render at init.
    /// Draw-cell culling asks it `is_point_in_view_frustum`, and the answer must come from the concrete `ViewUtilities`.
    /// A failed downcast here once panicked the demolish click.
    #[test]
    fn frustum_test_reads_the_render_view_utilities_cell() {
        use std::rc::Rc;
        let mut vu = crate::view_utilities::ViewUtilities::new();
        // A box around the origin: x/y/z in [-10, 10] after the identity rotation (cos 1, sin 0).
        vu.cos_yaw = 1.0;
        vu.sin_yaw = 0.0;
        vu.cos_pitch = 1.0;
        vu.sin_pitch = 0.0;
        (vu.view_left, vu.view_right_limit, vu.view_bottom, vu.view_top, vu.view_near, vu.view_far) =
            (-10.0, 10.0, -10.0, 10.0, -10.0, 10.0);
        let inside = [1.0, 2.0, 3.0];
        let outside = [50.0, 0.0, 0.0];
        let (want_in, want_out) = (vu.is_point_in_view_frustum(&inside), vu.is_point_in_view_frustum(&outside));
        assert!(want_in && !want_out);
        let dc = ::av_scene3d::draw_context::DrawContext::new();
        let cell = crate::view_utilities::ViewUtilitiesCell::new_rc(vu);
        *dc.view_utilities.borrow_mut() = Some(cell as Rc<dyn av_iface::s3dlib::draw_context::DrawViewUtilities>);
        let c = &dc;
        assert_eq!(MarkedCellDrawContext::is_point_in_view_frustum(&c, &inside), want_in);
        assert_eq!(MarkedCellDrawContext::is_point_in_view_frustum(&c, &outside), want_out);
    }
}

#[cfg(test)]
mod tests_free_camera;

#[cfg(test)]
mod tests_large_city;

#[cfg(test)]
mod tests_tile_frame;

#[cfg(test)]
mod tests_robustness {
    use super::*;

    #[test]
    fn camera_angles_clamp_out_of_range_zoom() {
        let vu = ViewUtilities::new();
        for zoom in [-5, i32::MIN, 8, 100, i32::MAX] {
            let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
            vu.get_camera_view_angles_for_rotation(1, zoom, &mut a, &mut b, &mut c);
            assert!(a.is_finite() && b.is_finite());
        }
        assert!(ViewUtilities::get_city_width_from_ortho_view(10.0, -1).is_finite());
        assert!(ViewUtilities::get_city_width_from_ortho_view(10.0, 99).is_finite());
    }

    /// A null slot gives no array; a live slot gives one more reference and leaves the slot's own count alone.
    #[test]
    fn res_mesh_of_clones_references_and_skips_null_slots() {
        use ::av_scene3d::res_model::{BoundingBox, VertexArray};
        use std::sync::Arc;
        let null = av_iface::ModelMesh {
            vertices: std::ptr::null_mut(),
            indices: std::ptr::null_mut(),
            primitives: std::ptr::null_mut(),
        };
        let m = res_mesh_of(&null);
        assert!(m.vertices.is_none() && m.indices.is_none() && m.prims.is_none());

        let va = Arc::new(VertexArray { format: 2, stride: 20, count: 0, data: Vec::new(), bbox: BoundingBox::EMPTY });
        let raw = Arc::into_raw(Arc::clone(&va)).cast_mut().cast::<std::ffi::c_void>();
        assert_eq!(Arc::strong_count(&va), 2);
        let slot =
            av_iface::ModelMesh { vertices: raw, indices: std::ptr::null_mut(), primitives: std::ptr::null_mut() };
        let got = res_mesh_of(&slot);
        assert!(Arc::ptr_eq(got.vertices.as_ref().expect("vertices"), &va));
        assert_eq!(Arc::strong_count(&va), 3);
        drop(got);
        assert_eq!(Arc::strong_count(&va), 2);
        // SAFETY: `raw` came from `Arc::into_raw` above and its count is released exactly once here.
        drop(unsafe { Arc::from_raw(raw.cast::<VertexArray>().cast_const()) });
        assert_eq!(Arc::strong_count(&va), 1);
    }

    /// The compile-time guarantee the pick context relies on: the plain ray is `Send + Sync`.
    #[test]
    fn pick_ray_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<PickRay>();
    }

    #[test]
    fn pick_ray_round_trips_through_the_pick_context() {
        let mut c = av_iface::PickContext::from_ray([1.0, 2.0, 3.0], [0.0, 0.0, 1.0], 9.0);
        let seen = with_pick_ray(&mut c, |r| {
            let seen = (r.origin, r.best_distance);
            r.best_distance = 4.0;
            seen
        });
        assert_eq!(seen, ([1.0, 2.0, 3.0], 9.0));
        assert_eq!(c.dist, 4.0);
    }

    #[test]
    fn mesh_pick_without_primitive_array_is_a_miss() {
        let mut ctx = PickRay { origin: [0.0; 3], dir: [0.0, 0.0, 1.0], best_distance: f32::MAX };
        let mesh = ::av_scene3d::res_model::ModelMesh { vertices: None, indices: None, prims: None };
        let xf = av_iface::Transform::default();
        assert!(!ViewUtilities::mesh_pick(&mut ctx, &mesh, &xf));
    }
}
