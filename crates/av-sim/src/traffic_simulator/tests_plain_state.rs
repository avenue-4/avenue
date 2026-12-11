//! The plain-data state of the traffic simulator: thread-safety, typed load errors and the save round trip.
use super::tests_read_and_network_info::{Is, write_bytes};
use super::*;
use ::av_lib::load_save_help::ScanningIterator;

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulator's scalar state holds no `Cell`, `RefCell` or COM pointer.
/// Why: the shell keeps all of it behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn traffic_sim_state_is_send_and_sync() {
    assert_send_sync::<TrafficSimState>();
}

/// A simulator whose saved scalars all differ from the constructor's defaults, with the iterator the save needs.
fn filled() -> Rc<TrafficSimulator> {
    let a = TrafficSimulator::new();
    *a.scanning_iterator.borrow_mut() = Some(Box::new(ScanningIterator::default()));
    *a.boundary_iterator.borrow_mut() = Some(Box::new(BoundaryIterator::default()));
    *a.commute_bits_grid.borrow_mut() = vec![vec![1, 2, 3], vec![4, 5, 6]];
    a.put_sim_date_number(12_345);
    a.put_strike_duration(7);
    a.put_road_total(300);
    a.put_road_applied(120);
    a.put_road_funding_factor(0.5);
    a.put_rail_total(90);
    a.put_rail_applied(60);
    a.put_rail_funding_factor(0.25);
    a.put_passenger_count(777);
    a.put_daily_income_passengers(10.5);
    a.put_last_monthly_income(21.0);
    a.put_route_cost_sum(1.5e10);
    a.put_trip_length_sum(33.0);
    a.put_trip_length_count(34);
    a.put_sum_878_f32(35.0);
    a.put_count_87c(36);
    a.put_next_transit_switch_key(9);
    a.put_intersection_min_x(1);
    a.put_intersection_min_z(2);
    a.put_intersection_max_x(3);
    a.put_intersection_max_z(4);
    a.put_current_source_x(5);
    a.put_current_source_z(6);
    a.put_network_count_0(11);
    a.put_network_count_12(22);
    a.put_trip_book([1, 2, 3, 4, 5, 6, 7, 8, 9]);
    a.put_trip_counter(5, 55);
    a.put_trip_counter(23, 77);
    a
}

/// Behaviour: a record of a version below 19 is refused with the version it carries, after only the version is read.
/// Why: the original returns false for anything older than version 19.
#[test]
fn old_versions_are_a_typed_error() {
    let is = Is::new(vec![18, 0, 1, 2, 3, 4]);
    assert_eq!(
        TrafficSimulator::new().read_checked(&*is),
        Err(LoadError::UnsupportedVersion { expected: 0x2a, got: 18 })
    );
    assert_eq!(is.pos.get(), 2);
}

/// Behaviour: a commute grid size above the accepted limit is refused with the count and the limit, and nothing is allocated.
/// Why: the size comes from the file and must not size an allocation.
#[test]
fn oversized_commute_grid_is_a_typed_error() {
    let mut rec = write_bytes(&filled());
    // The commute grid is saved as its row count, its column count, then the cells: 2 rows of 3 columns.
    let key: Vec<u8> = [2u32.to_le_bytes(), 3u32.to_le_bytes()].concat();
    let at = rec.windows(8).position(|w| w == key.as_slice()).expect("the commute grid size is in the record");
    rec[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let b = TrafficSimulator::new();
    assert_eq!(
        b.read_checked(&*Is::new(rec)),
        Err(LoadError::CountExceedsLimit { count: u32::MAX, max: MAX_VECTOR_COUNT })
    );
    assert!(b.commute_bits_grid.borrow().is_empty());
}

/// Behaviour: a record cut short anywhere is an error, never a panic.
/// Why: a damaged save must fail the load cleanly.
#[test]
fn truncated_record_is_an_error_at_every_length() {
    let full = write_bytes(&filled());
    for len in (0..full.len()).step_by(7).chain([full.len() - 1]) {
        let b = TrafficSimulator::new();
        assert!(b.read_checked(&*Is::new(full[..len].to_vec())).is_err(), "cut at {len} of {} loaded", full.len());
    }
}

/// Behaviour: save, load, save gives the same bytes, and every scalar accessor of the loaded simulator matches the original.
/// Why: the save format is the original's and the state must come back whole.
#[test]
fn save_load_save_is_byte_identical_with_accessor_parity() {
    let a = filled();
    let bytes = write_bytes(&a);
    let b = TrafficSimulator::new();
    assert_eq!(b.read_checked(&*Is::new(bytes.clone())), Ok(()));
    assert_eq!(write_bytes(&b), bytes);
    assert_eq!(b.sim_date_number(), a.sim_date_number());
    assert_eq!(b.strike_duration(), a.strike_duration());
    assert_eq!((b.road_total(), b.road_applied()), (a.road_total(), a.road_applied()));
    assert_eq!(b.road_funding_factor(), a.road_funding_factor());
    assert_eq!((b.rail_total(), b.rail_applied()), (a.rail_total(), a.rail_applied()));
    assert_eq!(b.rail_funding_factor(), a.rail_funding_factor());
    assert_eq!(b.passenger_count(), a.passenger_count());
    assert_eq!(b.daily_income_passengers(), a.daily_income_passengers());
    assert_eq!(b.last_monthly_income(), a.last_monthly_income());
    assert_eq!(b.route_cost_sum(), a.route_cost_sum());
    assert_eq!(b.trip_length_sum(), a.trip_length_sum());
    assert_eq!(b.trip_length_count(), a.trip_length_count());
    assert_eq!(b.sum_878_f32(), a.sum_878_f32());
    assert_eq!(b.count_87c(), a.count_87c());
    assert_eq!(b.next_transit_switch_key(), a.next_transit_switch_key());
    assert_eq!(
        (b.intersection_min_x(), b.intersection_min_z(), b.intersection_max_x(), b.intersection_max_z()),
        (1, 2, 3, 4)
    );
    assert_eq!((b.current_source_x(), b.current_source_z()), (5, 6));
    assert_eq!((b.network_count_0(), b.network_count_12()), (11, 22));
    assert_eq!(b.trip_book(), a.trip_book());
    assert_eq!((b.trip_counter(5), b.trip_counter(23)), (55, 77));
    assert_eq!(*b.commute_bits_grid.borrow(), *a.commute_bits_grid.borrow());
}
