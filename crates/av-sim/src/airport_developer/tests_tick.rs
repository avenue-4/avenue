//! The airport's monthly trip distribution, its advisor messages and its counters.
use super::tests_support::*;
use super::*;
use av_testkit::Msg;
use av_testkit::api::{FakeCityInterface, FakeTrafficSimulatorInterface};
use std::cell::Cell;

const RULES: [Rule; 3] = [(100, 100), (250, 300), (400, 1000)];
const TICK_RULES: [Rule; 2] = [(10, 100), (10, 300)];

fn traffic(a: &[u32], b: &[u32], lots: &[(&Rc<dyn LotInterface>, &[u32])]) -> Traffic {
    let t = Traffic { count_a: a.to_vec(), count_b: b.to_vec(), ..Traffic::default() };
    for (lot, ids) in lots {
        t.subnets.borrow_mut().push((Rc::as_ptr(lot).cast::<()>(), ids.to_vec()));
    }
    t
}

/// Traffic simulator that counts every question asked of it.
#[derive(Default)]
struct CountingTraffic {
    asked: Cell<u32>,
}
impl Object for CountingTraffic {}
impl FakeTrafficSimulatorInterface for CountingTraffic {
    fn get_occupant_count_for_all_subnetworks(&self, _value: u32, _out: &mut Vec<u32>) {
        self.asked.set(self.asked.get() + 1);
    }
    fn get_subnetworks_for_lot(&self, _lot: Option<&Rc<dyn LotInterface>>, _out: &mut Vec<u32>) -> bool {
        self.asked.set(self.asked.get() + 1);
        true
    }
}

/// City handing out the counting traffic simulator.
struct CountingCity {
    traffic: Rc<CountingTraffic>,
}
impl Object for CountingCity {}
impl FakeCityInterface for CountingCity {
    fn get_traffic_simulator(&self) -> Option<Rc<dyn TrafficSimulatorInterface>> {
        self.traffic.asked.set(self.traffic.asked.get() + 1);
        Some(self.traffic.clone())
    }
}

/// Behaviour: with no airports the monthly tick does nothing, not even asking the traffic simulator. Why: the original returns at once when the lot list is empty (the city is not even touched).
#[test]
fn tick_without_lots_does_nothing() {
    let dev = AirportDeveloper::new();
    let traffic = Rc::new(CountingTraffic::default());
    *dev.base.city.borrow_mut() = Some(Rc::new(CountingCity { traffic: traffic.clone() }));
    dev.do_monthly_tick();
    assert_eq!(traffic.asked.get(), 0);
}

/// Behaviour: a single airport on a subnetwork gets the whole traffic of that subnetwork (both counts added). Why: the lot's share is its capacity over the subnetwork's capacity times the total.
#[test]
fn tick_gives_a_lone_airport_all_the_traffic() {
    let r = rig(1, &TICK_RULES, 100, 100);
    let (pl, lot) = add_lot(&r, 0, 0);
    set_traffic(&r, traffic(&[40], &[20], &[(&lot, &[0])]));
    r.dev.do_monthly_tick();
    assert_eq!(pl.borrow().trips, 60);
}

/// Behaviour: airports on the same subnetwork split its traffic in proportion to their capacity. Why: each lot receives its stage capacity divided by the sum of the capacities, times the traffic.
#[test]
fn tick_splits_traffic_by_capacity() {
    let r = rig(1, &TICK_RULES, 100, 100);
    let (small, lot_a) = add_lot(&r, 0, 0);
    let (big, lot_b) = add_lot(&r, 1, 0);
    set_traffic(&r, traffic(&[50], &[10], &[(&lot_a, &[0]), (&lot_b, &[0])]));
    r.dev.do_monthly_tick();
    assert_eq!(small.borrow().trips, 15);
    assert_eq!(big.borrow().trips, 45);
}

/// Behaviour: the previous month's trips are discarded, also for airports that serve no subnetwork. Why: the tick sets every port lot's trips to zero before distributing.
#[test]
fn tick_resets_old_trips() {
    let r = rig(1, &TICK_RULES, 100, 100);
    let (served, lot) = add_lot(&r, 0, 999);
    let (idle, _) = add_lot(&r, 0, 999);
    set_traffic(&r, traffic(&[10], &[5], &[(&lot, &[0])]));
    r.dev.do_monthly_tick();
    assert_eq!(served.borrow().trips, 15, "replaced, not accumulated");
    assert_eq!(idle.borrow().trips, 0);
}

