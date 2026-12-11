//! Guards that keep the network tool from panicking or overflowing on odd drags: too few anchors, a drag whose first cell is blocked (no steps), unpriceable intersections and cost sums beyond `u32`.
use super::*;

struct Line;
impl NetworkToolHooks for Line {
    fn draw_network_line(
        &self,
        _t: &NetworkTool,
        _p0: &mut GridPoint<u32>,
        p1: &mut GridPoint<u32>,
        _b: bool,
        _ty: u32,
    ) -> bool {
        // The line ends on a different cell but leaves no dragged step (blocked first cell).
        *p1 = GridPoint { x: 5, y: 6 };
        true
    }
}

/// Behaviour: with fewer than two anchor points there is no last segment, so no neighbour connection is possible.
/// Why: the index `len - 2` wrapped to a huge value and panicked when a drag started and ended on the same click.
#[test]
fn neighbor_connection_with_fewer_than_two_anchors_is_false() {
    let t = NetworkTool::blank();
    assert!(!t.attempt_neighbor_connections(false, 0));
    t.anchor_points.borrow_mut().push(GridPoint { x: 1, y: 1 });
    assert!(!t.attempt_neighbor_connections(true, 0));
}

/// Behaviour: a drag whose first cell is blocked produces no dragged step and is rejected cleanly.
/// Why: the last step was required to exist and the tool panicked on an edge drag with a blocked first cell.
#[test]
fn neighbor_connection_without_dragged_steps_is_false() {
    let t = NetworkTool::blank();
    t.store_cell_count_x(64);
    t.store_cell_count_z(64);
    *t.anchor_points.borrow_mut() = vec![GridPoint { x: 0, y: 6 }, GridPoint { x: 0, y: 6 }];
    t.set_hooks(Rc::new(Line));
    assert!(t.dragged_steps.borrow().is_empty());
    assert!(!t.attempt_neighbor_connections(false, 0));
}

/// Behaviour: an intersection whose rule is missing from the table makes the solution unaffordable instead of panicking.
/// Why: custom rule sets can leave a rule key unresolved and the cost is asked on every mouse move.
#[test]
fn missing_intersection_rule_costs_the_maximum() {
    let t = NetworkTool::blank();
    t.intersections.borrow_mut().push(Intersection { rule: 0xDEAD_BEEF, ..Default::default() });
    assert_eq!(t.get_cost_of_solution(), u32::MAX);
}

/// Behaviour: the cost saturates instead of wrapping when the base cost and the parts exceed `u32`.
/// Why: a wrapped sum became a tiny cost, or a huge withdrawal after the cast to a signed amount.
#[test]
fn cost_saturates_instead_of_wrapping() {
    let t = NetworkTool::blank();
    t.store_cost_base(u32::MAX - 1);
    t.intersections.borrow_mut().push(Intersection { rule: 0xDEAD_BEEF, ..Default::default() });
    assert_eq!(t.get_cost_of_solution(), u32::MAX);
    t.intersections.borrow_mut().clear();
    assert_eq!(t.get_cost_of_solution(), u32::MAX - 1, "no parts: the base cost alone");
}

/// Behaviour: inserting a puzzle piece whose rule is missing from the table is refused.
/// Why: the hover calls this on every mouse move, so a rule id from a custom rule set must not panic.
#[test]
fn inserting_a_missing_intersection_rule_is_refused() {
    let t = NetworkTool::blank();
    assert!(!t.insert_isolated_highway_intersection(3, 3, 0xDEAD_BEEF, false));
}
