//! `HELI_TYPE_DATA` initialiser. Field types follow the values the static initialiser stores (float bit patterns versus small integers); what each field means is defined by the helicopter data definition.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::collections::LinkedList;
use std::sync::{Mutex, MutexGuard};

use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use av_iface::Vector3;
use framework::class_registry::GuidClock;
use framework::random::Random;

/// `HELI_TYPE_DATA` (sizeof 0x80, no vtable).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeliTypeData {
    pub value_0: i32,
    pub count_4: i32,
    pub value_8: i32,
    pub max_roll_angle: f32,
    pub value_10: f32,
    pub max_pitch_angle: f32,
    pub value_18: f32,
    pub pitch_control_gain: f32,
    pub max_yaw_rate: f32,
    pub roll_control_gain: f32,
    pub value_28: f32,
    pub value_2c: f32,
    pub yaw_coupling: f32,
    pub value_34: f32,
    pub value_38: f32,
    pub flag_3c: i32,
    pub mass_40: f32,
    pub value_44: f32,
    pub value_48: i32,
    pub value_4c: i32,
    pub value_50: f32,
    pub value_54: f32,
    /// The looping sound file name.
    pub loop_sound_name: &'static str,
    pub mass: f32,
    pub lift_power: f32,
    pub horizontal_thrust_factor: f32,
    pub max_speed: f32,
    pub drag_scale: f32,
    pub rotation_damping: f32,
    pub roll_visual_scale: f32,
    pub pitch_visual_scale: f32,
}

impl HeliTypeData {
    /// Copies every field except the first, which starts at zero.
    pub fn copy_from(o: &HeliTypeData) -> Self {
        HeliTypeData { value_0: 0, ..*o }
    }
}

/// Table of nine helicopter type entries, filled in by the static initialiser.
pub static HELITYPE_DATA: [HeliTypeData; 9] = [
    HeliTypeData {
        value_0: 0,
        count_4: 4,
        value_8: 1000,
        max_roll_angle: f32::from_bits(0x43960000),
        value_10: f32::from_bits(0x437a0000),
        max_pitch_angle: f32::from_bits(0x43960000),
        value_18: f32::from_bits(0x43c80000),
        pitch_control_gain: f32::from_bits(0x43c80000),
        max_yaw_rate: f32::from_bits(0x43c80000),
        roll_control_gain: f32::from_bits(0x43c80000),
        value_28: f32::from_bits(0x43480000),
        value_2c: f32::from_bits(0x40000000),
        yaw_coupling: f32::from_bits(0x4708b800),
        value_34: f32::from_bits(0x41000000),
        value_38: f32::from_bits(0xc1c80000),
        flag_3c: 0,
        mass_40: f32::from_bits(0x41a00000),
        value_44: f32::from_bits(0x44fa0000),
        value_48: 50000,
        value_4c: 1000,
        value_50: f32::from_bits(0x3fa28f5c),
        value_54: f32::from_bits(0x40800000),
        loop_sound_name: "COPLOOP5.WAV",
        mass: f32::from_bits(0x3fc00000),
        lift_power: f32::from_bits(0x43700000),
        horizontal_thrust_factor: f32::from_bits(0x3f333333),
        max_speed: f32::from_bits(0x43630000),
        drag_scale: f32::from_bits(0x40800000),
        rotation_damping: f32::from_bits(0x3f800000),
        roll_visual_scale: f32::from_bits(0x3f800000),
        pitch_visual_scale: f32::from_bits(0x3f800000),
    },
    HeliTypeData {
        value_0: 0,
        count_4: 4,
        value_8: 1000,
        max_roll_angle: f32::from_bits(0x43960000),
        value_10: f32::from_bits(0x437a0000),
        max_pitch_angle: f32::from_bits(0x43960000),
        value_18: f32::from_bits(0x41200000),
        pitch_control_gain: f32::from_bits(0x43c80000),
        max_yaw_rate: f32::from_bits(0x41200000),
        roll_control_gain: f32::from_bits(0x43c80000),
        value_28: f32::from_bits(0x43480000),
        value_2c: f32::from_bits(0x41200000),
        yaw_coupling: f32::from_bits(0x4708b800),
        value_34: f32::from_bits(0x41000000),
        value_38: f32::from_bits(0xc1a00000),
        flag_3c: 0,
        mass_40: f32::from_bits(0x42c80000),
        value_44: f32::from_bits(0x43480000),
        value_48: 50000,
        value_4c: 1000,
        value_50: f32::from_bits(0x3faa3d71),
        value_54: f32::from_bits(0x40800000),
        loop_sound_name: "COPLOOP6.WAV",
        mass: f32::from_bits(0x3fab851f),
        lift_power: f32::from_bits(0x43560000),
        horizontal_thrust_factor: f32::from_bits(0x3f000000),
        max_speed: f32::from_bits(0x43630000),
        drag_scale: f32::from_bits(0x40800000),
        rotation_damping: f32::from_bits(0x3f800000),
        roll_visual_scale: f32::from_bits(0x3f800000),
        pitch_visual_scale: f32::from_bits(0x3f800000),
    },
    HeliTypeData {
        value_0: 0,
        count_4: 0,
        value_8: 2000,
        max_roll_angle: f32::from_bits(0x43960000),
        value_10: f32::from_bits(0x437a0000),
        max_pitch_angle: f32::from_bits(0x43960000),
        value_18: f32::from_bits(0x41200000),
        pitch_control_gain: f32::from_bits(0x43c80000),
        max_yaw_rate: f32::from_bits(0x41200000),
        roll_control_gain: f32::from_bits(0x43c80000),
        value_28: f32::from_bits(0x43480000),
        value_2c: f32::from_bits(0x41200000),
        yaw_coupling: f32::from_bits(0x4019999a),
        value_34: f32::from_bits(0x41380000),
        value_38: f32::from_bits(0xc1d5999a),
        flag_3c: 0,
        mass_40: f32::from_bits(0x42c80000),
        value_44: f32::from_bits(0x43480000),
        value_48: 50000,
        value_4c: 1000,
        value_50: f32::from_bits(0x40a00000),
        value_54: f32::from_bits(0x40800000),
        loop_sound_name: "COPLOOP.WAV",
        mass: f32::from_bits(0x40400000),
        lift_power: f32::from_bits(0x43f00000),
        horizontal_thrust_factor: f32::from_bits(0x3ecccccd),
        max_speed: f32::from_bits(0x43630000),
        drag_scale: f32::from_bits(0x40800000),
        rotation_damping: f32::from_bits(0x3f800000),
        roll_visual_scale: f32::from_bits(0x3f800000),
        pitch_visual_scale: f32::from_bits(0x3f800000),
    },
    HeliTypeData {
        value_0: 0,
        count_4: 14,
        value_8: 2000,
        max_roll_angle: f32::from_bits(0x43960000),
        value_10: f32::from_bits(0x437a0000),
        max_pitch_angle: f32::from_bits(0x43960000),
        value_18: f32::from_bits(0x41200000),
        pitch_control_gain: f32::from_bits(0x43c80000),
        max_yaw_rate: f32::from_bits(0x41200000),
        roll_control_gain: f32::from_bits(0x43c80000),
        value_28: f32::from_bits(0x43480000),
        value_2c: f32::from_bits(0x41200000),
        yaw_coupling: f32::from_bits(0xbecccccd),
        value_34: f32::from_bits(0x41300000),
        value_38: f32::from_bits(0xc1e80000),
        flag_3c: 0,
        mass_40: f32::from_bits(0x42c80000),
        value_44: f32::from_bits(0x43480000),
        value_48: 50000,
        value_4c: 1000,
        value_50: f32::from_bits(0x3fa66666),
        value_54: f32::from_bits(0x40800000),
        loop_sound_name: "COPLOOP3.WAV",
        mass: f32::from_bits(0x40b33333),
        lift_power: f32::from_bits(0x44600000),
        horizontal_thrust_factor: f32::from_bits(0x3f666666),
        max_speed: f32::from_bits(0x43630000),
        drag_scale: f32::from_bits(0x40800000),
        rotation_damping: f32::from_bits(0x3f800000),
        roll_visual_scale: f32::from_bits(0x3f800000),
        pitch_visual_scale: f32::from_bits(0x3f800000),
    },
    HeliTypeData {
        value_0: 0,
        count_4: 2,
        value_8: 2000,
        max_roll_angle: f32::from_bits(0x43960000),
        value_10: f32::from_bits(0x437a0000),
        max_pitch_angle: f32::from_bits(0x43960000),
        value_18: f32::from_bits(0x41200000),
        pitch_control_gain: f32::from_bits(0x43c80000),
        max_yaw_rate: f32::from_bits(0x41200000),
        roll_control_gain: f32::from_bits(0x43c80000),
        value_28: f32::from_bits(0x43480000),
        value_2c: f32::from_bits(0x41200000),
        yaw_coupling: f32::from_bits(0xbecccccd),
        value_34: f32::from_bits(0x40c33333),
        value_38: f32::from_bits(0xc191999a),
        flag_3c: 0,
        mass_40: f32::from_bits(0x42c80000),
        value_44: f32::from_bits(0x43480000),
        value_48: 50000,
        value_4c: 100,
        value_50: f32::from_bits(0x3f19999a),
        value_54: f32::from_bits(0x40800000),
        loop_sound_name: "COPLOOP4.WAV",
        mass: f32::from_bits(0x3f800000),
        lift_power: f32::from_bits(0x43200000),
        horizontal_thrust_factor: f32::from_bits(0x3f800000),
        max_speed: f32::from_bits(0x43630000),
        drag_scale: f32::from_bits(0x40800000),
        rotation_damping: f32::from_bits(0x3f800000),
        roll_visual_scale: f32::from_bits(0x3f800000),
        pitch_visual_scale: f32::from_bits(0x3f800000),
    },
    HeliTypeData {
        value_0: 0,
        count_4: 7,
        value_8: 2000,
        max_roll_angle: f32::from_bits(0x43960000),
        value_10: f32::from_bits(0x437a0000),
        max_pitch_angle: f32::from_bits(0x43960000),
        value_18: f32::from_bits(0x41200000),
        pitch_control_gain: f32::from_bits(0x43c80000),
        max_yaw_rate: f32::from_bits(0x41200000),
        roll_control_gain: f32::from_bits(0x43c80000),
        value_28: f32::from_bits(0x43480000),
        value_2c: f32::from_bits(0x41200000),
        yaw_coupling: f32::from_bits(0xbecccccd),
        value_34: f32::from_bits(0x41200000),
        value_38: f32::from_bits(0xc1b80000),
        flag_3c: 0,
        mass_40: f32::from_bits(0x42c80000),
        value_44: f32::from_bits(0x43480000),
        value_48: 50000,
        value_4c: 1000,
        value_50: f32::from_bits(0x400ccccd),
        value_54: f32::from_bits(0x40800000),
        loop_sound_name: "COPLOOP6.WAV",
        mass: f32::from_bits(0x404ccccd),
        lift_power: f32::from_bits(0x44003333),
        horizontal_thrust_factor: f32::from_bits(0x3e4ccccd),
        max_speed: f32::from_bits(0x43630000),
        drag_scale: f32::from_bits(0x40800000),
        rotation_damping: f32::from_bits(0x3f800000),
        roll_visual_scale: f32::from_bits(0x3f800000),
        pitch_visual_scale: f32::from_bits(0x3f800000),
    },
    HeliTypeData {
        value_0: 0,
        count_4: 13,
        value_8: 2000,
        max_roll_angle: f32::from_bits(0x43960000),
        value_10: f32::from_bits(0x437a0000),
        max_pitch_angle: f32::from_bits(0x43960000),
        value_18: f32::from_bits(0x41200000),
        pitch_control_gain: f32::from_bits(0x43c80000),
        max_yaw_rate: f32::from_bits(0x41200000),
        roll_control_gain: f32::from_bits(0x43c80000),
        value_28: f32::from_bits(0x43480000),
        value_2c: f32::from_bits(0x41200000),
        yaw_coupling: f32::from_bits(0x80000000),
        value_34: f32::from_bits(0x40b00000),
        value_38: f32::from_bits(0xc1b0f5c3),
        flag_3c: 0,
        mass_40: f32::from_bits(0x42c80000),
        value_44: f32::from_bits(0x43480000),
        value_48: 50000,
        value_4c: 1000,
        value_50: f32::from_bits(0x400ccccd),
        value_54: f32::from_bits(0x40800000),
        loop_sound_name: "COPLOOP.WAV",
        mass: f32::from_bits(0x40933333),
        lift_power: f32::from_bits(0x4438199a),
        horizontal_thrust_factor: f32::from_bits(0x3e4ccccd),
        max_speed: f32::from_bits(0x43630000),
        drag_scale: f32::from_bits(0x40800000),
        rotation_damping: f32::from_bits(0x3f800000),
        roll_visual_scale: f32::from_bits(0x3f800000),
        pitch_visual_scale: f32::from_bits(0x3f800000),
    },
    HeliTypeData {
        value_0: 0,
        count_4: 7,
        value_8: 2000,
        max_roll_angle: f32::from_bits(0x43960000),
        value_10: f32::from_bits(0x437a0000),
        max_pitch_angle: f32::from_bits(0x43960000),
        value_18: f32::from_bits(0x41200000),
        pitch_control_gain: f32::from_bits(0x43c80000),
        max_yaw_rate: f32::from_bits(0x41200000),
        roll_control_gain: f32::from_bits(0x43c80000),
        value_28: f32::from_bits(0x43480000),
        value_2c: f32::from_bits(0x41200000),
        yaw_coupling: f32::from_bits(0x80000000),
        value_34: f32::from_bits(0x40b00000),
        value_38: f32::from_bits(0xc1b0f5c3),
        flag_3c: 1,
        mass_40: f32::from_bits(0x42c80000),
        value_44: f32::from_bits(0x43480000),
        value_48: 50000,
        value_4c: 1000,
        value_50: f32::from_bits(0x40133333),
        value_54: f32::from_bits(0x40800000),
        loop_sound_name: "COPLOOP2.WAV",
        mass: f32::from_bits(0x40400000),
        lift_power: f32::from_bits(0x43f03333),
        horizontal_thrust_factor: f32::from_bits(0x3e4ccccd),
        max_speed: f32::from_bits(0x43630000),
        drag_scale: f32::from_bits(0x40800000),
        rotation_damping: f32::from_bits(0x3f800000),
        roll_visual_scale: f32::from_bits(0x3f800000),
        pitch_visual_scale: f32::from_bits(0x3f800000),
    },
    HeliTypeData {
        value_0: 0,
        count_4: 4,
        value_8: 2000,
        max_roll_angle: f32::from_bits(0x43960000),
        value_10: f32::from_bits(0x437a0000),
        max_pitch_angle: f32::from_bits(0x43960000),
        value_18: f32::from_bits(0x41200000),
        pitch_control_gain: f32::from_bits(0x43c80000),
        max_yaw_rate: f32::from_bits(0x41200000),
        roll_control_gain: f32::from_bits(0x43c80000),
        value_28: f32::from_bits(0x43480000),
        value_2c: f32::from_bits(0x41200000),
        yaw_coupling: f32::from_bits(0x80000000),
        value_34: f32::from_bits(0x40b00000),
        value_38: f32::from_bits(0xc1b0f5c3),
        flag_3c: 1,
        mass_40: f32::from_bits(0x42c80000),
        value_44: f32::from_bits(0x43480000),
        value_48: 50000,
        value_4c: 1000,
        value_50: f32::from_bits(0x3fa66666),
        value_54: f32::from_bits(0x40800000),
        loop_sound_name: "COPLOOP2.WAV",
        mass: f32::from_bits(0x3fb851ec),
        lift_power: f32::from_bits(0x435c6666),
        horizontal_thrust_factor: f32::from_bits(0x3f000000),
        max_speed: f32::from_bits(0x43630000),
        drag_scale: f32::from_bits(0x40800000),
        rotation_damping: f32::from_bits(0x3f800000),
        roll_visual_scale: f32::from_bits(0x3f800000),
        pitch_visual_scale: f32::from_bits(0x3f800000),
    },
];

/// Model forward direction, (0, 0, 1).
pub const K_MODEL_FACING: Vector3 = Vector3 { x: 0.0, y: 0.0, z: 1.0 };
/// Model up direction, (0, 1, 0).
pub const K_MODEL_UP: Vector3 = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
/// Default spotlight aim, pointing straight down (0, -1, 0).
pub const K_DEFAULT_SPOTLIGHT_AIM: Vector3 = Vector3 { x: 0.0, y: -1.0, z: 0.0 };
/// Sentinel vector (-1, -2, -3) marking an invalid position.
pub const K_INVALID_VECTOR: Vector3 = Vector3 { x: -1.0, y: -2.0, z: -3.0 };

/// Mask `XORed` into the random seed. When the date's Julian day is 0, the seed is the mask alone.
pub const RANDOM_SEED_XOR: u32 = 0x6c09_bfc3;

/// Random generator seeded from local time as a program-start generator: seconds since Julian day 0, `XORed` with [`RANDOM_SEED_XOR`] (see [`static_random_seed`]).
/// Seeding does not happen at load time here. [`global_init`] seeds it, or if nobody called it, the first use does, with the wall clock. The seed comes from the clock either way.
static RANDOM: Mutex<Option<Random>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Random>> {
    RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Access to `sRandom`, in the original's order of calls (sequential).
pub fn with_s_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    let mut g = lock();
    f(g.get_or_insert_with(|| Random::new(static_random_seed(local_now(), RANDOM_SEED_XOR)).game_static()))
}

thread_local! {
    /// Linked list of claimed 3D positions, empty at start.
    // Public global shared with other crates, which already use the list API.
    #[allow(clippy::linkedlist)]
    pub static CLAIMED_POSITIONS: RefCell<LinkedList<Vector3>> = const { RefCell::new(LinkedList::new()) };
}

/// Global initialiser. The constants, vectors and table above are compile-time values; what remains is seeding the random generator from the clock and setting up the empty claimed-positions list.
pub fn global_init(clock: &dyn GuidClock) {
    let seed = static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR);
    *lock() = Some(Random::new(seed).game_static());
    CLAIMED_POSITIONS.with(|l| l.borrow_mut().clear());
}

// The helicopter object: its constructor, instance initialisation, load-parameter routines, physics init and shutdown, state setting, init, shutdown and write.
// The remaining functions are built on these types, and their helper data fields are added alongside them.

use std::rc::Rc;

use ::av_lib::model_reg_effects::ModelRegEffects;
use av_iface::{
    EngineString, GridPoint, Matrix3, ModelInstanceInterface, OStream, OccupantGroupTemplate, ResModelInterface,
    SimGridInterface, Transform, VisualEffectInterface, VisualEffectTransitionType,
};

use crate::aircraft::AircraftClass;
use crate::automata::{Automaton, AutomatonClass};
use crate::automata_scripts::{group_drive_params, group_player_drive_params};
use av_iface::{AutomatonInterface, EffectMapsInterface, IStream};

/// Class identifier of the helicopter, under which it is registered with the director.
pub const CLSID_HELICOPTER: u32 = 0x8ba9_8eda;

/// Constant 1.0.
const K_ONE: f32 = 1.0;
/// Meters per world unit in the drive parameters.
const K_0_3: f32 = f32::from_bits(0x3e99_999a);
/// Constant 1000.0.
const K_1000: f32 = f32::from_bits(0x447a_0000);
/// Radians to tenths of a degree (572.9578).
const K_RAD_TO_DECIDEG: f32 = f32::from_bits(0x440f_3d4d);
/// Tenths of a degree to radians.
const K_DECIDEG_TO_RAD: f32 = f32::from_bits(0x3ae4_c388);
/// Comparison tolerance for 3D vectors.
const K_VEC_EPS: f32 = f32::from_bits(0x38d1_b717);

/// x86 default NaN (0xffc00000) where an SSE op makes a NaN from non-NaN operands (`AArch64` gives
/// 0x7fc00000); as in aircraft.rs.
fn x86_nan(r: f32, a: f32, b: f32) -> f32 {
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}
fn mulss(a: f32, b: f32) -> f32 {
    x86_nan(a * b, a, b)
}
fn addss(a: f32, b: f32) -> f32 {
    x86_nan(a + b, a, b)
}
fn subss(a: f32, b: f32) -> f32 {
    x86_nan(a - b, a, b)
}
fn divss(a: f32, b: f32) -> f32 {
    x86_nan(a / b, a, b)
}
fn sqrtss(a: f32) -> f32 {
    x86_nan(a.sqrt(), a, 0.0)
}
/// Returns (sin, cos). Evaluated in double precision and rounded to float, because the platform's libm differs by one ulp at some angles.
fn sincosf(a: f32) -> (f32, f32) {
    let d = f64::from(a);
    (d.sin().to_f32_lossy(), d.cos().to_f32_lossy())
}

/// Identity transform: the first two bytes zero, identity rotation, zero translation and unit scale.
pub fn transform_identity() -> Transform {
    Transform {
        rot: Matrix3 {
            rows: [
                Vector3 { x: 1.0, y: 0.0, z: 0.0 },
                Vector3 { x: 0.0, y: 1.0, z: 0.0 },
                Vector3 { x: 0.0, y: 0.0, z: 1.0 },
            ],
        },
        trans_scale: [0.0, 0.0, 0.0, 1.0],
        ..Default::default()
    }
}

/// Resets the transform to identity, but only when its kind byte is set: identity rotation, zero translation, unit scale, kind zero, and the leading counter incremented.
fn transform_reset(t: &mut Transform) {
    if t.flags != 0 {
        let c = t.generation;
        *t = transform_identity();
        t.generation = c.wrapping_add(1);
    }
}

/// The rotation is built twice during physics init from three angles in radians, applying the operations in a fixed order.
fn angles_matrix(a: f32, b: f32, c: f32) -> Matrix3 {
    let (sa, ca) = sincosf(a);
    let (sb, cb) = sincosf(b);
    let (sc, cc) = sincosf(c);
    let cos_ac = mulss(ca, cc);
    let sin_bc = mulss(sb, sc);
    let m00 = addss(mulss(sa, sin_bc), cos_ac);
    let m10 = mulss(cb, sc);
    let m20 = subss(mulss(sin_bc, ca), mulss(sa, cc));
    let cos_as = mulss(ca, sc);
    let sin_bcc = mulss(sb, cc);
    let m01 = subss(mulss(sa, sin_bcc), cos_as);
    let m11 = mulss(cc, cb);
    let m21 = addss(mulss(sin_bcc, ca), mulss(sc, sa));
    let m02 = mulss(sa, cb);
    let m12 = -sb;
    let m22 = mulss(ca, cb);
    Matrix3 {
        rows: [
            Vector3 { x: m00, y: m01, z: m02 },
            Vector3 { x: m10, y: m11, z: m12 },
            Vector3 { x: m20, y: m21, z: m22 },
        ],
    }
}

/// A part slot in the helicopter's physics data, identified by its position within it.
pub type HeliPartSlot = u16;

/// Part slots in the order they are allocated during instance init.
pub const HELI_PART_ALLOC_ORDER: [HeliPartSlot; 10] = [0xa0, 0x98, 0xc8, 0xd0, 0xd8, 0xa8, 0xb0, 0xe0, 0xb8, 0xc0];

/// A part of the helicopter's body. The original leaves some of its fields uninitialized; here they
/// start at 0 or None.
#[derive(Clone, Debug, PartialEq)]
pub struct HeliPart {
    /// The next part. Setup links the parts into a chain in a fixed order.
    pub next_a: Option<HeliPartSlot>,
    /// The same chain again.
    pub next_b: Option<HeliPartSlot>,
    /// 5 for the part in slot `0xa0`, 0x21 for the others. The following word is 0.
    pub kind_18: u16,
    pub word_1a: u16,
    /// Position in world units, set during physics setup.
    pub position: Vector3,
    /// Transform.
    pub local_transform: Transform,
    /// The transform passed on when the part's transform is set.
    pub set_transform: Transform,
}

impl HeliPart {
    /// Constructs the instance inline during instance initialisation.
    pub fn new() -> Self {
        Self {
            next_a: None,
            next_b: None,
            kind_18: 0,
            word_1a: 0,
            position: Vector3::default(),
            local_transform: transform_identity(),
            set_transform: transform_identity(),
        }
    }
}

impl Default for HeliPart {
    fn default() -> Self {
        Self::new()
    }
}

/// The helicopter's physics state, held in `Helicopter`'s `heli_data` field.
/// Bytes the original leaves uninitialized start at 0 here. Only the fields the R-O1-02a functions
/// touch are declared: R-O1-02b..e add the rest.
#[derive(Clone, Debug, PartialEq)]
pub struct HeliData {
    /// Pointer to the helicopter type data (a copy is made on creation).
    pub type_data: Box<HeliTypeData>,
    /// The helicopter state (set by the state-change function).
    pub state: u32,
    /// Flags. Physics setup ORs in the value `3`.
    pub flags: u32,
    pub vertical_sign: u32,
    /// Short x and z values of the start position, stored twice.
    pub start_x_short_a: f32,
    pub start_z_short_a: f32,
    pub start_x_short_b: f32,
    pub start_z_short_b: f32,
    /// Transforms.
    pub transform_24: Transform,
    pub transform_5c: Transform,
    /// The ten parts, indexed by (slot - 0x98) / 8.
    pub parts: [Option<Box<HeliPart>>; 10],
    /// An int copied from the helicopter type data.
    pub type_data_int_f8: i32,
    pub word_fc: u32,
    pub mass: f32,
    /// A height, a float read by the yaw, pitch and roll slide, drag and engine-power calculations.
    pub height: f32,
    /// A vector.
    pub velocity: Vector3,
    pub mass_114: f32,
    pub speed: f32,
    /// A vector.
    pub angular_rate: Vector3,
    pub facing_x: f32,
    pub facing_y: f32,
    pub facing_z: f32,
    /// Angles in tenths of a degree, set by physics setup's rotation.
    pub yaw: f32,
    pub timer_138: u32,
    pub roll: f32,
    pub word_140: u32,
    pub pitch: f32,
    /// Pitch and roll after the clamps. `word_150` is zeroed in state 0 (R-O1-02c).
    pub pitch_clamped: f32,
    pub word_14c: u32,
    pub word_150: u32,
    pub roll_clamped: f32,
    pub word_158: u32,
    pub vertical_speed: f32,
    /// Read as a float by the horizontal movement step (the last argument of the drag calculation).
    pub horizontal_speed: f32,
    /// Speed change and x/z step, used by the horizontal movement step.
    pub speed_change: f32,
    pub step_x: f32,
    pub step_z: f32,
    pub height_over_ground: f32,
    pub flag_174: u32,
    pub word_178: u32,
    pub word_17c: u32,
    pub word_180: u32,
    /// Rotor speed, 0 to 400. The engine-start routine compares it with 400.0.
    pub rotor_speed: f32,
    pub word_188: u32,
    pub ground_height_18c: f32,
    pub ground_height_190: f32,
    /// A vector.
    pub vector_194: Vector3,
    /// Set to 0.8 when the per-frame update enters state 5. Used by the vertical movement step: water
    /// above the ground.
    pub value_1a4: f32,
    pub word_1a8: u32,
    pub water_above_ground: u32,
    /// Nine floats set to zero at creation.
    pub zeroed_floats_1c8: [f32; 9],
    /// Four words initialised to 17, 1, 1, 0 during physics init.
    pub words_1f0: [u32; 4],
    pub word_200: u32,
    pub word_204: u32,
    /// Copied from the helicopter type data.
    pub mass_208: f32,
    pub state1_time: f32,
    pub progress_ratio: f32,
    /// The engine runs (set by the state-change function).
    pub engine_on: u32,
}

