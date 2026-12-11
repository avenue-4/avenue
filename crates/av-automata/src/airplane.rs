//! Static-array destructor for [`K_SKYWRITING_EFFECT_NAME`]: frees its six long strings from last to first when they are heap-allocated.
//! Rust never destroys statics, so it has no body here.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;

use crate::aircraft::{AircraftClass, with_aircraft_manager_random};
use crate::automata::{Automaton, AutomatonClass, K_UNINIT_3D_VECTOR};
use crate::automata_scripts::{group_drive_params, group_player_drive_params};

/// Model up axis: (0, 1, 0).
pub const K_MODEL_UP: Vector3 = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
/// Model facing axis: (0, 0, 1).
pub const K_MODEL_FACING: Vector3 = Vector3 { x: 0.0, y: 0.0, z: 1.0 };
/// Model left axis: (1, 0, 0).
pub const K_MODEL_LEFT: Vector3 = Vector3 { x: 1.0, y: 0.0, z: 0.0 };
/// World up axis: (0, 1, 0).
pub const K_WORLD_UP: Vector3 = Vector3 { x: 0.0, y: 1.0, z: 0.0 };

/// The six skywriting effect names, stored as short strings written in place (lengths 30, 32, 30, 28, 32 and 26).
pub const K_SKYWRITING_EFFECT_NAME: [&str; 6] =
    ["skywritingwhite", "skywritingyellow", "skywritinggreen", "skywritingblue", "skywritingpurple", "skywritingred"];

/// Process-wide constants (percentage zero and one hundred, the zero and one vectors, colour values, the four axis vectors and the six effect names).
/// They are all plain constants here, so there is nothing to run at startup.
pub fn global_init() {}

/// Applies the x86 SSE NaN rules to the result `r` of an operation on `a` (destination) and `b`
/// (source). A NaN `a` wins, then a NaN `b`, each keeping its payload with the quiet bit set; a
/// NaN made from two numbers is the default NaN (0xffc00000). The NaN is built from the operand
/// bits because Rust leaves the payload of an arithmetic NaN unspecified.
fn x86_nan(r: f32, a: f32, b: f32) -> f32 {
    const QUIET_BIT: u32 = 0x0040_0000;
    if a.is_nan() {
        f32::from_bits(a.to_bits() | QUIET_BIT)
    } else if b.is_nan() {
        f32::from_bits(b.to_bits() | QUIET_BIT)
    } else if r.is_nan() {
        f32::from_bits(0xffc0_0000)
    } else {
        r
    }
}
pub(crate) fn mulss(a: f32, b: f32) -> f32 {
    x86_nan(a * b, a, b)
}
pub(crate) fn addss(a: f32, b: f32) -> f32 {
    x86_nan(a + b, a, b)
}
pub(crate) fn subss(a: f32, b: f32) -> f32 {
    x86_nan(a - b, a, b)
}
pub(crate) fn divss(a: f32, b: f32) -> f32 {
    x86_nan(a / b, a, b)
}
pub(crate) fn sqrtss(a: f32) -> f32 {
    x86_nan(a.sqrt(), a, 0.0)
}

/// Returns (sin, cos) of `a`, evaluated in double precision and rounded to float; matches the `x86_64` libm except for infinite inputs.
fn sincosf(a: f32) -> (f32, f32) {
    let d = f64::from(a);
    (d.sin().to_f32_lossy(), d.cos().to_f32_lossy())
}

/// Reciprocal square root, correctly rounded to float, as the acos routine computes it internally.
fn rsqrtss(d: f32) -> f32 {
    (1.0 / f64::from(d).sqrt()).to_f32_lossy()
}

/// acos matching the macOS `x86_64` libm, which is not correctly rounded: `f32::acos` differs from it on roughly 18% of arguments.
fn acosf(v: f32) -> f32 {
    let k = f64::from_bits;
    let (c740, c748, c750, c758) =
        (k(0x3FF9_21FB_5444_2D18), k(0x4009_21FB_5444_2D18), k(0xBFB1_F1B8_1164_C324), k(0x3F58_2BAA_BF9A_AC5E));
    let (c768, c770, pi_f) = (k(0x4013_FFFF_ED40_0007), k(0xC00A_AAAA_BC2A_AAAF), k(0x4009_21FB_3FA6_DEFC));
    let (a780, a788, a790, a798) =
        (k(0x3FF9_249F_14B9_7277), k(0xBFF8_99ED_2105_5CD3), k(0x3FF4_08A2_1C01_FB5A), k(0x3FFE_6388_36E9_888E));
    let (a7a0, a7a8, a7b0, a7b8) =
        (k(0x402D_75F3_135B_1D17), k(0x403B_17BE_5D0D_ECD9), k(0x4005_BF7E_F31D_03E9), k(0xC021_36F5_A328_AFC8));
    let t = k(0x3FE3_D70A_4000_0000);
    let x = f64::from(v);
    let tail = |d: f64, lo: f64, hi: f64, c: f64| {
        let r = f64::from(rsqrtss(d.to_f32_lossy()));
        let d2 = d * r;
        let r2 = r * d2;
        (lo * d2) * (hi * c) * ((c770 + r2) * r2 + c768)
    };
    if x > t {
        if x >= 1.0 {
            return if x == 1.0 { 0.0 } else { f32::from_bits(0xffc0_0000) };
        }
        return tail(1.0 - x, (a7b0 + x) * x + a7a0, (a7b8 + x) * x + a7a8, c758).to_f32_lossy();
    }
    if !(x >= -t) {
        if x > -1.0 {
            return (tail(1.0 + x, (a7b0 - x) * x - a7a0, (a7b8 - x) * x - a7a8, -c758) + c748).to_f32_lossy();
        }
        if x.is_nan() {
            return f32::from_bits(v.to_bits() | 0x0040_0000);
        }
        return if x == -1.0 { pi_f.to_f32_lossy() } else { f32::from_bits(0xffc0_0000) };
    }
    let x2 = x * x;
    let lo = ((a780 + x2) * x2 + a790) * (c750 * x);
    let hi = ((a788 + x2) * x2 + a798) * x2;
    (lo * hi - (x - c740)).to_f32_lossy()
}

/// The float 1.0.
const K_ONE: f32 = 1.0;
/// Tolerance below which speed counts as zero (0.0001).
const K_EPS: f32 = f32::from_bits(0x38d1_b717);
/// Integration step (0.1 s) of the climb, descent and turn searches and of drag.
const K_0_1: f32 = f32::from_bits(0x3dcc_cccd);
/// Largest angle of attack (pi/2).
const K_HALF_PI: f32 = f32::from_bits(0x3fc9_0fdb);
/// Gravity: -9.8.
const K_GRAVITY: f32 = f32::from_bits(0xc11c_cccd);
/// Controls for the climb search: pitch 1, roll 0, yaw 0, throttle 1, flaps 1.0, and a final field of 0.
const K_CLIMB_CONTROLS: AirplaneControls =
    AirplaneControls { pitch: 1.0, roll: 0.0, yaw: 0.0, throttle: 1.0, flaps: 1.0, pitch_trim: 0.0 };

/// Pilot controls read by the physics: pitch (the trim value is added to it), roll, yaw, throttle (scaled by the thrust parameter), and flaps (lift is scaled by 1 + flaps times the flap parameter).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AirplaneControls {
    pub pitch: f32,
    pub roll: f32,
    pub yaw: f32,
    pub throttle: f32,
    pub flaps: f32,
    pub pitch_trim: f32,
}

type Mat3 = [[f32; 3]; 3];

/// The rotation matrix of the quaternion (x, y, z, w) as the original inlines it (the same
/// sequence as watercraft.rs's `quat_matrix)`: rows (1-2y²-2z², 2xy+2zw, 2xz-2wy), ...
fn quat_matrix(x: f32, y: f32, z: f32, w: f32) -> Mat3 {
    let yy = mulss(y, y);
    let yy2 = addss(yy, yy);
    let xx = mulss(x, x);
    let xx2 = addss(xx, xx);
    let zz = mulss(z, z);
    let zz2 = addss(zz, zz);
    let a = subss(1.0, xx2);
    let m22 = subss(a, yy2);
    let m11 = subss(a, zz2);
    let m00 = subss(subss(1.0, yy2), zz2);
    let xz = mulss(x, z);
    let xz2 = addss(xz, xz);
    let wx = mulss(w, x);
    let xy = mulss(x, y);
    let xy2 = addss(xy, xy);
    let wx2 = addss(wx, wx);
    let wy = mulss(w, y);
    let yz = mulss(y, z);
    let yz2 = addss(yz, yz);
    let wy2 = addss(wy, wy);
    let zw = mulss(z, w);
    let zw2 = addss(zw, zw);
    [
        [m00, addss(xy2, zw2), subss(xz2, wy2)],
        [subss(xy2, zw2), m11, addss(yz2, wx2)],
        [addss(wy2, xz2), subss(yz2, wx2), m22],
    ]
}

/// The rotation about a unit `axis` by the angle whose half has sine `s` and cosine `c`
/// (quaternion `axis * s`, `c`).
fn axis_matrix(axis: &Vector3, s: f32, c: f32) -> Mat3 {
    quat_matrix(mulss(axis.x, s), mulss(axis.y, s), mulss(axis.z, s), c)
}

/// `m * v` as the original sums each row: (v.x*m0 + v.y*m1) + v.z*m2 (the machine code swaps
/// some operands of a single add or multiply, which gives the same float).
fn rot(m: &Mat3, v: &Vector3) -> Vector3 {
    let r = |i: usize| addss(addss(mulss(v.x, m[i][0]), mulss(v.y, m[i][1])), mulss(v.z, m[i][2]));
    Vector3 { x: r(0), y: r(1), z: r(2) }
}

/// The inline normalize: `k_one` / sqrt((x² + y²) + z²), then each component times it.
fn normalize3(v: &Vector3) -> Vector3 {
    let k = divss(K_ONE, sqrtss(addss(addss(mulss(v.x, v.x), mulss(v.y, v.y)), mulss(v.z, v.z))));
    Vector3 { x: mulss(v.x, k), y: mulss(v.y, k), z: mulss(k, v.z) }
}

/// The inline cross product a × b.
fn cross(a: &Vector3, b: &Vector3) -> Vector3 {
    Vector3 {
        x: subss(mulss(a.y, b.z), mulss(a.z, b.y)),
        y: subss(mulss(a.z, b.x), mulss(a.x, b.z)),
        z: subss(mulss(a.x, b.y), mulss(a.y, b.x)),
    }
}

/// |v|² as the original sums it: z² + (x² + y²).
fn len_sq(v: &Vector3) -> f32 {
    addss(mulss(v.z, v.z), addss(mulss(v.x, v.x), mulss(v.y, v.y)))
}

/// Clamps the step `d` to the range [-lim, lim]; a NaN `d` passes through unchanged.
fn step_clamp(d: f32, lim: f32) -> f32 {
    let neg = -lim;
    let hi = if lim < d { lim } else { d };
    if d < neg { neg } else { hi }
}

/// The base aircraft part comes through [`AirplaneClass`] (as the helicopter's).
/// This struct keeps only the members that come after the base part.
pub struct Airplane {
    pub(crate) st: RefCell<AirplaneState>,
    /// The four effects Init creates (shared references to `VisualEffectInterface`).
    pub engine_idle_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    pub engine_running_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    pub indicator_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    pub drop_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The active-fire occupant filter that Init creates, held in a reference-counted pointer.
    pub fire_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
}

/// Plain-data state of [`Airplane`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy)]
pub(crate) struct AirplaneState {
    /// Mode value: 1 or less on the ground, 2 or more flying.
    pub airplane_state: i32,
    /// Controls.
    pub controls: AirplaneControls,
    /// Set to `k_zero` in the constructor and Init.
    pub skywriting_reg_point: Vector3,
    pub skywriting_index: i32,
    pub dropping_active: u8,
    /// Timer for behavior 53 of the pursue goal AI, stored as a float.
    pub drop_timer: f32,
    /// Set to 3 by the constructor.
    pub drops_left: i32,
    pub velocity: Vector3,
    /// Pitch, roll and heading angles, in radians. The orientation update turns them.
    pub pitch_angle: f32,
    pub roll_angle: f32,
    pub heading: f32,
    /// The drive parameters:
    /// mass, lift coefficient, minimum and maximum speed, pitch/roll rates, ..., thrust.
    pub mass: f32,
    pub lift_coefficient: f32,
    pub min_speed: f32,
    pub max_speed: f32,
    pub pitch_rate: f32,
    pub roll_rate: f32,
    pub params_39c: f32,
    pub params_3a0: f32,
    pub params_3a4: f32,
    pub max_pitch: f32,
    pub max_roll: f32,
    pub yaw_rate: f32,
    pub thrust: f32,
    pub flaps_lift_factor: f32,
    /// Set during initialization. Used when picking the runway direction and the approach box, and
    /// when following a vector and turning.
    pub climb_slope: f32,
    pub descent_slope: f32,
    pub turn_rate: f32,
    pub lift_angle_peak: f32,
    pub lift_coef_zero: f32,
    pub lift_coef_peak: f32,
    pub lift_coef_stall: f32,
    /// The take-off and landing states, used by the take-off and landing routines.
    pub take_off_state: i32,
    pub landing_state: i32,
    pub circle_origin: Vector3,
    /// The approach box corners, picked by the approach box routine.
    pub approach_box: [Vector3; 4],
    pub approach_corner: i32,
    /// The runway direction, as picked by the runway picking routine.
    pub runway_direction: Vector3,
    pub turn_state: i32,
    /// The player drive parameters.
    pub throttle_rate: f32,
    pub min_throttle_flying: f32,
    pub roll_control_rate: f32,
    pub pitch_control_rate: f32,
    pub pitch_down_rate: f32,
    pub flaps_rate: f32,
    pub flaps_down_rate: f32,
    pub approach_throttle: f32,
    pub descent_pitch: f32,
    pub max_trim: f32,
    pub yaw_control_rate: f32,
    pub trim_rate: f32,
    /// The call number, read and written through its getter and setter.
    pub call_number: u16,
    /// The airplane's dispatch state, as a plain integer code.
    pub dispatch_state: i32,
    /// Starts as the placeholder vector set by the constructor, used by `AI_PursueGoal`.
    pub pursue_target: Vector3,
    /// Set by Read and read by Init.
    pub home_read: u8,
    pub home_position: Vector3,
}

impl Airplane {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&AirplaneState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `airplane_state` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_airplane_state(&self, v: i32) {
        self.st.borrow_mut().airplane_state = v;
    }
    /// Stores `controls` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_controls(&self, v: AirplaneControls) {
        self.st.borrow_mut().controls = v;
    }
    /// Stores `skywriting_reg_point` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_skywriting_reg_point(&self, v: Vector3) {
        self.st.borrow_mut().skywriting_reg_point = v;
    }
    /// Stores `skywriting_index` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_skywriting_index(&self, v: i32) {
        self.st.borrow_mut().skywriting_index = v;
    }
    /// Stores `dropping_active` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_dropping_active(&self, v: u8) {
        self.st.borrow_mut().dropping_active = v;
    }
    /// Stores `drop_timer` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_drop_timer(&self, v: f32) {
        self.st.borrow_mut().drop_timer = v;
    }
    /// Stores `drops_left` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_drops_left(&self, v: i32) {
        self.st.borrow_mut().drops_left = v;
    }
    /// Stores `velocity` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_velocity(&self, v: Vector3) {
        self.st.borrow_mut().velocity = v;
    }
    /// Stores `pitch_angle` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_pitch_angle(&self, v: f32) {
        self.st.borrow_mut().pitch_angle = v;
    }
    /// Stores `roll_angle` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_roll_angle(&self, v: f32) {
        self.st.borrow_mut().roll_angle = v;
    }
    /// Stores `heading` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_heading(&self, v: f32) {
        self.st.borrow_mut().heading = v;
    }
    /// Stores `mass` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_mass(&self, v: f32) {
        self.st.borrow_mut().mass = v;
    }
    /// Stores `lift_coefficient` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_lift_coefficient(&self, v: f32) {
        self.st.borrow_mut().lift_coefficient = v;
    }
    /// Stores `min_speed` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_min_speed(&self, v: f32) {
        self.st.borrow_mut().min_speed = v;
    }
    /// Stores `max_speed` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_max_speed(&self, v: f32) {
        self.st.borrow_mut().max_speed = v;
    }
    /// Stores `pitch_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_pitch_rate(&self, v: f32) {
        self.st.borrow_mut().pitch_rate = v;
    }
    /// Stores `roll_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_roll_rate(&self, v: f32) {
        self.st.borrow_mut().roll_rate = v;
    }
    /// Stores `params_39c` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_params_39c(&self, v: f32) {
        self.st.borrow_mut().params_39c = v;
    }
    /// Stores `params_3a0` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_params_3a0(&self, v: f32) {
        self.st.borrow_mut().params_3a0 = v;
    }
    /// Stores `params_3a4` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_params_3a4(&self, v: f32) {
        self.st.borrow_mut().params_3a4 = v;
    }
    /// Stores `max_pitch` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_max_pitch(&self, v: f32) {
        self.st.borrow_mut().max_pitch = v;
    }
    /// Stores `max_roll` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_max_roll(&self, v: f32) {
        self.st.borrow_mut().max_roll = v;
    }
    /// Stores `yaw_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_yaw_rate(&self, v: f32) {
        self.st.borrow_mut().yaw_rate = v;
    }
    /// Stores `thrust` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_thrust(&self, v: f32) {
        self.st.borrow_mut().thrust = v;
    }
    /// Stores `flaps_lift_factor` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_flaps_lift_factor(&self, v: f32) {
        self.st.borrow_mut().flaps_lift_factor = v;
    }
    /// Stores `climb_slope` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_climb_slope(&self, v: f32) {
        self.st.borrow_mut().climb_slope = v;
    }
    /// Stores `descent_slope` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_descent_slope(&self, v: f32) {
        self.st.borrow_mut().descent_slope = v;
    }
    /// Stores `turn_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_turn_rate(&self, v: f32) {
        self.st.borrow_mut().turn_rate = v;
    }
    /// Stores `lift_angle_peak` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_lift_angle_peak(&self, v: f32) {
        self.st.borrow_mut().lift_angle_peak = v;
    }
    /// Stores `lift_coef_zero` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_lift_coef_zero(&self, v: f32) {
        self.st.borrow_mut().lift_coef_zero = v;
    }
    /// Stores `lift_coef_peak` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_lift_coef_peak(&self, v: f32) {
        self.st.borrow_mut().lift_coef_peak = v;
    }
    /// Stores `lift_coef_stall` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_lift_coef_stall(&self, v: f32) {
        self.st.borrow_mut().lift_coef_stall = v;
    }
    /// Stores `take_off_state` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_take_off_state(&self, v: i32) {
        self.st.borrow_mut().take_off_state = v;
    }
    /// Stores `landing_state` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_landing_state(&self, v: i32) {
        self.st.borrow_mut().landing_state = v;
    }
    /// Stores `circle_origin` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_circle_origin(&self, v: Vector3) {
        self.st.borrow_mut().circle_origin = v;
    }
    /// Stores `approach_box` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_approach_box(&self, v: [Vector3; 4]) {
        self.st.borrow_mut().approach_box = v;
    }
    /// Stores `approach_corner` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_approach_corner(&self, v: i32) {
        self.st.borrow_mut().approach_corner = v;
    }
    /// Stores `runway_direction` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_runway_direction(&self, v: Vector3) {
        self.st.borrow_mut().runway_direction = v;
    }
    /// Stores `turn_state` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_turn_state(&self, v: i32) {
        self.st.borrow_mut().turn_state = v;
    }
    /// Stores `throttle_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_throttle_rate(&self, v: f32) {
        self.st.borrow_mut().throttle_rate = v;
    }
    /// Stores `min_throttle_flying` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_min_throttle_flying(&self, v: f32) {
        self.st.borrow_mut().min_throttle_flying = v;
    }
    /// Stores `roll_control_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_roll_control_rate(&self, v: f32) {
        self.st.borrow_mut().roll_control_rate = v;
    }
    /// Stores `pitch_control_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_pitch_control_rate(&self, v: f32) {
        self.st.borrow_mut().pitch_control_rate = v;
    }
    /// Stores `pitch_down_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_pitch_down_rate(&self, v: f32) {
        self.st.borrow_mut().pitch_down_rate = v;
    }
    /// Stores `flaps_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_flaps_rate(&self, v: f32) {
        self.st.borrow_mut().flaps_rate = v;
    }
    /// Stores `flaps_down_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_flaps_down_rate(&self, v: f32) {
        self.st.borrow_mut().flaps_down_rate = v;
    }
    /// Stores `approach_throttle` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_approach_throttle(&self, v: f32) {
        self.st.borrow_mut().approach_throttle = v;
    }
    /// Stores `descent_pitch` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_descent_pitch(&self, v: f32) {
        self.st.borrow_mut().descent_pitch = v;
    }
    /// Stores `max_trim` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_max_trim(&self, v: f32) {
        self.st.borrow_mut().max_trim = v;
    }
    /// Stores `yaw_control_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_yaw_control_rate(&self, v: f32) {
        self.st.borrow_mut().yaw_control_rate = v;
    }
    /// Stores `trim_rate` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_trim_rate(&self, v: f32) {
        self.st.borrow_mut().trim_rate = v;
    }
    /// Stores `call_number` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_call_number(&self, v: u16) {
        self.st.borrow_mut().call_number = v;
    }
    /// Stores `dispatch_state` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_dispatch_state(&self, v: i32) {
        self.st.borrow_mut().dispatch_state = v;
    }
    /// Stores `pursue_target` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_pursue_target(&self, v: Vector3) {
        self.st.borrow_mut().pursue_target = v;
    }
    /// Stores `home_read` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_home_read(&self, v: u8) {
        self.st.borrow_mut().home_read = v;
    }
    /// Stores `home_position` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_home_position(&self, v: Vector3) {
        self.st.borrow_mut().home_position = v;
    }
}

/// The airplane object as the other tickets reach it: the base parts through
/// [`AircraftClass`], the airplane's own members through `airplane()`.
pub trait AirplaneClass: AircraftClass {
    fn airplane(&self) -> &Airplane;
}

impl Airplane {
    /// Builds the airplane on top of the base automaton: sets the members in [`Self::fields`], then sets the base orientation to the model facing.
    pub fn new(base: &Automaton) -> Self {
        let a = Self::fields();
        base.orientation.set(K_MODEL_FACING);
        a
    }

