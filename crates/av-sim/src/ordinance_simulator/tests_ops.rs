//! Bookkeeping, monthly step, cumulative properties and save tests of the ordinance simulator.
use super::*;
use ::av_lib::property::PropertyHelp;
use av_testkit::api::FakeOrdinance;
use av_testkit::{RamSegment, World};

/// A scripted ordinance: it mirrors the simple ordinance's flag rules (on needs available) and records the calls.
struct Ord {
    id: u32,
    name: String,
    available: Cell<bool>,
    on_flag: Cell<bool>,
    enabled: Cell<bool>,
    enactment: i64,
    retracment: i64,
    adjusted: Cell<i64>,
    conditions: Cell<bool>,
    simulated_income: Cell<i64>,
    simulate_calls: Cell<u32>,
    props: RefCell<Option<Rc<dyn PropertyHolderInterface>>>,
}

impl Object for Ord {}
impl FakeOrdinance for Ord {
    fn init(&self) -> bool {
        true
    }
    fn get_id(&self) -> u32 {
        self.id
    }
    fn get_name(&self) -> EngineString {
        EngineString::from_str(&self.name)
    }
    fn get_enactment_income(&self) -> i64 {
        self.enactment
    }
    fn get_retracment_income(&self) -> i64 {
        self.retracment
    }
    fn get_misc_properties(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        self.props.borrow().clone()
    }
    fn is_available(&self) -> bool {
        self.available.get()
    }
    fn is_on(&self) -> bool {
        self.available.get() && self.on_flag.get()
    }
    fn is_enabled(&self) -> bool {
        self.enabled.get()
    }
    fn get_monthly_adjusted_income(&self) -> i64 {
        self.adjusted.get()
    }
    fn check_conditions(&self) -> bool {
        self.conditions.get()
    }
    fn simulate(&self) -> bool {
        self.simulate_calls.set(self.simulate_calls.get() + 1);
        self.adjusted.set(self.simulated_income.get());
        true
    }
    fn set_available(&self, available: bool) -> bool {
        self.available.set(available);
        self.adjusted.set(0);
        true
    }
    fn set_on(&self, on: bool) -> bool {
        self.on_flag.set(on);
        true
    }
    fn set_enabled(&self, enabled: bool) -> bool {
        self.enabled.set(enabled);
        true
    }
}

fn ord(id: u32, name: &str) -> Rc<Ord> {
    Rc::new(Ord {
        id,
        name: name.to_string(),
        available: Cell::new(false),
        on_flag: Cell::new(false),
        enabled: Cell::new(true),
        enactment: 0,
        retracment: 0,
        adjusted: Cell::new(0),
        conditions: Cell::new(false),
        simulated_income: Cell::new(0),
        simulate_calls: Cell::new(0),
        props: RefCell::new(None),
    })
}

fn with_incomes(id: u32, enactment: i64, retracment: i64) -> Rc<Ord> {
    let mut o = Rc::try_unwrap(ord(id, "x")).ok().expect("fresh");
    o.enactment = enactment;
    o.retracment = retracment;
    Rc::new(o)
}

fn dynamic(o: &Rc<Ord>) -> Rc<dyn Ordinance> {
    o.clone()
}

/// A simulator holding the given ordinances.
fn sim_with(ords: &[&Rc<Ord>]) -> Rc<OrdinanceSimulator> {
    let s = OrdinanceSimulator::new();
    for o in ords {
        assert!(s.add_ordinance(Some(&dynamic(o))));
    }
    s
}

/// Behaviour: a new simulator has no ordinances and no money. Why: the constructor zeroes everything and starts with an empty map.
#[test]
fn new_simulator_is_empty() {
    let s = OrdinanceSimulator::new();
    assert_eq!(s.get_ordinance_available_count(), 0);
    assert_eq!(s.get_ordinance_on_count(), 0);
    assert_eq!((s.get_ordinance_monthly_expense(), s.get_ordinance_monthly_income()), (0, 0));
    assert!(s.get_ordinance_by_id(1).is_none());
    assert_eq!(s.get_gzclsid(), 0xa990_c08e);
}

