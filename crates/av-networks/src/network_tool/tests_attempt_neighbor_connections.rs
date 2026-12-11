//! Covers the drag geometry, the border and city checks, the cell checks, and the type switch (types 3 and 10 return false; types 2, 6 and 12 use the driving side). Connections are recorded in two ways.
use super::*;
use crate::fakes::Val;
use crate::fakes::{FakeNeighborConnectionInterface, FakeNeighborsSimulatorInterface, FakeRegionalCityInterface};
use av_iface::prelude::ctx;

/// `DrawNetworkLine` (slot 18): the ends and the dragged steps/cells it leaves.
struct Line {
    p1: GridPoint<u32>,
    steps: Vec<DraggedStep>,
    cells: Vec<GridPoint<u32>>,
}
impl NetworkToolHooks for Line {
    fn draw_network_line(
        &self,
        t: &NetworkTool,
        p0: &mut GridPoint<u32>,
        p1: &mut GridPoint<u32>,
        _b: bool,
        _ty: u32,
    ) -> bool {
        *p1 = self.p1;
        let _ = p0;
        *t.dragged_steps.borrow_mut() = self.steps.clone();
        *t.dragged_cells.borrow_mut() = self.cells.clone();
        true
    }
    fn compute_and_store_cell_info(&self, _tool: &NetworkTool, _id: u32) -> bool {
        false
    }
}

struct Side(bool);
impl av_win::controls::value_support::LanguageUtility for Side {
    fn make_money_string(&self, _v: i64, _o: &mut String, _s: Option<&str>) -> bool {
        unreachable!()
    }
    fn make_number_string(&self, _v: i64, _o: &mut String) -> bool {
        unreachable!()
    }
    fn get_language_road_driving_side(&self) -> bool {
        self.0
    }
}

fn pt(x: u32, y: u32) -> GridPoint<u32> {
    GridPoint { x, y }
}

/// A straight drag down to the z = 0 border (dir 1, kNext (0, -1)) over three cells
/// that carry `types`.
fn tool(ty: u32, f1c: u32, f20: u32, types: u32) -> NetworkTool {
    with_s_network_type_ids(|ids| {
        ids[ty as usize].pen_width = f1c;
        ids[ty as usize].pen_height = f20;
    });
    let t = NetworkTool::blank();
    t.store_network_type(ty);
    t.store_cell_count_x(64);
    t.store_cell_count_z(64);
    t.store_drag_direction(2);
    t.store_total_step_count(3);
    t.store_straight_step_count(3);
    *t.anchor_points.borrow_mut() = vec![pt(10, 2), pt(10, 0)];
    t.set_hooks(Rc::new(Line {
        p1: pt(10, 0),
        steps: vec![DraggedStep { first: 0, last: 2, kind: 0 }],
        cells: vec![pt(10, 2), pt(10, 1), pt(10, 0)],
    }));
    for z in 0..3u32 {
        t.world_cache.borrow_mut().create_cell(0xA | z << 16).words_00[2] = types;
    }
    t
}

fn ns() -> Rc<FakeNeighborsSimulatorInterface> {
    let f = FakeNeighborsSimulatorInterface::new("ns");
    ctx().set_neighbors_sim(Some(f.clone() as Rc<dyn NeighborsSimulatorInterface>));
    f
}

#[test]
fn straight_drag_records_one_connection_per_cell() {
    let n = ns();
    let t = tool(0, 1, 1, 1);
    assert!(t.attempt_neighbor_connections(true, 0));
    // One FindConnection(type 2, x, -1) per cell: the drag leaves through z = -1.
    assert_eq!(n.count("FindConnection"), 3);
    let c = t.neighbor_connections.borrow().clone();
    let mk = |z: u32, f14: u8| NeighborConnection {
        cell_id: 0xA | z << 16,
        edge_mask: 0x200,
        x: 10,
        z: u32::MAX,
        connection_type: 2,
        side_flag: f14,
    };
    assert_eq!(c, vec![mk(2, 0), mk(1, 1), mk(0, 1)]);
    let m = t.neighbor_edge_marks.borrow().clone();
    assert_eq!(m.len(), 3);
    assert_eq!(m[1], NeighborEdgeMark { cell: 0xA | 1 << 16, edges: 0x200, connection_rest: [10, u32::MAX, 2, 1] });
    ctx().set_neighbors_sim(None);
}

#[test]
fn early_failures() {
    let n = ns();
    // DrawNetworkLine leaves the two ends equal.
    let t = tool(0, 1, 1, 1);
    *t.anchor_points.borrow_mut() = vec![pt(10, 0), pt(10, 0)];
    assert!(!t.attempt_neighbor_connections(true, 0));
    // The cell past the end is inside the city.
    let t = tool(0, 1, 1, 1);
    t.set_hooks(Rc::new(Line {
        p1: pt(10, 5),
        steps: vec![DraggedStep { first: 0, last: 0, kind: 0 }],
        cells: vec![pt(10, 5)],
    }));
    assert!(!t.attempt_neighbor_connections(true, 0));
    // A cell without the tool's type.
    let t = tool(0, 1, 1, 2);
    assert!(!t.attempt_neighbor_connections(true, 0));
    // An existing connection on the border.
    let t = tool(0, 1, 1, 1);
    let conn = FakeNeighborConnectionInterface::new("conn");
    n.push("FindConnection", Val::obj(conn as Rc<dyn NeighborConnectionInterface>));
    assert!(!t.attempt_neighbor_connections(true, 0));
    // Types 3 and 10 never connect.
    let t = tool(3, 1, 1, 8);
    assert!(!t.attempt_neighbor_connections(true, 3));
    assert!(t.neighbor_connections.borrow().is_empty());
    // No SL::spNeighborsSim.
    ctx().set_neighbors_sim(None);
    let t = tool(0, 1, 1, 1);
    assert!(!t.attempt_neighbor_connections(true, 0));
}

