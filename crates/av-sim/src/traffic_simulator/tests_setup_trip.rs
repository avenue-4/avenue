//! `SetupTrip`: how one trip record of a lot sets up the outward path finder before its search
//! (`TrafficSimulator::SetupTrip`). Every expected value is read off the original's function.
use super::*;
use crate::path_finder::PathFinder;
use av_testkit::api::FakeTrafficSource;

/// A traffic source whose cells are (3,4)-(5,6).
struct Source;
impl Object for Source {}
impl FakeTrafficSource for Source {
    fn get_source_cells(&self) -> GridRect<i32> {
        GridRect { x1: 3, y1: 4, x2: 5, y2: 6 }
    }
}

/// A traffic simulator whose standard trip has an outward and a return path finder and the source
/// above, a work time of 7 ms, a trip scale of 120 and one start cost table per wealth.
struct Rig {
    ts: Rc<TrafficSimulator>,
    out: Rc<PathFinder>,
    back: Rc<PathFinder>,
}

const LOW: [f32; 9] = [1.0; 9];
const MEDIUM: [f32; 9] = [2.0; 9];
const HIGH: [f32; 9] = [3.0; 9];

fn rig() -> Rig {
    let ts = TrafficSimulator::new();
    let out = PathFinder::new();
    let back = PathFinder::new();
    {
        let mut p = ts.standard_trip_params.borrow_mut();
        let a: Rc<dyn PathFinderInterface> = out.clone();
        let b: Rc<dyn PathFinderInterface> = back.clone();
        p.path_finder_a = Some(Rc::downgrade(&a));
        p.path_finder_b = Some(Rc::downgrade(&b));
        p.traffic_source = Some(Rc::new(Source));
    }
    ts.put_max_work_time_ms(7);
    ts.put_trip_scale(120.0);
    *ts.initial_costs_f04.borrow_mut() = LOW;
    *ts.initial_costs_f28.borrow_mut() = MEDIUM;
    *ts.initial_costs_ee0.borrow_mut() = HIGH;
    // Leftovers of an earlier trip that the setup must clear.
    {
        let mut s = out.s.borrow_mut();
        s.flags = 0xff;
        s.travel_types = 0xffff;
        s.travel_types_2 = 0xffff;
        s.destination_flags = 0x40;
        s.starting_costs = Some([9.0; 9]);
    }
    Rig { ts, out, back }
}

/// A trip of `count` for purpose `kind`, wealth `wealth`, with `flags` and `route` bytes.
fn trip(count: u32, kind: u8, wealth: u8, flags: u8, route: u8) -> TripData {
    TripData { value_30: count, byte_34: kind, byte_35: wealth, byte_36: flags, byte_37: route, ..TripData::default() }
}

/// Behaviour: a commute (purpose 1, wealth 2) searches standard destinations of bit 1 from the
/// source cells with density 9, max length 120, work time 7 on both path finders, travel types
/// 0x1cf (walk and car allowed to start: 3), the high-wealth start costs, and no trip settings. It
/// is a round trip and not freight.
/// Why: `TrafficSimulator::SetupTrip` sets filter 0 and destination flag 1 << purpose, clears the
/// flags and travel types, sets 463 in the first mask and 3 in both, and picks the start costs by
/// wealth (0, 1, 2).
#[test]
fn a_commute_searches_its_purpose_with_the_wealth_start_costs() {
    let r = rig();
    r.ts.setup_trip(&trip(9, 1, 2, 0, 0));
    let s = r.out.s.borrow();
    assert_eq!(s.traffic_density, 9);
    assert_eq!((s.trip_destination_filter.0, s.destination_flags), (0, 2));
    assert_eq!(s.start_rect, GridRect { x1: 3, y1: 4, x2: 5, y2: 6 });
    assert_eq!((s.flags, s.travel_types, s.travel_types_2), (0, 0x1cf, 3));
    assert_eq!((s.starting_costs, s.max_trip_length, s.max_work_time), (Some(HIGH), 120.0, 7));
    assert_eq!(r.back.s.borrow().max_work_time, 7);
    assert_eq!((r.ts.freight_trip(), r.ts.round_trip()), (0, 1));
    drop(s);
    for (wealth, costs) in [(0, Some(LOW)), (1, Some(MEDIUM)), (3, None)] {
        r.ts.setup_trip(&trip(9, 1, wealth, 0, 0));
        assert_eq!(r.out.s.borrow().starting_costs, costs, "wealth {wealth}");
    }
}

