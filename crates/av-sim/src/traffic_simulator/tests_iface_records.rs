//! The records the traffic simulator hands out are the av_iface types (`TrafficEdgeDensity`,
//! `TrafficStats`, a safe-list iterator over lots), with
//! the generated fake lots (tools/sc4fake.py).
use super::*;
use crate::safe_list::SafeList;

use ::av_networks::fakes::FakeLotInterface;

fn lots(n: usize) -> (SafeList<LotNode>, Vec<Rc<FakeLotInterface>>) {
    let list = SafeList::new();
    let mut v = Vec::new();
    for i in 0..n {
        let l = FakeLotInterface::new(&format!("lot{i}"));
        l.ret("GetFlags", 0xffu64);
        list.push_back_node(framework::libcxx::ByAddress(l.clone() as Rc<dyn LotInterface>));
        v.push(l);
    }
    (list, v)
}

/// Returns the density record stored for the key, or the empty entry.
#[test]
fn edge_density_is_the_record_of_the_map() {
    let s = TrafficSimulator::new();
    let mut d = TrafficEdgeDensity { total: 33, ..TrafficEdgeDensity::default() };
    d.grid[1][2] = 4;
    s.edge_densities.borrow_mut().insert(edge_density_key(3, 4, 2, true), d.clone());
    let got = TrafficSimulatorInterface::get_traffic_edge_density(&*s, 3, 4, TrafficSimulator_TravelType(2), true);
    assert_eq!(*got, d);
    let none = TrafficSimulatorInterface::get_traffic_edge_density(&*s, 3, 4, TrafficSimulator_TravelType(2), false);
    assert_eq!(*none, TrafficEdgeDensity::default());
}

/// Returns a snapshot of the traffic stats; later changes to the simulator do not reach it.
#[test]
fn traffic_stats_is_a_snapshot_of_0x350() {
    let s = TrafficSimulator::new();
    {
        let mut t = s.traffic_stats.borrow_mut();
        t.network_rows[6].mean_congestion = 0.25;
        t.bridge_row.worst_cell_x = -3;
        t.station_stats[4].station_count = 9;
        t.transit_strike = 1;
    }
    s.work_stats.borrow_mut().transit_strike = 7;
    let st = TrafficSimulatorInterface::get_traffic_stats(&*s);
    assert_eq!(st.network(6).mean_congestion, 0.25);
    assert_eq!(st.network(13).worst_cell_x, -3);
    assert_eq!(st.station_stats[4].station_count, 9);
    assert_eq!(st.transit_strike, 1, "+0x350, not +0x5c4");
    s.traffic_stats.borrow_mut().transit_strike = 0;
    assert_eq!(st.transit_strike, 1);
}

/// Returns the desired-lot insertion iterator when in state 1, otherwise null.
#[test]
fn desired_lot_insertion_point_is_the_0xb48_iterator() {
    let s = TrafficSimulator::new();
    let (list, _l) = lots(2);
    s.put_sim_cycle_state(1);
    assert!(TrafficSimulatorInterface::get_desired_lot_insertion_point(&*s).is_none(), "no iterator");
    let it = list.get_iterator();
    *s.lot_iterator.borrow_mut() = Some(it.clone());
    let got = TrafficSimulatorInterface::get_desired_lot_insertion_point(&*s).expect("state 1");
    assert!(Rc::ptr_eq(&got, &it));
    s.put_sim_cycle_state(15);
    assert!(TrafficSimulatorInterface::get_desired_lot_insertion_point(&*s).is_none(), "state != 1");
}

/// Walks every lot from the desired-lot iterator: each lot gets `SetFlags(GetFlags() & ~0x80)` and its location recorded. Reaching the end returns true.
#[test]
fn finish_trip_map_walks_the_0xb48_iterator() {
    let s = TrafficSimulator::new();
    *s.trip_length_map.borrow_mut() = Some(::av_lib::sim_grid::SimGrid::<u8>::new() as Rc<dyn SimGridInterface<u8>>);
    let (list, l) = lots(3);
    let it = list.get_iterator();
    *s.lot_iterator.borrow_mut() = Some(it.clone());
    assert!(s.work_on_finish_trip_map(&unlimited_timer()));
    for lot in &l {
        assert_eq!(lot.count("SetFlags"), 1);
        assert_eq!(lot.count("GetZoneType"), 1);
    }
    assert_eq!(it.current.get(), None, "at end()");
    // Again at end(): nothing more.
    assert!(s.work_on_finish_trip_map(&unlimited_timer()));
    assert_eq!(l[0].count("SetFlags"), 1);
}

