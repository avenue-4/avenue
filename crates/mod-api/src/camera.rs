//! The free 3D camera and the shader parameters a mod with the `camera` / `shaders` capabilities drives.
//!
//! This exists only in Avenue: the original game has no mod API and no free camera. The host
//! hands these values to the renderer's free camera (`set_free_pose` and friends) and to the
//! renderer's mod shader frame block; every bound below is a host safety bound, not a constant of the
//! original.

use std::ops::RangeInclusive;

/// Which camera drives the city view.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum CameraMode {
    /// The game's own orthographic camera.
    #[default]
    Classic,
    /// The port's perspective orbit camera.
    Free,
    /// An orthographic camera like the game's, but with free yaw (360°), free pitch and a smooth zoom multiplier
    /// inside each of the game's zoom stages ([`CameraPose::zoom_stage`], [`CameraPose::zoom_mult`]).
    Orthographic,
}

impl CameraMode {
    /// Whether the mode is one of the port's own cameras (a mod that turns it on owns the camera until it goes).
    #[must_use]
    pub const fn is_mod_camera(self) -> bool {
        !matches!(self, CameraMode::Classic)
    }
}

/// The game's zoom stages, 1 (farthest) to 5 (closest).
pub const ZOOM_STAGES: RangeInclusive<u8> = 1..=5;
/// The smooth zoom multiplier inside one zoom stage ([`CameraPose::zoom_mult`]).
pub const ZOOM_MULT: RangeInclusive<f32> = 0.25..=4.0;

/// An orbit pose of the free camera. Angles in radians: `yaw` around +y, `pitch` above the horizon, `roll`
/// around the view direction; `target` and `distance` in world metres. The renderer clamps the values to its
/// limits ([`CameraLimits`]).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CameraPose {
    pub target: [f32; 3],
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    /// The game zoom stage the pose snaps to (`ZOOM_STAGES`); `None` keeps the one in force. Used by
    /// [`CameraMode::Orthographic`].
    pub zoom_stage: Option<u8>,
    /// A smooth zoom inside the stage, `1.0` for none; pulled into [`ZOOM_MULT`] by the host.
    pub zoom_mult: f32,
}

impl CameraPose {
    /// The pose `Default` gives, usable in a `const`.
    pub const DEFAULT: CameraPose = CameraPose {
        target: [0.0; 3],
        distance: 0.0,
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
        zoom_stage: None,
        zoom_mult: 1.0,
    };

    /// Whether every value is a finite number (the host drops a pose that is not).
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.target
            .iter()
            .chain(&[self.distance, self.yaw, self.pitch, self.roll, self.zoom_mult])
            .all(|v| v.is_finite())
    }

    /// The pose as the host applies it: `zoom_mult` pulled into [`ZOOM_MULT`] and `zoom_stage` into
    /// [`ZOOM_STAGES`]. `None` when a value is not a number.
    #[must_use]
    pub fn clamped(&self) -> Option<CameraPose> {
        self.is_finite().then(|| CameraPose {
            zoom_mult: self.zoom_mult.clamp(*ZOOM_MULT.start(), *ZOOM_MULT.end()),
            zoom_stage: self.zoom_stage.map(|stage| stage.clamp(*ZOOM_STAGES.start(), *ZOOM_STAGES.end())),
            ..*self
        })
    }
}

impl Default for CameraPose {
    fn default() -> Self {
        CameraPose::DEFAULT
    }
}

/// The free camera's perspective lens: vertical field of view in degrees, near and far planes in metres.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CameraLens {
    pub fov_y_deg: f32,
    pub near: f32,
    pub far: f32,
}

impl CameraLens {
    #[must_use]
    pub fn is_finite(&self) -> bool {
        [self.fov_y_deg, self.near, self.far].iter().all(|v| v.is_finite())
    }
}

/// The bounds the free camera keeps its pose in: pitch in degrees, distance in metres, and optionally the
/// rectangle the orbit target stays inside, `[min_x, min_z, max_x, max_z]` in world metres.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CameraLimits {
    pub pitch_min_deg: f32,
    pub pitch_max_deg: f32,
    pub dist_min: f32,
    pub dist_max: f32,
    pub target_bounds: Option<[f32; 4]>,
}