    /// Initial member values: zero for the mode, the call number and dispatch state, most counters and the controls; effect handles are none; the zero vector where noted; the uninitialised-marker vector where noted; a count of 3; the tuning values 0.4, 0.3, 0.2, 1.0, 0.5, 0.2, 0.1, 0.3, 0.1, 0.2, 0.2 and 0.1 in order.
    /// Drive parameters start at 0.0 until `load_drive_parameters` fills them in.
    pub fn fields() -> Self {
        let zero = Vector3::default();
        let f = f32::from_bits;
        Self {
            st: RefCell::new(AirplaneState {
                airplane_state: 0,
                controls: AirplaneControls::default(),
                skywriting_reg_point: zero,
                skywriting_index: 0,
                dropping_active: 0,
                drop_timer: 0.0,
                drops_left: 3,
                velocity: zero,
                pitch_angle: 0.0,
                roll_angle: 0.0,
                heading: 0.0,
                mass: 0.0,
                lift_coefficient: 0.0,
                min_speed: 0.0,
                max_speed: 0.0,
                pitch_rate: 0.0,
                roll_rate: 0.0,
                params_39c: 0.0,
                params_3a0: 0.0,
                params_3a4: 0.0,
                max_pitch: 0.0,
                max_roll: 0.0,
                yaw_rate: 0.0,
                thrust: 0.0,
                flaps_lift_factor: 0.0,
                climb_slope: 0.0,
                descent_slope: 0.0,
                turn_rate: 0.0,
                lift_angle_peak: 0.0,
                lift_coef_zero: 0.0,
                lift_coef_peak: 0.0,
                lift_coef_stall: 0.0,
                take_off_state: 0,
                landing_state: 0,
                circle_origin: zero,
                approach_box: [zero; 4],
                approach_corner: 0,
                runway_direction: zero,
                turn_state: 0,
                throttle_rate: f(0x3ecc_cccd),
                min_throttle_flying: f(0x3e99_999a),
                roll_control_rate: f(0x3e4c_cccd),
                pitch_control_rate: f(0x3f80_0000),
                pitch_down_rate: f(0x3f00_0000),
                flaps_rate: f(0x3e4c_cccd),
                flaps_down_rate: f(0x3dcc_cccd),
                approach_throttle: f(0x3e99_999a),
                descent_pitch: f(0x3dcc_cccd),
                max_trim: f(0x3e4c_cccd),
                yaw_control_rate: f(0x3e4c_cccd),
                trim_rate: f(0x3dcc_cccd),
                call_number: 0,
                dispatch_state: 0,
                pursue_target: Vector3 { x: K_UNINIT_3D_VECTOR[0], y: K_UNINIT_3D_VECTOR[1], z: K_UNINIT_3D_VECTOR[2] },
                home_read: 0,
                home_position: zero,
            }),
            engine_idle_effect: RefCell::new(None),
            engine_running_effect: RefCell::new(None),
            indicator_effect: RefCell::new(None),
            drop_effect: RefCell::new(None),
            fire_filter: RefCell::new(None),
        }
    }

    /// Loads the player drive parameters from the automata group in the class hierarchy; see [`Self::load_player_drive_parameters_from`]. Returns nothing.
    pub fn load_player_drive_parameters(&self, this: &dyn AutomatonClass) {
        self.load_player_drive_parameters_from(this.get_automata_group_template());
    }

    /// Takes the player drive parameters from the first group up the parent chain that has them; with none, nothing changes.
    /// Each value replaces its member only when it is not 0.0 (a NaN counts as non-zero and replaces it): one speed value is scaled by 1000, and the twelve turn, lift and drag values are each scaled by 0.01.
    pub fn load_player_drive_parameters_from(&self, group: Option<Rc<OccupantGroupTemplate>>) {
        let mut g = group;
        let p = loop {
            let Some(cur) = g else { return };
            if let Some(p) = group_player_drive_params(&cur) {
                break p;
            }
            g = cur.parent.borrow().clone();
        };
        // The drive parameters: `f[i]` is the float at `0x8 + 4 * i`.
        let at = |off: usize| p.f[(off - 8) / 4];
        let pick = |put: &dyn Fn(f32), v: f32| {
            if v != 0.0 {
                put(v);
            }
        };
        let k = 0.01f32;
        pick(&|v| self.put_max_speed(v), mulss(at(0x8), 1000.0));
        pick(&|v| self.put_throttle_rate(v), mulss(at(0x60), k));
        pick(&|v| self.put_min_throttle_flying(v), mulss(at(0x78), k));
        pick(&|v| self.put_roll_control_rate(v), mulss(at(0x64), k));
        pick(&|v| self.put_pitch_control_rate(v), mulss(at(0x68), k));
        pick(&|v| self.put_pitch_down_rate(v), mulss(at(0x6c), k));
        pick(&|v| self.put_flaps_rate(v), mulss(at(0x7c), k));
        pick(&|v| self.put_flaps_down_rate(v), mulss(at(0x80), k));
        pick(&|v| self.put_approach_throttle(v), mulss(at(0x84), k));
        pick(&|v| self.put_descent_pitch(v), mulss(at(0x88), k));
        pick(&|v| self.put_max_trim(v), mulss(at(0x90), k));
        pick(&|v| self.put_yaw_control_rate(v), mulss(at(0x70), k));
        pick(&|v| self.put_trim_rate(v), mulss(k, at(0x8c)));
    }

    /// Loads the drive parameters from the automata group in the class hierarchy; see [`Self::load_drive_parameters_from`].
    pub fn load_drive_parameters(&self, this: &dyn AutomatonClass) {
        self.load_drive_parameters_from(this.get_automata_group_template());
    }

    /// Loads the drive parameters from the first group up the parent chain that has them. With none, built-in defaults apply: mass 100, 1.0, speeds 25 and 150, pi/12, pi/4, pi/6, thrust 10000, 0.4, pi/48, pi/8, pi/72, 10000, 0.04, pi/6, 0.08, 0.68, 0.
    /// With a group, each value replaces its default only when it is not 0.0 (a NaN is kept). Two speeds are the group's values scaled by 1000. Five defaults derive from values already set: a quarter, a half, a twelfth, the thrust, and a tenth. The last value is stored as +0.0 when it is zero, of either sign.
    pub fn load_drive_parameters_from(&self, group: Option<Rc<OccupantGroupTemplate>>) {
        let f = f32::from_bits;
        let mut g = group;
        let p = loop {
            let Some(cur) = g else {
                self.put_mass(100.0);
                self.put_lift_coefficient(1.0);
                self.put_min_speed(25.0);
                self.put_max_speed(150.0);
                self.put_max_pitch(f(0x3e86_0a92));
                self.put_max_roll(f(0x3f49_0fdb));
                self.put_yaw_rate(f(0x3f06_0a92));
                self.put_thrust(10000.0);
                self.put_flaps_lift_factor(f(0x3ecc_cccd));
                self.put_pitch_rate(f(0x3d86_0a92));
                self.put_roll_rate(f(0x3ec9_0fdb));
                self.put_params_39c(f(0x3d32_b8c3));
                self.put_params_3a0(10000.0);
                self.put_params_3a4(f(0x3d23_d70a));
                self.put_lift_angle_peak(f(0x3f06_0a92));
                self.put_lift_coef_zero(f(0x3da3_d70a));
                self.put_lift_coef_peak(f(0x3f2e_147b));
                self.put_lift_coef_stall(0.0);
                return;
            };
            if let Some(p) = group_drive_params(&cur) {
                break p;
            }
            g = cur.parent.borrow().clone();
        };
        let q = |off: usize| p.f[off / 4];
        let pick = |v: f32, d: f32| if v == 0.0 { d } else { v };
        self.put_mass(pick(q(0x0), 100.0));
        self.put_lift_coefficient(pick(q(0x4), 1.0));
        self.put_min_speed(pick(mulss(q(0x8), 1000.0), 25.0));
        self.put_max_speed(pick(mulss(1000.0, q(0xc)), 150.0));
        let max_pitch = pick(q(0x10), f(0x3e86_0a92));
        self.put_max_pitch(max_pitch);
        let max_roll = pick(q(0x18), f(0x3f49_0fdb));
        self.put_max_roll(max_roll);
        let yaw_rate = pick(q(0x20), f(0x3f06_0a92));
        self.put_yaw_rate(yaw_rate);
        let thrust_param = pick(q(0x28), 10000.0);
        self.put_thrust(thrust_param);
        let flaps_factor = pick(q(0x30), f(0x3ecc_cccd));
        self.put_flaps_lift_factor(flaps_factor);
        self.put_pitch_rate(pick(q(0x14), mulss(max_pitch, 0.25)));
        self.put_roll_rate(pick(q(0x1c), mulss(max_roll, 0.5)));
        self.put_params_39c(pick(q(0x24), divss(yaw_rate, 12.0)));
        self.put_params_3a0(pick(q(0x2c), thrust_param));
        self.put_params_3a4(pick(q(0x34), divss(flaps_factor, 10.0)));
        self.put_lift_angle_peak(pick(q(0x38), f(0x3f06_0a92)));
        self.put_lift_coef_zero(pick(q(0x3c), f(0x3da3_d70a)));
        self.put_lift_coef_peak(pick(q(0x40), f(0x3f2e_147b)));
        self.put_lift_coef_stall(if q(0x44) == 0.0 { 0.0 } else { q(0x44) });
    }

    /// Force on the airplane flying with velocity `vel` and nose along `fwd`. The flight direction is `vel` normalized, or `fwd` when speed is below 0.0001.
    /// The model frame starts from facing and up, turned by pitch about the left axis, heading about world up, then roll about the new nose. The lift direction is that frame applied to facing cross up.
    /// Angle of attack is acos(cos(asin fwd.y - asin dir.y)) in [0, pi/2]. The lift coefficient rises linearly to its peak at the first breakpoint, then falls to the last value.
    /// Lift = coefficient * (1 + flaps * flap parameter) * 0.5 * v^2 * lift scale, across the flight direction and the lift direction. Thrust = throttle * thrust parameter along `fwd`, zero when reversing against the motion on the ground. Gravity is -9.8 * mass.
    /// Drag acts along -dir: (thrust / (0.05 * vmax^2 + scale)) * lift factor * (aoa^2 + 0.1). On the ground (state <= 1), a rolling term is added while lift is below weight.
    /// Operations follow the same order so float results match exactly.
    pub fn calculate_forces(&self, vel: &Vector3, fwd: &Vector3, c: &AirplaneControls) -> Vector3 {
        let max_speed = self.rd(|s| s.max_speed);
        let thrust = self.rd(|s| s.thrust);
        let base_lift = mulss(mulss(mulss(0.5, max_speed), max_speed), self.rd(|s| s.lift_coefficient));
        let speed = sqrtss(len_sq(vel));
        let src = if speed < K_EPS { fwd } else { vel };
        let scaled_lift = mulss(base_lift, K_0_1);
        let inv_len = divss(K_ONE, sqrtss(addss(addss(mulss(src.x, src.x), mulss(src.y, src.y)), mulss(src.z, src.z))));
        let dir_x = mulss(src.x, inv_len);
        let dir_y = mulss(src.y, inv_len);
        let dir_z = mulss(src.z, inv_len);
        let (f, u) = (K_MODEL_FACING, K_MODEL_UP);
        let side = cross(&f, &u);
        let (s, co) = sincosf(mulss(self.rd(|s| s.pitch_angle), 0.5));
        let m = axis_matrix(&normalize3(&K_MODEL_LEFT), s, co);
        let fa = rot(&m, &f);
        let ua = rot(&m, &u);
        let (s, co) = sincosf(mulss(self.rd(|s| s.heading), 0.5));
        let m = axis_matrix(&normalize3(&K_WORLD_UP), s, co);
        let fb = rot(&m, &fa);
        let ub = rot(&m, &ua);
        let n = normalize3(&fb);
        let (s, co) = sincosf(mulss(self.rd(|s| s.roll_angle), -0.5));
        let m = axis_matrix(&n, s, co);
        let uc = rot(&m, &ub);
        let l = normalize3(&cross(&uc, &n));
        let up = cross(&n, &l);
        let w = Vector3 {
            x: addss(addss(mulss(l.x, side.x), mulss(up.x, side.y)), mulss(n.x, side.z)),
            y: addss(addss(mulss(l.y, side.x), mulss(up.y, side.y)), mulss(n.y, side.z)),
            z: addss(addss(mulss(l.z, side.x), mulss(up.z, side.y)), mulss(n.z, side.z)),
        };
        let lift = normalize3(&w);
        let speed_sq = len_sq(vel);
        let fwd_y = fwd.y;
        let cos_angle = addss(
            mulss(sqrtss(subss(1.0, mulss(fwd_y, fwd_y))), sqrtss(subss(1.0, mulss(dir_y, dir_y)))),
            mulss(dir_y, fwd_y),
        );
        let cos_clamped = if cos_angle < -1.0 {
            -1.0
        } else if 1.0 < cos_angle {
            1.0
        } else {
            cos_angle
        };
        let vel_mag = sqrtss(speed_sq);
        let aoa_raw = acosf(cos_clamped);
        let aoa = if aoa_raw < 0.0 {
            0.0
        } else if K_HALF_PI < aoa_raw {
            K_HALF_PI
        } else {
            aoa_raw
        };
        let mass = self.rd(|s| s.mass);
        let lift_peak_angle = self.rd(|s| s.lift_angle_peak);
        let lift_mag = mulss(
            addss(mulss(c.flaps, self.rd(|s| s.flaps_lift_factor)), 1.0),
            mulss(mulss(mulss(0.5, vel_mag), vel_mag), self.rd(|s| s.lift_coefficient)),
        );
        let (lift_coef, coef_step) = if lift_peak_angle >= aoa {
            let lift_coef = self.rd(|s| s.lift_coef_zero);
            (lift_coef, divss(mulss(subss(self.rd(|s| s.lift_coef_peak), lift_coef), aoa), lift_peak_angle))
        } else {
            let lift_coef = self.rd(|s| s.lift_coef_peak);
            (
                lift_coef,
                divss(
                    mulss(subss(self.rd(|s| s.lift_coef_stall), lift_coef), subss(aoa, lift_peak_angle)),
                    subss(K_HALF_PI, lift_peak_angle),
                ),
            )
        };
        let drag_scale = addss(coef_step, lift_coef);
        let weight = divss(thrust, scaled_lift);
        let lift_scale = mulss(drag_scale, lift_mag);
        let cos_a = subss(mulss(dir_z, lift.y), mulss(dir_y, lift.z));
        let sin_a = subss(mulss(lift.z, dir_x), mulss(dir_z, lift.x));
        let rolling = subss(mulss(lift.x, dir_y), mulss(lift.y, dir_x));
        let mut roll_term = mulss(c.throttle, self.rd(|s| s.thrust));
        let state = self.rd(|s| s.airplane_state);
        if c.throttle < 0.0 && state < 2 {
            let dot = addss(mulss(vel.z, fwd.z), addss(mulss(vel.x, fwd.x), mulss(vel.y, fwd.y)));
            if dot < 0.0 {
                roll_term = 0.0;
            }
        }
        let gravity = mulss(K_GRAVITY, mass);
        let drag = mulss(cos_a, lift_scale);
        let x_comp = mulss(sin_a, lift_scale);
        let y_comp = mulss(rolling, lift_scale);
        let z_comp = mulss(fwd.x, roll_term);
        let fx = mulss(fwd_y, roll_term);
        let fy = mulss(fwd.z, roll_term);
        let fz = mulss(mulss(weight, lift_mag), addss(mulss(aoa, aoa), K_0_1));
        let ay = if state <= 1 {
            let ax = -gravity;
            if ax > x_comp { mulss(mulss(mulss(vel_mag, K_0_1), mass), subss(1.0, divss(x_comp, ax))) } else { 0.0 }
        } else {
            0.0
        };
        let az = addss(fz, ay);
        Vector3 {
            x: subss(addss(addss(drag, 0.0), z_comp), mulss(dir_x, az)),
            y: subss(addss(addss(gravity, x_comp), fx), mulss(dir_y, az)),
            z: subss(addss(addss(y_comp, 0.0), fy), mulss(dir_z, az)),
        }
    }

    /// Turns the airplane toward its target attitude over `dt`. On the ground below the minimum speed the pitch stays and roll is 0.
    /// Otherwise pitch moves toward (pitch + trim) * factor by at most its step * dt, and roll moves toward roll * factor by at most its step * dt in the air (0 on the ground). Heading turns by dt * yaw * rate, twice as fast on the ground.
    /// The orientation is then rebuilt as in `calculate_forces`: `ori` is the turned facing (not normalized), and the transform's rotation columns are left, up and nose.
    /// The transform's flag bit 4 is set and its counter increases by 4; translation and scale are untouched.
    pub fn update_orientation(
        &self,
        vel: &Vector3,
        ori: &mut Vector3,
        c: &AirplaneControls,
        t: &mut Transform,
        dt: f32,
    ) {
        let state = self.rd(|s| s.airplane_state);
        let slow = state <= 1 && self.rd(|s| s.min_speed) > sqrtss(len_sq(vel));
        let pitch = if slow {
            self.put_roll_angle(0.0);
            self.rd(|s| s.pitch_angle)
        } else {
            let old = self.rd(|s| s.pitch_angle);
            let target = mulss(addss(c.pitch, c.pitch_trim), self.rd(|s| s.max_pitch));
            let p = addss(step_clamp(subss(target, old), mulss(self.rd(|s| s.pitch_rate), dt)), old);
            self.put_pitch_angle(p);
            if state > 1 {
                let old = self.rd(|s| s.roll_angle);
                let target = mulss(c.roll, self.rd(|s| s.max_roll));
                self.put_roll_angle(addss(step_clamp(subss(target, old), mulss(self.rd(|s| s.roll_rate), dt)), old));
            } else {
                self.put_roll_angle(0.0);
            }
            p
        };
        let mut turn = mulss(mulss(dt, c.yaw), self.rd(|s| s.yaw_rate));
        if state < 2 {
            turn = addss(turn, turn);
        }
        self.put_heading(addss(turn, self.rd(|s| s.heading)));
        let (f, u) = (K_MODEL_FACING, K_MODEL_UP);
        let (s, co) = sincosf(mulss(pitch, 0.5));
        let m = axis_matrix(&normalize3(&K_MODEL_LEFT), s, co);
        let fa = rot(&m, &f);
        let ua = rot(&m, &u);
        let (s, co) = sincosf(mulss(0.5, self.rd(|s| s.heading)));
        let m = axis_matrix(&normalize3(&K_WORLD_UP), s, co);
        let fb = rot(&m, &fa);
        let ub = rot(&m, &ua);
        let n = normalize3(&fb);
        let (s, co) = sincosf(mulss(self.rd(|s| s.roll_angle), -0.5));
        let m = axis_matrix(&n, s, co);
        let uc = rot(&m, &ub);
        let l = normalize3(&cross(&uc, &n));
        let up = cross(&n, &l);
        t.rot.rows = [
            Vector3 { x: l.x, y: up.x, z: n.x },
            Vector3 { x: l.y, y: up.y, z: n.y },
            Vector3 { x: l.z, y: up.z, z: n.z },
        ];
        t.flags |= 4;
        t.generation = t.generation.wrapping_add(4);
        *ori = fb;
    }

    /// Shared search for the climb and descent slope. From minimum speed along the climb angle, runs up to 100 steps of 0.1 s: each step applies the forces divided by mass, caps speed at the maximum (zeroed below 0.0001), and updates orientation with the previous velocity.
    /// Stops early once vertical speed changes by less than 0.05. Result is |vy / vz|. Updates pitch, roll and heading as it runs.
    /// The descent adds its operands in the other order; results match except when both are NaN.
    fn slope_search(&self, ctl: &AirplaneControls) -> f32 {
        let (s, co) = sincosf(self.rd(|s| s.max_pitch));
        let mut ori = Vector3 { x: 0.0, y: s, z: co };
        let v = self.rd(|s| s.min_speed);
        let mut vel = Vector3 { x: mulss(v, 0.0), y: mulss(v, s), z: mulss(v, co) };
        let mut n = 100;
        loop {
            if n == 0 {
                return divss(vel.y, vel.z).abs();
            }
            let f = self.calculate_forces(&vel, &ori, ctl);
            let inv_m = divss(K_ONE, self.rd(|s| s.mass));
            let mut x = addss(vel.x, mulss(mulss(inv_m, f.x), K_0_1));
            let mut y = addss(mulss(mulss(f.y, inv_m), K_0_1), vel.y);
            let mut z = addss(mulss(mulss(f.z, inv_m), K_0_1), vel.z);
            let sum = addss(mulss(z, z), addss(mulss(x, x), mulss(y, y)));
            let len = sqrtss(sum);
            let cap = if len < K_EPS {
                (sum > 0.0).then_some(0.0)
            } else {
                let max = self.rd(|s| s.max_speed);
                (sum > 0.0 && len > max).then_some(max)
            };
            if let Some(k) = cap {
                let q = divss(k, len);
                x = mulss(x, q);
                y = mulss(y, q);
                z = mulss(z, q);
            }
            n -= 1;
            let done = 0.05f32 > subss(y, vel.y).abs();
            let mut t = crate::helicopter::transform_identity();
            self.update_orientation(&vel, &mut ori, ctl, &mut t, K_0_1);
            vel = Vector3 { x, y, z };
            if done {
                return divss(y, z).abs();
            }
        }
    }

    /// Climb slope: the search with full pitch and throttle (pitch 1, roll 0, yaw 0, throttle 1, flaps 1.0).
    pub fn calculate_climb_slope(&self) -> f32 {
        self.slope_search(&K_CLIMB_CONTROLS)
    }

    /// Descent slope: the search with the stick pulled down (-1.0), the stored descent throttle and flaps 1.0.
    pub fn calculate_descent_slope(&self) -> f32 {
        let ctl = AirplaneControls {
            pitch: -1.0,
            roll: 0.0,
            yaw: 0.0,
            throttle: self.rd(|s| s.approach_throttle),
            flaps: 1.0,
            pitch_trim: 0.0,
        };
        self.slope_search(&ctl)
    }

    /// Turn rate: from minimum speed along the climb angle, up to 100 steps of 0.1 s, like the slope search but with the stored turn pitch, full roll and yaw, the stored throttle and flaps 1.0.
    /// Each step's rate is acos(old nose dot new nose, clamped to [-1, 1]) / 0.1. Stops once the rate changes by less than 0.001. Returns the last rate, or 0 if there was none. Updates pitch, roll and heading as it runs.
    pub fn calculate_turn_rate(&self) -> f32 {
        let (s, co) = sincosf(self.rd(|s| s.max_pitch));
        let mut ori = Vector3 { x: 0.0, y: s, z: co };
        let v = self.rd(|s| s.min_speed);
        let mut vel = Vector3 { x: mulss(v, 0.0), y: mulss(s, v), z: mulss(v, co) };
        let ctl = AirplaneControls {
            pitch: self.rd(|s| s.descent_pitch),
            roll: 1.0,
            yaw: 1.0,
            throttle: self.rd(|s| s.approach_throttle),
            flaps: 1.0,
            pitch_trim: 0.0,
        };
        let mut prev = Vector3 { x: 0.0, y: s, z: co };
        let mut rate = 0.0f32;
        let mut n = 100;
        while n != 0 {
            let prev_rate = rate;
            let f = self.calculate_forces(&vel, &ori, &ctl);
            let inv_m = divss(K_ONE, self.rd(|s| s.mass));
            let mut y = addss(vel.y, mulss(mulss(inv_m, f.y), K_0_1));
            let mut x = addss(vel.x, mulss(mulss(f.x, inv_m), K_0_1));
            let mut z = addss(vel.z, mulss(mulss(f.z, inv_m), K_0_1));
            let sum = addss(mulss(z, z), addss(mulss(y, y), mulss(x, x)));
            let len = sqrtss(sum);
            let cap = if len < K_EPS {
                (sum > 0.0).then_some(0.0)
            } else {
                let max = self.rd(|s| s.max_speed);
                (sum > 0.0 && len > max).then_some(max)
            };
            if let Some(k) = cap {
                let q = divss(k, len);
                y = mulss(y, q);
                x = mulss(x, q);
                z = mulss(z, q);
            }
            n -= 1;
            let mut t = crate::helicopter::transform_identity();
            self.update_orientation(&vel, &mut ori, &ctl, &mut t, K_0_1);
            let dot = addss(mulss(prev.z, ori.z), addss(mulss(prev.x, ori.x), mulss(prev.y, ori.y)));
            let cl = if dot < -1.0 {
                -1.0
            } else if 1.0 < dot {
                1.0
            } else {
                dot
            };
            rate = divss(acosf(cl), K_0_1);
            let done = 0.001f32 > subss(rate, prev_rate).abs();
            vel = Vector3 { x, y, z };
            if done {
                return rate;
            }
            prev = ori;
        }
        rate
    }
}

