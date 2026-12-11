//! Covers the pure physics helpers of the helicopter: engine power, aerodynamic drag and lift, the weathervane force, force integration and the helipad rotation.
use super::*;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

fn vec3(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}

/// A helicopter with zeroed controls and a data block of type 0 (lift power 240) that owns the body part.
fn heli() -> (Helicopter, HeliData) {
    let h = Helicopter::fields();
    *h.controls.borrow_mut() = Some(Box::new(HeliControl::default()));
    let mut hd = HeliData::new(HELITYPE_DATA[0]);
    hd.parts[1] = Some(Box::new(HeliPart::new()));
    (h, hd)
}

fn set_collective(h: &Helicopter, c: f32) {
    h.controls.borrow_mut().as_mut().unwrap().collective = c;
}

fn lift(h: &Helicopter) -> f32 {
    h.controls.borrow().as_ref().unwrap().lift
}

fn norm(h: &Helicopter) -> f32 {
    h.controls.borrow().as_ref().unwrap().collective_norm
}

#[test]
/// Behaviour: the lift power of the first helicopter type is 240. Why: the lift tests below rely on it, and the original's type table gives that value.
fn type_zero_lift_power_is_240() {
    assert_eq!(HELITYPE_DATA[0].lift_power, 240.0);
}

#[test]
/// Behaviour: with the engine off the rotor slows by 100 per second. Why: the original subtracts dt * 100 from the rotor speed when the engine is off.
fn engine_off_rotor_slows_down() {
    let (h, mut hd) = heli();
    hd.rotor_speed = 250.0;
    h.calculate_engine_power(&mut hd, 1.0);
    assert_eq!(hd.rotor_speed, 150.0);
}

#[test]
/// Behaviour: the rotor speed never goes below zero. Why: the original clamps the new rotor speed to [0, 400].
fn engine_off_rotor_stops_at_zero() {
    let (h, mut hd) = heli();
    hd.rotor_speed = 50.0;
    h.calculate_engine_power(&mut hd, 1.0);
    assert_eq!(hd.rotor_speed, 0.0);
}

#[test]
/// Behaviour: with the engine on the rotor speeds up by 100 per second. Why: the original adds dt * 100 while the rotor is below 400.
fn engine_on_rotor_speeds_up() {
    let (h, mut hd) = heli();
    hd.engine_on = 1;
    hd.rotor_speed = 100.0;
    h.calculate_engine_power(&mut hd, 0.5);
    assert_eq!(hd.rotor_speed, 150.0);
}

#[test]
/// Behaviour: the rotor speed never exceeds 400. Why: the original clamps the new rotor speed to [0, 400].
fn engine_on_rotor_stops_at_400() {
    let (h, mut hd) = heli();
    hd.engine_on = 1;
    hd.rotor_speed = 390.0;
    h.calculate_engine_power(&mut hd, 1.0);
    assert_eq!(hd.rotor_speed, 400.0);
}

#[test]
/// Behaviour: a rotor already at 400 stays there with the engine on. Why: the original only touches the speed while it is below 400.
fn engine_on_rotor_at_400_is_unchanged() {
    let (h, mut hd) = heli();
    hd.engine_on = 1;
    hd.rotor_speed = 400.0;
    h.calculate_engine_power(&mut hd, 1.0);
    assert_eq!(hd.rotor_speed, 400.0);
}

#[test]
/// Behaviour: the normalized collective maps -100..100 onto 0..1. Why: the original computes (collective + 100) / 200.
fn collective_is_normalized() {
    let (h, mut hd) = heli();
    hd.engine_on = 1;
    for (c, n) in [(-100.0, 0.0), (0.0, 0.5), (100.0, 1.0)] {
        set_collective(&h, c);
        h.calculate_engine_power(&mut hd, 0.0);
        assert!(near(norm(&h), n), "collective {c}");
    }
}

#[test]
/// Behaviour: a running engine at full rotor speed and neutral collective gives half the lift power. Why: the original multiplies the normalized collective (0.5) by the type lift power (240) and the rotor fraction (1).
fn engine_on_lift_at_neutral_collective() {
    let (h, mut hd) = heli();
    hd.engine_on = 1;
    hd.rotor_speed = 400.0;
    h.calculate_engine_power(&mut hd, 0.0);
    assert!(near(lift(&h), 120.0));
}