impl CameraLimits {
    #[must_use]
    pub fn is_finite(&self) -> bool {
        [self.pitch_min_deg, self.pitch_max_deg, self.dist_min, self.dist_max]
            .iter()
            .chain(self.target_bounds.iter().flatten())
            .all(|v| v.is_finite())
    }

    /// Whether the host takes the limits: every value finite and the target bounds, when given, not inverted.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.is_finite() && self.target_bounds.is_none_or(|[x0, z0, x1, z1]| x0 <= x1 && z0 <= z1)
    }
}

/// The longest camera animation a mod may ask for, in seconds.
pub const CAMERA_ANIMATION_SECONDS: f32 = 60.0;

/// The seconds an `AnimateCameraTo` takes as the host applies it: `None` when not a number, otherwise pulled into
/// `0..=CAMERA_ANIMATION_SECONDS`.
#[must_use]
pub fn clamp_animation_seconds(seconds: f32) -> Option<f32> {
    seconds.is_finite().then(|| seconds.clamp(0.0, CAMERA_ANIMATION_SECONDS))
}

/// The shader parameters of the frame block (`params[0..16]` of the renderer's `Frame`).
pub const SHADER_PARAMS: u8 = 16;
/// The shader slots of `[[shader]]` in `mod.toml`, in this order: lighting, fog, water, sky, shadow, post.
pub const SHADER_SLOTS: u8 = 6;

/// Whether a `SetShaderParam` names a real slot and parameter and carries only finite numbers.
#[must_use]
pub fn shader_param_ok(slot: u8, index: u8, value: [f32; 4]) -> bool {
    slot < SHADER_SLOTS && index < SHADER_PARAMS && value.iter().all(|v| v.is_finite())
}

/// The lowest the light comes, in degrees above the horizon. A lower sun's shadows would run off across the city,
/// so near sunrise and sunset, and through the twilight, the light keeps the sun's heading at this height.
pub const LOWEST_LIGHT_DEG: f32 = 8.0;

/// The sun's daily path a mod with the `shaders` capability hands the host (`crate::CameraCommand::SetSunPath`). Each frame the
/// host places the sun on it by the game's visual clock (the lighting manager's time of day): the shadow map is lit
/// from there and the frame block's `sun_dir_view` points along its light. Outside the day and its twilights there
/// is no light: no shadow pass runs and `sun_dir_view` is zero.
///
/// The sun rises at `rise_heading_deg`, crosses the sky on a great circle to set opposite and is highest
/// (`peak_elevation_deg`, leaning a quarter turn on from the rise heading) at `noon`, as the real sun on the
/// equinox, so the tip of a shadow moves across the ground along a straight line. The noon need not be halfway: an
/// early one gives a short morning and a long afternoon. The light never comes lower than [`LOWEST_LIGHT_DEG`];
/// for `twilight_hours` before sunrise and after sunset it stays at that height where the sun rises or set, the
/// glow of the sky over it, for the shadows to fade away in.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SunPath {
    /// The hour (0..=12) the sun rises.
    pub sunrise: f32,
    /// The hour the sun is highest, between sunrise and sunset.
    pub noon: f32,
    /// The hour (12..=24) the sun sets.
    pub sunset: f32,
    /// The hours (0..=3) the light outlasts the sun at either end of the day.
    pub twilight_hours: f32,
    /// The highest elevation above the horizon, in degrees (10..=89).
    pub peak_elevation_deg: f32,
    /// Where the sun rises, in degrees on the ground plane from the city's +x axis towards its +z axis.
    pub rise_heading_deg: f32,
}

impl SunPath {
    /// The path the host applies: `None` when a value is not a number, otherwise every value pulled into its range
    /// (see the fields).
    #[must_use]
    pub fn clamped(self) -> Option<SunPath> {
        let values =
            [self.sunrise, self.noon, self.sunset, self.twilight_hours, self.peak_elevation_deg, self.rise_heading_deg];
        let sunrise = self.sunrise.clamp(0.0, 12.0);
        let sunset = self.sunset.clamp(12.0, 24.0);
        values.iter().all(|v| v.is_finite()).then(|| SunPath {
            sunrise,
            noon: self.noon.clamp(sunrise, sunset),
            sunset,
            twilight_hours: self.twilight_hours.clamp(0.0, 3.0),
            peak_elevation_deg: self.peak_elevation_deg.clamp(10.0, 89.0),
            rise_heading_deg: self.rise_heading_deg.rem_euclid(360.0),
        })
    }

