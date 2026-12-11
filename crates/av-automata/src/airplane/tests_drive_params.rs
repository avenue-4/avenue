//! Covers the airplane's initial member values, the drive parameters loaded from the automata group hierarchy, and the player drive parameters.
use super::*;
use crate::automata_scripts::AutomataDriveParams;

fn approx(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-5, "{a} != {b}");
}

/// A group whose drive-parameter record holds the given (index, value) floats and zeros elsewhere.
fn drive_group(vals: &[(usize, f32)]) -> Rc<OccupantGroupTemplate> {
    let g = Rc::new(OccupantGroupTemplate::new());
    let mut p = AutomataDriveParams::default();
    for (i, v) in vals {
        p.f[*i] = *v;
    }
    *g.buffer_e0.borrow_mut() = p.f.iter().flat_map(|f| f.to_le_bytes()).collect();
    g
}

/// A group whose player-drive record holds the given (float index, value) pairs and zeros elsewhere.
fn player_group(vals: &[(usize, f32)]) -> Rc<OccupantGroupTemplate> {
    let g = Rc::new(OccupantGroupTemplate::new());
    let mut f = [0f32; 35];
    for (i, v) in vals {
        f[*i] = *v;
    }
    let mut bytes = vec![0u8; 8];
    bytes.extend(f.iter().flat_map(|x| x.to_le_bytes()));
    *g.buffer_e8.borrow_mut() = bytes;
    g
}

/// Behaviour: a new airplane starts on the ground with three drops and the player-drive tuning defaults. Why: the constructor zeroes the mode and counters, sets the drop count to 3 and the twelve control rates to 0.4, 0.3, 0.2, 1.0, 0.5, 0.2, 0.1, 0.3, 0.1, 0.2, 0.2, 0.1.
#[test]
fn new_airplane_has_the_constructor_defaults() {
    let a = Airplane::fields();
    assert_eq!(a.rd(|s| s.airplane_state), 0);
    assert_eq!(a.rd(|s| s.drops_left), 3);
    assert_eq!(a.rd(|s| s.call_number), 0);
    assert_eq!(a.rd(|s| s.dispatch_state), 0);
    assert_eq!(a.rd(|s| s.home_read), 0);
    assert_eq!(a.rd(|s| s.controls), AirplaneControls::default());
    let got = [
        a.rd(|s| s.throttle_rate),
        a.rd(|s| s.min_throttle_flying),
        a.rd(|s| s.roll_control_rate),
        a.rd(|s| s.pitch_control_rate),
        a.rd(|s| s.pitch_down_rate),
        a.rd(|s| s.flaps_rate),
        a.rd(|s| s.flaps_down_rate),
        a.rd(|s| s.approach_throttle),
        a.rd(|s| s.descent_pitch),
        a.rd(|s| s.max_trim),
        a.rd(|s| s.yaw_control_rate),
        a.rd(|s| s.trim_rate),
    ];
    let want = [0.4f32, 0.3, 0.2, 1.0, 0.5, 0.2, 0.1, 0.3, 0.1, 0.2, 0.2, 0.1];
    for (g, w) in got.iter().zip(want) {
        assert_eq!(g.to_bits(), w.to_bits());
    }
}

/// Behaviour: the airplane's own class id is 0xcbeb4f62 and it ignores messages. Why: the original answers that id from its class-id getter and its message handler just returns true.
#[test]
fn class_id_and_message_handler() {
    let a = Airplane::fields();
    assert_eq!(a.get_gzclsid(), 0xcbeb_4f62);
    assert!(a.do_message());
}

/// Behaviour: the call number is stored as 16 bits and read back unchanged. Why: the original keeps an unsigned short and returns it zero-extended.
#[test]
fn call_number_round_trips_over_the_full_range() {
    let a = Airplane::fields();
    assert_eq!(a.get_call_number(), 0);
    a.set_call_number(0xffff);
    assert_eq!(a.get_call_number(), 0xffff);
    a.set_call_number(7);
    assert_eq!(a.get_call_number(), 7);
}

