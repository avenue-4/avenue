//! Covers the tank's player-drive float routines: turret wrap, turret step, barrel and velocity keys, shot speed, the barrel ghost lowering and the controls translation with its sound timers.
#![allow(clippy::all)]
use super::*;
use crate::automata::PlayerDriveCommands;
use std::collections::HashMap;

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

fn close3(a: [f32; 3], b: [f32; 3]) -> bool {
    close(a[0], b[0]) && close(a[1], b[1]) && close(a[2], b[2])
}

type Sounds = Vec<(u32, bool)>;

/// Drive state kept as a map from offset to the member's bits.
#[derive(Default)]
struct FakeState {
    words: HashMap<usize, u32>,
    bytes: HashMap<usize, u8>,
    cmds: PlayerDriveCommands,
}

impl TankDriveState for FakeState {
    fn f32_at(&self, off: usize) -> f32 {
        f32::from_bits(self.words.get(&off).copied().unwrap_or(0))
    }
    fn set_f32_at(&mut self, off: usize, v: f32) {
        self.words.insert(off, v.to_bits());
    }
    fn u32_at(&self, off: usize) -> u32 {
        self.words.get(&off).copied().unwrap_or(0)
    }
    fn set_u32_at(&mut self, off: usize, v: u32) {
        self.words.insert(off, v);
    }
    fn u8_at(&self, off: usize) -> u8 {
        self.bytes.get(&off).copied().unwrap_or(0)
    }
    fn set_u8_at(&mut self, off: usize, v: u8) {
        self.bytes.insert(off, v);
    }
    fn commands(&mut self) -> &mut PlayerDriveCommands {
        &mut self.cmds
    }
}

/// Environment that records the shots and sounds.
struct FakeEnv {
    disabled: bool,
    pick: Option<[f32; 3]>,
    pos: [f32; 2],
    heading: [f32; 2],
    barrel: bool,
    shots: Vec<f32>,
    sounds: Sounds,
}

impl FakeEnv {
    fn new() -> Self {
        FakeEnv {
            disabled: false,
            pick: None,
            pos: [0.0, 0.0],
            heading: [0.0, 1.0],
            barrel: true,
            shots: Vec::new(),
            sounds: Vec::new(),
        }
    }
}

impl TankTranslateEnv for FakeEnv {
    fn disabled(&self) -> bool {
        self.disabled
    }
    fn pick_terrain(&mut self, _x: i32, _y: i32, out: &mut [f32; 3]) -> bool {
        match self.pick {
            Some(p) => {
                *out = p;
                true
            }
            None => false,
        }
    }
    fn position_heading(&self) -> ([f32; 2], [f32; 2]) {
        (self.pos, self.heading)
    }
    fn has_barrel(&self) -> bool {
        self.barrel
    }
    fn fire(&mut self, power: f32) {
        self.shots.push(power);
    }
    fn sound(&mut self, id: u32, start: bool) {
        self.sounds.push((id, start));
    }
}

/// A drive state with no key held (key times negative) and the sound timers reset.
fn idle() -> (TankControls, FakeState) {
    set_sound_timers(0.0, 0.0);
    let mut s = FakeState::default();
    for off in [0xbc, 0xc0, 0xc4, 0xc8, 0xd4, 0xd8] {
        s.set_f32_at(off, -1.0);
    }
    (TankControls::default(), s)
}

// ---- wrap_turret ---------------------------------------------------------------------------

/// Behaviour: an angle inside [0, 2pi] is left alone. Why: the original only wraps values above 2pi or below zero.
#[test]
fn wrap_leaves_in_range_angles() {
    assert_eq!(wrap_turret(0.0), 0.0);
    assert_eq!(wrap_turret(1.0), 1.0);
    assert_eq!(wrap_turret(TWO_PI), TWO_PI);
}

/// Behaviour: 7 radians wraps to about 0.7168. Why: 2pi is subtracted once.
#[test]
fn wrap_subtracts_one_turn() {
    assert!(close(wrap_turret(7.0), 7.0 - 6.283_185_5));
}

/// Behaviour: 14 radians wraps to about 1.4336. Why: 2pi is subtracted repeatedly until the angle is no longer above 2pi.
#[test]
fn wrap_subtracts_many_turns() {
    assert!(close(wrap_turret(14.0), 14.0 - 2.0 * 6.283_185_5));
}