#[test]
/// Behaviour: a slower rotor gives proportionally less lift. Why: the original multiplies by rotor speed / 400 (clamped to [0, 1]).
fn engine_on_lift_scales_with_rotor_speed() {
    let (h, mut hd) = heli();
    hd.engine_on = 1;
    hd.rotor_speed = 200.0;
    h.calculate_engine_power(&mut hd, 0.0);
    assert!(near(lift(&h), 60.0));
}

#[test]
/// Behaviour: climbing with the engine on loses lift to vertical drag. Why: the original adds 0.018 * vy^2 * mass, multiplied by -4 when the vertical speed is not negative.
fn engine_on_climbing_loses_lift() {
    let (h, mut hd) = heli();
    hd.engine_on = 1;
    hd.rotor_speed = 400.0;
    hd.velocity.y = 10.0;
    hd.mass = 2.0;
    h.calculate_engine_power(&mut hd, 0.0);
    assert!(near(lift(&h), 120.0 - 14.4));
}

#[test]
/// Behaviour: descending with the engine on gains lift from vertical drag. Why: the original adds 0.018 * vy^2 * mass unchanged when the vertical speed is negative.
fn engine_on_descending_gains_lift() {
    let (h, mut hd) = heli();
    hd.engine_on = 1;
    hd.rotor_speed = 400.0;
    hd.velocity.y = -10.0;
    hd.mass = 2.0;
    h.calculate_engine_power(&mut hd, 0.0);
    assert!(near(lift(&h), 123.6));
}

#[test]
/// Behaviour: with the engine off and level flight the lift is the autorotation term scaled by one minus the normalized collective. Why: the original uses 0.02352 * vy^2 * mass * (1 - collective).
fn engine_off_autorotation_lift() {
    let (h, mut hd) = heli();
    hd.velocity.y = 10.0;
    hd.mass = 1.0;
    h.calculate_engine_power(&mut hd, 0.0);
    assert!(near(lift(&h), 1.176));
}

#[test]
/// Behaviour: with the engine off and no vertical speed there is no lift. Why: the autorotation term is proportional to vy^2.
fn engine_off_still_has_no_lift() {
    let (h, mut hd) = heli();
    h.calculate_engine_power(&mut hd, 0.0);
    assert_eq!(lift(&h), 0.0);
}

#[test]
/// Behaviour: with the engine off an over-range collective is clamped to 1 and removes all lift. Why: the original clamps the normalized collective to [0, 1] in the level branch.
fn engine_off_collective_is_clamped() {
    let (h, mut hd) = heli();
    hd.velocity.y = 10.0;
    hd.mass = 1.0;
    set_collective(&h, 200.0);
    h.calculate_engine_power(&mut hd, 0.0);
    assert_eq!(norm(&h), 1.0);
    assert!(near(lift(&h), 0.0));
}

#[test]
/// Behaviour: pitched down well above the ground with the engine off, lift is multiplied by the normalized collective times four. Why: the original takes that branch when pitch < 0 and height > 10, and does not clamp the collective there.
fn engine_off_pitched_down_high_up() {
    let (h, mut hd) = heli();
    hd.velocity.y = 10.0;
    hd.mass = 1.0;
    hd.pitch = -1.0;
    hd.height = 20.0;
    h.calculate_engine_power(&mut hd, 0.0);
    assert!(near(lift(&h), 4.704));
    set_collective(&h, 200.0);
    h.calculate_engine_power(&mut hd, 0.0);
    assert!(near(norm(&h), 1.5));
    assert!(near(lift(&h), 14.112));
}

#[test]
/// Behaviour: pitched down at 10 or lower falls back to the level formula. Why: the original needs height strictly above 10 for the pitched-down branch.
fn engine_off_pitched_down_low_uses_level_formula() {
    let (h, mut hd) = heli();
    hd.velocity.y = 10.0;
    hd.mass = 1.0;
    hd.pitch = -1.0;
    hd.height = 10.0;
    h.calculate_engine_power(&mut hd, 0.0);
    assert!(near(lift(&h), 1.176));
}

#[test]
/// Behaviour: for an axis-aligned body far above the ground and no air density, drag is the base coefficient per axis. Why: the original uses 0.004 / 0.003 / 0.0001 as the base factors for the x, y and z axes.
fn drag_base_coefficients() {
    let (h, hd) = heli();
    let mut out = Vector3::default();
    h.get_3d_drag(0.0, &hd, &mut out, 500.0);
    assert!(near(out.x, 0.004) && near(out.y, 0.003) && near(out.z, 0.0001), "{out:?}");
}

