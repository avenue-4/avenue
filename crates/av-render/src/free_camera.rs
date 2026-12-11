//! Free 3D camera (Phase 2B-2), the engine core that the `SC4-ModernCamera` mod builds on.
//! This module is extra to the game: `CameraMode::Classic` (the default) never reaches it and keeps the orthographic camera unchanged, bit for bit.
//! The free camera orbits a ground target: `eye = target + distance * (cos(pitch) cos(yaw), sin(pitch), cos(pitch) sin(yaw))`, using the same yaw/pitch convention as the classic camera's rotation and zoom offsets. A classic rotation `r` is the yaw `-pi/8 + pi/2 + r * pi/2`, and a classic zoom `z` is the pitch from [`classic_pitch`].
//! Matrices are row-major with column vectors (`clip = P * V * p`) in OpenGL clip space (NDC depth -1..1). The math runs in f64 and stores f32.
//! Covers what the mod's controls need: pan in the yaw plane ([`FreeCameraState::pan`]), continuous yaw / pitch orbit ([`FreeCameraState::orbit`]), smooth zoom ([`FreeCameraState::zoom_by`]), field of view ([`FreeCameraLens`]), bookmarks ([`FreeCameraState::animate_to`], interpolated on the host at display rate) and the nearest classic `(zoom, rotation)` bucket with hysteresis for the instant switch back to Classic.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::camera_control::{K_PITCH_VIEW_ANGLE, K_VIEWPORT_CELL_PIXEL_WIDTH};

/// Smallest and largest free-camera vertical field of view, in degrees.
pub const FOV_MIN_DEG: f32 = 15.0;
/// See [`FOV_MIN_DEG`].
pub const FOV_MAX_DEG: f32 = 75.0;
/// Target coordinates are clamped to ±100000 (the view-target position bound).
pub const TARGET_LIMIT: f32 = 100_000.0;
/// Classic yaw of rotation 0: -pi/8 plus pi/2.
pub const CLASSIC_YAW_ROTATION_0: f32 = -0.392_699_1 + std::f32::consts::FRAC_PI_2;

/// Which camera drives the view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraMode {
    /// The original orthographic camera, untouched.
    #[default]
    Classic,
    /// The port-only perspective free camera.
    Free,
    /// This exists only in Avenue: the orthographic projection with free yaw (360°), free pitch, a
    /// smooth zoom multiplier inside each classic zoom stage and an optional target clamp
    /// ([`OrthoCameraState`]), as the `SC4-ModernCamera` mod drives it.
    Orthographic,
}

/// Lowest pitch of [`CameraMode::Orthographic`] in radians (15 degrees).
pub const ORTHO_PITCH_MIN: f32 = 0.261;
/// Highest pitch of [`CameraMode::Orthographic`] in radians (85 degrees).
pub const ORTHO_PITCH_MAX: f32 = 1.483;
/// Smallest smooth zoom multiplier inside a stage (`< 1` shows more ground).
pub const ORTHO_ZOOM_MULT_MIN: f32 = 0.5;
/// Largest smooth zoom multiplier inside a stage.
pub const ORTHO_ZOOM_MULT_MAX: f32 = 2.0;

/// The pose of [`CameraMode::Orthographic`]. Angles in radians with the free camera's convention
/// (`yaw` around +y, wrapped to [0, 2pi); `pitch` above the horizon).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrthoCameraPose {
    /// The point the view looks at, in world meters.
    pub target: [f32; 3],
    /// Yaw in radians.
    pub yaw: f32,
    /// Pitch in radians, clamped to [`ORTHO_PITCH_MIN`]..=[`ORTHO_PITCH_MAX`].
    pub pitch: f32,
    /// The classic zoom stage, 1 (farthest) to 5 (closest) like the mod API's `CameraPose`; `None`
    /// keeps the control's zoom in force.
    pub zoom_stage: Option<u8>,
    /// Smooth zoom inside the stage (`1.0` = the stage's own scale; larger magnifies), clamped to
    /// [`ORTHO_ZOOM_MULT_MIN`]..=[`ORTHO_ZOOM_MULT_MAX`].
    pub zoom_mult: f32,
}

impl Default for OrthoCameraPose {
    fn default() -> Self {
        Self {
            target: [0.0; 3],
            yaw: CLASSIC_YAW_ROTATION_0,
            pitch: K_PITCH_VIEW_ANGLE[2],
            zoom_stage: None,
            zoom_mult: 1.0,
        }
    }
}

/// The orthographic free camera: pose and the optional target clamp `[min_x, min_z, max_x, max_z]`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OrthoCameraState {
    pose: OrthoCameraPose,
    target_bounds: Option<[f32; 4]>,
}

/// Classic meters per pixel at zoom index `z` (0 = farthest): the orthographic city width at zoom `z` divided by the cell pixel width at `z` times the custom magnification.
pub fn classic_meters_per_pixel(zoom: i32, custom_magnification: f32) -> f32 {
    #[allow(clippy::cast_sign_loss)]
    let z = zoom.clamp(0, 4) as usize;
    #[allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
    let w = crate::view_utilities::ViewUtilities::get_city_width_from_ortho_view(16.0, z as i32);
    #[allow(clippy::cast_precision_loss)]
    let px = K_VIEWPORT_CELL_PIXEL_WIDTH[z] as f32 * custom_magnification;
    w / px
}

/// Half of the right angle between two 3D rotations, in radians.
const QUADRANT_HALF: f64 = std::f64::consts::FRAC_PI_4;
/// Where a 3D rotation's authored view sits inside its valid arc: each rotation `r` is drawn
/// 22.5 degrees past the face normal of its first facade, so its two facades (A and B) are both
/// camera-facing exactly for the yaws `[classic_yaw(r) - 22.5, classic_yaw(r) + 67.5]` degrees.
const FACE_ARC_CENTER_OFFSET: f64 = std::f64::consts::FRAC_PI_8;

/// The world yaws (radians) of the outward normals of the two facades the 3D mesh of rotation `r` models.
/// A facade is camera-facing while the view yaw is within 90 degrees of its normal, so the mesh is complete exactly between the two normals.
pub fn rotation_facade_normals(rotation: i32) -> [f32; 2] {
    let first = f64::from(classic_yaw(rotation)) - FACE_ARC_CENTER_OFFSET;
    [to_f32(wrap_tau(first)), to_f32(wrap_tau(first + FRAC_PI_2))]
}

/// The classic rotation (0..=3) whose 3D mesh holds both camera-facing facades at `yaw`.
/// The rotation changes exactly at a facade normal (not at the nearest classic yaw), so the
/// visible facade set is never missing one.
pub fn rotation_of_yaw(yaw: f32) -> i32 {
    let arc_center = f64::from(CLASSIC_YAW_ROTATION_0) + FACE_ARC_CENTER_OFFSET;
    let steps = (wrap_tau(f64::from(yaw) - arc_center) / FRAC_PI_2).round();
    #[allow(clippy::cast_possible_truncation)]
    let r = steps as i32;
    r.rem_euclid(4)
}

/// The largest yaw deadzone the rotation rule honours (degrees): a bigger one would keep a mesh
/// that misses a camera-facing facade of up to `sin(deadzone)` of its width.
pub const ROTATION_DEADZONE_MAX_DEG: f32 = 5.0;

/// The classic rotation (0..=3) of a yaw with hysteresis against the committed `current` one:
/// `current` holds while the yaw is within 45 degrees plus `deadzone_deg` (at most
/// [`ROTATION_DEADZONE_MAX_DEG`]) of the centre of its facade arc, so an orbit hovering at a facade
/// normal does not flip the rotation (and swap every model) each frame; past that it is
/// [`rotation_of_yaw`]. The same rule as the free camera's bucket
/// (`FreeCameraState::nearest_zoom_and_rotation_bucket`).
pub fn rotation_of_yaw_with_hysteresis(yaw: f32, current: i32, deadzone_deg: f32) -> i32 {
    let cr = current.rem_euclid(4);
    let keep = QUADRANT_HALF + f64::from(deadzone_deg.clamp(0.0, ROTATION_DEADZONE_MAX_DEG)).to_radians();
    let center = f64::from(classic_yaw(cr)) + FACE_ARC_CENTER_OFFSET;
    if wrap_pi(f64::from(yaw) - center).abs() <= keep { cr } else { rotation_of_yaw(yaw) }
}

impl OrthoCameraState {
    /// The default pose, no target clamp.
    pub fn new() -> Self {
        Self::default()
    }
    /// The current pose.
    pub fn pose(&self) -> OrthoCameraPose {
        self.pose
    }
    /// The target clamp.
    pub fn target_bounds(&self) -> Option<[f32; 4]> {
        self.target_bounds
    }

    /// The classic zoom index (0..=4) of the pose's stage, or `fallback` without one.
    pub fn zoom_index(&self, fallback: i32) -> i32 {
        self.pose.zoom_stage.map_or(fallback, |s| i32::from(s.clamp(1, 5)) - 1)
    }

    /// `target` pulled inside the bounds (and the free camera's ±[`TARGET_LIMIT`]).
    pub fn clamp_target(&self, target: [f32; 3]) -> [f32; 3] {
        let mut t = target.map(|v| v.clamp(-TARGET_LIMIT, TARGET_LIMIT));
        if let Some([x0, z0, x1, z1]) = self.target_bounds {
            t[0] = t[0].clamp(x0, x1);
            t[2] = t[2].clamp(z0, z1);
        }
        t
    }