impl HeliData {
    /// Constructs the instance inline from the given type data.
    pub fn new(td: HeliTypeData) -> Self {
        Self {
            type_data: Box::new(td),
            state: 0,
            flags: 0,
            vertical_sign: 0,
            start_x_short_a: 0.0,
            start_z_short_a: 0.0,
            start_x_short_b: 0.0,
            start_z_short_b: 0.0,
            transform_24: transform_identity(),
            transform_5c: transform_identity(),
            parts: Default::default(),
            type_data_int_f8: 0,
            word_fc: 0,
            mass: 0.0,
            height: 0.0,
            velocity: Vector3::default(),
            mass_114: 0.0,
            speed: 0.0,
            angular_rate: Vector3::default(),
            facing_x: 0.0,
            facing_y: 0.0,
            facing_z: 0.0,
            yaw: 0.0,
            timer_138: 0,
            roll: 0.0,
            word_140: 0,
            pitch: 0.0,
            pitch_clamped: 0.0,
            word_14c: 0,
            word_150: 0,
            roll_clamped: 0.0,
            word_158: 0,
            vertical_speed: 0.0,
            horizontal_speed: 0.0,
            speed_change: 0.0,
            step_x: 0.0,
            step_z: 0.0,
            height_over_ground: 0.0,
            flag_174: 0,
            word_178: 0,
            word_17c: 0,
            word_180: 0,
            rotor_speed: 0.0,
            word_188: 0,
            ground_height_18c: 0.0,
            ground_height_190: 0.0,
            vector_194: Vector3::default(),
            value_1a4: 0.0,
            word_1a8: 0,
            water_above_ground: 0,
            zeroed_floats_1c8: [0.0; 9],
            words_1f0: [0; 4],
            word_200: 0,
            word_204: 0,
            mass_208: 0.0,
            state1_time: 0.0,
            progress_ratio: 0.0,
            engine_on: 0,
        }
    }

    /// The part at slot `slot` in the helicopter physics data; panics on a null part, as the
    /// original crashes.
    pub fn part(&self, slot: HeliPartSlot) -> &HeliPart {
        self.parts[((slot - 0x98) / 8) as usize].as_deref().expect("HELI_DATA part")
    }

    pub fn part_mut(&mut self, slot: HeliPartSlot) -> &mut HeliPart {
        self.parts[((slot - 0x98) / 8) as usize].as_deref_mut().expect("HELI_DATA part")
    }
}

/// Heap block of sixteen AI control floats, allocated during physics init and all zero at creation. The AI control reset reads its leading entries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeliControl {
    pub roll_control: f32,
    pub pitch_control: f32,
    pub collective: f32,
    pub yaw_control: f32,
    pub torque_x: f32,
    pub torque_y: f32,
    pub torque_z: f32,
    pub up_axis_x: f32,
    pub up_axis_y: f32,
    pub up_axis_z: f32,
    pub lift: f32,
    pub collective_norm: f32,
    pub yaw_coupling: f32,
    pub force_x: f32,
    pub force_y: f32,
    pub force_z: f32,
}

/// Plain-data state of [`Helicopter`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HelicopterState {
    /// Whether the start position is given; Read sets it.
    pub has_start_position: u8,
    /// The position where the helicopter starts; Write saves it.
    pub start_position: Vector3,
    /// The altitude at the start, taken from the position's y value at init.
    pub start_altitude: f32,
    /// Where the spotlight is placed.
    pub spotlight_position: Vector3,
    /// Where the spotlight is pointed.
    pub spotlight_aim: Vector3,
    pub spotlight_on: u8,
    pub going_home: u8,
    /// Player drive parameters, filled by `load_player_drive_parameters`.
    pub pitch_rate: f32,
    pub yaw_rate: f32,
    pub collective_rate: f32,
    pub counter_motion_factor: f32,
    /// The call number.
    pub call_number: u16,
    pub dispatch_state: u32,
}

impl Default for HelicopterState {
    fn default() -> Self {
        HelicopterState {
            has_start_position: 0,
            start_position: Vector3::default(),
            start_altitude: 0.0,
            spotlight_position: Vector3::default(),
            spotlight_aim: Vector3 { x: 0.0, y: f32::from_bits(0xbf80_0000), z: f32::from_bits(0x3f80_0000) },
            spotlight_on: 0,
            going_home: 0,
            pitch_rate: f32::from_bits(0x41a0_0000),
            yaw_rate: f32::from_bits(0x41a0_0000),
            collective_rate: f32::from_bits(0x4270_0000),
            counter_motion_factor: 0.0,
            call_number: 0,
            dispatch_state: 0,
        }
    }
}

plain_state_accessors!(Helicopter, st, {
    has_start_position / put_has_start_position: u8,
    start_position / put_start_position: Vector3,
    start_altitude / put_start_altitude: f32,
    spotlight_position / put_spotlight_position: Vector3,
    spotlight_aim / put_spotlight_aim: Vector3,
    spotlight_on / put_spotlight_on: u8,
    going_home / put_going_home: u8,
    pitch_rate / put_pitch_rate: f32,
    yaw_rate / put_yaw_rate: f32,
    collective_rate / put_collective_rate: f32,
    counter_motion_factor / put_counter_motion_factor: f32,
    call_number / put_call_number: u16,
    dispatch_state / put_dispatch_state: u32,
});

/// `Helicopter`: the members after the aircraft base. The base is reached through
/// [`HelicopterClass`] (`automaton()`, `aircraft()`), as the fire crew type does.
pub struct Helicopter {
    /// The plain-data members (start position, spotlight, player-drive rates, dispatch state).
    pub(crate) st: RefCell<HelicopterState>,
    /// The registered effect `fx_00_searchlight`, held by a reference-counted handle.
    pub searchlight_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The effect `copter_spotlight`.
    pub spotlight_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The effect `heli_closetoground`.
    pub close_to_ground_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The effect `aircraftindicate`.
    pub aircraft_indicate_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The reg effects of the engine off ("...bladestill").
    pub engine_off_effects: RefCell<ModelRegEffects>,
    /// The reg effects of the engine on ("...blade").
    pub engine_on_effects: RefCell<ModelRegEffects>,
    /// The instance data, a pointer to `HeliData`.
    pub heli_data: RefCell<Option<Box<HeliData>>>,
    /// The AI controls.
    pub controls: RefCell<Option<Box<HeliControl>>>,
}

/// The virtual calls on `this` and the base fields that the R-O1-02a bodies use: the real class
/// gets it from [`HelicopterClass`] (blanket impl), a test from a double.
pub trait HeliHost {
    /// The automaton's position.
    fn heli_position(&self) -> Vector3;
    /// The aircraft's player drive flag.
    fn heli_player_drive(&self) -> bool;
    /// Returns the automata group, without changing the object.
    fn heli_automata_group(&self) -> Option<Rc<OccupantGroupTemplate>>;
    /// Turns the active sound on or off.
    fn heli_enable_active_sound(&self, on: bool);
    /// Sets the transform from the given value.
    fn heli_set_transform(&self, t: &Transform);
    /// The real class behind this host: `Some` for every Helicopter (blanket impl below). The
    /// provided methods are the real class's bodies and reach it through here; a test double answers
    /// `None` and overrides each method it reaches.
    fn heli_class(&self) -> Option<&dyn HelicopterClass> {
        None
    }
    // R-O1-02b: the calls of PlaceSelf, GetNewDirection and AI_ControlLiftOverBuildings outside
    // the helicopter (provided bodies: the real class, through heli_class).
    /// Returns whether the helicopter is self-controlling, without changing it.
    fn heli_self_controlling(&self) -> bool {
        let h = class_of(self);
        h.get_self_controlling()
    }
    /// Sets the position from an array of three floats.
    fn heli_set_position(&self, p: &[f32; 3]) {
        let h = class_of(self);
        h.set_position(p);
    }
    /// Computes a new direction from a starting point, written into the output vector.
    fn heli_get_new_direction(&self, from: &Vector3, dir: &mut Vector3) {
        let h = class_of(self);
        HelicopterClass::get_new_direction(h, from, dir);
    }
    /// Altitude of a point, as the base aircraft computes it.
    fn heli_altitude(&self, p: &Vector3) -> f32 {
        let h = class_of(self);
        h.aircraft().get_altitude(p)
    }
    /// Uniform random value between `lo` and `hi`, drawn from the aircraft manager's generator.
    fn heli_random_range(&self, lo: f64, hi: f64) -> f64 {
        crate::aircraft::with_aircraft_manager_random(|r| r.random_double_range_uniform(lo, hi))
    }
    /// The city's X cell count (`cell_count_x`).
    fn heli_cell_count_x(&self) -> i32 {
        ctx().city().cell_count_x()
    }
    /// The city's X cell width (`cell_width_x`).
    fn heli_cell_width_x(&self) -> f32 {
        ctx().city().cell_width_x()
    }
    /// The city's Z cell count (`cell_count_z`).
    fn heli_cell_count_z(&self) -> i32 {
        ctx().city().cell_count_z()
    }
    /// The city's Z cell width (`cell_width_z`).
    fn heli_cell_width_z(&self) -> f32 {
        ctx().city().cell_width_z()
    }
    /// Whether a location is within the terrain bounds (`location_is_in_bounds`).
    fn heli_in_bounds(&self, x: f32, z: f32) -> bool {
        ctx().terrain().location_is_in_bounds(x, z)
    }
    /// The effect maps, from the effects manager (`get_effect_maps`).
    fn heli_effect_maps(&self) -> Option<Rc<dyn EffectMapsInterface>> {
        ctx().effects_manager().get_effect_maps()
    }
    /// The automaton's orientation.
    fn heli_orientation(&self) -> Vector3 {
        let h = class_of(self);
        h.automaton().orientation.get()
    }
    // R-O1-02c: the calls of AI_PursueGoal outside the helicopter.
    /// The current behavior, read without changing it (`get_behavior`).
    fn heli_behavior(&self) -> u32 {
        let h = class_of(self);
        AutomatonInterface::get_behavior(h)
    }
    /// Sets the helicopter's dispatch state.
    fn heli_set_dispatch_state(&self, s: u32) {
        let h = class_of(self);
        // Sets the dispatch state of the assembled object through the automaton interface.
        AutomatonInterface::set_dispatch_state(h, av_iface::DispatchManagerDispatchState(s));
    }
    /// Pops the top state (`pop_state`); the result is not used.
    fn heli_pop_state(&self) {
        let h = class_of(self);
        AutomatonInterface::pop_state(h);
    }
    /// Pushes the state `id` with the given `time`, and null, false, 0, 0 and null for the other
    /// arguments (`push_state`).
    fn heli_push_state(&self, id: u32, time: f32) {
        let h = class_of(self);
        AutomatonInterface::push_state(h, id, None, time, false, 0, 0, None);
    }
    /// The opacity, read without changing it (`get_opacity`).
    fn heli_opacity(&self) -> f32 {
        let h = class_of(self);
        AutomatonInterface::get_opacity(h)
    }
    /// Sets the opacity from two floats (`set_opacity`).
    fn heli_set_opacity(&self, o: f32, t: f32) {
        let h = class_of(self);
        AutomatonInterface::set_opacity(h, o, t);
    }
    /// Whether a state with the given `id` exists (`find_state`).
    fn heli_find_state(&self, id: u32) -> bool {
        let h = class_of(self);
        AutomatonInterface::find_state(h, id).is_some()
    }
    /// The target of the current state. Behaviour 52 (chasing) pushes a chase state whose target is read here. With no state, or a state of another type, there is no target and nothing panics.
    fn heli_state_target(&self) -> Option<Rc<dyn HeliTarget>> {
        let h = class_of(self);
        let s = AutomatonInterface::get_state(h).expect("cSC4Automaton::GetState");
        let st = s.borrow();
        let t = st.as_state::<crate::automata::AutomataStateChase>()?.target.clone()?;
        Some(Rc::new(ChasedAutomaton(t)))
    }
    /// The automaton's goal.
    fn heli_goal(&self) -> Vector3 {
        let h = class_of(self);
        h.automaton().destination.get()
    }
    fn heli_set_goal(&self, g: Vector3) {
        let h = class_of(self);
        h.automaton().destination.set(g);
    }
    /// Writes the automaton's position directly, as `AI_PursueGoal` state 52 does.
    fn heli_set_position_xz(&self, x: f32, z: f32) {
        let h = class_of(self);
        let a = h.automaton();
        let mut p = a.position.get();
        p.x = x;
        p.z = z;
        a.position.set(p);
    }
    /// Responds to a crime scene, reading only the helicopter's position and the crime simulation.
    fn heli_respond_to_crime_scene(&self) {
        Helicopter::respond_to_crime_scene(self);
    }
    /// Returns the crime hotspot's kind and its x and z, read without changing it
    /// (`get_crime_hotspot`).
    fn heli_crime_hotspot(&self) -> Option<(u8, i32, i32)> {
        let (mut kind, mut x, mut z) = (0u8, 0i32, 0i32);
        ctx().crime_sim().get_crime_hotspot(Some(&mut kind), Some(&mut x), Some(&mut z)).then_some((kind, x, z))
    }
    /// Writes the position of the center of a cell, given its x and z (`cell_center_to_position`).
    fn heli_cell_center_to_position(&self, x: i32, z: i32, px: &mut f32, pz: &mut f32) {
        ctx().city().cell_center_to_position(x, z, px, pz);
    }
    /// Looks up the most recent traffic accident location from the city's vehicle manager. The manager's type is assumed rather than checked. Returns None when there is no vehicle manager.
    fn heli_most_recent_accident(&self, p: &mut GridPoint<i32>) -> Option<bool> {
        let vm = ctx().city().get_vehicle_manager()?;
        let tm = crate::traffic_automata::traffic_part(&vm);
        // Asks the traffic effect manager for its most recent accident location.
        let found = tm.effects.borrow().most_recent_accident_location();
        if let Some(loc) = found {
            *p = loc;
        }
        Some(found.is_some())
    }
    /// The congestion map from the traffic simulation, read without changing it
    /// (`get_congestion_map`).
    fn heli_congestion_map(&self) -> Option<Rc<dyn HeliGrid>> {
        let g = ctx().traffic_sim().get_congestion_map()?;
        Some(Rc::new(GridOf(g)))
    }
    /// Fade time used when changing opacity, read from the automata tuning parameters.
    fn heli_opacity_time(&self) -> f32 {
        crate::automata::with_tuning_params(|tp| tp.floats_120[5])
    }
}

/// The class of a [`HeliHost`] whose provided method runs: the real class (see
/// [`HeliHost::heli_class`]); a double that does not override the method it reached panics here.
fn class_of<H: HeliHost + ?Sized>(h: &H) -> &dyn HelicopterClass {
    h.heli_class().expect("HeliHost: the double does not override the method it reached (no SC4HelicopterClass)")
}

/// Class-level interface of the helicopter, extending the aircraft class interface.
pub trait HelicopterClass: AircraftClass {
    fn helicopter(&self) -> &Helicopter;
    /// `self` as the class object (`{ self }` in the impl): what [`HeliHost::heli_class`] answers.
    fn as_heli_class(&self) -> &dyn HelicopterClass;
    /// Model resource instance of the helicopter.
    fn get_model_resource_instance(&self) -> u32 {
        self.helicopter().get_model_resource_instance()
    }
    fn get_new_direction(&self, from: &Vector3, dir: &mut Vector3) {
        self.helicopter().get_new_direction(self, from, dir);
    }
}

impl<T: HelicopterClass + ?Sized> HeliHost for T {
    fn heli_position(&self) -> Vector3 {
        self.automaton().position.get()
    }
    fn heli_player_drive(&self) -> bool {
        self.aircraft().in_player_drive_state.get() != 0
    }
    fn heli_automata_group(&self) -> Option<Rc<OccupantGroupTemplate>> {
        self.get_automata_group_template()
    }
    /// Helicopters do not override the automaton's active-sound hook, so the base behaviour applies.
    fn heli_enable_active_sound(&self, on: bool) {
        AutomatonClass::enable_active_sound(self, on);
    }
    fn heli_class(&self) -> Option<&dyn HelicopterClass> {
        Some(self.as_heli_class())
    }
    fn heli_set_transform(&self, t: &Transform) {
        AutomatonClass::set_transform(self, t);
    }
    /// Draws a uniform random double in [lo, hi] from the shared aircraft random generator, as `place_self` and `get_new_direction` do.
    fn heli_random_range(&self, lo: f64, hi: f64) -> f64 {
        crate::aircraft::with_aircraft_manager_random(|r| r.random_double_range_uniform(lo, hi))
    }
    fn heli_respond_to_crime_scene(&self) {
        Helicopter::respond_to_crime_scene(self);
    }
}

/// The chased automaton of a state chase, as the [`HeliTarget`] of
/// `AI_PursueGoal` state 52: the calls go to its `AutomatonInterface` methods.
struct ChasedAutomaton(Rc<dyn AutomatonInterface>);

impl HeliTarget for ChasedAutomaton {
    framework::delegate! { to self.0;
        fn target_behavior(&self) -> u32;
        fn target_position(&self, p: &mut [f32; 3]);
        fn target_orientation(&self, o: &mut [f32; 3]);
        fn target_speed(&self) -> f32;
    }
}

/// Looks up the named registration points of a resource model (here `fx_00_helipad`) through its animation info. The airplane uses the same lookup, so its body is shared.
fn res_model_reg_points(res: &dyn ResModelInterface, name: &str) -> Option<Vec<[f32; 7]>> {
    crate::airplane::res_model_reg_points(res, name)
}

/// After the `fx_00_helipad` lookup, a found entry with at least one transform moves the position back by [`helipad_offset`] of its first transform's offset. Otherwise the position is unchanged.
fn helipad_position(points: Option<&[[f32; 7]]>, o: Vector3, p: Vector3) -> Vector3 {
    match points.and_then(|v| v.first()) {
        Some(r) => {
            let d = helipad_offset(o, [r[0], r[1], r[2]]);
            Vector3 { x: subss(p.x, d.x), y: subss(p.y, d.y), z: subss(p.z, d.z) }
        }
        None => p,
    }
}

/// Offset from the position: the rotation that turns the model facing (0,0,1) onto `o`, as a matrix, applied to the registration point offset `r`.
pub fn helipad_offset(o: Vector3, r: [f32; 3]) -> Vector3 {
    let zero_x = mulss(0.0, o.x);
    let zero_y = mulss(0.0, o.y);
    let cos_angle = addss(addss(zero_x, zero_y), o.z);
    let (x, y, z, w);
    if cos_angle <= f32::from_bits(0xbf7f_f972) {
        (x, y, z, w) = (0.0, 1.0, 0.0, f32::from_bits(0xb33b_bd2e));
    } else if cos_angle >= f32::from_bits(0x3f7f_f972) {
        (x, y, z, w) = (0.0, 0.0, 0.0, 1.0);
    } else {
        let z_zero = mulss(o.z, 0.0);
        let px = subss(o.x, z_zero);
        let py = subss(z_zero, o.y);
        let pz = subss(zero_y, zero_x);
        let norm_sq = addss(mulss(pz, pz), addss(mulss(px, px), mulss(py, py)));
        let inv_norm = divss(K_ONE, sqrtss(norm_sq));
        let s = sqrtss(mulss(subss(1.0, cos_angle), 0.5));
        x = mulss(mulss(py, inv_norm), s);
        y = mulss(mulss(px, inv_norm), s);
        z = mulss(mulss(inv_norm, pz), s);
        w = sqrtss(mulss(addss(cos_angle, 1.0), 0.5));
    }
    let two_x = addss(x, x);
    let xx_term = mulss(x, two_x);
    let xy_term = mulss(two_x, y);
    let xz_term = mulss(two_x, z);
    let xw_term = mulss(two_x, w);
    let two_y = addss(y, y);
    let yy_term = mulss(y, two_y);
    let yz_term = mulss(two_y, z);
    let yw_term = mulss(two_y, w);
    let two_z = addss(z, z);
    let zz_term = mulss(z, two_z);
    let zw_term = mulss(two_z, w);
    let m = [
        [subss(1.0, addss(yy_term, zz_term)), subss(xy_term, zw_term), addss(xz_term, yw_term)],
        [addss(zw_term, xy_term), subss(1.0, addss(zz_term, xx_term)), subss(yz_term, xw_term)],
        [subss(xz_term, yw_term), addss(yz_term, xw_term), subss(1.0, addss(yy_term, xx_term))],
    ];
    let row = |m: [f32; 3]| addss(addss(mulss(m[0], r[0]), mulss(m[1], r[1])), mulss(m[2], r[2]));
    Vector3 { x: row(m[0]), y: row(m[1]), z: row(m[2]) }
}

/// Two vectors are equal when every component differs by less than 0.0001. A NaN difference never counts as equal.
fn vec_near(a: Vector3, b: Vector3) -> bool {
    let n = |d: f32| (if d < 0.0 { -d } else { d }) < K_VEC_EPS;
    n(subss(a.x, b.x)) && n(subss(a.y, b.y)) && n(subss(a.z, b.z))
}

impl Helicopter {
    /// Sets the helicopter's own fields on top of the base aircraft, which the caller constructs first. The start-position flag is 0, the start position and cached position are `k_zero`, and most scalar fields are zero. Two fields are 20.0, one is 60.0, and the aim vector is (0, -1.0, 1.0).
    /// The base orientation is set to the model facing and the base position to the invalid vector. One field that the player-drive loader may leave untouched starts at 0.0.
    pub fn new(base: &Automaton) -> Self {
        let h = Self::fields();
        base.orientation.set(K_MODEL_FACING);
        base.destination.set(K_INVALID_VECTOR);
        h
    }

    /// The helicopter-specific members that [`Self::new`] sets, excluding the base aircraft.
    pub fn fields() -> Self {
        Self {
            st: RefCell::new(HelicopterState::default()),
            searchlight_effect: RefCell::new(None),
            spotlight_effect: RefCell::new(None),
            close_to_ground_effect: RefCell::new(None),
            aircraft_indicate_effect: RefCell::new(None),
            engine_off_effects: RefCell::new(ModelRegEffects::new()),
            engine_on_effects: RefCell::new(ModelRegEffects::new()),
            heli_data: RefCell::new(None),
            controls: RefCell::new(None),
        }
    }

    /// Takes the player drive parameters from the first group up the parent chain that has them.
    /// With none, nothing changes. Each value replaces the existing one only when it is not 0.0
    /// (a NaN does replace).
    /// `max_speed` comes from parameter 0 * 1000 / 0.3, or, when that is 0, from `max_yaw_rate`.
    /// This fallback writes a different field than `max_speed`, which is a quirk of the logic.
    /// Four player drive values are copied into the rate fields (`pitch_rate`, `yaw_rate`, `collective_rate`).
    pub fn load_player_drive_parameters<H: HeliHost + ?Sized>(&self, this: &H, td: &mut HeliTypeData) {
        let mut g = this.heli_automata_group();
        let p = loop {
            let Some(cur) = g else { return };
            if let Some(p) = group_player_drive_params(&cur) {
                break p;
            }
            g = cur.parent.borrow().clone();
        };
        // The player drive parameters: f[i] is the float at base + 0x8 + 4 * i.
        let at = |off: usize| p.f[(off - 8) / 4];
        let raw_speed = divss(mulss(at(0x8), K_1000), K_0_3);
        td.max_speed = if raw_speed == 0.0 { td.max_yaw_rate } else { raw_speed };
        let pick = |v: f32, old: f32| if v == 0.0 { old } else { v };
        self.put_pitch_rate(pick(at(0x60), self.pitch_rate()));
        self.put_yaw_rate(pick(at(0x64), self.yaw_rate()));
        self.put_collective_rate(pick(at(0x68), self.collective_rate()));
        self.put_counter_motion_factor(pick(at(0x74), self.counter_motion_factor()));
    }

    /// Takes the drive parameters from the first group up the parent chain that has them.
    /// Each value replaces the `td` field only when it is not 0.0.
    /// Some values are copied from parameters, and some are scaled by 1000 / 0.3 or by 572.9578.
    pub fn load_drive_parameters<H: HeliHost + ?Sized>(&self, this: &H, td: &mut HeliTypeData) {
        let mut g = this.heli_automata_group();
        let p = loop {
            let Some(cur) = g else { return };
            if let Some(p) = group_drive_params(&cur) {
                break p;
            }
            g = cur.parent.borrow().clone();
        };
        let q = |off: usize| p.f[off / 4];
        let pick = |v: f32, old: f32| if v == 0.0 { old } else { v };
        td.mass = pick(q(0x0), td.mass);
        td.lift_power = pick(q(0x4), td.lift_power);
        td.horizontal_thrust_factor = pick(q(0x8), td.horizontal_thrust_factor);
        td.max_speed = pick(divss(mulss(q(0xc), K_1000), K_0_3), td.max_speed);
        td.drag_scale = pick(q(0x10), td.drag_scale);
        td.rotation_damping = pick(q(0x14), td.rotation_damping);
        td.max_roll_angle = pick(mulss(q(0x18), K_RAD_TO_DECIDEG), td.max_roll_angle);
        td.roll_control_gain = pick(mulss(q(0x1c), K_RAD_TO_DECIDEG), td.roll_control_gain);
        td.max_pitch_angle = pick(mulss(q(0x20), K_RAD_TO_DECIDEG), td.max_pitch_angle);
        td.pitch_control_gain = pick(mulss(q(0x24), K_RAD_TO_DECIDEG), td.pitch_control_gain);
        td.max_yaw_rate = pick(mulss(K_RAD_TO_DECIDEG, q(0x28)), td.max_yaw_rate);
        td.roll_visual_scale = pick(q(0x2c), td.roll_visual_scale);
        td.pitch_visual_scale = pick(q(0x30), td.pitch_visual_scale);
    }

    /// Does nothing when the instance data already exists.
    /// Otherwise creates new instance data with two identity transforms and zero vectors.
    /// Its type data is a copy of the type table entry for `kind`, passed through
    /// `load_player_drive_parameters` and `load_drive_parameters`.
    /// Also sets `flags` to 0, allocates the ten parts (in [`HELI_PART_ALLOC_ORDER`]), sets one part
    /// value to 0 and another to 5 or 0x21 depending on the case, and another value to 0.
    pub fn init_instance<H: HeliHost + ?Sized>(&self, this: &H, kind: i32) {
        if self.heli_data.borrow().is_some() {
            return;
        }
        let mut td = HeliTypeData::copy_from(&HELITYPE_DATA[kind.wrap::<usize>()]);
        self.load_player_drive_parameters(this, &mut td);
        self.load_drive_parameters(this, &mut td);
        let mut hd = Box::new(HeliData::new(td));
        hd.flags = 0;
        for slot in HELI_PART_ALLOC_ORDER {
            hd.parts[((slot - 0x98) / 8) as usize] = Some(Box::new(HeliPart::new()));
        }
        for slot in [0xa0, 0xd0, 0xd8, 0xa8, 0xc0, 0xb0, 0xb8, 0xe0, 0x98] {
            let p = hd.part_mut(slot);
            p.word_1a = 0;
            p.kind_18 = if slot == 0xa0 { 5 } else { 0x21 };
        }
        hd.word_204 = 0;
        *self.heli_data.borrow_mut() = Some(hd);
    }

