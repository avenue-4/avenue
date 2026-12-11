//! The overridden slots the base's bodies reach through `this` ([`PowerLineToolHooks`]).
use super::*;
use crate::network_tool::DraggedStep;

fn one_step(t: &PowerLineTool) {
    *t.base.dragged_steps.borrow_mut() = vec![DraggedStep { first: 0, last: 1, kind: 0 }];
    *t.base.dragged_cells.borrow_mut() = vec![GridPoint { x: 30, y: 30 }, GridPoint { x: 30, y: 31 }];
    t.base.store_total_step_count(1);
}

/// The constructor installs the power line's override of the placement check, which always
/// returns true (the base implementation returns false). It zeroes two fields and, when there
/// is no pole, another field.
#[test]
fn slot_55_is_the_power_lines() {
    let base = NetworkTool::new(NETWORK_TYPE_POWER_LINE);
    assert!(!base.hooks().do_network_specific_placement(&base, false, false));

    let t = PowerLineTool::new();
    one_step(&t);
    t.st.borrow_mut().line_cell_count = 7;
    t.st.borrow_mut().pole_count = 3;
    t.base.store_valid_step_count(9);
    t.base.store_building(1);
    assert!(t.base.hooks().do_network_specific_placement(&t.base, false, false));
    assert_eq!(
        {
            let st = t.st.borrow();
            (st.line_cell_count, st.pole_count)
        },
        (0, 0)
    );
    assert_eq!(t.base.valid_step_count(), 0, "no pole: +0xdc = 0");
    assert!(t.poles.borrow().is_empty());
}

/// `PlaceNetwork` returns true straight after the override check when that answers true. For a
/// power line the base's tunnel pass (`FindTunnelEnd`, which reads a list of tunnel candidates)
/// never runs, because that list is empty for type 5 whose placement exemplar instance is 0. The
/// panic seen in test T4 came from this path when the override was absent.
#[test]
fn place_network_stops_at_slot_55() {
    let t = PowerLineTool::new();
    one_step(&t);
    assert!(t.base.placement_params.borrow().v90.is_empty());
    t.base.neighbor_edge_marks.borrow_mut().push(crate::network_tool::NeighborEdgeMark::default());
    assert!(t.base.place_network(true, None, false, false, NETWORK_TYPE_POWER_LINE));
    assert_eq!(t.base.building(), 1, "+0x98 = build");
    assert!(t.base.neighbor_edge_marks.borrow().is_empty(), "+0x1e8 = +0x1e0 before slot 55");
    assert_eq!(t.base.valid_step_count(), 0);
}

/// The power line's `ClearCellPreviews`, dispatched through the base's hooks, empties the
/// intersection list, then calls the base's preview Clear.
#[test]
fn slot_16_is_the_power_lines() {
    let t = PowerLineTool::new();
    *t.base.preview.borrow_mut() = Some(Rc::new(RefCell::new(crate::network_preview::NetworkPreview::new())));
    t.preview_intersections.borrow_mut().push(IntersectionInfo::default());
    t.base.hooks().clear_cell_previews(&t.base);
    assert!(t.preview_intersections.borrow().is_empty());
}

/// Without the tool (dropped), the hooks fall back to the base's bodies.
#[test]
fn hooks_without_the_tool_are_the_bases() {
    let base = NetworkTool::new(NETWORK_TYPE_POWER_LINE);
    let h = PowerLineToolHooks { tool: Weak::new() };
    use crate::network_tool::NetworkToolHooks;
    assert!(!h.do_network_specific_placement(&base, true, true));
}

/// Behaviour: clearing previews with an intersection that has a first pole but no second pole does not panic.
/// Why: Escape during a power line drag over another line left half-filled intersection records and the clear required both poles.
#[test]
fn clear_previews_with_half_filled_intersection_does_not_panic() {
    let t = PowerLineTool::new();
    *t.base.preview.borrow_mut() = Some(Rc::new(RefCell::new(crate::network_preview::NetworkPreview::new())));
    let pole: Rc<dyn PowerPoleOccupantInterface> = PowerPoleOccupant::new();
    t.preview_intersections.borrow_mut().push(IntersectionInfo { a: Some(pole), ..Default::default() });
    t.clear_cell_previews();
    assert!(t.preview_intersections.borrow().is_empty());
}
