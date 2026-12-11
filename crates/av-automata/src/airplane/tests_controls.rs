//! Covers the autopilot control steps (stop, turn to a vector, approach an altitude), the heading from an orientation, and the step helpers they share.
use super::*;
use std::f32::consts::{FRAC_PI_2, PI};

fn approx(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-5, "{a} != {b}");
}

fn v3(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}

fn controls(pitch: f32, roll: f32, yaw: f32, throttle: f32, flaps: f32, pitch_trim: f32) -> AirplaneControls {
    AirplaneControls { pitch, roll, yaw, throttle, flaps, pitch_trim }
}

/// The model facing: +z.
const FACING: Vector3 = Vector3 { x: 0.0, y: 0.0, z: 1.0 };

/// Behaviour: a control step moves toward the target by at most the limit in either direction. Why: the original clamps each difference to plus or minus the rate times the time step.
#[test]
fn step_clamp_limits_the_step_in_both_directions() {
    assert_eq!(step_clamp(5.0, 2.0), 2.0);
    assert_eq!(step_clamp(-5.0, 2.0), -2.0);
    assert_eq!(step_clamp(1.0, 2.0), 1.0);
    assert_eq!(step_clamp(-1.0, 2.0), -1.0);
    assert_eq!(step_clamp(3.0, 0.0), 0.0);
}

/// Behaviour: the unit clamp keeps values inside minus one and one. Why: the original clamps the cosine before the arc cosine and the control values after each step.
#[test]
fn clamp11_keeps_values_in_the_unit_range() {
    assert_eq!(clamp11(2.0), 1.0);
    assert_eq!(clamp11(-2.0), -1.0);
    assert_eq!(clamp11(0.25), 0.25);
}

/// Behaviour: a plane already facing the model direction has heading zero. Why: the original takes the "already facing" shortcut when the dot product is above 0.9999.
#[test]
fn heading_of_the_model_facing_is_zero() {
    assert_eq!(Airplane::heading_of(&FACING).to_bits(), 0);
}

/// Behaviour: facing the opposite way gives a heading of pi. Why: the original handles the dot product at or below minus 0.9999 with a half-turn about the up axis.
#[test]
fn heading_of_the_opposite_facing_is_pi() {
    let h = Airplane::heading_of(&v3(0.0, 0.0, -1.0));
    assert!((h - PI).abs() < 1e-3, "{h}");
}

/// Behaviour: facing +x gives a heading of minus pi/2 and facing -x plus pi/2. Why: the original builds the turn from facing to the target and negates the angle when the axis points up.
#[test]
fn heading_of_a_quarter_turn_has_the_sign_of_the_turn_axis() {
    let h = Airplane::heading_of(&v3(1.0, 0.0, 0.0));
    assert!((h + FRAC_PI_2).abs() < 1e-3, "{h}");
    let h = Airplane::heading_of(&v3(-1.0, 0.0, 0.0));
    assert!((h - FRAC_PI_2).abs() < 1e-3, "{h}");
}

/// Behaviour: a slow plane stops its controls and reports done. Why: below 0.1 of forward speed the original zeroes all six controls and returns true.
#[test]
fn stop_zeroes_the_controls_when_nearly_still() {
    let a = Airplane::fields();
    a.put_velocity(v3(0.0, 0.0, 0.05));
    a.put_controls(controls(0.5, 0.5, 0.5, 0.5, 0.5, 0.5));
    assert!(a.ai_stop_at(&FACING, 1.0));
    assert_eq!(a.rd(|s| s.controls), AirplaneControls::default());
}

/// Behaviour: a forward speed of exactly 0.1 is not slow enough. Why: the original tests strictly less than 0.1.
#[test]
fn stop_threshold_is_strict() {
    let a = Airplane::fields();
    a.put_velocity(v3(0.0, 0.0, 0.1));
    a.put_controls(controls(0.5, 0.5, 0.5, 0.5, 0.5, 0.5));
    assert!(!a.ai_stop_at(&FACING, 1.0));
    assert_ne!(a.rd(|s| s.controls), AirplaneControls::default());
}

/// Behaviour: speed across the facing does not count as forward speed. Why: the original uses the dot product of velocity and orientation.
#[test]
fn stop_uses_the_speed_along_the_orientation() {
    let a = Airplane::fields();
    a.put_velocity(v3(50.0, 0.0, 0.0));
    assert!(a.ai_stop_at(&FACING, 1.0));
}