/// Behaviour: with no group the drive parameters take the built-in defaults. Why: the original fills mass 100, lift 1, speeds 25 and 150, the angle limits and the thrust 10000 when the group chain has no record.
#[test]
fn no_group_loads_the_built_in_drive_defaults() {
    let a = Airplane::fields();
    a.load_drive_parameters_from(None);
    assert_eq!(a.rd(|s| s.mass), 100.0);
    assert_eq!(a.rd(|s| s.lift_coefficient), 1.0);
    assert_eq!(a.rd(|s| s.min_speed), 25.0);
    assert_eq!(a.rd(|s| s.max_speed), 150.0);
    assert_eq!(a.rd(|s| s.max_pitch).to_bits(), 0.2617994f32.to_bits());
    assert_eq!(a.rd(|s| s.max_roll).to_bits(), 0.7853982f32.to_bits());
    assert_eq!(a.rd(|s| s.yaw_rate).to_bits(), 0.5235988f32.to_bits());
    assert_eq!(a.rd(|s| s.thrust), 10000.0);
    assert_eq!(a.rd(|s| s.flaps_lift_factor).to_bits(), 0.4f32.to_bits());
    assert_eq!(a.rd(|s| s.pitch_rate).to_bits(), 0.06544985f32.to_bits());
    assert_eq!(a.rd(|s| s.roll_rate).to_bits(), 0.3926991f32.to_bits());
    assert_eq!(a.rd(|s| s.params_39c).to_bits(), 0.043633234f32.to_bits());
    assert_eq!(a.rd(|s| s.params_3a0), 10000.0);
    assert_eq!(a.rd(|s| s.params_3a4).to_bits(), 0.04f32.to_bits());
    assert_eq!(a.rd(|s| s.lift_angle_peak).to_bits(), 0.5235988f32.to_bits());
    assert_eq!(a.rd(|s| s.lift_coef_zero).to_bits(), 0.08f32.to_bits());
    assert_eq!(a.rd(|s| s.lift_coef_peak).to_bits(), 0.68f32.to_bits());
    assert_eq!(a.rd(|s| s.lift_coef_stall), 0.0);
}

/// Behaviour: a group with every value set replaces every default, and the two speeds are scaled by 1000. Why: the original stores each non-zero record value and multiplies the speed entries by 1000.
#[test]
fn full_group_replaces_every_default() {
    let vals: Vec<(usize, f32)> = vec![
        (0, 50.0),
        (1, 2.0),
        (2, 0.125),
        (3, 0.5),
        (4, 0.5),
        (5, 0.25),
        (6, 1.0),
        (7, 0.75),
        (8, 2.0),
        (9, 0.125),
        (10, 8000.0),
        (11, 7000.0),
        (12, 0.5),
        (13, 0.0625),
        (14, 1.5),
        (15, 0.25),
        (16, 0.75),
        (17, 0.5),
    ];
    let a = Airplane::fields();
    a.load_drive_parameters_from(Some(drive_group(&vals)));
    let got = [
        a.rd(|s| s.mass),
        a.rd(|s| s.lift_coefficient),
        a.rd(|s| s.min_speed),
        a.rd(|s| s.max_speed),
        a.rd(|s| s.max_pitch),
        a.rd(|s| s.pitch_rate),
        a.rd(|s| s.max_roll),
        a.rd(|s| s.roll_rate),
        a.rd(|s| s.yaw_rate),
        a.rd(|s| s.params_39c),
        a.rd(|s| s.thrust),
        a.rd(|s| s.params_3a0),
        a.rd(|s| s.flaps_lift_factor),
        a.rd(|s| s.params_3a4),
        a.rd(|s| s.lift_angle_peak),
        a.rd(|s| s.lift_coef_zero),
        a.rd(|s| s.lift_coef_peak),
        a.rd(|s| s.lift_coef_stall),
    ];
    let want =
        [50.0, 2.0, 125.0, 500.0, 0.5, 0.25, 1.0, 0.75, 2.0, 0.125, 8000.0, 7000.0, 0.5, 0.0625, 1.5, 0.25, 0.75, 0.5];
    assert_eq!(got, want);
}