    /// `pose` clamped (yaw wrapped, pitch and multiplier into their ranges, stage into 1..=5, the
    /// target into the bounds); `None` on NaN/Inf.
    pub fn clamp_pose(&self, pose: OrthoCameraPose) -> Option<OrthoCameraPose> {
        let finite = pose.target.iter().chain(&[pose.yaw, pose.pitch, pose.zoom_mult]).all(|v| v.is_finite());
        if !finite {
            return None;
        }
        Some(OrthoCameraPose {
            target: self.clamp_target(pose.target),
            yaw: to_f32(wrap_tau(f64::from(pose.yaw))),
            pitch: pose.pitch.clamp(ORTHO_PITCH_MIN, ORTHO_PITCH_MAX),
            zoom_stage: pose.zoom_stage.map(|s| s.clamp(1, 5)),
            zoom_mult: pose.zoom_mult.clamp(ORTHO_ZOOM_MULT_MIN, ORTHO_ZOOM_MULT_MAX),
        })
    }

    /// Sets the pose (clamped). False and nothing changed on NaN/Inf.
    pub fn set_pose(&mut self, pose: OrthoCameraPose) -> bool {
        match self.clamp_pose(pose) {
            Some(p) => {
                self.pose = p;
                true
            }
            None => false,
        }
    }

    /// Sets the target clamp `[min_x, min_z, max_x, max_z]` and re-clamps the target. False and
    /// nothing changed on NaN/Inf or a minimum above its maximum.
    pub fn set_target_bounds(&mut self, bounds: Option<[f32; 4]>) -> bool {
        if let Some(b) = bounds
            && (!b.iter().all(|v| v.is_finite()) || b[0] > b[2] || b[1] > b[3])
        {
            return false;
        }
        self.target_bounds = bounds;
        self.pose.target = self.clamp_target(self.pose.target);
        true
    }

    /// Adds `d_yaw` and `d_pitch` (radians). False on NaN/Inf.
    pub fn orbit(&mut self, d_yaw: f32, d_pitch: f32) -> bool {
        self.set_pose(OrthoCameraPose { yaw: self.pose.yaw + d_yaw, pitch: self.pose.pitch + d_pitch, ..self.pose })
    }

    /// Smooth zoom: the visible ground scales by `factor` (`< 1` zooms in). Past the multiplier's
    /// range the stage steps (keeping the on-screen scale continuous: the multiplier is rescaled by
    /// the two stages' classic meters per pixel) until the range holds or the stage runs out; then
    /// the multiplier is clamped. `zoom` is the control's zoom index for a pose without a stage.
    /// False on NaN/Inf or a non-positive factor.
    pub fn zoom_by(&mut self, factor: f32, zoom: i32, custom_magnification: f32) -> bool {
        if !(factor.is_finite() && factor > 0.0) {
            return false;
        }
        let mut z = self.zoom_index(zoom.clamp(0, 4));
        let mut mult = f64::from(self.pose.zoom_mult) / f64::from(factor);
        let mpp = |z: i32| f64::from(classic_meters_per_pixel(z, custom_magnification));
        while mult > f64::from(ORTHO_ZOOM_MULT_MAX) && z < 4 {
            mult *= mpp(z + 1) / mpp(z);
            z += 1;
        }
        while mult < f64::from(ORTHO_ZOOM_MULT_MIN) && z > 0 {
            mult *= mpp(z - 1) / mpp(z);
            z -= 1;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let stage = Some((z + 1) as u8);
        self.set_pose(OrthoCameraPose { zoom_stage: stage, zoom_mult: to_f32(mult), ..self.pose })
    }

    /// The effective meters per pixel: the stage's classic value over the multiplier.
    pub fn meters_per_pixel(&self, zoom: i32, custom_magnification: f32) -> f32 {
        classic_meters_per_pixel(self.zoom_index(zoom), custom_magnification) / self.pose.zoom_mult
    }

    /// Effective pixels per meter: the classic pixels-per-meter value (`px * magnification / width`) times the custom multiplier, so a multiplier of 1 reproduces the classic value exactly.
    pub fn pixels_per_meter(&self, zoom: i32, custom_magnification: f32) -> f32 {
        let z = self.zoom_index(zoom).clamp(0, 4);
        #[allow(clippy::cast_sign_loss)]
        let zi = z as usize;
        #[allow(clippy::cast_precision_loss)]
        let px = K_VIEWPORT_CELL_PIXEL_WIDTH[zi] as f32 * custom_magnification;
        let w = crate::view_utilities::ViewUtilities::get_city_width_from_ortho_view(16.0, z);
        px / w * self.pose.zoom_mult
    }
}

/// Orbit pose. Angles in radians: `yaw` around +y (wrapped to [0, 2pi)), `pitch` above the
/// horizon, `roll` around the view direction (wrapped to [-pi, pi]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeCameraPose {
    /// Point the camera orbits and looks at (world meters).
    pub target: [f32; 3],
    /// Eye distance from the target (meters).
    pub distance: f32,
    /// Yaw in radians.
    pub yaw: f32,
    /// Pitch in radians.
    pub pitch: f32,
    /// Roll in radians.
    pub roll: f32,
}

impl Default for FreeCameraPose {
    fn default() -> Self {
        Self { target: [0.0; 3], distance: 400.0, yaw: CLASSIC_YAW_ROTATION_0, pitch: K_PITCH_VIEW_ANGLE[2], roll: 0.0 }
    }
}

impl FreeCameraPose {
    fn is_finite(&self) -> bool {
        self.target.iter().chain(&[self.distance, self.yaw, self.pitch, self.roll]).all(|v| v.is_finite())
    }
}

/// Perspective lens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeCameraLens {
    /// Vertical field of view in degrees, clamped to [`FOV_MIN_DEG`]..=[`FOV_MAX_DEG`].
    pub fov_y_deg: f32,
    /// Near plane (meters), > 0.
    pub near: f32,
    /// Far plane (meters), > near.
    pub far: f32,
}

impl Default for FreeCameraLens {
    fn default() -> Self {
        Self { fov_y_deg: 45.0, near: 1.0, far: 16384.0 }
    }
}

/// Pose limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeCameraLimits {
    /// Lowest pitch in degrees.
    pub pitch_min_deg: f32,
    /// Highest pitch in degrees.
    pub pitch_max_deg: f32,
    /// Closest distance (meters).
    pub dist_min: f32,
    /// Farthest distance (meters).
    pub dist_max: f32,
}

impl Default for FreeCameraLimits {
    fn default() -> Self {
        Self { pitch_min_deg: 15.0, pitch_max_deg: 80.0, dist_min: 20.0, dist_max: 2400.0 }
    }
}

/// Deadzones that keep the classic bucket while orbiting near a boundary: the rotation only changes
/// once the yaw is past the facade normal (the 45-degree midpoint of the rotation's facade arc) by
/// `yaw_deg` (at most [`ROTATION_DEADZONE_MAX_DEG`] is honoured), or the distance past the geometric
/// midpoint between two zoom distances by the fraction `distance_frac`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeCameraHysteresis {
    /// Yaw deadzone in degrees (0..45; the rotation rule honours up to [`ROTATION_DEADZONE_MAX_DEG`]).
    pub yaw_deg: f32,
    /// Distance deadzone as a fraction (0..1).
    pub distance_frac: f32,
}

impl Default for FreeCameraHysteresis {
    fn default() -> Self {
        Self { yaw_deg: 4.0, distance_frac: 0.15 }
    }
}

/// Easing of [`FreeCameraAnimation`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FreeCameraEase {
    /// Constant speed.
    Linear,
    /// Cubic ease-in-out.
    #[default]
    CubicInOut,
}

impl FreeCameraEase {
    /// The eased fraction of `t` in [0, 1].
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::CubicInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    let u = -2.0 * t + 2.0;
                    1.0 - u * u * u * 0.5
                }
            }
        }
    }
}

/// `AnimateTo { pose, seconds, ease }`: interpolated on the host by [`FreeCameraState::tick`] (no
/// per-frame call from the controller); yaw and roll take the shortest arc, distance is interpolated
/// in log space so zooming feels uniform, and the last sample is exactly `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeCameraAnimation {
    /// Pose when the animation started.
    pub from: FreeCameraPose,
    /// Destination pose (already clamped).
    pub to: FreeCameraPose,
    /// Duration in seconds (> 0).
    pub seconds: f32,
    /// Seconds elapsed.
    pub elapsed: f32,
    /// Easing.
    pub ease: FreeCameraEase,
}

impl FreeCameraAnimation {
    /// True once `elapsed >= seconds`.
    pub fn is_finished(&self) -> bool {
        self.elapsed >= self.seconds
    }

    /// The pose at the current `elapsed`.
    pub fn sample(&self) -> FreeCameraPose {
        if self.is_finished() {
            return self.to;
        }
        let k = f64::from(self.ease.apply(self.elapsed / self.seconds));
        let (a, b) = (&self.from, &self.to);
        let lerp = |x: f32, y: f32| f64::from(x) + (f64::from(y) - f64::from(x)) * k;
        let arc = |x: f32, y: f32| f64::from(x) + wrap_pi(f64::from(y) - f64::from(x)) * k;
        let dist = (f64::from(a.distance).ln() + (f64::from(b.distance).ln() - f64::from(a.distance).ln()) * k).exp();
        FreeCameraPose {
            target: [0, 1, 2].map(|i| to_f32(lerp(a.target[i], b.target[i]))),
            distance: to_f32(dist),
            yaw: to_f32(wrap_tau(arc(a.yaw, b.yaw))),
            pitch: to_f32(lerp(a.pitch, b.pitch)),
            roll: to_f32(wrap_pi(arc(a.roll, b.roll))),
        }
    }
}

