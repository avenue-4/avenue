//! Tests of `CalculateActiveDemand`: the value the RCI demand bar shows.
//!
//! The original computes in f32: the result is `v14 * (1000 or -1000) / (max or min)` plus
//! 1.5 * 2^23, whose bit pattern minus 0x4B400000 is the value rounded to nearest-even.
//! Every expected number below is worked by hand from that code.

use super::*;
use framework::message2::{MessageRef, MessageServer2, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Records the value of every demand-changed message it receives.
struct Recorder(RefCell<Vec<i64>>);

impl MessageTarget2Interface for Recorder {
    fn do_message(&self, msg: &MessageRef) -> bool {
        if let Some(m) = framework::message2::receive::<msg::DemandChanged>(&**msg) {
            self.0.borrow_mut().push(m.value);
        }
        true
    }
}

/// A demand with range [-100, 100], no cap, no modifiers, and the given demand and supply.
fn setup(demand: f32, supply: f32) -> (Demand, Rc<MessageServer2>, Rc<Recorder>) {
    let d = Demand::new();
    let server = MessageServer2::new();
    *d.message_server.borrow_mut() = Some(server.clone());
    let rec = Rc::new(Recorder(RefCell::new(Vec::new())));
    let target: TargetRef = rec.clone();
    assert!(server.add_notification(&target, K_MSG_DEMAND_CHANGED));
    d.set_active_demand_max(100.0);
    d.set_active_demand_min(-100.0);
    d.set_demand_value(demand);
    d.set_supply_value(supply);
    d.set_economy_modifier(0.0);
    d.set_tax_modifier(0.0);
    (d, server, rec)
}

/// Runs the calculation and returns the single posted bar value.
fn run(d: &Demand, server: &Rc<MessageServer2>, rec: &Rc<Recorder>, smooth: bool) -> i64 {
    DemandInterface::calculate_active_demand(d, smooth);
    server.on_tick(0);
    let got = rec.0.borrow().clone();
    assert_eq!(got.len(), 1, "exactly one demand-changed message per calculation");
    rec.0.borrow_mut().clear();
    got[0]
}

/// Behaviour: without modifiers the active demand is demand minus supply, shown in thousandths of the maximum.
/// Why: the original adds min(demand*0, max*0) = 0 to (60 - 20) = 40, finds no cap (ceiling = 100 - 0*100), and posts 40 * 1000 / 100 = 400.
#[test]
fn no_modifiers_is_demand_minus_supply() {
    let (d, s, r) = setup(60.0, 20.0);
    assert_eq!(run(&d, &s, &r, false), 400);
    assert_eq!(d.query_active_demand_value(), 40.0);
}

/// Behaviour: one modifier adds the smaller of demand*modifier and max*modifier.
/// Why: with economy 0.25: v8 = 0.25, v9 = 100*0.25 = 25, v10 = 60*0.25 = 15, so 15 + (60-20) = 55, posted as 55 * 1000 / 100 = 550.
#[test]
fn one_modifier_adds_the_smaller_product() {
    let (d, s, r) = setup(60.0, 20.0);
    d.set_economy_modifier(0.25);
    assert_eq!(run(&d, &s, &r, false), 550);
    assert_eq!(d.query_active_demand_value(), 55.0);
}

/// Behaviour: economy and tax modifiers are summed first, and the maximum-based product wins when it is smaller.
/// Why: economy 0.5 + tax -0.25 = 0.25; demand 80, supply 30: v9 = 25, v10 = 20, min = 20; 20 + 50 = 70 -> 700.
/// With demand 200, supply 0: v5 = 100 (clamped to the maximum), v9 = 25, v10 = 50, min = 25; 25 + 100 = 125, clamped to 100 -> 1000.
#[test]
fn several_modifiers_are_summed() {
    let (d, s, r) = setup(80.0, 30.0);
    d.set_economy_modifier(0.5);
    d.set_tax_modifier(-0.25);
    assert_eq!(run(&d, &s, &r, false), 700);
    assert_eq!(d.get_economy_modifier(), 0.5);
    assert_eq!(d.get_tax_modifier(), -0.25);

    d.set_demand_value(200.0);
    d.set_supply_value(0.0);
    assert_eq!(run(&d, &s, &r, false), 1000);
    assert_eq!(d.query_active_demand_value(), 100.0);
}

/// Behaviour: the demand cap lowers the ceiling to maximum minus cap times maximum.
/// Why: cap 0.25 gives a ceiling of 100 - 0.25*100 = 75; demand 90, supply 0 gives 90, which is cut to 75 -> 750.
#[test]
fn cap_lowers_the_ceiling() {
    let (d, s, r) = setup(90.0, 0.0);
    d.set_demand_cap(&Percentage(0.25));
    assert_eq!(d.get_demand_cap().0, 0.25);
    assert_eq!(run(&d, &s, &r, false), 750);
    assert_eq!(d.query_active_demand_value(), 75.0);
}

/// Behaviour: a surplus of supply shows as negative demand, in thousandths of the minimum.
/// Why: demand 0, supply 40 gives -40; for a negative value the original multiplies by -1000 and divides by the minimum (-100): -40 * -1000 / -100 = -400.
#[test]
fn negative_demand_is_scaled_by_the_minimum() {
    let (d, s, r) = setup(0.0, 40.0);
    assert_eq!(run(&d, &s, &r, false), -400);
    assert_eq!(d.query_active_demand_value(), -40.0);

    // A different minimum changes the scale: -40 * -1000 / -50 = -800.
    d.set_active_demand_min(-50.0);
    assert_eq!(run(&d, &s, &r, false), -800);
}

/// Behaviour: smoothing moves at most 7% of the range toward a target farther away than that, upward.
/// Why: step = (100 - -100) * 7 / 100 = 14; previous 10, target 60: |50| is beyond 14, so 10 + 14 = 24 -> 240. The stored value becomes 24.
#[test]
fn smoothing_up_is_limited_to_seven_percent_of_the_range() {
    let (d, s, r) = setup(60.0, 0.0);
    d.active_demand.set(10.0);
    assert_eq!(run(&d, &s, &r, true), 240);
    assert_eq!(d.query_active_demand_value(), 24.0);
    // Next call continues from 24: 24 + 14 = 38 -> 380.
    assert_eq!(run(&d, &s, &r, true), 380);
}

/// Behaviour: smoothing downward moves at most the step; a target within the step is reached at once.
/// Why: previous 50, target 20: difference -30 is beyond -14, so 50 - 14 = 36 -> 360. Previous 55, target 60: difference 5 is inside the step, so the target 60 -> 600.
#[test]
fn smoothing_down_and_within_the_step() {
    let (d, s, r) = setup(20.0, 0.0);
    d.active_demand.set(50.0);
    assert_eq!(run(&d, &s, &r, true), 360);

    let (d, s, r) = setup(60.0, 0.0);
    d.active_demand.set(55.0);
    assert_eq!(run(&d, &s, &r, true), 600);
    assert_eq!(d.query_active_demand_value(), 60.0);
}

/// Behaviour: smoothing never overshoots zero when it crosses from one sign to the other.
/// Why: previous -5, target 60: 14 + -5 = 9 -> 90. Previous -20, target 10: 14 + -20 = -6 would be negative while the target is positive, so it becomes 0.
/// Previous 20, target -10: 20 - 14 = 6 would be positive while the target is negative, so 0. Previous 5, target -60: 5 - 14 = -9 -> -9 * -1000 / -100 = -90.
#[test]
fn smoothing_across_zero_stops_at_zero() {
    let (d, s, r) = setup(60.0, 0.0);
    d.active_demand.set(-5.0);
    assert_eq!(run(&d, &s, &r, true), 90);

    let (d, s, r) = setup(10.0, 0.0);
    d.active_demand.set(-20.0);
    assert_eq!(run(&d, &s, &r, true), 0);
    assert_eq!(d.query_active_demand_value(), 0.0);

    let (d, s, r) = setup(0.0, 10.0);
    d.active_demand.set(20.0);
    assert_eq!(run(&d, &s, &r, true), 0);

    let (d, s, r) = setup(0.0, 60.0);
    d.active_demand.set(5.0);
    assert_eq!(run(&d, &s, &r, true), -90);
}

/// Behaviour: without smoothing the previous value is ignored.
/// Why: the 7% step is applied only when the flag is set; previous 10, target 60 posts 600.
#[test]
fn without_smoothing_the_previous_value_is_ignored() {
    let (d, s, r) = setup(60.0, 0.0);
    d.active_demand.set(10.0);
    assert_eq!(run(&d, &s, &r, false), 600);
}

/// Behaviour: the posted value is rounded half to even, not truncated.
/// Why: the original adds 1.5 * 2^23 in f32 and subtracts the bit pattern of that constant, which rounds to nearest-even. 0.25 -> 2.5 -> 2; 0.75 -> 7.5 -> 8; -0.25 -> -2.5 -> -2; -0.75 -> -7.5 -> -8.
/// A value just above the tie, 0.26 -> 2.6, rounds to 3.
#[test]
fn rounding_is_half_to_even() {
    for (demand, supply, want) in [(0.25, 0.0, 2), (0.75, 0.0, 8), (0.0, 0.25, -2), (0.0, 0.75, -8), (0.26, 0.0, 3)] {
        let (d, s, r) = setup(demand, supply);
        assert_eq!(run(&d, &s, &r, false), want, "demand {demand} supply {supply}");
    }
}