/// Behaviour: -1 wraps to about 5.2832. Why: 2pi is added while the angle is below zero.
#[test]
fn wrap_adds_one_turn() {
    assert!(close(wrap_turret(-1.0), 5.283_185_5));
}

/// Behaviour: -13 wraps to about 5.8496. Why: 2pi is added repeatedly until the angle is no longer negative.
#[test]
fn wrap_adds_many_turns() {
    assert!(close(wrap_turret(-13.0), -13.0 + 3.0 * 6.283_185_5));
}

// ---- turret_step ---------------------------------------------------------------------------

/// Behaviour: a target 90 degrees away is approached by rate times time. Why: the turret moves by at most the max rate times the frame time.
#[test]
fn turret_moves_by_the_rate_limit() {
    let a = turret_step([1.0, 0.0], [0.0, 0.0], [0.0, 1.0], 0.0, MAX_TURRET_ROTATION_PER_MS, 100.0);
    assert!(close(a, 0.209_439_5), "{a}");
}

/// Behaviour: with enough time the turret lands on the target angle. Why: the step is clamped to the remaining difference.
#[test]
fn turret_reaches_the_target() {
    let a = turret_step([1.0, 0.0], [0.0, 0.0], [0.0, 1.0], 0.0, MAX_TURRET_ROTATION_PER_MS, 1000.0);
    assert!(close(a, PI / 2.0), "{a}");
}

/// Behaviour: a target on the other side makes the turret turn the short way, to a negative angle. Why: the target is at 3pi/2, further than pi, so the step is negated.
#[test]
fn turret_takes_the_short_way_round() {
    let a = turret_step([-1.0, 0.0], [0.0, 0.0], [0.0, 1.0], 0.0, MAX_TURRET_ROTATION_PER_MS, 100.0);
    assert!(close(a, -0.209_439_5), "{a}");
}

/// Behaviour: a target straight ahead pulls an angle of 1 back toward zero. Why: the target angle is 0, so the step is negative.
#[test]
fn turret_turns_back_toward_the_heading() {
    let a = turret_step([0.0, 1.0], [0.0, 0.0], [0.0, 1.0], 1.0, MAX_TURRET_ROTATION_PER_MS, 100.0);
    assert!(close(a, 1.0 - 0.209_439_5), "{a}");
}

/// Behaviour: no time passes, no movement. Why: the step limit is rate times zero.
#[test]
fn turret_does_not_move_in_zero_time() {
    let a = turret_step([1.0, 0.0], [0.0, 0.0], [0.0, 1.0], 0.5, MAX_TURRET_ROTATION_PER_MS, 0.0);
    assert_eq!(a, 0.5);
}

// ---- barrel and velocity keys --------------------------------------------------------------

/// Behaviour: holding the barrel-up key for 100 ms raises the barrel by 0.025. Why: the barrel moves 0.0005 * 0.5 per millisecond.
#[test]
fn barrel_up_key_raises_the_barrel() {
    let (mut c, mut s) = idle();
    s.set_f32_at(0xbc, 100.0);
    s.set_f32_at(0xf0, 0.0);
    barrel_and_velocity(&mut c, &mut s);
    assert!(close(c.barrel, 0.025), "{}", c.barrel);
}

/// Behaviour: the barrel stops at 0.4. Why: the original clamps the angle to [0, 0.4].
#[test]
fn barrel_is_clamped_at_the_top() {
    let (mut c, mut s) = idle();
    c.barrel = 0.39;
    s.set_f32_at(0xbc, 100.0);
    barrel_and_velocity(&mut c, &mut s);
    assert_eq!(c.barrel, 0.4);
}

/// Behaviour: the barrel-down key lowers it and stops at zero. Why: the angle is clamped at the bottom to zero.
#[test]
fn barrel_down_key_lowers_and_clamps_at_zero() {
    let (mut c, mut s) = idle();
    c.barrel = 0.01;
    s.set_f32_at(0xc0, 100.0);
    barrel_and_velocity(&mut c, &mut s);
    assert_eq!(c.barrel, 0.0);
}