    /// Sets the engine state. 4 turns the engine on (`engine_on` = 1) and, in player drive,
    /// starts sound 9. 1 turns the engine on. 0 turns it off, clears another field, and
    /// scales `velocity` and `angular_rate` to length 0 (each times 0/|v| when |v|^2 > 0).
    /// In player drive it also ends sounds 9, 8 and 10 and starts sound 10.
    /// Then stores `state`, calls `enable_active_sound` with the engine-on flag, and starts the
    /// engine-on effects (`engine_on_effects`) while stopping the engine-off ones
    /// (`engine_off_effects`), or the reverse.
    pub fn set_helicopter_state<H: HeliHost + ?Sized>(&self, this: &H, state: u32) {
        let aems = || ::av_lib::sl_accessor::aems().expect("SL::AEMS() null: the original crashes");
        match state {
            4 => {
                self.hd_mut().engine_on = 1;
                if this.heli_player_drive() {
                    aems().start_sound(av_iface::AEMSEvents_AEMSEventType(9));
                }
            }
            1 => self.hd_mut().engine_on = 1,
            0 => {
                self.hd_mut().engine_on = 0;
                self.put_going_home(0);
                {
                    let mut hd = self.hd_mut();
                    let hd = &mut *hd;
                    for v in [&mut hd.velocity, &mut hd.angular_rate] {
                        let l = addss(mulss(v.z, v.z), addss(mulss(v.x, v.x), mulss(v.y, v.y)));
                        if l > 0.0 {
                            let s = divss(0.0, sqrtss(l));
                            v.x = mulss(v.x, s);
                            v.y = mulss(v.y, s);
                            v.z = mulss(v.z, s);
                        }
                    }
                }
                if this.heli_player_drive() {
                    let a = aems();
                    a.end_sound(av_iface::AEMSEvents_AEMSEventType(9));
                    a.end_sound(av_iface::AEMSEvents_AEMSEventType(8));
                    a.end_sound(av_iface::AEMSEvents_AEMSEventType(10));
                    a.start_sound(av_iface::AEMSEvents_AEMSEventType(10));
                }
            }
            _ => {}
        }
        self.hd_mut().state = state;
        let on = self.hd_mut().engine_on != 0;
        this.heli_enable_active_sound(on);
        let on = self.hd_mut().engine_on != 0;
        if on {
            self.engine_on_effects.borrow_mut().start_all_effects(VisualEffectTransitionType::SOFT);
            self.engine_off_effects.borrow_mut().stop_all_effects(VisualEffectTransitionType::HARD);
        } else {
            self.engine_on_effects.borrow_mut().stop_all_effects(VisualEffectTransitionType::HARD);
            self.engine_off_effects.borrow_mut().start_all_effects(VisualEffectTransitionType::SOFT);
        }
    }

    /// The instance data in `heli_data`, mutable; panics when null, as the original crashes.
    fn hd_mut(&self) -> std::cell::RefMut<'_, HeliData> {
        std::cell::RefMut::map(self.heli_data.borrow_mut(), |h| {
            h.as_deref_mut().expect("cSC4Helicopter +0x3b0 HELI_DATA")
        })
    }

    /// Sets up the physics of the instance at `pos`, using the instance data passed in (the same as `heli_data`). Part `position` goes to pos * (1.0 / 0.3), the other parts to pos. Then come identity resets, the two part chains, `start_position` and `start_altitude` set from the x and z values as shorts, and `set_helicopter_state(0)`.
    /// Next are the state words and the rotation of the angles (`angular_rate`, `horizontal_speed`, `vector_194`) into part `local_transform`. Scaled by the type data, the rotation also goes into part `set_transform`, and both are translated to the position `set_transform`. Finally, the transform of part `set_transform` is set, and when the controls are
    /// absent, the `controls` are created zeroed.
    pub fn physics_init<H: HeliHost + ?Sized>(&self, this: &H, pos: &Vector3) {
        {
            let mut hd = self.hd_mut();
            let s = divss(K_ONE, K_0_3);
            let p = hd.part_mut(0xa0);
            p.position = Vector3 { x: mulss(pos.x, s), y: mulss(pos.y, s), z: mulss(s, pos.z) };
            transform_reset(&mut p.local_transform);
            let p = hd.part_mut(0x98);
            p.position = *pos;
            transform_reset(&mut p.local_transform);
            transform_reset(&mut hd.part_mut(0xc8).local_transform);
            transform_reset(&mut hd.part_mut(0xd0).local_transform);
            let p = hd.part_mut(0xd8);
            p.position = *pos;
            transform_reset(&mut p.local_transform);
            let p = hd.part_mut(0xa8);
            p.position = *pos;
            transform_reset(&mut p.local_transform);
            hd.part_mut(0xb0).position = *pos;
            transform_reset(&mut hd.transform_24);
            hd.part_mut(0xe0).position = *pos;
            hd.part_mut(0xb8).position = *pos;
            transform_reset(&mut hd.transform_5c);
            let v = hd.part(0xb0).position;
            hd.part_mut(0xc0).position = v;
            let chain: [(HeliPartSlot, Option<HeliPartSlot>); 10] = [
                (0xa0, Some(0xb0)),
                (0xb0, Some(0xb8)),
                (0xb8, Some(0xc0)),
                (0xc0, Some(0xa8)),
                (0xa8, Some(0xc8)),
                (0xc8, Some(0xd0)),
                (0xd0, Some(0x98)),
                (0x98, Some(0xd8)),
                (0xd8, Some(0xe0)),
                (0xe0, None),
            ];
            for (slot, next) in chain {
                hd.part_mut(slot).next_a = next;
            }
            for (slot, next) in chain {
                hd.part_mut(slot).next_b = next;
            }
            // Truncates the float toward zero to an integer, keeps its low 16 bits as a signed value, and converts back to float.
            let short = |f: f32| {
                let i =
                    if f.is_nan() || f >= 2147483648.0 || f < -2147483648.0 { i32::MIN } else { f.trunc_sat::<i32>() };
                f32::from(i.trunc::<i16>())
            };
            let x = short(pos.x);
            hd.start_x_short_b = x;
            hd.start_x_short_a = x;
            let z = short(pos.z);
            hd.start_z_short_b = z;
            hd.start_z_short_a = z;
            hd.facing_x = 0.0;
            hd.facing_y = 0.0;
            hd.facing_z = 1.0;
        }
        self.set_helicopter_state(this, 0);
        let (f78, f7c) = {
            let mut hd = self.hd_mut();
            let td = *hd.type_data;
            hd.word_180 = 1;
            hd.rotor_speed = 0.0;
            hd.words_1f0[0] = 0;
            hd.pitch = 0.0;
            hd.word_158 = 0;
            hd.horizontal_speed = 0.0;
            hd.mass = td.mass;
            hd.mass_114 = td.mass;
            hd.word_188 = 0;
            hd.roll = 0.0;
            hd.word_140 = 0;
            hd.yaw = 0.0;
            hd.timer_138 = 0;
            hd.flag_174 = 1;
            hd.type_data_int_f8 = td.value_4c;
            hd.mass_208 = td.mass_40;
            hd.state1_time = 0.0;
            hd.progress_ratio = 0.0;
            hd.word_fc = 0;
            hd.word_178 = 0;
            hd.word_17c = 0;
            hd.height_over_ground = 0.0;
            hd.vertical_sign = 0;
            hd.word_200 = 0;
            hd.word_204 = 0;
            hd.words_1f0 = [17, 1, 1, 0];
            hd.flags |= 3;
            hd.vertical_speed = 0.0;
            hd.ground_height_18c = 0.0;
            hd.ground_height_190 = 0.0;
            hd.velocity = Vector3::default();
            hd.height = 0.0;
            hd.angular_rate = Vector3::default();
            hd.speed = 0.0;
            (td.roll_visual_scale, td.pitch_visual_scale)
        };
        let position = this.heli_position();
        let t = {
            let mut hd = self.hd_mut();
            let (a, b, c) = (hd.yaw, hd.pitch, hd.roll);
            let m1 = angles_matrix(mulss(a, K_DECIDEG_TO_RAD), mulss(b, K_DECIDEG_TO_RAD), mulss(c, K_DECIDEG_TO_RAD));
            let m2 = angles_matrix(
                mulss(a, K_DECIDEG_TO_RAD),
                mulss(mulss(b, K_DECIDEG_TO_RAD), f7c),
                mulss(mulss(K_DECIDEG_TO_RAD, c), f78),
            );
            let p = hd.part_mut(0xa0);
            for (t, m) in [(&mut p.local_transform, m1), (&mut p.set_transform, m2)] {
                t.rot = m;
                t.flags |= 4;
                t.generation = t.generation.wrapping_add(1);
                t.trans_scale[0] = position.x;
                t.trans_scale[1] = position.y;
                t.trans_scale[2] = position.z;
                t.flags |= 1;
                t.generation = t.generation.wrapping_add(1);
            }
            p.set_transform.clone()
        };
        this.heli_set_transform(&t);
        let mut c = self.controls.borrow_mut();
        if c.is_none() {
            *c = Some(Box::new(HeliControl::default()));
        }
    }

    /// Frees the ten parts, the type data and the instance data (clearing its slot), then clears the controls slot.
    pub fn physics_shutdown(&self) {
        *self.heli_data.borrow_mut() = None;
        *self.controls.borrow_mut() = None;
    }

    /// Initializes the helicopter. Returns true at once when the occupant is already initialized. Otherwise it runs the aircraft init, stops the base reg effects `helicoptermissle` and `ufolaser` (hard), and clears the stored call number.
    /// Without a start position, the position moves back by the `fx_00_helipad` reg point of the res model ([`helipad_offset`]) and is stored as the start position. Otherwise the start position is the position. Then the start altitude is its y, `init_instance(0)`, `physics_init` runs with the helicopter data and position, and the
    /// orientation is set from the heading.
    /// The searchlight effect is the reg effect `fx_00_searchlight`. The effects manager creates `copter_spotlight`, `heli_closetoground` and `aircraftindicate`. The spotlight aim is (0, -1, 1) / sqrt(2) and the spotlight position is the start position.
    /// With a model, both reg effect sets get it. `fx_00_rotor` goes on `helibladestill`/`heliblade`, or `mheli...` when the occupant group is 0x4307. Then it updates, and the engine-off set starts (hard). Returns true.
    pub fn init(&self, this: &dyn HelicopterClass) -> bool {
        let a = this.automaton();
        if a.occ.is_initialized() {
            return true;
        }
        this.aircraft().init(this.as_class());
        let hard = VisualEffectTransitionType::HARD;
        a.reg_effects.borrow_mut().stop_named_effects(&EngineString::from_str("helicoptermissle"), hard);
        a.reg_effects.borrow_mut().stop_named_effects(&EngineString::from_str("ufolaser"), hard);
        self.put_going_home(0);
        if self.has_start_position() == 0 {
            let model = a.reg_effects.borrow().get_model();
            if let Some(res) = model.and_then(|m| m.get_res_model()) {
                let v = res_model_reg_points(&*res, "fx_00_helipad");
                a.position.set(helipad_position(v.as_deref(), a.orientation.get(), a.position.get()));
            }
            self.put_start_position(a.position.get());
        } else {
            a.position.set(self.start_position());
        }
        self.put_start_altitude(a.position.get().y);
        self.init_instance(this, 0);
        self.physics_init(this, &a.position.get());
        let o = a.orientation.get();
        this.set_orientation(&[o.x, o.y, o.z]);
        *self.searchlight_effect.borrow_mut() = this.find_reg_effect(&EngineString::from_str("fx_00_searchlight"));
        let em = ctx().effects_manager();
        // AutoRefCount: the old effect is released (slot = 0) before CreateVisualEffect
        // writes the new one into the slot.
        let create = |slot: &RefCell<Option<Rc<dyn VisualEffectInterface>>>, name: &str| {
            drop(slot.borrow_mut().take());
            let mut out = None;
            em.create_visual_effect_by_name(name, &mut out);
            *slot.borrow_mut() = out;
        };
        create(&self.spotlight_effect, "copter_spotlight");
        let inv_root = divss(K_ONE, f32::from_bits(0x3fb5_04f3));
        self.put_spotlight_aim(Vector3 { x: mulss(0.0, inv_root), y: -inv_root, z: inv_root });
        self.put_spotlight_position(self.start_position());
        create(&self.close_to_ground_effect, "heli_closetoground");
        create(&self.aircraft_indicate_effect, "aircraftindicate");
        let first = match a.models.borrow().first() {
            Some(m) => m.clone(),
            None => return true,
        };
        let first: Rc<dyn ModelInstanceInterface> = first;
        self.engine_off_effects.borrow_mut().set_model(Some(&first));
        self.engine_on_effects.borrow_mut().set_model(Some(&first));
        let military = this.as_occupant().expect("AsOccupant").is_occupant_group(0x4307);
        let (still, blade) = if military { ("mhelibladestill", "mheliblade") } else { ("helibladestill", "heliblade") };
        let rotor = EngineString::from_str("fx_00_rotor");
        self.engine_off_effects.borrow_mut().add_reg_effect(&rotor, &EngineString::from_str(still));
        self.engine_off_effects.borrow_mut().update();
        self.engine_on_effects.borrow_mut().add_reg_effect(&rotor, &EngineString::from_str(blade));
        self.engine_on_effects.borrow_mut().update();
        self.engine_off_effects.borrow_mut().start_all_effects(hard);
        true
    }

    /// Shuts the helicopter down. A claimed position (the goal not the invalid vector, within 0.0001) is removed from the claimed positions and the goal is set to the invalid vector. Then the aircraft shutdown
    /// runs.
    /// The effects `searchlight_effect`, `spotlight_effect`, `close_to_ground_effect` and `aircraft_indicate_effect` are stopped (hard) and released. Both reg effect sets stop all effects (hard) and shut down,
    /// then `physics_shutdown` runs. Returns the aircraft's result.
    pub fn shutdown(&self, this: &dyn HelicopterClass) -> bool {
        let a = this.automaton();
        let p = a.destination.get();
        if !vec_near(p, K_INVALID_VECTOR) {
            CLAIMED_POSITIONS.with(|l| {
                let mut l = l.borrow_mut();
                let kept: LinkedList<Vector3> =
                    std::mem::take(&mut *l).into_iter().filter(|e| !vec_near(*e, p)).collect();
                *l = kept;
            });
            a.destination.set(K_INVALID_VECTOR);
        }
        let r = this.aircraft().shutdown(this.as_class());
        let hard = VisualEffectTransitionType::HARD;
        for slot in [
            &self.searchlight_effect,
            &self.spotlight_effect,
            &self.close_to_ground_effect,
            &self.aircraft_indicate_effect,
        ] {
            let e = slot.borrow().clone();
            if let Some(e) = e {
                e.stop(hard);
                *slot.borrow_mut() = None;
            }
        }
        for fx in [&self.engine_off_effects, &self.engine_on_effects] {
            let mut fx = fx.borrow_mut();
            fx.stop_all_effects(hard);
            fx.shutdown();
        }
        self.physics_shutdown();
        r
    }

    /// Writes version 1 as a 16-bit value, then the aircraft data and, when that succeeds, the start position. Returns true when the stream has no error.
    pub fn write(&self, this: &dyn HelicopterClass, os: &dyn OStream) -> bool {
        os.set_uint16(1);
        if this.aircraft().write(this.as_class(), os) {
            ::av_lib::load_save_help::write_s3d_vector3(os, &self.start_position());
        }
        !os.get_error()
    }
}

/// Parallel and opposite thresholds (0.9999 and -0.9999) for the spotlight aim test.
const K_0_9999: f32 = f32::from_bits(0x3f7f_f972);
/// Axis-length epsilon 9.999999e-9 (deliberately not 1e-8).
const K_AXIS_EPS: f32 = f32::from_bits(0x322b_cc76);
/// Float constants 0.025, 0.2 and 0.4.
const K_0_025: f32 = f32::from_bits(0x3ccc_cccd);
const K_0_2: f32 = f32::from_bits(0x3e4c_cccd);
const K_0_4: f32 = f32::from_bits(0x3ecc_cccd);

/// `v < lo ? lo : hi < v ? hi : v`, the clamp the `AI_Control`* bodies inline (a NaN `v` stays).
fn clampf(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if hi < v {
        hi
    } else {
        v
    }
}

/// Rotation quaternion (x, y, z, w) from unit `a` to unit `b`, used by the spotlight aim. Parallel (dot >= 0.9999): identity. Opposite (dot <= -0.9999): 180 degrees about an axis chosen from `a` alone. Otherwise: the normalized cross product times sqrt((1 - dot) / 2), with w = sqrt((1 + dot) / 2).
fn quat_from_to(a: Vector3, b: Vector3) -> (f32, f32, f32, f32) {
    let dot = addss(addss(mulss(a.x, b.x), mulss(a.y, b.y)), mulss(a.z, b.z));
    if dot >= K_0_9999 {
        return (0.0, 0.0, 0.0, 1.0);
    }
    if dot <= -K_0_9999 {
        let mut axis_x = a.x;
        let xy_len_sq = addss(mulss(axis_x, axis_x), mulss(a.y, a.y));
        let small = xy_len_sq < K_AXIS_EPS;
        let neg_z = -a.z;
        if !small {
            axis_x = -a.y;
        }
        let pick_x = if small { 0.0 } else { a.x };
        let pick_z = if small { neg_z } else { 0.0 };
        let inv_len =
            divss(K_ONE, sqrtss(addss(addss(mulss(pick_z, pick_z), mulss(pick_x, pick_x)), mulss(axis_x, axis_x))));
        return (mulss(pick_z, inv_len), mulss(pick_x, inv_len), mulss(inv_len, axis_x), 0.0);
    }
    let cx = subss(mulss(a.y, b.z), mulss(a.z, b.y));
    let cy = subss(mulss(a.z, b.x), mulss(b.z, a.x));
    let cz = subss(mulss(b.y, a.x), mulss(b.x, a.y));
    let n = divss(K_ONE, sqrtss(addss(addss(mulss(cx, cx), mulss(cy, cy)), mulss(cz, cz))));
    let s = sqrtss(mulss(subss(1.0, dot), 0.5));
    let w = sqrtss(mulss(addss(dot, 1.0), 0.5));
    (mulss(mulss(cx, n), s), mulss(mulss(cy, n), s), mulss(mulss(n, cz), s), w)
}

/// Calls the base automaton's model loading directly, not through dispatch, which would loop back here.
fn automaton_load_models(this: &dyn AutomatonClass) -> bool {
    this.automaton().load_models(this)
}

impl Helicopter {
    /// Delegates to the base automaton's model loading.
    pub fn load_models(&self, this: &dyn HelicopterClass) -> bool {
        automaton_load_models(this.as_class())
    }

    /// Returns the helicopter's model resource instance: `0x10c10000`.
    pub fn get_model_resource_instance(&self) -> u32 {
        0x10c1_0000
    }

