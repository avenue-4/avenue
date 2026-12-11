//! Earthquake instance and manager behaviour that needs no city services: identity getters, the fault-line walk, the mouse-down intensity ramp, and the phase timer.
use super::*;

const STRAIGHT: [[f32; 2]; 4] = [[0.0, 0.0], [10.0, 0.0], [20.0, 0.0], [30.0, 0.0]];

fn walker(max: f32, t: f32, step: f32) -> Rc<DisasterInstanceEarthquake> {
    let q = DisasterInstanceEarthquake::new();
    q.st.borrow_mut().fault_line1.extend(STRAIGHT);
    q.st.borrow_mut().fault_line2.extend(STRAIGHT);
    q.st.borrow_mut().max_x = max;
    q.st.borrow_mut().max_z = max;
    q.st.borrow_mut().t = t;
    q.st.borrow_mut().t_step = step;
    q
}

fn set_shake_interval(v: u32) {
    THREAD_STATE.with(|tls| tls.k_micro_secs_between_shake_effects.set(v));
}

/// Behaviour: the instance reports the earthquake disaster id. Why: the original `GetID` returns the constant 1117141010.
#[test]
fn instance_id_is_the_earthquake_constant() {
    let q = DisasterInstanceEarthquake::new();
    assert_eq!(DisasterInstance::get_id(&*q), 1_117_141_010);
}

/// Behaviour: the manager reports the same id as its instances. Why: the original manager's `GetID` also returns 1117141010.
#[test]
fn manager_id_matches() {
    assert_eq!(DisasterManagerEarthquake::new().get_id(), 1_117_141_010);
}

/// Behaviour: the manager's class id is fixed. Why: the original `GetCLSID` returns 168324051.
#[test]
fn manager_class_id_is_fixed() {
    assert_eq!(DisasterManagerEarthquake::new().get_gzclsid(), 168_324_051);
}

/// Behaviour: an earthquake is always in phase 1, has no location and no damaged-occupant count. Why: the original returns 1, 0 (leaving the outputs alone) and 0 from those getters.
#[test]
fn constant_getters() {
    let q = DisasterInstanceEarthquake::new();
    let (mut x, mut z) = (3, 4);
    assert_eq!(DisasterInstance::get_phase(&*q), 1);
    assert!(!DisasterInstance::get_location(&*q, &mut x, &mut z));
    assert_eq!((x, z), (3, 4));
    assert_eq!(q.get_damaged_occupants_count(), 0);
}

/// Behaviour: a fresh instance has no manager and sits in phase 0 at 10 percent intensity. Why: the original constructor zeroes the manager and state fields and starts the intensity at 0.1.
#[test]
fn fresh_instance_defaults() {
    let q = DisasterInstanceEarthquake::new();
    assert!(DisasterInstance::get_manager(&*q).is_none());
    assert_eq!(q.st.borrow().state, 0);
    assert!((q.st.borrow().intensity - 0.1).abs() < 1e-6);
    assert_eq!(q.st.borrow().phase_time, 0);
    assert_eq!(q.st.borrow().shake_time, 0);
}

/// Behaviour: the manager cannot start an earthquake without a location. Why: the original `AttemptDisasterStart()` with no arguments just returns 0.
#[test]
fn manager_start_without_location_fails() {
    assert!(!DisasterManagerEarthquake::new().attempt_disaster_start());
}

/// Behaviour: the manager ignores standard messages. Why: the original `OnStandardMessage` returns true.
#[test]
fn manager_standard_message_returns_true() {
    use ::av_lib::command::{CommandParameterSet, Message2CommandDispatcherMessage};
    let m = DisasterManagerEarthquake::new();
    let msg: MessageRef =
        Message2CommandDispatcherMessage::with_sets(1, CommandParameterSet::new(), CommandParameterSet::new());
    assert!(m.on_standard_message(&msg));
}