/// The state-15 seek of `DoPostCityInit`: past the lot; the last lot leaves the iterator at
/// `end()`; a lot not in the list sends it back to `begin()`.
#[test]
fn seek_past_lot_cases() {
    let (list, l) = lots(3);
    let it = list.get_iterator();
    let as_lot = |f: &Rc<FakeLotInterface>| f.clone() as Rc<dyn LotInterface>;
    let ptr = |v: Option<LotNode>| v.map(|n| Rc::as_ptr(&n.0).cast::<()>() as usize);
    let addr = |f: &Rc<FakeLotInterface>| Some(Rc::as_ptr(f).cast::<()>() as usize);
    seek_past_lot(&it, &as_lot(&l[1]));
    assert_eq!(ptr(list.value_at(&it)), addr(&l[2]));
    it.reset();
    seek_past_lot(&it, &as_lot(&l[2]));
    assert_eq!(it.current.get(), None, "the last lot: end()");
    let other = FakeLotInterface::new("other");
    it.reset();
    seek_past_lot(&it, &(other as Rc<dyn LotInterface>));
    assert_eq!(ptr(list.value_at(&it)), addr(&l[0]), "not found: begin()");
}

/// Entering the sim cycle state for the 1 | 15 case: the lot iterator goes back to `begin()`,
/// two fields after it are zeroed, and the state field is set to 1.
#[test]
fn enter_state_15_resets_the_0xb48_iterator() {
    let s = TrafficSimulator::new();
    let (list, _l) = lots(2);
    let it = list.get_iterator();
    while it.next_value().is_some() {}
    *s.lot_iterator.borrow_mut() = Some(it.clone());
    s.put_current_source_x(5);
    s.put_current_source_z(6);
    s.put_sim_cycle_state(14); // K_NEXT_STATE[14] == 15
    s.enter_sim_cycle_state();
    assert_eq!(s.sim_cycle_state(), 15);
    assert_eq!(
        list.value_at(&it).map(|l| Rc::as_ptr(&l.0).cast::<()>() as usize),
        list.items.borrow().first().map(|(_, v)| Rc::as_ptr(&v.0).cast::<()>() as usize)
    );
    assert_eq!((s.current_source_x(), s.current_source_z(), s.need_next_source()), (0, 0, 1));
}

/// Regression test: every lot is refused by `PlaceLot` with status 2.
/// The iterator is the one the real lot manager hands out, the safe lot iterator over its lot list, and Init stores it in the desired-lot slot. Previously that slot was type-erased, and the next-state step of `WorkOnSimCycle` (the 1 | 15 case) downcast it to a different iterator type that the lot manager never returned. The first day simulated after a refused placement therefore panicked.
/// Here the iterator from the real producer goes through both consumers, `EnterSimCycleState` 14 -> 15 (back to `begin()`) and `WorkOnFinishTripMap`, with no lot placed and lots in the list.
#[test]
fn lot_manager_iterator_survives_state_15_and_the_trip_map() {
    let zd = crate::zone_developer::ZoneDeveloper::new();
    let s = TrafficSimulator::new();
    *s.trip_length_map.borrow_mut() = Some(::av_lib::sim_grid::SimGrid::<u8>::new() as Rc<dyn SimGridInterface<u8>>);
    // A refused placement leaves the list empty.
    *s.lot_iterator.borrow_mut() = Some(LotManager::get_safe_lot_iterator(&*zd));
    s.put_sim_cycle_state(14);
    s.enter_sim_cycle_state();
    assert_eq!(s.sim_cycle_state(), 15);
    assert!(s.work_on_finish_trip_map(&unlimited_timer()), "empty list: done");
    // With lots: begin() after state 15, then every lot walked once.
    let l: Vec<_> = (0..3).map(|i| FakeLotInterface::new(&format!("lot{i}"))).collect();
    for f in &l {
        f.ret("GetFlags", 0xffu64);
        zd.lots.push_back_node(framework::libcxx::ByAddress(f.clone() as Rc<dyn LotInterface>));
    }
    s.put_sim_cycle_state(14);
    s.enter_sim_cycle_state();
    let it = s.lot_iterator.borrow().clone().unwrap();
    let first = zd.lots.value_at(&it).map(|n| Rc::as_ptr(&n.0).cast::<()>() as usize);
    assert_eq!(first, Some(Rc::as_ptr(&l[0]).cast::<()>() as usize), "begin()");
    assert!(s.work_on_finish_trip_map(&unlimited_timer()));
    for f in &l {
        assert_eq!(f.count("SetFlags"), 1);
    }
}