/// Behaviour: adding nothing is refused. Why: `AddOrdinance` returns false for a null ordinance.
#[test]
fn adding_a_null_ordinance_fails() {
    let s = OrdinanceSimulator::new();
    assert!(!s.add_ordinance(None));
    assert!(!s.remove_ordinance(None));
}

/// Behaviour: an added ordinance is found by its id and unknown ids find nothing. Why: the map is keyed by the ordinance id.
#[test]
fn added_ordinance_is_found_by_id() {
    let o = ord(7, "Smoke");
    let s = sim_with(&[&o]);
    assert!(s.get_ordinance_by_id(7).is_some());
    assert!(s.get_ordinance_by_id(8).is_none());
    assert!(!s.is_ordinance_available(8));
    assert!(!s.is_ordinance_on(8));
    assert!(!s.is_ordinance_enabled(8));
}

/// Behaviour: adding an ordinance with a known id replaces the old one. Why: `AddOrdinance` removes the entry with the same id before inserting.
#[test]
fn adding_the_same_id_replaces_the_old_ordinance() {
    let a = ord(5, "A");
    let b = ord(5, "B");
    let s = sim_with(&[&a, &b]);
    let found = s.get_ordinance_by_id(5).unwrap();
    assert_eq!(found.get_name().as_str(), "B");
    let mut ids = [0u32; 4];
    let mut n = 4u32;
    assert_eq!(s.get_ordinance_id_array(&mut ids, &mut n), 1);
}

/// Behaviour: an ordinance that is added already available stays available. Why: `AddOrdinance` clears the flag and announces availability again through the simulator.
#[test]
fn adding_an_available_ordinance_announces_it_again() {
    let o = ord(1, "A");
    o.available.set(true);
    let s = sim_with(&[&o]);
    assert!(o.available.get());
    assert_eq!(s.get_ordinance_available_count(), 1);
}

/// Behaviour: adding an ordinance that is available and on charges its enactment income twice. Why: the original first re-announces the availability, which switches an ordinance that is on off and on again, then does the same for the on state, and each switch on adds the enactment income to the pending amount.
#[test]
fn adding_an_available_ordinance_that_is_on_charges_its_enactment_twice() {
    let o = with_incomes(1, 250, -90);
    o.available.set(true);
    o.on_flag.set(true);
    let s = sim_with(&[&o]);
    assert!(Ordinance::is_on(&*o));
    assert_eq!(s.pending_income.get(), 500);
}

/// Behaviour: an unavailable ordinance whose conditions hold becomes available when added. Why: `AddOrdinance` finishes by calling `SetOrdinanceAvailable` when `CheckConditions` passes.
#[test]
fn adding_makes_a_ready_ordinance_available() {
    let ready = ord(1, "ready");
    ready.conditions.set(true);
    let not_ready = ord(2, "not ready");
    let s = sim_with(&[&ready, &not_ready]);
    assert!(s.is_ordinance_available(1));
    assert!(!s.is_ordinance_available(2));
}

/// Behaviour: removing an ordinance that is on pays its retracment income and makes it unavailable. Why: `RemoveOrdinance` switches it off, marks it unavailable and then erases it.
#[test]
fn removing_an_ordinance_that_is_on_pays_the_retracment() {
    let o = with_incomes(3, 100, -40);
    let s = sim_with(&[&o]);
    assert!(s.set_ordinance_available(3, true));
    assert!(s.set_ordinance_on(3, true));
    assert_eq!(s.pending_income.get(), 100);
    assert!(s.remove_ordinance(Some(&dynamic(&o))));
    assert_eq!(s.pending_income.get(), 100 - 40);
    assert!(!o.available.get());
    assert!(s.get_ordinance_by_id(3).is_none());
}