    /// `HELI_DATA`, shared; panics when null, as the original crashes.
    fn hd(&self) -> std::cell::Ref<'_, HeliData> {
        std::cell::Ref::map(self.heli_data.borrow(), |h| h.as_deref().expect("cSC4Helicopter +0x3b0 HELI_DATA"))
    }

    /// The controls; panics when null, as the original crashes.
    fn ctl_mut(&self) -> std::cell::RefMut<'_, HeliControl> {
        std::cell::RefMut::map(self.controls.borrow_mut(), |c| {
            c.as_deref_mut().expect("cSC4Helicopter +0x3b8 controls")
        })
    }

    /// The tail every `AI_Control`* shares: `pitch_angle` = clamp(type `pitch_limit` * 0.025 *
    /// `engine_on` * `pitch`, +-type `pitch_max`) and `roll_angle` = clamp(0.025 * type `roll_rate`
    /// * `roll`, +-type `roll_max`).
    fn set_attitude(&self, pitch: f32, roll: f32) {
        let mut hd = self.hd_mut();
        let td = *hd.type_data;
        let pitch_val = mulss(mulss(mulss(td.pitch_control_gain, K_0_025), hd.progress_ratio), pitch);
        hd.pitch = clampf(pitch_val, -td.max_pitch_angle, td.max_pitch_angle);
        let roll_val = mulss(mulss(K_0_025, td.roll_control_gain), roll);
        hd.roll = clampf(roll_val, -td.max_roll_angle, td.max_roll_angle);
    }

    /// Reads a 16-bit version; versions above 1 fail. Then reads the aircraft data and, when that succeeds, the start position and sets the position-set flag to 1. Returns true when the stream has
    /// no error.
    pub fn read(&self, this: &dyn HelicopterClass, is: &dyn IStream) -> bool {
        let mut l34 = 0u16;
        is.get_uint16(&mut l34);
        if l34 > 1 {
            return false;
        }
        if this.aircraft().read(this.as_class(), is) {
            let mut v = self.start_position();
            ::av_lib::load_save_help::read_s3d_vector3(is, &mut v);
            self.put_start_position(v);
            self.put_has_start_position(1);
        }
        !is.get_error()
    }

    /// Picks a random spot in the city: x in [0, `SizeX`) and z in [0, `SizeZ`), with sizes `CellWidth` * `CellCount` as a float. The y is the larger of its altitude + 100 and from.y. `dir` is the spot minus `from`, normalized when its length is > 0.
    pub fn get_new_direction<H: HeliHost + ?Sized>(&self, this: &H, from: &Vector3, dir: &mut Vector3) {
        let cells_x = this.heli_cell_count_x().to_f32_lossy();
        let size_x = mulss(this.heli_cell_width_x(), cells_x);
        let cells_z = this.heli_cell_count_z().to_f32_lossy();
        let size_z = mulss(this.heli_cell_width_z(), cells_z);
        dir.x = this.heli_random_range(0.0, f64::from(size_x)).to_f32_lossy();
        dir.z = this.heli_random_range(0.0, f64::from(size_z)).to_f32_lossy();
        let ground_y = this.heli_altitude(dir);
        let from_y = from.y;
        let min_y = addss(ground_y, 100.0);
        let y = if min_y > from_y { min_y } else { from_y };
        let dx = subss(dir.x, from.x);
        let dy = subss(y, from.y);
        let dz = subss(dir.z, from.z);
        *dir = Vector3 { x: dx, y: dy, z: dz };
        let len = sqrtss(addss(addss(mulss(dx, dx), mulss(dy, dy)), mulss(dz, dz)));
        if len > 0.0 {
            let inv_len = divss(K_ONE, len);
            *dir = Vector3 { x: mulss(dx, inv_len), y: mulss(dy, inv_len), z: mulss(dz, inv_len) };
        }
    }

    /// Only applies when the helicopter is self-controlling. x is drawn from [`SizeX` * 0.5, `SizeX` * 3 * 0.25] and z the same way with `SizeZ`. y is the altitude + 200. `get_new_direction` runs from there; its direction is discarded, but the random draws still happen. Then the position is set and the function returns true.
    pub fn place_self<H: HeliHost + ?Sized>(&self, this: &H) -> bool {
        if !this.heli_self_controlling() {
            return false;
        }
        let mut l80 = Vector3::default();
        let mut l64 = Vector3::default();
        let cells_x = this.heli_cell_count_x().to_f32_lossy();
        let size_x = mulss(this.heli_cell_width_x(), cells_x);
        let cells_z = this.heli_cell_count_z().to_f32_lossy();
        let size_z = mulss(this.heli_cell_width_z(), cells_z);
        l80.x = this
            .heli_random_range(f64::from(mulss(size_x, 0.5)), f64::from(mulss(mulss(size_x, 3.0), 0.25)))
            .to_f32_lossy();
        l80.z = this
            .heli_random_range(f64::from(mulss(0.5, size_z)), f64::from(mulss(mulss(size_z, 3.0), 0.25)))
            .to_f32_lossy();
        l80.y = addss(this.heli_altitude(&l80), 200.0);
        this.heli_get_new_direction(&l80, &mut l64);
        this.heli_set_position(&[l80.x, l80.y, l80.z]);
        true
    }

    /// Moves the controls toward rest. The collective, pitch and roll move toward 0 and the yaw toward -100. Each step is clamped to ±`rate` * 100, with the pitch stored negated. Then the shared
    /// attitude update runs.
    pub fn ai_control_reset(&self, rate: f32) {
        let (roll_new, pitch_step) = {
            let mut c = self.ctl_mut();
            let scaled_rate = mulss(rate, 100.0);
            let roll_old = c.roll_control;
            let pitch_old = c.pitch_control;
            let roll_err = subss(0.0, roll_old);
            let neg_step = -scaled_rate;
            let roll_new = addss(clampf(roll_err, neg_step, scaled_rate), roll_old);
            let pitch_target = addss(pitch_old, 0.0);
            let pitch_step = subss(clampf(pitch_target, neg_step, scaled_rate), pitch_old);
            let yaw_err = subss(0.0, c.yaw_control);
            let yaw_new = addss(c.yaw_control, clampf(yaw_err, neg_step, scaled_rate));
            let coll_err = subss(-100.0, c.collective);
            let coll_new = addss(c.collective, clampf(coll_err, neg_step, scaled_rate));
            c.roll_control = roll_new;
            c.pitch_control = -pitch_step;
            c.yaw_control = yaw_new;
            c.collective = coll_new;
            (roll_new, pitch_step)
        };
        self.set_attitude(pitch_step, roll_new);
    }

    /// Moves the collective by half the error between `altitude` and the predicted height: position y plus half the vertical speed (`velocity` * 0.3). The step is clamped to ±`rate` * 100, and the result is clamped to [-150, 100].
    pub fn ai_control_hover<H: HeliHost + ?Sized>(&self, this: &H, altitude: f32, rate: f32) {
        let vert_speed = mulss(self.hd().velocity.y, K_0_3);
        let f78 = this.heli_position().y;
        let alt_err = subss(divss(subss(altitude, addss(mulss(vert_speed, 0.5), f78)), 10.0), vert_speed);
        let mut c = self.ctl_mut();
        let coll_old = c.collective;
        let coll_adj = addss(mulss(alt_err, 0.5), coll_old);
        let step_max = mulss(rate, 100.0);
        let coll_delta = subss(coll_adj, coll_old);
        let neg_max = -step_max;
        let coll_sum = addss(clampf(coll_delta, neg_max, step_max), coll_old);
        c.collective = clampf(coll_sum, -150.0, 100.0);
    }

    /// State 0 moves to 4. State 4 moves to 1 once the rotor speed reaches 400 and the vertical speed is > 0.
    pub fn ai_start_engine<H: HeliHost + ?Sized>(&self, this: &H) {
        let (state, rotor, vy) = {
            let hd = self.hd();
            (hd.state, hd.rotor_speed, hd.velocity.y)
        };
        if state == 0 {
            self.set_helicopter_state(this, 4);
            return;
        }
        if state == 4 && rotor >= 400.0 && vy > 0.0 {
            self.set_helicopter_state(this, 1);
        }
    }

    /// Does nothing without the searchlight. The source transform is read into an identity transform and turns `kDefaultSpotlightAim`. q1 is that turn. q2 is the turn from the aim to `target` minus the source position. q = q1 + (q2 - q1) * min(2 * `t`, 1), with q2 negated when the dot is < 0, then normalized.
    /// The spotlight aim is q applied to the aim, then through part `local_transform`'s rotation, transposed.
    pub fn ai_aim_spotlight(&self, target: &Vector3, t: f32) {
        let eff = self.searchlight_effect.borrow().clone();
        let Some(eff) = eff else { return };
        let mut xf = transform_identity();
        eff.get_source_transform(&mut xf);
        let a = K_DEFAULT_SPOTLIGHT_AIM;
        let r = xf.rot.rows;
        let row1_dot = addss(addss(mulss(r[1].x, a.x), mulss(r[1].y, a.y)), mulss(r[1].z, a.z));
        let row0_dot = addss(mulss(r[0].z, a.z), addss(mulss(r[0].y, a.y), mulss(r[0].x, a.x)));
        let row2_dot = addss(mulss(r[2].z, a.z), addss(mulss(r[2].y, a.y), mulss(r[2].x, a.x)));
        let inv_b_norm = divss(
            K_ONE,
            sqrtss(addss(addss(mulss(row0_dot, row0_dot), mulss(row1_dot, row1_dot)), mulss(row2_dot, row2_dot))),
        );
        let b1 =
            Vector3 { x: mulss(inv_b_norm, row0_dot), y: mulss(row1_dot, inv_b_norm), z: mulss(inv_b_norm, row2_dot) };
        let (q1_x, q1_y, q1_z, q1_w) = quat_from_to(a, b1);
        let dx = subss(target.x, xf.trans_scale[0]);
        let dy = subss(target.y, xf.trans_scale[1]);
        let dz = subss(target.z, xf.trans_scale[2]);
        let inv_dist = divss(K_ONE, sqrtss(addss(addss(mulss(dx, dx), mulss(dy, dy)), mulss(dz, dz))));
        let b2 = Vector3 { x: mulss(dx, inv_dist), y: mulss(dy, inv_dist), z: mulss(inv_dist, dz) };
        let (mut q2_x, mut q2_y, mut q2_z, mut q2_w) = quat_from_to(a, b2);
        let two_t = addss(t, t);
        let blend_t = if 1.0 < two_t { 1.0 } else { two_t };
        let d = addss(mulss(q1_w, q2_w), addss(addss(mulss(q1_x, q2_x), mulss(q1_y, q2_y)), mulss(q1_z, q2_z)));
        if d < 0.0 {
            (q2_x, q2_y, q2_z, q2_w) = (-q2_x, -q2_y, -q2_z, -q2_w);
        }
        let lerp_x = addss(mulss(subss(q2_x, q1_x), blend_t), q1_x);
        let lerp_y = addss(mulss(subss(q2_y, q1_y), blend_t), q1_y);
        let lerp_z = addss(mulss(subss(q2_z, q1_z), blend_t), q1_z);
        let lerp_w = addss(mulss(subss(q2_w, q1_w), blend_t), q1_w);
        let n2 = addss(addss(mulss(lerp_x, lerp_x), mulss(lerp_y, lerp_y)), mulss(lerp_z, lerp_z));
        let inv_len = divss(1.0, sqrtss(addss(mulss(lerp_w, lerp_w), n2)));
        let qw = mulss(lerp_w, inv_len);
        let qy = mulss(lerp_y, inv_len);
        let qx = mulss(lerp_x, inv_len);
        let qz = mulss(lerp_z, inv_len);
        let two_qx = addss(qx, qx);
        let xx = mulss(qx, two_qx);
        let yx = mulss(qy, two_qx);
        let zx = mulss(qz, two_qx);
        let wx = mulss(two_qx, qw);
        let two_qy = addss(qy, qy);
        let yy = mulss(qy, two_qy);
        let zy = mulss(qz, two_qy);
        let wy = mulss(two_qy, qw);
        let two_qz = addss(qz, qz);
        let zz = mulss(qz, two_qz);
        let wz = mulss(two_qz, qw);
        let m = [
            [subss(1.0, addss(yy, zz)), subss(yx, wz), addss(zx, wy)],
            [addss(wz, yx), subss(1.0, addss(zz, xx)), subss(zy, wx)],
            [subss(zx, wy), addss(zy, wx), subss(1.0, addss(yy, xx))],
        ];
        let row = |m: [f32; 3]| addss(addss(mulss(m[1], a.y), mulss(m[0], a.x)), mulss(m[2], a.z));
        let (aim_x, aim_y, aim_z) = (row(m[0]), row(m[1]), row(m[2]));
        self.put_spotlight_aim(Vector3 { x: aim_x, y: aim_y, z: aim_z });
        let p = self.hd().part(0xa0).local_transform.rot.rows;
        let out_x = addss(addss(mulss(p[0].x, aim_x), mulss(p[1].x, aim_y)), mulss(p[2].x, aim_z));
        let out_y = addss(addss(mulss(p[0].y, aim_x), mulss(p[1].y, aim_y)), mulss(p[2].y, aim_z));
        let out_z = addss(addss(mulss(aim_x, p[0].z), mulss(aim_y, p[1].z)), mulss(aim_z, p[2].z));
        self.put_spotlight_aim(Vector3 { x: out_x, y: out_y, z: out_z });
    }

    /// Steers toward the horizontal `delta`. With zero `delta`, the controls relax toward 0. When moving faster than 2 (speed `velocity` / `vector_194` * 0.3) and across `delta` (|cos| < 0.4), it brakes against the body-frame speed.
    /// Otherwise it turns by the heading (orientation heading turned by `yaw` tenths of a degree / 4 about y) against `delta`, and pitches by the speed error (`dist` / `time` minus the speed along the heading). Steps are clamped to ±`rate` * 100, then the shared attitude update
    /// runs.
    pub fn ai_control_move_xz<H: HeliHost + ?Sized>(&self, this: &H, delta: &Vector3, time: f32, rate: f32) {
        let dx = delta.x;
        let dx_sq = mulss(dx, dx);
        let dz_sq = mulss(delta.z, delta.z);
        let dist = sqrtss(addss(addss(dx_sq, mulss(delta.y, delta.y)), dz_sq));
        let (roll_out, yaw_out, m_yz);
        if dist > 0.0 {
            let one = K_ONE;
            let inv_len = divss(one, sqrtss(addss(addss(dx_sq, 0.0), dz_sq)));
            let zx = mulss(inv_len, 0.0);
            let f120 = self.hd().angular_rate.y;
            let (sn, cs) = sincosf(mulss(mulss(mulss(f120, K_DECIDEG_TO_RAD), 0.5), 0.5));
            let axis_x = mulss(0.0, sn);
            let cs2 = mulss(cs, cs);
            let axis_sq = mulss(axis_x, axis_x);
            let inv_quat = divss(1.0, sqrtss(addss(addss(addss(mulss(sn, sn), axis_sq), axis_sq), cs2)));
            let qx = mulss(axis_x, inv_quat);
            let qw = mulss(cs, inv_quat);
            let qy = mulss(inv_quat, sn);
            let two_qx = addss(qx, qx);
            let xx = mulss(qx, two_qx);
            let yx = mulss(qy, two_qx);
            let wx = mulss(two_qx, qw);
            let two_qy = addss(qy, qy);
            let yy = mulss(qy, two_qy);
            let xy = mulss(qx, two_qy);
            let wy = mulss(two_qy, qw);
            let m00 = subss(1.0, addss(yy, xx));
            let m10 = subss(yx, wx);
            let m02 = addss(xx, wy);
            let m20 = subss(xx, wy);
            let m12 = addss(xy, wx);
            let o = this.heli_orientation();
            let (hx, hy, hz) = (o.x, o.y, o.z);
            let (vx, vz) = {
                let hd = self.hd();
                (hd.velocity.x, hd.velocity.z)
            };
            let vx_s = mulss(vx, K_0_3);
            let vz_s = mulss(vz, K_0_3);
            let vz_sq = mulss(vz_s, vz_s);
            let speed_h = sqrtss(addss(addss(mulss(vx_s, vx_s), 0.0), vz_sq));
            let (ux, uy, uz);
            if speed_h > 0.0 {
                let inv_speed = divss(one, speed_h);
                ux = mulss(vx_s, inv_speed);
                uy = mulss(0.0, inv_speed);
                uz = mulss(vz_s, inv_speed);
            } else {
                uz = vz_s;
                uy = 0.0;
                ux = vx_s;
            }
            let bx = mulss(dx, inv_len);
            let bz = mulss(delta.z, inv_len);
            if speed_h > 2.0 && addss(addss(mulss(bx, ux), mulss(zx, uy)), mulss(bz, uz)).abs() < K_0_4 {
                let (r, scale) = {
                    let hd = self.hd();
                    let x = &hd.part(0xa0).local_transform;
                    (x.rot.rows, x.trans_scale[3])
                };
                let fwd_x = addss(addss(mulss(r[0].x, vx_s), mulss(r[1].x, 0.0)), mulss(r[2].x, vz_s));
                let fwd_y = addss(addss(mulss(r[0].z, vx_s), mulss(0.0, r[1].z)), mulss(r[2].z, vz_s));
                let fwd_z = divss(one, scale);
                let rx = mulss(fwd_x, fwd_z);
                let ry = mulss(fwd_z, fwd_y);
                let (az, vy2) = {
                    let mut c = self.ctl_mut();
                    let rz = mulss(rx, 10.0);
                    let ex = mulss(rate, 100.0);
                    let ey = c.roll_control;
                    let ez = c.pitch_control;
                    let ax = subss(rz, ey);
                    let ay = -ex;
                    let az = addss(clampf(ax, ay, ex), ey);
                    let vx2 = subss(ez, mulss(ry, 10.0));
                    let vy2 = subss(clampf(vx2, ay, ex), ez);
                    let vz2 = c.yaw_control;
                    let lim = subss(-rx, vz2);
                    let dot_b = addss(clampf(lim, ay, ex), vz2);
                    c.roll_control = az;
                    c.pitch_control = -vy2;
                    c.yaw_control = dot_b;
                    (az, vy2)
                };
                self.set_attitude(vy2, az);
                return;
            }
            let target_v = addss(addss(mulss(m00, hx), mulss(m10, hy)), mulss(m02, hz));
            let scale_v = addss(addss(mulss(m20, hx), mulss(m12, hy)), mulss(m00, hz));
            let sx = divss(one, sqrtss(addss(addss(mulss(target_v, target_v), 0.0), mulss(scale_v, scale_v))));
            let sy = mulss(target_v, sx);
            let sz = mulss(0.0, sx);
            let speed_err = mulss(sx, scale_v);
            let pitch_err = subss(mulss(bz, sz), mulss(zx, speed_err));
            let yaw_err = subss(mulss(bx, speed_err), mulss(bz, sy));
            let roll_err = subss(mulss(zx, sy), mulss(bx, sz));
            let pitch_step = addss(mulss(pitch_err, pitch_err), mulss(yaw_err, yaw_err));
            let roll_step = addss(mulss(bx, sy), mulss(zx, sz));
            let yaw_step = addss(mulss(roll_err, roll_err), pitch_step);
            let pitch_clamped = addss(mulss(bz, speed_err), roll_step);
            let roll_clamped = addss(addss(mulss(sy, ux), mulss(sz, uy)), mulss(speed_err, uz));
            let yaw_clamped = sqrtss(yaw_step);
            let pitch_out = mulss(roll_clamped, speed_h);
            // Pitch step toward the speed error, clamped to [-10 * a, (1 - b) * 50] and to [-100, 100], where a and b are the intermediate values computed above.
            let speed_step = || {
                let k2 = mulss(subss(1.0, yaw_clamped), 50.0);
                let m_xx = subss(divss(dist, time), pitch_out);
                let m_xy = mulss(pitch_out, -10.0);
                let m_yx = subss(mulss(m_xx, K_0_2), self.ctl_mut().pitch_control);
                let m_yy = clampf(m_yx, m_xy, k2);
                clampf(m_yy, -100.0, 100.0)
            };
            // L1006f10f1: only with the turn not ahead (v91 <= 0).
            let behind = || {
                if speed_h < 5.0 {
                    speed_step()
                } else if pitch_out > 5.0 {
                    clampf(mulss(pitch_out, -10.0), -100.0, 100.0)
                } else {
                    0.0
                }
            };
            if yaw_err > 0.0 {
                if pitch_clamped > 0.0 {
                    roll_out = mulss(-10.0, yaw_clamped);
                    yaw_out = mulss(20.0, yaw_clamped);
                    m_yz = speed_step();
                } else {
                    roll_out = -10.0;
                    yaw_out = 20.0;
                    m_yz = behind();
                }
            } else if pitch_clamped > 0.0 {
                roll_out = mulss(10.0, yaw_clamped);
                yaw_out = mulss(-20.0, yaw_clamped);
                m_yz = speed_step();
            } else {
                roll_out = 10.0;
                yaw_out = -20.0;
                m_yz = behind();
            }
        } else {
            roll_out = 0.0;
            m_yz = 0.0;
            yaw_out = 0.0;
        }
        // L1006f11a0
        let (tgt_z, err_y) = {
            let mut c = self.ctl_mut();
            let m_zx = mulss(rate, 100.0);
            let m_zy = c.roll_control;
            let m_zz = c.pitch_control;
            let tgt_x = subss(roll_out, m_zy);
            let tgt_y = -m_zx;
            let tgt_z = addss(clampf(tgt_x, tgt_y, m_zx), m_zy);
            let err_x = addss(m_yz, m_zz);
            let err_y = subss(clampf(err_x, tgt_y, m_zx), m_zz);
            let err_z = subss(yaw_out, c.yaw_control);
            let step = addss(c.yaw_control, clampf(err_z, tgt_y, m_zx));
            c.roll_control = tgt_z;
            c.pitch_control = -err_y;
            c.yaw_control = clampf(step, -100.0, 100.0);
            (tgt_z, err_y)
        };
        self.set_attitude(err_y, tgt_z);
    }

    /// Brakes against the body-frame horizontal speed (`velocity` / `vector_194` * 0.3, through part `local_transform`'s rotation transposed, over its scale). The pitch moves toward speed x * 10, the roll toward -(speed z * 10), and the yaw toward 0. Steps are clamped to ±`rate` * 100, with the roll stored
    /// negated. Then the shared attitude update runs.
    pub fn ai_control_maintain_position_xz(&self, rate: f32) {
        let (vx, vz, r, scale) = {
            let hd = self.hd();
            let x = &hd.part(0xa0).local_transform;
            (mulss(hd.velocity.x, K_0_3), mulss(K_0_3, hd.velocity.z), x.rot.rows, x.trans_scale[3])
        };
        let rx = addss(addss(mulss(r[0].x, vx), mulss(r[1].x, 0.0)), mulss(r[2].x, vz));
        let rz = addss(addss(mulss(vx, r[0].z), mulss(r[1].z, 0.0)), mulss(vz, r[2].z));
        let inv_scale = divss(K_ONE, scale);
        let pitch_in = mulss(rx, inv_scale);
        let roll_in = mulss(inv_scale, rz);
        let (roll_new, pitch_new) = {
            let mut c = self.ctl_mut();
            let pitch_scaled = mulss(pitch_in, 10.0);
            let clamp_lim = mulss(rate, 100.0);
            let roll_cur = c.roll_control;
            let pitch_cur = c.pitch_control;
            let roll_diff = subss(pitch_scaled, roll_cur);
            let neg_lim = -clamp_lim;
            let roll_new = addss(clampf(roll_diff, neg_lim, clamp_lim), roll_cur);
            let pitch_diff = subss(pitch_cur, mulss(roll_in, 10.0));
            let pitch_new = subss(clampf(pitch_diff, neg_lim, clamp_lim), pitch_cur);
            let neg_yaw = subss(0.0, c.yaw_control);
            let yaw_new = addss(c.yaw_control, clampf(neg_yaw, neg_lim, clamp_lim));
            c.roll_control = roll_new;
            c.pitch_control = -pitch_new;
            c.yaw_control = yaw_new;
            (roll_new, pitch_new)
        };
        self.set_attitude(pitch_new, roll_new);
    }

    /// The floor under the position, and under the position ahead by the speed (`velocity` * 0.3), is the larger of the terrain altitude and, when in bounds, the effect map 1 height
    /// (`MapLerpedHeight`).
    /// The target is the larger of the two floors and the start altitude + 20, lowered by at most 50 when above it. Then `ai_control_hover(target, rate)` runs.
    pub fn ai_control_lift_over_buildings<H: HeliHost + ?Sized>(&self, this: &H, rate: f32) {
        let maps = this.heli_effect_maps();
        let lerped = |x: f32, z: f32| {
            maps.as_ref().expect("cSC4EffectMaps null: the original crashes").map_lerped_height(1, x, z)
        };
        let mut l64 = this.heli_position();
        let in_bounds_here = this.heli_in_bounds(l64.x, l64.z);
        let alt_here = this.heli_altitude(&l64);
        let floor_here = if in_bounds_here { lerped(l64.x, l64.z) } else { alt_here };
        let lfc = if alt_here > floor_here { alt_here } else { floor_here };
        let (dvx, dvy, dvz) = {
            let hd = self.hd();
            (mulss(hd.velocity.x, K_0_3), mulss(hd.velocity.y, K_0_3), mulss(K_0_3, hd.velocity.z))
        };
        l64.x = addss(dvx, l64.x);
        l64.y = addss(dvy, l64.y);
        l64.z = addss(dvz, l64.z);
        let in_bounds_ahead = this.heli_in_bounds(l64.x, l64.z);
        let alt_ahead = this.heli_altitude(&l64);
        let lerp_ahead = if in_bounds_ahead { lerped(l64.x, l64.z) } else { alt_ahead };
        let floor_ahead = if alt_ahead > lerp_ahead { alt_ahead } else { lerp_ahead };
        let floor_all = if floor_ahead > lfc { floor_ahead } else { lfc };
        let start_y = self.start_position().y;
        let mut target_y = addss(if start_y > floor_all { start_y } else { floor_all }, 20.0);
        let pos_y = this.heli_position().y;
        if pos_y > target_y {
            let excess = subss(pos_y, target_y);
            let lowered = if excess < 50.0 { excess } else { 50.0 };
            target_y = subss(target_y, lowered);
        }
        self.ai_control_hover(this, target_y, rate);
    }

    /// From the position, finds the nearest crime automaton and the nearest prop within 20 from the crime simulator. With no prop, the automaton, if any, fades (`set_opacity(0, 0.2)`) and is pushed into state 7 with a 5000 timeout.
    /// Otherwise up to 5 props in turn get `set_state(1)`, looking for the nearest again after each. There is no return value. Only the position of `this` is read, so the function takes the host alone, and the `HeliHost` default method calls it.
    pub fn respond_to_crime_scene<H: HeliHost + ?Sized>(this: &H) {
        let cs = ctx().crime_sim();
        let pos = this.heli_position();
        let nearest_auto = cs.get_nearest_crime_sim(&pos, 20.0);
        let mut nearest_prop = cs.get_nearest_crime_prop(&pos, 20.0);
        let Some(_) = nearest_prop else {
            if let Some(a) = nearest_auto {
                a.set_opacity(0.0, K_0_2);
                a.push_state(7, None, 5000.0, true, 0, 0, None);
            }
            return;
        };
        for _ in 1..=5 {
            if let Some(p) = &nearest_prop {
                p.set_state(1);
            }
            nearest_prop = cs.get_nearest_crime_prop(&pos, 20.0);
            if nearest_prop.is_none() {
                return;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-02c: AI_PursueGoal and the flight model's CalculateEnginePower, YawPitchRollSlideReal,
// WeathervaneTransverseForce, Get3dDrag, LiftCoeff and Apply_Force.

/// Roll damping factor of 0.009, used by the weathervane transverse force and the yaw/pitch/roll slide.
const K_0_009: f32 = 0.009;

use framework::x86::cvttss2si;

/// Removes every entry equal to `p` from the claimed positions.
fn claimed_remove(p: Vector3) {
    CLAIMED_POSITIONS.with(|l| {
        let mut l = l.borrow_mut();
        let kept: LinkedList<Vector3> = std::mem::take(&mut *l).into_iter().filter(|e| !vec_near(*e, p)).collect();
        *l = kept;
    });
}

/// The inline search of `AI_PursueGoal`: some claimed position minus `p` below 0.0001 on every axis.
fn claimed_contains(p: Vector3) -> bool {
    CLAIMED_POSITIONS.with(|l| l.borrow().iter().any(|e| vec_near(*e, p)))
}

/// The inline `push_back` (operator new(32) + link before the sentinel) of `AI_PursueGoal`.
fn claimed_push_back(p: Vector3) {
    CLAIMED_POSITIONS.with(|l| l.borrow_mut().push_back(p));
}

/// The goal reset that opens `AI_PursueGoal`'s states 54..56: a goal that is not
/// kInvalidVector leaves gClaimedPositions and becomes kInvalidVector.
fn release_goal<H: HeliHost + ?Sized>(this: &H) {
    let g = this.heli_goal();
    if !vec_near(g, K_INVALID_VECTOR) {
        claimed_remove(g);
        this.heli_set_goal(K_INVALID_VECTOR);
    }
}

/// The calls `AI_PursueGoal` state 52 makes on the state's target automaton (slots 59, 7, 15, 34).
pub trait HeliTarget {
    fn target_behavior(&self) -> u32;
    fn target_position(&self, p: &mut [f32; 3]);
    fn target_orientation(&self, o: &mut [f32; 3]);
    fn target_speed(&self) -> f32;
}

impl<T: AutomatonInterface + ?Sized> HeliTarget for T {
    fn target_behavior(&self) -> u32 {
        self.get_behavior()
    }
    fn target_position(&self, p: &mut [f32; 3]) {
        self.get_position(p);
    }
    fn target_orientation(&self, o: &mut [f32; 3]) {
        self.get_orientation(o);
    }
    fn target_speed(&self) -> f32 {
        self.get_current_speed()
    }
}

/// The calls `AI_PursueGoal` state 55 makes on the congestion map (SimGridInterface<unsigned char>
/// slots 14, 15, 21 and 22).
pub trait HeliGrid {
    fn tract_width_x(&self) -> f32;
    fn tract_width_z(&self) -> f32;
    fn tract_center_to_position(&self, x: i32, z: i32, px: &mut f32, pz: &mut f32);
    fn tract_value(&self, x: i32, z: i32) -> u8;
}

/// [`HeliGrid`] over the real grid.
pub struct GridOf(pub Rc<dyn SimGridInterface<u8>>);

impl HeliGrid for GridOf {
    fn tract_width_x(&self) -> f32 {
        self.0.get_tract_width_x()
    }
    fn tract_width_z(&self) -> f32 {
        self.0.get_tract_width_z()
    }
    fn tract_center_to_position(&self, x: i32, z: i32, px: &mut f32, pz: &mut f32) {
        self.0.tract_center_to_position(x, z, px, pz);
    }
    fn tract_value(&self, x: i32, z: i32) -> u8 {
        self.0.get_tract_value(x, z)
    }
}

/// Integrates an angular rate under torque and quadratic damping: the rate gains torque / `inertia` * `dt`, and the damping -sign(w) * `k` * w * w is averaged between the old and new rate. The result is kept unless it is NaN, and is then clamped to +-`lim`.
fn damped_rate(w: f32, torque: f32, k: f32, inertia: f32, dt: f32, lim: f32) -> f32 {
    let kw = mulss(k, w);
    let drag = mulss(if 0.0 < w { -kw } else { kw }, w);
    let w_new = addss(w, mulss(divss(addss(torque, drag), inertia), dt));
    let kw_new = mulss(k, w_new);
    let w_next = addss(
        w,
        mulss(
            divss(
                addss(mulss(addss(mulss(if 0.0 < w_new { -kw_new } else { kw_new }, w_new), drag), 0.5), torque),
                inertia,
            ),
            dt,
        ),
    );
    let w2 = if w_next.is_nan() { w } else { w_next };
    clampf(w2, -lim, lim)
}

/// Sets a part transform's rotation from three angles in radians, marks the rotation kind bit 4, and bumps the change counter.
fn set_part_rotation(t: &mut Transform, m: Matrix3) {
    t.rot = m;
    t.flags |= 4;
    t.generation = t.generation.wrapping_add(1);
}

impl Helicopter {
    /// The controls (read only); panics when null, as the original crashes.
    fn ctl(&self) -> std::cell::Ref<'_, HeliControl> {
        std::cell::Ref::map(self.controls.borrow(), |c| c.as_deref().expect("cSC4Helicopter +0x3b8 controls"))
    }

    /// One step of the goal-pursuit behaviour, dispatched on the state at the top of the stack (states 50 to 56). Any other state is popped first and state 50 runs instead.
    /// 50: when the engine is off and the state's field `state` is 0, runs state 0 and pops; otherwise runs state 6, then goes home.
    /// Home: with the engine off the controls are reset; otherwise the engine starts and the helicopter flies to the start position. It moves when more than 8 away, otherwise holds; lift is used when more than 48 away, otherwise it hovers at the distance plus start y minus 2. It sets the call number within
    /// 24.
    /// 51: flies to the goal and pops when within 4.
    /// 52: chases the target of state 16 (from state 52's target) ahead by speed * 1000 * `rate`, aiming the spotlight. Past 192 an invisible helicopter jumps to 128 short of the target and fades in; a visible one at opacity 1 fades out. Lift is used when more than 32 away, otherwise it hovers 20 above.
    /// 53: holds over the goal with the spotlight on the ground, and runs `RespondToCrimeScene` when state 54 is on the stack.
    /// 54, 55, 56: pick a crime hotspot, a congested tract (a `RandomIterator` over the traffic simulation's congestion map), or the latest accident. The chosen goal is claimed in `gClaimedPositions` and states 53 (with 6000) and 51 are pushed. If nothing is found, state 50 is pushed.
    /// The claim search compares the claimed list with the goal as it currently is, before the new target is written (in 55 and 56 that is `kInvalidVector`). This order is intentional.
    pub fn ai_pursue_goal<H: HeliHost + ?Sized>(&self, this: &H, rate: f32) {
        let b = this.heli_behavior();
        match b {
            51 => {
                this.heli_set_dispatch_state(3);
                self.ai_start_engine(this);
                self.put_spotlight_on(0);
                let g = this.heli_goal();
                let p = this.heli_position();
                let dx = subss(g.x, p.x);
                let dz = subss(g.z, p.z);
                let d = Vector3 { x: dx, y: 0.0, z: dz };
                let dist = sqrtss(addss(mulss(dz, dz), addss(0.0, mulss(dx, dx))));
                if dist > 4.0 {
                    self.ai_control_move_xz(this, &d, 10.0, rate);
                } else {
                    this.heli_pop_state();
                }
                self.ai_control_lift_over_buildings(this, rate);
            }
            52 => self.pursue_target(this, rate),
            53 => {
                this.heli_set_dispatch_state(5);
                self.ai_start_engine(this);
                self.put_spotlight_on(1);
                let mut l = this.heli_goal();
                l.y = this.heli_altitude(&l);
                self.ai_aim_spotlight(&l, rate);
                if this.heli_find_state(54) {
                    this.heli_respond_to_crime_scene();
                }
                self.ai_control_maintain_position_xz(rate);
                self.ai_control_lift_over_buildings(this, rate);
            }
            54 => {
                release_goal(this);
                let Some((_kind, x, z)) = this.heli_crime_hotspot() else {
                    this.heli_push_state(50, -1.0);
                    return;
                };
                let mut g = this.heli_goal();
                this.heli_cell_center_to_position(x, z, &mut g.x, &mut g.z);
                g.y = 0.0;
                this.heli_set_goal(g);
                if claimed_contains(g) {
                    this.heli_set_goal(K_INVALID_VECTOR);
                    return;
                }
                claimed_push_back(g);
                this.heli_push_state(53, 6000.0);
                this.heli_push_state(51, -1.0);
            }
            55 => self.pursue_congestion(this),
            56 => {
                release_goal(this);
                this.heli_push_state(50, -1.0);
                let mut p = GridPoint { x: 0, y: 0 };
                if this.heli_most_recent_accident(&mut p) != Some(true) {
                    return;
                }
                let g = this.heli_goal();
                if claimed_contains(g) {
                    this.heli_set_goal(K_INVALID_VECTOR);
                    return;
                }
                claimed_push_back(g);
                this.heli_push_state(53, 6000.0);
                let mut g2 = this.heli_goal();
                this.heli_cell_center_to_position(p.x, p.y, &mut g2.x, &mut g2.z);
                g2.y = 0.0;
                this.heli_set_goal(g2);
                this.heli_push_state(51, -1.0);
            }
            _ => {
                if b != 50 {
                    this.heli_pop_state();
                }
                if self.hd().state == 0 {
                    this.heli_set_dispatch_state(0);
                    this.heli_pop_state();
                } else {
                    this.heli_set_dispatch_state(6);
                }
                self.pursue_home(this, rate);
            }
        }
    }

    /// Returns the helicopter to its start position.
    fn pursue_home<H: HeliHost + ?Sized>(&self, this: &H, rate: f32) {
        if self.hd().state == 0 {
            self.ai_control_reset(rate);
            self.put_spotlight_on(0);
            return;
        }
        self.ai_start_engine(this);
        self.put_spotlight_on(0);
        let h = self.start_position();
        let p = this.heli_position();
        let dx = subss(h.x, p.x);
        let dy = subss(h.y, p.y);
        let dz = subss(h.z, p.z);
        let l38 = addss(addss(mulss(dy, dy), mulss(dx, dx)), mulss(dz, dz));
        let dist_xz = sqrtss(addss(addss(0.0, mulss(dx, dx)), mulss(dz, dz)));
        let d = Vector3 { x: dx, y: 0.0, z: dz };
        if dist_xz > 8.0 {
            self.ai_control_move_xz(this, &d, 10.0, rate);
        } else {
            self.ai_control_maintain_position_xz(rate);
        }
        let l38 = sqrtss(l38);
        if dist_xz > 48.0 {
            self.ai_control_lift_over_buildings(this, rate);
        } else {
            self.ai_control_hover(this, addss(addss(dist_xz, self.start_position().y), -2.0), rate);
        }
        if 24.0 > l38 {
            self.put_going_home(1);
        }
    }

    fn pursue_target<H: HeliHost + ?Sized>(&self, this: &H, rate: f32) {
        let Some(t) = this.heli_state_target().filter(|t| t.target_behavior() == 16) else {
            this.heli_pop_state();
            return;
        };
        let mut l128 = [0.0f32; 3];
        t.target_position(&mut l128);
        let mut l184 = [0.0f32; 3];
        t.target_orientation(&mut l184);
        let speed = t.target_speed();
        let lead = mulss(mulss(speed, 1000.0), rate);
        let lead_y = mulss(lead, l184[1]);
        let lead_x = mulss(l184[0], lead);
        let lead_z = mulss(l184[2], lead);
        let tx = addss(l128[0], lead_x);
        let ty = addss(lead_y, l128[1]);
        let tz = addss(l128[2], lead_z);
        let p = this.heli_position();
        let dx = subss(tx, p.x);
        let dz = subss(tz, p.z);
        let l144 = Vector3 { x: dx, y: 0.0, z: dz };
        let dist = sqrtss(addss(addss(mulss(dx, dx), 0.0), mulss(dz, dz)));
        self.ai_start_engine(this);
        self.put_spotlight_on(1);
        self.ai_aim_spotlight(&Vector3 { x: tx, y: ty, z: tz }, rate);
        if dist > 192.0 {
            let op = this.heli_opacity();
            if op == 0.0 {
                let inv_d = divss(K_ONE, dist);
                let aim_x = subss(tx, mulss(mulss(dx, inv_d), 128.0));
                let aim_z = subss(tz, mulss(mulss(dz, inv_d), 128.0));
                this.heli_set_position_xz(aim_x, aim_z);
                let inv_scale = divss(K_ONE, K_0_3);
                let y = this.heli_position().y;
                self.hd_mut().part_mut(0xa0).position =
                    Vector3 { x: mulss(aim_x, inv_scale), y: mulss(y, inv_scale), z: mulss(inv_scale, aim_z) };
                this.heli_set_opacity(1.0, this.heli_opacity_time());
            } else if op == 1.0 {
                this.heli_set_opacity(0.0, this.heli_opacity_time());
            }
        }
        self.ai_control_move_xz(this, &l144, 2.0, rate);
        if dist > 32.0 {
            self.ai_control_lift_over_buildings(this, rate);
        } else {
            self.ai_control_hover(this, addss(ty, 20.0), rate);
        }
    }

    /// Scans the congestion map with a random iterator (prime step, reset before use) over every tract from (0, 0) to (width x, width z). Negative coordinates are treated as 0 and values are converted by truncation. The first tract with a nonzero value whose goal is not already claimed is claimed.
    fn pursue_congestion<H: HeliHost + ?Sized>(&self, this: &H) {
        release_goal(this);
        let map = this.heli_congestion_map().expect("spTrafficSim congestion map null: the original crashes");
        let mut it =
            ::av_lib::load_save_help::RandomIterator { valid: 1, flags: 1, state: 1, step: 1, ..Default::default() };
        let wx = map.tract_width_x();
        let wz = map.tract_width_z();
        let (cx, cz) = (cvttss2si(wx), cvttss2si(wz));
        it.rect.left = 0;
        it.rect.top = 0;
        it.rect.right = if cx < 0 { 0 } else { cx };
        it.rect.bottom = if cz < 0 { 0 } else { cz };
        it.state = 1;
        it.reset(true);
        if it.valid == 2 {
            this.heli_push_state(50, -1.0);
            return;
        }
        loop {
            let (x, z);
            if it.flags != 0 {
                let n = it.modulus;
                let i = it.counter_30;
                it.counter_30 = i.wrapping_add(1);
                if i >= n {
                    this.heli_push_state(50, -1.0);
                    return;
                }
                let left = it.rect.left;
                let slot = it.current.wrapping_add(it.step) % n;
                it.current = slot;
                let w = 1i32.wrapping_sub(left).wrapping_add(it.rect.right);
                x = (slot % w).wrapping_add(left);
                z = (slot / w).wrapping_add(it.rect.top);
                if it.counter_30 == n {
                    it.valid = 2;
                }
            } else {
                let count = it.cells.len().trunc::<i32>();
                let i = it.counter_30;
                if i >= count {
                    this.heli_push_state(50, -1.0);
                    return;
                }
                it.counter_30 = i + 1;
                let w = it.cells[i.wrap::<usize>()];
                z = i32::from(w & 0xff);
                x = i32::from(w >> 8);
                if it.counter_30 == count {
                    it.valid = 2;
                }
            }
            if map.tract_value(x, z) != 0 {
                let g = this.heli_goal();
                if !claimed_contains(g) {
                    claimed_push_back(g);
                    this.heli_push_state(53, 6000.0);
                    let mut g2 = this.heli_goal();
                    map.tract_center_to_position(x, z, &mut g2.x, &mut g2.z);
                    g2.y = 0.0;
                    this.heli_set_goal(g2);
                    this.heli_push_state(51, -1.0);
                    return;
                }
                this.heli_set_goal(K_INVALID_VECTOR);
            }
            if it.valid == 2 {
                this.heli_push_state(50, -1.0);
                return;
            }
        }
    }

    /// Updates rotor speed and lift. With the engine off the rotor speed falls by 100 per second; otherwise it rises by 100 per second while below 400. It is kept in [0, 400].
    /// Controls become (collective + 100) / 200. Lift is controls * type `lift` * rotor / 400 while the engine is running (state 1), plus vertical drag 0.018 * vy^2 * mass, multiplied by -4 when climbing.
    /// Otherwise lift is 0.02352 * vy^2 * mass, multiplied by controls * 4 when pitched down (pitch < 0) above 10 (`height`), else by 1 - clamp(controls, 0, 1).
    pub fn calculate_engine_power(&self, hd: &mut HeliData, dt: f32) {
        if hd.engine_on == 0 {
            let rotor = addss(hd.rotor_speed, mulss(dt, -100.0));
            hd.rotor_speed = clampf(rotor, 0.0, 400.0);
        } else if hd.rotor_speed < 400.0 {
            let rotor = addss(hd.rotor_speed, mulss(dt, 100.0));
            hd.rotor_speed = clampf(rotor, 0.0, 400.0);
        }
        let mut c = self.ctl_mut();
        c.collective_norm = divss(addss(c.collective, 100.0), 200.0);
        c.lift = 0.0;
        if hd.engine_on == 1 {
            let rotor_ratio = divss(hd.rotor_speed, 400.0);
            let rotor_frac = clampf(rotor_ratio, 0.0, 1.0);
            c.lift = mulss(mulss(c.collective_norm, hd.type_data.lift_power), rotor_frac);
            let vy = hd.velocity.y;
            let mut drag = mulss(mulss(mulss(0.018, vy), vy), hd.mass);
            if !(vy < 0.0) {
                drag = mulss(drag, -4.0);
            }
            c.lift = addss(drag, c.lift);
            return;
        }
        let base_lift = mulss(mulss(mulss(0.02352, hd.velocity.y), hd.velocity.y), hd.mass);
        let lift_factor = if hd.pitch < 0.0 && hd.height > 10.0 {
            mulss(mulss(base_lift, c.collective_norm), 4.0)
        } else {
            c.collective_norm = clampf(c.collective_norm, 0.0, 1.0);
            mulss(base_lift, subss(1.0, c.collective_norm))
        };
        c.lift = addss(lift_factor, c.lift);
    }

    /// Sideways and forward aerodynamic force from the airflow. With speed s the length of velocity `velocity` (when s > 0), the normalized velocity is taken against the body axes (columns 0 and 2 of part
    /// `local_transform`'s rotation).
    /// y = +-0.1 * s^2 * (1 - |side|), signed by the forward component (zero when that is zero). x = -0.011 * s^2 * side. z = -0.009 * s^2 * forward + 0.5 * (-x).
    pub fn weathervane_transverse_force(&self, hd: &HeliData, out: &mut Vector3) {
        let r = hd.part(0xa0).local_transform.rot.rows;
        let (m00, m02, m10, m20, m12, m22) = (r[0].x, r[0].z, r[1].x, r[2].x, r[1].z, r[2].z);
        let (mut x, mut y, mut z) = (hd.velocity.x, hd.velocity.y, hd.velocity.z);
        let xx = mulss(x, x);
        let sq_xy = addss(mulss(y, y), xx);
        let speed = sqrtss(addss(mulss(z, z), sq_xy));
        if speed > 0.0 {
            let inv_speed = divss(K_ONE, speed);
            x = mulss(x, inv_speed);
            y = mulss(y, inv_speed);
            z = mulss(inv_speed, z);
        }
        let fx = mulss(m02, x);
        let dot_xy = addss(mulss(m12, y), fx);
        let forward = addss(mulss(m22, z), dot_xy);
        let side_factor = addss(if 0.0 <= forward { -forward } else { forward }, 1.0);
        if side_factor == 0.0 {
            out.y = 0.0;
        }
        let side = addss(addss(mulss(m00, x), mulss(m10, y)), mulss(m20, z));
        let lateral = if side == 0.0 {
            0.0
        } else {
            let lat_mag = mulss(mulss(mulss(0.1, speed), speed), side_factor);
            if 0.0 < side { lat_mag } else { -lat_mag }
        };
        out.y = lateral;
        let x_term = mulss(mulss(mulss(0.011, speed), speed), forward);
        out.x = -x_term;
        out.z = addss(mulss(mulss(mulss(-K_0_009, speed), speed), side), mulss(x_term, 0.5));
    }

    /// Updates attitude and rotor-driven rotation. Does nothing in states 5 and 6. In state 0 the attitude is zeroed and part `local_transform`'s rotation is rebuilt from yaw.
    /// Otherwise the controls pitch, yaw and roll are normalize(-c0, 250, -c4). Torques come from the weathervane force, the tail rotor (c0 and c4 * type `lift` * 24) and an attitude restoring term (-angle / 900 * type `lift` * 14/16). They drive the damped rates of pitch (`angular_rate`), roll and yaw, torque from collective and yaw coupling.
    /// These integrate into pitch, roll and yaw (wrapped to [0, 3600]). Pitch and roll are clamped to +-890 and the type limits, copied to `pitch_angle` and `roll_angle`, and part `local_transform`'s rotation is set from the angles.
    /// Then, in every state except 5 and 6, part `set_transform`'s rotation is set from the angles, scaled by type pitch and roll factors. `hd` is the helicopter's own `heli_data` field; the last part is read through it.
    pub fn yaw_pitch_roll_slide_real(&self, hd: &mut HeliData, dt: f32) {
        let td = *hd.type_data;
        let mut l184 = Vector3::default();
        let abs_height = hd.height.abs();
        let height_fac = if abs_height < 160.0 { divss(subss(160.0, abs_height), 160.0) } else { 0.0 };
        if hd.state.wrapping_sub(5) < 2 {
            return;
        }
        if hd.state == 0 {
            hd.roll_clamped = 0.0;
            hd.word_158 = 0;
            hd.word_150 = 0;
            hd.pitch = 0.0;
            hd.pitch_clamped = 0.0;
            hd.roll = 0.0;
            hd.word_140 = 0;
            let m = angles_matrix(
                mulss(hd.yaw, K_DECIDEG_TO_RAD),
                mulss(hd.pitch, K_DECIDEG_TO_RAD),
                mulss(hd.roll, K_DECIDEG_TO_RAD),
            );
            set_part_rotation(&mut hd.part_mut(0xa0).local_transform, m);
        } else {
            {
                let mut c = self.ctl_mut();
                c.torque_x = -c.roll_control;
                c.torque_z = -c.pitch_control;
                c.torque_y = 250.0;
                let tx = c.torque_x;
                let (v40x, v40y) = (c.torque_y, c.torque_z);
                let tlen = sqrtss(addss(mulss(v40y, v40y), addss(mulss(tx, tx), mulss(v40x, v40x))));
                if tlen > 0.0 {
                    let tinv = divss(K_ONE, tlen);
                    c.torque_x = mulss(tx, tinv);
                    c.torque_y = mulss(v40x, tinv);
                    c.torque_z = mulss(v40y, tinv);
                }
            }
            self.weathervane_transverse_force(hd, &mut l184);
            let c = self.ctl().clone();
            let roll_rad = hd.roll;
            let pitch_rad = hd.pitch;
            let lift_p = td.lift_power;
            let tz_lift = mulss(c.torque_z, lift_p);
            let tx_torque = mulss(mulss(c.torque_x, lift_p), 24.0);
            let tz_torque = mulss(tz_lift, 24.0);
            let pitch_term = divss(pitch_rad, 900.0);
            let roll_term = mulss(divss(roll_rad, 900.0), lift_p);
            let pitch_rest = mulss(mulss(pitch_term, lift_p), 16.0);
            let roll_torque = subss(tx_torque, mulss(roll_term, 14.0));
            let pitch_torque = subss(tz_torque, pitch_rest);
            let tq_z = addss(l184.z, roll_torque);
            let tq_x = addss(l184.x, pitch_torque);
            let tq_a = addss(mulss(tq_z, 0.25), tq_x);
            let tq_b = addss(mulss(0.25, tq_x), tq_z);
            if tq_a == 0.0 {
                hd.angular_rate.x = 0.0;
            } else {
                let w = damped_rate(
                    hd.angular_rate.x,
                    tq_a,
                    mulss(td.rotation_damping, K_0_025),
                    hd.mass_114,
                    dt,
                    td.pitch_control_gain,
                );
                hd.angular_rate.x = w;
                hd.pitch = addss(pitch_rad, mulss(w, dt));
            }
            let mut rate_v = addss(hd.pitch, 0.0);
            hd.pitch = rate_v;
            if tq_b == 0.0 {
                hd.angular_rate.z = 0.0;
            } else {
                let w = damped_rate(
                    hd.angular_rate.z,
                    tq_b,
                    mulss(td.rotation_damping, K_0_009),
                    hd.mass_114,
                    dt,
                    td.roll_control_gain,
                );
                hd.angular_rate.z = w;
                hd.roll = addss(roll_rad, mulss(w, dt));
            }
            let mut yaw_v = addss(hd.roll, 0.0);
            hd.roll = yaw_v;
            let yaw_rate = mulss(c.yaw_control, 0.01);
            let yaw_term = subss(
                addss(
                    mulss(mulss(mulss(mulss(mulss(yaw_rate, yaw_rate), yaw_rate), 50.0), height_fac), td.lift_power),
                    l184.y,
                ),
                mulss(c.yaw_coupling, yaw_v),
            );
            let k = if height_fac < 0.0 {
                0.014
            } else {
                addss(mulss(subss(1.0, if 1.0 < height_fac { 1.0 } else { height_fac }), 0.01), 0.004)
            };
            let yaw_rot = mulss(k, td.rotation_damping);
            let w = damped_rate(hd.angular_rate.y, yaw_term, yaw_rot, hd.mass_114, dt, td.max_yaw_rate);
            hd.angular_rate.y = w;
            let ang_y = addss(addss(mulss(w, dt), hd.yaw), 0.0);
            hd.yaw = ang_y;
            if ang_y > 3600.0 {
                hd.yaw = addss(ang_y, -3600.0);
            } else if ang_y < 0.0 {
                hd.yaw = addss(ang_y, 3600.0);
            }
            if rate_v > 890.0 {
                rate_v = 890.0;
                hd.pitch = rate_v;
            } else if rate_v < -890.0 {
                rate_v = -890.0;
                hd.pitch = rate_v;
            }
            let ang_z = clampf(rate_v, -td.max_pitch_angle, td.max_pitch_angle);
            hd.pitch = ang_z;
            if yaw_v > 890.0 {
                yaw_v = 890.0;
                hd.roll = yaw_v;
            } else if yaw_v < -890.0 {
                yaw_v = -890.0;
                hd.roll = yaw_v;
            }
            let ang_x = clampf(yaw_v, -td.max_roll_angle, td.max_roll_angle);
            hd.roll = ang_x;
            hd.pitch_clamped = ang_z;
            hd.roll_clamped = ang_x;
            let m = angles_matrix(
                mulss(hd.yaw, K_DECIDEG_TO_RAD),
                mulss(hd.pitch, K_DECIDEG_TO_RAD),
                mulss(hd.roll, K_DECIDEG_TO_RAD),
            );
            set_part_rotation(&mut hd.part_mut(0xa0).local_transform, m);
        }
        let m = angles_matrix(
            mulss(hd.yaw, K_DECIDEG_TO_RAD),
            mulss(mulss(hd.pitch, K_DECIDEG_TO_RAD), td.pitch_visual_scale),
            mulss(mulss(K_DECIDEG_TO_RAD, hd.roll), td.roll_visual_scale),
        );
        set_part_rotation(&mut hd.part_mut(0xa0).set_transform, m);
    }

    /// Drag factors for the three body axes, taken from the rotation of the body part, scaled by air
    /// density `x1` and by a ground-effect factor from height `x2` (applied below 100).
    /// When pitched down (pitch below 0) above 5 (`height`) with the engine off, the y, x and z
    /// factors grow by -pitch / 900 * 14, with y counted twice.
    pub fn get_3d_drag(&self, x1: f32, hd: &HeliData, out: &mut Vector3, x2: f32) {
        let r = hd.part(0xa0).local_transform.rot.rows;
        let (m00, m10, m20) = (r[0].x.abs(), r[1].x.abs(), r[2].x.abs());
        let (m01, m11, m21) = (r[0].y.abs(), r[1].y.abs(), r[2].y.abs());
        let (m02, m12, m22) = (r[0].z.abs(), r[1].z.abs(), r[2].z.abs());
        let ground = if x2 < 100.0 { divss(subss(100.0, x2), 100.0) } else { 0.0 };
        let drag_a = addss(mulss(ground, 0.005), 0.004);
        let ge_mix = mulss(0.001, ground);
        let coef_a = addss(mulss(addss(0.005, ge_mix), x1), drag_a);
        let (part_x, part_y, part_z) = (mulss(m00, coef_a), mulss(m10, coef_a), mulss(m20, coef_a));
        let coef_b = addss(addss(mulss(0.0003, ground), 0.0001), mulss(addss(mulss(0.0009, ground), 0.0005), x1));
        let (bx, by, bz) = (mulss(m02, coef_b), mulss(m12, coef_b), mulss(m22, coef_b));
        let coef_c = addss(addss(mulss(ground, 0.01), 0.003), mulss(addss(ge_mix, 0.04), x1));
        let mut fac_x = mulss(mulss(m01, coef_c), 0.25);
        let mut fac_z = mulss(mulss(m21, coef_c), 0.25);
        let mut fac_y = mulss(m11, coef_c);
        if hd.engine_on == 0 {
            let pitch = hd.pitch;
            if pitch < 0.0 && hd.height > 5.0 {
                let pitch_k = mulss(divss(pitch, 900.0), -14.0);
                fac_x = addss(fac_x, mulss(fac_x, pitch_k));
                let pitch_t = mulss(fac_y, pitch_k);
                fac_y = addss(fac_y, addss(pitch_t, pitch_t));
                fac_z = addss(fac_z, mulss(pitch_k, fac_z));
            }
        }
        out.x = addss(bx, addss(part_x, fac_x));
        out.y = addss(by, addss(part_y, fac_y));
        out.z = addss(bz, addss(part_z, fac_z));
    }

    /// Lift coefficient: the cosine between the negated velocity (`velocity`, normalized when its
    /// length is > 0) and the controls' axis. The cosine is mapped to [0, 1], passed through a
    /// three-piece curve with breaks at 0.45 and 0.7, and divided by 64.
    pub fn lift_coeff(&self, hd: &HeliData) -> f32 {
        let vx = hd.velocity.x;
        let (v4x, v4y) = (hd.velocity.y, hd.velocity.z);
        let mut ny = -v4x;
        let nx = -vx;
        let nz = -v4y;
        let mut dir = (nx, nz);
        let vx2 = mulss(vx, vx);
        let vz2 = mulss(v4y, v4y);
        let speed = sqrtss(addss(vz2, addss(vx2, mulss(v4x, v4x))));
        if speed > 0.0 {
            let inv_len = divss(K_ONE, speed);
            ny = mulss(ny, inv_len);
            dir = (mulss(nx, inv_len), mulss(nz, inv_len));
        }
        let c = self.ctl();
        let dot_y = mulss(ny, c.up_axis_y);
        let cosine = mulss(addss(addss(mulss(c.up_axis_z, dir.1), addss(dot_y, mulss(c.up_axis_x, dir.0))), 1.0), 0.5);
        let curve = if cosine <= 0.45 {
            addss(mulss(divss(cosine, 0.45), 0.5), -0.5)
        } else if cosine <= 0.7 {
            mulss(divss(addss(cosine, -0.45), 0.35), 0.2)
        } else {
            addss(mulss(divss(addss(cosine, -0.7), -0.3), 0.2), 0.2)
        };
        mulss(curve, 0.015625)
    }

    /// Applies a force to a velocity. `mv` holds mass and velocity, passed here as its two fields. Per axis: velocity += (`force` - `drag` * velocity * 0.2 * |velocity|) / mass * `dt`. `speed` receives |velocity| before the step. Does not touch `self`.
    pub fn apply_force(&self, force: &Vector3, mass: f32, vel: &mut Vector3, dt: f32, drag: &Vector3, speed: &mut f32) {
        let vel_x = vel.x;
        let vel_y = vel.y;
        let norm = sqrtss(addss(addss(mulss(vel_x, vel_x), mulss(vel_y, vel_y)), mulss(vel.z, vel.z)));
        let damp = mulss(K_0_2, norm);
        let drag_vx = mulss(drag.x, vel_x);
        let drag_vy = mulss(drag.y, vel_y);
        let drag_vz = mulss(vel.z, drag.z);
        let net_x = subss(force.x, mulss(drag_vx, damp));
        let net_y = subss(force.y, mulss(drag_vy, damp));
        let net_z = subss(force.z, mulss(drag_vz, damp));
        let inv_mass = divss(K_ONE, mass);
        vel.x = addss(mulss(mulss(net_x, inv_mass), dt), vel_x);
        vel.y = addss(mulss(mulss(net_y, inv_mass), dt), vel_y);
        vel.z = addss(mulss(mulss(inv_mass, net_z), dt), vel.z);
        *speed = norm;
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-02d: the physics step (UpdatePhysics, NextFrame, MoveXZReal, MoveYReal), DetectCollisions,
// UpdateSpotlight and DoAnimationTick. The constants are read from the binary.

use av_iface::OccupantInterface;
use framework::cast::*;

/// Constants of the low-speed lift scale: 120.0, 0.65 and 0.35.
const K_120: f32 = f32::from_bits(0x42f0_0000);
const K_0_65: f32 = f32::from_bits(0x3f26_6666);
const K_0_35: f32 = f32::from_bits(0x3eb3_3333);
/// Scale applied when the forward speed is fed into the controls.
const K_0_0002: f32 = f32::from_bits(0x3951_b717);
/// Value set in a helicopter field when the helicopter enters state 5.
const K_0_8: f32 = f32::from_bits(0x3f4c_cccd);
/// Converts milliseconds to seconds in the animation tick.
const K_0_001: f32 = f32::from_bits(0x3a83_126f);
/// Bounce constants of the collision response: 0.1, 0.03 and 3.0.
const K_0_1: f32 = f32::from_bits(0x3dcc_cccd);
const K_0_03: f32 = f32::from_bits(0x3cf5_c28f);
/// Occupant type filter for building queries, used by collision detection and by the vertical movement step's first-occupant lookup.
const OCC_TYPE_BUILDING: u32 = 0x2781_28a0;
const OCC_TYPE_OTHER: u32 = 0xc772_bf98;

/// The player drive state (tAutomataStatePlayerDrive, FindState(16)) as `DetectCollisions` and
/// `UpdateSpotlight` use it.
pub trait HeliDriveState {
    /// A float.
    fn f3c(&self) -> f32;
    fn set_f3c(&self, v: f32);
    /// Aim weight: the spotlight follows `spotlight_position` when the weight is 0 or more.
    fn fc8(&self) -> f32;
    /// The spotlight target.
    fn set_f248(&self, p: Vector3);
}

/// FindState(16) of the real class: `crate::automata::AutomataStatePlayerDrive`.
struct DriveStateOf(Rc<RefCell<av_iface::tAutomataState>>);

impl HeliDriveState for DriveStateOf {
    fn f3c(&self) -> f32 {
        pd_ref(&*self.0.borrow()).speed
    }
    fn set_f3c(&self, v: f32) {
        pd_mut(&mut *self.0.borrow_mut()).speed = v;
    }
    fn fc8(&self) -> f32 {
        pd_ref(&*self.0.borrow()).command_press_times[(0xc8 - 0xa8) / 4]
    }
    fn set_f248(&self, p: Vector3) {
        pd_mut(&mut *self.0.borrow_mut()).spotlight_target = [p.x, p.y, p.z];
    }
}

type PD = crate::automata::AutomataStatePlayerDrive;

/// FindState(16) is a tAutomataStatePlayerDrive (the original reads it as one without a check).
fn pd_ref(s: &av_iface::tAutomataState) -> &PD {
    s.as_state::<PD>().expect("FindState(16) = tAutomataStatePlayerDrive")
}
fn pd_mut(s: &mut av_iface::tAutomataState) -> &mut PD {
    s.as_state_mut::<PD>().expect("FindState(16) = tAutomataStatePlayerDrive")
}

/// The calls of the R-O1-02d bodies outside the helicopter (blanket impl below for the real
/// class; the provided bodies are the real class's, through [`HeliHost::heli_class`]).
pub trait HeliHost2: HeliHost {
    /// Writes the automaton's position field directly.
    fn heli_set_position_field(&self, p: Vector3) {
        let h = class_of(self);
        h.automaton().position.set(p);
    }
    /// Writes the automaton's orientation field directly.
    fn heli_set_orientation_field(&self, o: Vector3) {
        let h = class_of(self);
        h.automaton().orientation.set(o);
    }
    /// Clamps the position to the world bounds, the same as for aircraft.
    fn heli_clip_to_world(&self, p: &mut Vector3) {
        let h = class_of(self);
        h.aircraft().clip_to_world(p);
    }
    /// Bounding box of the helicopter, as low and high corners.
    fn heli_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        let h = class_of(self);
        h.automaton().get_bounding_box(lo, hi);
    }
    /// The terrain's water level at x and z, and the sea level.
    fn heli_water_level(&self, x: f32, z: f32) -> f32 {
        ctx().terrain().get_water_level_xz(x, z)
    }
    fn heli_sea_level(&self) -> f32 {
        ctx().terrain().get_sea_level()
    }
    /// Gets the first occupant at x and z of the given type from the occupant manager.
    fn heli_first_occupant_by_position(&self, x: f32, z: f32, ty: u32) -> Option<Rc<dyn OccupantInterface>> {
        let mut o = None;
        ctx().occupant_manager().get_first_occupant_by_position(&mut o, x, z, ty);
        o
    }
    /// Gets the occupants in the bounding box from the occupant manager, of the given type,
    /// with no filter (0xffffffff).
    fn heli_occupants_by_bbox(&self, l: &mut Vec<Rc<dyn OccupantInterface>>, lo: &[f32; 3], hi: &[f32; 3], ty: u32) {
        ctx().occupant_manager().get_occupants_by_b_box(l, Some(lo), Some(hi), ty, 0xffff_ffff);
    }
    /// Gets the occupants in the bounding box through the city's aircraft manager, using its filter.
    fn heli_occupants_by_bbox_aircraft(&self, l: &mut Vec<Rc<dyn OccupantInterface>>, lo: &[f32; 3], hi: &[f32; 3]) {
        // The city's aircraft manager is read with no null test and cast to the concrete manager,
        // whose filter is passed on unchanged (null too).
        let city = ctx().city();
        let m = city.get_aircraft_manager().expect("GetAircraftManager: the original crashes");
        let am = crate::airplane::aircraft_manager_of(&m).expect("cSC4AircraftManager behind GetAircraftManager");
        let filter = am.building_prop_filter.borrow().clone().map(|f| f as Rc<dyn av_iface::OccupantFilterInterface>);
        ctx().occupant_manager().get_occupants_by_b_box_filter(l, Some(lo), Some(hi), filter.as_ref(), 0xffff_ffff);
    }
    /// Releases the occupant list back to the occupant manager.
    fn heli_release_occupant_list(&self, l: &mut Vec<Rc<dyn OccupantInterface>>) {
        ctx().occupant_manager().release_occupant_list(l);
    }
    /// Two calls to the AEMS service, both with event 7 (detect collisions while driven).
    fn heli_aems_7(&self) {
        // Ends sound 7, then starts it again, on the audio manager. Panics if the audio manager is missing.
        let a = ::av_lib::sl_accessor::aems().expect("SL::AEMS() null: the original crashes");
        a.end_sound(av_iface::AEMSEvents_AEMSEventType(7));
        a.start_sound(av_iface::AEMSEvents_AEMSEventType(7));
    }
    /// Gets the lot at a position from the lot manager (`get_lot_by_position`).
    fn heli_lot_by_position(&self, p: &Vector3) -> Option<Rc<dyn av_iface::LotInterface>> {
        ctx().lot_manager().get_lot_by_position(p)
    }
    /// Finds state 16 on this automaton (`find_state`).
    fn heli_drive_state(&self) -> Option<Rc<dyn HeliDriveState>> {
        let h = class_of(self);
        AutomatonInterface::find_state(h, 16).map(|s| Rc::new(DriveStateOf(s)) as Rc<dyn HeliDriveState>)
    }
    /// Gets the current view level from the 3D view (`get_current_view_level`).
    fn heli_view_level(&self) -> i32 {
        // The 3D view is read here with no null test, in `update_spotlight`.
        view3d().expect("SL::spView3D").get_current_view_level()
    }
    /// Casts a ray from the origin along the direction against the renderer and stores the
    /// hit point on the scene.
    fn heli_renderer_pick(&self, o: &Vector3, d: &Vector3, hit: &mut Vector3) -> bool {
        // Terrain picking goes through the renderer, which is fetched without a null check.
        let r = ctx().renderer();
        let r = &r;
        let mut h = [hit.x, hit.y, hit.z];
        let ok = r.pick_terrain(&[o.x, o.y, o.z], &[d.x, d.y, d.z], &mut h, false, true);
        *hit = Vector3 { x: h[0], y: h[1], z: h[2] };
        ok
    }
    /// Finds state 52, then the chase target of that state, and checks whether that target
    /// has state 16 (not null).
    fn heli_chase_target_driven(&self) -> bool {
        let h = class_of(self);
        // Finds state 52. The chase state's `target` is then searched for state 16.
        let Some(s) = AutomatonInterface::find_state(h, 52) else { return false };
        let target =
            s.borrow().as_state::<crate::automata::AutomataStateChase>().expect("tAutomataStateChase").target.clone();
        target.is_some_and(|t| t.find_state(16).is_some())
    }
    /// slots 90, 110, 116, 85, 114, 111, 107, 135 of `DoAnimationTick`.
    fn heli_update_opacity(&self, dt: f32) {
        let h = class_of(self);
        AutomatonClass::update_opacity(h, dt);
    }
    fn heli_update_animation(&self, dt: f32) {
        let h = class_of(self);
        AutomatonClass::update_animation(h, dt);
    }
    fn heli_do_state_tick(&self, dt: f32) {
        let h = class_of(self);
        AutomatonClass::do_state_tick(h, dt);
    }
    fn heli_update_active_sound(&self, dt: f32) {
        let h = class_of(self);
        AutomatonClass::update_active_sound(h, dt);
    }
    fn heli_update_lighting(&self) {
        let h = class_of(self);
        AutomatonClass::update_lighting(h);
    }
    fn heli_update_effects(&self) {
        let h = class_of(self);
        AutomatonClass::update_effects(h);
    }
    fn heli_finish_move(&self, moved: bool, turned: bool) {
        let h = class_of(self);
        AutomatonClass::finish_move(h, moved, turned);
    }
    /// Updates the automaton's ghost model; the helicopter does not override it.
    fn heli_update_ghost_model(&self) {
        let h = class_of(self);
        AutomatonClass::update_ghost_model(h);
    }
}

/// Every method is the provided one (the real class through [`HeliHost::heli_class`]).
impl<T: HelicopterClass + ?Sized> HeliHost2 for T {}

/// Returns the 3D view window if the app has registered one (set when the view window is constructed), otherwise None.
pub(crate) fn view3d() -> Option<Rc<dyn av_iface::View3DWinInterface>> {
    ctx().try_view3d()
}

/// Rotation matrix of the unit quaternion (x, y, z, w), built in the same order of operations as the spotlight update.
fn quat_matrix(x: f32, y: f32, z: f32, w: f32) -> Matrix3 {
    let x2 = addss(x, x);
    let (xx, xy, xz, xw) = (mulss(x, x2), mulss(y, x2), mulss(z, x2), mulss(x2, w));
    let y2 = addss(y, y);
    let (yy, yz, yw) = (mulss(y, y2), mulss(z, y2), mulss(y2, w));
    let z2 = addss(z, z);
    let (zz, zw) = (mulss(z, z2), mulss(z2, w));
    Matrix3 {
        rows: [
            Vector3 { x: subss(1.0, addss(zz, yy)), y: subss(xy, zw), z: addss(yw, xz) },
            Vector3 { x: addss(zw, xy), y: subss(1.0, addss(zz, xx)), z: subss(yz, xw) },
            Vector3 { x: subss(xz, yw), y: addss(yz, xw), z: subss(1.0, addss(yy, xx)) },
        ],
    }
}

/// Uniform random value in [0, d), scaled by 3.0 and narrowed to f32 for the collision bounce.
fn bounce_random(d: f64) -> f32 {
    (crate::automata::with_s_random(|r| r.random_double_range_uniform(0.0, d)) * 3.0).to_f32_lossy()
}

impl Helicopter {
    /// Horizontal movement. Does nothing in state 5, and zeroes the x and z step in state 6.
    /// Otherwise: the orientation is the normalized orientation. The controls' up axis is the normalized
    /// up axis of the body part. The force is the lift along up, scaled by 0.35 + 0.65 * speed / 120
    /// when speed is below 120 with the engine on.
    /// x and z grow by the absolute orientation times one minus a type value. Gravity -32 * mass and
    /// the ground cushion 8 * mass * (100 - height) / 100 act on y, plus [`Self::lift_coeff`] * speed^2
    /// * mass along up. The force is applied with the drag factors (times a type value).
    ///   Then `horizontal_speed` is the horizontal speed (or pitch / 8 while the timer runs), its change
    ///   is stored alongside it, and `height` is the forward speed. The controls' input is capped at 1.
    ///   The speed is clamped to a type value, and the step is added to the body part's x and z (zeroed in state 0).
    pub fn move_xz_real<H: HeliHost + ?Sized>(&self, this: &H, hd: &mut HeliData, dt: f32) {
        let hspeed = hd.horizontal_speed;
        let mut l72 = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        if hd.state == 5 {
            return;
        }
        if hd.state == 6 {
            hd.step_x = 0.0;
            hd.step_z = 0.0;
            return;
        }
        let td = *hd.type_data;
        let o = this.heli_orientation();
        hd.facing_x = o.x;
        hd.facing_y = o.y;
        hd.facing_z = o.z;
        let olen = sqrtss(addss(mulss(o.z, o.z), addss(mulss(o.y, o.y), mulss(o.x, o.x))));
        if olen > 0.0 {
            let k = divss(K_ONE, olen);
            hd.facing_x = mulss(k, o.x);
            hd.facing_y = mulss(o.y, k);
            hd.facing_z = mulss(k, o.z);
        }
        let r = hd.part(0xa0).local_transform.rot.rows;
        let up = |m: Vector3| addss(mulss(m.z, 0.0), addss(mulss(m.x, 0.0), m.y));
        let (ux, uy, uz);
        {
            let mut c = self.ctl_mut();
            c.up_axis_x = up(r[0]);
            c.up_axis_y = up(r[1]);
            c.up_axis_z = up(r[2]);
            let (a, b, d) = (c.up_axis_x, c.up_axis_y, c.up_axis_z);
            let ulen = sqrtss(addss(mulss(d, d), addss(mulss(a, a), mulss(b, b))));
            if ulen > 0.0 {
                let k = divss(K_ONE, ulen);
                c.up_axis_x = mulss(a, k);
                c.up_axis_y = mulss(b, k);
                c.up_axis_z = mulss(d, k);
                (ux, uy, uz) = (c.up_axis_x, c.up_axis_y, c.up_axis_z);
            } else {
                (ux, uy, uz) = (a, b, d);
            }
            if hd.engine_on == 1 && hd.horizontal_speed < K_120 {
                let s = addss(mulss(divss(hd.horizontal_speed, K_120), K_0_65), K_0_35);
                c.force_y = mulss(mulss(c.lift, uy), s);
                c.force_x = mulss(mulss(c.lift, ux), s);
                c.force_z = mulss(mulss(c.lift, uz), s);
            } else {
                c.force_y = mulss(c.lift, uy);
                c.force_x = mulss(c.lift, ux);
                c.force_z = mulss(c.lift, uz);
            }
            c.force_x = addss(mulss(mulss(subss(1.0, td.horizontal_thrust_factor), o.x.abs()), c.force_x), c.force_x);
            c.force_z = addss(mulss(mulss(subss(1.0, td.horizontal_thrust_factor), o.z.abs()), c.force_z), c.force_z);
            c.force_y = addss(mulss(hd.mass, -32.0), c.force_y);
            let agl = subss(hd.part(0xa0).position.y, hd.ground_height_190);
            let clamped_h = if agl > 0.0 { agl } else { 0.0 };
            if clamped_h < 100.0 {
                let cushion = mulss(mulss(hd.mass, 8.0), divss(subss(100.0, clamped_h), 100.0));
                c.force_y = addss(cushion, c.force_y);
            }
        }
        let c2c = self.ctl().collective_norm;
        self.get_3d_drag(c2c, hd, &mut l72, hd.horizontal_speed);
        let fwd = td.drag_scale;
        l72.x = mulss(l72.x, fwd);
        l72.y = mulss(l72.y, fwd);
        l72.z = mulss(fwd, l72.z);
        let side_k = self.lift_coeff(hd);
        let lift_up = mulss(mulss(mulss(side_k, hd.speed), hd.speed), hd.mass);
        let force = {
            let mut c = self.ctl_mut();
            c.force_y = addss(mulss(uy, lift_up), c.force_y);
            c.force_x = addss(mulss(ux, lift_up), c.force_x);
            c.force_z = addss(mulss(uz, lift_up), c.force_z);
            Vector3 { x: c.force_x, y: c.force_y, z: c.force_z }
        };
        let mass = hd.mass;
        self.apply_force(&force, mass, &mut hd.velocity, dt, &l72, &mut hd.speed);
        let (gz, hx) = (hd.velocity.x, hd.velocity.z);
        let (mut gx, mut gy) = (gz, hx);
        let hz = sqrtss(addss(mulss(hx, hx), addss(mulss(gz, gz), 0.0)));
        hd.horizontal_speed = hz;
        if hz > 0.0 {
            let k = divss(K_ONE, hz);
            gx = mulss(gz, k);
            gy = mulss(k, hx);
        }
        let mut f160 = hz;
        if (hd.timer_138.cast_signed()) > 0 {
            hd.timer_138 = cvttss2si(subss(hd.timer_138.cast_signed().to_f32_lossy(), dt)).cast_unsigned();
            f160 = mulss(hd.pitch, 0.125);
            hd.horizontal_speed = f160;
        }
        hd.speed_change = subss(f160, hspeed);
        let step_k = mulss(addss(mulss(gy, hd.facing_z), mulss(gx, hd.facing_x)), f160);
        hd.height = step_k;
        {
            let mut c = self.ctl_mut();
            c.yaw_coupling = mulss(step_k, K_0_0002);
            let cap = c.yaw_coupling;
            c.yaw_coupling = addss(mulss(hd.height, cap), cap);
            if c.yaw_coupling > 1.0 {
                c.yaw_coupling = 1.0;
            }
        }
        let (mut vx, vy, mut vz) = (hd.velocity.x, hd.velocity.y, hd.velocity.z);
        let vmax = addss(mulss(vz, vz), addss(mulss(vx, vx), mulss(vy, vy)));
        let step_x = sqrtss(vmax);
        let step_z = td.max_speed;
        if step_x > step_z && vmax > 0.0 {
            let k = divss(step_z, step_x);
            vx = mulss(vx, k);
            hd.velocity.x = vx;
            hd.velocity.y = mulss(vy, k);
            vz = mulss(vz, k);
            hd.velocity.z = vz;
        }
        hd.step_x = mulss(vx, dt);
        hd.step_z = mulss(vz, dt);
        let mut dz = hd.step_z;
        if hd.state == 0 {
            hd.horizontal_speed = 0.0;
            hd.word_14c = 0;
            hd.word_150 = 0;
            hd.roll_clamped = 0.0;
            hd.step_x = 0.0;
            hd.step_z = 0.0;
            dz = 0.0;
        }
        let dx = hd.step_x;
        let p = hd.part_mut(0xa0);
        p.position.z = addss(dz, p.position.z);
        p.position.x = addss(dx, p.position.x);
    }

    /// Vertical movement. Sets two fields to altitude / 0.3 and another to 0. Inside the terrain's bounds,
    /// the top (max y / 0.3) of the first building at the position (released) and the water level there;
    /// otherwise it is the sea level. A flag is set when that level is above the altitude.
    /// Outside states 5 and 6: vy is stored in a field and its sign in another. vy is zeroed, and nothing moves, while
    /// the rotor is below 400 and the engine is on, or in state 0 with the engine off. In state 0 vy is clamped to >= 0.
    /// The body part's y increases by dt * vy, and a field is its height over the altitude field.
    /// In state 0 when going up, the attitude angles are zeroed.
    pub fn move_y_real<H: HeliHost2 + ?Sized>(&self, this: &H, hd: &mut HeliData, dt: f32) {
        let pos = this.heli_position();
        let alt = this.heli_altitude(&pos);
        let ground_height = divss(alt, K_0_3);
        hd.ground_height_18c = ground_height;
        hd.ground_height_190 = ground_height;
        hd.flag_174 = 0;
        let surface_level = if this.heli_in_bounds(pos.x, pos.z) {
            if let Some(occ) = this.heli_first_occupant_by_position(pos.x, pos.z, OCC_TYPE_BUILDING) {
                let (mut lo, mut hi) = ([0.0f32; 3], [0.0f32; 3]);
                occ.get_bounding_box(&mut lo, &mut hi);
                hd.ground_height_190 = divss(hi[1], K_0_3);
            }
            this.heli_water_level(pos.x, pos.z)
        } else {
            this.heli_sea_level()
        };
        hd.water_above_ground = u32::from(surface_level > alt);
        if hd.state.wrapping_sub(5) < 2 {
            return;
        }
        let mut speed_y = hd.velocity.y;
        hd.vertical_speed = speed_y;
        hd.vertical_sign = if speed_y > 0.0 { 1 } else { 0xffff_ffff };
        if hd.engine_on == 1 && 400.0 > hd.rotor_speed {
            hd.vertical_speed = 0.0;
            hd.velocity.y = 0.0;
            return;
        }
        if hd.state == 0 {
            if hd.engine_on == 0 {
                hd.vertical_speed = 0.0;
                hd.velocity.y = 0.0;
                return;
            }
            if 0.0 > speed_y {
                hd.vertical_speed = 0.0;
                hd.velocity.y = 0.0;
                speed_y = 0.0;
            }
        }
        hd.velocity.y = speed_y;
        let p = hd.part_mut(0xa0);
        p.position.y = addss(mulss(dt, speed_y), p.position.y);
        let py = p.position.y;
        hd.height_over_ground = subss(py, hd.ground_height_18c);
        if hd.state == 0 && hd.vertical_speed > 0.0 {
            hd.pitch = 0.0;
            hd.roll = 0.0;
            hd.word_140 = 0;
            hd.word_150 = 0;
        }
    }

    /// Advances one frame. The progress field is (total - done) / total, with total = `value_8` +
    /// `count_4` * 120 + 30 and done = min(`count_4`, 2) * 120 + a stored field (integer arithmetic).
    /// Three fields are zeroed.
    /// Without bit 0 of `flags`: a negative value forces state 6 (a field is set to 0), otherwise state 6
    /// stops here. With the flag: position = body part * 0.3; state 6 stops; state 5 over the ground (altitude
    /// > y) goes to 6; a negative value enters 5 (a field is set to 0.8).
    /// > Then engine power, attitude, horizontal and vertical movement are updated. Two fields take the body
    /// > part's x and z (two more too when they differ). In state 1, dt is added to a timer field. Three
    /// > temporary transforms are unused and are not computed here.
    pub fn next_frame<H: HeliHost2 + ?Sized>(&self, this: &H, hd: &mut HeliData, dt: f32) {
        let td = *hd.type_data;
        let total = td.value_8.wrapping_add(td.count_4.wrapping_mul(120)).wrapping_add(30).to_f32_lossy();
        let m = if td.count_4 < 3 { td.count_4 } else { 2 };
        let done = m.wrapping_mul(120).wrapping_add(hd.word_204.cast_signed()).to_f32_lossy();
        hd.progress_ratio = divss(subss(total, done), total);
        hd.words_1f0[3] = 0;
        hd.word_200 = 0;
        hd.word_188 = 0;
        if hd.flags & 1 == 0 {
            if hd.type_data_int_f8 < 0 {
                if hd.state != 6 {
                    hd.state = 6;
                    hd.word_1a8 = 0;
                }
                return;
            }
            if hd.state == 6 {
                return;
            }
        } else {
            let p = hd.part(0xa0).position;
            let pos = Vector3 { x: mulss(p.x, K_0_3), y: mulss(p.y, K_0_3), z: mulss(K_0_3, p.z) };
            this.heli_set_position_field(pos);
            let alt = this.heli_altitude(&pos);
            if hd.state == 6 {
                return;
            }
            if hd.state == 5 {
                if alt > this.heli_position().y {
                    hd.state = 6;
                    hd.word_1a8 = 0;
                    return;
                }
            } else if hd.type_data_int_f8 < 0 {
                hd.state = 5;
                hd.value_1a4 = K_0_8;
            }
        }
        self.calculate_engine_power(hd, dt);
        self.yaw_pitch_roll_slide_real(hd, dt);
        self.move_xz_real(this, hd, dt);
        self.move_y_real(this, hd, dt);
        let p = hd.part(0xa0).position;
        hd.start_x_short_b = p.x;
        hd.start_z_short_b = p.z;
        if !(hd.start_x_short_a == p.x && hd.start_z_short_a == p.z) {
            hd.start_x_short_a = p.x;
            hd.start_z_short_a = p.z;
        }
        if hd.state == 1 {
            hd.state1_time = addss(dt, hd.state1_time);
        }
    }

    /// Physics step. While flying (not going home): next frame on `heli_data`, position = body part * 0.3,
    /// orientation = its rotation times the model facing (normalized when > 0), then collision detection.
    /// Going home: the AI control is reset. With behavior 0 or 50 the position moves min(dt / 3, 1) of the way
    /// to `start_position`; when within 1 it snaps there and state 0 is set. Other behaviors clear
    /// the going-home flag. The body part = position / 0.3.
    /// A NaN in the position or in the body part's transform resets to `start_position`, the model facing
    /// and physics init. Then the position is clipped to the world; the body part = position / 0.3, and its
    /// two transforms' translation = position (a flag is set and a counter bumped). The transform is then set on the part's `set_transform`.
    pub fn update_physics<H: HeliHost2 + ?Sized>(&self, this: &H, dt: f32) {
        if self.going_home() == 0 {
            {
                let mut hd = self.hd_mut();
                self.next_frame(this, &mut hd, dt);
                let part = hd.part(0xa0);
                let p = part.position;
                this.heli_set_position_field(Vector3 {
                    x: mulss(p.x, K_0_3),
                    y: mulss(p.y, K_0_3),
                    z: mulss(K_0_3, p.z),
                });
                let m = part.local_transform.rot.rows;
                let f = K_MODEL_FACING;
                let oy = addss(mulss(m[1].z, f.z), addss(mulss(f.y, m[1].y), mulss(f.x, m[1].x)));
                let ox = addss(mulss(f.z, m[0].z), addss(mulss(m[0].y, f.y), mulss(m[0].x, f.x)));
                let oz = addss(mulss(f.z, m[2].z), addss(mulss(m[2].y, f.y), mulss(m[2].x, f.x)));
                let len = sqrtss(addss(mulss(oz, oz), addss(mulss(oy, oy), mulss(ox, ox))));
                let o = if len > 0.0 {
                    let k = divss(K_ONE, len);
                    Vector3 { x: mulss(ox, k), y: mulss(oy, k), z: mulss(oz, k) }
                } else {
                    Vector3 { x: ox, y: oy, z: oz }
                };
                this.heli_set_orientation_field(o);
            }
            self.detect_collisions(this);
        } else {
            self.ai_control_reset(dt);
            let b = this.heli_behavior();
            if b != 50 && b != 0 {
                self.put_going_home(0);
            } else {
                let p = this.heli_position();
                let h = self.start_position();
                let (dx, dy, dz) = (subss(p.x, h.x), subss(p.y, h.y), subss(p.z, h.z));
                let d = sqrtss(addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx))));
                if 1.0 > d {
                    this.heli_set_position_field(h);
                    self.set_helicopter_state(this, 0);
                } else {
                    let t = divss(dt, 3.0);
                    let step = if 1.0 < t { 1.0 } else { t };
                    let keep_weight = subss(1.0, step);
                    this.heli_set_position_field(Vector3 {
                        x: addss(mulss(h.x, step), mulss(p.x, keep_weight)),
                        y: addss(mulss(h.y, step), mulss(p.y, keep_weight)),
                        z: addss(mulss(step, h.z), mulss(keep_weight, p.z)),
                    });
                }
            }
            let k = divss(K_ONE, K_0_3);
            let p = this.heli_position();
            self.hd_mut().part_mut(0xa0).position = Vector3 { x: mulss(p.x, k), y: mulss(p.y, k), z: mulss(k, p.z) };
        }
        let bad = {
            let p = this.heli_position();
            let hd = self.hd();
            let t = &hd.part(0xa0).local_transform;
            let r = t.rot.rows;
            [p.x, p.y, p.z, t.trans_scale[0], t.trans_scale[1], t.trans_scale[2]]
                .iter()
                .chain(r.iter().flat_map(|v| [v.x, v.y, v.z]).collect::<Vec<f32>>().iter())
                .any(|v| v.is_nan())
        };
        if bad {
            let h = self.start_position();
            this.heli_set_position_field(h);
            this.heli_set_orientation_field(K_MODEL_FACING);
            self.physics_init(this, &h);
        }
        let mut p = this.heli_position();
        this.heli_clip_to_world(&mut p);
        this.heli_set_position_field(p);
        let k = divss(K_ONE, K_0_3);
        let t = {
            let mut hd = self.hd_mut();
            let part = hd.part_mut(0xa0);
            part.position = Vector3 { x: mulss(p.x, k), y: mulss(p.y, k), z: mulss(k, p.z) };
            for tr in [&mut part.local_transform, &mut part.set_transform] {
                tr.trans_scale[0] = p.x;
                tr.trans_scale[1] = p.y;
                tr.trans_scale[2] = p.z;
                tr.flags |= 1;
                tr.generation = tr.generation.wrapping_add(1);
            }
            part.set_transform.clone()
        };
        this.heli_set_transform(&t);
    }

    /// Collision detection. Does nothing in state 0. Inside the terrain's bounds, occupants in the bounding box
    /// are collected (buildings first, then the aircraft manager's filter, then a third type). If any exist, the
    /// first one bounces the helicopter ([`Self::collide_with`]) and the list is released.
    /// Then, below 30 over the ground (altitude), y = ground + 30. Or, over the same lot as `start_position`
    /// (including when there is none), y = ground + 2 when that is above y.
    pub fn detect_collisions<H: HeliHost2 + ?Sized>(&self, this: &H) {
        if self.hd().state == 0 {
            return;
        }
        let p0 = this.heli_position();
        let inb = this.heli_in_bounds(p0.x, p0.z);
        if inb {
            let (mut lo, mut hi) = ([0.0f32; 3], [0.0f32; 3]);
            this.heli_bounding_box(&mut lo, &mut hi);
            let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            this.heli_occupants_by_bbox(&mut list, &lo, &hi, OCC_TYPE_BUILDING);
            if list.is_empty() {
                this.heli_occupants_by_bbox_aircraft(&mut list, &lo, &hi);
                if list.is_empty() {
                    this.heli_occupants_by_bbox(&mut list, &lo, &hi, OCC_TYPE_OTHER);
                }
            }
            if !list.is_empty() {
                let occ = list[0].clone();
                self.collide_with(this, &*occ);
                drop(occ);
                this.heli_release_occupant_list(&mut list);
            }
        }
        let p = this.heli_position();
        let alt = this.heli_altitude(&p);
        let top = addss(30.0, alt);
        if top > p.y {
            let a = if inb { this.heli_lot_by_position(&p) } else { None };
            let b = this.heli_lot_by_position(&self.start_position());
            let same = match (&a, &b) {
                (None, None) => true,
                (Some(x), Some(y)) => Rc::ptr_eq(x, y),
                _ => false,
            };
            let y = if same {
                let v = addss(alt, 2.0);
                if !(v > this.heli_position().y) {
                    return;
                }
                v
            } else {
                top
            };
            let mut np = this.heli_position();
            np.y = y;
            this.heli_set_position_field(np);
            self.hd_mut().part_mut(0xa0).position.y = divss(y, K_0_3);
        }
    }

    /// Bounce off the first occupant. Sound 7 is triggered when driven in state 1. The ray from the occupant's
    /// position through the helicopter (times 100) is clipped to its box, with the -y face not tested; the face
    /// nearest the hit point gives the normal.
    /// Side faces: the hit x and z push the body part out. impulse = max(-(v . n), 0.1). Three random draws in
    /// [0, impulse) times 3 kick the pitch, roll and yaw, with signs from the attitude and n. v += n * impulse * 0.03,
    /// with vy kept <= 0.
    /// Top face: the hit y lifts the part and vy = 0. In state 1 (or in state 4 when the drive state's value is
    /// below 0, then 0), landing happens when closer than 8 to `start_position`, which sets state 0. Position = body part * 0.3.
    fn collide_with<H: HeliHost2 + ?Sized>(&self, this: &H, occ: &dyn OccupantInterface) {
        if this.heli_player_drive() && self.hd().state == 1 {
            this.heli_aems_7();
        }
        let mut op = [0.0f32; 3];
        occ.get_position(&mut op);
        let (mut omin, mut omax) = ([0.0f32; 3], [0.0f32; 3]);
        occ.get_bounding_box(&mut omin, &mut omax);
        let (ox, oy, oz) = (op[0], op[1], op[2]);
        let p = this.heli_position();
        let (dx, dy) = (subss(p.x, ox), subss(p.y, oy));
        let mut pz = p.z;
        let (mut vx, mut vy, mut vz) = (mulss(dx, 100.0), mulss(dy, 100.0), mulss(subss(pz, oz), 100.0));
        let scale = |t: f32, vx: &mut f32, vy: &mut f32, vz: &mut f32| {
            *vx = mulss(*vx, t);
            *vy = mulss(*vy, t);
            *vz = mulss(*vz, t);
        };
        if vx > 0.0 && addss(ox, vx) > omax[0] {
            let t = divss(subss(omax[0], ox), vx);
            scale(t, &mut vx, &mut vy, &mut vz);
        }
        if 0.0 > vx && omin[0] > addss(ox, vx) {
            let t = divss(subss(omin[0], ox), vx);
            scale(t, &mut vx, &mut vy, &mut vz);
        }
        if vy > 0.0 && addss(oy, vy) > omax[1] {
            let t = divss(subss(omax[1], oy), vy);
            scale(t, &mut vx, &mut vy, &mut vz);
        }
        if vz > 0.0 && addss(oz, vz) > omax[2] {
            let t = divss(subss(omax[2], oz), vz);
            scale(t, &mut vx, &mut vy, &mut vz);
        }
        if 0.0 > vz && omin[2] > addss(oz, vz) {
            let t = divss(subss(omin[2], oz), vz);
            scale(t, &mut vx, &mut vy, &mut vz);
        }
        let hx = addss(vx, ox);
        let d0 = subss(hx, omin[0]).abs();
        let mut nx: f32 = if f32::MAX > d0 { -1.0 } else { 0.0 };
        let mut ny: f32 = 0.0;
        let mut best = if d0 < f32::MAX { d0 } else { f32::MAX };
        let d1 = subss(hx, omax[0]).abs();
        if best > d1 {
            nx = 1.0;
        }
        let hy = addss(vy, oy);
        let hz = addss(vz, oz);
        best = if d1 < best { d1 } else { best };
        let mut nz = ny;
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
        if ny == 0.0 {
            let v = self.hd().velocity;
            let mut imp = subss(subss(-mulss(v.y, ny), mulss(v.x, nx)), mulss(v.z, nz));
            if subss(hx, ox).abs() > dx.abs() {
                self.hd_mut().part_mut(0xa0).position.x = divss(hx, K_0_3);
                pz = this.heli_position().z;
            }
            imp = if imp > K_0_1 { imp } else { K_0_1 };
            if subss(hz, oz).abs() > subss(pz, oz).abs() {
                self.hd_mut().part_mut(0xa0).position.z = divss(hz, K_0_3);
            }
            let (a64, a7c) = {
                let hd = self.hd();
                (mulss(hd.velocity.z, nx), mulss(hd.velocity.x, nz))
            };
            let d = f64::from(imp);
            let r1 = bounce_random(d);
            {
                let mut hd = self.hd_mut();
                hd.pitch = addss(if 0.0 < hd.pitch { r1 } else { -r1 }, hd.pitch);
            }
            let r2 = bounce_random(d);
            let w = subss(a64, a7c);
            {
                let mut hd = self.hd_mut();
                hd.roll = addss(if 0.0 < w { r2 } else { -r2 }, hd.roll);
            }
            let r3 = bounce_random(d);
            let mut hd = self.hd_mut();
            hd.yaw = addss(if 0.0 < w { -r3 } else { r3 }, hd.yaw);
            let imp2 = mulss(imp, K_0_03);
            hd.velocity.x = addss(mulss(nx, imp2), hd.velocity.x);
            hd.velocity.y = addss(mulss(ny, imp2), hd.velocity.y);
            hd.velocity.z = addss(mulss(nz, imp2), hd.velocity.z);
            if hd.velocity.y > 0.0 {
                hd.velocity.y = 0.0;
            }
        } else {
            let state = {
                let mut hd = self.hd_mut();
                if subss(hy, oy).abs() > dy.abs() {
                    hd.part_mut(0xa0).position.y = divss(hy, K_0_3);
                }
                hd.velocity.y = 0.0;
                hd.state
            };
            let home = match state {
                1 => true,
                4 => match this.heli_drive_state() {
                    Some(s) if 0.0 > s.f3c() => {
                        s.set_f3c(0.0);
                        true
                    }
                    _ => false,
                },
                _ => false,
            };
            if home {
                let p = this.heli_position();
                let h = self.start_position();
                let (dx, dy, dz) = (subss(p.x, h.x), subss(p.y, h.y), subss(p.z, h.z));
                let d = sqrtss(addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx))));
                if 8.0 > d {
                    self.set_helicopter_state(this, 0);
                }
            }
        }
        let q = self.hd().part(0xa0).position;
        this.heli_set_position_field(Vector3 { x: mulss(q.x, K_0_3), y: mulss(q.y, K_0_3), z: mulss(K_0_3, q.z) });
    }

    /// Spotlight and searchlight. Both effects are needed (`searchlight_effect`, `spotlight_effect`). They start
    /// when the view level is 1, a flag is set and the state is not 0; otherwise they stop.
    /// The aim is toward `spotlight_position` from the searchlight's source position when the drive state's aim
    /// weight is 0 or more (stored in the body frame in `spotlight_aim`). Otherwise `spotlight_aim` is turned to
    /// the world. When pointing down, the renderer's ray hit goes to `spotlight_position`; with no hit, or not pointing
    /// down, the spotlight stops.
    /// The drive state gets `spotlight_position` as its spotlight target. The searchlight turns from the default
    /// spotlight aim (`kDefaultSpotlightAim`) to the aim (a flag is set), and the spotlight moves to
    /// `spotlight_position`.
    pub fn update_spotlight<H: HeliHost2 + ?Sized>(&self, this: &H) {
        let (Some(e1), Some(e2)) = (self.searchlight_effect.borrow().clone(), self.spotlight_effect.borrow().clone())
        else {
            return;
        };
        let st = this.heli_drive_state();
        if this.heli_view_level() == 1 && self.spotlight_on() != 0 && self.hd().state != 0 {
            if !e1.is_started() {
                e1.start(VisualEffectTransitionType(0));
            }
            if !e2.is_started() {
                e2.start(VisualEffectTransitionType(0));
            }
        } else {
            if e1.is_started() {
                e1.stop(VisualEffectTransitionType(1));
            }
            if e2.is_started() {
                e2.stop(VisualEffectTransitionType(1));
            }
        }
        let mut l60 = transform_identity();
        e1.get_source_transform(&mut l60);
        let org = Vector3 { x: l60.trans_scale[0], y: l60.trans_scale[1], z: l60.trans_scale[2] };
        let r = self.hd().part(0xa0).local_transform.rot.rows;
        let aim = match &st {
            Some(s) if s.fc8() >= 0.0 => {
                let t = self.spotlight_position();
                let (dx, dy, dz) = (subss(t.x, org.x), subss(t.y, org.y), subss(t.z, org.z));
                let k = divss(K_ONE, sqrtss(addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx)))));
                let a = Vector3 { x: mulss(dx, k), y: mulss(dy, k), z: mulss(k, dz) };
                let lx = addss(mulss(r[2].x, a.z), addss(mulss(r[1].x, a.y), mulss(r[0].x, a.x)));
                let ly = addss(mulss(r[2].y, a.z), addss(mulss(r[1].y, a.y), mulss(r[0].y, a.x)));
                let lz = addss(mulss(a.z, r[2].z), addss(mulss(r[1].z, a.y), mulss(a.x, r[0].z)));
                let n = divss(K_ONE, sqrtss(addss(mulss(lz, lz), addss(mulss(ly, ly), mulss(lx, lx)))));
                self.put_spotlight_aim(Vector3 { x: mulss(lx, n), y: mulss(ly, n), z: mulss(n, lz) });
                a
            }
            _ => {
                let a = self.spotlight_aim();
                let wx = addss(mulss(r[0].z, a.z), addss(mulss(a.y, r[0].y), mulss(a.x, r[0].x)));
                let wy = addss(mulss(a.z, r[1].z), addss(mulss(r[1].y, a.y), mulss(r[1].x, a.x)));
                let wz = addss(mulss(a.z, r[2].z), addss(mulss(r[2].y, a.y), mulss(r[2].x, a.x)));
                let k = divss(K_ONE, sqrtss(addss(mulss(wz, wz), addss(mulss(wy, wy), mulss(wx, wx)))));
                Vector3 { x: mulss(wx, k), y: mulss(k, wy), z: mulss(k, wz) }
            }
        };
        let hit = if 0.0 > aim.y {
            let mut out = self.spotlight_position();
            let h = this.heli_renderer_pick(&org, &aim, &mut out);
            self.put_spotlight_position(out);
            h
        } else {
            false
        };
        if !hit && e2.is_started() {
            e2.stop(VisualEffectTransitionType(1));
        }
        if let Some(s) = &st {
            s.set_f248(self.spotlight_position());
        }
        let (x, y, z, w) = quat_from_to(K_DEFAULT_SPOTLIGHT_AIM, aim);
        l60.rot = quat_matrix(x, y, z, w);
        l60.flags |= 4;
        e1.set_source_transform(&l60);
        let mut l98 = transform_identity();
        e2.get_source_transform(&mut l98);
        let t = self.spotlight_position();
        l98.trans_scale[0] = t.x;
        l98.trans_scale[1] = t.y;
        l98.trans_scale[2] = t.z;
        l98.flags |= 1;
        l98.generation = l98.generation.wrapping_add(1);
        e2.set_source_transform(&l98);
    }

    /// Per-frame tick: updates opacity, animation, state and the active sound, with dt in milliseconds. t = dt * 0.001 (ms to s), times the simulation speed modifier unless driven or chasing a driven automaton (state 52's target, then state 16).
    /// Not in behavior 16: with min(t, 0.2), the pursuit step, physics, lighting, effects and spotlight are updated, then `FinishMove(1, 1)`. The ghost model is always updated. Returns true.
    pub fn do_animation_tick<H: HeliHost2 + ?Sized>(&self, this: &H, _ticks: u32, dt: f32) -> bool {
        this.heli_update_opacity(dt);
        this.heli_update_animation(dt);
        this.heli_do_state_tick(dt);
        this.heli_update_active_sound(dt);
        let mut scaled = !this.heli_player_drive();
        if this.heli_chase_target_driven() {
            scaled = false;
        }
        let mut t = mulss(dt, K_0_001);
        if scaled {
            t = mulss(t, crate::automata::sim_speed_modifier());
        }
        if this.heli_behavior() != 16 {
            let t = if K_0_2 < t { K_0_2 } else { t };
            self.ai_pursue_goal(this, t);
            self.update_physics(this, t);
            this.heli_update_lighting();
            this.heli_update_effects();
            self.update_spotlight(this);
            this.heli_finish_move(true, true);
        }
        this.heli_update_ghost_model();
        true
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-02e: the player drive (TranslatePlayerDriveCommands, DoPlayerDriveTick, OnPlayerTakeOver,
// HandleEnterState, HandleExitState), UpdateEffects, SetOrientation, the call number, the dispatch
// state, GetCLSID and the destructor. The constants are read from the binary.

/// Rotor speed the player's controls need (400).
const E_400: f32 = f32::from_bits(0x43c8_0000);
/// Pitch thresholds for the player's drive: 3.0, 30.0 and 5.0.
const E_3: f32 = f32::from_bits(0x4040_0000);
const E_30: f32 = f32::from_bits(0x41f0_0000);
const E_5: f32 = f32::from_bits(0x40a0_0000);
/// Lower limit of the collective (-150).
const E_NEG_150: f32 = f32::from_bits(0xc316_0000);
/// Distance from the start at which take-off ends (state 4 to 1): 32.0.
const E_32: f32 = f32::from_bits(0x4200_0000);
const E_0_01: f32 = f32::from_bits(0x3c23_d70a);
/// Height below which `heli_closetoground` runs.
const E_60: f32 = f32::from_bits(0x4270_0000);
/// Half, as an `f32`.
const E_0_5: f32 = f32::from_bits(0x3f00_0000);
/// Inactive drive command value, -1.0.
const K_DRIVE_COMMAND_INACTIVE: f32 = f32::from_bits(0xbf80_0000);
/// Shell count (15) and firing delay (2000.0), copied into the state on entry.
const SI_NUMBER_SHELLS: u32 = 15;
const FIRING_MILLISECOND_DELAY: f32 = f32::from_bits(0x44fa_0000);

/// Absolute value by clearing the sign bit; a NaN keeps its payload.
fn andps_abs(v: f32) -> f32 {
    f32::from_bits(v.to_bits() & 0x7fff_ffff)
}

/// `rsqrtss` as the libm acosf runs it (copy of watercraft.rs's, validated there).
fn rsqrtss(d: f32) -> f32 {
    (1.0 / f64::from(d).sqrt()).to_f32_lossy()
}

/// `acosf` as the macOS `x86_64` libm provides it, which is not correctly rounded.
/// A copy of the transcription in watercraft.rs, kept private there.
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

/// The player drive state (state 16), as the R-O1-02e functions use its fields.
pub trait HeliPlayerDrive {
    fn f32_at(&self, off: usize) -> f32;
    fn set_f32_at(&mut self, off: usize, v: f32);
    fn u32_at(&self, off: usize) -> u32;
    fn set_u32_at(&mut self, off: usize, v: u32);
    fn u8_at(&self, off: usize) -> u8;
    fn set_u8_at(&mut self, off: usize, v: u8);
    /// The player drive command block.
    fn commands(&mut self) -> &mut crate::automata::PlayerDriveCommands;
}

/// The 4-byte member of the player drive state at `off`, as raw bits (a float by `to_bits`):
/// the original reads the state by offset; here each member declared in automata.rs answers for
/// its own bytes (`fa8` covers the first range and is the one the rest reads; `cmds` covers the
/// rest).
fn pd_word(s: &PD, off: usize) -> u32 {
    let b = f32::to_bits;
    match off {
        0x38 => b(s.speed_38),
        0x3c => b(s.speed),
        0x40 => b(s.value_40),
        0x44 => b(s.value_44),
        0x48..=0x50 => b(s.orientation_48[(off - 0x48) / 4]),
        0x54..=0x5c => b(s.position_54[(off - 0x54) / 4]),
        0x60..=0x68 => b(s.orientation_60[(off - 0x60) / 4]),
        0x6c => s.value_6c,
        0x70 => s.damage,
        0xa8..=0xd8 => b(s.command_press_times[(off - 0xa8) / 4]),
        0xdc..=0x10c => b(s.cmds.previous_press_times[(off - 0xdc) / 4]),
        0x120..=0x150 => s.ints_120[(off - 0x120) / 4].cast_unsigned(),
        0x154..=0x184 => s.cmds.repeat_limit[(off - 0x154) / 4].cast_unsigned(),
        0x188..=0x1b8 => s.cmds.repeat_count[(off - 0x188) / 4].cast_unsigned(),
        0x1bc..=0x1ec => b(s.cmds.repeat_delay[(off - 0x1bc) / 4]),
        0x1f0..=0x220 => b(s.cmds.repeat_timer[(off - 0x1f0) / 4]),
        0x240 => s.mouse_x.cast_unsigned(),
        0x244 => s.mouse_y.cast_unsigned(),
        0x248..=0x250 => b(s.spotlight_target[(off - 0x248) / 4]),
        0x258 => s.value_258.trunc::<u32>(),
        0x25c => (s.value_258 >> 32) as u32,
        0x260 => b(s.angle_260),
        0x264..=0x294 => b(s.gauges[(off - 0x264) / 4]),
        0x298 => s.cell_x.cast_unsigned(),
        0x29c => s.cell_z.cast_unsigned(),
        _ => panic!("tAutomataStatePlayerDrive +{off:#x}: no 4-byte member there (automata.rs)"),
    }
}

/// [`pd_word`]'s store: the bits go to the member at `off` unchanged.
fn pd_set_word(s: &mut PD, off: usize, v: u32) {
    let f = f32::from_bits(v);
    match off {
        0x38 => s.speed_38 = f,
        0x3c => s.speed = f,
        0x40 => s.value_40 = f,
        0x44 => s.value_44 = f,
        0x48..=0x50 => s.orientation_48[(off - 0x48) / 4] = f,
        0x54..=0x5c => s.position_54[(off - 0x54) / 4] = f,
        0x60..=0x68 => s.orientation_60[(off - 0x60) / 4] = f,
        0x6c => s.value_6c = v,
        0x70 => s.damage = v,
        0xa8..=0xd8 => s.command_press_times[(off - 0xa8) / 4] = f,
        0xdc..=0x10c => s.cmds.previous_press_times[(off - 0xdc) / 4] = f,
        0x120..=0x150 => s.ints_120[(off - 0x120) / 4] = v.cast_signed(),
        0x154..=0x184 => s.cmds.repeat_limit[(off - 0x154) / 4] = v.cast_signed(),
        0x188..=0x1b8 => s.cmds.repeat_count[(off - 0x188) / 4] = v.cast_signed(),
        0x1bc..=0x1ec => s.cmds.repeat_delay[(off - 0x1bc) / 4] = f,
        0x1f0..=0x220 => s.cmds.repeat_timer[(off - 0x1f0) / 4] = f,
        0x240 => s.mouse_x = v.cast_signed(),
        0x244 => s.mouse_y = v.cast_signed(),
        0x248..=0x250 => s.spotlight_target[(off - 0x248) / 4] = f,
        0x258 => s.value_258 = (s.value_258 & !0xffff_ffff) | u64::from(v),
        0x25c => s.value_258 = (s.value_258 & 0xffff_ffff) | (u64::from(v) << 32),
        0x260 => s.angle_260 = f,
        0x264..=0x294 => s.gauges[(off - 0x264) / 4] = f,
        0x298 => s.cell_x = v.cast_signed(),
        0x29c => s.cell_z = v.cast_signed(),
        _ => panic!("tAutomataStatePlayerDrive +{off:#x}: no 4-byte member there (automata.rs)"),
    }
}

/// The byte member of the player drive state at `off` (the short press bytes are in `cmds`, as is
/// one more byte).
fn pd_byte(s: &mut PD, off: usize) -> &mut u8 {
    match off {
        0x110..=0x11c => &mut s.cmds.short_press[off - 0x110],
        0x224..=0x230 => &mut s.cmds.active[off - 0x224],
        0x231..=0x23d => &mut s.command_flags[off - 0x231],
        0x254 => &mut s.speed_flag,
        0x255 => &mut s.toggle_255,
        _ => panic!("tAutomataStatePlayerDrive +{off:#x}: no byte member there (automata.rs)"),
    }
}

impl HeliPlayerDrive for crate::automata::AutomataStatePlayerDrive {
    fn f32_at(&self, off: usize) -> f32 {
        f32::from_bits(pd_word(self, off))
    }
    fn set_f32_at(&mut self, off: usize, v: f32) {
        pd_set_word(self, off, v.to_bits());
    }
    fn u32_at(&self, off: usize) -> u32 {
        pd_word(self, off)
    }
    fn set_u32_at(&mut self, off: usize, v: u32) {
        pd_set_word(self, off, v);
    }
    fn u8_at(&self, off: usize) -> u8 {
        match off {
            0x110..=0x11c => self.cmds.short_press[off - 0x110],
            0x224..=0x230 => self.cmds.active[off - 0x224],
            0x231..=0x23d => self.command_flags[off - 0x231],
            0x254 => self.speed_flag,
            0x255 => self.toggle_255,
            _ => panic!("tAutomataStatePlayerDrive +{off:#x}: no byte member there (automata.rs)"),
        }
    }
    fn set_u8_at(&mut self, off: usize, v: u8) {
        *pd_byte(self, off) = v;
    }
    /// The command block (`cmds`).
    /// The first field is taken from `fa8`, as the player drive tick does before translating the
    /// player drive commands.
    /// There is only one copy of the first field: `fa8` is kept as is, and the base translation only
    /// reads it.
    fn commands(&mut self) -> &mut crate::automata::PlayerDriveCommands {
        self.cmds.press_times = self.command_press_times;
        &mut self.cmds
    }
}

/// The calls of the R-O1-02e bodies outside the helicopter (blanket impl below for the real class;
/// the provided bodies are the real class's, through [`HeliHost::heli_class`]).
pub trait HeliHost3: HeliHost2 {
    /// Base translation of player drive commands, called directly.
    fn heli_base_translate_player_drive_commands(&self, s: &mut dyn HeliPlayerDrive, dt: f32) -> bool {
        Automaton::translate_player_drive_commands(s.commands(), dt)
    }
    /// Updates the base's model reg effects.
    fn heli_base_reg_effects_update(&self) {
        let h = class_of(self);
        h.automaton().reg_effects.borrow_mut().update();
    }
    /// Starts the named effect set on the base's registry, with `0, false`.
    fn heli_base_start_named_effects(&self, name: &str) -> bool {
        let h = class_of(self);
        h.automaton().reg_effects.borrow_mut().start_named_effects(
            &EngineString::from_str(name),
            VisualEffectTransitionType(0),
            false,
        )
    }
    /// Gets the occupant view of the automaton, then checks whether it is in the occupant group
    /// `id`.
    fn heli_is_occupant_group(&self, id: u32) -> bool {
        let h = class_of(self);
        AutomatonInterface::as_occupant(h).expect("AsOccupant").is_occupant_group(id)
    }
    /// Starts sound `ev` through the AEMS service.
    fn heli_aems_start_sound(&self, ev: u32) {
        ::av_lib::sl_accessor::aems()
            .expect("SL::AEMS() null: the original crashes")
            .start_sound(av_iface::AEMSEvents_AEMSEventType(ev));
    }
    /// Ends sound `ev` through the AEMS service.
    fn heli_aems_end_sound(&self, ev: u32) {
        ::av_lib::sl_accessor::aems()
            .expect("SL::AEMS() null: the original crashes")
            .end_sound(av_iface::AEMSEvents_AEMSEventType(ev));
    }
    /// Finds the scene point under screen point (x, y) by picking the terrain through the renderer, with both flags true.
    /// Writes the result to `out`.
    fn heli_renderer_pick_screen(&self, x: i32, y: i32, out: &mut Vector3) -> bool {
        let r = ctx().renderer();
        let mut v = [out.x, out.y, out.z];
        let hit = r.pick_terrain_screen(x, y, &mut v, true, true);
        *out = Vector3 { x: v[0], y: v[1], z: v[2] };
        hit
    }
    /// Sets the speed tween's desired value to `d`, with `x`.
    fn heli_speed_set_desired(&self, x: f32, d: f32) {
        let h = class_of(self);
        let a = h.automaton();
        let mut t = a.rd(|s| s.speed_tween);
        crate::automata::tween_set_desired(&mut t, x, d);
        a.put_speed_tween(t);
    }
    /// Returns the automaton's current state.
    fn heli_get_state(&self) -> Option<Rc<RefCell<av_iface::tAutomataState>>> {
        let h = class_of(self);
        AutomatonInterface::get_state(h)
    }
    /// The state as tAutomataStatePlayerDrive.
    fn heli_with_player_drive(
        &self,
        s: &Rc<RefCell<av_iface::tAutomataState>>,
        f: &mut dyn FnMut(&mut dyn HeliPlayerDrive),
    ) {
        let mut b = s.borrow_mut();
        f(b.as_state_mut::<crate::automata::AutomataStatePlayerDrive>().expect("tAutomataStatePlayerDrive"));
    }
    /// Translates the player drive commands of state `s`, over `dt`.
    fn heli_translate_player_drive_commands(&self, s: Option<&Rc<RefCell<av_iface::tAutomataState>>>, dt: f32) -> bool {
        let h = class_of(self);
        // Nothing overrides this, so slot 128 is the helicopter's own translation.
        let s = s.expect("GetState() null: the original crashes");
        let mut r = false;
        h.heli_with_player_drive(s, &mut |d| r = h.helicopter().translate_player_drive_commands(h, d, dt));
        r
    }
    /// Writes the automaton's actual speed directly.
    fn heli_set_actual_speed(&self, v: f32) {
        let h = class_of(self);
        h.automaton().put_actual_speed(v);
    }
    /// Maps the position (x, z) to a cell of the occupant manager, storing the result in the state's
    /// cell fields.
    fn heli_occupant_manager_cell(&self, x: f32, z: f32, s: &Rc<RefCell<av_iface::tAutomataState>>) {
        let h = class_of(self);
        let om = ctx().occupant_manager();
        h.heli_with_player_drive(s, &mut |d| {
            let (mut cx, mut cz) = (d.u32_at(0x298).cast_signed(), d.u32_at(0x29c).cast_signed());
            om.position_to_occupant_manager_cell(x, z, &mut cx, &mut cz);
            d.set_u32_at(0x298, cx.cast_unsigned());
            d.set_u32_at(0x29c, cz.cast_unsigned());
        });
    }
    /// Base effects update, called directly.
    fn heli_base_update_effects(&self) -> bool {
        let h = class_of(self);
        h.automaton().update_effects()
    }
    /// Delegates to the aircraft's enter-state handling.
    fn heli_aircraft_handle_enter_state(&self, s: &Rc<RefCell<av_iface::tAutomataState>>) {
        let h = class_of(self);
        h.aircraft().handle_enter_state(h.as_class(), s);
    }
    /// Delegates to the aircraft's exit-state handling.
    fn heli_aircraft_handle_exit_state(&self, s: Option<&Rc<RefCell<av_iface::tAutomataState>>>) -> bool {
        let h = class_of(self);
        h.aircraft().handle_exit_state(h.as_class(), s)
    }
    /// Base orientation setter, called directly.
    fn heli_base_set_orientation(&self, p: &[f32; 3]) {
        let h = class_of(self);
        h.automaton().set_orientation(h.as_class(), p);
    }
    /// Gets the city's automata controller manager.
    fn heli_controller_manager(&self) -> Option<Rc<dyn av_iface::AutomataControllerManagerInterface>> {
        ctx().city().get_automata_controller_manager()
    }
    /// Gets the occupant view of the automaton.
    fn heli_as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        let h = class_of(self);
        AutomatonInterface::as_occupant(h)
    }
    /// Sends a callback message with `event` and `data`.
    fn heli_send_callback_msg(&self, event: u32, payload: u32) {
        let h = class_of(self);
        AutomatonClass::send_callback_msg(h, event, payload);
    }
}

/// Every method is the provided one (the real class through [`HeliHost::heli_class`]).
impl<T: HelicopterClass + ?Sized> HeliHost3 for T {}

impl Helicopter {
    /// Call number stored in `call_number`.
    pub fn get_call_number(&self) -> u16 {
        self.call_number()
    }

    /// Stores `n` as the call number in `call_number`.
    pub fn set_call_number(&self, n: u16) {
        self.put_call_number(n);
    }

    /// Dispatch state stored in `dispatch_state`.
    pub fn get_dispatch_state(&self) -> av_iface::DispatchManagerDispatchState {
        av_iface::DispatchManagerDispatchState(self.dispatch_state())
    }

    /// Returns the class ID, `0x8ba98eda`.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_HELICOPTER
    }

    /// Per-frame player drive command handling; `dt` is in milliseconds. The base translation runs first.
    /// Firing (when the fire command is 0 or more): updates the base reg effects and, if armed, starts `helicoptermissle`, or else `ufolaser`. Effects are started, not created.
    /// Either one disarms (both armed flags cleared) and increments a counter.
    /// Group 0x4308: AEMS sound 11 stops while the command is `kDriveCommand_INACTIVE`, otherwise it starts.
    /// Engine off: yaw, pitch and collective are zeroed, and if the collective input is 0 or more the engine starts (state 4).
    /// Engine on with the rotor at 400: t = dt * 0.001.
    /// Yaw follows the yaw input at a fixed rate; another rate scales it against the motion, otherwise it decays by 1 - 2t, snapping to 0 below 1.
    /// Pitch follows the pitch input, or the yaw input by ground speed: under 3 pitches up, over 30 down, otherwise it decays by 1 - t, snapping to 0 below 5. Its rate is a separate value. Both are
    /// clamped to +-100.
    /// Collective follows the collective input at a rate, holding `start_altitude` = the part's y * 0.3. With neither input, it uses hover control when flying. Clamped to [-150, 100].
    /// Always: the controls are read from the state and attitude. Two heli data values are set to 0, and one more value is set to the flag's value.
    /// Aiming (when the aim input is 0 or more) picks `spotlight_position` under the mouse (the mouse position, copied to the hit point on a hit), and sets the flag and the other value to 1.
    /// In state 4, if farther than 32 from `start_position`, switches to state 1.
    /// The speed tween gets |velocity * 0.3| * 0.001. One value is the type's angle in radians times yaw * 0.01, and another is the type's angle in radians.
    /// Returns true.
    pub fn translate_player_drive_commands<H: HeliHost3 + ?Sized>(
        &self,
        this: &H,
        s: &mut dyn HeliPlayerDrive,
        dt: f32,
    ) -> bool {
        this.heli_base_translate_player_drive_commands(s, dt);
        if s.f32_at(0xc4) >= 0.0 {
            this.heli_base_reg_effects_update();
            if s.u8_at(0x22b) != 0 {
                let fired = this.heli_base_start_named_effects("helicoptermissle")
                    || this.heli_base_start_named_effects("ufolaser");
                if fired {
                    s.set_u32_at(0x20c, 0);
                    s.set_u8_at(0x22b, 0);
                    s.set_u32_at(0x1a4, s.u32_at(0x1a4).wrapping_add(1));
                }
            }
        }
        if this.heli_is_occupant_group(0x4308) {
            if s.f32_at(0xcc) == K_DRIVE_COMMAND_INACTIVE {
                this.heli_aems_end_sound(11);
            } else {
                this.heli_aems_start_sound(11);
            }
        }
        if self.hd().engine_on == 0 {
            s.set_f32_at(0x6c, 0.0);
            s.set_f32_at(0x38, 0.0);
            s.set_f32_at(0x3c, 0.0);
            if s.f32_at(0xbc) >= 0.0 {
                self.set_helicopter_state(this, 4);
            }
        }
        let (engine, rotor) = {
            let hd = self.hd();
            (hd.engine_on, hd.rotor_speed)
        };
        if engine == 1 && rotor >= E_400 {
            let dt_sec = mulss(dt, K_0_001);
            let fb0 = s.f32_at(0xb0);
            let (f3c8, f3d0, f3c4) = (self.yaw_rate(), self.counter_motion_factor(), self.pitch_rate());
            // Yaw.
            let f6c = s.f32_at(0x6c);
            let yaw_next = if fb0 >= 0.0 {
                let k = if f6c > 0.0 { mulss(f3d0, f3c8) } else { f3c8 };
                subss(f6c, mulss(k, dt_sec))
            } else if s.f32_at(0xb4) >= 0.0 {
                let k = if 0.0 > f6c { mulss(f3d0, f3c8) } else { f3c8 };
                addss(f6c, mulss(k, dt_sec))
            } else {
                let decay_factor = subss(1.0, addss(dt_sec, dt_sec));
                let v = mulss(if decay_factor > 0.0 { decay_factor } else { 0.0 }, f6c);
                if 1.0 > andps_abs(v) { 0.0 } else { v }
            };
            s.set_f32_at(0x6c, clampf(yaw_next, -100.0, 100.0));
            // Pitch.
            let f38 = s.f32_at(0x38);
            let up = |f38: f32| {
                let k = if 0.0 > f38 { mulss(f3d0, f3c4) } else { f3c4 };
                addss(f38, mulss(k, dt_sec))
            };
            let down = |f38: f32| {
                let k = if f38 > 0.0 { mulss(f3d0, f3c4) } else { f3c4 };
                subss(f38, mulss(k, dt_sec))
            };
            let decay = |f38: f32| {
                let pitch_next = subss(1.0, dt_sec);
                let v = mulss(if pitch_next > 0.0 { pitch_next } else { 0.0 }, f38);
                if E_5 > andps_abs(v) { 0.0 } else { v }
            };
            let pitch_out = if s.f32_at(0xa8) >= 0.0 {
                up(f38)
            } else if s.f32_at(0xac) >= 0.0 {
                down(f38)
            } else if fb0 >= 0.0 || s.f32_at(0xb4) >= 0.0 {
                let lift_next = {
                    let hd = self.hd();
                    let a = mulss(hd.velocity.x, K_0_3);
                    let b = mulss(hd.velocity.z, K_0_3);
                    sqrtss(addss(mulss(b, b), addss(0.0, mulss(a, a))))
                };
                if E_3 > lift_next {
                    up(f38)
                } else if lift_next > E_30 {
                    down(f38)
                } else {
                    decay(f38)
                }
            } else {
                decay(f38)
            };
            s.set_f32_at(0x38, clampf(pitch_out, -100.0, 100.0));
            // Collective.
            let held = if s.f32_at(0xbc) >= 0.0 {
                s.set_f32_at(0x3c, addss(mulss(dt_sec, self.collective_rate()), s.f32_at(0x3c)));
                true
            } else if s.f32_at(0xc0) >= 0.0 {
                s.set_f32_at(0x3c, subss(s.f32_at(0x3c), mulss(dt_sec, self.collective_rate())));
                true
            } else {
                if self.hd().state != 0 {
                    // The altitude is computed and thrown away.
                    let _ = this.heli_altitude(&this.heli_position());
                    self.ai_control_hover(this, self.start_altitude(), dt_sec);
                    let c8 = self.ctl().collective;
                    s.set_f32_at(0x3c, c8);
                }
                false
            };
            if held {
                let y = self.hd().part(0xa0).position.y;
                self.put_start_altitude(mulss(y, K_0_3));
            }
            let c = s.f32_at(0x3c);
            s.set_f32_at(0x3c, clampf(c, E_NEG_150, 100.0));
        }
        // Controls are read from the state and the attitude.
        {
            let mut c = self.ctl_mut();
            let f6c = s.f32_at(0x6c);
            c.roll_control = f6c;
            c.pitch_control = -s.f32_at(0x38);
            c.collective = s.f32_at(0x3c);
            let n = -f6c;
            c.yaw_control = if 100.0 < f6c {
                -100.0
            } else if 100.0 < n {
                100.0
            } else {
                n
            };
        }
        self.set_attitude(s.f32_at(0x38), s.f32_at(0x6c));
        {
            let mut hd = self.hd_mut();
            hd.word_158 = 0;
            hd.word_140 = 0;
        }
        self.put_spotlight_on(s.u8_at(0x255));
        if s.f32_at(0xc8) >= 0.0 {
            let (x, y) = (s.u32_at(0x240).cast_signed(), s.u32_at(0x244).cast_signed());
            let mut out = self.spotlight_position();
            let hit = this.heli_renderer_pick_screen(x, y, &mut out);
            self.put_spotlight_position(out);
            if hit {
                s.set_f32_at(0x248, out.x);
                s.set_f32_at(0x24c, out.y);
                s.set_f32_at(0x250, out.z);
            }
            s.set_u8_at(0x255, 1);
            self.put_spotlight_on(1);
        }
        // Distance from the start position, and the speed.
        let p = this.heli_position();
        let st = self.start_position();
        let dy = subss(st.y, p.y);
        let dx = subss(st.x, p.x);
        let dz = subss(st.z, p.z);
        let d = sqrtss(addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx))));
        let (speed, state, td_fc) = {
            let hd = self.hd();
            let vx = mulss(hd.velocity.x, K_0_3);
            let vy = mulss(hd.velocity.y, K_0_3);
            let vz = mulss(K_0_3, hd.velocity.z);
            (sqrtss(addss(mulss(vz, vz), addss(mulss(vy, vy), mulss(vx, vx)))), hd.state, hd.type_data.max_roll_angle)
        };
        if d > E_32 && state == 4 {
            self.set_helicopter_state(this, 1);
        }
        this.heli_speed_set_desired(mulss(speed, K_0_001), 0.0);
        let scale = mulss(s.f32_at(0x6c), E_0_01);
        s.set_f32_at(0x264, mulss(mulss(td_fc, K_DECIDEG_TO_RAD), scale));
        s.set_f32_at(0x260, mulss(K_DECIDEG_TO_RAD, td_fc));
        true
    }

    /// Player drive tick; `dt` is in milliseconds. The step is t = min(0.2, 0.001 * dt).
    /// Gets the state and runs its drive-command translation with `dt`.
    /// Then updates physics with t, lighting, effects and spotlight, and finishes the move (1, 1).
    /// Speed is the distance moved divided by dt.
    /// With a state, the position is registered with the occupant manager cell.
    /// Returns true.
    pub fn do_player_drive_tick<H: HeliHost3 + ?Sized>(&self, this: &H, dt: f32) -> bool {
        self.do_player_drive_tick_with(this, dt, &mut |t| self.update_physics(this, t), &mut || {
            self.update_spotlight(this);
        })
    }

    /// The drive tick body, with the physics and spotlight updates passed in as parameters, so tests can supply stand-ins for them.
    fn do_player_drive_tick_with<H: HeliHost3 + ?Sized>(
        &self,
        this: &H,
        dt: f32,
        physics: &mut dyn FnMut(f32),
        spotlight: &mut dyn FnMut(),
    ) -> bool {
        // Scales dt by 0.001 and clamps the result to at most 0.2. A NaN product yields 0.2.
        let scaled_dt = mulss(K_0_001, dt);
        let t = if K_0_2 < scaled_dt { K_0_2 } else { scaled_dt };
        let p0 = this.heli_position();
        let s = this.heli_get_state();
        this.heli_translate_player_drive_commands(s.as_ref(), dt);
        physics(t);
        this.heli_update_lighting();
        this.heli_update_effects();
        spotlight();
        this.heli_finish_move(true, true);
        let p = this.heli_position();
        let dy = subss(p.y, p0.y);
        let dx = subss(p.x, p0.x);
        let dz = subss(p.z, p0.z);
        let v = divss(sqrtss(addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx)))), dt);
        this.heli_set_actual_speed(v);
        if let Some(s) = s {
            this.heli_occupant_manager_cell(p.x, p.z, &s);
        }
        true
    }

    /// Updates the helicopter's effects, using the 3D view level and the altitude of the position.
    /// `heli_closetoground`: started if not running, while within terrain bounds, at view level 1, flying, and less than 60 above ground. Its source transform is moved to the position. Otherwise it is stopped.
    /// `aircraftindicate`: at view level 1 and driven (state 16 found), its transform is identity at (x, altitude, z), with its first two flags set to 1. Started if not running, otherwise stopped.
    /// Then both helicopter reg effect sets are updated, and the base effects are updated.
    pub fn update_effects<H: HeliHost3 + ?Sized>(&self, this: &H) -> bool {
        let level = this.heli_view_level();
        let alt = this.heli_altitude(&this.heli_position());
        let e350 = self.close_to_ground_effect.borrow().clone();
        if let Some(e) = e350 {
            let p = this.heli_position();
            let inb = this.heli_in_bounds(p.x, p.z);
            let close = if level == 1 && self.hd().state != 0 { (E_60 > subss(p.y, alt)) & inb } else { false };
            let started = e.is_started();
            if close {
                if !started {
                    e.start(VisualEffectTransitionType(0));
                }
                let mut t = transform_identity();
                e.get_source_transform(&mut t);
                let q = this.heli_position();
                t.trans_scale[0] = q.x;
                t.trans_scale[1] = q.y;
                t.trans_scale[2] = q.z;
                t.flags |= 1;
                t.generation = t.generation.wrapping_add(1);
                e.set_source_transform(&t);
            } else if started {
                e.stop(VisualEffectTransitionType(0));
            }
        }
        let e358 = self.aircraft_indicate_effect.borrow().clone();
        if let Some(e) = e358 {
            if level == 1 && this.heli_find_state(16) {
                let mut t = transform_identity();
                let q = this.heli_position();
                t.trans_scale[0] = q.x;
                t.trans_scale[1] = alt;
                t.trans_scale[2] = q.z;
                t.generation = 1;
                t.flags = 1;
                e.set_effect_transform(&t);
                if !e.is_started() {
                    e.start(VisualEffectTransitionType(0));
                }
            } else if e.is_started() {
                e.stop(VisualEffectTransitionType(0));
            }
        }
        self.engine_off_effects.borrow_mut().update();
        self.engine_on_effects.borrow_mut().update();
        this.heli_base_update_effects()
    }

    /// Records the position's y as the hover height (`start_altitude`).
    /// If driven (state 16 found): when flying in player drive, plays sound 8 through AEMS. When in state 0 with the engine on, switches to state 4.
    pub fn on_player_take_over<H: HeliHost3 + ?Sized>(&self, this: &H) {
        self.put_start_altitude(this.heli_position().y);
        if !this.heli_find_state(16) {
            return;
        }
        let (state, engine) = {
            let hd = self.hd();
            (hd.state, hd.engine_on)
        };
        if state == 1 {
            if this.heli_player_drive() {
                this.heli_aems_start_sound(8);
            }
        } else if state == 0 && engine == 1 {
            self.set_helicopter_state(this, 4);
        }
    }

    /// The aircraft enter-state handling runs first.
    /// Entering the player drive (16): loads drive parameters from the type data, takes over the helicopter, sets two of the state's values to -100 and 100, sets the shell count to siNumberShells, sets the counter to 0, and sets the firing delay.
    /// The aircraft handler returns nothing here, so no bool is passed through. It reads the state first, so no separate null check is needed.
    pub fn handle_enter_state<H: HeliHost3 + ?Sized>(&self, this: &H, s: &Rc<RefCell<av_iface::tAutomataState>>) {
        this.heli_aircraft_handle_enter_state(s);
        if s.borrow().base().qword_8.trunc::<u32>() != 16 {
            return;
        }
        {
            let mut hd = self.hd_mut();
            self.load_player_drive_parameters(this, &mut hd.type_data);
        }
        self.on_player_take_over(this);
        this.heli_with_player_drive(s, &mut |d| {
            d.set_f32_at(0x40, -100.0);
            d.set_f32_at(0x44, 100.0);
            d.set_u32_at(0x170, SI_NUMBER_SHELLS);
            d.set_u32_at(0x1a4, 0);
            d.set_f32_at(0x1d8, FIRING_MILLISECOND_DELAY);
        });
    }

    /// Returns the aircraft exit-state handler's result.
    /// Leaving the player drive (16): loads drive parameters from the type data, and sets two heli data values from the type data.
    /// Leaving 53: sets the dispatch state to 2.
    pub fn handle_exit_state<H: HeliHost3 + ?Sized>(
        &self,
        this: &H,
        s: Option<&Rc<RefCell<av_iface::tAutomataState>>>,
    ) -> bool {
        let r = this.heli_aircraft_handle_exit_state(s);
        let Some(s) = s else { return r };
        let id = s.borrow().base().qword_8.trunc::<u32>();
        if id == 53 {
            this.heli_set_dispatch_state(2);
        } else if id == 16 {
            {
                let mut hd = self.hd_mut();
                self.load_drive_parameters(this, &mut hd.type_data);
            }
            let mut hd = self.hd_mut();
            let v = hd.type_data.mass;
            hd.mass_114 = v;
            hd.mass = v;
        }
        r
    }

    /// Runs the base orientation set first.
    /// Then, with `heli_data`, computes the heading as the rotation angle from the model facing to the orientation, in tenths of a degree.
    /// The rotation is a quaternion: parallel gives identity; opposite gives 180 degrees about an axis chosen from the model facing alone; otherwise it uses the normalized cross product.
    /// The angle is 2 * acos(w), negative when the axis' y is negative. The axis is divided by sin, or taken as 1 when sin is below 0.0001.
    /// Converted with 572.9578 (radians to tenths of a degree).
    /// Returns nothing.
    pub fn set_orientation<H: HeliHost3 + ?Sized>(&self, this: &H, p: &[f32; 3]) {
        this.heli_base_set_orientation(p);
        let mut hdb = self.heli_data.borrow_mut();
        let Some(hd) = hdb.as_deref_mut() else { return };
        let m = K_MODEL_FACING;
        let o = this.heli_orientation();
        let dot = addss(mulss(m.z, o.z), addss(mulss(m.y, o.y), mulss(m.x, o.x)));
        let (qx, qw);
        if dot >= K_0_9999 {
            qx = 0.0;
            qw = 1.0;
        } else if -K_0_9999 >= dot {
            let perp_sq = addss(mulss(m.y, m.y), mulss(m.x, m.x));
            let small = K_AXIS_EPS > perp_sq;
            let axis_z = if small { -m.z } else { 0.0 };
            let axis_x = if small { m.x } else { -m.y };
            let axis_y = if perp_sq < K_AXIS_EPS { 0.0 } else { m.x };
            let n = sqrtss(addss(mulss(axis_x, axis_x), addss(mulss(axis_y, axis_y), mulss(axis_z, axis_z))));
            qx = mulss(divss(K_ONE, n), axis_y);
            qw = 0.0;
        } else {
            let cross_x = subss(mulss(m.y, o.z), mulss(o.y, m.z));
            let cross_y = subss(mulss(m.z, o.x), mulss(o.z, m.x));
            let cross_z = subss(mulss(m.x, o.y), mulss(o.x, m.y));
            let cross_len =
                sqrtss(addss(mulss(cross_z, cross_z), addss(mulss(cross_y, cross_y), mulss(cross_x, cross_x))));
            let k = mulss(divss(K_ONE, cross_len), cross_y);
            qx = mulss(sqrtss(mulss(subss(1.0, dot), E_0_5)), k);
            qw = sqrtss(mulss(addss(dot, 1.0), E_0_5));
        }
        let sin_half = sqrtss(subss(1.0, mulss(qw, qw)));
        let angle = acosf(qw);
        let full_angle = addss(angle, angle);
        let abs37 = if sin_half < 0.0 { -sin_half } else { sin_half };
        let inv = if abs37 < K_VEC_EPS { 1.0 } else { divss(1.0, sin_half) };
        let a = if mulss(inv, qx) < 0.0 { -full_angle } else { full_angle };
        hd.yaw = mulss(a, K_RAD_TO_DECIDEG);
    }

    /// Does nothing if already in dispatch state `s`.
    /// With the dispatch state (state 54 found) and the city's automata controller manager: state 5 adds the `riot_police_repulsor` controller to the occupant. Other states remove its controllers.
    /// Then records `s` and sends callback message 7 with `s`.
    pub fn set_dispatch_state<H: HeliHost3 + ?Sized>(&self, this: &H, s: u32) {
        if self.dispatch_state() == s {
            return;
        }
        if this.heli_find_state(54)
            && let Some(cm) = this.heli_controller_manager()
        {
            let occ = this.heli_as_occupant();
            if s == 5 {
                cm.add_controller_from_template_name(
                    occ.as_ref(),
                    &EngineString::from_str("riot_police_repulsor"),
                    None,
                );
            } else {
                cm.remove_controllers(occ.as_ref());
            }
        }
        self.put_dispatch_state(s);
        this.heli_send_callback_msg(7, s);
    }
}