/// Behaviour: a moving plane pulls the stick back, brakes, and extends flaps by their rates. Why: the original steps pitch toward 1, throttle toward speed times -0.03 and flaps toward 1, each by rate times time.
#[test]
fn stop_steps_the_controls_toward_the_braking_targets() {
    let a = Airplane::fields();
    a.put_velocity(v3(0.0, 0.0, 10.0));
    assert!(!a.ai_stop_at(&FACING, 1.0));
    let c = a.rd(|s| s.controls);
    assert_eq!(c.pitch, 1.0);
    assert_eq!(c.roll, 0.0);
    assert_eq!(c.yaw, 0.0);
    assert_eq!(c.throttle, 10.0f32 * -0.03);
    assert_eq!(c.flaps.to_bits(), 0.2f32.to_bits());
    assert_eq!(c.pitch_trim, 0.0);
}

/// Behaviour: a short time step gives a proportionally short step. Why: each control moves by its rate times the elapsed time.
#[test]
fn stop_step_scales_with_the_time_step() {
    let a = Airplane::fields();
    a.put_velocity(v3(0.0, 0.0, 10.0));
    a.ai_stop_at(&FACING, 0.1);
    let c = a.rd(|s| s.controls);
    approx(c.pitch, 0.1);
    approx(c.throttle, -0.04);
    approx(c.flaps, 0.02);
}

/// Behaviour: the braking throttle never goes below full reverse. Why: the original clamps speed times -0.03 to the range minus one to zero.
#[test]
fn stop_throttle_target_is_clamped_to_full_reverse() {
    let a = Airplane::fields();
    a.put_velocity(v3(0.0, 0.0, 100.0));
    a.ai_stop_at(&FACING, 10.0);
    assert_eq!(a.rd(|s| s.controls).throttle, -1.0);
}

/// Behaviour: roll, yaw and trim return toward zero by their own rates. Why: the original steps those controls toward zero by roll, yaw and trim rates times time.
#[test]
fn stop_recentres_roll_yaw_and_trim() {
    let a = Airplane::fields();
    a.put_velocity(v3(0.0, 0.0, 10.0));
    a.put_controls(controls(0.0, 0.5, -0.5, 0.0, 0.0, 0.5));
    a.ai_stop_at(&FACING, 1.0);
    let c = a.rd(|s| s.controls);
    approx(c.roll, 0.3);
    approx(c.yaw, -0.3);
    approx(c.pitch_trim, 0.4);
}

/// Behaviour: a pitch that is closer than one step to the target lands on it. Why: the original clamps the step to the remaining difference.
#[test]
fn stop_does_not_overshoot_the_pitch_target() {
    let a = Airplane::fields();
    a.put_velocity(v3(0.0, 0.0, 10.0));
    a.put_controls(controls(0.95, 0.0, 0.0, 0.0, 0.0, 0.0));
    a.ai_stop_at(&FACING, 1.0);
    approx(a.rd(|s| s.controls).pitch, 1.0);
}

/// Behaviour: facing the wanted direction counts as turned and leaves roll alone. Why: below pi/90 of angle the original skips the roll step, and below pi/30 it reports done.
#[test]
fn turn_to_vector_aligned_reports_done() {
    let a = Airplane::fields();
    assert!(a.ai_turn_to_vector_at(&FACING, &FACING, 1.0));
    assert_eq!(a.rd(|s| s.controls), AirplaneControls::default());
}

/// Behaviour: a quarter turn to the right rolls and yaws toward it, but on the ground the yaw target is limited to 0.2. Why: the original takes the cross product as the control target and clamps it to plus or minus 0.2 while the airplane state is 1 or less.
#[test]
fn turn_to_vector_on_the_ground_limits_the_yaw_target() {
    let a = Airplane::fields();
    assert!(!a.ai_turn_to_vector_at(&FACING, &v3(1.0, 0.0, 0.0), 1.0));
    let c = a.rd(|s| s.controls);
    approx(c.roll, -0.2);
    approx(c.yaw, -0.2);
}