// ---------------------------------------------------------------------------------------------
// The airplane (ticket R-O3-03b): Init/Shutdown/Write/Read, SetOrientation, the runway and fire
// searches and the AI_* steering. The AI_* bodies take the base's position and
// orientation as `pos`/`ori` (`*_at`), so they run without a whole automaton.
// ---------------------------------------------------------------------------------------------

/// 0.9999f (0x3f7ff972): `SetOrientation`'s "already facing" test (as helicopter.rs's).
const K_FACING_DOT: f32 = f32::from_bits(0x3f7f_f972);
/// 9.999999e-9f (0x322bcc76, not 1e-8f): `SetOrientation`'s degenerate axis test.
const K_AXIS_EPS_B: f32 = f32::from_bits(0x322b_cc76);
/// pi/15 (0.20943952f): `AI_Taxi`'s "facing the target" angle.
const K_TAXI_ANGLE: f32 = 0.209_439_52;
/// pi/90 (0.034906585f): the roll dead band of `AI_TurnToVector/AI_FollowVectorAndTurn`.
const K_TURN_DEAD: f32 = 0.034_906_585;
/// pi/30 (0.10471976f): "turned" in `AI_TurnToVector/AI_FollowRay/AI_FollowVectorAndTurn`.
const K_TURN_DONE: f32 = 0.104_719_76;
/// Step used when evaluating clearance (16.0).
const K_CLEAR_STEP: f32 = 16.0;

/// `v < -1 ? -1 : (1 < v ? 1 : v)` (a NaN passes through, as the minss/cmpltss pair).
fn clamp11(v: f32) -> f32 {
    if v < -1.0 {
        -1.0
    } else if 1.0 < v {
        1.0
    } else {
        v
    }
}

/// Reg points of a res model by name, read from its animation info; None if there is no entry.
pub(crate) fn res_model_reg_points(res: &dyn ResModelInterface, name: &str) -> Option<Vec<[f32; 7]>> {
    let anim = res.get_anim_info();
    // SAFETY: GetAnimInfo of the port's res models points into the live ResModel `res` holds.
    let model = unsafe { ::av_scene3d::res_com::res_model_of_anim_info(anim) };
    reg_points_named(model, name)
}

/// The `find` of `name` in the reg-point map: the string ordering is a byte compare, so
/// the lookup is an exact byte match.
pub(crate) fn reg_points_named(model: &::av_scene3d::res_model::ResModel, name: &str) -> Option<Vec<[f32; 7]>> {
    model.reg_points.get(name.as_bytes()).cloned()
}

/// Collects runway positions near `pos` from the city's aircraft manager (see [`aircraft_manager_of`]). Without that manager, or with a different one, this panics.
fn runway_list(pos: &Vector3, out: &mut Vec<Vector3>) {
    let city = ctx().city();
    let m = city.get_aircraft_manager().expect("GetAircraftManager: the original crashes");
    aircraft_manager_of(&m).expect("cSC4AircraftManager behind GetAircraftManager").get_runway_list(pos, out);
}

/// Returns the aircraft manager behind the city's manager interface as the concrete aircraft manager type. The cast leaves the pointer unchanged; here the object is a COM wrapper holding the class, and the cast returns the wrapper's class face, identified by its class ID.
/// Returns None for any other manager, which is a broken invariant; callers panic.
pub fn aircraft_manager_of(
    m: &Rc<dyn AutomataManagerInterface>,
) -> Option<Rc<crate::manager_leaves::AircraftManagerCom>> {
    crate::manager_leaves::aircraft_manager_behind(m)
}

impl Airplane {
    /// Initializes the airplane. Returns true at once if the occupant is already initialized.
    /// Otherwise initializes the base aircraft, stops the 'jetbomb' reg effect (hard), and loads both player and normal drive parameters. With the mode set to 3 and the orientation set to the model facing, runs the climb, descent and turn searches and stores their three results; then restores the mode and the old orientation.
    /// If the position has not yet been read from a save, the current position is saved; otherwise the position is restored from the saved value.
    /// Looks up the '`fx_00_planepropstill`' effect (or its fire variant) into the prop-still slot, and '`fx_00_planeprop`' (or its fire variant) into the prop slot. Clears the skywriting point.
    /// If the occupant is not in the skywriter occupant group, the '`fx_00_waterdrop`' effect is found into the water slot. If it is in that group, the skywriting reg point is stored, a counter is zeroed, and the water slot takes the first skywriting effect name.
    /// Looks up 'aircraftindicate' into the indicate slot and creates a new active-fire occupant filter. Returns true.
    pub fn init(&self, this: &dyn AirplaneClass) -> bool {
        let a = this.automaton();
        if a.occ.is_initialized() {
            return true;
        }
        this.aircraft().init(this.as_class());
        let hard = VisualEffectTransitionType::HARD;
        a.reg_effects.borrow_mut().stop_named_effects(&EngineString::from_str("jetbomb"), hard);
        self.load_player_drive_parameters(this.as_class());
        self.load_drive_parameters(this.as_class());
        self.put_airplane_state(3);
        let l104 = a.orientation.get();
        this.set_orientation(&[K_MODEL_FACING.x, K_MODEL_FACING.y, K_MODEL_FACING.z]);
        self.put_climb_slope(self.calculate_climb_slope());
        self.put_descent_slope(self.calculate_descent_slope());
        self.put_turn_rate(self.calculate_turn_rate());
        self.put_airplane_state(0);
        this.set_orientation(&[l104.x, l104.y, l104.z]);
        if self.rd(|s| s.home_read) == 0 {
            self.put_home_position(a.position.get());
        } else {
            a.position.set(self.rd(|s| s.home_position));
        }
        // AutoRefCount assignment: the new effect replaces the old one.
        let find = |slot: &RefCell<Option<Rc<dyn VisualEffectInterface>>>, name: &str| {
            let e = this.find_reg_effect(&EngineString::from_str(name));
            *slot.borrow_mut() = e;
        };
        find(&self.engine_idle_effect, "fx_00_planepropstill");
        if self.engine_idle_effect.borrow().is_none() {
            find(&self.engine_idle_effect, "fx_00_fireplanepropstill");
        }
        find(&self.engine_running_effect, "fx_00_planeprop");
        if self.engine_running_effect.borrow().is_none() {
            find(&self.engine_running_effect, "fx_00_fireplaneprop");
        }
        self.put_skywriting_reg_point(Vector3::default());
        let em = ctx().try_effects_manager();
        // The old effect is released (slot = 0) before CreateVisualEffect writes the new one.
        let create = |slot: &RefCell<Option<Rc<dyn VisualEffectInterface>>>, name: &str| {
            drop(slot.borrow_mut().take());
            let mut out = None;
            em.as_ref().expect("SL::spEffectsManager").create_visual_effect_by_name(name, &mut out);
            *slot.borrow_mut() = out;
        };
        let skywriter = this.as_occupant().expect("AsOccupant").is_occupant_group(0x4311);
        if skywriter {
            let model = a.reg_effects.borrow().get_model();
            if let Some(res) = model.and_then(|m| m.get_res_model())
                && let Some(v) = res_model_reg_points(&*res, "fx_00_skywriting")
                && let Some(r) = v.first()
            {
                self.put_skywriting_reg_point(Vector3 { x: r[0], y: r[1], z: r[2] });
            }
            self.put_skywriting_index(0);
            create(&self.drop_effect, K_SKYWRITING_EFFECT_NAME[0]);
        } else {
            find(&self.drop_effect, "fx_00_waterdrop");
        }
        create(&self.indicator_effect, "aircraftindicate");
        let filter: Rc<dyn OccupantFilterInterface> =
            crate::active_fire_occupant_filter::ActiveFireOccupantFilter::new();
        *self.fire_filter.borrow_mut() = Some(filter);
        true
    }

    /// Shuts down the airplane: releases the active-fire filter, stops the four effects (hard stop) and releases them, then shuts down the base aircraft.
    pub fn shutdown(&self, this: &dyn AirplaneClass) -> bool {
        drop(self.fire_filter.borrow_mut().take());
        let hard = VisualEffectTransitionType::HARD;
        for slot in [&self.engine_running_effect, &self.engine_idle_effect, &self.drop_effect, &self.indicator_effect] {
            let e = slot.borrow().clone();
            if let Some(e) = e {
                e.stop(hard);
                *slot.borrow_mut() = None;
            }
        }
        this.aircraft().shutdown(this.as_class())
    }

    /// Writes the airplane as version 1 (uint16), then the base aircraft's data. If that succeeds, writes the three saved position floats. Returns true when the stream has no error.
    pub fn write(&self, this: &dyn AirplaneClass, os: &dyn OStream) -> bool {
        os.set_uint16(1);
        if this.aircraft().write(this.as_class(), os) {
            let v = self.rd(|s| s.home_position);
            os.set_float32(v.x);
            os.set_float32(v.y);
            os.set_float32(v.z);
        }
        !os.get_error()
    }

    /// Reads the airplane. A version above 1 fails. Otherwise reads the base aircraft; if that succeeds, reads the three position floats and marks the position as read. Returns true when the stream has no error.
    pub fn read(&self, this: &dyn AirplaneClass, is: &dyn IStream) -> bool {
        let mut l34 = 0u16;
        is.get_uint16(&mut l34);
        if l34 > 1 {
            return false;
        }
        if this.aircraft().read(this.as_class(), is) {
            let mut v = self.rd(|s| s.home_position);
            is.get_float32(&mut v.x);
            is.get_float32(&mut v.y);
            is.get_float32(&mut v.z);
            self.put_home_position(v);
            self.put_home_read(1);
        }
        !is.get_error()
    }

    /// Ignores the message and returns true.
    pub fn do_message(&self) -> bool {
        true
    }

    /// Sets the orientation through the base automaton, then updates the heading from the new
    /// orientation; see [`Self::heading_of`].
    pub fn set_orientation(&self, this: &dyn AirplaneClass, p: &[f32; 3]) {
        let a = this.automaton();
        a.set_orientation(this.as_class(), p);
        self.put_heading(Self::heading_of(&a.orientation.get()));
    }

    /// The heading is the quaternion turning the model facing (`kModelFacing`) to `o` (half angle from the dot product, axis from the cross product; the 0.9999/-0.9999 cases special-cased), then 2 * acosf(w), negative when the axis' y (divided by sin, or 1 when |sin| < 0.0001) is above 0.
    pub fn heading_of(o: &Vector3) -> f32 {
        let f = K_MODEL_FACING;
        let dot_xy = addss(mulss(f.x, o.x), mulss(f.y, o.y));
        let f_z = f.z;
        let o_z = o.z;
        let dot = addss(mulss(f_z, o_z), dot_xy);
        let (axis_x, half_w);
        if dot >= K_FACING_DOT {
            half_w = 1.0;
            axis_x = 0.0;
        } else if dot <= -K_FACING_DOT {
            let fxy_sq = addss(mulss(f.x, f.x), mulss(f.y, f.y));
            let small = fxy_sq < K_AXIS_EPS_B;
            let (axis_a, axis_b, axis_c) = if small { (-f_z, 0.0, f.x) } else { (0.0, f.x, -f.y) };
            let sq_ab = addss(mulss(axis_b, axis_b), mulss(axis_a, axis_a));
            let sum_sq = addss(mulss(axis_c, axis_c), sq_ab);
            let norm = sqrtss(sum_sq);
            axis_x = mulss(divss(K_ONE, norm), axis_b);
            half_w = 0.0;
        } else {
            let f_y = f.y;
            let t1 = mulss(f_y, o_z);
            let o_y = o.y;
            let t2 = mulss(o_z, f.x);
            let t3 = mulss(f.x, o_y);
            let cx = subss(t1, mulss(o_y, f_z));
            let cy = subss(mulss(f_z, o.x), t2);
            let cz = subss(t3, mulss(o.x, f_y));
            let cxy = addss(mulss(cy, cy), mulss(cx, cx));
            let cnorm_sq = addss(mulss(cz, cz), cxy);
            let cnorm = sqrtss(cnorm_sq);
            axis_x = mulss(mulss(divss(K_ONE, cnorm), cy), sqrtss(mulss(subss(1.0, dot), 0.5)));
            half_w = sqrtss(mulss(addss(dot, 1.0), 0.5));
        }
        let sin_half = sqrtss(subss(1.0, mulss(half_w, half_w)));
        let angle_half = acosf(half_w);
        let angle = addss(angle_half, angle_half);
        let inv = if sin_half.abs() < K_EPS { 1.0 } else { divss(1.0, sin_half) };
        if 0.0 < mulss(inv, axis_x) { -angle } else { angle }
    }

    /// Samples 20 steps of 16 m from `from` along `dir`. At each step the height is the effects manager's MapLerpedHeight(1, x, z) when the terrain has the point, else the aircraft's `GetAltitude` (always called). The result is the largest (height - from.y) / (step * 16), starting at 0.
    pub fn evaluate_clearance(&self, this: &dyn AirplaneClass, from: &Vector3, dir: &Vector3) -> f32 {
        let t = ctx().terrain();
        let em = ctx().effects_manager();
        let maps = em.get_effect_maps();
        self.evaluate_clearance_with(
            from,
            dir,
            |x, z| t.location_is_in_bounds(x, z),
            |p| this.aircraft().get_altitude(p),
            |x, z| maps.as_ref().expect("effect maps").map_lerped_height(1, x, z),
        )
    }

    /// Body of `evaluate_clearance` with the terrain test, altitude query and lerped-height lookup passed in as closures, called in a fixed order.
    pub fn evaluate_clearance_with(
        &self,
        from: &Vector3,
        dir: &Vector3,
        in_bounds: impl Fn(f32, f32) -> bool,
        altitude: impl Fn(&Vector3) -> f32,
        lerped: impl Fn(f32, f32) -> f32,
    ) -> f32 {
        let mut l = *from;
        let mut best = 0.0f32;
        let mut i = 1i32;
        loop {
            l = Vector3 {
                x: addss(mulss(dir.x, K_CLEAR_STEP), l.x),
                y: addss(mulss(dir.y, K_CLEAR_STEP), l.y),
                z: addss(mulss(dir.z, K_CLEAR_STEP), l.z),
            };
            let inb = in_bounds(l.x, l.z);
            let mut h = altitude(&l);
            if inb {
                h = lerped(l.x, l.z);
            }
            let s = divss(subss(h, from.y), mulss(i.to_f32_lossy(), K_CLEAR_STEP));
            let m = if s > best { s } else { best };
            if i == 20 {
                return m;
            }
            i += 1;
            best = m;
        }
    }

    /// Runway ends of the lot at `pos`, from the aircraft manager's runway list; see [`Self::pick_runway_direction_with`].
    pub fn pick_runway_direction(
        &self,
        this: &dyn AirplaneClass,
        pos: &Vector3,
        start: &mut Vector3,
        dir: &mut Vector3,
        landing: bool,
    ) {
        let mut runways = Vec::new();
        runway_list(pos, &mut runways);
        let picked = self.pick_runway_direction_with(
            &runways,
            start,
            dir,
            landing,
            |p, d| self.evaluate_clearance(this, p, d),
            |w| with_aircraft_manager_random(|r| r.random_uint32_weighted_choice(w)),
        );
        if !picked {
            this.remove(false);
        }
    }

    /// With an even count of at least 2 ends, each pair (a, b) weighs a by the clearance from a
    /// toward b and b by the clearance from b toward a, minus the climb slope (the descent
    /// slope when landing) clamped at 0 (in f64). The manager's random generator's weighted choice
    /// picks `k`. The start is end `k ^ 1` (taking off) or `k` (landing); the other end gives `dir`
    /// (normalized) and the `runway_direction` field. For any other count it returns false, and the
    /// caller removes the airplane (`Remove(false)`).
    pub fn pick_runway_direction_with(
        &self,
        runways: &[Vector3],
        start: &mut Vector3,
        dir: &mut Vector3,
        landing: bool,
        clearance: impl Fn(&Vector3, &Vector3) -> f32,
        choose: impl FnOnce(&[f64]) -> u32,
    ) -> bool {
        let n = runways.len().trunc::<i32>();
        if !(n >= 2 && n & 1 == 0) {
            return false;
        }
        let mut w = vec![0f64; n.wrap::<usize>()];
        let slope = if landing { self.rd(|s| s.descent_slope) } else { self.rd(|s| s.climb_slope) };
        let mut i = 0usize;
        while i < runways.len() {
            let a = runways[i];
            let b = runways[i + 1];
            let dx = subss(b.x, a.x);
            let dz = subss(b.z, a.z);
            let inv_len = divss(K_ONE, sqrtss(addss(addss(mulss(dx, dx), 0.0), mulss(dz, dz))));
            let d = Vector3 { x: mulss(dx, inv_len), y: mulss(inv_len, 0.0), z: mulss(dz, inv_len) };
            let score_a = subss(clearance(&a, &d), slope);
            w[i] = f64::from(if score_a > 0.0 { score_a } else { 0.0 });
            let nd = Vector3 { x: -d.x, y: -d.y, z: -d.z };
            let score_b = subss(clearance(&b, &nd), slope);
            w[i + 1] = f64::from(if score_b > 0.0 { score_b } else { 0.0 });
            i += 2;
        }
        let pick = choose(&w);
        let pair = pick ^ 1;
        let (from_idx, to_idx) = if landing { (pick, pair) } else { (pair, pick) };
        let s = runways[from_idx as usize];
        let e = runways[to_idx as usize];
        *start = s;
        let ex = subss(e.x, s.x);
        let ey = subss(e.y, s.y);
        let ez = subss(e.z, s.z);
        let inv_dir_len = divss(K_ONE, sqrtss(addss(addss(mulss(ex, ex), mulss(ey, ey)), mulss(ez, ez))));
        *dir = Vector3 { x: mulss(ex, inv_dir_len), y: mulss(ey, inv_dir_len), z: mulss(inv_dir_len, ez) };
        self.put_runway_direction(e);
        true
    }

    /// The occupants the city's occupant manager has in the box x/z +-100 around `p` (y from
    /// -`f32::MAX` to `f32::MAX`), filtered through the active fire filter (`fire_filter`) with all
    /// flags set. If there are any, `out` becomes the first one's position and the list is
    /// released. Returns true when one was found.
    pub fn find_fire_near_location(&self, p: &Vector3, out: &mut Vector3) -> bool {
        let city = ctx().city();
        let om = city.get_occupant_manager().expect("GetOccupantManager: the original crashes");
        let filter = self.fire_filter.borrow().clone();
        self.find_fire_near_location_with(
            p,
            out,
            |list: &mut Vec<Rc<dyn OccupantInterface>>, lo, hi, flags| {
                om.get_occupants_by_b_box_filter(list, Some(lo), Some(hi), filter.as_ref(), flags)
            },
            |o, q| {
                o.get_position(q);
            },
            |list| om.release_occupant_list(list),
        )
    }

    /// Body of `find_fire_near_location` after fetching the occupant manager: builds the box, runs the bounding-box query with the fire filter and all flags set, copies the first occupant's position into `out`, and releases the list. These steps are passed as closures and called in order; no release happens when the query fails.
    pub fn find_fire_near_location_with<O>(
        &self,
        p: &Vector3,
        out: &mut Vector3,
        by_bbox: impl FnOnce(&mut Vec<O>, &[f32; 3], &[f32; 3], u32) -> bool,
        position: impl FnOnce(&O, &mut [f32; 3]),
        release: impl FnOnce(&mut Vec<O>),
    ) -> bool {
        let mut list: Vec<O> = Vec::new();
        let lo = [addss(p.x, -100.0), f32::from_bits(0xff7f_ffff), addss(-100.0, p.z)];
        let hi = [addss(p.x, 100.0), f32::from_bits(0x7f7f_ffff), addss(p.z, 100.0)];
        let n = if by_bbox(&mut list, &lo, &hi, 0xffff_ffff) {
            let n = list.len();
            if n > 0 {
                let mut q = [out.x, out.y, out.z];
                position(&list[0], &mut q);
                *out = Vector3 { x: q[0], y: q[1], z: q[2] };
            }
            release(&mut list);
            n
        } else {
            0
        };
        n > 0
    }

    /// Brings the airplane to a stop; see [`Self::ai_stop_at`].
    pub fn ai_stop(&self, this: &dyn AirplaneClass, dt: f32) -> bool {
        self.ai_stop_at(&this.automaton().orientation.get(), dt)
    }

    /// Body of `ai_stop_at`, with the orientation `ori`: if the forward speed (`velocity` dot `ori`)
    /// is under 0.1, the controls are zeroed and the step is done. Otherwise each control steps
    /// (rate * dt) toward pitch 1, roll 0, yaw 0, throttle clamp(speed * -0.03, -1, 0), flaps 1, and
    /// one further control to 0.
    pub fn ai_stop_at(&self, ori: &Vector3, x1: f32) -> bool {
        let v = self.rd(|s| s.velocity);
        let vx = mulss(v.x, ori.x);
        let speed = addss(mulss(ori.z, v.z), addss(vx, mulss(ori.y, v.y)));
        let mut c = self.rd(|s| s.controls);
        if speed < 0.1 {
            c = AirplaneControls::default();
            self.put_controls(c);
            return true;
        }
        let throttle_raw = mulss(speed, -0.03);
        let throttle_target = if throttle_raw < -1.0 {
            -1.0
        } else if 0.0 < throttle_raw {
            0.0
        } else {
            throttle_raw
        };
        let pitch_dt = mulss(self.rd(|s| s.pitch_control_rate), x1);
        let roll_dt = mulss(self.rd(|s| s.roll_control_rate), x1);
        let yaw_dt = mulss(self.rd(|s| s.yaw_control_rate), x1);
        let throttle_dt = mulss(self.rd(|s| s.throttle_rate), x1);
        let pitch_err = subss(1.0, c.pitch);
        let roll_err = subss(0.0, c.roll);
        let yaw_err = subss(0.0, c.yaw);
        let throttle_err = subss(throttle_target, c.throttle);
        let pitch_step = step_clamp(pitch_err, pitch_dt);
        let yaw_step = step_clamp(yaw_err, yaw_dt);
        let throttle_step = step_clamp(throttle_err, throttle_dt);
        let roll_new = addss(c.roll, step_clamp(roll_err, roll_dt));
        let yaw_new = addss(yaw_step, c.yaw);
        let throttle_new = addss(throttle_step, c.throttle);
        c.pitch = addss(pitch_step, c.pitch);
        c.roll = roll_new;
        c.yaw = yaw_new;
        c.throttle = throttle_new;
        let flaps_dt = mulss(self.rd(|s| s.flaps_rate), x1);
        let flaps_err = subss(1.0, c.flaps);
        c.flaps = addss(c.flaps, step_clamp(flaps_err, flaps_dt));
        let trim_dt = mulss(x1, self.rd(|s| s.trim_rate));
        let trim_err = subss(0.0, c.pitch_trim);
        c.pitch_trim = addss(c.pitch_trim, step_clamp(trim_err, trim_dt));
        self.put_controls(c);
        false
    }

