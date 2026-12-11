//! `UpdateRoadsBudget` and `UpdateMassTransitBudget`: each road or transit line item's full expenses from the network
//! tile counts and the budget factors (`TrafficSimulator::UpdateRoadsBudget`, `UpdateMassTransitBudget`).
use super::*;
use av_testkit::api::{FakeDepartmentBudgetInterface, FakeLineItemInterface};

/// The calls made on the road department and its line items, in order.
type Log = Rc<RefCell<Vec<String>>>;

struct Item {
    id: u32,
    log: Log,
}
impl Object for Item {}
impl FakeLineItemInterface for Item {
    fn set_full_expenses(&self, full_expenses: i64) {
        self.log.borrow_mut().push(format!("item {} full {full_expenses}", self.id));
    }
}

struct Dept {
    log: Log,
}
impl Object for Dept {}
impl FakeDepartmentBudgetInterface for Dept {
    fn get_line_item(&self, id: u32) -> Option<Rc<dyn LineItemInterface>> {
        self.log.borrow_mut().push(format!("get {id}"));
        Some(Rc::new(Item { id, log: self.log.clone() }))
    }
}

/// Runs `UpdateRoadsBudget` with the given (network type, tile count, factor) entries; the others stay 0.
fn update(entries: &[(usize, u32, f32)]) -> Vec<String> {
    let s = TrafficSimulator::new();
    let log: Log = Rc::default();
    *s.road_budget.borrow_mut() = Some(Rc::new(Dept { log: log.clone() }));
    for &(kind, count, factor) in entries {
        s.budget_factors.borrow_mut()[kind] = factor;
        match kind {
            0 => s.put_network_count_0(count),
            2 => s.put_network_count_2(count),
            3 => s.put_network_count_3(count),
            6 => s.put_network_count_6(count),
            10 => s.put_network_count_10(count),
            12 => s.put_network_count_12(count),
            _ => unreachable!("not read by UpdateRoadsBudget"),
        }
    }
    s.update_roads_budget();
    log.take()
}

/// Behaviour: line item 2 gets types 0 and 10, item 1 type 3, item 3 types 2 and 12 and item 4 type 6, in that order,
/// each term `count * factor` rounded to nearest with ties to even (7.5 -> 8, 2.5 -> 2, 16.5 -> 16, 1.5 -> 2).
/// Why: the original rounds each `(float)count * factor` with the 1.5 * 2^23 magic-number trick (round to nearest
/// even in single precision), adds the two terms of items 2 and 3 as unsigned 32-bit values into 64 bits, and calls
/// `GetLineItem(2)`, `(1)`, `(3)`, `(4)` on the road department in that order.
#[test]
fn each_road_line_item_gets_its_rounded_network_costs() {
    let log = update(&[(0, 7, 1.25), (10, 3, 2.5), (3, 5, 0.5), (2, 11, 1.5), (12, 2, 0.75), (6, 9, 2.0)]);
    assert_eq!(
        log,
        ["get 2", "item 2 full 17", "get 1", "item 1 full 2", "get 3", "item 3 full 18", "get 4", "item 4 full 18"]
    );
}

/// Behaviour: a cost of 2^22 or more does not survive the rounding: 16777217 tiles at factor 1 cost 10485760.
/// Why: the original converts the count to single precision (16777216.0f), adds 12582912.0f (29360128.0f, bits
/// 0x4be00000) and subtracts the bits 0x4b400000 of 12582912.0f, which only gives the rounded value below 2^22.
#[test]
fn large_costs_overflow_the_rounding_trick() {
    let log = update(&[(3, 16_777_217, 1.0)]);
    assert_eq!(log[3], "item 1 full 10485760");
}

/// Behaviour: a single-term item whose rounded cost is negative (a negative factor) is stored as the unsigned 32-bit
/// value, -4 becoming 4294967292, not as -4.
/// Why: the original computes the rounded term in a 32-bit register (`addl`), which zero-extends into the 64-bit
/// argument of `SetFullExpenses`; only the two-term items 2 and 3 are summed in 64 bits, from two zero-extended
/// terms as well.
#[test]
fn a_negative_single_term_cost_is_zero_extended() {
    let log = update(&[(3, 9, -0.5), (6, 1, -1.0)]);
    assert_eq!(log[3], "item 1 full 4294967292");
    assert_eq!(log[7], "item 4 full 4294967295");
}

/// Behaviour: a two-term item with negative terms sums them as two unsigned 32-bit values in 64 bits.
/// Why: both terms are zero-extended before the 64-bit `addq`, so -1 + -1 gives 2 * 4294967295.
#[test]
fn a_negative_two_term_cost_sums_the_unsigned_terms() {
    let log = update(&[(0, 1, -1.0), (10, 1, -1.0)]);
    assert_eq!(log[1], "item 2 full 8589934590");
}

/// Runs `UpdateMassTransitBudget` with the given (network type, tile count, factor) entries; the others stay 0.
fn update_transit(entries: &[(usize, u32, f32)]) -> Vec<String> {
    let s = TrafficSimulator::new();
    let log: Log = Rc::default();
    *s.mass_transit_budget.borrow_mut() = Some(Rc::new(Dept { log: log.clone() }));
    for &(kind, count, factor) in entries {
        s.budget_factors.borrow_mut()[kind] = factor;
        match kind {
            1 => s.put_network_count_1(count),
            7 => s.put_network_count_7(count),
            8 => s.put_network_count_8(count),
            9 => s.put_network_count_9(count),
            _ => unreachable!("not read by UpdateMassTransitBudget"),
        }
    }
    s.update_mass_transit_budget();
    log.take()
}

/// Behaviour: the transit line items 3, 4, 5 and 6 get the rounded costs of network types 1, 7, 8 and 9, in that
/// order, and a negative one is stored as the unsigned 32-bit value.
/// Why: the original rounds each `(float)count * factor` with the magic-number trick in a 32-bit register (`addl`),
/// which zero-extends into the 64-bit argument of `SetFullExpenses`.
#[test]
fn transit_line_items_get_their_zero_extended_costs() {
    let log = update_transit(&[(1, 4, 2.5), (7, 3, -1.0), (8, 5, 0.5), (9, 1, -0.5)]);
    assert_eq!(
        log,
        [
            "get 3",
            "item 3 full 10",
            "get 4",
            "item 4 full 4294967293",
            "get 5",
            "item 5 full 2",
            "get 6",
            "item 6 full 0",
        ]
    );
}