/// Behaviour: a turn the other way mirrors the controls. Why: the cross product changes sign with the side of the wanted heading.
#[test]
fn turn_to_vector_left_mirrors_right() {
    let a = Airplane::fields();
    assert!(!a.ai_turn_to_vector_at(&FACING, &v3(-1.0, 0.0, 0.0), 1.0));
    let c = a.rd(|s| s.controls);
    approx(c.roll, 0.2);
    approx(c.yaw, 0.2);
}

/// Behaviour: in the air the yaw target is not clamped to 0.2. Why: the clamp applies only for airplane states 1 or less, so a flying plane yaws by its full rate.
#[test]
fn turn_to_vector_in_the_air_does_not_clamp_the_yaw_target() {
    let a = Airplane::fields();
    a.put_airplane_state(2);
    a.put_yaw_control_rate(0.9);
    a.ai_turn_to_vector_at(&FACING, &v3(1.0, 0.0, 0.0), 1.0);
    approx(a.rd(|s| s.controls).yaw, -0.9);
}

/// Behaviour: the control step scales with the time step. Why: roll and yaw move by their rate times the elapsed time.
#[test]
fn turn_to_vector_step_scales_with_the_time_step() {
    let a = Airplane::fields();
    a.ai_turn_to_vector_at(&FACING, &v3(1.0, 0.0, 0.0), 0.5);
    let c = a.rd(|s| s.controls);
    approx(c.roll, -0.1);
    approx(c.yaw, -0.1);
}

/// Behaviour: a small heading error counts as turned without rolling. Why: under about 2 degrees (pi/90) the original does not roll, and under 6 degrees (pi/30) it reports done.
#[test]
fn turn_to_vector_small_error_does_not_roll() {
    let a = Airplane::fields();
    let h = v3(0.02f32.sin(), 0.0, 0.02f32.cos());
    assert!(a.ai_turn_to_vector_at(&FACING, &h, 1.0));
    assert_eq!(a.rd(|s| s.controls).roll, 0.0);
}

/// Behaviour: a medium error rolls toward the target but still reports done. Why: the roll threshold is pi/90 and the done threshold pi/30.
#[test]
fn turn_to_vector_medium_error_rolls_and_is_done() {
    let a = Airplane::fields();
    let h = v3(0.05f32.sin(), 0.0, 0.05f32.cos());
    assert!(a.ai_turn_to_vector_at(&FACING, &h, 1.0));
    approx(a.rd(|s| s.controls).roll, -0.05f32.sin());
    approx(a.rd(|s| s.controls).yaw, -0.05f32.sin());
}

/// Behaviour: a large error is not done. Why: above pi/30 of angle the original returns false.
#[test]
fn turn_to_vector_large_error_is_not_done() {
    let a = Airplane::fields();
    let h = v3(0.2f32.sin(), 0.0, 0.2f32.cos());
    assert!(!a.ai_turn_to_vector_at(&FACING, &h, 1.0));
}

/// Behaviour: the vertical part of the wanted heading is ignored. Why: the original builds the angle from the x and z parts only.
#[test]
fn turn_to_vector_ignores_the_vertical_component() {
    let a = Airplane::fields();
    assert!(a.ai_turn_to_vector_at(&FACING, &v3(0.0, 500.0, 1.0), 1.0));
}

fn flying() -> Airplane {
    let a = Airplane::fields();
    a.put_airplane_state(2);
    a
}

/// Behaviour: far below the target altitude, the plane pitches up, opens the throttle and reports 1. Why: the original steps pitch toward 1 at a tenth of the pitch rate and throttle toward 1.
#[test]
fn approach_altitude_climbs_when_below() {
    let a = flying();
    assert_eq!(a.ai_approach_altitude_at(100.0, 200.0, false, 1.0), 1);
    let c = a.rd(|s| s.controls);
    approx(c.pitch, 0.1);
    approx(c.throttle, 0.4);
}

/// Behaviour: far above the target, the plane pitches down, throttles back to the approach value and reports -1. Why: beyond 5 above, the original steps pitch toward -1 and throttle toward the approach throttle.
#[test]
fn approach_altitude_descends_when_above() {
    let a = flying();
    assert_eq!(a.ai_approach_altitude_at(200.0, 100.0, false, 1.0), -1);
    let c = a.rd(|s| s.controls);
    approx(c.pitch, -0.1);
    approx(c.throttle, 0.3);
}