    /// Taxi step toward a target; see [`Self::ai_taxi_at`].
    pub fn ai_taxi(&self, this: &dyn AirplaneClass, target: &Vector3, dt: f32) {
        let a = this.automaton();
        self.ai_taxi_at(&a.position.get(), &a.orientation.get(), target, dt);
    }

    /// Body of `ai_taxi_at`, with the position `pos` and orientation `ori`: yaw toward the flat
    /// direction to `target` (clamped to +-0.2); throttle from the angle (above pi/15: speed * -0.002
    /// in [-0.1, 0]; else distance * 0.02 - speed * 0.1 in [-0.2, 0.03]); roll, pitch, flaps and one
    /// further control step toward 0.
    pub fn ai_taxi_at(&self, pos: &Vector3, ori: &Vector3, target: &Vector3, x1: f32) {
        let mut c = self.rd(|s| s.controls);
        let vel = self.rd(|s| s.velocity);
        let dx = subss(target.x, pos.x);
        let dy = subss(target.y, pos.y);
        let dz = subss(target.z, pos.z);
        let dx_sq = mulss(dx, dx);
        let dz_sq = mulss(dz, dz);
        let dist = sqrtss(addss(addss(dx_sq, 0.0), dz_sq));
        let ori_x = ori.x;
        let ori_z = ori.z;
        let ori_x_sq = addss(mulss(ori_x, ori_x), 0.0);
        let flat_len_sq = addss(mulss(ori_z, ori_z), ori_x_sq);
        let flat_len = sqrtss(flat_len_sq);
        let inv_flat = divss(K_ONE, flat_len);
        let inv_dist = divss(K_ONE, dist);
        let ux = mulss(inv_dist, 0.0);
        let uz = mulss(inv_dist, dz);
        let speed = sqrtss(addss(addss(mulss(vel.x, vel.x), mulss(vel.y, vel.y)), mulss(vel.z, vel.z)));
        let tx = mulss(dx, inv_dist);
        let fx = mulss(ori_x, inv_flat);
        let oy = mulss(inv_flat, 0.0);
        let fz = mulss(inv_flat, ori_z);
        let cross_a = mulss(tx, fz);
        let cross_b = mulss(oy, ux);
        let cross_c = mulss(fz, uz);
        let turn_side = subss(mulss(uz, fx), cross_a);
        let dot_flat = addss(addss(cross_b, mulss(tx, fx)), cross_c);
        let angle = acosf(clamp11(dot_flat));
        let yaw_target = if turn_side < -0.2 {
            -0.2
        } else if 0.2 < turn_side {
            0.2
        } else {
            turn_side
        };
        let yaw_dt = mulss(self.rd(|s| s.yaw_control_rate), x1);
        let yaw_err = subss(yaw_target, c.yaw);
        c.yaw = addss(c.yaw, step_clamp(yaw_err, yaw_dt));
        let (throttle_val, is_clamped, mut throttle_target, throttle_cap);
        if angle > K_TAXI_ANGLE {
            throttle_val = mulss(speed, -0.002);
            is_clamped = throttle_val < -0.1;
            throttle_target = -0.1;
            throttle_cap = 0.0;
        } else {
            let d = sqrtss(addss(addss(dx_sq, mulss(dy, dy)), dz_sq));
            throttle_val = addss(mulss(d, 0.02), mulss(speed, -0.1));
            is_clamped = throttle_val < -0.2;
            throttle_target = -0.2;
            throttle_cap = 0.03;
        }
        let throttle_limit = if throttle_cap < throttle_val { throttle_cap } else { throttle_val };
        if !is_clamped {
            throttle_target = throttle_limit;
        }
        let throttle_dt = mulss(self.rd(|s| s.throttle_rate), x1);
        let throttle_err = subss(throttle_target, c.throttle);
        c.throttle = addss(c.throttle, step_clamp(throttle_err, throttle_dt));
        let roll_dt = mulss(self.rd(|s| s.roll_control_rate), x1);
        let roll_err = c.pitch;
        let pitch_dt = subss(0.0, c.roll);
        c.roll = addss(c.roll, step_clamp(pitch_dt, roll_dt));
        let pitch_err = mulss(self.rd(|s| s.pitch_control_rate), x1);
        let pitch_target = subss(0.0, roll_err);
        c.pitch = addss(step_clamp(pitch_target, pitch_err), roll_err);
        let flaps_dt = mulss(self.rd(|s| s.flaps_rate), x1);
        let flaps_err = subss(0.0, c.flaps);
        c.flaps = addss(c.flaps, step_clamp(flaps_err, flaps_dt));
        let trim_dt = mulss(x1, self.rd(|s| s.trim_rate));
        let trim_err = subss(0.0, c.pitch_trim);
        c.pitch_trim = addss(c.pitch_trim, step_clamp(trim_err, trim_dt));
        self.put_controls(c);
    }

    /// Turn-to-vector step; see [`Self::ai_turn_to_vector_at`].
    pub fn ai_turn_to_vector(&self, this: &dyn AirplaneClass, d: &Vector3, dt: f32) -> bool {
        self.ai_turn_to_vector_at(&this.automaton().orientation.get(), d, dt)
    }

    /// Body of `ai_turn_to_vector_at`, with the orientation `ori`: `s` = the flat cross product of the
    /// headings. Roll steps toward `s` beyond pi/90 of angle, and yaw steps toward `s` (clamped to
    /// +-0.2 on the ground, when `airplane_state` <= 1). Returns true under pi/30.
    pub fn ai_turn_to_vector_at(&self, ori: &Vector3, heading: &Vector3, x1: f32) -> bool {
        let mut c = self.rd(|s| s.controls);
        let hx = heading.x;
        let hz = heading.z;
        let heading_len = sqrtss(addss(addss(mulss(hx, hx), 0.0), mulss(hz, hz)));
        let ox = ori.x;
        let oz = ori.z;
        let ox_sq = addss(mulss(ox, ox), 0.0);
        let flat_len_sq = addss(mulss(oz, oz), ox_sq);
        let ori_len = sqrtss(flat_len_sq);
        let inv_ori = divss(K_ONE, ori_len);
        let inv_heading = divss(K_ONE, heading_len);
        let cross_a = mulss(inv_heading, 0.0);
        let hz_scaled = mulss(inv_heading, hz);
        let hx_scaled = mulss(hx, inv_heading);
        let ox_scaled = mulss(ox, inv_ori);
        let zero_b = mulss(inv_ori, 0.0);
        let oz_scaled = mulss(inv_ori, oz);
        let cross_c = mulss(hx_scaled, oz_scaled);
        let cross_d = mulss(zero_b, cross_a);
        let cross_e = mulss(oz_scaled, hz_scaled);
        let mut turn_side = subss(mulss(hz_scaled, ox_scaled), cross_c);
        let cos_angle = addss(addss(cross_d, mulss(hx_scaled, ox_scaled)), cross_e);
        let angle = acosf(clamp11(cos_angle));
        if angle > K_TURN_DEAD {
            let roll_dt = mulss(self.rd(|s| s.roll_control_rate), x1);
            let roll_err = subss(turn_side, c.roll);
            c.roll = addss(c.roll, step_clamp(roll_err, roll_dt));
        }
        if self.rd(|s| s.airplane_state) <= 1 {
            let clamped_hi = if 0.2 < turn_side { 0.2 } else { turn_side };
            turn_side = if turn_side < -0.2 { -0.2 } else { clamped_hi };
        }
        let yaw_dt = mulss(x1, self.rd(|s| s.yaw_control_rate));
        let yaw_err = subss(turn_side, c.yaw);
        c.yaw = addss(c.yaw, step_clamp(yaw_err, yaw_dt));
        self.put_controls(c);
        angle < K_TURN_DONE
    }

    /// Approach-altitude step; see [`Self::ai_approach_altitude_at`].
    pub fn ai_approach_altitude(&self, this: &dyn AirplaneClass, alt: f32, flaps: bool, dt: f32) -> i32 {
        self.ai_approach_altitude_at(this.automaton().position.get().y, alt, flaps, dt)
    }

    /// Body of `ai_approach_altitude_at`, with the position's y `pos_y`: flaps step toward `flaps`
    /// (1/0), and one further control toward 0. Within 5 m of `alt`, the pitch levels against a
    /// vertical speed beyond +-0.5 (toward plus or minus a stored limit) and the throttle goes toward
    /// 1 (or a stored throttle value with flaps); returns 0. Above: pitch toward 1, throttle 1 (or
    /// 2 * the stored throttle value); returns 1. Below: pitch toward a stored pitch value (within 5 m)
    /// or -1, throttle the stored throttle value; returns -1. Then pitch, roll and yaw are clamped to
    /// [-1, 1], the throttle to [a stored minimum throttle when flying (`airplane_state` >= 2) or -1, 1],
    /// flaps to [0, 1], and one further control to plus or minus the stored limit.
    pub fn ai_approach_altitude_at(&self, pos_y: f32, x1: f32, flaps: bool, x2: f32) -> i32 {
        let mut c = self.rd(|s| s.controls);
        let flap_target = f32::from(u8::from(flaps));
        let throttle_step = mulss(self.rd(|s| s.throttle_rate), x2);
        let old_flaps = c.flaps;
        let old_trim = c.pitch_trim;
        let flaps_diff = subss(flap_target, old_flaps);
        let new_flaps = addss(step_clamp(flaps_diff, throttle_step), old_flaps);
        c.flaps = new_flaps;
        let trim_step = mulss(self.rd(|s| s.trim_rate), x2);
        let neg_trim = subss(0.0, old_trim);
        let new_trim = addss(step_clamp(neg_trim, trim_step), old_trim);
        c.pitch_trim = new_trim;
        let alt_err = subss(x1, pos_y);
        let (throttle_err, result);
        if alt_err.abs() < 5.0 {
            let vert_speed = self.rd(|s| s.velocity).y;
            let toward = |c: &mut AirplaneControls, limit: f32| {
                let pitch_step = mulss(mulss(self.rd(|s| s.pitch_control_rate), K_0_1), x2);
                let pitch_diff = subss(limit, c.pitch);
                c.pitch = addss(step_clamp(pitch_diff, pitch_step), c.pitch);
            };
            if vert_speed < -0.5 {
                let limit = self.rd(|s| s.max_trim);
                if limit > c.pitch {
                    toward(&mut c, limit);
                }
            } else if vert_speed > 0.5 {
                let limit = -self.rd(|s| s.max_trim);
                if c.pitch > limit {
                    toward(&mut c, limit);
                }
            }
            let throttle_goal = if flaps { self.rd(|s| s.approach_throttle) } else { 1.0 };
            throttle_err = subss(throttle_goal, c.throttle);
            result = 0;
        } else if alt_err > 0.0 {
            let pitch_old = c.pitch;
            let pitch_step2 = mulss(mulss(self.rd(|s| s.pitch_control_rate), K_0_1), x2);
            let pitch_diff2 = subss(1.0, pitch_old);
            c.pitch = addss(step_clamp(pitch_diff2, pitch_step2), pitch_old);
            let high_throttle =
                if flaps { addss(self.rd(|s| s.approach_throttle), self.rd(|s| s.approach_throttle)) } else { 1.0 };
            throttle_err = subss(high_throttle, c.throttle);
            result = 1;
        } else {
            let new_pitch = if alt_err > -5.0 {
                let pitch_step3 = mulss(x2, self.rd(|s| s.pitch_control_rate));
                let pitch_diff3 = subss(self.rd(|s| s.descent_pitch), c.pitch);
                addss(c.pitch, step_clamp(pitch_diff3, pitch_step3))
            } else {
                let low_step = mulss(mulss(self.rd(|s| s.pitch_control_rate), K_0_1), x2);
                let low_diff = subss(-1.0, c.pitch);
                addss(c.pitch, step_clamp(low_diff, low_step))
            };
            let old_throttle = c.throttle;
            c.pitch = new_pitch;
            throttle_err = subss(self.rd(|s| s.approach_throttle), old_throttle);
            result = -1;
        }
        let new_throttle = addss(step_clamp(throttle_err, throttle_step), c.throttle);
        c.pitch = clamp11(c.pitch);
        c.roll = clamp11(c.roll);
        c.yaw = clamp11(c.yaw);
        let min_thr = if self.rd(|s| s.airplane_state) >= 2 { self.rd(|s| s.min_throttle_flying) } else { -1.0 };
        c.throttle = if new_throttle < min_thr {
            min_thr
        } else if 1.0 < new_throttle {
            1.0
        } else {
            new_throttle
        };
        c.flaps = if new_flaps < 0.0 {
            0.0
        } else if 1.0 < new_flaps {
            1.0
        } else {
            new_flaps
        };
        let lim = -self.rd(|s| s.max_trim);
        c.pitch_trim = if new_trim < lim {
            lim
        } else if self.rd(|s| s.max_trim) < new_trim {
            self.rd(|s| s.max_trim)
        } else {
            new_trim
        };
        self.put_controls(c);
        result
    }

    /// Take-off step (state 0 calls `pick_runway_direction`); see [`Self::ai_take_off_at`].
    pub fn ai_take_off(&self, this: &dyn AirplaneClass, dt: f32) -> bool {
        let a = this.automaton();
        self.ai_take_off_at(&a.position.get(), &a.orientation.get(), dt, |p, s, d| {
            self.pick_runway_direction(this, p, s, d, false);
        })
    }

    /// Body of `ai_take_off_at`, by the take-off state, with the position `pos` and orientation `ori`.
    /// State 0: two stored values are set to 0, `pick_runway_direction(pos, start, dir, false)` runs,
    /// the stored position becomes pos, the stored start becomes start, the stored end becomes
    /// start + dir * 200, and the state becomes 1. State 1: within 3 m of the start, `ai_stop` (done:
    /// state 2); else `ai_taxi` toward the start (or, more than 10 m off the runway ray, toward the
    /// nearest point of the ray). State 2: `ai_turn_to_vector(end - start)` (done: state 3). State 3:
    /// the same, plus `ai_approach_altitude(pos.y + 100, false)`. Returns whether `airplane_state` == 3.
    pub fn ai_take_off_at(
        &self,
        pos: &Vector3,
        ori: &Vector3,
        x1: f32,
        pick: impl FnOnce(&Vector3, &mut Vector3, &mut Vector3),
    ) -> bool {
        let pt = |v: &Vector3| [v.x, v.y, v.z];
        match self.rd(|s| s.take_off_state) {
            0 => {
                self.put_landing_state(0);
                self.put_turn_state(0);
                let mut l48 = Vector3::default();
                let mut l64 = Vector3::default();
                pick(pos, &mut l48, &mut l64);
                self.put_circle_origin(*pos);
                let scaled_x = mulss(l64.x, 200.0);
                let scaled_y = mulss(l64.y, 200.0);
                let scaled_z = mulss(200.0, l64.z);
                let end = Vector3 { x: addss(l48.x, scaled_x), y: addss(l48.y, scaled_y), z: addss(l48.z, scaled_z) };
                let mut b = self.rd(|s| s.approach_box);
                b[0] = l48;
                b[1] = end;
                self.put_approach_box(b);
                self.put_take_off_state(1);
            }
            2 => {
                let b = self.rd(|s| s.approach_box);
                let d = Vector3 { x: subss(b[1].x, b[0].x), y: subss(b[1].y, b[0].y), z: subss(b[1].z, b[0].z) };
                if self.ai_turn_to_vector_at(ori, &d, x1) {
                    self.put_take_off_state(3);
                }
            }
            3 => {
                let b = self.rd(|s| s.approach_box);
                let d = Vector3 { x: subss(b[1].x, b[0].x), y: subss(b[1].y, b[0].y), z: subss(b[1].z, b[0].z) };
                self.ai_turn_to_vector_at(ori, &d, x1);
                self.ai_approach_altitude_at(pos.y, addss(pos.y, 100.0), false, x1);
            }
            1 => {
                let b = self.rd(|s| s.approach_box);
                let (s, e) = (b[0], b[1]);
                let dy = subss(s.y, pos.y);
                let dz = subss(s.z, pos.z);
                let dx = subss(s.x, pos.x);
                let dy_sq = mulss(dy, dy);
                let dz_sq = mulss(dz, dz);
                if sqrtss(addss(dz_sq, addss(dy_sq, mulss(dx, dx)))) < 3.0 {
                    if self.ai_stop_at(ori, x1) {
                        self.put_take_off_state(2);
                    }
                    return self.rd(|s| s.airplane_state) == 3;
                }
                let rx = subss(e.x, s.x);
                let ry = subss(e.y, s.y);
                let rz = subss(e.z, s.z);
                let inv_len = divss(K_ONE, sqrtss(addss(addss(mulss(rx, rx), mulss(ry, ry)), mulss(rz, rz))));
                let l48 = Vector3 { x: mulss(rx, inv_len), y: mulss(ry, inv_len), z: mulss(inv_len, rz) };
                let ray_dist = ::av_lib::geometry_utilities::GeometryUtilities::point_distance_to_ray(
                    &pt(pos),
                    &pt(&s),
                    &pt(&l48),
                );
                let mut target = s;
                if ray_dist > 10.0 {
                    let px = pos.x;
                    let tx = pos.y;
                    let ty = subss(s.x, px);
                    let tz = subss(s.y, tx);
                    let dist_sq = subss(s.z, pos.z);
                    let lead = l48.x;
                    let fx = subss(mulss(tz, l48.z), mulss(dist_sq, l48.y));
                    let fy = subss(mulss(dist_sq, lead), mulss(ty, l48.z));
                    let fz = subss(mulss(ty, l48.y), mulss(tz, lead));
                    let side = mulss(l48.z, fx);
                    let nx_out = mulss(fx, l48.y);
                    let ny_out = subss(mulss(l48.y, fz), mulss(l48.z, fy));
                    let nz_out = subss(side, mulss(fz, lead));
                    let step = subss(mulss(fy, lead), nx_out);
                    target = Vector3 { x: addss(ny_out, px), y: addss(nz_out, tx), z: addss(step, pos.z) };
                }
                self.ai_taxi_at(pos, ori, &target, x1);
            }
            _ => {}
        }
        self.rd(|s| s.airplane_state) == 3
    }

    /// Follow-ray step; see [`Self::ai_follow_ray_at`].
    pub fn ai_follow_ray(&self, this: &dyn AirplaneClass, origin: &Vector3, dir: &Vector3, dt: f32) -> bool {
        let a = this.automaton();
        self.ai_follow_ray_at(&a.position.get(), &a.orientation.get(), origin, dir, dt)
    }

    /// Body of `ai_follow_ray_at`, with the position `pos` and orientation `ori`, both flat (y = 0). Roll steps toward the side of the ray (from the 2D side test) times its distance / 100, clamped to [0, 1]. Yaw steps toward (1 - cos) or (cos - 1), chosen by the side of the heading, * 1.5, plus side * 0.001 * distance beyond 5 m. Returns true within 5 m and pi/30.
    pub fn ai_follow_ray_at(&self, pos: &Vector3, ori: &Vector3, origin: &Vector3, dir: &Vector3, x1: f32) -> bool {
        let mut c = self.rd(|s| s.controls);
        let dir_x = dir.x;
        let dir_z = dir.z;
        let unit = K_ONE;
        let dir_x_sq = mulss(dir_x, dir_x);
        let dx2_plus = addss(dir_x_sq, 0.0);
        let dir_z_sq = mulss(dir_z, dir_z);
        let inv_dir_len = divss(unit, sqrtss(addss(dx2_plus, dir_z_sq)));
        let l208 = [mulss(dir_x, inv_dir_len), mulss(inv_dir_len, 0.0), mulss(dir_z, inv_dir_len)];
        let inv_len2 = divss(unit, sqrtss(addss(dir_z_sq, dir_x_sq)));
        let rx = mulss(dir_x, inv_len2);
        let rz = mulss(inv_len2, dir_z);
        let l192 = [origin.x, 0.0, origin.z];
        let ox = ori.x;
        let oz = ori.z;
        let inv_ori_len = divss(unit, sqrtss(addss(addss(mulss(ox, ox), 0.0), mulss(oz, oz))));
        let ori_mid = mulss(inv_ori_len, 0.0);
        let ox_n = mulss(inv_ori_len, ox);
        let oz_n = mulss(inv_ori_len, oz);
        let l176 = [pos.x, 0.0, pos.z];
        let g = ::av_lib::geometry_utilities::GeometryUtilities::point_distance_to_ray;
        let dist = g(&l176, &l192, &l208);
        let side_test = ::av_lib::geometry_utilities::GeometryUtilities::point_relative_to_ray_2d(
            &[pos.x, pos.z],
            &[origin.x, origin.z],
            &[rx, rz],
        );
        let sign = if 0.0 < side_test { 1.0 } else { -1.0 };
        let roll_raw = mulss(0.01, dist);
        let v28c = if roll_raw < 0.0 {
            0.0
        } else if 1.0 < roll_raw {
            1.0
        } else {
            roll_raw
        };
        let roll_target = mulss(v28c, sign);
        let roll_step = mulss(self.rd(|s| s.roll_control_rate), x1);
        let roll_diff = subss(roll_target, c.roll);
        c.roll = addss(c.roll, step_clamp(roll_diff, roll_step));
        let cross_a = mulss(ox_n, l208[2]);
        let side_cross = subss(cross_a, mulss(oz_n, l208[0]));
        let cross_b = mulss(ori_mid, l208[1]);
        let cross_c = mulss(ox_n, l208[0]);
        let dot_part = addss(cross_c, cross_b);
        let dot_sum = addss(mulss(oz_n, l208[2]), dot_part);
        let cos_clamped = clamp11(dot_sum);
        let angle = acosf(cos_clamped);
        let neg_one_plus = addss(-1.0, cos_clamped);
        let mut yaw_target =
            mulss(mulss(if 0.0 < side_cross { subss(1.0, cos_clamped) } else { neg_one_plus }, 0.5), 3.0);
        if dist > 5.0 {
            yaw_target = addss(yaw_target, mulss(mulss(sign, 0.001), dist));
        }
        let yaw_step = mulss(x1, self.rd(|s| s.yaw_control_rate));
        let yaw_diff = subss(yaw_target, c.yaw);
        c.yaw = addss(c.yaw, step_clamp(yaw_diff, yaw_step));
        self.put_controls(c);
        dist < 5.0 && angle < K_TURN_DONE
    }

    /// Follow-vector-and-turn step; see [`Self::ai_follow_vector_and_turn_at`].
    pub fn ai_follow_vector_and_turn(
        &self,
        this: &dyn AirplaneClass,
        d1: &Vector3,
        p: &Vector3,
        d2: &Vector3,
        dt: f32,
    ) -> bool {
        let a = this.automaton();
        self.ai_follow_vector_and_turn_at(&a.position.get(), &a.orientation.get(), d1, p, d2, dt)
    }