/// Orthonormal camera basis in world space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FreeCameraBasis {
    /// Eye position.
    pub eye: [f32; 3],
    /// Unit right vector (screen +x).
    pub right: [f32; 3],
    /// Unit up vector (screen +y).
    pub up: [f32; 3],
    /// Unit view direction (from the eye toward the target).
    pub forward: [f32; 3],
}

/// Six normalized planes `(a, b, c, d)` (inside where `a x + b y + c z + d >= 0`), Gribb-Hartmann from `P * V`: left, right, bottom, top, near, far.
/// Replaces the classic two-edge bounding-box test while the free camera is active.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FreeFrustum {
    /// The planes in the order left, right, bottom, top, near, far.
    pub planes: [[f32; 4]; 6],
    /// The camera basis the frustum was built for.
    pub basis: FreeCameraBasis,
}

impl FreeFrustum {
    /// The planes of a row-major `view_proj`.
    pub fn from_view_proj(m: &[f32; 16], basis: FreeCameraBasis) -> Self {
        let m = m.map(f64::from);
        let row = |r: usize| [m[4 * r], m[4 * r + 1], m[4 * r + 2], m[4 * r + 3]];
        let (r0, r1, r2, r3) = (row(0), row(1), row(2), row(3));
        let comb = |a: [f64; 4], b: [f64; 4], s: f64| [0, 1, 2, 3].map(|i| a[i] + s * b[i]);
        let raw = [
            comb(r3, r0, 1.0),
            comb(r3, r0, -1.0),
            comb(r3, r1, 1.0),
            comb(r3, r1, -1.0),
            comb(r3, r2, 1.0),
            comb(r3, r2, -1.0),
        ];
        let planes = raw.map(|p| {
            let n = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            if n > 0.0 { p.map(|v| to_f32(v / n)) } else { [0.0; 4] }
        });
        Self { planes, basis }
    }

    /// True when the box `min..max` is inside or crosses the frustum (conservative: a box outside
    /// near a frustum corner can pass, never the opposite).
    pub fn aabb_in_frustum(&self, min: &[f32; 3], max: &[f32; 3]) -> bool {
        self.planes.iter().all(|p| {
            let v = [0, 1, 2].map(|i| f64::from(if p[i] >= 0.0 { max[i] } else { min[i] }));
            f64::from(p[0]) * v[0] + f64::from(p[1]) * v[1] + f64::from(p[2]) * v[2] + f64::from(p[3]) >= 0.0
        })
    }

    /// True when the point is inside every plane.
    pub fn contains_point(&self, q: &[f32; 3]) -> bool {
        self.planes.iter().all(|p| {
            f64::from(p[0]) * f64::from(q[0])
                + f64::from(p[1]) * f64::from(q[1])
                + f64::from(p[2]) * f64::from(q[2])
                + f64::from(p[3])
                >= 0.0
        })
    }
}

/// The free camera: pose, lens, limits, classic bucket and the running animation.
#[derive(Clone, Debug, PartialEq)]
pub struct FreeCameraState {
    pose: FreeCameraPose,
    lens: FreeCameraLens,
    limits: FreeCameraLimits,
    hysteresis: FreeCameraHysteresis,
    aspect: f32,
    zoom_distances: [f32; 5],
    bucket: (i32, i32),
    animation: Option<FreeCameraAnimation>,
    telephoto: bool,
    ground_clearance_m: f32,
    world_extent: Option<[f32; 4]>,
}

impl Default for FreeCameraState {
    fn default() -> Self {
        let lens = FreeCameraLens::default();
        Self {
            pose: FreeCameraPose::default(),
            lens,
            limits: FreeCameraLimits::default(),
            hysteresis: FreeCameraHysteresis::default(),
            aspect: 800.0 / 600.0,
            zoom_distances: classic_zoom_distances(600.0, lens.fov_y_deg),
            bucket: (2, 0),
            animation: None,
            telephoto: true,
            ground_clearance_m: DEFAULT_GROUND_CLEARANCE_M,
            world_extent: None,
        }
    }
}

/// The default [`FreeCameraState::ground_clearance`]: the eye stays this far above the terrain (meters).
pub const DEFAULT_GROUND_CLEARANCE_M: f32 = 5.0;

/// The altitude range, metres, every city of a region lies in, with room above for the tallest building: the
/// height of the world box a [world extent](FreeCameraState::set_world_extent) spans.
pub const WORLD_EXTENT_HEIGHTS_M: [f32; 2] = [-512.0, 4096.0];
/// The room, metres, kept between the world box of a world extent and a clip plane.
pub const WORLD_EXTENT_MARGIN_M: f32 = 256.0;

/// The 8 corners of the world box over `extent` (`[x0, z0, x1, z1]`, metres) and [`WORLD_EXTENT_HEIGHTS_M`].
#[must_use]
pub fn world_extent_corners(extent: [f32; 4]) -> [[f32; 3]; 8] {
    let [x0, z0, x1, z1] = extent;
    let [y0, y1] = WORLD_EXTENT_HEIGHTS_M;
    std::array::from_fn(|i| {
        [if i & 1 == 0 { x0 } else { x1 }, if i & 2 == 0 { y0 } else { y1 }, if i & 4 == 0 { z0 } else { z1 }]
    })
}
/// Field of view the telephoto curve narrows to at low pitch (degrees).
pub const TELEPHOTO_FOV_DEG: f32 = 22.0;
/// Pitch (degrees) at and below which the telephoto curve is fully narrowed.
pub const TELEPHOTO_PITCH_LOW_DEG: f32 = 20.0;
/// Pitch (degrees) at and above which the lens is used as set.
pub const TELEPHOTO_PITCH_HIGH_DEG: f32 = 50.0;

/// The pitch-adaptive telephoto field of view: the lens's `base_fov_deg` at 50 degrees of pitch and
/// above, narrowing smoothly (smoothstep over 20..50 degrees) to 22 degrees at low pitch, where the
/// perspective keystone of the game's 2.5D building impostors would show. Never wider than `base_fov_deg`.
/// Pair it with [`FreeCameraState::eye_distance`], which keeps the framing.
pub fn effective_fov_deg(base_fov_deg: f32, pitch_deg: f32) -> f32 {
    let t =
        ((pitch_deg - TELEPHOTO_PITCH_LOW_DEG) / (TELEPHOTO_PITCH_HIGH_DEG - TELEPHOTO_PITCH_LOW_DEG)).clamp(0.0, 1.0);
    let smooth = t * t * (3.0 - 2.0 * t);
    let narrow = TELEPHOTO_FOV_DEG + (base_fov_deg - TELEPHOTO_FOV_DEG) * smooth;
    narrow.min(base_fov_deg)
}

/// Free-camera distance at which each classic zoom shows the same ground height as the orthographic view: `viewport_h * meters_per_pixel / (2 tan(fov / 2))`.
/// Meters per pixel is the orthographic city width at zoom `z` divided by the cell pixel width at `z`.
pub fn classic_zoom_distances(viewport_h: f32, fov_y_deg: f32) -> [f32; 5] {
    let t = 2.0 * (f64::from(fov_y_deg).to_radians() * 0.5).tan();
    let mut out = [0.0f32; 5];
    for (z, d) in out.iter_mut().enumerate() {
        #[allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
        let w = crate::view_utilities::ViewUtilities::get_city_width_from_ortho_view(16.0, z as i32);
        let mpp = f64::from(w) / f64::from(K_VIEWPORT_CELL_PIXEL_WIDTH[z]);
        *d = to_f32(f64::from(viewport_h.max(1.0)) * mpp / t);
    }
    out
}

/// The classic yaw of rotation `r` (see the module doc).
pub fn classic_yaw(rotation: i32) -> f32 {
    to_f32(wrap_tau(f64::from(CLASSIC_YAW_ROTATION_0) + f64::from(rotation.rem_euclid(4)) * FRAC_PI_2))
}

/// The classic pitch for zoom `z`.
pub fn classic_pitch(zoom: i32) -> f32 {
    #[allow(clippy::cast_sign_loss)]
    K_PITCH_VIEW_ANGLE[zoom.clamp(0, 4) as usize]
}

#[allow(clippy::cast_possible_truncation)]
fn to_f32(v: f64) -> f32 {
    v as f32
}

fn wrap_tau(a: f64) -> f64 {
    let r = a.rem_euclid(TAU);
    if r >= TAU { 0.0 } else { r }
}

fn wrap_pi(a: f64) -> f64 {
    let r = wrap_tau(a + PI) - PI;
    if r < -PI { r + TAU } else { r }
}

pub(crate) fn mul4(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut o = [0.0; 16];
    for r in 0..4 {
        for c in 0..4 {
            o[4 * r + c] = (0..4).map(|k| a[4 * r + k] * b[4 * k + c]).sum();
        }
    }
    o
}