/// Behaviour: only one earthquake can run at a time. Why: the original returns null from AttemptDisasterStart(x, z) when the manager's instance list is not empty.
#[test]
fn second_earthquake_is_refused() {
    let m = DisasterManagerEarthquake::new();
    let first = DisasterInstanceEarthquake::new();
    let as_inst: Rc<dyn DisasterInstance> = first;
    m.base.add_instance_to_list(Some(&as_inst));
    assert!(m.attempt_disaster_start_at(5, 5).is_none());
    assert_eq!(m.base.instances.borrow().len(), 1);
}

/// Behaviour: static shutdown clears the initialized flag and succeeds. Why: the original `StaticShutdown` zeroes sbInited and returns 1.
#[test]
fn static_shutdown_clears_flag() {
    INITED.set(true);
    assert!(DisasterInstanceEarthquake::static_shutdown());
    assert!(!INITED.get());
}

/// Behaviour: a cubic Bezier starts on its first control point. Why: at t = 0 the original's weights are 1, 0, 0, 0.
#[test]
fn bezier_starts_at_first_point() {
    assert_eq!(eval_bezier(&[[2.0, 3.0], [9.0, 9.0], [8.0, 8.0], [7.0, 1.0]], 0.0), [2.0, 3.0]);
}

/// Behaviour: a cubic Bezier ends on its last control point. Why: at t = 1 the original's weights are 0, 0, 0, 1.
#[test]
fn bezier_ends_at_last_point() {
    assert_eq!(eval_bezier(&[[2.0, 3.0], [9.0, 9.0], [8.0, 8.0], [7.0, 1.0]], 1.0), [7.0, 1.0]);
}

/// Behaviour: evenly spaced collinear control points give the middle of the segment at t = 0.5. Why: the Bernstein weights are 1/8, 3/8, 3/8, 1/8.
#[test]
fn bezier_midpoint_of_straight_line() {
    let p = eval_bezier(&STRAIGHT, 0.5);
    assert!((p[0] - 15.0).abs() < 1e-4 && p[1].abs() < 1e-6);
}

/// Behaviour: the fault-line walk returns the point of each side and advances the parameter by one step. Why: the original evaluates both Beziers at the current parameter and then adds the step.
#[test]
fn fault_walk_returns_points_and_advances() {
    let q = walker(100.0, 0.5, 0.25);
    let (mut a, mut b) = (PtOnFaultLine::default(), PtOnFaultLine::default());
    assert!(q.get_next_points_on_fault_line(&mut a, &mut b));
    assert!(a.valid && b.valid);
    assert!((a.x - 15.0).abs() < 1e-4 && (b.x - 15.0).abs() < 1e-4);
    assert!((q.st.borrow().t - 0.75).abs() < 1e-6);
}

/// Behaviour: a point past the map's far edge ends that side of the fault line only. Why: the original marks the side done when x exceeds the maximum x.
#[test]
fn fault_walk_side_ends_past_map_edge() {
    let q = walker(100.0, 1.0, 0.25);
    q.st.borrow_mut().fault_line1[3] = [150.0, 0.0];
    let (mut a, mut b) = (PtOnFaultLine::default(), PtOnFaultLine::default());
    assert!(q.get_next_points_on_fault_line(&mut a, &mut b));
    assert!(!a.valid && b.valid);
    assert!(q.st.borrow().line1_done && !q.st.borrow().line2_done);
}

/// Behaviour: a point with negative x ends its side. Why: the original compares x against zero first and finishes the side when it is below.
#[test]
fn fault_walk_side_ends_on_negative_x() {
    let q = walker(100.0, 0.0, 0.25);
    q.st.borrow_mut().fault_line2[0] = [-1.0, 5.0];
    let (mut a, mut b) = (PtOnFaultLine::default(), PtOnFaultLine::default());
    q.get_next_points_on_fault_line(&mut a, &mut b);
    assert!(a.valid && !b.valid);
    assert!(q.st.borrow().line2_done);
}

/// Behaviour: a point with negative z ends its side. Why: the original finishes the side when z is below zero.
#[test]
fn fault_walk_side_ends_on_negative_z() {
    let q = walker(100.0, 0.0, 0.25);
    q.st.borrow_mut().fault_line1[0] = [5.0, -2.0];
    let (mut a, mut b) = (PtOnFaultLine::default(), PtOnFaultLine::default());
    q.get_next_points_on_fault_line(&mut a, &mut b);
    assert!(!a.valid && b.valid);
}