    /// Body of `ai_follow_vector_and_turn_at`, by the turn state. State 0: follow the ray (`p`, `d1`)
    /// until the distance ahead to `p` (along the heading, over the flat speed) is under twice the time
    /// to turn (angle d1->d2 / the turn rate, at most 5); state becomes 1. State 1: roll (beyond pi/90)
    /// and yaw toward the flat cross product of heading and `d2` until within pi/30; state becomes 2.
    /// State 2: follow the ray (`p`, `d2`) and return true.
    pub fn ai_follow_vector_and_turn_at(
        &self,
        pos: &Vector3,
        ori: &Vector3,
        d1: &Vector3,
        p: &Vector3,
        d2: &Vector3,
        x1: f32,
    ) -> bool {
        let one = K_ONE;
        let d2x = d2.x;
        let d2z = d2.z;
        let inv_d2 = divss(one, sqrtss(addss(addss(mulss(d2x, d2x), 0.0), mulss(d2z, d2z))));
        let d2n_x = mulss(d2x, inv_d2);
        let d2n_z = mulss(d2z, inv_d2);
        let d2_mid = mulss(inv_d2, 0.0);
        let ox = ori.x;
        let oz = ori.z;
        let inv_ori = divss(one, sqrtss(addss(addss(mulss(ox, ox), 0.0), mulss(oz, oz))));
        let ori_nx = mulss(ox, inv_ori);
        let ori_nz = mulss(oz, inv_ori);
        let ori_mid = mulss(inv_ori, 0.0);
        let mut turn = false;
        if self.rd(|s| s.turn_state) == 0 {
            let d1x = d1.x;
            let d1z = d1.z;
            let inv_d1 = divss(one, sqrtss(addss(addss(mulss(d1x, d1x), 0.0), mulss(d1z, d1z))));
            let vel = self.rd(|s| s.velocity);
            let (vx, vz) = (vel.x, vel.z);
            let d1n_z = mulss(d1z, inv_d1);
            let d1n_x = mulss(d1x, inv_d1);
            let d1_mid = mulss(inv_d1, 0.0);
            let cos_raw = addss(addss(mulss(d1n_x, d2n_x), mulss(d1_mid, d2_mid)), mulss(d1n_z, d2n_z));
            let cos_clamp = clamp11(cos_raw);
            let dpx = subss(p.x, pos.x);
            let dpz = subss(p.z, pos.z);
            let angle = acosf(cos_clamp);
            let time_turn = divss(angle, self.rd(|s| s.turn_rate));
            let num = addss(addss(mulss(dpx, ori_nx), mulss(ori_mid, 0.0)), mulss(dpz, ori_nz));
            let ahead = divss(num, sqrtss(addss(addss(mulss(vx, vx), 0.0), mulss(vz, vz))));
            let twice_time = addss(time_turn, time_turn);
            if (if 5.0 < twice_time { 5.0 } else { twice_time }) > ahead {
                self.put_turn_state(1);
                turn = true;
            } else {
                self.ai_follow_ray_at(pos, ori, p, d1, x1);
            }
        }
        if !turn {
            match self.rd(|s| s.turn_state) {
                1 => turn = true,
                2 => {}
                _ => return false,
            }
        }
        if turn {
            let mut c = self.rd(|s| s.controls);
            let roll_want = subss(mulss(d2n_z, ori_nx), mulss(d2n_x, ori_nz));
            let cos_dir = addss(addss(mulss(d2n_x, ori_nx), mulss(d2_mid, ori_mid)), mulss(d2n_z, ori_nz));
            let turn_angle = acosf(clamp11(cos_dir));
            if turn_angle > K_TURN_DEAD {
                let roll_step = mulss(self.rd(|s| s.roll_control_rate), x1);
                let roll_diff = subss(roll_want, c.roll);
                c.roll = addss(c.roll, step_clamp(roll_diff, roll_step));
            }
            let yaw_step = mulss(self.rd(|s| s.yaw_control_rate), x1);
            let yaw_diff = subss(roll_want, c.yaw);
            c.yaw = addss(c.yaw, step_clamp(yaw_diff, yaw_step));
            self.put_controls(c);
            if turn_angle < K_TURN_DONE {
                self.put_turn_state(2);
            } else {
                return false;
            }
        }
        self.ai_follow_ray_at(pos, ori, p, d2, x1);
        true
    }
}

// ---------------------------------------------------------------------------------------------
// Airplane (ticket R-O3-03c): SetAirplaneState, PickApproachBox, AI_GotoDestination, AI_Land
// and AI_PursueGoal. The bodies are generic over [`AirplaneHost`] (the base's members and every
// call outside the airplane), so a test double runs them without a whole automaton; the real
// object is `dyn AirplaneClass`. Float ops keep the machine code's order (destination first).
// ---------------------------------------------------------------------------------------------

use crate::automata::with_tuning_params;

/// Distance under which the goto destination counts as near, and the radius of its circling.
const K_GOTO_NEAR: f32 = 640.0;
/// Arrival factor for the goto destination.
const K_GOTO_ARRIVE: f32 = f32::from_bits(0x3e19_999a);

/// The calls of the R-O3-03c bodies outside the airplane's own members.
pub trait AirplaneHost {
    fn ap_pos(&self) -> Vector3;
    fn ap_set_pos(&self, p: Vector3);
    fn ap_dest(&self) -> Vector3;
    fn ap_set_dest(&self, p: Vector3);
    fn ap_ori(&self) -> Vector3;
    fn ap_set_ori(&self, o: Vector3);
    /// Applies in the player drive state.
    fn ap_driven(&self) -> bool;
    fn ap_clip_to_world(&self, p: &mut Vector3);
    fn ap_altitude(&self, p: &Vector3) -> f32;
    /// Reads the terrain's maximum height, the tallest building altitude, and the city's X and Z
    /// sizes.
    fn ap_max_height(&self) -> f32;
    fn ap_tallest_building(&self) -> f32;
    fn ap_city_size_x(&self) -> f32;
    fn ap_city_size_z(&self) -> f32;
    /// Starts a sound event through the audio event manager.
    fn ap_aems_start(&self, ev: u32);
    fn ap_aems_end(&self, ev: u32);
    /// R-O3-03b's `PickRunwayDirection/AI_TakeOff` (they need `this`) and `FindFireNearLocation`.
    fn ap_pick_runway_direction(&self, pos: &Vector3, start: &mut Vector3, dir: &mut Vector3, landing: bool);
    fn ap_take_off(&self, dt: f32) -> bool;
    fn ap_find_fire(&self, p: &Vector3, out: &mut Vector3) -> bool;
    /// Reads the current behaviour. Base-automaton operations used here: pop state; push state (no controller,
    /// time -1.0f, false, 0, 0, no template); set dispatch state; get opacity; set opacity.
    fn ap_behavior(&self) -> u32;
    fn ap_pop_state(&self);
    fn ap_push_state(&self, state: u32);
    fn ap_set_dispatch_state(&self, s: u32);
    fn ap_opacity(&self) -> f32;
    fn ap_set_opacity(&self, o: f32, t: f32);
    /// Looks up the lot manager's lot for both points and compares them as pointers.
    fn ap_same_lot(&self, a: &Vector3, b: &Vector3) -> bool;
}

impl AirplaneHost for dyn AirplaneClass + '_ {
    fn ap_pos(&self) -> Vector3 {
        self.automaton().position.get()
    }
    fn ap_set_pos(&self, p: Vector3) {
        self.automaton().position.set(p);
    }
    fn ap_dest(&self) -> Vector3 {
        self.automaton().destination.get()
    }
    fn ap_set_dest(&self, p: Vector3) {
        self.automaton().destination.set(p);
    }
    fn ap_ori(&self) -> Vector3 {
        self.automaton().orientation.get()
    }
    fn ap_set_ori(&self, o: Vector3) {
        self.automaton().orientation.set(o);
    }
    fn ap_driven(&self) -> bool {
        self.aircraft().in_player_drive_state.get() != 0
    }
    fn ap_clip_to_world(&self, p: &mut Vector3) {
        self.aircraft().clip_to_world(p);
    }
    fn ap_altitude(&self, p: &Vector3) -> f32 {
        self.aircraft().get_altitude(p)
    }
    fn ap_max_height(&self) -> f32 {
        ctx().terrain().max_height()
    }
    fn ap_tallest_building(&self) -> f32 {
        ctx().effects_manager().get_tallest_building_altitude()
    }
    fn ap_city_size_x(&self) -> f32 {
        ctx().city().size_x()
    }
    fn ap_city_size_z(&self) -> f32 {
        ctx().city().size_z()
    }
    fn ap_aems_start(&self, ev: u32) {
        ::av_lib::sl_accessor::aems()
            .expect("SL::AEMS() null: the original crashes")
            .start_sound(AEMSEvents_AEMSEventType(ev));
    }
    fn ap_aems_end(&self, ev: u32) {
        ::av_lib::sl_accessor::aems()
            .expect("SL::AEMS() null: the original crashes")
            .end_sound(AEMSEvents_AEMSEventType(ev));
    }
    fn ap_pick_runway_direction(&self, pos: &Vector3, start: &mut Vector3, dir: &mut Vector3, landing: bool) {
        self.airplane().pick_runway_direction(self, pos, start, dir, landing);
    }
    fn ap_take_off(&self, dt: f32) -> bool {
        self.airplane().ai_take_off(self, dt)
    }
    fn ap_find_fire(&self, p: &Vector3, out: &mut Vector3) -> bool {
        self.airplane().find_fire_near_location(p, out)
    }
    fn ap_behavior(&self) -> u32 {
        AutomatonInterface::get_behavior(self)
    }
    fn ap_pop_state(&self) {
        AutomatonInterface::pop_state(self);
    }
    fn ap_push_state(&self, state: u32) {
        AutomatonInterface::push_state(self, state, None, f32::from_bits(0xbf80_0000), false, 0, 0, None);
    }
    fn ap_set_dispatch_state(&self, s: u32) {
        AutomatonInterface::set_dispatch_state(self, DispatchManagerDispatchState(s));
    }
    fn ap_opacity(&self) -> f32 {
        AutomatonInterface::get_opacity(self)
    }
    fn ap_set_opacity(&self, o: f32, t: f32) {
        AutomatonInterface::set_opacity(self, o, t);
    }
    fn ap_same_lot(&self, a: &Vector3, b: &Vector3) -> bool {
        let lm = ctx().lot_manager();
        let la = lm.get_lot_by_position(a).map(|l| Rc::as_ptr(&l).cast::<()>());
        let lb = lm.get_lot_by_position(b).map(|l| Rc::as_ptr(&l).cast::<()>());
        la == lb
    }
}

/// `if v < 0 { 0 } else if 1 < v { 1 } else { v }`: the `minss 1.0` + `cmpltss 0` + `andnps`
/// clamp of `AI_Land` (a NaN passes through).
fn clamp01(v: f32) -> f32 {
    if v < 0.0 {
        0.0
    } else if 1.0 < v {
        1.0
    } else {
        v
    }
}