/// Behaviour: a key whose time did not advance changes nothing. Why: the move needs the time since the previous time to be positive.
#[test]
fn barrel_key_without_new_time_does_nothing() {
    let (mut c, mut s) = idle();
    c.barrel = 0.2;
    s.set_f32_at(0xbc, 50.0);
    s.set_f32_at(0xf0, 50.0);
    barrel_and_velocity(&mut c, &mut s);
    assert_eq!(c.barrel, 0.2);
}

/// Behaviour: a released key (negative time) changes nothing. Why: only keys with a time of zero or more count as held.
#[test]
fn released_barrel_key_does_nothing() {
    let (mut c, mut s) = idle();
    c.barrel = 0.2;
    s.set_f32_at(0xf0, -500.0);
    barrel_and_velocity(&mut c, &mut s);
    assert_eq!(c.barrel, 0.2);
}

/// Behaviour: holding both barrel keys for the same time cancels out. Why: up adds and down subtracts the same step.
#[test]
fn both_barrel_keys_cancel() {
    let (mut c, mut s) = idle();
    c.barrel = 0.2;
    s.set_f32_at(0xbc, 100.0);
    s.set_f32_at(0xc0, 100.0);
    barrel_and_velocity(&mut c, &mut s);
    assert!(close(c.barrel, 0.2), "{}", c.barrel);
}

/// Behaviour: holding the velocity-up key for 10 ms adds 0.2. Why: the velocity moves 0.02 per millisecond.
#[test]
fn velocity_up_key_raises_velocity() {
    let (mut c, mut s) = idle();
    c.velocity = 50.0;
    s.set_f32_at(0xd4, 10.0);
    barrel_and_velocity(&mut c, &mut s);
    assert!(close(c.velocity, 50.2), "{}", c.velocity);
}

/// Behaviour: the velocity stops at 100. Why: the original clamps it to [30, 100].
#[test]
fn velocity_is_clamped_at_100() {
    let (mut c, mut s) = idle();
    c.velocity = 99.0;
    s.set_f32_at(0xd4, 1000.0);
    barrel_and_velocity(&mut c, &mut s);
    assert_eq!(c.velocity, 100.0);
}

/// Behaviour: the velocity-down key lowers it and stops at 30. Why: the lower clamp of the velocity is 30.
#[test]
fn velocity_down_key_clamps_at_30() {
    let (mut c, mut s) = idle();
    c.velocity = 31.0;
    s.set_f32_at(0xd8, 1000.0);
    barrel_and_velocity(&mut c, &mut s);
    assert_eq!(c.velocity, 30.0);
}

/// Behaviour: a velocity below 30 is pulled up to 30 when a velocity key moves it. Why: the clamp applies to the new value.
#[test]
fn velocity_below_minimum_is_raised() {
    let (mut c, mut s) = idle();
    c.velocity = 0.0;
    s.set_f32_at(0xd4, 1.0);
    barrel_and_velocity(&mut c, &mut s);
    assert_eq!(c.velocity, 30.0);
}

// ---- shot_velocity -------------------------------------------------------------------------

/// Behaviour: halfway through a tween the speed is the midpoint, along the heading. Why: the speed is from + (to - from) * fraction, times the orientation.
#[test]
fn shot_speed_at_half_tween() {
    let v = shot_velocity([0.0, 0.0, 1.0], [10.0, 20.0, 100.0, 50.0]);
    assert!(close3(v, [0.0, 0.0, 15.0]), "{v:?}");
}

/// Behaviour: past the end of the tween the speed is the end value. Why: the fraction is clamped to one.
#[test]
fn shot_speed_clamps_at_end() {
    let v = shot_velocity([1.0, 0.0, 0.0], [10.0, 20.0, 100.0, 500.0]);
    assert!(close3(v, [20.0, 0.0, 0.0]), "{v:?}");
}

/// Behaviour: before the start of the tween the speed is the start value. Why: the fraction is clamped to zero.
#[test]
fn shot_speed_clamps_at_start() {
    let v = shot_velocity([1.0, 0.0, 0.0], [10.0, 20.0, 100.0, -5.0]);
    assert!(close3(v, [10.0, 0.0, 0.0]), "{v:?}");
}