/// Behaviour: removing an unknown ordinance fails. Why: `RemoveOrdinance` returns false when the id is not in the map.
#[test]
fn removing_an_unknown_ordinance_fails() {
    let o = ord(3, "A");
    let s = OrdinanceSimulator::new();
    assert!(!s.remove_ordinance(Some(&dynamic(&o))));
}

/// Behaviour: enacting adds the enactment income to the pending amount and repealing adds the retracment income. Why: `SetOrdinanceOn` adds the matching income to the amount held until the next month.
#[test]
fn enacting_and_repealing_move_the_pending_income() {
    let o = with_incomes(4, 500, -120);
    let s = sim_with(&[&o]);
    s.set_ordinance_available(4, true);
    assert!(s.set_ordinance_on(4, true));
    assert!(s.is_ordinance_on(4));
    assert_eq!(s.pending_income.get(), 500);
    assert!(s.set_ordinance_on(4, false));
    assert!(!s.is_ordinance_on(4));
    assert_eq!(s.pending_income.get(), 380);
}

/// Behaviour: asking for the state an ordinance is already in costs nothing. Why: `SetOrdinanceOn` returns true at once when the on state already matches.
#[test]
fn setting_the_same_on_state_changes_nothing() {
    let o = with_incomes(4, 500, -120);
    let s = sim_with(&[&o]);
    s.set_ordinance_available(4, true);
    assert!(s.set_ordinance_on(4, false));
    assert_eq!(s.pending_income.get(), 0);
    assert!(s.set_ordinance_on(4, true));
    assert!(s.set_ordinance_on(4, true));
    assert_eq!(s.pending_income.get(), 500);
}

/// Behaviour: an unknown ordinance id cannot be switched. Why: `SetOrdinanceOn` and `SetOrdinanceAvailable` answer false when the lookup finds nothing.
#[test]
fn switching_an_unknown_id_fails() {
    let s = OrdinanceSimulator::new();
    assert!(!s.set_ordinance_on(9, true));
    assert!(!s.set_ordinance_available(9, true));
    assert!(!s.set_ordinance_enabled(9, true));
}

/// Behaviour: withdrawing availability from an ordinance that is on first repeals it. Why: SetOrdinanceAvailable(false) calls SetOrdinanceOn(false) while the ordinance is on, which charges the retracment income.
#[test]
fn losing_availability_turns_the_ordinance_off_first() {
    let o = with_incomes(6, 300, -70);
    let s = sim_with(&[&o]);
    s.set_ordinance_available(6, true);
    s.set_ordinance_on(6, true);
    assert!(s.set_ordinance_available(6, false));
    assert!(!s.is_ordinance_available(6));
    assert!(!o.on_flag.get());
    assert_eq!(s.pending_income.get(), 300 - 70);
}

/// Behaviour: an ordinance flagged on comes back on when it becomes available again. Why: SetOrdinanceAvailable(true) re-applies the on state through `SetOrdinanceOn`, charging the enactment income.
#[test]
fn regaining_availability_reapplies_the_on_state() {
    let o = with_incomes(6, 300, -70);
    o.on_flag.set(true);
    let s = sim_with(&[&o]);
    assert!(!s.is_ordinance_on(6));
    assert!(s.set_ordinance_available(6, true));
    assert!(s.is_ordinance_on(6));
    assert_eq!(s.pending_income.get(), 300);
}

/// Behaviour: asking for the availability an ordinance has changes nothing. Why: `SetOrdinanceAvailable` returns true when the flag already matches.
#[test]
fn setting_the_same_availability_is_a_no_op() {
    let o = ord(6, "A");
    let s = sim_with(&[&o]);
    o.adjusted.set(55);
    assert!(s.set_ordinance_available(6, false));
    assert_eq!(o.adjusted.get(), 55);
}