#[test]
/// Behaviour: air density adds to each axis. Why: the original adds 0.005, 0.04 and 0.0005 per unit of density to the x, y and z factors.
fn drag_grows_with_air_density() {
    let (h, hd) = heli();
    let mut out = Vector3::default();
    h.get_3d_drag(1.0, &hd, &mut out, 500.0);
    assert!(near(out.x, 0.009) && near(out.y, 0.043) && near(out.z, 0.0006), "{out:?}");
}

#[test]
/// Behaviour: at height 0 the ground effect raises every factor. Why: the original scales by (100 - height) / 100 and adds 0.005 + 0.004, 0.01 + 0.003 and 0.0003 + 0.0001.
fn drag_ground_effect_at_height_zero() {
    let (h, hd) = heli();
    let mut out = Vector3::default();
    h.get_3d_drag(0.0, &hd, &mut out, 0.0);
    assert!(near(out.x, 0.009) && near(out.y, 0.013) && near(out.z, 0.0004), "{out:?}");
}

#[test]
/// Behaviour: at height 50 the ground effect is half strength. Why: the original's ground factor is (100 - 50) / 100.
fn drag_ground_effect_at_height_fifty() {
    let (h, hd) = heli();
    let mut out = Vector3::default();
    h.get_3d_drag(0.0, &hd, &mut out, 50.0);
    assert!(near(out.x, 0.0065) && near(out.y, 0.008) && near(out.z, 0.00025), "{out:?}");
}

#[test]
/// Behaviour: the ground effect is off from height 100 up. Why: the original applies the factor only below 100.
fn drag_ground_effect_ends_at_one_hundred() {
    let (h, hd) = heli();
    let (mut a, mut b) = (Vector3::default(), Vector3::default());
    h.get_3d_drag(0.5, &hd, &mut a, 100.0);
    h.get_3d_drag(0.5, &hd, &mut b, 5000.0);
    assert_eq!(a, b);
}

#[test]
/// Behaviour: a nose-down helicopter above 5 with the engine off gets extra vertical drag. Why: the original adds -pitch / 900 * 14 to the y factor, counted twice (15 times the base for pitch -450).
fn drag_pitched_down_engine_off_adds_vertical_drag() {
    let (h, mut hd) = heli();
    hd.pitch = -450.0;
    hd.height = 10.0;
    let mut out = Vector3::default();
    h.get_3d_drag(0.0, &hd, &mut out, 500.0);
    assert!(near(out.y, 0.045), "{out:?}");
    assert!(near(out.x, 0.004) && near(out.z, 0.0001));
}

#[test]
/// Behaviour: the pitch penalty does not apply with the engine running, at or below height 5, or when pitched up. Why: the original requires engine off, pitch < 0 and height > 5.
fn drag_pitch_penalty_conditions() {
    let (h, mut hd) = heli();
    let mut out = Vector3::default();
    hd.pitch = -450.0;
    hd.height = 10.0;
    hd.engine_on = 1;
    h.get_3d_drag(0.0, &hd, &mut out, 500.0);
    assert!(near(out.y, 0.003), "engine on");
    hd.engine_on = 0;
    hd.height = 5.0;
    h.get_3d_drag(0.0, &hd, &mut out, 500.0);
    assert!(near(out.y, 0.003), "height 5");
    hd.height = 10.0;
    hd.pitch = 450.0;
    h.get_3d_drag(0.0, &hd, &mut out, 500.0);
    assert!(near(out.y, 0.003), "pitched up");
}

#[test]
/// Behaviour: a body yawed a quarter turn swaps the x and z drag factors. Why: the original weights the factors by the absolute values of the body's rotation rows.
fn drag_follows_body_rotation() {
    let (h, mut hd) = heli();
    let rows = &mut hd.part_mut(0xa0).local_transform.rot.rows;
    rows[0] = vec3(0.0, 0.0, 1.0);
    rows[2] = vec3(1.0, 0.0, 0.0);
    let mut out = Vector3::default();
    h.get_3d_drag(0.0, &hd, &mut out, 500.0);
    assert!(near(out.x, 0.0001) && near(out.y, 0.003) && near(out.z, 0.004), "{out:?}");
}

fn set_up_axis(h: &Helicopter, x: f32, y: f32, z: f32) {
    let mut c = h.controls.borrow_mut();
    let c = c.as_mut().unwrap();
    c.up_axis_x = x;
    c.up_axis_y = y;
    c.up_axis_z = z;
}