    /// The unit direction the light travels at `hour` (y is negative: the light comes down), or `None` outside the
    /// day and its twilights, and for a day of no length.
    #[must_use]
    pub fn light_direction(&self, hour: f32) -> Option<[f32; 3]> {
        let lit = hour > self.sunrise - self.twilight_hours && hour < self.sunset + self.twilight_hours;
        if !(lit && self.sunset > self.sunrise) {
            return None;
        }
        // How far along its half circle the sun is: 0 rising, a half at noon, 1 setting; held at either end
        // through the twilight.
        let t = if hour < self.noon {
            0.5 * (hour - self.sunrise) / (self.noon - self.sunrise).max(1e-3)
        } else {
            0.5 + 0.5 * (hour - self.noon) / (self.sunset - self.noon).max(1e-3)
        };
        let (along, up) = (std::f32::consts::PI * t.clamp(0.0, 1.0)).sin_cos();
        let (rise_z, rise_x) = self.rise_heading_deg.to_radians().sin_cos();
        let (peak_y, peak_ground) = self.peak_elevation_deg.to_radians().sin_cos();
        // The sun on its circle: from the rising point on the horizon towards the noon sun, a quarter turn on.
        let rising = [rise_x, 0.0, rise_z];
        let noon = [-rise_z * peak_ground, peak_y, rise_x * peak_ground];
        let [x, y, z] = [0, 1, 2].map(|k| -(up * rising[k] + along * noon[k]));
        let (low_y, low_ground) = LOWEST_LIGHT_DEG.to_radians().sin_cos();
        if -y >= low_y {
            return Some([x, y, z]);
        }
        // Lifted to the lowest height on the same heading (never straight up or down here, so the heading is
        // defined).
        let ground = (x * x + z * z).sqrt();
        Some([x / ground * low_ground, -low_y, z / ground * low_ground])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_finite_values_are_refused() {
        let pose = CameraPose { distance: f32::NAN, ..CameraPose::default() };
        assert!(!pose.is_finite());
        assert!(CameraPose::default().is_finite());
        assert!(!CameraLens { fov_y_deg: f32::INFINITY, near: 1.0, far: 2.0 }.is_finite());
        assert!(
            !CameraLimits {
                pitch_min_deg: 0.0,
                pitch_max_deg: f32::NAN,
                dist_min: 1.0,
                dist_max: 2.0,
                target_bounds: None
            }
            .is_finite()
        );
        assert_eq!(clamp_animation_seconds(f32::NAN), None);
        assert_eq!(clamp_animation_seconds(-1.0), Some(0.0));
        assert_eq!(clamp_animation_seconds(1e9), Some(CAMERA_ANIMATION_SECONDS));
    }

    #[test]
    fn pose_defaults_and_zoom_clamps() {
        let pose = CameraPose::default();
        assert_eq!(pose, CameraPose::DEFAULT);
        assert_eq!(pose.zoom_mult, 1.0);
        assert_eq!(pose.zoom_stage, None);
        let wild = CameraPose { zoom_mult: 100.0, zoom_stage: Some(9), ..pose };
        let applied = wild.clamped().expect("finite");
        assert_eq!(applied.zoom_mult, 4.0);
        assert_eq!(applied.zoom_stage, Some(5));
        let small = CameraPose { zoom_mult: 0.0, zoom_stage: Some(0), ..pose }.clamped().expect("finite");
        assert_eq!((small.zoom_mult, small.zoom_stage), (0.25, Some(1)));
        assert_eq!(CameraPose { zoom_mult: f32::NAN, ..pose }.clamped(), None);
        assert!(!CameraPose { zoom_mult: f32::INFINITY, ..pose }.is_finite());
    }

    #[test]
    fn limits_check_the_target_bounds() {
        let base = CameraLimits {
            pitch_min_deg: 10.0,
            pitch_max_deg: 80.0,
            dist_min: 5.0,
            dist_max: 900.0,
            target_bounds: None,
        };
        assert!(base.is_valid());
        assert!(CameraLimits { target_bounds: Some([0.0, 0.0, 1024.0, 1024.0]), ..base }.is_valid());
        assert!(!CameraLimits { target_bounds: Some([0.0, f32::NAN, 1.0, 1.0]), ..base }.is_finite());
        let inverted = CameraLimits { target_bounds: Some([10.0, 0.0, 1.0, 1.0]), ..base };
        assert!(inverted.is_finite());
        assert!(!inverted.is_valid());
    }

    fn path() -> SunPath {
        SunPath {
            sunrise: 6.0,
            noon: 12.0,
            sunset: 18.0,
            twilight_hours: 0.0,
            peak_elevation_deg: 60.0,
            rise_heading_deg: 0.0,
        }
    }

    fn elevation(d: [f32; 3]) -> f32 {
        (-d[1]).asin().to_degrees()
    }

    fn heading(d: [f32; 3]) -> f32 {
        d[2].atan2(d[0]).to_degrees()
    }

    /// Behaviour: with an early noon the sun is highest at that hour, and it climbs as high in the first half of the
    /// short morning as it is in the first half of the long afternoon: the same path, crossed faster before noon.
    /// Why: the morning city is the plainer one, so a mod may give the afternoon most of the day.
    #[test]
    fn an_early_noon_gives_a_short_morning_and_a_long_afternoon() {
        let p = SunPath { noon: 10.0, ..path() };
        let top = p.light_direction(10.0).expect("day");
        assert!((elevation(top) - 60.0).abs() < 1e-3, "{top:?}");
        for hour in [9.0, 11.0] {
            assert!(elevation(p.light_direction(hour).expect("day")) < 60.0 - 1.0, "{hour}");
        }
        let morning = elevation(p.light_direction(8.0).expect("day"));
        let afternoon = elevation(p.light_direction(14.0).expect("day"));
        assert!((morning - afternoon).abs() < 1e-3, "{morning} vs {afternoon}");
    }

    /// Behaviour: the light never comes lower than `LOWEST_LIGHT_DEG`; for the twilight hours after sunset (and
    /// before sunrise) it stays at that height on the heading where the sun set (or will rise), turning without a
    /// jump at sunset, and after the twilight there is none.
    /// Why: the shadows of the twilight fade away under the sky's glow instead of vanishing with the sun, and a
    /// light on the horizon would stretch them across the whole city.
    #[test]
    fn the_light_stays_low_through_the_twilight() {
        let p = SunPath { twilight_hours: 1.0, ..path() };
        for hour in [5.1, 6.0, 6.2, 9.0, 12.0, 17.8, 18.0, 18.9] {
            let d = p.light_direction(hour).expect("light");
            assert!(elevation(d) > LOWEST_LIGHT_DEG - 1e-3, "{hour}: {d:?}");
            assert!(((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() - 1.0).abs() < 1e-5);
        }
        let set = p.light_direction(17.9999).expect("day");
        let dusk = p.light_direction(18.5).expect("twilight");
        assert!((elevation(dusk) - LOWEST_LIGHT_DEG).abs() < 1e-3, "{dusk:?}");
        assert!(close(set, dusk), "{set:?} -> {dusk:?}");
        let rise = p.light_direction(6.0001).expect("day");
        let dawn = p.light_direction(5.5).expect("twilight");
        assert!(close(rise, dawn), "{dawn:?} -> {rise:?}");
        assert!((heading(dawn) - heading(dusk)).abs() > 179.0);
        for hour in [4.9, 19.1] {
            assert_eq!(p.light_direction(hour), None, "{hour}");
        }
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
    }

    /// Behaviour: at midday the light comes down at the peak elevation, halfway between the rise and the set
    /// heading; early in the day it travels away from the rise heading, late in the day towards it; the direction
    /// is a unit vector. Why: the host turns this direction into the shadow map's light and the frame block's sun.
    #[test]
    fn the_sun_rises_climbs_and_sets_along_its_path() {
        let p = path();
        let noon = p.light_direction(12.0).expect("day");
        let (s, c) = (60f32.to_radians().sin(), 60f32.to_radians().cos());
        assert!(close(noon, [0.0, -s, -c]), "{noon:?}");
        let morning = p.light_direction(6.5).expect("day");
        assert!(morning[0] < -0.9 && morning[1] < 0.0, "{morning:?}");
        let evening = p.light_direction(17.5).expect("day");
        assert!(evening[0] > 0.9 && evening[1] < 0.0, "{evening:?}");
        for hour in [6.1, 9.0, 12.0, 15.0, 17.9] {
            let d = p.light_direction(hour).expect("day");
            assert!(((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() - 1.0).abs() < 1e-5);
        }
    }

    /// Behaviour: through the day the tip of a post's shadow moves along one straight line, parallel to the line
    /// from the sunrise to the sunset heading: long on the far side in the morning, shortest at noon, long on the
    /// rising side in the evening. Why: the sun crosses the sky on a great circle (as on the equinox), so a shadow
    /// sweeps across the ground in a straight line instead of swinging round its foot.
    #[test]
    fn a_shadow_tip_moves_along_a_straight_line() {
        let p = path();
        let tip = |hour: f32| {
            let d = p.light_direction(hour).expect("day");
            [d[0] / -d[1], d[2] / -d[1]]
        };
        let side = -1.0 / 60f32.to_radians().tan();
        let mut last = f32::NEG_INFINITY;
        for hour in [7.0, 8.0, 10.0, 12.0, 14.0, 16.0, 17.0] {
            let [along, across] = tip(hour);
            assert!((across - side).abs() < 1e-4, "{hour}: {across} off the line at {side}");
            assert!(along > last, "{hour}: the tip moves one way");
            last = along;
        }
        assert!(tip(7.0)[0] < -3.0 && tip(17.0)[0] > 3.0);
    }

    /// Behaviour: before sunrise and after sunset there is no sun (no shadow pass), nor for an hour that is not a
    /// number.
    #[test]
    fn there_is_no_sun_at_night() {
        let p = path();
        for hour in [0.0, 5.9, 18.1, 23.9, f32::NAN] {
            assert_eq!(p.light_direction(hour), None, "{hour}");
        }
    }

    /// Behaviour: the host refuses a path with a value that is not a number and pulls the rest into range:
    /// sunrise in the morning, sunset in the afternoon, the peak between 10 and 89 degrees and the heading into
    /// 0..360.
    #[test]
    fn a_sun_path_is_clamped_before_use() {
        assert_eq!(SunPath { sunset: f32::NAN, ..path() }.clamped(), None);
        let wild = SunPath {
            sunrise: -3.0,
            noon: 40.0,
            sunset: 30.0,
            twilight_hours: 9.0,
            peak_elevation_deg: 120.0,
            rise_heading_deg: -90.0,
        };
        let applied = wild.clamped().expect("finite");
        assert_eq!(applied.sunrise, 0.0);
        assert_eq!(applied.sunset, 24.0);
        assert_eq!(applied.noon, 24.0);
        assert_eq!(applied.twilight_hours, 3.0);
        assert_eq!(SunPath { noon: 1.0, ..path() }.clamped().map(|p| p.noon), Some(6.0));
        assert_eq!(applied.peak_elevation_deg, 89.0);
        assert_eq!(applied.rise_heading_deg, 270.0);
        let flat = SunPath { peak_elevation_deg: 0.0, sunrise: 13.0, sunset: 11.0, ..path() }.clamped().unwrap();
        assert_eq!((flat.peak_elevation_deg, flat.sunrise, flat.sunset), (10.0, 12.0, 12.0));
        assert_eq!(flat.light_direction(12.0), None, "a day of no length has no sun");
    }

    #[test]
    fn only_classic_is_the_games_camera() {
        assert!(!CameraMode::Classic.is_mod_camera());
        assert!(CameraMode::Free.is_mod_camera());
        assert!(CameraMode::Orthographic.is_mod_camera());
    }

    #[test]
    fn shader_params_are_bounded() {
        assert!(shader_param_ok(0, 15, [1.0; 4]));
        assert!(!shader_param_ok(0, 16, [1.0; 4]));
        assert!(!shader_param_ok(SHADER_SLOTS, 0, [1.0; 4]));
        assert!(!shader_param_ok(0, 0, [0.0, f32::NAN, 0.0, 0.0]));
    }
}