/// Behaviour: available-but-off is true only for an available ordinance that is not on. Why: `IsOrdinanceAvailableButOff` is available and not on.
#[test]
fn available_but_off_needs_both_conditions() {
    let o = ord(8, "A");
    let s = sim_with(&[&o]);
    assert!(!s.is_ordinance_available_but_off(8));
    s.set_ordinance_available(8, true);
    assert!(s.is_ordinance_available_but_off(8));
    s.set_ordinance_on(8, true);
    assert!(!s.is_ordinance_available_but_off(8));
    assert!(!s.is_ordinance_available_but_off(99));
}

/// Behaviour: the available and on counts count only ordinances in that state. Why: the counts walk the map and add one for each ordinance that is available, or on.
#[test]
fn counts_follow_the_flags() {
    let a = ord(1, "a");
    let b = ord(2, "b");
    let c = ord(3, "c");
    let s = sim_with(&[&a, &b, &c]);
    s.set_ordinance_available(1, true);
    s.set_ordinance_available(2, true);
    s.set_ordinance_on(2, true);
    assert_eq!(s.get_ordinance_available_count(), 2);
    assert_eq!(s.get_ordinance_on_count(), 1);
}

/// Behaviour: the arrays list ids in ascending order and stop at the capacity while still returning the full total. Why: the array getters copy while count is below the capacity and keep counting.
#[test]
fn id_arrays_are_sorted_and_capped_by_the_capacity() {
    let a = ord(30, "a");
    let b = ord(10, "b");
    let c = ord(20, "c");
    let s = sim_with(&[&a, &b, &c]);
    let mut ids = [0u32; 8];
    let mut n = 8u32;
    assert_eq!(s.get_ordinance_id_array(&mut ids, &mut n), 3);
    assert_eq!((n, &ids[..3]), (3, &[10u32, 20, 30][..]));
    let mut small = [0u32; 2];
    let mut cap = 2u32;
    assert_eq!(s.get_ordinance_id_array(&mut small, &mut cap), 3);
    assert_eq!((cap, small), (2, [10, 20]));
}

/// Behaviour: the available and on arrays hold only matching ordinances. Why: the getters copy the id of each available (or on) ordinance and report the full count.
#[test]
fn available_and_on_arrays_hold_only_matching_ids() {
    let a = ord(30, "a");
    let b = ord(10, "b");
    let c = ord(20, "c");
    let s = sim_with(&[&a, &b, &c]);
    s.set_ordinance_available(30, true);
    s.set_ordinance_available(20, true);
    s.set_ordinance_on(20, true);
    let mut ids = [0u32; 4];
    let mut n = 4u32;
    assert_eq!(s.get_ordinance_available_array(&mut ids, &mut n), 2);
    assert_eq!((n, &ids[..2]), (2, &[20u32, 30][..]));
    let mut ids = [0u32; 4];
    let mut n = 0u32;
    assert_eq!(s.get_ordinance_on_array(&mut ids, &mut n), 1);
    assert_eq!(n, 0, "nothing is copied with a zero capacity");
}

/// Behaviour: names are matched ignoring case, and a missing name gives id 0. Why: `GetOrdinanceByName` lowercases both strings and `GetOrdinanceIDByName` returns 0 without a match.
#[test]
fn lookup_by_name_ignores_case() {
    let a = ord(11, "Clean Air Act");
    let b = ord(12, "Youth Curfew");
    let s = sim_with(&[&a, &b]);
    assert_eq!(s.get_ordinance_id_by_name(&EngineString::from_str("CLEAN air ACT")), 11);
    assert_eq!(s.get_ordinance_id_by_name(&EngineString::from_str("youth curfew")), 12);
    assert_eq!(s.get_ordinance_id_by_name(&EngineString::from_str("missing")), 0);
    assert!(s.get_ordinance_by_name(&EngineString::from_str("missing")).is_none());
}