#[test]
fn edge_condition_conflict_and_override() {
    let _n = ns();
    let set = |t: &NetworkTool, k: usize, v: i32| {
        let mut wc = t.world_cache.borrow_mut();
        let c = wc.get_cell(10).unwrap();
        c.neighborhood_54 = TileNeighborhoodCompact(0x100);
        c.neighborhoods[k] = TileNeighborhoodCompact(v);
    };
    // Another value on the edge than the mask's byte (2): false, override or not.
    let t = tool(0, 1, 1, 1);
    set(&t, 1, 0x300);
    with_s_override_matrix(|m| m[0] = 1 << 1);
    assert!(!t.attempt_neighbor_connections(true, 0));
    // The same byte on rail (priority 5 > road's 3): false unless the override matrix allows it.
    with_s_override_matrix(|m| m[0] = 0);
    let t = tool(0, 1, 1, 1);
    set(&t, 1, 0x200);
    assert!(!t.attempt_neighbor_connections(true, 0));
    with_s_override_matrix(|m| m[0] = 1 << 1);
    let t = tool(0, 1, 1, 1);
    set(&t, 1, 0x200);
    assert!(t.attempt_neighbor_connections(true, 0));
    with_s_override_matrix(|m| m[0] = 0);
    // The same byte on a lower-priority type (street, 2) passes.
    let t = tool(0, 1, 1, 1);
    set(&t, 3, 0x200);
    assert!(t.attempt_neighbor_connections(true, 0));
    ctx().set_neighbors_sim(None);
}

#[test]
fn bent_drag_records_the_border_cell() {
    let _n = ns();
    let t = tool(0, 1, 1, 1);
    // On a bent drag, the offset value minus twice the direction is zero, which is below 5. The mask bits `3 << 8` are set, recording one connection for the clamped border cell (z from -1 to 0).
    t.store_straight_step_count(1);
    t.store_drag_direction_after_straight(2);
    assert!(t.attempt_neighbor_connections(true, 0));
    let c = t.neighbor_connections.borrow().clone();
    assert_eq!(
        c,
        vec![NeighborConnection {
            cell_id: 10,
            edge_mask: 0x300,
            x: 10,
            z: u32::MAX,
            connection_type: 2,
            side_flag: 0
        }]
    );
    assert_eq!(t.neighbor_edge_marks.borrow().len(), 1);
    // A bent drag needs `straight_step_count`...
    let t = tool(0, 1, 2, 1);
    t.store_straight_step_count(1);
    assert!(!t.attempt_neighbor_connections(true, 0));
    ctx().set_neighbors_sim(None);
}

#[test]
fn grouped_types_need_the_same_city_at_both_ends() {
    let n = ns();
    let a = FakeRegionalCityInterface::new("a");
    let b = FakeRegionalCityInterface::new("b");
    // Straight, dir 1 (odd): FindCityOnOtherSideOfConnection(first.x, -1) and (last.x, -1).
    let t = tool(0, 2, 1, 1);
    n.push("FindCityOnOtherSideOfConnection", Val::obj(a.clone() as Rc<dyn RegionalCityInterface>));
    n.push("FindCityOnOtherSideOfConnection", Val::obj(b.clone() as Rc<dyn RegionalCityInterface>));
    assert!(!t.attempt_neighbor_connections(true, 0));
    let t = tool(0, 2, 1, 1);
    n.push("FindCityOnOtherSideOfConnection", Val::obj(a.clone() as Rc<dyn RegionalCityInterface>));
    n.push("FindCityOnOtherSideOfConnection", Val::obj(a.clone() as Rc<dyn RegionalCityInterface>));
    assert!(t.attempt_neighbor_connections(true, 0));
    assert_eq!(n.count("FindCityOnOtherSideOfConnection"), 4);
    // On a straight drag, the offset field of 32 is at least 2, so the check fails only through the connection mask bits. The `2 << 8` value has none of those bits set.
    let t = tool(0, 1, 2, 1);
    assert!(t.attempt_neighbor_connections(true, 0));
    ctx().set_neighbors_sim(None);
}

#[test]
fn driving_side_sets_the_one_way_flag() {
    let _n = ns();
    for (side, first) in [(false, 0u8), (true, 1)] {
        av_win::controls::value_support::set_language_utility(Some(Rc::new(Side(side))));
        let t = tool(2, 1, 1, 4);
        assert!(t.attempt_neighbor_connections(true, 2));
        let f: Vec<u8> = t.neighbor_connections.borrow().iter().map(|c| c.side_flag).collect();
        // v21 == -1: without the driving side (v21 != -1) & (v20 != w) = 0; with it, 1.
        assert_eq!(f, vec![first, first ^ 1, first ^ 1]);
        assert!(t.neighbor_connections.borrow().iter().all(|c| c.connection_type == 3));
    }
    av_win::controls::value_support::set_language_utility(None);
    ctx().set_neighbors_sim(None);
}
