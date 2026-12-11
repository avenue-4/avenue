//! `WorkOnSimCycle`: the states that have no work of their own, the state-3 work, and what entering
//! the next state prepares. Expected values read off the original's function (its two jump tables
//! and the `kNextState` table in the binary's data, which equals [`K_NEXT_STATE`]).
use super::*;

/// The `kNextState` table as stored in the original binary.
const ORIGINAL_NEXT_STATE: [u32; 20] = [16, 14, 4, 7, 5, 11, 10, 6, 0, 0, 12, 3, 13, 19, 15, 2, 17, 18, 15, 8];

/// A traffic simulator in sim-cycle `state` with a scanning iterator over the empty rect.
fn at(state: i32) -> Rc<TrafficSimulator> {
    let ts = TrafficSimulator::new();
    ts.put_sim_cycle_state(state);
    *ts.scanning_iterator.borrow_mut() = Some(Box::new(::av_lib::load_save_help::ScanningIterator {
        byte_0: 7,
        value_4: 5,
        value_8: 6,
        ..Default::default()
    }));
    ts
}

/// The scanning iterator as it stands.
fn scan(ts: &TrafficSimulator) -> ::av_lib::load_save_help::ScanningIterator {
    **ts.scanning_iterator.borrow().as_ref().expect("scanning iterator")
}

/// Behaviour: the next-state table is the original's.
/// Why: `WorkOnSimCycle` reads its static `kNextState` (20 u32) for every transition.
#[test]
fn the_next_state_table_is_the_original_one() {
    assert_eq!(K_NEXT_STATE, ORIGINAL_NEXT_STATE);
}

/// Behaviour: states 9 and 14 do no work and step on (9 to 0; 14 to 15, which resets the source
/// walk: source cell (0,0) and a new source wanted). State 1 steps to 14, which puts the boundary
/// iterator back on its rect's top-left corner with state 0.
/// Why: the original's first jump table sends 1, 9 and 14 straight to the transition; its second
/// one prepares 15 (with 1) and 14 as described.
#[test]
fn states_without_work_step_to_their_next_state() {
    let ts = at(9);
    assert!(ts.work_on_sim_cycle(&unlimited_timer()));
    assert_eq!(ts.sim_cycle_state(), 0);

    let ts = at(14);
    ts.put_current_source_x(3);
    ts.put_current_source_z(4);
    ts.put_need_next_source(0);
    assert!(ts.work_on_sim_cycle(&unlimited_timer()));
    assert_eq!(ts.sim_cycle_state(), 15);
    assert_eq!((ts.current_source_x(), ts.current_source_z(), ts.need_next_source()), (0, 0, 1));

    let ts = at(1);
    let rect = IntRect { left: 2, top: 3, right: 9, bottom: 9 };
    *ts.boundary_iterator.borrow_mut() =
        Some(Box::new(BoundaryIterator { state: 5, cur_x: 7, cur_z: 8, rect, ..Default::default() }));
    assert!(ts.work_on_sim_cycle(&unlimited_timer()));
    assert_eq!(ts.sim_cycle_state(), 14);
    let b = ts.boundary_iterator.borrow();
    let b = b.as_ref().expect("boundary iterator");
    assert_eq!((b.state, b.cur_x, b.cur_z), (0, 2, 3));
}

/// Behaviour: state 3 multiplies every transit switch's load by the traffic scale and moves to 7.
/// Why: the state 3 handler walks the transit switch map and scales the load of each node by the
/// traffic scale, then takes the transition.
#[test]
fn state_3_scales_every_transit_switch_load() {
    let ts = at(3);
    ts.put_traffic_scale(1.5);
    for (key, load) in [(1u32, 2.0f32), (2, 10.0)] {
        ts.transit_switches
            .borrow_mut()
            .insert(key, TransitSwitch { traffic_load_bits: load.to_bits(), ..TransitSwitch::default() });
    }
    assert!(ts.work_on_sim_cycle(&unlimited_timer()));
    assert_eq!(ts.sim_cycle_state(), 7);
    let loads = |k: u32| f32::from_bits(ts.transit_switches.borrow().get(&k).expect("switch").traffic_load_bits);
    assert_eq!((loads(1), loads(2)), (3.0, 15.0));
}

/// Behaviour: after state 10 the cycle goes to 12 (update the subnetworks) only when the subnetworks
/// changed (flag set); otherwise straight to 13, which sizes the subnetwork info list to the
/// subnetwork count and rewinds the scanning iterator.
/// Why: the next-state table entry for 10 is replaced with 13 when the flag is 0; the handler for 13
/// resizes the subnetwork info vector to the subnetwork count and resets the scanning iterator.
#[test]
fn unchanged_subnetworks_skip_their_update() {
    let ts = at(10);
    ts.put_byte_a6(1);
    ts.enter_sim_cycle_state();
    assert_eq!(ts.sim_cycle_state(), 12);

    let ts = at(10);
    ts.put_next_subnetwork_id(3);
    ts.enter_sim_cycle_state();
    assert_eq!(ts.sim_cycle_state(), 13);
    assert_eq!(ts.subnetwork_infos.borrow().len(), 3);
    let it = scan(&ts);
    assert_eq!((it.byte_0, it.value_4, it.value_8), (0, 0, 0));
}

/// Behaviour: entering state 10 clears the four commute counters and rewinds the scanning
/// iterator; entering 5 rewinds it without touching the counters.
/// Why: the state 10 handler clears four u32 counters and falls into the scanning reset of cases 5
/// and 6.
#[test]
fn entering_the_commute_map_refresh_clears_the_commute_counters() {
    let ts = at(6);
    ts.put_commute_count_0(1);
    ts.put_commute_count_1(2);
    ts.put_commute_counts_2_3(3);
    ts.enter_sim_cycle_state();
    assert_eq!(ts.sim_cycle_state(), 10);
    assert_eq!((ts.commute_count_0(), ts.commute_count_1(), ts.commute_counts_2_3()), (0, 0, 0));
    assert_eq!(scan(&ts).byte_0, 0);

    let ts = at(4);
    ts.put_commute_count_0(1);
    ts.enter_sim_cycle_state();
    assert_eq!((ts.sim_cycle_state(), ts.commute_count_0()), (5, 1));
    assert_eq!(scan(&ts).value_4, 0);
}