/// Behaviour: the enabled flag can be read and written through the simulator. Why: `IsOrdinanceEnabled` and `SetOrdinanceEnabled` forward to the ordinance.
#[test]
fn enabled_flag_goes_through_the_simulator() {
    let o = ord(2, "a");
    let s = sim_with(&[&o]);
    assert!(s.is_ordinance_enabled(2));
    assert!(s.set_ordinance_enabled(2, false));
    assert!(!s.is_ordinance_enabled(2));
    assert!(!o.enabled.get());
}

/// Behaviour: a month turns the pending amount into income when positive. Why: `DoMonthlySimulation` puts a positive amount into the income and clears the amount.
#[test]
fn monthly_step_turns_positive_pending_into_income() {
    let s = OrdinanceSimulator::new();
    s.pending_income.set(300);
    s.ordinance_monthly_expense.set(77);
    s.do_monthly_simulation();
    assert_eq!((s.get_ordinance_monthly_income(), s.get_ordinance_monthly_expense()), (300, 0));
    assert_eq!(s.pending_income.get(), 0);
}

/// Behaviour: a negative or zero pending amount becomes an expense. Why: `DoMonthlySimulation` stores the negated amount as expense in every case but the positive one.
#[test]
fn monthly_step_turns_negative_pending_into_expense() {
    let s = OrdinanceSimulator::new();
    s.pending_income.set(-200);
    s.do_monthly_simulation();
    assert_eq!((s.get_ordinance_monthly_income(), s.get_ordinance_monthly_expense()), (0, 200));
    s.do_monthly_simulation();
    assert_eq!((s.get_ordinance_monthly_income(), s.get_ordinance_monthly_expense()), (0, 0));
}

/// Behaviour: ordinances that are on add their income or expense, others are not simulated. Why: `DoMonthlySimulation` simulates only ordinances that are on and files the adjusted income by sign.
#[test]
fn monthly_step_adds_the_income_of_ordinances_that_are_on() {
    let earner = ord(1, "earner");
    earner.simulated_income.set(120);
    let spender = ord(2, "spender");
    spender.simulated_income.set(-45);
    let idle = ord(3, "idle");
    idle.simulated_income.set(999);
    let s = sim_with(&[&earner, &spender, &idle]);
    for id in [1, 2, 3] {
        s.set_ordinance_available(id, true);
    }
    s.set_ordinance_on(1, true);
    s.set_ordinance_on(2, true);
    s.pending_income.set(0);
    for o in [&earner, &spender, &idle] {
        o.conditions.set(true);
    }
    s.do_monthly_simulation();
    assert_eq!((s.get_ordinance_monthly_income(), s.get_ordinance_monthly_expense()), (120, 45));
    assert_eq!(idle.simulate_calls.get(), 0);
    assert_eq!(earner.simulate_calls.get(), 1);
}

/// Behaviour: the month refreshes availability from the conditions in both directions. Why: `DoMonthlySimulation` makes an unavailable ordinance available when its conditions pass, and withdraws an available one whose conditions fail.
#[test]
fn monthly_step_refreshes_availability() {
    let gains = ord(1, "gains");
    let loses = ord(2, "loses");
    let s = sim_with(&[&gains, &loses]);
    s.set_ordinance_available(2, true);
    gains.conditions.set(true);
    loses.conditions.set(false);
    s.do_monthly_simulation();
    assert!(s.is_ordinance_available(1));
    assert!(!s.is_ordinance_available(2));
}