impl Drop for Helicopter {
    /// Drops the two model reg effects (`engine_on_effects`, then `engine_off_effects`), each releasing its map
    /// and then its model.
    /// Then releases `aircraft_indicate_effect`, `close_to_ground_effect`, `spotlight_effect` and
    /// `searchlight_effect`, in that order.
    /// The base is dropped after this. `heli_data` and `controls` are left to be freed along with the struct.
    fn drop(&mut self) {
        for fx in [self.engine_on_effects.get_mut(), self.engine_off_effects.get_mut()] {
            drop(std::mem::take(&mut fx.effects));
            drop(fx.model.take());
        }
        for e in [
            self.aircraft_indicate_effect.get_mut(),
            self.close_to_ground_effect.get_mut(),
            self.spotlight_effect.get_mut(),
            self.searchlight_effect.get_mut(),
        ] {
            drop(e.take());
        }
    }
}

#[cfg(test)]
mod tests_static_seed;

#[cfg(test)]
mod tests_helipad;

#[cfg(test)]
mod tests_physics;

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<HelicopterState>();
    };

    #[test]
    fn default_state_matches_constructor() {
        let h = Helicopter::fields();
        assert_eq!(*h.st.borrow(), HelicopterState::default());
        assert_eq!(h.has_start_position(), 0);
        assert_eq!(h.pitch_rate(), 20.0);
        assert_eq!(h.yaw_rate(), 20.0);
        assert_eq!(h.collective_rate(), 60.0);
        assert_eq!(h.spotlight_aim().y, -1.0);
        assert_eq!(h.spotlight_aim().z, 1.0);
        assert_eq!((h.call_number(), h.dispatch_state()), (0, 0));
    }

    #[test]
    fn accessor_round_trip_without_borrow_panics() {
        let h = Helicopter::fields();
        h.put_pitch_rate(h.pitch_rate() * 2.0);
        assert_eq!(h.pitch_rate(), 40.0);
        h.put_call_number(7);
        h.put_dispatch_state(u32::from(h.call_number()) + 1);
        assert_eq!(h.dispatch_state(), 8);
        let p = Vector3 { x: 1.0, y: 2.0, z: 3.0 };
        h.put_start_position(p);
        h.put_spotlight_position(h.start_position());
        assert_eq!(h.spotlight_position(), p);
        h.put_spotlight_on(1);
        h.put_going_home(1);
        h.put_has_start_position(1);
        h.put_start_altitude(h.start_position().y);
        h.put_yaw_rate(1.0);
        h.put_collective_rate(2.0);
        h.put_counter_motion_factor(3.0);
        h.put_spotlight_aim(p);
        assert_eq!((h.spotlight_on(), h.going_home(), h.has_start_position()), (1, 1, 1));
        assert_eq!(h.start_altitude(), 2.0);
        assert_eq!((h.yaw_rate(), h.collective_rate(), h.counter_motion_factor()), (1.0, 2.0, 3.0));
        assert_eq!(h.spotlight_aim(), p);
    }
}