/// Behaviour: a trip flagged 2 for purpose 0 accepts all three job kinds (flags 7); for another
/// purpose the flag changes nothing. The split-trip switch adds trip setting 4.
/// Why: `TrafficSimulator::SetupTrip` uses destination flag 7 only for flag bit 1 with purpose
/// 0, and sets trip setting 4 when the standard trip's split byte is set.
#[test]
fn a_flagged_job_trip_accepts_every_job_kind() {
    let r = rig();
    r.ts.setup_trip(&trip(1, 0, 0, 2, 0));
    assert_eq!(r.out.s.borrow().destination_flags, 7);
    r.ts.setup_trip(&trip(1, 0, 0, 0, 0));
    assert_eq!(r.out.s.borrow().destination_flags, 1);
    r.ts.setup_trip(&trip(1, 2, 0, 2, 0));
    assert_eq!(r.out.s.borrow().destination_flags, 4);
    r.ts.put_trip_split_flag(1);
    r.ts.setup_trip(&trip(1, 2, 0, 0, 0));
    assert_eq!(r.out.s.borrow().flags, 4);
}

/// Behaviour: a trip flagged 4 starts only on the travel type of its wealth byte (here 2), with no
/// start costs.
/// Why: `TrafficSimulator::SetupTrip` returns right after adding 1 << byte 0x35 to both masks
/// when flag bit 2 is set, before the start costs.
#[test]
fn a_mode_trip_starts_on_its_own_travel_type() {
    let r = rig();
    r.ts.setup_trip(&trip(1, 1, 2, 4, 0));
    let s = r.out.s.borrow();
    assert_eq!((s.travel_types, s.travel_types_2, s.starting_costs), (0x1cf, 4, None));
}

/// Behaviour: a freight trip (purpose 3) searches destination bit 3 with trip setting 1 (no length
/// limit) on the freight types 0x30 in both masks, with the simulator's default start costs; it is
/// freight and not a round trip.
/// Why: `TrafficSimulator::SetupTrip` takes the purpose-3 branch: freight flag 1, SetFlag(1),
/// SetTravelTypeFlag(48, true), round-trip flag 0.
#[test]
fn a_freight_trip_has_no_length_limit_and_freight_types() {
    let r = rig();
    r.ts.put_round_trip(1);
    r.ts.setup_trip(&trip(5, 3, 0, 0, 0));
    let s = r.out.s.borrow();
    assert_eq!((s.trip_destination_filter.0, s.destination_flags), (0, 8));
    assert_eq!((s.flags, s.travel_types, s.travel_types_2, s.starting_costs), (1, 0x30, 0x30, None));
    assert_eq!((r.ts.freight_trip(), r.ts.round_trip()), (1, 0));
}

/// Behaviour: a purpose above 3 sets the common fields only: no travel types, and the freight and
/// round-trip flags keep their values.
/// Why: `TrafficSimulator::SetupTrip` has no branch for purposes past 3.
#[test]
fn a_purpose_past_freight_sets_no_travel_types() {
    let r = rig();
    r.ts.put_freight_trip(5);
    r.ts.put_round_trip(6);
    r.ts.setup_trip(&trip(5, 4, 0, 0, 0));
    let s = r.out.s.borrow();
    assert_eq!((s.flags, s.travel_types, s.travel_types_2), (0, 0, 0));
    assert_eq!((r.ts.freight_trip(), r.ts.round_trip()), (5, 6));
}

/// Behaviour: a routed trip (byte 0x37 = 1) to a cell outside the city searches the end rect of
/// that one cell, and keeps the destination flags it had.
/// Why: `TrafficSimulator::SetupTrip` sets filter 3 and the end rect (the lot's bounding rect only
/// inside the city), and clears the destination flags only in the standard branch.
#[test]
fn a_routed_trip_searches_its_end_cell() {
    let r = rig();
    let mut t = trip(2, 1, 0, 0, 1);
    (t.short_38, t.short_3a) = (-1, 9);
    r.ts.setup_trip(&t);
    let s = r.out.s.borrow();
    assert_eq!(s.trip_destination_filter.0, 3);
    assert_eq!(s.end_rect, GridRect { x1: -1, y1: 9, x2: -1, y2: 9 });
    assert_eq!(s.destination_flags, 0x40);
}