/// Behaviour: the start of a simulation recomputes the income from ordinances that are on without simulating and keeps the pending amount. Why: `SimulationBegin` zeroes expense and income, refreshes availability and sums the stored adjusted income of the ordinances that are on.
#[test]
fn simulation_begin_sums_stored_incomes_and_keeps_pending() {
    let a = ord(1, "a");
    let b = ord(2, "b");
    let s = sim_with(&[&a, &b]);
    a.conditions.set(true);
    b.conditions.set(true);
    s.set_ordinance_available(1, true);
    s.set_ordinance_available(2, true);
    s.set_ordinance_on(1, true);
    s.set_ordinance_on(2, true);
    a.adjusted.set(80);
    b.adjusted.set(-30);
    s.pending_income.set(55);
    s.ordinance_monthly_income.set(1);
    s.ordinance_monthly_expense.set(1);
    s.simulation_begin();
    assert_eq!((s.get_ordinance_monthly_income(), s.get_ordinance_monthly_expense()), (80, 30));
    assert_eq!(s.pending_income.get(), 55);
    assert_eq!(a.simulate_calls.get() + b.simulate_calls.get(), 0);
}

/// Behaviour: availability changes are announced with the ordinance id and new state. Why: `SetOrdinanceAvailable` posts the availability message carrying the id and the resulting flag.
#[test]
fn availability_changes_are_posted() {
    let w = World::builder().no_resources().bus().build();
    let o = ord(42, "a");
    let s = sim_with(&[&o]);
    w.clear_sent();
    s.set_ordinance_available(42, true);
    let sent: Vec<_> = w.sent().into_iter().filter(|m| m.id == MSG_ORDINANCE_AVAILABLE).collect();
    assert_eq!(sent.len(), 1);
    let m = sent[0].take::<msg::OrdinanceAvailable>().unwrap();
    assert_eq!((m.ordinance_id, m.available), (42, true));
}

/// Behaviour: switching an ordinance on or off is announced once with its new state. Why: `SetOrdinanceOn` posts the on message with the id and the resulting state, and nothing when the state does not change.
#[test]
fn on_changes_are_posted_once() {
    let w = World::builder().no_resources().bus().build();
    let o = ord(42, "a");
    let s = sim_with(&[&o]);
    s.set_ordinance_available(42, true);
    w.clear_sent();
    s.set_ordinance_on(42, true);
    s.set_ordinance_on(42, true);
    let sent: Vec<_> = w.sent().into_iter().filter(|m| m.id == MSG_ORDINANCE_ON).collect();
    assert_eq!(sent.len(), 1);
    let m = sent[0].take::<msg::OrdinanceOn>().unwrap();
    assert_eq!((m.ordinance_id, m.on), (42, true));
}

/// Behaviour: every month ends with the monthly ordinance message. Why: `DoMonthlySimulation` posts the monthly message last.
#[test]
fn monthly_step_posts_the_monthly_message() {
    let w = World::builder().no_resources().bus().build();
    let s = OrdinanceSimulator::new();
    s.do_monthly_simulation();
    assert_eq!(w.sent().iter().filter(|m| m.id == MSG_ORDINANCE_MONTHLY).count(), 1);
}

fn holder() -> Rc<dyn PropertyHolderInterface> {
    let ex: Rc<dyn ResExemplarInterface> = ::av_lib::sc_res_exemplar::ResExemplar::new();
    ex.as_isc_property_holder().expect("the exemplar's holder")
}

/// An ordinance that is on with the given property holder.
fn on_with(id: u32, h: &Rc<dyn PropertyHolderInterface>) -> Rc<Ord> {
    let o = ord(id, "p");
    *o.props.borrow_mut() = Some(h.clone());
    o.available.set(true);
    o.on_flag.set(true);
    o
}

const PROP: u32 = 0x5000_0001;

/// Behaviour: the cumulative offset adds the scalar values of the ordinances that are on. Why: `GetCumulativeOffset` adds the integer value of the property for each ordinance that is on and has it.
#[test]
fn cumulative_offset_adds_scalars_of_ordinances_that_are_on() {
    let (h1, h2, h3) = (holder(), holder(), holder());
    PropertyHelp::set_property_value_sint32(&*h1, PROP, -5);
    PropertyHelp::set_property_value_uint32(&*h2, PROP, 12);
    PropertyHelp::set_property_value_sint32(&*h3, PROP, 1000);
    let a = on_with(1, &h1);
    let b = on_with(2, &h2);
    let off = on_with(3, &h3);
    off.on_flag.set(false);
    let s = sim_with(&[&a, &b, &off]);
    a.on_flag.set(true);
    assert_eq!(s.get_cumulative_offset(PROP, 0), 7);
}