/// `maxss`: `a > b ? a : b` (a NaN gives `b`).
fn maxss(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

/// `minss`: `a < b ? a : b` (a NaN gives `b`).
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

fn vsub(a: &Vector3, b: &Vector3) -> Vector3 {
    Vector3 { x: subss(a.x, b.x), y: subss(a.y, b.y), z: subss(a.z, b.z) }
}

impl Airplane {
    /// Sets the airplane state; does nothing when unchanged. To 0, when driven: end sound 9, 8 and 10,
    /// then start sound 10. To 1: `drops_left` = 3; from 0 when driven, start sound 9; from 3 when driven,
    /// end sound 13 and start sound 13. Then `airplane_state` is set to the state.
    pub fn set_airplane_state<H: AirplaneHost + ?Sized>(&self, h: &H, s: i32) {
        let old = self.rd(|s| s.airplane_state);
        if old == s {
            return;
        }
        if s == 1 {
            self.put_drops_left(3);
            let mut cur = old;
            if cur == 0 {
                if !h.ap_driven() {
                    self.put_airplane_state(s);
                    return;
                }
                h.ap_aems_start(9);
                cur = self.rd(|s| s.airplane_state);
            }
            if cur == 3 && h.ap_driven() {
                h.ap_aems_end(13);
                h.ap_aems_start(13);
            }
        } else if s == 0 && h.ap_driven() {
            h.ap_aems_end(9);
            h.ap_aems_end(8);
            h.ap_aems_end(10);
            h.ap_aems_start(10);
        }
        self.put_airplane_state(s);
    }

    /// The side n = normalize(dir x kWorldUp), flipped unless it points toward the city center
    /// (SizeX/2, 0, SizeZ/2) from start. The leg length is (max(MaxHeight, tallest building) - start.y)
    /// / descent slope, at least 500 and at most max(SizeX, `SizeZ`).
    /// Corner 3 = start, corner 2 = start - dir * len, corner 1 = corner 2 + n * len,
    /// corner 0 = corner 1 + dir * len.
    /// Each corner is clipped to the world and set at start.y + slope * (path length so far).
    /// Returns nothing.
    pub fn pick_approach_box<H: AirplaneHost + ?Sized>(&self, h: &H, start: &Vector3, dir: &Vector3) {
        let size_x = h.ap_city_size_x();
        let size_z = h.ap_city_size_z();
        let size_max = maxss(size_z, size_x);
        let size_x2 = h.ap_city_size_x();
        let size_z2 = h.ap_city_size_z();
        let (cx, cz) = (mulss(size_x2, 0.5), mulss(size_z2, 0.5));
        let up = K_WORLD_UP;
        let sy = subss(mulss(dir.z, up.x), mulss(up.z, dir.x));
        let sx = subss(mulss(up.z, dir.y), mulss(up.y, dir.z));
        let sz = subss(mulss(dir.x, up.y), mulss(up.x, dir.y));
        let k = divss(K_ONE, sqrtss(addss(mulss(sz, sz), addss(mulss(sy, sy), mulss(sx, sx)))));
        let (mut nx, mut ny, mut nz) = (mulss(k, sx), mulss(sy, k), mulss(k, sz));
        let neg_start_y = subss(0.0, start.y);
        let dot = addss(mulss(subss(cz, start.z), nz), addss(mulss(neg_start_y, ny), mulss(subss(cx, start.x), nx)));
        if !(dot > 0.0) {
            nx = -nx;
            ny = -ny;
            nz = -nz;
        }
        let h1 = h.ap_max_height();
        let h2 = h.ap_tallest_building();
        let leg_len_raw = divss(subss(maxss(h2, h1), start.y), self.rd(|s| s.descent_slope));
        let len = if leg_len_raw < 500.0 { 500.0 } else { minss(size_max, leg_len_raw) };
        let mut b = self.rd(|s| s.approach_box);
        b[3] = *start;
        self.put_approach_box(b);
        let slope = self.rd(|s| s.descent_slope);
        let dist = |l: &Vector3, c: &Vector3| {
            let d = vsub(l, c);
            sqrtss(addss(mulss(d.z, d.z), addss(mulss(d.y, d.y), mulss(d.x, d.x))))
        };
        let mut l = Vector3 {
            x: subss(start.x, mulss(dir.x, len)),
            y: subss(start.y, mulss(dir.y, len)),
            z: subss(start.z, mulss(dir.z, len)),
        };
        h.ap_clip_to_world(&mut l);
        let l1 = addss(dist(&l, &b[3]), 0.0);
        b[2] = Vector3 { x: l.x, y: addss(mulss(slope, l1), start.y), z: l.z };
        self.put_approach_box(b);
        l = Vector3 { x: addss(mulss(nx, len), l.x), y: addss(mulss(ny, len), b[2].y), z: addss(mulss(len, nz), l.z) };
        h.ap_clip_to_world(&mut l);
        let l2 = addss(dist(&l, &b[2]), l1);
        b[1] = Vector3 { x: l.x, y: addss(mulss(slope, l2), start.y), z: l.z };
        self.put_approach_box(b);
        l = Vector3 {
            x: addss(mulss(dir.x, len), l.x),
            y: addss(mulss(dir.y, len), b[1].y),
            z: addss(mulss(dir.z, len), l.z),
        };
        h.ap_clip_to_world(&mut l);
        let l3 = addss(dist(&l, &b[1]), l2);
        b[0] = Vector3 { x: l.x, y: addss(mulss(l3, slope), start.y), z: l.z };
        self.put_approach_box(b);
    }

    /// Goto-destination step. On the ground or climbing (`airplane_state` <= 2): `ai_take_off`, returns false.
    /// Otherwise, with `u` = normalize(p - circle origin) and `w` = normalize(p - pos): near p (< 640) and heading away (u.w < -0.5),
    /// the circle restarts at pos (circle origin = pos, circle counter = 0).
    /// Near the circle's origin (|p - circle origin| < 640) the waypoint is the origin + 640 * normalize(u x kWorldUp), clipped.
    /// With the turn counter == 0, `ai_turn_to_vector` runs toward it from the origin (done: turn counter incremented, circle counter = 0; returns false).
    /// Otherwise `ai_follow_vector_and_turn(waypoint - pos, waypoint, p - waypoint)` runs, and in turn state 2 with w.ori < -0.5 the circle restarts at pos.
    /// Far away, `ai_turn_to_vector(p - pos)` runs.
    /// Then `ai_approach_altitude(p.y)`, or p.y + slope * |p - pos| up to the ceiling max(MaxHeight, tallest building) when that is above p.y, with no flaps.
    /// GetAltitude(p) is always called.
    /// Returns true when the step said done and sqrt(pos.y - ground) * speed * 0.15 > |p - pos|.
    pub fn ai_goto_destination<H: AirplaneHost + ?Sized>(&self, h: &H, p: &Vector3, x1: f32) -> bool {
        if self.rd(|s| s.airplane_state) <= 2 {
            h.ap_take_off(x1);
            return false;
        }
        let e0 = self.rd(|s| s.circle_origin);
        let d = vsub(p, &e0);
        let le = sqrtss(addss(mulss(d.z, d.z), addss(mulss(d.y, d.y), mulss(d.x, d.x))));
        let k = divss(K_ONE, le);
        let u = Vector3 { x: mulss(d.x, k), y: mulss(k, d.y), z: mulss(k, d.z) };
        let pos = h.ap_pos();
        let d = vsub(p, &pos);
        let lp = sqrtss(addss(mulss(d.z, d.z), addss(mulss(d.x, d.x), mulss(d.y, d.y))));
        let kp = divss(K_ONE, lp);
        let w = Vector3 { x: mulss(d.x, kp), y: mulss(kp, d.y), z: mulss(kp, d.z) };
        let mut e = e0;
        if lp < K_GOTO_NEAR {
            let dot = addss(mulss(u.z, w.z), addss(mulss(u.x, w.x), mulss(u.y, w.y)));
            if dot < -0.5 {
                e = pos;
                self.put_circle_origin(pos);
                self.put_turn_state(0);
            }
        }
        let ret;
        if le < K_GOTO_NEAR {
            let up = K_WORLD_UP;
            let cx = subss(mulss(u.y, up.z), mulss(u.z, up.y));
            let cy = subss(mulss(u.z, up.x), mulss(up.z, u.x));
            let cz = subss(mulss(u.x, up.y), mulss(u.y, up.x));
            let kc = divss(K_ONE, sqrtss(addss(mulss(cz, cz), addss(mulss(cy, cy), mulss(cx, cx)))));
            let mut l = Vector3 {
                x: addss(e.x, mulss(mulss(cx, kc), K_GOTO_NEAR)),
                y: addss(e.y, mulss(mulss(cy, kc), K_GOTO_NEAR)),
                z: addss(mulss(mulss(kc, cz), K_GOTO_NEAR), e.z),
            };
            h.ap_clip_to_world(&mut l);
            if self.rd(|s| s.approach_corner) == 0 {
                let d = vsub(&l, &self.rd(|s| s.circle_origin));
                if self.ai_turn_to_vector_at(&h.ap_ori(), &d, x1) {
                    self.put_approach_corner(self.rd(|s| s.approach_corner).wrapping_add(1));
                    self.put_turn_state(0);
                }
                ret = false;
            } else {
                let pos = h.ap_pos();
                let d1 = vsub(&l, &pos);
                let d2 = vsub(p, &l);
                ret = self.ai_follow_vector_and_turn_at(&pos, &h.ap_ori(), &d1, &l, &d2, x1);
                if self.rd(|s| s.turn_state) == 2 {
                    let o = h.ap_ori();
                    let dot = addss(mulss(w.z, o.z), addss(mulss(w.x, o.x), mulss(w.y, o.y)));
                    if dot < -0.5 {
                        self.put_circle_origin(h.ap_pos());
                        self.put_approach_corner(0);
                        self.put_turn_state(0);
                    }
                }
            }
        } else {
            ret = self.ai_turn_to_vector_at(&h.ap_ori(), &vsub(p, &pos), x1);
        }
        let py = p.y;
        let h1 = h.ap_max_height();
        let h2 = h.ap_tallest_building();
        let m = maxss(h2, h1);
        let mut alt = py;
        if m > py {
            alt = addss(py, mulss(self.rd(|s| s.descent_slope), lp));
            if alt > m {
                alt = m;
            }
        }
        self.ai_approach_altitude_at(h.ap_pos().y, alt, false, x1);
        let v = self.rd(|s| s.velocity);
        let pos_y = h.ap_pos().y;
        let ground = h.ap_altitude(p);
        if !ret {
            return false;
        }
        let speed = sqrtss(addss(mulss(v.z, v.z), addss(mulss(v.x, v.x), mulss(v.y, v.y))));
        mulss(sqrtss(subss(pos_y, ground)), mulss(speed, K_GOTO_ARRIVE)) > lp
    }

    /// Landing step, by the landing state `landing_state`. State 0: that field is set to 0.
    /// On the ground (`airplane_state` <= 1) the state becomes 4.
    /// Otherwise the circle origin is set to pos, `pick_runway_direction` runs (home lot, landing) along with `pick_approach_box`,
    /// the turn counter and circle counter are set to 0, and the state becomes 1.
    /// State 1: turn toward corner 0 (from the circle origin, or from beside the box when within 200 of it or past it) at corner 0's height.
    /// Past it and turned: state 2 (circle counter = 0).
    /// State 2: fly the box (`ai_follow_vector_and_turn` corner to corner, turn counter the corner) at clamp(ceiling, corner 2's height, corner 0's height); at that altitude the state becomes 3.
    /// State 3: the same with flaps at min(the corner's height - 5, ceiling) (corner i's height lerped with itself).
    /// On the last leg (turn counter == 3), `ai_follow_ray` runs along the runway, with pos, orientation and velocity eased toward the runway (by clamp(2t - 1) * dt).
    /// The state becomes 0 when past the runway end and corner 3; on the ground it becomes 4.
    /// State 4: set airplane state 1 when flying; above 10 m/s, `ai_stop`; within 5 m of home, `ai_stop` (its result is returned);
    /// otherwise `ai_taxi` home (or to the runway line point beside pos, more than 10 m off). Other states return false.
    pub fn ai_land<H: AirplaneHost + ?Sized>(&self, h: &H, x1: f32) -> bool {
        match self.rd(|s| s.landing_state) {
            0 => {
                self.put_take_off_state(0);
                if self.rd(|s| s.airplane_state) <= 1 {
                    self.put_landing_state(4);
                    return false;
                }
                self.put_circle_origin(h.ap_pos());
                let mut start = Vector3::default();
                let mut dir = Vector3::default();
                h.ap_pick_runway_direction(&self.rd(|s| s.home_position), &mut start, &mut dir, true);
                self.pick_approach_box(h, &start, &dir);
                self.put_approach_corner(0);
                self.put_landing_state(1);
                self.put_turn_state(0);
                false
            }
            1 => {
                let b = self.rd(|s| s.approach_box);
                let e = self.rd(|s| s.circle_origin);
                let pos = h.ap_pos();
                let a = vsub(&b[1], &b[0]);
                let bb = vsub(&b[0], &e);
                let c = vsub(&b[0], &pos);
                let s = addss(mulss(c.z, a.z), addss(mulss(c.x, a.x), mulss(c.y, a.y)));
                let lb = sqrtss(addss(mulss(bb.z, bb.z), addss(mulss(bb.x, bb.x), mulss(bb.y, bb.y))));
                let l = if 200.0 > lb || 0.0 > s {
                    Vector3 {
                        x: subss(subss(b[0].x, a.x), e.x),
                        y: subss(subss(b[0].y, a.y), e.y),
                        z: subss(subss(b[0].z, a.z), e.z),
                    }
                } else {
                    bb
                };
                let r = self.ai_turn_to_vector_at(&h.ap_ori(), &l, x1);
                self.ai_approach_altitude_at(h.ap_pos().y, self.rd(|s| s.approach_box)[0].y, false, x1);
                if s > 0.0 && r {
                    self.put_landing_state(2);
                    self.put_turn_state(0);
                }
                false
            }
            2 => {
                let i = self.rd(|s| s.approach_corner);
                let j = if i == 3 { 0 } else { i + 1 };
                let b = self.rd(|s| s.approach_box);
                let ci = b[i.wrap::<usize>()];
                let pos = h.ap_pos();
                let d1 = vsub(&ci, &pos);
                let d2 = vsub(&b[j.wrap::<usize>()], &ci);
                if self.ai_follow_vector_and_turn_at(&pos, &h.ap_ori(), &d1, &ci, &d2, x1) {
                    self.put_approach_corner(j);
                    self.put_turn_state(0);
                }
                let b = self.rd(|s| s.approach_box);
                let h1 = h.ap_max_height();
                let h2 = h.ap_tallest_building();
                let m = maxss(minss(maxss(h2, h1), b[0].y), b[2].y);
                if self.ai_approach_altitude_at(h.ap_pos().y, m, false, x1) == 0 {
                    self.put_landing_state(3);
                }
                false
            }
            3 => {
                let i = self.rd(|s| s.approach_corner);
                let prev = if i == 0 { 3 } else { i - 1 };
                let next = if i == 3 { 0 } else { i + 1 };
                let b = self.rd(|s| s.approach_box);
                let pos = h.ap_pos();
                let pp = b[prev.wrap::<usize>()];
                let bi = b[i.wrap::<usize>()];
                let (ddx, ddz) = (subss(pos.x, pp.x), subss(pos.z, pp.z));
                let dpp = sqrtss(addss(addss(mulss(ddx, ddx), 0.0), mulss(ddz, ddz)));
                let (sx, sz) = (subss(bi.x, pp.x), subss(bi.z, pp.z));
                let seg = sqrtss(addss(addss(mulss(sx, sx), 0.0), mulss(sz, sz)));
                let t = clamp01(divss(dpp, seg));
                let omt = subss(1.0, t);
                let yl = addss(mulss(bi.y, omt), mulss(bi.y, t));
                let h1 = h.ap_max_height();
                let h2 = h.ap_tallest_building();
                let m = maxss(h2, h1);
                let y5 = addss(yl, -5.0);
                let alt = if y5 > m { m } else { y5 };
                let i2 = self.rd(|s| s.approach_corner);
                if i2 > 2 {
                    let b3 = b[3];
                    let d = vsub(&self.rd(|s| s.runway_direction), &b3);
                    let o = b[i2.wrap::<usize>()];
                    self.ai_follow_ray_at(&h.ap_pos(), &h.ap_ori(), &o, &d, x1);
                    self.ai_approach_altitude_at(h.ap_pos().y, alt, true, x1);
                    let pos = h.ap_pos();
                    let v = self.rd(|s| s.velocity);
                    let (mut px, mut py, mut pz, mut vx, mut vz) = (pos.x, pos.y, pos.z, v.x, v.z);
                    let dot = addss(
                        mulss(subss(b3.z, pz), vz),
                        addss(mulss(subss(b3.x, px), vx), mulss(subss(b3.y, py), v.y)),
                    );
                    if dot > 0.0 {
                        let g = clamp01(addss(addss(t, t), -1.0));
                        let w = clamp01(mulss(g, x1));
                        let b2 = b[2];
                        let lx = addss(mulss(b2.x, omt), mulss(t, b3.x));
                        let lz = addss(mulss(omt, b2.z), mulss(t, b3.z));
                        let omw = subss(1.0, w);
                        px = addss(mulss(pos.x, omw), mulss(lx, w));
                        py = addss(mulss(pos.y, omw), mulss(w, alt));
                        pz = addss(mulss(lz, w), mulss(omw, pos.z));
                        h.ap_set_pos(Vector3 { x: px, y: py, z: pz });
                        let end = self.rd(|s| s.runway_direction);
                        let (qx, qy, qz) = (subss(end.x, b3.x), subss(end.y, b3.y), subss(end.z, b3.z));
                        let kq = divss(K_ONE, sqrtss(addss(mulss(qz, qz), addss(mulss(qy, qy), mulss(qx, qx)))));
                        let o = h.ap_ori();
                        let ox = addss(mulss(o.x, omw), mulss(mulss(qx, kq), w));
                        let oy = addss(mulss(o.y, omw), mulss(mulss(qy, kq), w));
                        let oz = addss(mulss(omw, o.z), mulss(mulss(kq, qz), w));
                        let ko = divss(K_ONE, sqrtss(addss(mulss(oz, oz), addss(mulss(oy, oy), mulss(ox, ox)))));
                        let (nox, noy, noz) = (mulss(ox, ko), mulss(oy, ko), mulss(ko, oz));
                        h.ap_set_ori(Vector3 { x: nox, y: noy, z: noz });
                        let kf = divss(K_ONE, sqrtss(addss(mulss(noz, noz), addss(mulss(nox, nox), 0.0))));
                        let (fx, fy, fz) = (mulss(nox, kf), mulss(0.0, kf), mulss(kf, noz));
                        let sp = addss(mulss(v.z, fz), addss(mulss(fy, v.y), mulss(v.x, fx)));
                        vx = mulss(fx, sp);
                        vz = mulss(sp, fz);
                        // Only x and z are stored; the velocity's y keeps its previous value.
                        self.put_velocity(Vector3 { x: vx, y: v.y, z: vz });
                    }
                    let end = self.rd(|s| s.runway_direction);
                    let e1 = addss(
                        mulss(subss(end.z, pz), vz),
                        addss(mulss(subss(end.x, px), vx), mulss(subss(end.y, py), v.y)),
                    );
                    if 0.0 > e1 {
                        let e2 = addss(
                            mulss(vz, subss(b3.z, pz)),
                            addss(mulss(subss(b3.x, px), vx), mulss(v.y, subss(b3.y, py))),
                        );
                        if 0.0 > e2 {
                            self.put_landing_state(0);
                        }
                    }
                } else {
                    let ci = b[i2.wrap::<usize>()];
                    let pos = h.ap_pos();
                    let d1 = vsub(&ci, &pos);
                    let d2 = vsub(&b[next.wrap::<usize>()], &ci);
                    if self.ai_follow_vector_and_turn_at(&pos, &h.ap_ori(), &d1, &ci, &d2, x1) {
                        self.put_approach_corner(next);
                        self.put_turn_state(0);
                    }
                    let a2 = maxss(alt, self.rd(|s| s.approach_box)[2].y);
                    self.ai_approach_altitude_at(h.ap_pos().y, a2, true, x1);
                }
                if self.rd(|s| s.airplane_state) <= 1 {
                    self.put_landing_state(4);
                }
                false
            }
            4 => {
                if self.rd(|s| s.airplane_state) >= 2 {
                    self.set_airplane_state(h, 1);
                }
                let v = self.rd(|s| s.velocity);
                let speed = sqrtss(addss(mulss(v.z, v.z), addss(mulss(v.x, v.x), mulss(v.y, v.y))));
                if speed > 10.0 {
                    self.ai_stop_at(&h.ap_ori(), x1);
                    return false;
                }
                let home = self.rd(|s| s.home_position);
                let pos = h.ap_pos();
                let d = vsub(&home, &pos);
                let dist = sqrtss(addss(mulss(d.z, d.z), addss(mulss(d.x, d.x), mulss(d.y, d.y))));
                if 5.0 > dist {
                    return self.ai_stop_at(&h.ap_ori(), x1);
                }
                let b3 = self.rd(|s| s.approach_box)[3];
                let q = vsub(&self.rd(|s| s.runway_direction), &b3);
                let k = divss(K_ONE, sqrtss(addss(mulss(q.z, q.z), addss(mulss(q.y, q.y), mulss(q.x, q.x)))));
                let n = Vector3 { x: mulss(q.x, k), y: mulss(k, q.y), z: mulss(k, q.z) };
                let t = addss(mulss(d.z, n.z), addss(mulss(d.x, n.x), mulss(d.y, n.y)));
                if t.abs() > 10.0 {
                    let l = Vector3 {
                        x: addss(pos.x, mulss(n.x, t)),
                        y: addss(mulss(n.y, t), pos.y),
                        z: addss(pos.z, mulss(n.z, t)),
                    };
                    self.ai_taxi_at(&h.ap_pos(), &h.ap_ori(), &l, x1);
                } else {
                    self.ai_taxi_at(&h.ap_pos(), &h.ap_ori(), &home, x1);
                }
                false
            }
            _ => false,
        }
    }

    /// Pursue-goal step, dispatched on the current behaviour.
    /// Behaviour 50: dispatch state 6 unless it is 0 or 4; when `ai_land` is done, dispatch 0 and pop the state.
    /// Behaviour 51: the destination is clipped; if it equals kUninit3DVector (within 0.0001) or `ai_goto_destination` reports arrival, pop the state.
    /// Behaviour 53: dispatch 5; the first time, the flag is set to 1, `drop_timer` = 2.0 and `drops_left` is decremented; otherwise, at `drop_timer` <= 0, the flag is set to 0 and pop the state.
    /// Behaviour 57: `find_fire_near_location(pursue_target, destination)`. If drops remain (`drops_left` > 0), push 53 and 51 (dispatch 3; without a fire, after popping, push 50 first). If none remain, push 50 (dispatch 4).
    /// Any other behaviour: pop the state unless it is 0; then, when flying (`airplane_state` >= 2), push 50; when landing (1), `ai_stop`;
    /// on the ground (0) and away from the home lot: with opacity 0, travel back home with the velocity scaled to 0 and set opacity 1 (sTuningParams);
    /// with opacity 1, set opacity 0 (sTuningParams).
    pub fn ai_pursue_goal<H: AirplaneHost + ?Sized>(&self, h: &H, x1: f32) {
        let behavior = h.ap_behavior();
        match behavior {
            50 => {
                if (self.rd(|s| s.dispatch_state) | 4) != 4 {
                    h.ap_set_dispatch_state(6);
                }
                if !self.ai_land(h, x1) {
                    return;
                }
                h.ap_set_dispatch_state(0);
                h.ap_pop_state();
            }
            51 => {
                let mut d = h.ap_dest();
                h.ap_clip_to_world(&mut d);
                h.ap_set_dest(d);
                let k = K_UNINIT_3D_VECTOR;
                if subss(d.x, k[0]).abs() < K_EPS && subss(d.y, k[1]).abs() < K_EPS && subss(d.z, k[2]).abs() < K_EPS {
                    h.ap_pop_state();
                    return;
                }
                if self.ai_goto_destination(h, &d, x1) {
                    h.ap_pop_state();
                }
            }
            53 => {
                h.ap_set_dispatch_state(5);
                if self.rd(|s| s.dropping_active) == 0 {
                    self.put_dropping_active(1);
                    self.put_drop_timer(2.0);
                    self.put_drops_left(self.rd(|s| s.drops_left).wrapping_sub(1));
                } else if self.rd(|s| s.drop_timer) <= 0.0 {
                    self.put_dropping_active(0);
                    h.ap_pop_state();
                }
            }
            57 => {
                let mut d = h.ap_dest();
                let found = h.ap_find_fire(&self.rd(|s| s.pursue_target), &mut d);
                h.ap_set_dest(d);
                let left = self.rd(|s| s.drops_left);
                if left <= 0 {
                    h.ap_set_dispatch_state(4);
                    h.ap_push_state(50);
                    return;
                }
                if found {
                    h.ap_set_dispatch_state(3);
                } else {
                    h.ap_pop_state();
                    h.ap_set_dispatch_state(3);
                    h.ap_push_state(50);
                }
                h.ap_push_state(53);
                h.ap_push_state(51);
            }
            _ => {
                if behavior != 0 {
                    h.ap_pop_state();
                }
                let mut st = self.rd(|s| s.airplane_state);
                if st >= 2 {
                    h.ap_push_state(50);
                    return;
                }
                if st == 1 {
                    self.ai_stop_at(&h.ap_ori(), x1);
                    st = self.rd(|s| s.airplane_state);
                }
                if st != 0 {
                    return;
                }
                let home = self.rd(|s| s.home_position);
                if h.ap_same_lot(&h.ap_pos(), &home) {
                    return;
                }
                let op = h.ap_opacity();
                if op == 0.0 {
                    h.ap_set_pos(home);
                    let v = self.rd(|s| s.velocity);
                    let l2 = addss(mulss(v.z, v.z), addss(mulss(v.x, v.x), mulss(v.y, v.y)));
                    if l2 > 0.0 {
                        let k = divss(0.0, sqrtss(l2));
                        self.put_velocity(Vector3 { x: mulss(v.x, k), y: mulss(v.y, k), z: mulss(v.z, k) });
                    }
                    h.ap_set_opacity(1.0, with_tuning_params(|tp| tp.floats_120[5]));
                } else if op == 1.0 {
                    h.ap_set_opacity(0.0, with_tuning_params(|tp| tp.floats_120[5]));
                }
            }
        }
    }

    /// Does nothing outside the terrain (the terrain's point test). Looks for occupants in the bounding box, buildings (0x278128a0) first.
    /// With none, the box bottom is raised to the ground altitude + 6 (or to the top - 1 when that is above the top), and the aircraft manager's filter and then type 0xc772bf98 are tried.
    /// If still none, it returns without releasing the list. When driven, start sound 7 is played twice.
    /// The first occupant bounces the airplane (`collide_with_box`), and the list is released.
    pub fn detect_collisions<H: AirplaneCollisionHost + ?Sized>(&self, h: &H) {
        let p = h.ap_pos();
        if !h.ap_in_bounds(p.x, p.z) {
            return;
        }
        let (mut lo, mut hi) = ([0.0f32; 3], [0.0f32; 3]);
        h.ap_bounding_box(&mut lo, &mut hi);
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        h.ap_occupants_by_bbox(&mut list, &lo, &hi, DC_OCC_TYPE_BUILDING);
        if list.is_empty() {
            let a = addss(h.ap_altitude(&h.ap_pos()), K_DC_CLEARANCE);
            if a > lo[1] {
                lo[1] = a;
                if a > hi[1] {
                    lo[1] = addss(hi[1], K_DC_MINUS_ONE);
                }
            }
            h.ap_occupants_by_bbox_aircraft(&mut list, &lo, &hi);
            if list.is_empty() {
                h.ap_occupants_by_bbox(&mut list, &lo, &hi, DC_OCC_TYPE_OTHER);
                if list.is_empty() {
                    return;
                }
            }
        }
        if h.ap_driven() {
            h.ap_aems_start(7);
            h.ap_aems_start(7);
        }
        // Zero vector in the position; the bounding box query fills both corners.
        let occ = list[0].clone();
        let mut op = [0.0f32; 3];
        occ.get_position(&mut op);
        let (mut omin, mut omax) = ([0.0f32; 3], [0.0f32; 3]);
        occ.get_bounding_box(&mut omin, &mut omax);
        drop(occ);
        self.collide_with_box(h, &op, &omin, &omax);
        h.ap_release_occupant_list(&mut list);
    }

    /// The bounce in `collide_with_box`: the ray from the occupant's position `op` through the airplane (* 100), clipped to the box (no -y face).
    /// The face nearest the hit point gives the normal n (ties keep the first of -x, +x, +y, -z, +z).
    /// Top face: the hit y lifts the airplane when farther from the occupant, and a falling vertical velocity is reflected.
    /// Side faces: the hit x/z pushes it out the same way, `velocity` gets n * 2 * max(-(v . n), 0.1) with vy kept <= 0,
    /// the orientation is set to v normalized, and the heading is set to the signed angle (2 acos w) of the rotation from kModelFacing to v's flat part.
    fn collide_with_box<H: AirplaneHost + ?Sized>(&self, h: &H, op: &[f32; 3], omin: &[f32; 3], omax: &[f32; 3]) {
        let (ox, oy, oz) = (op[0], op[1], op[2]);
        let p = h.ap_pos();
        let (dx, dy, dz) = (subss(p.x, ox), subss(p.y, oy), subss(p.z, oz));
        let (mut vx, mut vy, mut vz) = (mulss(dx, K_DC_RAY), mulss(dy, K_DC_RAY), mulss(K_DC_RAY, dz));
        let scale = |t: f32, vx: &mut f32, vy: &mut f32, vz: &mut f32| {
            *vx = mulss(*vx, t);
            *vy = mulss(*vy, t);
            *vz = mulss(*vz, t);
        };
        if vx > 0.0 && addss(ox, vx) > omax[0] {
            scale(divss(subss(omax[0], ox), vx), &mut vx, &mut vy, &mut vz);
        }
        if 0.0 > vx && omin[0] > addss(ox, vx) {
            scale(divss(subss(omin[0], ox), vx), &mut vx, &mut vy, &mut vz);
        }
        if vy > 0.0 && addss(oy, vy) > omax[1] {
            scale(divss(subss(omax[1], oy), vy), &mut vx, &mut vy, &mut vz);
        }
        if vz > 0.0 && addss(oz, vz) > omax[2] {
            scale(divss(subss(omax[2], oz), vz), &mut vx, &mut vy, &mut vz);
        }
        if 0.0 > vz && omin[2] > addss(oz, vz) {
            scale(divss(subss(omin[2], oz), vz), &mut vx, &mut vy, &mut vz);
        }
        // The nearest face. The 'no face' normal is the zero vector (0.0).
        let hx = addss(vx, ox);
        let d0 = subss(hx, omin[0]).abs();
        let mut nx: f32 = if f32::MAX > d0 { -1.0 } else { 0.0 };
        let mut best = minss(d0, f32::MAX);
        let d1 = subss(hx, omax[0]).abs();
        if best > d1 {
            nx = 1.0;
        }
        let hy = addss(vy, oy);
        let hz = addss(vz, oz);
        best = minss(d1, best);
        let (mut ny, mut nz) = (0.0f32, 0.0f32);
        let d2 = subss(hy, omax[1]).abs();
        if best > d2 {
            (nx, ny, nz, best) = (0.0, 1.0, 0.0, d2);
        }
        let d3 = subss(hz, omin[2]).abs();
        if best > d3 {
            (nx, ny, nz, best) = (0.0, 0.0, -1.0, d3);
        }
        let d4 = subss(hz, omax[2]).abs();
        if best > d4 {
            (nx, ny, nz) = (0.0, 0.0, 1.0);
        }
        let v = self.rd(|s| s.velocity);
        if ny != 0.0 {
            if subss(hy, oy).abs() > dy.abs() {
                let mut q = h.ap_pos();
                q.y = hy;
                h.ap_set_pos(q);
            }
            if 0.0 > v.y {
                self.put_velocity(Vector3 { y: -v.y, ..v });
            }
            return;
        }
        let mut imp = subss(subss(-mulss(v.y, ny), mulss(v.x, nx)), mulss(v.z, nz));
        if subss(hx, ox).abs() > dx.abs() {
            let mut q = h.ap_pos();
            q.x = hx;
            h.ap_set_pos(q);
        }
        imp = maxss(imp, K_0_1);
        if subss(hz, oz).abs() > dz.abs() {
            let mut q = h.ap_pos();
            q.z = hz;
            h.ap_set_pos(q);
        }
        let imp2 = addss(imp, imp);
        let (mut fx, mut fy, mut fz) =
            (addss(v.x, mulss(nx, imp2)), addss(v.y, mulss(ny, imp2)), addss(v.z, mulss(nz, imp2)));
        if fy > 0.0 {
            fy = 0.0;
        }
        self.put_velocity(Vector3 { x: fx, y: fy, z: fz });
        // The orientation is set to v, then normalized when longer than 0.0001 (k_one / length).
        let len = sqrtss(addss(mulss(fz, fz), addss(mulss(fy, fy), mulss(fx, fx))));
        if len > K_EPS {
            let k = divss(K_ONE, len);
            (fx, fy, fz) = (mulss(fx, k), mulss(fy, k), mulss(fz, k));
        }
        h.ap_set_ori(Vector3 { x: fx, y: fy, z: fz });
        // The flat part of the direction (y = 0), normalized the same way.
        let flat = sqrtss(addss(mulss(fz, fz), addss(mulss(fx, fx), 0.0)));
        if flat > K_EPS {
            let k = divss(K_ONE, flat);
            (fx, fy, fz) = (mulss(fx, k), mulss(0.0, k), mulss(fz, k));
        } else {
            fy = 0.0;
        }
        // The rotation from kModelFacing to (fx, fy, fz): w and the axis' y.
        let f = K_MODEL_FACING;
        let dot = addss(mulss(f.z, fz), addss(mulss(fy, f.y), mulss(f.x, fx)));
        let (w, ay) = if dot >= K_DC_PARALLEL {
            (1.0, 0.0)
        } else if K_DC_ANTIPARALLEL >= dot {
            // Opposite: an axis perpendicular to the facing, angle pi.
            let fxy = addss(mulss(f.y, f.y), mulss(f.x, f.x));
            let small = K_DC_TINY > fxy;
            let a4 = if small { f.x } else { -f.y };
            let a7 = if small { 0.0 } else { f.x };
            let a2 = if fxy < K_DC_TINY { -f.z } else { 0.0 };
            let l = sqrtss(addss(mulss(a4, a4), addss(mulss(a7, a7), mulss(a2, a2))));
            (0.0, mulss(divss(K_ONE, l), a7))
        } else {
            let cx = subss(mulss(f.y, fz), mulss(fy, f.z));
            let cy = subss(mulss(f.z, fx), mulss(fz, f.x));
            let cz = subss(mulss(fy, f.x), mulss(f.y, fx));
            let l = sqrtss(addss(mulss(cz, cz), addss(mulss(cy, cy), mulss(cx, cx))));
            let ny = mulss(divss(K_ONE, l), cy);
            let s = sqrtss(mulss(subss(1.0, dot), 0.5));
            (sqrtss(mulss(addss(dot, 1.0), 0.5)), mulss(s, ny))
        };
        let s = sqrtss(subss(1.0, mulss(w, w)));
        let a = acosf(w);
        let ang = addss(a, a);
        let abs_s = if s < 0.0 { -s } else { s };
        let inv = if abs_s < K_EPS { 1.0 } else { divss(1.0, s) };
        let t = mulss(inv, ay);
        self.put_heading(if t < 0.0 { ang } else { -ang });
    }
}

/// Occupant type filter used by `detect_collisions` for the bounding-box query.
const DC_OCC_TYPE_BUILDING: u32 = 0x2781_28a0;
const DC_OCC_TYPE_OTHER: u32 = 0xc772_bf98;
/// Clearance over the ground for collision detection (6.0).
const K_DC_CLEARANCE: f32 = 6.0;
const K_DC_MINUS_ONE: f32 = -1.0;
/// Length of the ray cast from the occupant (100.0).
const K_DC_RAY: f32 = 100.0;
/// Rotation limits: 0.9999 and -0.9999, plus 1e-8 as a small threshold.
const K_DC_PARALLEL: f32 = f32::from_bits(0x3f7f_f972);
const K_DC_ANTIPARALLEL: f32 = f32::from_bits(0xbf7f_f972);
const K_DC_TINY: f32 = f32::from_bits(0x322b_cc76);

/// Calls to `DetectCollisions` made from outside the airplane's own members.
pub trait AirplaneCollisionHost: AirplaneHost {
    fn ap_in_bounds(&self, x: f32, z: f32) -> bool;
    /// Gets the bounding box from the automaton base's implementation.
    fn ap_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]);
    fn ap_occupants_by_bbox(&self, l: &mut Vec<Rc<dyn OccupantInterface>>, lo: &[f32; 3], hi: &[f32; 3], ty: u32);
    /// Collects occupants in the box with the aircraft manager's filter, and no group mask
    /// (0xffffffff).
    fn ap_occupants_by_bbox_aircraft(&self, l: &mut Vec<Rc<dyn OccupantInterface>>, lo: &[f32; 3], hi: &[f32; 3]);
    fn ap_release_occupant_list(&self, l: &mut Vec<Rc<dyn OccupantInterface>>);
}