/// Behaviour: an all-zero record gives the built-in defaults, including the derived ones. Why: every zero entry falls back to its default in the original.
#[test]
fn zero_record_falls_back_to_the_defaults() {
    let a = Airplane::fields();
    a.load_drive_parameters_from(Some(drive_group(&[])));
    let b = Airplane::fields();
    b.load_drive_parameters_from(None);
    assert_eq!(a.rd(|s| s.mass), b.rd(|s| s.mass));
    assert_eq!(a.rd(|s| s.min_speed), 25.0);
    assert_eq!(a.rd(|s| s.max_speed), 150.0);
    assert_eq!(a.rd(|s| s.max_pitch).to_bits(), b.rd(|s| s.max_pitch).to_bits());
    assert_eq!(a.rd(|s| s.thrust), 10000.0);
    assert_eq!(a.rd(|s| s.lift_coef_peak).to_bits(), b.rd(|s| s.lift_coef_peak).to_bits());
}

/// Behaviour: when the rate entries are zero they derive from the limits that were just loaded. Why: the original uses a quarter of max pitch, half of max roll, a twelfth of the yaw rate, the thrust itself, and a tenth of the flap factor.
#[test]
fn derived_rates_follow_the_loaded_limits() {
    let a = Airplane::fields();
    a.load_drive_parameters_from(Some(drive_group(&[(4, 0.4), (6, 0.6), (8, 0.9), (10, 5000.0), (12, 0.3)])));
    assert_eq!(a.rd(|s| s.pitch_rate), 0.4f32 * 0.25);
    assert_eq!(a.rd(|s| s.roll_rate), 0.6f32 * 0.5);
    assert_eq!(a.rd(|s| s.params_39c), 0.9f32 / 12.0);
    assert_eq!(a.rd(|s| s.params_3a0), 5000.0);
    assert_eq!(a.rd(|s| s.params_3a4), 0.3f32 / 10.0);
}

/// Behaviour: the stall coefficient of minus zero is stored as plus zero. Why: the original picks the literal 0.0 when the record value compares equal to zero.
#[test]
fn negative_zero_stall_coefficient_is_stored_as_positive_zero() {
    let a = Airplane::fields();
    a.load_drive_parameters_from(Some(drive_group(&[(17, -0.0)])));
    assert_eq!(a.rd(|s| s.lift_coef_stall).to_bits(), 0);
}

/// Behaviour: a group without a record uses the record of the nearest parent that has one. Why: the original walks the parent chain until a group has drive parameters.
#[test]
fn drive_parameters_come_from_the_nearest_parent_with_a_record() {
    let parent = drive_group(&[(0, 77.0)]);
    let child = Rc::new(OccupantGroupTemplate::new());
    *child.parent.borrow_mut() = Some(parent);
    let a = Airplane::fields();
    a.load_drive_parameters_from(Some(child));
    assert_eq!(a.rd(|s| s.mass), 77.0);
}

/// Behaviour: a chain with no record anywhere gives the defaults. Why: the loop ends at the root and the original then applies the built-in values.
#[test]
fn chain_without_any_record_gives_the_defaults() {
    let child = Rc::new(OccupantGroupTemplate::new());
    let a = Airplane::fields();
    a.put_mass(1.0);
    a.load_drive_parameters_from(Some(child));
    assert_eq!(a.rd(|s| s.mass), 100.0);
    assert_eq!(a.rd(|s| s.max_speed), 150.0);
}

/// Behaviour: the child's own record wins over its parent's. Why: the walk stops at the first group that has a record.
#[test]
fn own_record_wins_over_the_parent() {
    let parent = drive_group(&[(0, 77.0)]);
    let child = drive_group(&[(0, 33.0)]);
    *child.parent.borrow_mut() = Some(parent);
    let a = Airplane::fields();
    a.load_drive_parameters_from(Some(child));
    assert_eq!(a.rd(|s| s.mass), 33.0);
}