/// Behaviour: an unavailable ordinance contributes nothing even when flagged on. Why: the offset sum counts only ordinances for which `IsOn` holds, which needs availability.
#[test]
fn cumulative_offset_ignores_unavailable_ordinances() {
    let h = holder();
    PropertyHelp::set_property_value_sint32(&*h, PROP, 9);
    let a = on_with(1, &h);
    a.available.set(false);
    let s = OrdinanceSimulator::new();
    s.ordinances.borrow_mut().insert(1, dynamic(&a));
    assert_eq!(s.get_cumulative_offset(PROP, 0), 0);
}

/// Behaviour: an array property contributes the element at the index, or nothing past its end. Why: `GetCumulativeOffset` reads element a1 of an integer array when the length exceeds a1.
#[test]
fn cumulative_offset_reads_the_array_element() {
    let h = holder();
    PropertyHelp::set_property_value_uint32_array(&*h, PROP, &[10, 20, 30]);
    let a = on_with(1, &h);
    let s = OrdinanceSimulator::new();
    s.ordinances.borrow_mut().insert(1, dynamic(&a));
    assert_eq!(s.get_cumulative_offset(PROP, 0), 10);
    assert_eq!(s.get_cumulative_offset(PROP, 2), 30);
    assert_eq!(s.get_cumulative_offset(PROP, 3), 0);
}

/// Behaviour: ordinances without the property or without property holder add nothing. Why: `GetCumulativeOffset` skips an ordinance when it has no misc properties or the property is missing.
#[test]
fn cumulative_offset_skips_missing_properties() {
    let h = holder();
    let a = on_with(1, &h);
    let b = on_with(2, &h);
    *b.props.borrow_mut() = None;
    let s = OrdinanceSimulator::new();
    s.ordinances.borrow_mut().insert(1, dynamic(&a));
    s.ordinances.borrow_mut().insert(2, dynamic(&b));
    assert_eq!(s.get_cumulative_offset(PROP, 0), 0);
}

/// Behaviour: the cumulative factor multiplies the values of ordinances that are on, and is 1 with none. Why: `GetCumulativeFactor` starts from 1.0 and multiplies in each float value found.
#[test]
fn cumulative_factor_multiplies_scalars() {
    let (h1, h2) = (holder(), holder());
    PropertyHelp::set_property_value_float32(&*h1, PROP, 0.5);
    PropertyHelp::set_property_value_float32(&*h2, PROP, 0.8);
    let a = on_with(1, &h1);
    let b = on_with(2, &h2);
    let s = OrdinanceSimulator::new();
    assert!((s.get_cumulative_factor(PROP, 0) - 1.0).abs() < f32::EPSILON);
    s.ordinances.borrow_mut().insert(1, dynamic(&a));
    s.ordinances.borrow_mut().insert(2, dynamic(&b));
    assert_eq!(s.get_cumulative_factor(PROP, 0).to_bits(), (1.0f32 * 0.5f32 * 0.8f32).to_bits());
    b.on_flag.set(false);
    assert!((s.get_cumulative_factor(PROP, 0) - 0.5).abs() < f32::EPSILON);
}

/// Behaviour: a float array property contributes the element at the index. Why: `GetCumulativeFactor` reads element a1 of a float array when the length exceeds a1.
#[test]
fn cumulative_factor_reads_the_array_element() {
    let h = holder();
    PropertyHelp::set_property_value_float32_array(&*h, PROP, &[0.9, 0.7]);
    let a = on_with(1, &h);
    let s = OrdinanceSimulator::new();
    s.ordinances.borrow_mut().insert(1, dynamic(&a));
    assert!((s.get_cumulative_factor(PROP, 1) - 0.7).abs() < f32::EPSILON);
    assert!((s.get_cumulative_factor(PROP, 5) - 1.0).abs() < f32::EPSILON);
}