/// General 4x4 inverse (cofactors); `None` when singular.
pub(crate) fn invert4(m: &[f64; 16]) -> Option<[f64; 16]> {
    let mut inv = [0.0f64; 16];
    inv[0] =
        m[5] * m[10] * m[15] - m[5] * m[11] * m[14] - m[9] * m[6] * m[15] + m[9] * m[7] * m[14] + m[13] * m[6] * m[11]
            - m[13] * m[7] * m[10];
    inv[4] =
        -m[4] * m[10] * m[15] + m[4] * m[11] * m[14] + m[8] * m[6] * m[15] - m[8] * m[7] * m[14] - m[12] * m[6] * m[11]
            + m[12] * m[7] * m[10];
    inv[8] =
        m[4] * m[9] * m[15] - m[4] * m[11] * m[13] - m[8] * m[5] * m[15] + m[8] * m[7] * m[13] + m[12] * m[5] * m[11]
            - m[12] * m[7] * m[9];
    inv[12] =
        -m[4] * m[9] * m[14] + m[4] * m[10] * m[13] + m[8] * m[5] * m[14] - m[8] * m[6] * m[13] - m[12] * m[5] * m[10]
            + m[12] * m[6] * m[9];
    inv[1] =
        -m[1] * m[10] * m[15] + m[1] * m[11] * m[14] + m[9] * m[2] * m[15] - m[9] * m[3] * m[14] - m[13] * m[2] * m[11]
            + m[13] * m[3] * m[10];
    inv[5] =
        m[0] * m[10] * m[15] - m[0] * m[11] * m[14] - m[8] * m[2] * m[15] + m[8] * m[3] * m[14] + m[12] * m[2] * m[11]
            - m[12] * m[3] * m[10];
    inv[9] =
        -m[0] * m[9] * m[15] + m[0] * m[11] * m[13] + m[8] * m[1] * m[15] - m[8] * m[3] * m[13] - m[12] * m[1] * m[11]
            + m[12] * m[3] * m[9];
    inv[13] =
        m[0] * m[9] * m[14] - m[0] * m[10] * m[13] - m[8] * m[1] * m[14] + m[8] * m[2] * m[13] + m[12] * m[1] * m[10]
            - m[12] * m[2] * m[9];
    inv[2] =
        m[1] * m[6] * m[15] - m[1] * m[7] * m[14] - m[5] * m[2] * m[15] + m[5] * m[3] * m[14] + m[13] * m[2] * m[7]
            - m[13] * m[3] * m[6];
    inv[6] =
        -m[0] * m[6] * m[15] + m[0] * m[7] * m[14] + m[4] * m[2] * m[15] - m[4] * m[3] * m[14] - m[12] * m[2] * m[7]
            + m[12] * m[3] * m[6];
    inv[10] =
        m[0] * m[5] * m[15] - m[0] * m[7] * m[13] - m[4] * m[1] * m[15] + m[4] * m[3] * m[13] + m[12] * m[1] * m[7]
            - m[12] * m[3] * m[5];
    inv[14] =
        -m[0] * m[5] * m[14] + m[0] * m[6] * m[13] + m[4] * m[1] * m[14] - m[4] * m[2] * m[13] - m[12] * m[1] * m[6]
            + m[12] * m[2] * m[5];
    inv[3] =
        -m[1] * m[6] * m[11] + m[1] * m[7] * m[10] + m[5] * m[2] * m[11] - m[5] * m[3] * m[10] - m[9] * m[2] * m[7]
            + m[9] * m[3] * m[6];
    inv[7] = m[0] * m[6] * m[11] - m[0] * m[7] * m[10] - m[4] * m[2] * m[11] + m[4] * m[3] * m[10] + m[8] * m[2] * m[7]
        - m[8] * m[3] * m[6];
    inv[11] = -m[0] * m[5] * m[11] + m[0] * m[7] * m[9] + m[4] * m[1] * m[11] - m[4] * m[3] * m[9] - m[8] * m[1] * m[7]
        + m[8] * m[3] * m[5];
    inv[15] = m[0] * m[5] * m[10] - m[0] * m[6] * m[9] - m[4] * m[1] * m[10] + m[4] * m[2] * m[9] + m[8] * m[1] * m[6]
        - m[8] * m[2] * m[5];
    let det = m[0] * inv[0] + m[1] * inv[4] + m[2] * inv[8] + m[3] * inv[12];
    if det.abs() < 1e-300 || !det.is_finite() {
        return None;
    }
    Some(inv.map(|v| v / det))
}

impl FreeCameraState {
    /// Defaults: 45-degree lens, the default limits and hysteresis, 4:3 aspect.
    pub fn new() -> Self {
        Self::default()
    }

    /// The current pose.
    pub fn pose(&self) -> FreeCameraPose {
        self.pose
    }
    /// The lens.
    pub fn lens(&self) -> FreeCameraLens {
        self.lens
    }
    /// The limits.
    pub fn limits(&self) -> FreeCameraLimits {
        self.limits
    }
    /// The hysteresis deadzones.
    pub fn hysteresis(&self) -> FreeCameraHysteresis {
        self.hysteresis
    }
    /// Width over height.
    pub fn aspect(&self) -> f32 {
        self.aspect
    }
    /// Distance of each classic zoom (0 = farthest).
    pub fn zoom_distances(&self) -> [f32; 5] {
        self.zoom_distances
    }
    /// The committed classic `(zoom, rotation)` bucket.
    pub fn bucket(&self) -> (i32, i32) {
        self.bucket
    }
    /// The running animation.
    pub fn animation(&self) -> Option<&FreeCameraAnimation> {
        self.animation.as_ref()
    }

    /// `pose` clamped to the limits, or `None` when any value is NaN/Inf or the distance is not
    /// positive.
    pub fn clamp_pose(&self, pose: FreeCameraPose) -> Option<FreeCameraPose> {
        if !pose.is_finite() || pose.distance <= 0.0 {
            return None;
        }
        let l = &self.limits;
        Some(FreeCameraPose {
            target: pose.target.map(|v| v.clamp(-TARGET_LIMIT, TARGET_LIMIT)),
            distance: pose.distance.clamp(l.dist_min, l.dist_max),
            yaw: to_f32(wrap_tau(f64::from(pose.yaw))),
            pitch: pose.pitch.clamp(l.pitch_min_deg.to_radians(), l.pitch_max_deg.to_radians()),
            roll: to_f32(wrap_pi(f64::from(pose.roll))),
        })
    }

    /// Sets the pose (clamped). False and nothing changed on NaN/Inf.
    pub fn set_pose(&mut self, pose: FreeCameraPose) -> bool {
        match self.clamp_pose(pose) {
            Some(p) => {
                self.pose = p;
                true
            }
            None => false,
        }
    }

    /// The far plane the projection uses: the lens's own, pushed out while a world extent is set until the farthest
    /// corner of its world box lies [`WORLD_EXTENT_MARGIN_M`] inside it.
    #[must_use]
    pub fn effective_far(&self) -> f32 {
        let Some(extent) = self.world_extent else { return self.lens.far };
        let eye = self.eye().map(f64::from);
        let farthest = world_extent_corners(extent)
            .iter()
            .map(|c| (0..3).map(|i| (f64::from(c[i]) - eye[i]).powi(2)).sum::<f64>().sqrt())
            .fold(0.0, f64::max);
        let far = to_f32(farthest + f64::from(WORLD_EXTENT_MARGIN_M));
        if far.is_finite() { self.lens.far.max(far) } else { self.lens.far }
    }

    /// Sets the world the view must reach, `[x0, z0, x1, z1]` metres (the open city and the neighbouring cities
    /// drawn around it); `None`, the default, leaves the far plane the lens's own. An extent that is not finite or
    /// is empty is taken as `None`.
    pub fn set_world_extent(&mut self, extent: Option<[f32; 4]>) {
        self.world_extent = extent.filter(|e| e.iter().all(|v| v.is_finite()) && e[2] > e[0] && e[3] > e[1]);
    }

    /// The world the view must reach, if one is set.
    #[must_use]
    pub fn world_extent(&self) -> Option<[f32; 4]> {
        self.world_extent
    }

    /// Sets the lens: field of view clamped to [`FOV_MIN_DEG`]..=[`FOV_MAX_DEG`]. False and nothing
    /// changed on NaN/Inf, `near <= 0` or `far <= near`.
    pub fn set_lens(&mut self, lens: FreeCameraLens) -> bool {
        let ok = [lens.fov_y_deg, lens.near, lens.far].iter().all(|v| v.is_finite())
            && lens.near > 0.0
            && lens.far > lens.near;
        if !ok {
            return false;
        }
        self.lens = FreeCameraLens { fov_y_deg: lens.fov_y_deg.clamp(FOV_MIN_DEG, FOV_MAX_DEG), ..lens };
        true
    }

    /// Sets the limits (pitch kept inside 1..=89 degrees) and re-clamps the pose. False and nothing
    /// changed on NaN/Inf, `dist_min <= 0` or a minimum above its maximum.
    pub fn set_limits(&mut self, limits: FreeCameraLimits) -> bool {
        let l = limits;
        let ok = [l.pitch_min_deg, l.pitch_max_deg, l.dist_min, l.dist_max].iter().all(|v| v.is_finite())
            && l.dist_min > 0.0
            && l.dist_min <= l.dist_max
            && l.pitch_min_deg <= l.pitch_max_deg;
        if !ok {
            return false;
        }
        self.limits = FreeCameraLimits {
            pitch_min_deg: l.pitch_min_deg.clamp(1.0, 89.0),
            pitch_max_deg: l.pitch_max_deg.clamp(1.0, 89.0),
            ..l
        };
        if let Some(p) = self.clamp_pose(self.pose) {
            self.pose = p;
        }
        true
    }

