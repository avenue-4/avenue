//! The base port developer's bookkeeping: budget, efficiency, counts by size and stage, lookups and
//! the growth trigger. The airport developer serves as the host.
use super::*;
use crate::airport_developer::AirportDeveloper;
use crate::airport_developer::tests_support::{Rule, add_lot, add_lot_of, config, rig};
use av_testkit::api::FakeLotInterface;

const RULES: [Rule; 3] = [(100, 100), (250, 300), (400, 1000)];

struct Spot(i32, i32);
impl Object for Spot {}
impl FakeLotInterface for Spot {
    fn get_location(&self, x: &mut i32, z: &mut i32) {
        *x = self.0;
        *z = self.1;
    }
}

struct Trips(u32);
impl PortDeveloperVirtuals for Trips {
    fn get_trips_for_port(&self, _lot: &PortLot) -> u32 {
        self.0
    }
}

struct Fixed(u32);
impl Object for Fixed {}
impl FakeLotInterface for Fixed {
    fn get_state(&self) -> Lot_HabitationState {
        Lot_HabitationState(self.0)
    }
}

fn triggered(stage: u32, trips: u32, state: u32) -> bool {
    let r = rig(1, &RULES, 0, 0);
    let (pl, _) = add_lot(&r, stage, 0);
    let lot: Rc<dyn LotInterface> = Rc::new(Fixed(state));
    *pl.borrow().lot.borrow_mut() = Some(lot);
    pl.borrow().is_growth_triggered(&Trips(trips))
}

/// Behaviour: the required budget is the sum of every lot's cost at its own stage. Why: the original adds the cost of the rule at each lot's stage.
#[test]
fn required_budget_sums_the_stage_costs() {
    let r = rig(1, &RULES, 0, 0);
    assert_eq!(r.dev.base.get_required_budget(), 0);
    add_lot(&r, 0, 0);
    add_lot(&r, 2, 0);
    add_lot(&r, 2, 0);
    assert_eq!(r.dev.base.get_required_budget(), 100 + 400 + 400);
}

/// Behaviour: the average efficiency is the mean of the lots' efficiencies. Why: the original sums the efficiency of each lot and divides by the lot count.
#[test]
fn average_efficiency_is_the_mean() {
    let r = rig(1, &RULES, 0, 0);
    for scale in [0.25f32, 0.75, 0.5] {
        let (pl, _) = add_lot(&r, 0, 0);
        pl.borrow_mut().scale = scale;
    }
    assert_eq!(r.dev.base.get_avg_efficiency(), 0.5);
}

/// Behaviour: a new lot starts at full efficiency. Why: the original constructs every port lot with an efficiency of 1.0.
#[test]
fn new_lots_are_fully_efficient() {
    let r = rig(1, &RULES, 0, 0);
    add_lot(&r, 0, 0);
    add_lot(&r, 1, 0);
    assert_eq!(r.dev.base.get_avg_efficiency(), 1.0);
}

/// Behaviour: ports are counted when their size bit is in the size mask, adding the stage bit of the stage mask. Why: the original tests the mask bit of the type's size, then adds bit `stage` of the stage mask.
#[test]
fn port_count_by_size_and_stage_masks() {
    let small = config(1, 0, &RULES);
    let big = config(2, 1, &RULES);
    let dev = AirportDeveloper::new();
    dev.base.configs.borrow_mut().push(small.clone());
    dev.base.configs.borrow_mut().push(big.clone());
    add_lot_of(&dev.base, &small, 0, 0);
    add_lot_of(&dev.base, &big, 1, 0);
    add_lot_of(&dev.base, &big, 2, 0);
    let b = &dev.base;
    assert_eq!(b.get_num_ports(0b110, 0b11111), 3);
    assert_eq!(b.get_num_ports(0b100, 0b11111), 2);
    assert_eq!(b.get_num_ports(0b010, 0b11111), 1);
    assert_eq!(b.get_num_ports(0b100, 0b00010), 1, "only the stage 1 lot");
    assert_eq!(b.get_num_ports(0b100, 0b00100), 1, "only the stage 2 lot");
    assert_eq!(b.get_num_ports(0b100, 0), 0);
    assert_eq!(b.get_num_ports(0, 0b11111), 0);
    assert_eq!(b.get_num_ports(0b001, 0b11111), 0, "no type has size 0");
}