fn lift_with(up: Vector3, vel: Vector3) -> f32 {
    let (h, mut hd) = heli();
    set_up_axis(&h, up.x, up.y, up.z);
    hd.velocity = vel;
    h.lift_coeff(&hd)
}

#[test]
/// Behaviour: a still helicopter has a small positive lift coefficient. Why: the original maps the zero cosine to 0.5, which lies on the middle curve piece: (0.05 / 0.35) * 0.2 / 64.
fn lift_coeff_when_still() {
    let got = lift_with(vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, 0.0));
    assert!(near(got * 64.0, 0.05 / 0.35 * 0.2));
}

#[test]
/// Behaviour: moving straight down the control axis gives zero lift. Why: the cosine is 1, which the original's last curve piece maps to 0.
fn lift_coeff_straight_down_is_zero() {
    assert!(near(lift_with(vec3(0.0, 1.0, 0.0), vec3(0.0, -5.0, 0.0)), 0.0));
}

#[test]
/// Behaviour: moving straight up the control axis gives the most negative coefficient, -0.5 / 64. Why: the cosine is -1, mapped to 0 on the first curve piece, which gives -0.5.
fn lift_coeff_straight_up_is_most_negative() {
    assert!(near(lift_with(vec3(0.0, 1.0, 0.0), vec3(0.0, 5.0, 0.0)) * 64.0, -0.5));
}

#[test]
/// Behaviour: the coefficient does not depend on the speed, only on its direction. Why: the original normalizes the velocity when its length is above zero.
fn lift_coeff_ignores_speed() {
    let a = lift_with(vec3(0.0, 0.5, 0.0), vec3(0.0, -1.0, 0.0));
    let b = lift_with(vec3(0.0, 0.5, 0.0), vec3(0.0, -10.0, 0.0));
    assert_eq!(a, b);
}

#[test]
/// Behaviour: the three curve pieces give the expected values. Why: the original uses the pieces cos/0.45*0.5-0.5 below 0.45, (cos-0.45)/0.35*0.2 up to 0.7 and (cos-0.7)/-0.3*0.2+0.2 above, then divides by 64.
fn lift_coeff_curve_pieces() {
    let low = lift_with(vec3(0.0, 0.5, 0.0), vec3(0.0, 1.0, 0.0));
    assert!(near(low * 64.0, 0.25 / 0.45 * 0.5 - 0.5), "low");
    let mid = lift_with(vec3(0.0, 0.2, 0.0), vec3(0.0, -1.0, 0.0));
    assert!(near(mid * 64.0, 0.15 / 0.35 * 0.2), "mid");
    let high = lift_with(vec3(0.0, 0.5, 0.0), vec3(0.0, -1.0, 0.0));
    assert!(near(high * 64.0, 0.05 / -0.3 * 0.2 + 0.2), "high");
}

#[test]
/// Behaviour: the x velocity pairs with the x control axis and the z velocity with the z axis. Why: the original dots the negated, normalized velocity with the three control axis components.
fn lift_coeff_uses_each_axis() {
    assert!(near(lift_with(vec3(1.0, 0.0, 0.0), vec3(-3.0, 0.0, 0.0)), 0.0), "x");
    assert!(near(lift_with(vec3(0.0, 0.0, 1.0), vec3(0.0, 0.0, 3.0)) * 64.0, -0.5), "z");
}

fn weathervane(vel: Vector3) -> Vector3 {
    let (h, mut hd) = heli();
    hd.velocity = vel;
    let mut out = Vector3::default();
    h.weathervane_transverse_force(&hd, &mut out);
    out
}

#[test]
/// Behaviour: a still helicopter feels no weathervane force. Why: every term of the original is proportional to the squared speed.
fn weathervane_still_is_zero() {
    let f = weathervane(vec3(0.0, 0.0, 0.0));
    assert!(near(f.x, 0.0) && near(f.y, 0.0) && near(f.z, 0.0), "{f:?}");
}

#[test]
/// Behaviour: flying along the nose axis pushes sideways on x and gives a half-strength forward push on z. Why: the original gives x = -0.011 s^2 * side and z = -0.009 s^2 * forward + 0.5 * (-x), with side 1 and forward 0.
fn weathervane_along_nose() {
    let f = weathervane(vec3(0.0, 0.0, 10.0));
    assert!(near(f.x, -1.1) && near(f.y, 0.0) && near(f.z, 0.55), "{f:?}");
}