    /// Sets the hysteresis (yaw 0..45 degrees, distance 0..1). False on NaN/Inf or negatives.
    pub fn set_hysteresis(&mut self, h: FreeCameraHysteresis) -> bool {
        if !(h.yaw_deg.is_finite() && h.distance_frac.is_finite() && h.yaw_deg >= 0.0 && h.distance_frac >= 0.0) {
            return false;
        }
        self.hysteresis =
            FreeCameraHysteresis { yaw_deg: h.yaw_deg.min(44.0), distance_frac: h.distance_frac.min(1.0) };
        true
    }

    /// Sets width over height. False on NaN/Inf or non-positive.
    pub fn set_aspect(&mut self, aspect: f32) -> bool {
        if !(aspect.is_finite() && aspect > 0.0) {
            return false;
        }
        self.aspect = aspect;
        true
    }

    /// Sets the distance of each classic zoom. False unless all finite, positive and strictly
    /// decreasing (zoom 0 is the farthest).
    pub fn set_zoom_distances(&mut self, d: [f32; 5]) -> bool {
        if !d.iter().all(|v| v.is_finite() && *v > 0.0) || d.windows(2).any(|w| w[1] >= w[0]) {
            return false;
        }
        self.zoom_distances = d;
        true
    }

    /// Commits a classic bucket without moving the camera (zoom clamped to 0..=4, rotation mod 4).
    pub fn reset_bucket(&mut self, zoom: i32, rotation: i32) {
        self.bucket = (zoom.clamp(0, 4), rotation.rem_euclid(4));
    }

    /// Moves to the nominal pose of a classic bucket (its zoom distance, classic yaw and pitch),
    /// keeping the target and roll 0, and commits the bucket.
    pub fn snap_to_bucket(&mut self, zoom: i32, rotation: i32) {
        self.reset_bucket(zoom, rotation);
        let (z, r) = self.bucket;
        #[allow(clippy::cast_sign_loss)]
        let distance = self.zoom_distances[z as usize];
        let pose = FreeCameraPose { distance, yaw: classic_yaw(r), pitch: classic_pitch(z), roll: 0.0, ..self.pose };
        self.animation = None;
        self.set_pose(pose);
    }

    /// Pans the target in the yaw plane: `forward` along the horizontal view direction, `right`
    /// across it (meters). False on NaN/Inf.
    pub fn pan(&mut self, right: f32, forward: f32) -> bool {
        let (s, c) = f64::from(self.pose.yaw).sin_cos();
        // The eye sits at +(c, s) from the target in xz, so the horizontal view direction is -(c, s)
        // and right is (s, -c) (forward x up).
        let (r, f) = (f64::from(right), f64::from(forward));
        let t = self.pose.target;
        let target = [to_f32(f64::from(t[0]) - f * c + r * s), t[1], to_f32(f64::from(t[2]) - f * s - r * c)];
        self.set_pose(FreeCameraPose { target, ..self.pose })
    }

    /// Adds `d_yaw` and `d_pitch` (radians) to the orbit. False on NaN/Inf.
    pub fn orbit(&mut self, d_yaw: f32, d_pitch: f32) -> bool {
        self.set_pose(FreeCameraPose { yaw: self.pose.yaw + d_yaw, pitch: self.pose.pitch + d_pitch, ..self.pose })
    }

    /// Multiplies the distance by `factor` (> 0; < 1 zooms in). False on NaN/Inf or non-positive.
    pub fn zoom_by(&mut self, factor: f32) -> bool {
        if !(factor.is_finite() && factor > 0.0) {
            return false;
        }
        self.set_pose(FreeCameraPose { distance: self.pose.distance * factor, ..self.pose })
    }

    /// Starts `AnimateTo`: from the current pose to `pose` (clamped) over `seconds`. With
    /// `seconds <= 0` jumps at once. False and nothing changed on NaN/Inf.
    pub fn animate_to(&mut self, pose: FreeCameraPose, seconds: f32, ease: FreeCameraEase) -> bool {
        let Some(to) = self.clamp_pose(pose) else { return false };
        if !seconds.is_finite() {
            return false;
        }
        if seconds <= 0.0 {
            self.animation = None;
            self.pose = to;
            return true;
        }
        self.animation = Some(FreeCameraAnimation { from: self.pose, to, seconds, elapsed: 0.0, ease });
        true
    }

    /// Stops the running animation where it is.
    pub fn cancel_animation(&mut self) {
        self.animation = None;
    }

    /// Advances the animation by `dt` seconds; true when the pose changed. Ignores NaN/Inf or
    /// negative `dt`.
    pub fn tick(&mut self, dt: f32) -> bool {
        let Some(mut a) = self.animation else { return false };
        if !(dt.is_finite() && dt >= 0.0) {
            return false;
        }
        a.elapsed = (a.elapsed + dt).min(a.seconds);
        let p = a.sample();
        self.animation = if a.is_finished() { None } else { Some(a) };
        let changed = p != self.pose;
        self.pose = p;
        changed
    }

    /// Whether the pitch-adaptive telephoto lens is on (the default).
    pub fn telephoto(&self) -> bool {
        self.telephoto
    }

    /// Turns the pitch-adaptive telephoto lens (see [`effective_fov_deg`]) on or off. Off, the pose
    /// distance and the lens field of view are used exactly as set.
    pub fn set_telephoto(&mut self, on: bool) {
        self.telephoto = on;
    }

    /// The vertical field of view in force (degrees): the lens's, narrowed by the telephoto curve at low pitch.
    pub fn effective_fov_deg(&self) -> f32 {
        if self.telephoto {
            effective_fov_deg(self.lens.fov_y_deg, self.pose.pitch.to_degrees())
        } else {
            self.lens.fov_y_deg
        }
    }

    /// The real eye-to-target distance (meters). With the telephoto on it is the pose distance
    /// scaled by `tan(base_fov / 2) / tan(effective_fov / 2)`, so the ground framed at the target
    /// stays the same while the field of view narrows.
    pub fn eye_distance(&self) -> f64 {
        let d = f64::from(self.pose.distance);
        if !self.telephoto {
            return d;
        }
        let half = |deg: f32| (f64::from(deg).to_radians() * 0.5).tan();
        d * half(self.lens.fov_y_deg) / half(self.effective_fov_deg())
    }

    /// The near plane in force (meters): the lens's own while the eye is closer than 50 m, else it
    /// grows as `2%` of the eye distance up to 40 m (never below the lens's, never past half the
    /// distance or 1% of the far plane), which gives the depth buffer 20 to 40 times more precision
    /// at city scale.
    pub fn effective_near(&self) -> f32 {
        let d = self.eye_distance();
        let near = f64::from(self.lens.near);
        let wanted = if d < 50.0 { near } else { near.max((0.02 * d).clamp(1.0, 40.0)) };
        let cap = (0.5 * d).min(f64::from(self.effective_far()) * 0.01).max(near.min(0.5 * d));
        to_f32(wanted.min(cap).max(f64::MIN_POSITIVE))
    }

    /// The least height of the eye above the terrain (meters).
    pub fn ground_clearance(&self) -> f32 {
        self.ground_clearance_m
    }

    /// Sets [`Self::ground_clearance`]. False and nothing changed on NaN/Inf or a negative value.
    pub fn set_ground_clearance(&mut self, meters: f32) -> bool {
        if !(meters.is_finite() && meters >= 0.0) {
            return false;
        }
        self.ground_clearance_m = meters;
        true
    }

    /// Keeps the eye at least [`Self::ground_clearance`] above `terrain_height(x, z)` (the ground
    /// height under the eye): the pitch rises first (the eye climbs over the hill while the view
    /// keeps orbiting the same target), and when the pitch limit is not enough the whole camera is
    /// lifted. Returns true when the pose changed; an eye already clear is untouched.
    pub fn clamp_eye_above_terrain(&mut self, terrain_height: &dyn Fn(f32, f32) -> f32) -> bool {
        let start = self.pose;
        let need = |s: &Self| {
            let e = s.eye();
            let h = terrain_height(e[0], e[2]);
            if h.is_finite() { f64::from(h) + f64::from(s.ground_clearance_m) - f64::from(e[1]) } else { 0.0 }
        };
        for _ in 0..8 {
            let deficit = need(self);
            if deficit <= 1e-4 {
                break;
            }
            let e = self.eye();
            let rise = f64::from(e[1]) - f64::from(self.pose.target[1]) + deficit;
            let sin = (rise / self.eye_distance()).clamp(-1.0, 1.0);
            let pitch = to_f32(sin.asin());
            if pitch <= self.pose.pitch {
                break;
            }
            let limit = self.limits.pitch_max_deg.to_radians();
            self.pose.pitch = pitch.min(limit);
            if self.pose.pitch >= limit {
                break;
            }
        }
        let deficit = need(self);
        if deficit > 1e-4 {
            self.pose.target[1] = to_f32(f64::from(self.pose.target[1]) + deficit + 1e-3);
        }
        self.pose != start
    }