/// Behaviour: player drive parameters keep the defaults when the group chain has no record. Why: the original returns before touching any member.
#[test]
fn player_drive_without_a_record_changes_nothing() {
    let a = Airplane::fields();
    a.put_max_speed(123.0);
    a.load_player_drive_parameters_from(None);
    a.load_player_drive_parameters_from(Some(Rc::new(OccupantGroupTemplate::new())));
    assert_eq!(a.rd(|s| s.max_speed), 123.0);
    assert_eq!(a.rd(|s| s.throttle_rate).to_bits(), 0.4f32.to_bits());
}

/// Behaviour: player drive values replace the tuning members after scaling: the speed by 1000, every rate by 0.01. Why: the original multiplies each record value and stores it only when the product is non-zero.
#[test]
fn player_drive_values_are_scaled_and_stored() {
    // Float indices: (offset - 8) / 4.
    let g = player_group(&[
        (0, 0.125),
        (22, 50.0),
        (28, 40.0),
        (23, 30.0),
        (24, 20.0),
        (25, 10.0),
        (29, 25.0),
        (30, 15.0),
        (31, 35.0),
        (32, 45.0),
        (34, 5.0),
        (26, 55.0),
        (33, 60.0),
    ]);
    let a = Airplane::fields();
    a.load_player_drive_parameters_from(Some(g));
    assert_eq!(a.rd(|s| s.max_speed), 125.0);
    assert_eq!(a.rd(|s| s.throttle_rate), 50.0f32 * 0.01);
    assert_eq!(a.rd(|s| s.min_throttle_flying), 40.0f32 * 0.01);
    assert_eq!(a.rd(|s| s.roll_control_rate), 30.0f32 * 0.01);
    assert_eq!(a.rd(|s| s.pitch_control_rate), 20.0f32 * 0.01);
    assert_eq!(a.rd(|s| s.pitch_down_rate), 10.0f32 * 0.01);
    assert_eq!(a.rd(|s| s.flaps_rate), 25.0f32 * 0.01);
    assert_eq!(a.rd(|s| s.flaps_down_rate), 15.0f32 * 0.01);
    assert_eq!(a.rd(|s| s.approach_throttle), 35.0f32 * 0.01);
    assert_eq!(a.rd(|s| s.descent_pitch), 45.0f32 * 0.01);
    assert_eq!(a.rd(|s| s.max_trim), 5.0f32 * 0.01);
    assert_eq!(a.rd(|s| s.yaw_control_rate), 55.0f32 * 0.01);
    assert_eq!(a.rd(|s| s.trim_rate), 60.0f32 * 0.01);
}

/// Behaviour: zero entries of the player record leave the current values alone. Why: the original keeps the old member when the scaled value is zero.
#[test]
fn player_drive_zero_entries_keep_the_current_values() {
    let a = Airplane::fields();
    a.put_max_speed(99.0);
    a.load_player_drive_parameters_from(Some(player_group(&[(22, 100.0)])));
    assert_eq!(a.rd(|s| s.max_speed), 99.0);
    approx(a.rd(|s| s.throttle_rate), 1.0);
    assert_eq!(a.rd(|s| s.min_throttle_flying).to_bits(), 0.3f32.to_bits());
    assert_eq!(a.rd(|s| s.trim_rate).to_bits(), 0.1f32.to_bits());
}

/// Behaviour: the player record is also found on a parent group. Why: the original walks the parent chain for it as well.
#[test]
fn player_drive_record_is_found_up_the_chain() {
    let child = Rc::new(OccupantGroupTemplate::new());
    *child.parent.borrow_mut() = Some(player_group(&[(0, 0.25)]));
    let a = Airplane::fields();
    a.load_player_drive_parameters_from(Some(child));
    assert_eq!(a.rd(|s| s.max_speed), 250.0);
}