#[test]
/// Behaviour: sideways flight gives a yaw torque and drag on z. Why: the original gives y = 0.1 s^2 (1 - |side|) signed by the forward component, and z = -0.009 s^2 * forward.
fn weathervane_sideways() {
    let f = weathervane(vec3(10.0, 0.0, 0.0));
    assert!(near(f.x, 0.0) && near(f.y, 10.0) && near(f.z, -0.9), "{f:?}");
}

#[test]
/// Behaviour: sideways flight in the opposite direction mirrors the force. Why: the original takes the sign of the yaw torque and the z force from the forward component.
fn weathervane_sideways_mirrors() {
    let f = weathervane(vec3(-10.0, 0.0, 0.0));
    assert!(near(f.y, -10.0) && near(f.z, 0.9), "{f:?}");
}

#[test]
/// Behaviour: a force on a motionless body accelerates it by force / mass * dt and reports speed 0. Why: the original adds force / mass * dt per axis, and its drag term vanishes without speed.
fn apply_force_without_drag() {
    let (h, _) = heli();
    let mut vel = Vector3::default();
    let mut speed = 99.0;
    h.apply_force(&vec3(10.0, -4.0, 2.0), 2.0, &mut vel, 0.5, &vec3(1.0, 1.0, 1.0), &mut speed);
    assert!(near(vel.x, 2.5) && near(vel.y, -1.0) && near(vel.z, 0.5), "{vel:?}");
    assert_eq!(speed, 0.0);
}

#[test]
/// Behaviour: drag opposes the velocity and grows with speed. Why: the original subtracts drag * velocity * 0.2 * |velocity| from the force before dividing by mass.
fn apply_force_drag_slows_down() {
    let (h, _) = heli();
    let mut vel = vec3(10.0, 0.0, 0.0);
    let mut speed = 0.0;
    h.apply_force(&vec3(8.0, 0.0, 0.0), 4.0, &mut vel, 0.5, &vec3(0.5, 0.0, 0.0), &mut speed);
    assert!(near(vel.x, 9.75), "{vel:?}");
    assert!(near(speed, 10.0));
}

#[test]
/// Behaviour: each axis uses its own drag factor. Why: the original multiplies each velocity component by the matching drag component.
fn apply_force_drag_is_per_axis() {
    let (h, _) = heli();
    let mut vel = vec3(0.0, 3.0, 4.0);
    let mut speed = 0.0;
    h.apply_force(&vec3(0.0, 0.0, 0.0), 1.0, &mut vel, 1.0, &vec3(0.0, 1.0, 1.0), &mut speed);
    assert!(near(vel.x, 0.0) && near(vel.y, 0.0) && near(vel.z, 0.0), "{vel:?}");
    assert!(near(speed, 5.0));
}

#[test]
/// Behaviour: a body already facing the model direction keeps the registration offset unchanged. Why: the rotation is the identity when the facing is (0, 0, 1).
fn helipad_offset_identity_facing() {
    let d = helipad_offset(vec3(0.0, 0.0, 1.0), [3.0, -2.0, 5.0]);
    assert!(near(d.x, 3.0) && near(d.y, -2.0) && near(d.z, 5.0), "{d:?}");
}

#[test]
/// Behaviour: a body facing +x turns the offset a quarter turn about the vertical axis. Why: the rotation takes the model facing (0, 0, 1) onto (1, 0, 0), so z maps to x and x maps to -z.
fn helipad_offset_quarter_turn() {
    let a = helipad_offset(vec3(1.0, 0.0, 0.0), [0.0, 0.0, 1.0]);
    assert!(near(a.x, 1.0) && near(a.y, 0.0) && near(a.z, 0.0), "{a:?}");
    let b = helipad_offset(vec3(1.0, 0.0, 0.0), [1.0, 0.0, 0.0]);
    assert!(near(b.x, 0.0) && near(b.y, 0.0) && near(b.z, -1.0), "{b:?}");
}

#[test]
/// Behaviour: the offset keeps its length under any facing. Why: the helipad offset is a pure rotation.
fn helipad_offset_preserves_length() {
    for o in [vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, -1.0), vec3(0.6, 0.0, 0.8), vec3(0.0, 1.0, 0.0)] {
        let d = helipad_offset(o, [3.0, 4.0, 12.0]);
        assert!(near((d.x * d.x + d.y * d.y + d.z * d.z).sqrt(), 13.0), "{o:?} gives {d:?}");
    }
}