/// Behaviour: an airport serving several subnetworks adds up the share of each. Why: the lot sits in the list of every subnetwork it serves and each pass adds to its trips.
#[test]
fn tick_adds_the_share_of_every_subnetwork() {
    let r = rig(1, &TICK_RULES, 100, 100);
    let (pl, lot) = add_lot(&r, 0, 0);
    set_traffic(&r, traffic(&[30, 50], &[10, 10], &[(&lot, &[0, 1])]));
    r.dev.do_monthly_tick();
    assert_eq!(pl.borrow().trips, 40 + 60);
}

/// Behaviour: a subnetwork without airports is skipped and its traffic is lost. Why: only non-empty lot lists are processed.
#[test]
fn tick_skips_subnetworks_without_airports() {
    let r = rig(1, &TICK_RULES, 100, 100);
    let (pl, lot) = add_lot(&r, 0, 0);
    set_traffic(&r, traffic(&[99, 8, 99], &[1, 2, 1], &[(&lot, &[1])]));
    r.dev.do_monthly_tick();
    assert_eq!(pl.borrow().trips, 10);
}

/// Behaviour: under-funding scales the capacities down before the share is taken, so the traffic is still shared out in full. Why: capacity and share both use the funding ratio and the share is its fraction of the scaled sum.
#[test]
fn tick_shares_traffic_in_full_when_under_funded() {
    let r = rig(1, &TICK_RULES, 50, 100);
    let (small, lot_a) = add_lot(&r, 0, 0);
    let (big, lot_b) = add_lot(&r, 1, 0);
    set_traffic(&r, traffic(&[50], &[10], &[(&lot_a, &[0]), (&lot_b, &[0])]));
    r.dev.do_monthly_tick();
    assert_eq!(small.borrow().trips, 15);
    assert_eq!(big.borrow().trips, 45);
}

/// Behaviour: with no funding at all the airports receive no trips. Why: the scaled capacity is zero, the share is zero over zero (not a number) and the integer conversion gives zero.
#[test]
fn tick_with_no_funding_gives_no_trips() {
    let r = rig(1, &TICK_RULES, 0, 100);
    let (pl, lot) = add_lot(&r, 0, 55);
    set_traffic(&r, traffic(&[40], &[20], &[(&lot, &[0])]));
    r.dev.do_monthly_tick();
    assert_eq!(pl.borrow().trips, 0);
}

/// Behaviour: with no budget line the ratio is one. Why: the funding ratio is 1.0 when full expenses are not above zero.
#[test]
fn tick_without_a_budget_uses_full_capacity() {
    let r = rig(1, &TICK_RULES, 0, 0);
    let (pl, lot) = add_lot(&r, 1, 0);
    set_traffic(&r, traffic(&[7], &[3], &[(&lot, &[0])]));
    r.dev.do_monthly_tick();
    assert_eq!(pl.borrow().trips, 10);
}

/// Behaviour: the airports' own trips feed the usage report afterwards. Why: the usage values read the trips field the tick filled in.
#[test]
fn trips_after_the_tick_are_reported_as_usage() {
    let r = rig(1, &TICK_RULES, 100, 100);
    let (_, lot) = add_lot(&r, 0, 0);
    set_traffic(&r, traffic(&[400], &[200], &[(&lot, &[0])]));
    r.dev.do_monthly_tick();
    let (mut trips, mut capacity) = (0u32, 0u32);
    assert!(r.dev.get_airport_usage_values(Some(&lot), &mut trips, &mut capacity));
    assert_eq!((trips, capacity), (100, 100), "600 trips clamp to the capacity of 100");
}

/// Behaviour: the airport count of size 0 is the number of airports. Why: the original returns the list length for size 0.
#[test]
fn airport_count_of_size_zero_is_the_list_length() {
    let r = rig(1, &RULES, 0, 0);
    assert_eq!(r.dev.get_num_airports(ePortSize(0)), 0);
    add_lot(&r, 0, 0);
    add_lot(&r, 2, 0);
    assert_eq!(r.dev.get_num_airports(ePortSize(0)), 2);
}