/// Behaviour: a point beyond the map's maximum z ends its side. Why: the original also checks z against the maximum z.
#[test]
fn fault_walk_side_ends_past_max_z() {
    let q = walker(100.0, 0.0, 0.25);
    q.st.borrow_mut().max_z = -0.5;
    let (mut a, mut b) = (PtOnFaultLine::default(), PtOnFaultLine::default());
    q.get_next_points_on_fault_line(&mut a, &mut b);
    assert!(!a.valid && !b.valid);
}

/// Behaviour: a NaN point ends its side. Why: every comparison the original makes with NaN is false, which counts as off the map.
#[test]
fn fault_walk_nan_ends_side() {
    let q = walker(100.0, 0.0, 0.25);
    q.st.borrow_mut().fault_line1[0] = [f32::NAN, 0.0];
    let (mut a, mut b) = (PtOnFaultLine::default(), PtOnFaultLine::default());
    q.get_next_points_on_fault_line(&mut a, &mut b);
    assert!(!a.valid && q.st.borrow().line1_done);
}

/// Behaviour: once both sides are done the walk stops and touches nothing. Why: the original returns 0 at once when both done flags are set.
#[test]
fn fault_walk_finished_returns_false() {
    let q = walker(100.0, 0.5, 0.25);
    q.st.borrow_mut().line1_done = true;
    q.st.borrow_mut().line2_done = true;
    let (mut a, mut b) = (PtOnFaultLine::default(), PtOnFaultLine::default());
    a.x = 7.0;
    assert!(!q.get_next_points_on_fault_line(&mut a, &mut b));
    assert_eq!(a.x, 7.0);
    assert_eq!(q.st.borrow().t, 0.5);
}

/// Behaviour: a finished side is reported invalid while the other keeps walking. Why: the original sets each point's valid flag to the inverse of its done flag.
#[test]
fn fault_walk_finished_side_stays_invalid() {
    let q = walker(100.0, 0.5, 0.25);
    q.st.borrow_mut().line1_done = true;
    let (mut a, mut b) = (PtOnFaultLine::default(), PtOnFaultLine::default());
    assert!(q.get_next_points_on_fault_line(&mut a, &mut b));
    assert!(!a.valid && b.valid);
}

/// Behaviour: while a mouse is held the intensity rises by dt times 1e-7. Why: the original adds the elapsed microseconds times 1e-7 to the intensity.
#[test]
fn mouse_down_intensity_ramps() {
    set_shake_interval(10_000);
    let q = DisasterInstanceEarthquake::new();
    q.st.borrow_mut().intensity = 0.5;
    q.do_mouse_down_update(5_000);
    assert!((q.st.borrow().intensity - 0.5005).abs() < 1e-6);
}

/// Behaviour: the intensity never exceeds 1.0. Why: the original clamps the new value to 1.0.
#[test]
fn mouse_down_intensity_clamps_at_one() {
    set_shake_interval(10_000);
    let q = DisasterInstanceEarthquake::new();
    q.st.borrow_mut().intensity = 0.9999;
    q.do_mouse_down_update(9_999);
    assert_eq!(q.st.borrow().intensity, 1.0);
}

/// Behaviour: an intensity already at 1.0 is left alone. Why: the original skips the update when the intensity is at least 1.0.
#[test]
fn mouse_down_full_intensity_unchanged() {
    set_shake_interval(10_000);
    let q = DisasterInstanceEarthquake::new();
    q.st.borrow_mut().intensity = 1.0;
    q.do_mouse_down_update(100);
    assert_eq!(q.st.borrow().intensity, 1.0);
}