    fn basis_f64(&self) -> ([f64; 3], [f64; 3], [f64; 3], [f64; 3]) {
        let p = &self.pose;
        let (sy, cy) = f64::from(p.yaw).sin_cos();
        let (sp, cp) = f64::from(p.pitch).sin_cos();
        let d = self.eye_distance();
        // z = normalize(eye - target), the look-at construction.
        let z = [cp * cy, sp, cp * sy];
        let eye = [0, 1, 2].map(|i| f64::from(p.target[i]) + d * z[i]);
        // x = normalize(up x z) with up = +y; y = z x x.
        let xl = (z[2] * z[2] + z[0] * z[0]).sqrt();
        let x0 = [z[2] / xl, 0.0, -z[0] / xl];
        let y0 = [z[1] * x0[2] - z[2] * x0[1], z[2] * x0[0] - z[0] * x0[2], z[0] * x0[1] - z[1] * x0[0]];
        // Roll turns x and y around z (counter-clockwise on screen for a positive roll).
        let (sr, cr) = f64::from(p.roll).sin_cos();
        let x = [0, 1, 2].map(|i| cr * x0[i] + sr * y0[i]);
        let y = [0, 1, 2].map(|i| -sr * x0[i] + cr * y0[i]);
        (eye, x, y, z)
    }

    /// The camera basis.
    pub fn basis(&self) -> FreeCameraBasis {
        let (eye, x, y, z) = self.basis_f64();
        FreeCameraBasis {
            eye: eye.map(to_f32),
            right: x.map(to_f32),
            up: y.map(to_f32),
            forward: z.map(|v| to_f32(-v)),
        }
    }

    /// The eye position.
    pub fn eye(&self) -> [f32; 3] {
        self.basis().eye
    }

    fn view_f64(&self) -> [f64; 16] {
        let (e, x, y, z) = self.basis_f64();
        let dot = |a: [f64; 3]| a[0] * e[0] + a[1] * e[1] + a[2] * e[2];
        [x[0], x[1], x[2], -dot(x), y[0], y[1], y[2], -dot(y), z[0], z[1], z[2], -dot(z), 0.0, 0.0, 0.0, 1.0]
    }

    fn proj_f64(&self) -> [f64; 16] {
        let (n, f) = (f64::from(self.effective_near()), f64::from(self.effective_far()));
        let sy = 1.0 / (f64::from(self.effective_fov_deg()).to_radians() * 0.5).tan();
        let mut m = [0.0f64; 16];
        m[0] = sy / f64::from(self.aspect);
        m[5] = sy;
        m[10] = (f + n) / (n - f);
        m[11] = 2.0 * f * n / (n - f);
        m[14] = -1.0;
        m
    }

    fn view_proj_f64(&self) -> [f64; 16] {
        mul4(&self.proj_f64(), &self.view_f64())
    }

    /// The rigid view matrix `[R | t]` (world to camera, looking down -z).
    pub fn view_matrix(&self) -> [f32; 16] {
        self.view_f64().map(to_f32)
    }

    /// The perspective projection (the same matrix `Camera::set_port_perspective` builds).
    pub fn projection_matrix(&self) -> [f32; 16] {
        self.proj_f64().map(to_f32)
    }

    /// `projection * view`.
    pub fn view_proj(&self) -> [f32; 16] {
        self.view_proj_f64().map(to_f32)
    }

    /// The exact inverse of `view_proj` (computed in f64); `None` if singular.
    pub fn inverse_view_proj(&self) -> Option<[f32; 16]> {
        invert4(&self.view_proj_f64()).map(|m| m.map(to_f32))
    }

    /// The world ray through NDC `(x, y)` (-1..1, y up): origin at the eye, unit direction.
    pub fn screen_ray(&self, ndc_x: f32, ndc_y: f32) -> Option<([f32; 3], [f32; 3])> {
        if !(ndc_x.is_finite() && ndc_y.is_finite()) {
            return None;
        }
        let inv = invert4(&self.view_proj_f64())?;
        let un = |z: f64| {
            let v = [f64::from(ndc_x), f64::from(ndc_y), z, 1.0];
            let o: [f64; 4] = [0, 1, 2, 3].map(|r| (0..4).map(|k| inv[4 * r + k] * v[k]).sum());
            [o[0] / o[3], o[1] / o[3], o[2] / o[3]]
        };
        let (a, b) = (un(-1.0), un(1.0));
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if !(len > 0.0 && len.is_finite()) {
            return None;
        }
        let (eye, ..) = self.basis_f64();
        Some((eye.map(to_f32), d.map(|v| to_f32(v / len))))
    }

    /// The ray through the viewport pixel `(px, py)` (y down) of `viewport = [x, y, w, h]`.
    pub fn viewport_ray(&self, px: f32, py: f32, viewport: [f32; 4]) -> Option<([f32; 3], [f32; 3])> {
        let nx = 2.0 * (px - viewport[0]) / viewport[2] - 1.0;
        let ny = 1.0 - 2.0 * (py - viewport[1]) / viewport[3];
        self.screen_ray(nx, ny)
    }

    /// World point to `[pixel x, pixel y (down), ndc depth]` in `viewport = [x, y, w, h]`; `None`
    /// behind the eye or on NaN/Inf.
    pub fn world_to_screen(&self, world: [f32; 3], viewport: [f32; 4]) -> Option<[f32; 3]> {
        if !world.iter().all(|v| v.is_finite()) {
            return None;
        }
        let m = self.view_proj_f64();
        let v = [f64::from(world[0]), f64::from(world[1]), f64::from(world[2]), 1.0];
        let c: [f64; 4] = [0, 1, 2, 3].map(|r| (0..4).map(|k| m[4 * r + k] * v[k]).sum());
        if c[3] <= 1e-9 {
            return None;
        }
        let (nx, ny, nz) = (c[0] / c[3], c[1] / c[3], c[2] / c[3]);
        let vp = viewport.map(f64::from);
        Some([to_f32(vp[0] + (nx + 1.0) * 0.5 * vp[2]), to_f32(vp[1] + (1.0 - ny) * 0.5 * vp[3]), to_f32(nz)])
    }

    /// The six frustum planes of the current pose and lens.
    pub fn frustum(&self) -> FreeFrustum {
        FreeFrustum::from_view_proj(&self.view_proj(), self.basis())
    }

    /// Box test against [`Self::frustum`].
    pub fn aabb_in_frustum(&self, min: &[f32; 3], max: &[f32; 3]) -> bool {
        self.frustum().aabb_in_frustum(min, max)
    }

    /// The classic `(zoom 0..=4, rotation 0..=3)` the pose maps to, with hysteresis against the
    /// committed [`Self::bucket`]: each axis stays put while the pose is within its deadzone past
    /// the midpoint, and otherwise takes the nearest bucket. Does not commit.
    pub fn nearest_zoom_and_rotation_bucket(&self) -> (i32, i32) {
        let (cz, cr) = self.bucket;
        // Rotation: switches at the facade normals (see `rotation_of_yaw`), held by the deadzone.
        let rot = rotation_of_yaw_with_hysteresis(self.pose.yaw, cr, self.hysteresis.yaw_deg);
        // Zoom: buckets split at the geometric midpoints of the zoom distances (log space).
        let ld = f64::from(self.pose.distance).ln();
        let lz = self.zoom_distances.map(|d| f64::from(d).ln());
        let mid = |z: usize| (lz[z] + lz[z + 1]) * 0.5;
        let pad = (1.0 + f64::from(self.hysteresis.distance_frac)).ln();
        #[allow(clippy::cast_sign_loss)]
        let c = cz.clamp(0, 4) as usize;
        let upper = if c == 0 { f64::INFINITY } else { mid(c - 1) + pad };
        let lower = if c == 4 { f64::NEG_INFINITY } else { mid(c) - pad };
        let zoom = if ld <= upper && ld >= lower {
            cz.clamp(0, 4)
        } else {
            let mut best = 0usize;
            for z in 1..5 {
                if (ld - lz[z]).abs() < (ld - lz[best]).abs() {
                    best = z;
                }
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
            let best = best as i32;
            best
        };
        (zoom, rot)
    }

    /// Commits [`Self::nearest_zoom_and_rotation_bucket`]; true when the bucket changed.
    pub fn update_bucket(&mut self) -> bool {
        let b = self.nearest_zoom_and_rotation_bucket();
        let changed = b != self.bucket;
        self.bucket = b;
        changed
    }
}

#[cfg(test)]
mod tests_optics;

// This test code exists only in Avenue: there is no original to compare with. The tests check the
// geometric contracts the free camera promises (round trips, clamping, frustum, hysteresis,
// animation, the Classic hand-back).
#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera_control::CameraControlImpl;

    const VP: [f32; 4] = [0.0, 0.0, 1280.0, 720.0];

    fn state(pose: FreeCameraPose, fov: f32) -> FreeCameraState {
        let mut s = FreeCameraState::new();
        assert!(s.set_aspect(VP[2] / VP[3]));
        assert!(s.set_lens(FreeCameraLens { fov_y_deg: fov, near: 1.0, far: 16384.0 }));
        assert!(s.set_pose(pose));
        s
    }