/// Behaviour: the count by size counts only airports of that size class. Why: the original asks the base for the lots whose type size bit is set, over all five stages.
#[test]
fn airport_count_by_size() {
    let small = config(1, 0, &RULES);
    let medium = config(2, 1, &RULES);
    let dev = AirportDeveloper::new();
    dev.base.configs.borrow_mut().push(small.clone());
    dev.base.configs.borrow_mut().push(medium.clone());
    add_lot_of(&dev.base, &small, 0, 0);
    add_lot_of(&dev.base, &medium, 0, 0);
    add_lot_of(&dev.base, &medium, 2, 0);
    assert_eq!(dev.get_num_airports(ePortSize(1)), 1);
    assert_eq!(dev.get_num_airports(ePortSize(2)), 2);
    assert_eq!(dev.get_num_airports(ePortSize(3)), 0);
}

/// Behaviour: the airport trip total adds the trips of every airport. Why: the original sums the trips of each port lot.
#[test]
fn airport_trip_total_is_the_sum() {
    let r = rig(1, &RULES, 0, 0);
    assert_eq!(r.dev.get_num_airport_trips(), 0);
    add_lot(&r, 0, 10);
    add_lot(&r, 1, 25);
    add_lot(&r, 2, 7);
    assert_eq!(r.dev.get_num_airport_trips(), 42);
}

/// Behaviour: the trips of a port come from its own trips field. Why: the original returns the lot's trips field as an unsigned number.
#[test]
fn trips_for_port_reads_the_trips_field() {
    let r = rig(1, &RULES, 0, 0);
    let (pl, _) = add_lot(&r, 0, 123);
    assert_eq!(r.dev.get_trips_for_port(&pl.borrow()), 123);
}

/// Behaviour: each size class sends its own advisor event, the first at stage 0 and the other one later. Why: the original picks one of six events by size class (1 small, 2 medium, 3 large) and by whether the stage is 0.
#[test]
fn advisor_event_by_size_and_stage() {
    let table: [(u32, i32, i32); 3] =
        [(1, -365343884, -885266411), (2, -348396523, 725345354), (3, 1799087832, 188475418)];
    for (size, first, next) in table {
        let r = rig(size, &RULES, 0, 0);
        let (pl, _) = add_lot(&r, 0, 0);
        r.dev.send_advisor_upgrade_message(&pl);
        pl.borrow_mut().stage = 1;
        r.dev.send_advisor_upgrade_message(&pl);
        pl.borrow_mut().stage = 2;
        r.dev.send_advisor_upgrade_message(&pl);
        assert_eq!(events(&r), vec![first, next, next], "size class {size}");
    }
}

/// Behaviour: a lot of an unknown size class sends event 0. Why: the original's default branch uses the value 0 and still sends it.
#[test]
fn advisor_event_for_an_unknown_size_is_zero() {
    let r = rig(4, &RULES, 0, 0);
    let (pl, _) = add_lot(&r, 0, 0);
    r.dev.send_advisor_upgrade_message(&pl);
    assert_eq!(events(&r), vec![0]);
}

/// Behaviour: the six upgrade messages are handled by the airport and answer true. Why: the original answers each of them by growing the ports to the next stage and returning true (with no airports nothing grows).
#[test]
fn the_six_upgrade_messages_are_handled() {
    let r = rig(1, &RULES, 0, 0);
    for id in [-365343884i32, -885266411, -348396523, 725345354, 1799087832, 188475418] {
        let m = Msg::new().message(id.cast_unsigned());
        assert!(r.dev.do_message(&m), "message {id}");
    }
}

/// Behaviour: the airport developer reports its own simulator type and class ID. Why: the original returns the fixed values for both.
#[test]
fn identifiers() {
    let dev = AirportDeveloper::new();
    assert_eq!(AirportDeveloperInterface::get_simulator_type(&*dev), -365341244);
    assert_eq!(Serializable::get_gzclsid(&*dev).cast_signed(), -1440724575);
    assert_eq!(AIRPORT_DEPARTMENT_ID, 0x6a4119f0);
}