impl AirplaneCollisionHost for dyn AirplaneClass + '_ {
    fn ap_in_bounds(&self, x: f32, z: f32) -> bool {
        ctx().terrain().location_is_in_bounds(x, z)
    }
    fn ap_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        self.automaton().get_bounding_box(lo, hi);
    }
    fn ap_occupants_by_bbox(&self, l: &mut Vec<Rc<dyn OccupantInterface>>, lo: &[f32; 3], hi: &[f32; 3], ty: u32) {
        ctx().occupant_manager().get_occupants_by_b_box(l, Some(lo), Some(hi), ty, 0xffff_ffff);
    }
    fn ap_occupants_by_bbox_aircraft(&self, l: &mut Vec<Rc<dyn OccupantInterface>>, lo: &[f32; 3], hi: &[f32; 3]) {
        let m = ctx().city().get_aircraft_manager().expect("GetAircraftManager: the original reads +0xb38 of it");
        let am = aircraft_manager_of(&m).expect("cSC4AircraftManager behind GetAircraftManager");
        let f = am.building_prop_filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        ctx().occupant_manager().get_occupants_by_b_box_filter(l, Some(lo), Some(hi), f.as_ref(), 0xffff_ffff);
    }
    fn ap_release_occupant_list(&self, l: &mut Vec<Rc<dyn OccupantInterface>>) {
        ctx().occupant_manager().release_occupant_list(l);
    }
}

// ---------------------------------------------------------------------------------------------
// R-O3-03d: the call number, the dispatch state, GetCLSID, the destructor, HandleExitState and
// HandlePlayerDriveCommand; the calls outside the airplane go through [`AirplaneHost2`] (the real
// object is `dyn AirplaneClass`, a double in tests). The physics and the player drive are
// below (R-O3-03d redo).
// ---------------------------------------------------------------------------------------------

/// The airplane's class id: 0xcbeb4f62 (-873771166).
pub const CLSID_AIRPLANE: u32 = 0xcbeb_4f62;

/// The calls of the R-O3-03d bodies outside the airplane's own members.
pub trait AirplaneHost2 {
    fn ap_send_callback(&self, event: u32, payload: u32);
    fn ap_is_occupant_group(&self, group: u32) -> bool;
    /// Direct call to the aircraft base's exit-state handler.
    fn ap_aircraft_handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool;
    /// Direct call that loads the drive parameters.
    fn ap_load_drive_parameters(&self);
    /// Direct call to the automaton base's handler for a player drive command (command, pressed).
    fn ap_automaton_handle_player_drive_command(&self, cmd: u32, pressed: bool) -> bool;
    /// Creates the named visual effect, or returns None when the effects manager cannot create it.
    fn ap_create_visual_effect(&self, name: &str) -> Option<Rc<dyn VisualEffectInterface>>;
}

impl AirplaneHost2 for dyn AirplaneClass + '_ {
    fn ap_send_callback(&self, event: u32, payload: u32) {
        self.send_callback_msg(event, payload);
    }
    fn ap_is_occupant_group(&self, group: u32) -> bool {
        self.as_occupant().expect("AsOccupant").is_occupant_group(group)
    }
    fn ap_aircraft_handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        self.aircraft().handle_exit_state(self.as_class(), s)
    }
    fn ap_load_drive_parameters(&self) {
        self.airplane().load_drive_parameters(self.as_class());
    }
    fn ap_automaton_handle_player_drive_command(&self, cmd: u32, pressed: bool) -> bool {
        Automaton::handle_player_drive_command(self.as_class(), Automaton_ePlayerDriveCommand(cmd as _), pressed)
    }
    fn ap_create_visual_effect(&self, name: &str) -> Option<Rc<dyn VisualEffectInterface>> {
        let mut out = None;
        ctx().effects_manager().create_visual_effect_by_name(name, &mut out);
        out
    }
}

impl Airplane {
    /// Returns the call number, stored as 2 bytes and zero-extended.
    pub fn get_call_number(&self) -> u16 {
        self.rd(|s| s.call_number)
    }

    /// Stores the call number as 2 bytes.
    pub fn set_call_number(&self, n: u16) {
        self.put_call_number(n);
    }

    /// Returns the dispatch state, stored as 4 bytes.
    pub fn get_dispatch_state(&self) -> u32 {
        self.rd(|s| s.dispatch_state).cast_unsigned()
    }

    /// Returns [`CLSID_AIRPLANE`].
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_AIRPLANE
    }

    /// Sets the dispatch state. Does nothing when the value is unchanged. Otherwise stores it and sends callback message 7 with the new state to the host.
    pub fn set_dispatch_state<H: AirplaneHost2 + ?Sized>(&self, h: &H, s: u32) {
        if self.rd(|s| s.dispatch_state).cast_unsigned() == s {
            return;
        }
        self.put_dispatch_state(s.cast_signed());
        h.ap_send_callback(7, s);
    }

    /// Runs the aircraft base's exit handling first. When leaving the player drive state (16), reloads the drive parameters and resets three drive fields to zero. Always clears the active flag, which is set while skywriting or dropping. Returns the base's result.
    pub fn handle_exit_state<H: AirplaneHost2 + ?Sized>(&self, h: &H, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        let base_result = h.ap_aircraft_handle_exit_state(s);
        if let Some(st) = s
            && st.borrow().base().qword_8.trunc::<u32>() == 16
        {
            h.ap_load_drive_parameters();
            self.put_take_off_state(0);
            self.put_turn_state(0);
            self.put_approach_corner(0);
        }
        self.put_dropping_active(0);
        base_result
    }

    /// Runs the automaton base's handling first; only a press goes on.
    /// Command 7: for the skywriter occupant group (0x4311) the active flag toggles. For the water bomber group (0x4303) the flag is set. Unless it was already active, one drop is made (the drop count decreases while above zero), the flag is set, and a 2.0 timer starts.
    /// Command 9, skywriter only: the current skywriting effect is stopped and released, the text index advances (wrapping to 0 after 5), and a new effect is created from the name table at that index. When it exists and the flag is set, it starts.
    /// Returns true.
    pub fn handle_player_drive_command<H: AirplaneHost2 + ?Sized>(&self, h: &H, cmd: u32, pressed: bool) -> bool {
        let mut handled = h.ap_automaton_handle_player_drive_command(cmd, pressed);
        if !pressed {
            return handled;
        }
        if cmd == 7 {
            if h.ap_is_occupant_group(0x4311) {
                self.put_dropping_active(self.rd(|s| s.dropping_active) ^ 1);
                handled = true;
            }
            if !h.ap_is_occupant_group(0x4303) {
                return handled;
            }
            handled = true;
            if self.rd(|s| s.dropping_active) != 0 {
                return handled;
            }
            if self.rd(|s| s.drops_left) > 0 {
                self.put_drops_left(self.rd(|s| s.drops_left) - 1);
            }
            self.put_dropping_active(1);
            self.put_drop_timer(f32::from_bits(0x4000_0000));
            return handled;
        }
        if cmd != 9 || !h.ap_is_occupant_group(0x4311) {
            return handled;
        }
        let old = self.drop_effect.borrow().clone();
        if let Some(e) = old {
            e.stop(VisualEffectTransitionType(0));
            let released = self.drop_effect.borrow_mut().take();
            drop(released);
        }
        let index = self.rd(|s| s.skywriting_index);
        let next_index = if index > 4 { 0 } else { index + 1 };
        self.put_skywriting_index(next_index);
        let name = K_SKYWRITING_EFFECT_NAME[next_index.wrap::<usize>()];
        let released = self.drop_effect.borrow_mut().take();
        drop(released);
        *self.drop_effect.borrow_mut() = h.ap_create_visual_effect(name);
        let cur = self.drop_effect.borrow().clone();
        if let Some(e) = cur
            && self.rd(|s| s.dropping_active) != 0
        {
            e.start(VisualEffectTransitionType(0));
        }
        true
    }
}

// UpdatePhysics, DoAnimationTick, DoPlayerDriveTick, TranslatePlayerDriveCommands, UpdateEffects
// and HandleEnterState,
// read from the machine code (the float order is the machine code's, not the original's).
// The calls outside the airplane go through [`AirplaneHost3`]; the player drive state through
// [`HeliPlayerDrive`].
// Its fields are not yet in automata.rs's tAutomataStatePlayerDrive: the real state reaches them as
// todo!.

use crate::helicopter::HeliPlayerDrive;
use framework::cast::*;

/// Clearance above the ground used in physics: 30.0 when under player drive, 10.0 otherwise.
const K_PHYS_CLEARANCE: [f32; 2] = [30.0, 10.0];
/// Trapezoid step factor, 0.5.
const K_PHYS_HALF: f32 = 0.5;
/// pi/8: the steepest glide angle that may touch down.
const K_PHYS_STEEP: f32 = f32::from_bits(0x3ec9_0fdb);
/// 0.001 converts ms to s. 0.2 is the longest physics step.
const K_TICK_MS: f32 = f32::from_bits(0x3a83_126f);
const K_TICK_MAX: f32 = f32::from_bits(0x3e4c_cccd);
/// Player drive command constants: 0.01 snap, 3.0 counter-steer, -0.2 flaps decay, 100.0 and 0.04.
const K_TPD_SNAP: f32 = f32::from_bits(0x3c23_d70a);
const K_TPD_COUNTER: f32 = 3.0;
const K_TPD_FLAPS_DECAY: f32 = f32::from_bits(0xbe4c_cccd);
const K_TPD_ROLL_SCALE: f32 = 100.0;
const K_TPD_THROTTLE_SPEED: f32 = f32::from_bits(0x3d23_d70a);
/// Shells per volley: 15. Firing delay: 2000.0 milliseconds.
const AP_SI_NUMBER_SHELLS: u32 = 15;
const AP_SF_FIRING_MILLISECOND_DELAY: f32 = f32::from_bits(0x44fa_0000);

/// Absolute value by clearing the sign bit (mask 0x7fffffff).
fn abs_bits(v: f32) -> f32 {
    f32::from_bits(v.to_bits() & 0x7fff_ffff)
}

/// `cmpltss 0.01` + `andnps`: 0 when |v| < 0.01 (a NaN passes).
fn snap(v: f32) -> f32 {
    if abs_bits(v) < K_TPD_SNAP { 0.0 } else { v }
}

/// `minss hi` + `cmpltss lo` + blend: v < lo ? lo : (hi < v ? hi : v) (a NaN passes).
fn clamp_lh(v: f32, lo: f32, hi: f32) -> f32 {
    let m = if hi < v { hi } else { v };
    if v < lo { lo } else { m }
}

/// Builds a transform with identity rotation, zero translation, a 1.0 field set, and the two given flag bytes.
fn ap_transform(generation: u8, flags: u8) -> Transform {
    let mut t = Transform { generation, flags, ..Default::default() };
    t.rot.rows[0] = Vector3 { x: 1.0, y: 0.0, z: 0.0 };
    t.rot.rows[1] = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
    t.rot.rows[2] = Vector3 { x: 0.0, y: 0.0, z: 1.0 };
    t.trans_scale = [0.0, 0.0, 0.0, 1.0];
    t
}

/// Calls to the translate-player-drive-commands bodies made from outside the airplane's own members.
/// The four direct calls are kept in a separate trait so tests can satisfy them without a full [`AirplaneHost3`] (every `AirplaneHost3` implements it).
pub trait AirplaneTpdHost {
    /// The automaton base's translate-player-drive-commands.
    fn tpd_base_translate_player_drive_commands(&self, s: &mut dyn HeliPlayerDrive, dt: f32) -> bool;
    /// Updates the registered effects model.
    fn tpd_reg_effects_update(&self);
    /// Starts the named effect on the registered effects model, with the defaults 0 and false.
    fn tpd_start_named_effects(&self, name: &str) -> bool;
    /// Sets the desired value (x, d) on the speed tween.
    fn tpd_speed_set_desired(&self, x: f32, d: f32);
}

impl<H: AirplaneHost3 + ?Sized> AirplaneTpdHost for H {
    fn tpd_base_translate_player_drive_commands(&self, s: &mut dyn HeliPlayerDrive, dt: f32) -> bool {
        AirplaneHost3::ap_base_translate_player_drive_commands(self, s, dt)
    }
    fn tpd_reg_effects_update(&self) {
        AirplaneHost3::ap_reg_effects_update(self);
    }
    fn tpd_start_named_effects(&self, name: &str) -> bool {
        AirplaneHost3::ap_start_named_effects(self, name)
    }
    fn tpd_speed_set_desired(&self, x: f32, d: f32) {
        AirplaneHost3::ap_speed_set_desired(self, x, d);
    }
}

pub trait AirplaneHost3: AirplaneCollisionHost + AirplaneHost2 {
    /// Gets the aircraft manager from the city (fetched once), then fetches the runway list for `pos`. If that list is empty, it fetches the list for `next` into the same vector.
    /// Returns true when the vector is non-empty.
    fn ap_on_runway(&self, pos: &Vector3, next: &Vector3) -> bool;
    /// Whether a lot exists at the position (the lot manager's `GetLotByPosition` is not null).
    fn ap_lot_at(&self, p: &Vector3) -> bool;
    /// Converts (x, z) to a city cell, then checks whether that cell has water.
    fn ap_cell_has_water(&self, x: f32, z: f32) -> bool;
    fn ap_set_transform(&self, t: &Transform);
    fn ap_disaster_ongoing(&self) -> bool;
    /// Slots 90, 110, 116, 84, 85, 114, 111, 107, 135 of `DoAnimationTick`.
    fn ap_update_opacity(&self, dt: f32);
    fn ap_update_animation(&self, dt: f32);
    fn ap_do_state_tick(&self, dt: f32);
    fn ap_enable_active_sound(&self, on: bool);
    fn ap_update_active_sound(&self, dt: f32);
    fn ap_update_lighting(&self);
    fn ap_update_effects(&self);
    fn ap_finish_move(&self, moved: bool, turned: bool);
    fn ap_update_ghost_model(&self);
    /// Direct call to the automaton base's player drive tick.
    fn ap_automaton_do_player_drive_tick(&self, dt: f32) -> bool;
    fn ap_set_actual_speed(&self, v: f32);
    /// If the state is present, converts (x, z) to an occupant manager cell and stores it in the
    /// state's cell fields.
    fn ap_occupant_manager_cell(&self, x: f32, z: f32);
    /// Direct call to the automaton base's translate-player-drive-commands.
    fn ap_base_translate_player_drive_commands(&self, s: &mut dyn HeliPlayerDrive, dt: f32) -> bool;
    /// Updates the registered effects model, then starts the named effect on it with 0 and false.
    fn ap_reg_effects_update(&self);
    fn ap_start_named_effects(&self, name: &str) -> bool;
    /// Sets the desired speed tween value (x, d).
    fn ap_speed_set_desired(&self, x: f32, d: f32);
    /// Reads the current view level, whether the simulator is paused or emergency paused,
    /// and whether state 16 exists.
    fn ap_view_level(&self) -> i32;
    fn ap_is_paused(&self) -> bool;
    fn ap_is_emergency_paused(&self) -> bool;
    fn ap_find_state_16(&self) -> bool;
    /// Direct call to the automaton base's effect update.
    fn ap_base_update_effects(&self) -> bool;
    /// Direct calls to the aircraft base's enter-state handler and to loading the player drive parameters. The state is treated as a player drive state.
    fn ap_aircraft_handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>);
    fn ap_load_player_drive_parameters(&self);
    fn ap_with_player_drive(&self, s: &Rc<RefCell<tAutomataState>>, f: &mut dyn FnMut(&mut dyn HeliPlayerDrive));
}

impl AirplaneHost3 for dyn AirplaneClass + '_ {
    fn ap_on_runway(&self, pos: &Vector3, next: &Vector3) -> bool {
        let m = ctx().city().get_aircraft_manager().expect("GetAircraftManager: the original crashes");
        let am = aircraft_manager_of(&m).expect("cSC4AircraftManager behind GetAircraftManager");
        let mut l = Vec::new();
        am.get_runway_list(pos, &mut l);
        if !l.is_empty() {
            return true;
        }
        am.get_runway_list(next, &mut l);
        !l.is_empty()
    }
    fn ap_lot_at(&self, p: &Vector3) -> bool {
        ctx().lot_manager().get_lot_by_position(p).is_some()
    }
    fn ap_cell_has_water(&self, x: f32, z: f32) -> bool {
        let (mut cx, mut cz) = (0i32, 0i32);
        ctx().city().position_to_cell(x, z, &mut cx, &mut cz);
        ctx().terrain().cell_has_water(cx.cast_unsigned(), cz.cast_unsigned())
    }
    fn ap_set_transform(&self, t: &Transform) {
        self.set_transform(t);
    }
    fn ap_disaster_ongoing(&self) -> bool {
        ctx().disaster_layer().is_a_disaster_ongoing()
    }
    fn ap_update_opacity(&self, dt: f32) {
        self.update_opacity(dt);
    }
    fn ap_update_animation(&self, dt: f32) {
        self.update_animation(dt);
    }
    fn ap_do_state_tick(&self, dt: f32) {
        self.do_state_tick(dt);
    }
    fn ap_enable_active_sound(&self, on: bool) {
        self.enable_active_sound(on);
    }
    fn ap_update_active_sound(&self, dt: f32) {
        self.update_active_sound(dt);
    }
    fn ap_update_lighting(&self) {
        self.update_lighting();
    }
    fn ap_update_effects(&self) {
        AutomatonClass::update_effects(self);
    }
    fn ap_finish_move(&self, moved: bool, turned: bool) {
        self.finish_move(moved, turned);
    }
    /// Dispatched virtually. The automaton base provides the ghost model update, with no override.
    fn ap_update_ghost_model(&self) {
        AutomatonClass::update_ghost_model(self);
    }
    fn ap_automaton_do_player_drive_tick(&self, dt: f32) -> bool {
        self.automaton().do_player_drive_tick(self.as_class(), dt)
    }
    fn ap_set_actual_speed(&self, v: f32) {
        self.automaton().put_actual_speed(v);
    }
    fn ap_occupant_manager_cell(&self, x: f32, z: f32) {
        let Some(s) = AutomatonInterface::get_state(self) else { return };
        let om = ctx().occupant_manager();
        self.ap_with_player_drive(&s, &mut |d| {
            let (mut cx, mut cz) = (d.u32_at(0x298).cast_signed(), d.u32_at(0x29c).cast_signed());
            om.position_to_occupant_manager_cell(x, z, &mut cx, &mut cz);
            d.set_u32_at(0x298, cx.cast_unsigned());
            d.set_u32_at(0x29c, cz.cast_unsigned());
        });
    }
    fn ap_base_translate_player_drive_commands(&self, s: &mut dyn HeliPlayerDrive, dt: f32) -> bool {
        Automaton::translate_player_drive_commands(s.commands(), dt)
    }
    fn ap_reg_effects_update(&self) {
        self.automaton().reg_effects.borrow_mut().update();
    }
    fn ap_start_named_effects(&self, name: &str) -> bool {
        self.automaton().reg_effects.borrow_mut().start_named_effects(
            &EngineString::from_str(name),
            VisualEffectTransitionType(0),
            false,
        )
    }
    fn ap_speed_set_desired(&self, x: f32, d: f32) {
        let a = self.automaton();
        let mut t = a.rd(|s| s.speed_tween);
        crate::automata::tween_set_desired(&mut t, x, d);
        a.put_speed_tween(t);
    }
    fn ap_view_level(&self) -> i32 {
        // Reads the current view level without a null test, as UpdateEffects does.
        crate::helicopter::view3d().expect("SL::spView3D").get_current_view_level()
    }
    fn ap_is_paused(&self) -> bool {
        ctx().simulator().is_paused()
    }
    fn ap_is_emergency_paused(&self) -> bool {
        ctx().simulator().is_emergency_paused()
    }
    fn ap_find_state_16(&self) -> bool {
        AutomatonInterface::find_state(self, 16).is_some()
    }
    fn ap_base_update_effects(&self) -> bool {
        self.automaton().update_effects()
    }
    fn ap_aircraft_handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        self.aircraft().handle_enter_state(self.as_class(), s);
    }
    fn ap_load_player_drive_parameters(&self) {
        self.airplane().load_player_drive_parameters(self.as_class());
    }
    fn ap_with_player_drive(&self, s: &Rc<RefCell<tAutomataState>>, f: &mut dyn FnMut(&mut dyn HeliPlayerDrive)) {
        let mut b = s.borrow_mut();
        f(b.as_state_mut::<crate::automata::AutomataStatePlayerDrive>().expect("tAutomataStatePlayerDrive"));
    }
}

