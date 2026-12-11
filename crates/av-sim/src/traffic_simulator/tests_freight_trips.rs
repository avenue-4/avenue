//! Freight trips after their search: what `CompleteTripSourceCalculations` books for a freight trip
//! that found a route or failed (no edge connection), and the freight trip length statistic
//! `WorkOnFinalCalculations` derives from it. Expected values read off the original's functions.
use super::*;
use av_testkit::api::{FakeNeighborsSimulatorInterface, FakeSimulatorInterface, FakeTrafficSource};

type TripList = Rc<RefCell<Vec<Rc<TripData>>>>;

/// A traffic source on the West neighbor column (off the map) holding `0`.
struct Source(TripList);
impl Object for Source {}
impl FakeTrafficSource for Source {
    fn get_trip_data_list(&self) -> TripList {
        self.0.clone()
    }
    fn get_source_cells(&self) -> GridRect<i32> {
        GridRect { x1: -1, y1: 3, x2: -1, y2: 3 }
    }
}

/// A neighbors simulator with no connection anywhere.
struct NoConnections;
impl Object for NoConnections {}
impl FakeNeighborsSimulatorInterface for NoConnections {
    fn find_connection(
        &self,
        _: NeighborsSimulator_ConnectionType,
        _: i32,
        _: i32,
    ) -> Option<Rc<dyn NeighborConnectionInterface>> {
        None
    }
}

struct Day;
impl Object for Day {}
impl FakeSimulatorInterface for Day {
    fn get_sim_date_number(&self) -> i32 {
        100
    }
}

/// A freight trip of `count` in `state` (3 found, 5 failed) with `flags` and trip length `len`.
fn freight(count: u32, state: u8, flags: u8, len: f32) -> TripData {
    TripData { value_30: count, byte_34: 3, byte_36: flags, byte_37: state, float_3c: len, ..TripData::default() }
}

/// Books `trips` for one source with a max trip length of 120, then runs the final calculations;
/// returns the simulator and the trips as left.
fn book(trips: Vec<TripData>) -> (Rc<TrafficSimulator>, Vec<Rc<TripData>>) {
    ctx().set_neighbors_sim(Some(Rc::new(NoConnections) as Rc<dyn NeighborsSimulatorInterface>));
    ctx().set_simulator(Some(Rc::new(Day) as Rc<dyn SimulatorInterface>));
    let ts = TrafficSimulator::new();
    ts.put_trip_scale(120.0);
    let list: TripList = Rc::new(RefCell::new(trips.into_iter().map(Rc::new).collect()));
    ts.complete_trip_source_calculations(&Source(list.clone()));
    ts.work_on_final_calculations(&unlimited_timer());
    ctx().set_neighbors_sim(None);
    ctx().set_simulator(None);
    let left = list.borrow().clone();
    (ts, left)
}

/// Behaviour: a failed freight trip of 2 books 2 * 120 (the max trip length) into the freight sum
/// and 2 into its count, so the freight trip length is 255 (the longest); its done bit (8) is
/// cleared.
/// Why: `CompleteTripSourceCalculations` adds count * max trip length for a state-5 trip of type 3,
/// and `WorkOnFinalCalculations` stores sum / count / max length * 255 truncated to a byte.
#[test]
fn a_failed_freight_trip_counts_as_the_longest() {
    let (ts, left) = book(vec![freight(2, 5, 8, 0.0)]);
    assert_eq!((ts.sum_878_f32(), ts.count_87c()), (240.0, 2));
    assert_eq!(ts.traffic_stats.borrow().freight_trip_length, 255);
    assert_eq!(left[0].byte_36, 0);
}

/// Behaviour: a found freight trip of 2 with length 30 books 60 and 2: freight trip length
/// 30 / 120 * 255 = 63.75, stored as 63; its done bit (8) is set. With a failed one of 2 the
/// average is 300 / 4 = 75: 159.
/// Why: `CompleteTripSourceCalculations` adds count * trip length for a state-3 trip of type 3.
#[test]
fn a_found_freight_trip_counts_its_length() {
    let (ts, left) = book(vec![freight(2, 3, 0, 30.0)]);
    assert_eq!((ts.sum_878_f32(), ts.count_87c()), (60.0, 2));
    assert_eq!(ts.traffic_stats.borrow().freight_trip_length, 63);
    assert_eq!(left[0].byte_36, 8);
    let (ts, _) = book(vec![freight(2, 3, 0, 30.0), freight(2, 5, 0, 0.0)]);
    assert_eq!(ts.traffic_stats.borrow().freight_trip_length, 159);
}

/// Behaviour: a found freight trip flagged 2 books nothing (length statistic 0), but a failed one
/// flagged 2 still books the max trip length.
/// Why: `CompleteTripSourceCalculations` skips the per-type totals of a found trip with flag bit 1,
/// while its failed-trip branch adds the freight sum without looking at that bit.
#[test]
fn flag_2_hides_only_found_freight_trips() {
    let (ts, _) = book(vec![freight(2, 3, 2, 30.0)]);
    assert_eq!((ts.count_87c(), ts.traffic_stats.borrow().freight_trip_length), (0, 0));
    let (ts, _) = book(vec![freight(2, 5, 2, 0.0)]);
    assert_eq!((ts.count_87c(), ts.traffic_stats.borrow().freight_trip_length), (2, 255));
}

/// Behaviour: a freight trip still waiting (state 1) books nothing and loses its done bit.
/// Why: `CompleteTripSourceCalculations` only books states 3 and 5.
#[test]
fn a_waiting_freight_trip_books_nothing() {
    let (ts, left) = book(vec![freight(2, 1, 8, 30.0)]);
    assert_eq!((ts.count_87c(), left[0].byte_36), (0, 0));
    assert_eq!(ts.traffic_stats.borrow().freight_trip_length, 0);
}