    fn dist_to_ray(p: [f32; 3], o: [f32; 3], d: [f32; 3]) -> f64 {
        let v = [0, 1, 2].map(|i| f64::from(p[i]) - f64::from(o[i]));
        let t: f64 = (0..3).map(|i| v[i] * f64::from(d[i])).sum();
        (0..3).map(|i| (v[i] - t * f64::from(d[i])).powi(2)).sum::<f64>().sqrt()
    }

    /// `world_to_screen` then `screen_ray`/`viewport_ray` passes through the same world point.
    #[test]
    fn free_camera_projection_round_trip() {
        let poses = [
            (0.3, 0.5, 0.0, 45.0),
            (2.1, 0.9, 0.4, 30.0),
            (4.0, 1.2, -0.7, 70.0),
            (5.9, 0.3, 3.0, 20.0),
            (1.0, 1.38, 1.2, 60.0),
        ];
        let points = [[512.0, 0.0, 640.0], [700.0, 40.0, 500.0], [480.0, -5.0, 820.0], [530.0, 12.0, 610.0]];
        for (yaw, pitch, roll, fov) in poses {
            let s = state(FreeCameraPose { target: [512.0, 0.0, 640.0], distance: 600.0, yaw, pitch, roll }, fov);
            // The view is rigid and the inverse is exact.
            let inv = s.inverse_view_proj().unwrap().map(f64::from);
            let vp = s.view_proj().map(f64::from);
            for r in 0..4 {
                for c in 0..4 {
                    let v: f64 = (0..4).map(|k| vp[4 * r + k] * inv[4 * k + c]).sum();
                    assert!((v - if r == c { 1.0 } else { 0.0 }).abs() < 1e-3, "P*V*inv at {r},{c} = {v}");
                }
            }
            for p in points {
                let Some(sc) = s.world_to_screen(p, VP) else { continue };
                let (o, d) = s.viewport_ray(sc[0], sc[1], VP).unwrap();
                let e = dist_to_ray(p, o, d);
                assert!(e < 1e-3, "pose {yaw},{pitch},{roll},{fov}: {p:?} misses by {e}");
                let nx = 2.0 * sc[0] / VP[2] - 1.0;
                let ny = 1.0 - 2.0 * sc[1] / VP[3];
                let (o2, d2) = s.screen_ray(nx, ny).unwrap();
                assert!(dist_to_ray(p, o2, d2) < 1e-3);
            }
            // The target projects to the viewport center.
            let c = s.world_to_screen([512.0, 0.0, 640.0], VP).unwrap();
            assert!((c[0] - 640.0).abs() < 1e-2 && (c[1] - 360.0).abs() < 1e-2, "{c:?}");
        }
    }

    /// The same matrices go through `Camera`'s port path: `Project` lands on `world_to_screen`
    /// and the port eye ray passes through the point.
    #[test]
    fn free_camera_matches_s3d_camera_port_path() {
        let s = state(
            FreeCameraPose { target: [300.0, 10.0, 200.0], distance: 450.0, yaw: 1.3, pitch: 0.8, roll: 0.25 },
            50.0,
        );
        let mut cam = ::av_scene3d::camera::Camera::new();
        cam.set_viewport(VP[2], VP[3]);
        cam.set_ortho(-1.0, 1.0, -1.0, 1.0, 1.0, 2.0);
        assert!(cam.set_port_view_matrix(&s.view_matrix(), s.pose().target));
        assert!(cam.set_port_perspective(
            s.effective_fov_deg().to_radians(),
            VP[2] / VP[3],
            s.effective_near(),
            16384.0
        ));
        // A later viewport change must rebuild the perspective, not the ortho.
        cam.set_viewport_offset([0.0, 0.0]);
        let p = [350.0, 0.0, 260.0];
        let a = cam.project(p).unwrap();
        let b = s.world_to_screen(p, VP).unwrap();
        assert!((a[0] - b[0]).abs() < 0.05 && (a[1] - b[1]).abs() < 0.05, "{a:?} vs {b:?}");
        let (o, d) = cam.eye_ray([b[0], b[1]]);
        assert!(dist_to_ray(p, o, d) < 1e-2);
        // Clearing goes back to the original `_UpdateProjection` from the untouched ortho volume.
        cam.clear_port_perspective();
        let ortho = *cam.projection_matrix();
        let mut fresh = ::av_scene3d::camera::Camera::new();
        fresh.set_viewport(VP[2], VP[3]);
        fresh.set_ortho(-1.0, 1.0, -1.0, 1.0, 1.0, 2.0);
        assert_eq!(ortho, *fresh.projection_matrix());
        // Invalid lenses are rejected.
        assert!(!cam.set_port_perspective(f32::NAN, 1.0, 1.0, 2.0));
        assert!(!cam.set_port_perspective(1.0, 1.0, 2.0, 1.0));
        assert!(cam.port_perspective().is_none());
    }

    /// NaN/Inf never reach the state; out-of-range values are clamped to the limits.
    #[test]
    fn free_camera_rejects_and_clamps() {
        let mut s = FreeCameraState::new();
        let good = s.pose();
        for bad in [
            FreeCameraPose { distance: f32::NAN, ..good },
            FreeCameraPose { yaw: f32::INFINITY, ..good },
            FreeCameraPose { target: [0.0, f32::NEG_INFINITY, 0.0], ..good },
            FreeCameraPose { roll: f32::NAN, ..good },
            FreeCameraPose { distance: -5.0, ..good },
        ] {
            assert!(!s.set_pose(bad));
            assert_eq!(s.pose(), good);
        }
        assert!(s.set_pose(FreeCameraPose {
            target: [2e5, 0.0, -2e5],
            distance: 1e6,
            yaw: -0.5,
            pitch: 3.0,
            roll: 7.0,
        }));
        let p = s.pose();
        assert_eq!(p.target, [TARGET_LIMIT, 0.0, -TARGET_LIMIT]);
        assert_eq!(p.distance, 2400.0);
        assert!((p.pitch - 80f32.to_radians()).abs() < 1e-6);
        assert!((0.0..std::f32::consts::TAU).contains(&p.yaw));
        assert!((p.yaw - (std::f32::consts::TAU - 0.5)).abs() < 1e-5);
        assert!(p.roll.abs() <= std::f32::consts::PI);
        assert!(s.set_pose(FreeCameraPose { distance: 1.0, pitch: 0.0, ..p }));
        assert_eq!(s.pose().distance, 20.0);
        assert!((s.pose().pitch - 15f32.to_radians()).abs() < 1e-6);
        // Lens: FOV clamped, bad planes rejected.
        assert!(s.set_lens(FreeCameraLens { fov_y_deg: 120.0, near: 1.0, far: 100.0 }));
        assert_eq!(s.lens().fov_y_deg, FOV_MAX_DEG);
        assert!(s.set_lens(FreeCameraLens { fov_y_deg: 5.0, near: 1.0, far: 100.0 }));
        assert_eq!(s.lens().fov_y_deg, FOV_MIN_DEG);
        assert!(!s.set_lens(FreeCameraLens { fov_y_deg: 45.0, near: 0.0, far: 100.0 }));
        assert!(!s.set_lens(FreeCameraLens { fov_y_deg: f32::NAN, near: 1.0, far: 100.0 }));
        assert!(!s.set_lens(FreeCameraLens { fov_y_deg: 45.0, near: 10.0, far: 10.0 }));
        // Limits: invalid rejected; valid ones re-clamp the pose.
        assert!(!s.set_limits(FreeCameraLimits { dist_min: 100.0, dist_max: 50.0, ..s.limits() }));
        assert!(!s.set_limits(FreeCameraLimits { pitch_min_deg: f32::NAN, ..s.limits() }));
        assert!(s.set_limits(FreeCameraLimits {
            pitch_min_deg: 30.0,
            pitch_max_deg: 60.0,
            dist_min: 50.0,
            dist_max: 500.0
        }));
        assert_eq!(s.pose().distance, 50.0);
        assert!((s.pose().pitch - 30f32.to_radians()).abs() < 1e-6);
        // Helpers reject garbage too.
        assert!(!s.zoom_by(f32::NAN) && !s.zoom_by(0.0) && !s.orbit(f32::NAN, 0.0) && !s.pan(f32::INFINITY, 0.0));
        assert!(!s.set_aspect(0.0) && !s.set_aspect(f32::NAN));
        assert!(s.view_matrix().iter().chain(s.projection_matrix().iter()).all(|v| v.is_finite()));
    }