/// Behaviour: a tween with no duration gives the end value. Why: the original skips the interpolation when the duration is not above zero.
#[test]
fn shot_speed_without_duration_is_the_end_value() {
    let v = shot_velocity([0.0, 1.0, 0.0], [10.0, 20.0, 0.0, 50.0]);
    assert!(close3(v, [0.0, 20.0, 0.0]), "{v:?}");
}

// ---- axis, frames and turn -----------------------------------------------------------------

/// Behaviour: for a heading along +x the tilt axis is straight up. Why: the axis is the heading crossed with up, crossed with the heading again.
#[test]
fn up_axis_of_a_horizontal_heading_is_up() {
    assert!(close3(up_axis([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]));
    assert!(close3(up_axis([0.0, 0.0, 1.0]), [0.0, 1.0, 0.0]));
}

/// Behaviour: with the turret and barrel at zero both models face the heading. Why: both rotations are the identity.
#[test]
fn frames_at_rest_follow_the_heading() {
    let (t, up, b) = tank_frames([1.0, 0.0, 0.0], 0.0, 0.0);
    assert!(close3(t, [1.0, 0.0, 0.0]), "{t:?}");
    assert!(close3(up, [0.0, 1.0, 0.0]), "{up:?}");
    assert!(close3(b, [1.0, 0.0, 0.0]), "{b:?}");
}

/// Behaviour: a turret turned half a revolution points backwards. Why: the yaw rotation is the turret angle around the up axis.
#[test]
fn frames_with_turret_at_pi_face_backwards() {
    let (t, _, b) = tank_frames([1.0, 0.0, 0.0], PI, 0.0);
    assert!(close3(t, [-1.0, 0.0, 0.0]), "{t:?}");
    assert!(close3(b, [-1.0, 0.0, 0.0]), "{b:?}");
}

/// Behaviour: raising the barrel tilts the barrel direction by the barrel angle and the turret by half of it. Why: the turret pitches by half the barrel angle.
#[test]
fn frames_barrel_pitch() {
    let (t, _, b) = tank_frames([1.0, 0.0, 0.0], 0.0, 0.4);
    assert!(close(t[1].abs(), 0.2_f32.sin()) && close(t[0], 0.2_f32.cos()), "{t:?}");
    assert!(close(b[1].abs(), 0.4_f32.sin()) && close(b[0], 0.4_f32.cos()), "{b:?}");
}

/// Behaviour: a zero turn leaves the heading and puts the front half a radius ahead and the back half a radius behind. Why: the points are the position plus or minus half the radius along the heading.
#[test]
fn zero_turn_keeps_heading() {
    let t = tank_turn([1.0, 0.0, 0.0], [10.0, 0.0, 10.0], 0.0, 4.0, 2.0);
    assert!(close3(t.orient, [1.0, 0.0, 0.0]), "{t:?}");
    assert!(close3(t.front, [12.0, 0.0, 10.0]), "{t:?}");
    assert!(close3(t.back, [9.0, 0.0, 10.0]), "{t:?}");
}

/// Behaviour: a half-revolution turn reverses the heading and swaps the sides of the points. Why: the heading is rotated around the up axis.
#[test]
fn half_turn_reverses_heading() {
    let t = tank_turn([1.0, 0.0, 0.0], [10.0, 0.0, 10.0], PI, 4.0, 2.0);
    assert!(close3(t.orient, [-1.0, 0.0, 0.0]), "{t:?}");
    assert!(close3(t.front, [8.0, 0.0, 10.0]), "{t:?}");
    assert!(close3(t.back, [11.0, 0.0, 10.0]), "{t:?}");
}

/// Behaviour: a quarter turn keeps the heading a unit vector, now along z, with the front half a radius from the position. Why: the rotation preserves length.
#[test]
fn quarter_turn_is_perpendicular() {
    let t = tank_turn([1.0, 0.0, 0.0], [0.0, 0.0, 0.0], PI / 2.0, 6.0, 6.0);
    assert!(close(t.orient[0], 0.0) && close(t.orient[2].abs(), 1.0), "{t:?}");
    assert!(close(t.front[2].abs(), 3.0), "{t:?}");
}

// ---- barrel ghost lowering -----------------------------------------------------------------

fn bounds(min_y: f32, max_y: f32) -> BoundingBox {
    BoundingBox { min: Vector3 { x: 0.0, y: min_y, z: 0.0 }, max: Vector3 { x: 1.0, y: max_y, z: 1.0 } }
}

/// Behaviour: the ghost moves against the view direction by 1.25 times the model height. Why: the original lowers it so it sits below the camera-facing side.
#[test]
fn ghost_is_lowered_by_one_and_a_quarter_heights() {
    let mut tr = Transform::default();
    tr.trans_scale = [10.0, 20.0, 30.0, 1.0];
    lower_barrel_ghost(&mut tr, &bounds(1.0, 3.0), [0.0, -1.0, 0.5]);
    assert!(close3([tr.trans_scale[0], tr.trans_scale[1], tr.trans_scale[2]], [10.0, 22.5, 28.75]));
    assert_eq!(tr.trans_scale[3], 1.0);
}

/// Behaviour: the update sets bit 0 of the flags and counts one up. Why: the original marks the transform changed and increments its counter byte.
#[test]
fn ghost_update_marks_the_transform() {
    let mut tr = Transform::default();
    tr.flags = 0x2;
    lower_barrel_ghost(&mut tr, &bounds(0.0, 1.0), [0.0, 0.0, 0.0]);
    assert_eq!(tr.flags, 0x3);
    assert_eq!(tr.generation, 1);
}

/// Behaviour: the counter byte wraps from 255 to 0. Why: it is a single byte.
#[test]
fn ghost_counter_wraps() {
    let mut tr = Transform::default();
    tr.generation = 0xff;
    lower_barrel_ghost(&mut tr, &bounds(0.0, 1.0), [0.0, 0.0, 0.0]);
    assert_eq!(tr.generation, 0);
}

// ---- translate_controls --------------------------------------------------------------------

/// Behaviour: a disabled tank only marks the translation as run. Why: the original does nothing else while the vehicle is disabled.
#[test]
fn disabled_tank_ignores_controls() {
    let (mut c, mut s) = idle();
    c.turret = 7.0;
    s.set_f32_at(0xcc, 300.0);
    let mut env = FakeEnv::new();
    env.disabled = true;
    translate_controls(&mut c, &mut s, 16.0, &mut env);
    assert!(c.translated);
    assert_eq!(c.turret, 7.0);
    assert_eq!(c.velocity, 0.0);
    assert_eq!(s.f32_at(0xcc), 300.0);
    assert!(env.sounds.is_empty() && env.shots.is_empty());
}

/// Behaviour: the turret is wrapped into range and the state gets 2pi minus the turret. Why: the original wraps first and then publishes the mirrored angle.
#[test]
fn translation_wraps_turret_and_publishes_mirror() {
    let (mut c, mut s) = idle();
    c.turret = 7.0;
    translate_controls(&mut c, &mut s, 16.0, &mut FakeEnv::new());
    assert!(close(c.turret, 0.716_814_5), "{}", c.turret);
    assert!(close(s.f32_at(0x288), TWO_PI - c.turret));
}

/// Behaviour: the barrel angle and the velocity are copied to the state. Why: the original publishes them to the drive state at the end.
#[test]
fn translation_publishes_barrel_and_velocity() {
    let (mut c, mut s) = idle();
    c.barrel = 0.3;
    c.velocity = 60.0;
    translate_controls(&mut c, &mut s, 16.0, &mut FakeEnv::new());
    assert_eq!(s.f32_at(0x27c), 0.3);
    assert_eq!(s.f32_at(0x294), 60.0);
}

/// Behaviour: the velocity key held for 250 ms adds 5 to the velocity and restarts its timer. Why: that is the original's auto-increment of the shot velocity.
#[test]
fn velocity_auto_increment_at_250() {
    let (mut c, mut s) = idle();
    c.velocity = 35.0;
    s.set_f32_at(0xcc, 250.0);
    translate_controls(&mut c, &mut s, 16.0, &mut FakeEnv::new());
    assert_eq!(c.velocity, 40.0);
    assert_eq!(s.f32_at(0xcc), 0.0);
}

/// Behaviour: below 250 ms nothing is added. Why: the threshold is 250.
#[test]
fn velocity_not_incremented_below_250() {
    let (mut c, mut s) = idle();
    c.velocity = 35.0;
    s.set_f32_at(0xcc, 249.5);
    translate_controls(&mut c, &mut s, 16.0, &mut FakeEnv::new());
    assert_eq!(c.velocity, 35.0);
    assert_eq!(s.f32_at(0xcc), 249.5);
}

/// Behaviour: a velocity that would exceed 100 drops back to 30. Why: the original wraps the velocity around instead of clamping.
#[test]
fn velocity_wraps_to_30_above_100() {
    let (mut c, mut s) = idle();
    c.velocity = 98.0;
    s.set_f32_at(0xcc, 250.0);
    translate_controls(&mut c, &mut s, 16.0, &mut FakeEnv::new());
    assert_eq!(c.velocity, 30.0);
}

/// Behaviour: a velocity of exactly 100 after the increment stays. Why: only values above 100 wrap.
#[test]
fn velocity_of_exactly_100_stays() {
    let (mut c, mut s) = idle();
    c.velocity = 95.0;
    s.set_f32_at(0xcc, 250.0);
    translate_controls(&mut c, &mut s, 16.0, &mut FakeEnv::new());
    assert_eq!(c.velocity, 100.0);
}

/// Behaviour: a zero velocity is lifted to the minimum of 30 by the increment. Why: the result is never below 30.
#[test]
fn velocity_increment_lifts_to_minimum() {
    let (mut c, mut s) = idle();
    s.set_f32_at(0xcc, 250.0);
    translate_controls(&mut c, &mut s, 16.0, &mut FakeEnv::new());
    assert_eq!(c.velocity, 30.0);
}

/// Behaviour: the fire command with a barrel and a pending shot fires with power velocity * 0.01, clears the pending flags and counts the shot. Why: that is the original's fire step.
#[test]
fn fire_shoots_and_updates_the_state() {
    let (mut c, mut s) = idle();
    c.velocity = 50.0;
    s.set_f32_at(0xc4, 0.0);
    s.set_u8_at(0x22b, 1);
    s.set_u32_at(0x20c, 9);
    s.set_u32_at(0x1a4, 4);
    let mut env = FakeEnv::new();
    translate_controls(&mut c, &mut s, 16.0, &mut env);
    assert_eq!(env.shots.len(), 1);
    assert!(close(env.shots[0], 0.5), "{:?}", env.shots);
    assert_eq!(s.u8_at(0x22b), 0);
    assert_eq!(s.u32_at(0x20c), 0);
    assert_eq!(s.u32_at(0x1a4), 5);
}

/// Behaviour: no shot without a barrel model. Why: the original checks that the barrel exists first.
#[test]
fn no_fire_without_barrel() {
    let (mut c, mut s) = idle();
    s.set_f32_at(0xc4, 0.0);
    s.set_u8_at(0x22b, 1);
    let mut env = FakeEnv::new();
    env.barrel = false;
    translate_controls(&mut c, &mut s, 16.0, &mut env);
    assert!(env.shots.is_empty());
    assert_eq!(s.u8_at(0x22b), 1);
}

/// Behaviour: no shot when none is pending. Why: the original needs the pending byte to be set.
#[test]
fn no_fire_without_pending_shot() {
    let (mut c, mut s) = idle();
    s.set_f32_at(0xc4, 0.0);
    let mut env = FakeEnv::new();
    translate_controls(&mut c, &mut s, 16.0, &mut env);
    assert!(env.shots.is_empty());
    assert_eq!(s.u32_at(0x1a4), 0);
}

/// Behaviour: no shot when the fire key is released. Why: the key time must be zero or more.
#[test]
fn no_fire_when_key_released() {
    let (mut c, mut s) = idle();
    s.set_u8_at(0x22b, 1);
    let mut env = FakeEnv::new();
    translate_controls(&mut c, &mut s, 16.0, &mut env);
    assert!(env.shots.is_empty());
}

/// Behaviour: aiming with a picked point steps the turret toward it. Why: the original picks the terrain under the mouse and turns by at most rate times time.
#[test]
fn aiming_steps_the_turret() {
    let (mut c, mut s) = idle();
    s.set_f32_at(0xc8, 0.0);
    let mut env = FakeEnv::new();
    env.pick = Some([1.0, 0.0, 0.0]);
    translate_controls(&mut c, &mut s, 100.0, &mut env);
    assert!(close(c.turret, 0.209_439_5), "{}", c.turret);
}

/// Behaviour: aiming when the pick misses the terrain leaves the turret alone. Why: the step only runs when the pick succeeds.
#[test]
fn aiming_without_a_hit_keeps_the_turret() {
    let (mut c, mut s) = idle();
    c.turret = 1.0;
    s.set_f32_at(0xc8, 0.0);
    translate_controls(&mut c, &mut s, 100.0, &mut FakeEnv::new());
    assert_eq!(c.turret, 1.0);
}

/// Behaviour: without the aim command the pick is not used. Why: the original only aims while the aim key time is zero or more.
#[test]
fn no_aiming_when_key_released() {
    let (mut c, mut s) = idle();
    let mut env = FakeEnv::new();
    env.pick = Some([1.0, 0.0, 0.0]);
    translate_controls(&mut c, &mut s, 100.0, &mut env);
    assert_eq!(c.turret, 0.0);
}

// ---- sound timers --------------------------------------------------------------------------

/// Behaviour: while a timer is at most 50 it adds the frame time and no sound is sent. Why: the sound event is rate-limited to every 50 ms.
#[test]
fn sound_timers_count_up() {
    let (mut c, mut s) = idle();
    let mut env = FakeEnv::new();
    translate_controls(&mut c, &mut s, 16.0, &mut env);
    assert_eq!(sound_timers(), (16.0, 16.0));
    assert!(env.sounds.is_empty());
}

/// Behaviour: a timer of exactly 50 still counts instead of firing. Why: the original compares with "above 50".
#[test]
fn sound_timer_at_50_does_not_fire() {
    let (mut c, mut s) = idle();
    set_sound_timers(50.0, 50.0);
    let mut env = FakeEnv::new();
    translate_controls(&mut c, &mut s, 16.0, &mut env);
    assert_eq!(sound_timers(), (66.0, 66.0));
    assert!(env.sounds.is_empty());
}

/// Behaviour: with both timers above 50 and nothing moving, both sounds are ended, turret first. Why: a move under the threshold ends the sound and the timers restart.
#[test]
fn still_turret_and_barrel_end_their_sounds() {
    let (mut c, mut s) = idle();
    set_sound_timers(60.0, 60.0);
    let mut env = FakeEnv::new();
    translate_controls(&mut c, &mut s, 16.0, &mut env);
    assert_eq!(env.sounds, vec![(AEMS_TURRET, false), (AEMS_BARREL, false)]);
    assert_eq!(sound_timers(), (0.0, 0.0));
}

/// Behaviour: a turret that moved more than 0.0017 rad since the start of the call starts the turret sound. Why: the original compares the angle change with that threshold.
#[test]
fn moving_turret_starts_its_sound() {
    let (mut c, mut s) = idle();
    s.set_f32_at(0xc8, 0.0);
    set_sound_timers(60.0, 0.0);
    let mut env = FakeEnv::new();
    env.pick = Some([1.0, 0.0, 0.0]);
    translate_controls(&mut c, &mut s, 100.0, &mut env);
    assert_eq!(env.sounds, vec![(AEMS_TURRET, true)]);
}

/// Behaviour: a barrel that moved more than 0.004 starts the barrel sound. Why: the original compares the angle change with that threshold.
#[test]
fn moving_barrel_starts_its_sound() {
    let (mut c, mut s) = idle();
    s.set_f32_at(0xbc, 100.0);
    set_sound_timers(0.0, 60.0);
    let mut env = FakeEnv::new();
    translate_controls(&mut c, &mut s, 16.0, &mut env);
    assert_eq!(env.sounds, vec![(AEMS_BARREL, true)]);
}

/// Behaviour: a barrel nudge under 0.004 does not start the sound. Why: the change is under the threshold, so the sound ends.
#[test]
fn small_barrel_move_ends_the_sound() {
    let (mut c, mut s) = idle();
    s.set_f32_at(0xbc, 10.0);
    set_sound_timers(0.0, 60.0);
    let mut env = FakeEnv::new();
    translate_controls(&mut c, &mut s, 16.0, &mut env);
    assert_eq!(env.sounds, vec![(AEMS_BARREL, false)]);
}
