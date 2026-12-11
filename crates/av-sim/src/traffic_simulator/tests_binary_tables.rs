use super::*;

/// When there is no lot, the lot deactivation and activation routines return immediately, without touching
/// the simulator.
#[test]
fn r_o1_03a_null_lot_returns() {
    let s = TrafficSimulator::new();
    s.do_lot_deactivated(None);
    s.do_lot_activated(None);
    assert!(s.lots_by_traffic_bucket.borrow().is_empty());
    assert_eq!(s.next_transit_switch_key(), 1);
}