/// Behaviour: the shake timer accumulates until it reaches the shake interval. Why: the original adds dt to the timer and only spawns the shake effect once the timer reaches kMicroSecsBetweenShakeEffects.
#[test]
fn mouse_down_shake_timer_accumulates() {
    set_shake_interval(10_000);
    let q = DisasterInstanceEarthquake::new();
    q.do_mouse_down_update(4_000);
    q.do_mouse_down_update(5_000);
    assert_eq!(q.st.borrow().shake_time, 9_000);
}

/// Behaviour: every animation tick advances the phase timer, whatever the phase. Why: the original adds the tick to its phase timer before it switches on the phase.
#[test]
fn animation_tick_advances_phase_timer() {
    let q = DisasterInstanceEarthquake::new();
    q.st.borrow_mut().state = 4;
    q.do_animation_tick(700);
    q.do_animation_tick(300);
    assert_eq!(q.st.borrow().phase_time, 1_000);
    assert_eq!(q.st.borrow().state, 4);
}

/// Behaviour: in the idle phase a tick changes no state. Why: the original switch has no case for phase 0.
#[test]
fn animation_tick_in_phase_zero_is_inert() {
    let q = DisasterInstanceEarthquake::new();
    q.do_animation_tick(5_000);
    assert_eq!(q.st.borrow().state, 0);
    assert_eq!(q.st.borrow().intensity.to_bits(), 0x3dcc_cccd);
}

/// Behaviour: the cool-down phase lasts until 3,000,001 microseconds have passed. Why: the original ends the earthquake only when the phase timer is at least 3000001.
#[test]
fn cooldown_does_not_end_at_exactly_three_seconds() {
    let q = DisasterInstanceEarthquake::new();
    q.st.borrow_mut().state = 3;
    q.do_animation_tick(3_000_000);
    assert_eq!(q.st.borrow().state, 3);
    assert_eq!(q.st.borrow().phase_time, 3_000_000);
}

/// Behaviour: in the mouse-down phase a tick raises the intensity. Why: the original routes phase 1 ticks to `DoMouseDownUpdate`.
#[test]
fn animation_tick_in_phase_one_ramps_intensity() {
    set_shake_interval(10_000);
    let q = DisasterInstanceEarthquake::new();
    q.st.borrow_mut().state = 1;
    q.st.borrow_mut().intensity = 0.2;
    q.do_animation_tick(1_000);
    assert!((q.st.borrow().intensity - 0.2001).abs() < 1e-6);
}

/// Behaviour: the plain state is `Send + Sync`. Why: COM handles stay outside it.
#[test]
fn earthquake_state_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<EarthquakeState>();
}

/// Behaviour: a new instance starts with intensity 0.1, the epicenter at -f32::MAX, empty fault lines and the constructor's brushes. Why: the original constructor sets exactly these and zeroes the rest.
#[test]
fn earthquake_state_defaults_match_the_constructor() {
    let q = DisasterInstanceEarthquake::new();
    let st = q.st.borrow();
    assert!(!st.initialized);
    assert_eq!(st.state, 0);
    assert_eq!(st.intensity.to_bits(), 0x3dcc_cccd);
    assert_eq!(st.epicenter, [f32::from_bits(0xff7f_ffff); 2]);
    assert!(st.fault_line1.is_empty() && st.fault_line2.is_empty());
    assert_eq!(st.brush1.size, -1);
    assert_eq!(st.brush2.altitude, 100.0);
}

/// Behaviour: accessors round-trip and nest without a borrow panic. Why: no guard outlives its expression.
#[test]
fn earthquake_state_accessors_round_trip_without_borrow_panics() {
    let q = DisasterInstanceEarthquake::new();
    q.st.borrow_mut().distance = 2.0;
    let d = q.st.borrow().distance;
    q.st.borrow_mut().distance = d + 8.0;
    assert_eq!(q.st.borrow().distance, 10.0);
    q.st.borrow_mut().prev1 = [1.0, 2.0];
    assert_eq!(q.st.borrow().prev1, [1.0, 2.0]);
    let b1 = q.st.borrow().brush1;
    q.st.borrow_mut().brush2 = b1;
    assert_eq!(q.st.borrow().brush2.size, q.st.borrow().brush1.size);
}