fn simple_factory() -> Rc<dyn Serializable> {
    crate::ordinance_simple::OrdinanceSimple::new()
}

/// Behaviour: the simulator state survives a save, keyed by the class id of each ordinance. Why: Write stores version 4, the money and the ordinances; Read puts each loaded ordinance under its class id and restores the pending amount.
#[test]
fn save_round_trip_keeps_money_and_ordinances() {
    let _w = World::builder().no_resources().build();
    let s = OrdinanceSimulator::new();
    s.ordinance_monthly_expense.set(11);
    s.ordinance_monthly_income.set(22);
    s.pending_income.set(-33);
    let seg = RamSegment::new();
    seg.register_class(crate::ordinance_simple::CLSID_ORDINANCE_SIMPLE, simple_factory);
    let simple = crate::ordinance_simple::OrdinanceSimple::new();
    simple.force_monthly_adjusted_income(5);
    s.ordinances.borrow_mut().insert(0, simple);
    assert!(seg.write(&*s, 1, 2, 3));
    assert_eq!(&seg.record(1, 2, 3).unwrap()[..2], &4u16.to_le_bytes());
    let b = OrdinanceSimulator::new();
    assert!(seg.read(&*b, 1, 2, 3));
    assert_eq!(
        (b.ordinance_monthly_expense.get(), b.ordinance_monthly_income.get(), b.pending_income.get()),
        (11, 22, -33)
    );
    assert!(b.loaded_from_save.get());
    let loaded = b.get_ordinance_by_id(crate::ordinance_simple::CLSID_ORDINANCE_SIMPLE).unwrap();
    assert_eq!(loaded.get_monthly_adjusted_income(), 5);
}

/// Behaviour: a save with another version is refused. Why: Read answers false unless the version is exactly 4.
#[test]
fn read_refuses_other_versions() {
    let s = OrdinanceSimulator::new();
    s.pending_income.set(9);
    let seg = RamSegment::new();
    assert!(seg.write(&*s, 1, 2, 3));
    let mut bytes = seg.record(1, 2, 3).unwrap();
    bytes[..2].copy_from_slice(&3u16.to_le_bytes());
    seg.set_record(1, 2, 3, bytes);
    let b = OrdinanceSimulator::new();
    assert!(!seg.read(&*b, 1, 2, 3));
    assert_eq!(b.pending_income.get(), 0);
    assert!(!b.loaded_from_save.get());
}

/// Behaviour: Init does not reset the money when a save was just read, and clears the flag. Why: Init zeroes the month's figures and loads defaults only when the state did not come from a save.
#[test]
fn init_keeps_the_loaded_money_once() {
    let _w = World::builder().no_resources().build();
    let s = OrdinanceSimulator::new();
    s.ordinance_monthly_income.set(5);
    s.pending_income.set(6);
    s.loaded_from_save.set(true);
    assert!(s.init());
    assert_eq!((s.get_ordinance_monthly_income(), s.pending_income.get()), (5, 6));
    assert!(!s.loaded_from_save.get());
    assert!(s.shutdown());
    assert!(s.init());
    assert_eq!((s.get_ordinance_monthly_income(), s.pending_income.get()), (0, 0));
}

/// Behaviour: Init and Shutdown run once each. Why: both return true at once when the initialized flag already matches.
#[test]
fn init_and_shutdown_are_idempotent() {
    let _w = World::builder().no_resources().build();
    let s = OrdinanceSimulator::new();
    assert!(s.shutdown());
    assert!(s.init());
    assert!(s.initialized.get());
    assert!(s.init());
    assert!(s.shutdown());
    assert!(!s.initialized.get());
}