impl Airplane {
    /// Velocity is first capped at the maximum speed (zero if under 0.0001). Then one trapezoid step is taken using the forces divided by mass. Inside the terrain bounds, the runways at the position (or at position plus new velocity) decide `on_runway`.
    /// On the ground (state 0 without throttle or yaw, or state <= 1), the new point sits on the ground. It is refused (the point stays at the old position and velocity is zeroed) if it is on a lot off the runway, out of bounds, over water, or on a glide steeper than pi/8. Otherwise it lifts off (state 2) when climbing above the minimum speed. Below that speed, the pitch is set to the glide angle and vertical velocity is zeroed.
    /// Flying, under the clearance (30 when driven, 10 otherwise, measured above the ground altitude), state 3 holds the floor. Touching the ground lands (state 1) unless the cell has water.
    /// Then collisions are detected, the position is clipped to the world, and orientation is updated. On the ground, velocity is projected onto the nose, and a still state 1 becomes 0. Finally the transform is set with the position.
    pub fn update_physics<H: AirplaneHost3 + ?Sized>(&self, h: &H, dt: f32) {
        let v = self.rd(|s| s.velocity);
        let len2 = addss(mulss(v.z, v.z), addss(mulss(v.x, v.x), mulss(v.y, v.y)));
        let len = sqrtss(len2);
        let cap = if K_EPS > len {
            if len2 > 0.0 { Some(0.0) } else { None }
        } else if len2 > 0.0 && len > self.rd(|s| s.max_speed) {
            Some(self.rd(|s| s.max_speed))
        } else {
            None
        };
        if let Some(n) = cap {
            let k = divss(n, len);
            self.put_velocity(Vector3 { x: mulss(v.x, k), y: mulss(v.y, k), z: mulss(v.z, k) });
        }
        let orig_len = len;
        let f = self.calculate_forces(&self.rd(|s| s.velocity), &h.ap_ori(), &self.rd(|s| s.controls));
        let km = divss(K_ONE, self.rd(|s| s.mass));
        let v = self.rd(|s| s.velocity);
        let nvx = addss(v.x, mulss(dt, mulss(f.x, km)));
        let nvy = addss(mulss(mulss(km, f.y), dt), v.y);
        let nvz = addss(v.z, mulss(dt, mulss(f.z, km)));
        let hs = mulss(K_PHYS_HALF, dt);
        let pos = h.ap_pos();
        let mut p = Vector3 {
            x: addss(mulss(addss(v.x, nvx), hs), pos.x),
            y: addss(mulss(addss(v.y, nvy), hs), pos.y),
            z: addss(mulss(addss(v.z, nvz), hs), pos.z),
        };
        let in_bounds = h.ap_in_bounds(p.x, p.z);
        let alt = h.ap_altitude(&p);
        let not_driven = !h.ap_driven();
        let mut on_runway = false;
        if in_bounds {
            let next = Vector3 { x: addss(pos.x, nvx), y: addss(pos.y, nvy), z: addss(pos.z, nvz) };
            on_runway = h.ap_on_runway(&pos, &next);
        }
        let (mut ox, mut oy, mut oz) = (nvx, nvy, nvz);
        // `None` selects the ground branch. `Some(floor)` selects the flying one.
        let mut st = self.rd(|s| s.airplane_state);
        let mut flying: Option<f32> = None;
        let mut ground = false;
        let c = self.rd(|s| s.controls);
        if st == 0 && !(c.throttle > K_EPS) && !(abs_bits(c.yaw) > K_EPS) {
            ground = true;
        } else {
            if st == 0 {
                self.set_airplane_state(h, 1);
                st = self.rd(|s| s.airplane_state);
            }
            let m = addss(K_PHYS_CLEARANCE[usize::from(not_driven)], alt);
            if !on_runway && st == 3 {
                if m > p.y {
                    p.y = m;
                    if 0.0 > nvy {
                        oy = 0.0;
                    }
                    flying = Some(m);
                } else {
                    flying = Some(p.y);
                }
            } else if st == 2 && p.y > m {
                self.put_airplane_state(3);
                st = 3;
                flying = Some(p.y);
            } else if st <= 1 {
                ground = true;
            } else {
                flying = Some(p.y);
            }
        }
        if let Some(floor) = flying {
            if alt >= floor {
                p.y = alt;
                if in_bounds {
                    if !h.ap_cell_has_water(p.x, p.z) {
                        self.set_airplane_state(h, 1);
                    }
                } else if st != 3 {
                    self.put_airplane_state(3);
                }
            }
        } else if ground {
            p.y = alt;
            let on_lot = if on_runway { false } else { h.ap_lot_at(&p) };
            let water = if in_bounds { h.ap_cell_has_water(p.x, p.z) } else { false };
            let mut angle = 0.0f32;
            if !on_runway {
                let pos = h.ap_pos();
                let (dx, dy, dz) = (subss(p.x, pos.x), subss(p.y, pos.y), subss(p.z, pos.z));
                let l = sqrtss(addss(mulss(dz, dz), addss(mulss(dx, dx), mulss(dy, dy))));
                let (ux, uy, uz) = if K_0_1 > l {
                    let o = h.ap_ori();
                    (o.x, o.y, o.z)
                } else {
                    let k = divss(K_ONE, l);
                    (mulss(dx, k), mulss(dy, k), mulss(dz, k))
                };
                let fl = sqrtss(addss(mulss(uz, uz), addss(mulss(ux, ux), 0.0)));
                let (fx, fy, fz) = if fl > K_EPS {
                    let k = divss(K_ONE, fl);
                    (mulss(ux, k), mulss(0.0, k), mulss(uz, k))
                } else {
                    (ux, 0.0, uz)
                };
                let dot = addss(mulss(fz, uz), addss(mulss(ux, fx), mulss(fy, uy)));
                let a = acosf(clamp_lh(dot, -1.0, 1.0));
                angle = if uy < 0.0 { -a } else { a };
            }
            let steep = angle > K_PHYS_STEEP;
            if !on_lot && in_bounds && !water && !steep {
                let minv = self.rd(|s| s.min_speed);
                if nvy > 0.0 && orig_len > minv {
                    if self.rd(|s| s.airplane_state) != 2 {
                        self.put_airplane_state(2);
                    }
                } else if minv > orig_len {
                    self.put_pitch_angle(angle);
                    oy = 0.0;
                }
            } else {
                p = h.ap_pos();
                let s = addss(addss(mulss(nvx, nvx), mulss(nvy, nvy)), mulss(nvz, nvz));
                if s > 0.0 {
                    let k = divss(0.0, sqrtss(s));
                    ox = mulss(nvx, k);
                    oy = mulss(k, nvy);
                    oz = mulss(k, nvz);
                }
            }
        }
        h.ap_set_pos(p);
        self.put_velocity(Vector3 { x: ox, y: oy, z: oz });
        self.detect_collisions(h);
        let mut q = h.ap_pos();
        h.ap_clip_to_world(&mut q);
        h.ap_set_pos(q);
        let mut t = ap_transform(0, 0);
        let mut ori = h.ap_ori();
        self.update_orientation(&self.rd(|s| s.velocity), &mut ori, &self.rd(|s| s.controls), &mut t, dt);
        h.ap_set_ori(ori);
        let st = self.rd(|s| s.airplane_state);
        if st <= 1 {
            let o = h.ap_ori();
            let v = self.rd(|s| s.velocity);
            let dot = addss(mulss(o.z, v.z), addss(mulss(v.y, o.y), mulss(v.x, o.x)));
            let n = Vector3 { x: mulss(o.x, dot), y: mulss(dot, o.y), z: mulss(dot, o.z) };
            self.put_velocity(n);
            let c = self.rd(|s| s.controls);
            if st == 1
                && K_EPS > abs_bits(c.throttle)
                && K_EPS > abs_bits(c.yaw)
                && K_0_1 > sqrtss(addss(mulss(n.z, n.z), addss(mulss(n.x, n.x), mulss(n.y, n.y))))
            {
                self.set_airplane_state(h, 0);
            }
        }
        let pos = h.ap_pos();
        t.trans_scale[0] = pos.x;
        t.trans_scale[1] = pos.y;
        t.trans_scale[2] = pos.z;
        t.flags |= 1;
        t.generation = t.generation.wrapping_add(1);
        h.ap_set_transform(&t);
    }

    /// Time step t = dt * 0.001, scaled by a tuning parameter during a disaster or by the sim speed modifier when not under player drive, and capped at 0.2. The behavior 53 timer runs down by t.
    /// Then, using the ms dt: `UpdateOpacity`, `UpdateAnimation`, `DoStateTick`, enable the active sound when throttle > 0 and state != 1, and `UpdateActiveSound`. Outside behavior 16: AI pursue goal (t), UpdatePhysics(t), `UpdateLighting`, `UpdateEffects`, and FinishMove(1, 1). A dropping water bomber stops once its timer runs out. Then `UpdateGhostModel`. Returns true.
    pub fn do_animation_tick<H: AirplaneHost3 + ?Sized>(&self, h: &H, _ticks: u32, dt: f32) -> bool {
        let mut t = mulss(K_TICK_MS, dt);
        if !h.ap_driven() {
            let m = if h.ap_disaster_ongoing() {
                crate::automata::with_tuning_params(|p| p.sim_speed_modifiers[2])
            } else {
                crate::automata::sim_speed_modifier()
            };
            t = mulss(t, m);
        }
        let t = if K_TICK_MAX < t { K_TICK_MAX } else { t };
        let tm = self.rd(|s| s.drop_timer);
        if tm > 0.0 {
            self.put_drop_timer(subss(tm, t));
        }
        h.ap_update_opacity(dt);
        h.ap_update_animation(dt);
        h.ap_do_state_tick(dt);
        let on = if self.rd(|s| s.controls).throttle > 0.0 { self.rd(|s| s.airplane_state) != 1 } else { false };
        h.ap_enable_active_sound(on);
        h.ap_update_active_sound(dt);
        if h.ap_behavior() != 16 {
            self.ai_pursue_goal(h, t);
            self.update_physics(h, t);
            h.ap_update_lighting();
            h.ap_update_effects();
            h.ap_finish_move(true, true);
        }
        if self.rd(|s| s.dropping_active) != 0 && 0.0 >= self.rd(|s| s.drop_timer) && h.ap_is_occupant_group(0x4303) {
            self.put_dropping_active(0);
        }
        h.ap_update_ghost_model();
        true
    }

    /// With t = min(0.2, dt * 0.001): `UpdatePhysics`, `UpdateLighting`, `UpdateEffects`, and FinishMove(1, 1). The stored speed is the distance moved divided by dt. With a state, its occupant manager cell is updated from the position. Returns the base's result.
    pub fn do_player_drive_tick<H: AirplaneHost3 + ?Sized>(&self, h: &H, dt: f32) -> bool {
        let r = h.ap_automaton_do_player_drive_tick(dt);
        let t = mulss(K_TICK_MS, dt);
        let t = if K_TICK_MAX < t { K_TICK_MAX } else { t };
        let p0 = h.ap_pos();
        self.update_physics(h, t);
        h.ap_update_lighting();
        h.ap_update_effects();
        h.ap_finish_move(true, true);
        let p = h.ap_pos();
        let (dx, dy, dz) = (subss(p.x, p0.x), subss(p.y, p0.y), subss(p.z, p0.z));
        let d = sqrtss(addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx))));
        h.ap_set_actual_speed(divss(d, dt));
        h.ap_occupant_manager_cell(p.x, p.z);
        r
    }

    /// The base translation runs first. With the fire command pressed, the reg effects update runs, and a pending bomb starts 'jetbomb' (its counter is reset, the pending flag is cleared, and the bomb count increases).
    /// Then the controls are adjusted by the commands and t = dt * 0.001: throttle goes up or down at its rate, or decays on the ground. Roll and yaw change at their rates (three times against the current sign), or decay to 0 under 0.01. Pitch, flaps and trim follow the climb/dive commands, or decay. Everything is clamped: throttle from -1 or the flying cap, flaps to [0, 1], trim to [-max, max].
    /// The speed tween gets |v| * 0.001. The state's roll-scaled field gets roll * 100, throttle is set (when negative, at most |v| * 0.04 of it), one field gets roll times a rate constant, and another gets that constant. Returns true.
    pub fn translate_player_drive_commands<H: AirplaneTpdHost + ?Sized>(
        &self,
        h: &H,
        s: &mut dyn HeliPlayerDrive,
        dt: f32,
    ) -> bool {
        h.tpd_base_translate_player_drive_commands(s, dt);
        if s.f32_at(0xc4) >= 0.0 {
            h.tpd_reg_effects_update();
            if s.u8_at(0x22b) != 0 && h.tpd_start_named_effects("jetbomb") {
                s.set_u32_at(0x20c, 0);
                s.set_u8_at(0x22b, 0);
                s.set_u32_at(0x1a4, s.u32_at(0x1a4).wrapping_add(1));
            }
        }
        let x7 = mulss(dt, K_TICK_MS);
        let x2 = maxss(subss(K_ONE, x7), 0.0);
        let x3 = maxss(subss(K_ONE, addss(x7, x7)), 0.0);
        let mut c = self.rd(|s| s.controls);
        // Throttle control.
        if s.f32_at(0xa8) >= 0.0 {
            c.throttle = addss(mulss(self.rd(|s| s.throttle_rate), x7), c.throttle);
        } else if s.f32_at(0xac) >= 0.0 {
            c.throttle = subss(c.throttle, mulss(self.rd(|s| s.throttle_rate), x7));
        } else if self.rd(|s| s.airplane_state) <= 1 {
            c.throttle = mulss(c.throttle, x2);
        }
        // Roll and yaw.
        let rate = |r: f32, against: bool| if against { mulss(K_TPD_COUNTER, r) } else { r };
        let (r0, r1) = (self.rd(|s| s.roll_control_rate), self.rd(|s| s.yaw_control_rate));
        if s.f32_at(0xb0) >= 0.0 {
            c.roll = subss(c.roll, mulss(x7, rate(r0, 0.0 < c.roll)));
            c.yaw = subss(c.yaw, mulss(x7, rate(r1, 0.0 < c.yaw)));
        } else if s.f32_at(0xb4) >= 0.0 {
            c.roll = addss(mulss(x7, rate(r0, c.roll < 0.0)), c.roll);
            c.yaw = addss(mulss(x7, rate(r1, c.yaw < 0.0)), c.yaw);
        } else {
            c.roll = snap(mulss(c.roll, x3));
            c.yaw = snap(mulss(c.yaw, x3));
        }
        let st = self.rd(|s| s.airplane_state);
        if st <= 1 {
            c.roll = 0.0;
        }
        // Pitch in `controls`, flaps and trim.
        if s.f32_at(0xbc) >= 0.0 {
            c.pitch = addss(mulss(self.rd(|s| s.pitch_control_rate), x7), c.pitch);
            c.flaps = addss(mulss(self.rd(|s| s.flaps_rate), x7), c.flaps);
            c.pitch_trim = mulss(x3, c.pitch_trim);
        } else if s.f32_at(0xc0) >= 0.0 {
            if s.f32_at(0xac) >= 0.0 {
                let lim = self.rd(|s| s.descent_pitch);
                c.pitch = if lim > c.pitch { addss(c.pitch, mulss(self.rd(|s| s.pitch_down_rate), x7)) } else { lim };
                c.flaps = addss(mulss(self.rd(|s| s.flaps_down_rate), x7), c.flaps);
                if c.throttle > self.rd(|s| s.approach_throttle) {
                    c.throttle = subss(c.throttle, mulss(x7, self.rd(|s| s.throttle_rate)));
                }
            } else {
                c.pitch = subss(c.pitch, mulss(x7, self.rd(|s| s.pitch_down_rate)));
            }
            c.pitch_trim = mulss(x3, c.pitch_trim);
        } else {
            let k = maxss(addss(mulss(K_TPD_FLAPS_DECAY, x7), K_ONE), 0.0);
            c.flaps = snap(mulss(k, c.flaps));
            c.pitch = mulss(x2, c.pitch);
            if abs_bits(c.pitch) < K_TPD_SNAP {
                c.pitch = 0.0;
                let vy = self.rd(|s| s.velocity).y;
                if -1.0 > vy {
                    c.pitch_trim = addss(mulss(self.rd(|s| s.trim_rate), x7), c.pitch_trim);
                } else if vy > 1.0 {
                    c.pitch_trim = subss(c.pitch_trim, mulss(x7, self.rd(|s| s.trim_rate)));
                }
            }
        }
        c.pitch = clamp_lh(c.pitch, -1.0, 1.0);
        c.roll = clamp_lh(c.roll, -1.0, 1.0);
        c.yaw = clamp_lh(c.yaw, -1.0, 1.0);
        let lo = if st >= 2 { self.rd(|s| s.min_throttle_flying) } else { -1.0 };
        c.throttle = clamp_lh(c.throttle, lo, 1.0);
        c.flaps = clamp01(c.flaps);
        let tr = self.rd(|s| s.max_trim);
        c.pitch_trim = clamp_lh(c.pitch_trim, -tr, tr);
        self.put_controls(c);
        let v = self.rd(|s| s.velocity);
        let speed = sqrtss(addss(mulss(v.z, v.z), addss(mulss(v.y, v.y), mulss(v.x, v.x))));
        h.tpd_speed_set_desired(mulss(K_TICK_MS, speed), 0.0);
        s.set_f32_at(0x6c, mulss(c.roll, K_TPD_ROLL_SCALE));
        let thr = if c.throttle >= 0.0 {
            c.throttle
        } else {
            let a = -c.throttle;
            let b = mulss(speed, K_TPD_THROTTLE_SPEED);
            if a > b { b } else { a }
        };
        s.set_f32_at(0x3c, thr);
        s.set_f32_at(0x264, mulss(c.roll, self.rd(|s| s.max_roll)));
        s.set_f32_at(0x260, self.rd(|s| s.max_roll));
        true
    }

    /// Runs in view level 1 when the simulation is not paused by the user or an emergency pause. The engine effects swap between the moving and idle variants: moving when throttle or yaw exceeds 0.0001 or the speed exceeds 0.1. The shadow effect follows the ground under the plane while the plane is driven (state 16) and otherwise stops. The skywriting effect is cleared on the ground and otherwise runs with its companion effect. For group 0x4311 it also follows the plane's position. Then the base automaton's effect update runs, and its result is returned.
    pub fn update_effects<H: AirplaneHost3 + ?Sized>(&self, h: &H) -> bool {
        let level = h.ap_view_level();
        let user_paused = if h.ap_is_paused() { !h.ap_is_emergency_paused() } else { false };
        let e330 = self.engine_idle_effect.borrow().clone();
        let e338 = self.engine_running_effect.borrow().clone();
        if let (Some(idle), Some(run)) = (e330, e338) {
            let c = self.rd(|s| s.controls);
            let v = self.rd(|s| s.velocity);
            let moving = abs_bits(c.throttle) > K_EPS
                || abs_bits(c.yaw) > K_EPS
                || sqrtss(addss(mulss(v.z, v.z), addss(mulss(v.x, v.x), mulss(v.y, v.y)))) > K_0_1;
            if moving {
                if !run.is_started() {
                    run.start(VisualEffectTransitionType(0));
                    idle.stop(VisualEffectTransitionType(1));
                }
            } else if run.is_started() {
                run.stop(VisualEffectTransitionType(1));
                idle.start(VisualEffectTransitionType(0));
            }
        }
        let e340 = self.indicator_effect.borrow().clone();
        if let Some(sh) = e340 {
            if level == 1 && !user_paused && h.ap_find_state_16() {
                let pos = h.ap_pos();
                let alt = h.ap_altitude(&pos);
                let mut t = ap_transform(1, 1);
                t.trans_scale[0] = pos.x;
                t.trans_scale[1] = alt;
                t.trans_scale[2] = pos.z;
                sh.set_effect_transform(&t);
                if !sh.is_started() {
                    sh.start(VisualEffectTransitionType(0));
                }
            } else if sh.is_started() {
                sh.stop(VisualEffectTransitionType(0));
            }
        }
        let e348 = self.drop_effect.borrow().clone();
        if let Some(sw) = e348 {
            if self.rd(|s| s.airplane_state) <= 1 {
                self.put_dropping_active(0);
            }
            if level == 1 && !user_paused && self.rd(|s| s.dropping_active) != 0 {
                sw.start(VisualEffectTransitionType(0));
            } else {
                sw.stop(VisualEffectTransitionType(0));
            }
            if h.ap_is_occupant_group(0x4311) {
                let pos = h.ap_pos();
                let mut t = ap_transform(3, 1);
                t.trans_scale[0] = pos.x;
                t.trans_scale[1] = pos.y;
                t.trans_scale[2] = pos.z;
                sw.set_source_transform(&t);
            }
        }
        h.ap_base_update_effects()
    }

    /// Delegates to the base aircraft enter-state handler first. Entering the player drive state (16) loads the player drive parameters, sets two state values to 0 and 1.0, sets the shell count from the configured number of shells, resets one counter to 0, and sets the firing delay from the configured firing delay. When not entering from ground state 0, it also starts sound 8 through the AEMS. For any other state it clears several timers and fields to 0 and, for state 57, sets the destination to the state's destination. It always clears one flag to 0. This handler returns nothing, so the aircraft handler's boolean result is not passed back. The null-state check is never reached, because the aircraft handler dereferences the state first.
    pub fn handle_enter_state<H: AirplaneHost3 + ?Sized>(&self, h: &H, s: &Rc<RefCell<tAutomataState>>) {
        h.ap_aircraft_handle_enter_state(s);
        let id = s.borrow().base().qword_8.trunc::<u32>();
        if id == 16 {
            h.ap_load_player_drive_parameters();
            h.ap_with_player_drive(s, &mut |d| {
                d.set_f32_at(0x40, 0.0);
                d.set_f32_at(0x44, 1.0);
                d.set_u32_at(0x170, AP_SI_NUMBER_SHELLS);
                d.set_u32_at(0x1a4, 0);
                d.set_f32_at(0x1d8, AP_SF_FIRING_MILLISECOND_DELAY);
            });
            if self.rd(|s| s.airplane_state) != 0 {
                h.ap_aems_start(8);
            }
        } else {
            self.put_take_off_state(0);
            self.put_landing_state(0);
            self.put_turn_state(0);
            self.put_approach_corner(0);
            if id == 57 {
                self.put_pursue_target(h.ap_dest());
            }
        }
        self.put_dropping_active(0);
    }
}

/// Releases the reference-counted members explicitly, in a fixed order. The base automaton state is a separate struct here, so it is dropped after this one.
impl Drop for Airplane {
    fn drop(&mut self) {
        drop(self.fire_filter.get_mut().take());
        drop(self.drop_effect.get_mut().take());
        drop(self.indicator_effect.get_mut().take());
        drop(self.engine_running_effect.get_mut().take());
        drop(self.engine_idle_effect.get_mut().take());
    }
}

#[cfg(test)]
mod tests_reg_points;

#[cfg(test)]
mod tests_controls;
#[cfg(test)]
mod tests_drive_params;
#[cfg(test)]
mod tests_host;

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<AirplaneState>();
    };

    #[test]
    fn default_state_values() {
        let a = Airplane::fields();
        assert_eq!(a.rd(|s| s.drops_left), 3);
        assert_eq!(a.rd(|s| s.airplane_state), 0);
        assert_eq!(a.rd(|s| s.call_number), 0);
    }

    #[test]
    fn accessor_round_trip_without_borrow_panics() {
        let a = Airplane::fields();
        a.put_heading(0.5);
        assert_eq!(a.rd(|s| s.heading), 0.5);
        // The argument reads the state while the setter runs: the borrow must not overlap.
        a.put_mass(a.rd(|s| s.mass) + 2.0);
        assert_eq!(a.rd(|s| s.mass), 2.0);
        a.put_call_number(7);
        assert_eq!(a.rd(|s| s.call_number), 7);
        let corners = [Vector3 { x: 1.0, y: 2.0, z: 3.0 }; 4];
        a.put_approach_box(corners);
        assert_eq!(a.rd(|s| s.approach_box[3].z), 3.0);
    }
}