/// Behaviour: less than 5 above the target counts as level and reports 0. Why: the original tests
/// the level band (distance under 5 either way) first, so the gentle-descent case inside its
/// descent branch, which also asks for "less than 5 above", is never reached.
#[test]
fn approach_altitude_just_above_is_level() {
    let a = flying();
    assert_eq!(a.ai_approach_altitude_at(100.0, 97.0, false, 1.0), 0);
}

/// Behaviour: within 5 of the target the plane reports 0 and keeps the pitch when it is not sinking or climbing. Why: the original only adjusts pitch when the vertical speed passes plus or minus 0.5.
#[test]
fn approach_altitude_on_target_holds_the_pitch() {
    let a = flying();
    assert_eq!(a.ai_approach_altitude_at(100.0, 102.0, false, 1.0), 0);
    let c = a.rd(|s| s.controls);
    assert_eq!(c.pitch, 0.0);
    approx(c.throttle, 0.4);
}

/// Behaviour: on target while sinking the nose comes up toward the trim limit, and while climbing it goes down. Why: the original steps pitch toward plus or minus the stored limit when vertical speed is below -0.5 or above 0.5.
#[test]
fn approach_altitude_on_target_counters_vertical_speed() {
    let a = flying();
    a.put_velocity(v3(0.0, -1.0, 0.0));
    a.ai_approach_altitude_at(100.0, 100.0, false, 1.0);
    approx(a.rd(|s| s.controls).pitch, 0.1);
    let b = flying();
    b.put_velocity(v3(0.0, 1.0, 0.0));
    b.ai_approach_altitude_at(100.0, 100.0, false, 1.0);
    approx(b.rd(|s| s.controls).pitch, -0.1);
}

/// Behaviour: with flaps wanted, flaps extend by the throttle rate and the climb throttle target doubles. Why: the original moves flaps toward 1 and aims the throttle at twice the approach throttle.
#[test]
fn approach_altitude_with_flaps_extends_them() {
    let a = flying();
    assert_eq!(a.ai_approach_altitude_at(100.0, 200.0, true, 1.0), 1);
    let c = a.rd(|s| s.controls);
    approx(c.flaps, 0.4);
    approx(c.throttle, 0.4);
}

/// Behaviour: the throttle cannot go below the flying minimum in the air but can on the ground. Why: the original clamps the throttle to the stored minimum when the airplane state is 2 or more, and to -1 otherwise.
#[test]
fn approach_altitude_throttle_floor_depends_on_the_state() {
    let a = flying();
    a.put_controls(controls(0.0, 0.0, 0.0, -0.9, 0.0, 0.0));
    a.ai_approach_altitude_at(200.0, 100.0, false, 0.1);
    approx(a.rd(|s| s.controls).throttle, 0.3);
    let g = Airplane::fields();
    g.put_airplane_state(1);
    g.put_controls(controls(0.0, 0.0, 0.0, -0.9, 0.0, 0.0));
    g.ai_approach_altitude_at(200.0, 100.0, false, 1.0);
    approx(g.rd(|s| s.controls).throttle, -0.5);
}

/// Behaviour: pitch, roll and yaw end inside [-1, 1] and flaps inside [0, 1]. Why: the original clamps each control after stepping.
#[test]
fn approach_altitude_clamps_the_controls() {
    let a = flying();
    a.put_controls(controls(1.0, 5.0, -3.0, 0.5, 0.0, 0.0));
    a.ai_approach_altitude_at(100.0, 200.0, false, 1.0);
    let c = a.rd(|s| s.controls);
    assert_eq!(c.pitch, 1.0);
    assert_eq!(c.roll, 1.0);
    assert_eq!(c.yaw, -1.0);
    assert_eq!(c.flaps, 0.0);
}

/// Behaviour: the pitch trim returns toward zero and is limited to the stored trim limit. Why: the original steps the trim toward zero by the trim rate and clamps it to plus or minus that limit.
#[test]
fn approach_altitude_limits_the_pitch_trim() {
    let a = flying();
    a.put_controls(controls(0.0, 0.0, 0.0, 0.5, 0.0, 0.5));
    a.ai_approach_altitude_at(100.0, 100.0, false, 1.0);
    approx(a.rd(|s| s.controls).pitch_trim, 0.2);
}