/// Behaviour: the count by one size takes the mask of that single size and all five stages. Why: the original calls the count with `1 << size` and the stage mask 31.
#[test]
fn port_count_of_one_size_uses_all_stages() {
    let r = rig(2, &RULES, 0, 0);
    add_lot(&r, 0, 0);
    add_lot(&r, 2, 0);
    assert_eq!(r.dev.base.get_num_ports_by_size(&*r.dev, 2), 2);
    assert_eq!(r.dev.base.get_num_ports_by_size(&*r.dev, 1), 0);
}

/// Behaviour: with no ports the least efficient port query reports false and leaves the outputs alone. Why: the original returns false before touching them when the list is empty.
#[test]
fn least_efficient_port_of_an_empty_city() {
    let r = rig(1, &RULES, 0, 0);
    let mut eff = Percentage(7.0);
    let mut cell = GridPoint { x: -1, y: -2 };
    assert!(!r.dev.base.get_least_efficient_port(&mut eff, &mut cell));
    assert_eq!((eff.0, cell.x, cell.y), (7.0, -1, -2));
}

/// Behaviour: with one port the query gives its efficiency and the location of its lot. Why: the original reads the lone lot's efficiency and asks its lot for the location.
#[test]
fn least_efficient_port_of_one_port() {
    let r = rig(1, &RULES, 0, 0);
    let (pl, _) = add_lot(&r, 0, 0);
    pl.borrow_mut().scale = 0.4;
    *pl.borrow().lot.borrow_mut() = Some(Rc::new(Spot(12, 34)));
    let mut eff = Percentage(0.0);
    let mut cell = GridPoint { x: 0, y: 0 };
    assert!(r.dev.base.get_least_efficient_port(&mut eff, &mut cell));
    assert_eq!(eff.0, 0.4);
    assert_eq!((cell.x, cell.y), (12, 34));
}

/// Behaviour: the lot list is appended to the caller's list in port order. Why: the original pushes each port's lot after whatever the list already holds.
#[test]
fn all_port_lots_are_appended_in_order() {
    let r = rig(1, &RULES, 0, 0);
    let (_, a) = add_lot(&r, 0, 0);
    let (_, b) = add_lot(&r, 1, 0);
    let first: Rc<dyn LotInterface> = Rc::new(Spot(0, 0));
    let mut out = vec![first.clone()];
    r.dev.base.get_all_port_lots(&mut out);
    assert_eq!(out.len(), 3);
    let same = |x: &Rc<dyn LotInterface>, y: &Rc<dyn LotInterface>| std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(y));
    assert!(same(&out[0], &first) && same(&out[1], &a) && same(&out[2], &b));
}

/// Behaviour: a port lot is found by its lot, and an unrelated lot finds nothing. Why: the original compares the lot pointers of the list's port lots.
#[test]
fn port_lot_lookup_by_lot() {
    let r = rig(1, &RULES, 0, 0);
    let (_, a) = add_lot(&r, 0, 0);
    let (pb, b) = add_lot(&r, 1, 0);
    let found = r.dev.base.port_lot(Some(&b)).unwrap();
    assert!(Rc::ptr_eq(&found, &pb));
    assert!(r.dev.base.port_lot(Some(&a)).is_some());
    let other: Rc<dyn LotInterface> = Rc::new(Spot(0, 0));
    assert!(r.dev.base.port_lot(Some(&other)).is_none());
}

/// Behaviour: a port grows when its traffic reaches 96 percent of the stage's trip capacity. Why: the original compares the trips with the capacity times 0.96 (greater or equal).
#[test]
fn growth_needs_96_percent_of_the_capacity() {
    assert!(triggered(0, 100, 1));
    assert!(triggered(0, 97, 1));
    assert!(!triggered(0, 95, 1));
    assert!(!triggered(0, 0, 1));
}

/// Behaviour: the threshold is the capacity of the lot's current stage. Why: the original reads the trips of the rule at the stage index.
#[test]
fn growth_threshold_follows_the_stage() {
    assert!(!triggered(1, 200, 1));
    assert!(triggered(1, 290, 1));
}

/// Behaviour: the last stage never grows. Why: the original first checks that stage + 1 is below the rule count.
#[test]
fn the_last_stage_never_grows() {
    assert!(!triggered(2, 1_000_000, 1));
}

/// Behaviour: a lot in state 2 does not grow, whatever its traffic. Why: the original refuses when the lot's habitation state is 2.
#[test]
fn state_two_blocks_growth() {
    assert!(!triggered(0, 1000, 2));
    assert!(triggered(0, 1000, 3));
}