    /// Boxes inside, outside each of the six planes, and crossing a plane.
    #[test]
    fn free_camera_frustum_six_planes() {
        // Looking straight along -z from the eye: yaw pi/2 puts the eye at +z of the target; pitch
        // at the 1-degree floor makes it almost level.
        let mut s = FreeCameraState::new();
        assert!(s.set_limits(FreeCameraLimits {
            pitch_min_deg: 1.0,
            pitch_max_deg: 89.0,
            dist_min: 1.0,
            dist_max: 5000.0
        }));
        assert!(s.set_aspect(1.0));
        assert!(s.set_lens(FreeCameraLens { fov_y_deg: 60.0, near: 1.0, far: 1000.0 }));
        assert!(s.set_pose(FreeCameraPose {
            target: [0.0, 0.0, 0.0],
            distance: 100.0,
            yaw: std::f32::consts::FRAC_PI_2,
            pitch: 1f32.to_radians(),
            roll: 0.0,
        }));
        let f = s.frustum();
        for p in f.planes {
            let n = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            assert!((n - 1.0).abs() < 1e-5);
        }
        let e = s.eye();
        let bx = |c: [f32; 3], h: f32| ([c[0] - h, c[1] - h, c[2] - h], [c[0] + h, c[1] + h, c[2] + h]);
        let inside = bx([0.0, 0.0, 0.0], 5.0);
        assert!(s.aabb_in_frustum(&inside.0, &inside.1));
        // At 100 m the half-width is ~57.7 m.
        let cases = [
            ("left", [-200.0, e[1], 0.0]),
            ("right", [200.0, e[1], 0.0]),
            ("bottom", [0.0, e[1] - 200.0, 0.0]),
            ("top", [0.0, e[1] + 200.0, 0.0]),
            ("near (behind the eye)", [0.0, e[1], e[2] + 50.0]),
            ("far", [0.0, e[1], e[2] - 1500.0]),
        ];
        for (name, c) in cases {
            let b = bx(c, 5.0);
            assert!(!s.aabb_in_frustum(&b.0, &b.1), "{name} box should be culled");
            assert!(!f.contains_point(&c), "{name} point should be outside");
        }
        // A wall crossing the left plane and one crossing the far plane are kept.
        assert!(s.aabb_in_frustum(&[-200.0, -1.0, -1.0], &[-40.0, 1.0, 1.0]));
        assert!(s.aabb_in_frustum(&[-1.0, -1.0, e[2] - 1500.0], &[1.0, 1.0, e[2] - 900.0]));
        assert!(f.contains_point(&[0.0, 0.0, 0.0]));
    }

    /// The bucket does not flip back and forth around the 45-degree and zoom midpoints, and moves
    /// once the pose is past the deadzone.
    #[test]
    fn free_camera_bucket_hysteresis() {
        let mut s = FreeCameraState::new();
        s.snap_to_bucket(2, 1);
        assert_eq!(s.bucket(), (2, 1));
        // The boundary between rotations 1 and 2 is the facade normal 67.5 degrees past classic yaw 1.
        let mid = classic_yaw(1) + 1.5 * std::f32::consts::FRAC_PI_4;
        // Wobbling ±3 degrees around it (inside the 4-degree deadzone) never switches.
        for i in 0..20 {
            let w = if i % 2 == 0 { 3f32 } else { -3f32 }.to_radians();
            assert!(s.set_pose(FreeCameraPose { yaw: mid + w, ..s.pose() }));
            assert!(!s.update_bucket(), "flip at step {i}");
            assert_eq!(s.bucket(), (2, 1));
        }
        // Past the 4-degree deadzone it switches to rotation 2, and stays there coming back.
        assert!(s.set_pose(FreeCameraPose { yaw: mid + 5f32.to_radians(), ..s.pose() }));
        assert!(s.update_bucket());
        assert_eq!(s.bucket(), (2, 2));
        assert!(s.set_pose(FreeCameraPose { yaw: mid - 3f32.to_radians(), ..s.pose() }));
        assert!(!s.update_bucket());
        assert_eq!(s.bucket(), (2, 2));
        // Zoom: the geometric midpoint between zoom 2 and 3, ±10% stays; past +15% switches.
        let d = s.zoom_distances();
        let m = (d[2] * d[3]).sqrt();
        for k in [1.1f32, 0.92, 1.05, 0.95] {
            assert!(s.set_pose(FreeCameraPose { distance: m * k, ..s.pose() }));
            assert!(!s.update_bucket());
            assert_eq!(s.bucket().0, 2);
        }
        assert!(s.set_pose(FreeCameraPose { distance: m / 1.2, ..s.pose() }));
        assert!(s.update_bucket());
        assert_eq!(s.bucket().0, 3);
        assert!(s.set_pose(FreeCameraPose { distance: m * 1.1, ..s.pose() }));
        assert!(!s.update_bucket());
        assert_eq!(s.bucket().0, 3);
        // A far jump goes straight to the nearest bucket.
        assert!(s.set_pose(FreeCameraPose { distance: d[0], yaw: classic_yaw(3), ..s.pose() }));
        assert!(s.update_bucket());
        assert_eq!(s.bucket(), (0, 3));
        // The classic distances shrink with the zoom and match the classic yaw/pitch tables.
        assert!(d.windows(2).all(|w| w[1] < w[0]));
        assert!((classic_yaw(0) - CLASSIC_YAW_ROTATION_0).abs() < 1e-6);
        assert_eq!(classic_pitch(3), K_PITCH_VIEW_ANGLE[3]);
    }

    /// `AnimateTo` moves smoothly (monotonic, eased) along the shortest yaw arc and ends exactly on
    /// the target pose.
    #[test]
    fn free_camera_animate_to() {
        let mut s = FreeCameraState::new();
        let from = FreeCameraPose { target: [0.0, 0.0, 0.0], distance: 100.0, yaw: 6.0, pitch: 0.5, roll: 0.0 };
        assert!(s.set_pose(from));
        let to = FreeCameraPose { target: [100.0, 0.0, -50.0], distance: 800.0, yaw: 0.3, pitch: 1.0, roll: 0.0 };
        assert!(!s.animate_to(FreeCameraPose { distance: f32::NAN, ..to }, 1.0, FreeCameraEase::CubicInOut));
        assert!(s.animation().is_none());
        assert!(s.animate_to(to, 1.0, FreeCameraEase::CubicInOut));
        let mut prev = s.pose();
        let mut steps = 0;
        while s.animation().is_some() {
            // Every frame moves, except possibly the last one, which can be bit-equal to the
            // previous sample once the ease has flattened out.
            let moved = s.tick(1.0 / 60.0);
            assert!(moved || s.animation().is_none(), "frame {steps} did not move");
            let p = s.pose();
            assert!(p.target[0] >= prev.target[0] - 1e-4 && p.distance >= prev.distance - 1e-3);
            // Shortest arc: 6.0 -> 0.3 goes up through 2pi, never down through pi.
            assert!(p.yaw > 5.9 || p.yaw < 0.31, "yaw {}", p.yaw);
            prev = p;
            steps += 1;
            assert!(steps < 100);
        }
        assert_eq!(s.pose(), s.clamp_pose(to).unwrap());
        assert!(!s.tick(0.1));
        // Ease: slow at both ends.
        let e = FreeCameraEase::CubicInOut;
        assert_eq!(e.apply(0.0), 0.0);
        assert_eq!(e.apply(1.0), 1.0);
        assert!((e.apply(0.5) - 0.5).abs() < 1e-6);
        assert!(e.apply(0.1) < 0.1 && e.apply(0.9) > 0.9);
        // seconds <= 0 jumps at once.
        assert!(s.animate_to(from, 0.0, FreeCameraEase::Linear));
        assert_eq!(s.pose(), s.clamp_pose(from).unwrap());
    }

    /// Without a 3D camera attached the control still switches modes: Free seeds from the classic
    /// view, the hysteresis bucket drives two of the camera's stored values, and `restore_classic`
    /// hands back to Classic with the nearest bucket and the free target.
    #[test]
    fn free_camera_restore_classic() {
        let cc = CameraControlImpl::new();
        cc.zoom.set(1);
        cc.rotation.set(2);
        cc.view_target_position.set([1000.0, 0.0, 1200.0]);
        assert_eq!(cc.camera_mode(), CameraMode::Classic);
        assert!(!cc.restore_classic());
        assert!(!cc.tick_free_camera(0.016));
        assert!(cc.set_camera_mode(CameraMode::Free));
        assert!(cc.free_camera_active());
        let p = cc.free_pose();
        assert_eq!(p.target, [1000.0, 0.0, 1200.0]);
        assert!((p.yaw - classic_yaw(2)).abs() < 1e-5);
        assert_eq!(p.pitch, classic_pitch(1));
        assert_eq!(cc.free_camera_state().bucket(), (1, 2));
        // Orbit to rotation 3 and zoom 3 with an animation; the bucket follows.
        let d = cc.free_camera_state().zoom_distances();
        let goal = FreeCameraPose { target: [1500.0, 0.0, 900.0], distance: d[3], yaw: classic_yaw(3), ..p };
        assert!(cc.animate_free_to(goal, 0.5));
        let mut frames = 0;
        while cc.tick_free_camera(1.0 / 60.0) {
            frames += 1;
        }
        assert!(frames > 0);
        assert_eq!((cc.zoom.get(), cc.rotation.get()), (3, 3));
        assert_eq!(cc.view_target_position.get(), [1500.0, 0.0, 900.0]);
        // A bad pose changes nothing.
        assert!(!cc.set_free_pose(FreeCameraPose { pitch: f32::NAN, ..goal }));
        assert!(!cc.set_free_lens(FreeCameraLens { fov_y_deg: 45.0, near: -1.0, far: 10.0 }));
        // Back to Classic.
        assert!(cc.set_camera_mode(CameraMode::Classic));
        assert_eq!(cc.camera_mode(), CameraMode::Classic);
        assert!(!cc.free_camera_active());
        assert_eq!((cc.zoom.get(), cc.rotation.get()), (3, 3));
        assert_eq!(cc.view_target_position.get(), [1500.0, 0.0, 900.0]);
        assert!(!cc.tick_free_camera(0.016));
        assert!(!cc.set_camera_mode(CameraMode::Classic));
    }
}
