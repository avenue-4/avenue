//! Neighbor connections: edge geometry, creation and removal on the map, lookups, the connected
//! cities, the trip lists and the save record.

use super::tests_support::*;
use super::*;
use av_testkit::{Msg, RamSegment};

pub(super) const KEY: (u32, u32, u32) = (CLSID_NEIGHBORS_SIMULATOR, 0, 1);

pub(super) fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    seg.register_class(CLSID_NEIGHBOR_CONNECTION, || NeighborConnection::new() as Rc<dyn Serializable>);
    seg
}

fn cell_of(c: &dyn NeighborConnectionInterface) -> (i32, i32) {
    let (mut x, mut z) = (0, 0);
    c.get_connection_cell(&mut x, &mut z);
    (x, z)
}

fn region_cell_of(c: &dyn NeighborConnectionInterface) -> (i32, i32) {
    let (mut x, mut z) = (0, 0);
    c.get_region_cell_on_other_side_of_connection(&mut x, &mut z);
    (x, z)
}

/// Behaviour: the source cells of a neighbour connection at (x, z) are the one-cell rectangle (x, z)-(x, z). Why: the path finder starts a neighbour trip from this rectangle; a second corner of (0, 0) spans the map's origin and finds no start cell.
#[test]
fn the_source_cells_of_a_connection_are_its_own_cell_in_both_corners() {
    let conn = NeighborConnection::new();
    conn.cell.set((-1, 17));
    let r = TrafficSource::get_source_cells(&*conn);
    assert_eq!((r.x1, r.y1, r.x2, r.y2), (-1, 17, -1, 17));
}

/// Behaviour: a connection cell is valid only when exactly one coordinate is on the border ring (-1 or the city's cell count). Why: corners and inner cells cannot lead to a single neighbour.
#[test]
fn a_connection_cell_lies_on_exactly_one_edge() {
    let w = World::new();
    let city = as_city(&w.here);
    for (x, z, valid) in [
        (-1, 10, true),
        (64, 10, true),
        (10, -1, true),
        (10, 64, true),
        (-1, -1, false),
        (64, 64, false),
        (-1, 64, false),
        (10, 10, false),
        (0, 0, false),
    ] {
        assert_eq!(NeighborsSimulator::is_valid_connection_cell(x, z, Some(&city)), valid, "cell ({x}, {z})");
    }
    assert!(NeighborsSimulator::is_valid_connection_cell(-1, 10, None), "no city means the current one");
}

/// Behaviour: the region cell across each edge is the one touching that edge, offset by the 64-cell block the connection is in. Why: a large city touches a different neighbour in each block of its side.
#[test]
fn the_region_cell_across_each_edge_follows_the_64_cell_block() {
    let w = World::new();
    let big = w.add_city((10, 20), (2, 2), true);
    let big = as_city(&big);
    for (cell, region) in [
        ((-1, 10), (9, 20)),
        ((-1, 70), (9, 21)),
        ((10, -1), (10, 19)),
        ((70, -1), (11, 19)),
        ((128, 10), (12, 20)),
        ((128, 70), (12, 21)),
        ((10, 128), (10, 22)),
        ((70, 128), (11, 22)),
    ] {
        let (mut x, mut z) = (0, 0);
        NeighborsSimulator::convert_connection_cell_to_neighboring_region_cell(
            cell.0,
            cell.1,
            &mut x,
            &mut z,
            Some(&big),
        );
        assert_eq!((x, z), region, "connection cell {cell:?}");
    }
}

/// Behaviour: a cell inside the city converts to the city's own region position. Why: no edge is crossed, so the original leaves the position as read.
#[test]
fn an_inner_cell_converts_to_the_city_position() {
    let w = World::new();
    let (mut x, mut z) = (0, 0);
    NeighborsSimulator::convert_connection_cell_to_neighboring_region_cell(30, 30, &mut x, &mut z, None);
    assert_eq!((x, z), w.here.pos.get());
}

/// Behaviour: a connection cell outside one edge maps to the border cell next to it, and a corner or inner cell is rejected. Why: the trip simulation starts on the last cell inside the city.
#[test]
fn the_inner_cell_is_the_border_cell_next_to_the_edge() {
    let w = World::new();
    for (cell, inner) in [((-1, 10), (0, 10)), ((64, 10), (63, 10)), ((10, -1), (10, 0)), ((10, 64), (10, 63))] {
        let c = w.connect(1, cell, (0, 0));
        let (mut x, mut z) = (-7, -7);
        assert!(c.get_connection_inner_cell(&mut x, &mut z), "{cell:?}");
        assert_eq!((x, z), inner, "{cell:?}");
    }
    for cell in [(-1, -1), (64, 64), (10, 10)] {
        let c = w.connect(1, cell, (0, 0));
        let (mut x, mut z) = (-7, -7);
        assert!(!c.get_connection_inner_cell(&mut x, &mut z), "{cell:?}");
        assert_eq!((x, z), (-7, -7), "the outputs are left alone");
    }
}

/// Behaviour: a connection starts active and unvisited, and the two flags are independent. Why: the original keeps "inactive" and "visited" as separate bits of one byte, both clear in a new object.
#[test]
fn the_active_and_visited_flags_are_independent() {
    let c = NeighborConnection::new();
    assert!(c.get_is_active());
    assert!(!c.get_visited_this_cycle());
    c.set_is_active(false);
    c.set_visited_this_cycle(true);
    assert!(!c.get_is_active() && c.get_visited_this_cycle());
    c.set_visited_this_cycle(false);
    assert!(!c.get_is_active() && !c.get_visited_this_cycle());
    c.set_is_active(true);
    assert!(c.get_is_active());
    assert_eq!(c.state_flags.get(), 0);
}

/// Behaviour: a mapped neighbour cell is the mirror of the connection cell in the city across each edge. Why: both cities must describe the same road crossing in their own coordinates.
#[test]
fn the_cell_in_the_neighbour_mirrors_the_connection_cell() {
    let w = World::new();
    w.west();
    w.add_city((5, 4), (1, 1), true);
    w.add_city((4, 3), (1, 1), true);
    w.add_city((4, 5), (1, 1), true);
    for (cell, region, mirrored) in [
        ((-1, 10), (3, 4), (64, 10)),
        ((64, 10), (5, 4), (-1, 10)),
        ((10, -1), (4, 3), (10, 64)),
        ((10, 64), (4, 5), (10, -1)),
    ] {
        let (mut rx, mut rz, mut nx, mut nz) = (0, 0, 0, 0);
        let mut other = None;
        assert!(NeighborsSimulator::convert_connection_cell_to_neighbor_cell(
            cell.0, cell.1, &mut rx, &mut rz, &mut other, &mut nx, &mut nz
        ));
        assert!(other.is_some());
        assert_eq!(((rx, rz), (nx, nz)), (region, mirrored), "{cell:?}");
    }
}

/// Behaviour: in a neighbour twice the size, the mirrored cell is offset by the blocks between the neighbour's origin and the touched region cell. Why: city coordinates are relative to each city's own corner.
#[test]
fn the_cell_in_a_large_neighbour_counts_from_its_own_corner() {
    let w = World::new();
    w.add_city((2, 3), (2, 2), true);
    let (mut rx, mut rz, mut nx, mut nz) = (0, 0, 0, 0);
    let mut other = None;
    assert!(NeighborsSimulator::convert_connection_cell_to_neighbor_cell(
        -1, 10, &mut rx, &mut rz, &mut other, &mut nx, &mut nz
    ));
    assert_eq!((nx, nz), (128, 74));
}

/// Behaviour: with no city across the edge the conversion fails and returns no city. Why: the region edge has nothing to connect to.
#[test]
fn converting_towards_an_empty_region_cell_fails() {
    let _w = World::new();
    let (mut rx, mut rz, mut nx, mut nz) = (0, 0, 9, 9);
    let mut other = None;
    assert!(!NeighborsSimulator::convert_connection_cell_to_neighbor_cell(
        -1, 10, &mut rx, &mut rz, &mut other, &mut nx, &mut nz
    ));
    assert!(other.is_none());
    assert_eq!((nx, nz), (0, 0));
}

/// Behaviour: a neighbour's border cell converts back to this city's connection cell, and a neighbour cell that does not touch this city is refused. Why: the inverse conversion only answers for the current city.
#[test]
fn a_neighbour_cell_converts_back_only_when_it_touches_this_city() {
    let w = World::new();
    let west = w.west();
    let (mut x, mut z) = (7, 7);
    assert!(NeighborsSimulator::convert_neighbor_cell_to_connection_cell(&*as_city(&west), 64, 10, &mut x, &mut z));
    assert_eq!((x, z), (-1, 10));
    assert!(!NeighborsSimulator::convert_neighbor_cell_to_connection_cell(&*as_city(&west), -1, 10, &mut x, &mut z));
    assert_eq!((x, z), (0, 0));
}

/// Behaviour: building a connection stores it with the region cell across the edge, tells the city there, and posts the created message with type and cell. Why: both cities and the UI must learn about the crossing.
#[test]
fn creating_a_connection_records_it_and_tells_the_neighbour() {
    let w = World::new();
    let west = w.west();
    assert!(!w.sim.create_connection(conn_type(1), -1, 10, false), "false for a new connection");
    let c = w.sim.find_connection(conn_type(1), -1, 10).expect("stored");
    assert_eq!((c.get_type(), cell_of(&*c), region_cell_of(&*c)), (1, (-1, 10), (3, 4)));
    assert_eq!(*west.symmetric.borrow(), vec![(1, true)]);
    let m = w.messages.of(MSG_CONNECTION_CREATED);
    assert_eq!(m.len(), 1);
    assert_eq!((m[0].get_data(1), m[0].get_data(2), m[0].get_data(3)), (1, u64::from(u32::MAX), 10));
}

/// Behaviour: building the same connection twice keeps one. Why: the original returns early when the type and cell already exist.
#[test]
fn creating_an_existing_connection_does_nothing() {
    let w = World::new();
    w.sim.create_connection(conn_type(1), -1, 10, false);
    assert!(w.sim.create_connection(conn_type(1), -1, 10, false));
    assert_eq!(w.sim.connections.borrow().len(), 1);
    assert_eq!(w.props.added.get(), 1);
    w.sim.create_connection(conn_type(3), -1, 10, false);
    assert_eq!(w.sim.connections.borrow().len(), 2, "another type at the same cell is its own connection");
}

/// Behaviour: the sign prop stands on the first cell inside the city, turned according to the edge and the side flag. Why: the original picks the orientation per edge so the sign faces the road.
#[test]
fn the_connection_prop_faces_its_edge() {
    for (cell, side, orientation, inner) in [
        ((-1, 10), false, 3, (0, 10)),
        ((-1, 10), true, 1, (0, 10)),
        ((10, -1), false, 0, (10, 0)),
        ((10, -1), true, 2, (10, 0)),
        ((10, 64), false, 2, (10, 63)),
        ((10, 64), true, 0, (10, 63)),
        ((64, 10), false, 1, (63, 10)),
        ((64, 10), true, 3, (63, 10)),
    ] {
        let w = World::new();
        w.terrain.altitude.set(100.0);
        w.sim.create_connection(conn_type(1), cell.0, cell.1, side);
        let created = w.props.created.borrow();
        let (id, prop) = &created[0];
        assert_eq!(*id, 0x29f1_0000);
        assert_eq!(prop.orientation.get(), orientation, "{cell:?} {side}");
        let x = (inner.0.to_f32_lossy() + 0.5) * 16.0;
        let z = (inner.1.to_f32_lossy() + 0.5) * 16.0;
        assert_eq!(prop.occupant.position.get(), [x, 100.0, z], "{cell:?}");
        assert_eq!(prop.occupant.holder.number(PROP_CONNECTION_MARKER), Some(1.0));
    }
}

/// Behaviour: the elevated connection types 3, 7 and 11 raise the sign by 15.5 m, and type 9 has no sign at all. Why: those crossings run above the ground, and type 9 draws nothing.
#[test]
fn elevated_types_raise_the_sign_and_type_nine_has_none() {
    for (ty, height) in [(1, 100.0_f32), (3, 115.5), (7, 115.5), (11, 115.5), (12, 100.0)] {
        let w = World::new();
        w.terrain.altitude.set(100.0);
        w.sim.create_connection(conn_type(ty), -1, 10, false);
        assert_eq!(w.props.created.borrow()[0].1.occupant.position.get()[1], height, "type {ty}");
    }
    let w = World::new();
    w.sim.create_connection(conn_type(9), -1, 10, false);
    assert!(w.props.created.borrow().is_empty());
    assert_eq!(w.sim.connections.borrow().len(), 1);
}

/// Behaviour: types 5 and 6 add two more marker properties to their sign. Why: the original tags those crossings so their sign variant differs.
#[test]
fn water_and_sixth_type_signs_carry_extra_properties() {
    for (ty, present, absent) in [(5, 0xcaa4_5672_u32, 0xcaa4_5671_u32), (6, 0xcaa4_5671, 0xcaa4_5672)] {
        let w = World::new();
        w.sim.create_connection(conn_type(ty), -1, 10, false);
        let holder = w.props.created.borrow()[0].1.occupant.holder.clone();
        assert!(holder.number(0xcaa4_5670).is_some() && holder.number(present).is_some(), "type {ty}");
        assert!(holder.number(absent).is_none(), "type {ty}");
    }
}

/// Behaviour: deleting a connection removes it, tells the neighbour, removes only the marker props on the inner cell, and posts the deleted message. Why: other props on that cell must survive.
#[test]
fn deleting_a_connection_removes_the_sign_and_tells_the_neighbour() {
    let w = World::new();
    let west = w.west();
    w.connect(1, (-1, 10), (3, 4));
    w.props.existing.borrow_mut().extend([Occupant::prop_at(true, 0, 10), Occupant::prop_at(false, 0, 10)]);
    w.sim.delete_connection(conn_type(1), -1, 10);
    assert!(w.sim.connections.borrow().is_empty());
    assert_eq!(*west.symmetric.borrow(), vec![(1, false)]);
    assert_eq!(*w.props.queried.borrow(), vec![(0, 10, 0, 10)]);
    assert_eq!(w.props.removed.get(), 1);
    let m = w.messages.of(MSG_CONNECTION_DELETED);
    assert_eq!(m.len(), 1);
    assert_eq!((m[0].get_data(1), m[0].get_data(2), m[0].get_data(3)), (1, u64::from(u32::MAX), 10));
}

/// Behaviour: deleting a type or cell that does not exist changes nothing. Why: the lookup returns null and the original stops there.
#[test]
fn deleting_a_missing_connection_is_a_no_op() {
    let w = World::new();
    w.connect(1, (-1, 10), (3, 4));
    w.sim.delete_connection(conn_type(2), -1, 10);
    w.sim.delete_connection(conn_type(1), -1, 11);
    assert_eq!(w.sim.connections.borrow().len(), 1);
    assert!(w.messages.of(MSG_CONNECTION_DELETED).is_empty());
}

/// Behaviour: deleting all connections of a type keeps the others, in order. Why: used when one network kind is removed from the city.
#[test]
fn deleting_all_of_a_type_keeps_the_rest() {
    let w = World::new();
    w.connect(1, (-1, 1), (3, 4));
    w.connect(4, (-1, 2), (3, 4));
    w.connect(1, (-1, 3), (3, 4));
    w.connect(5, (-1, 4), (3, 4));
    w.sim.delete_all_connections_of_type(conn_type(1));
    let kept: Vec<i32> = w.sim.connections.borrow().iter().map(|c| c.get_type()).collect();
    assert_eq!(kept, vec![4, 5]);
    assert_eq!(w.messages.of(MSG_CONNECTION_DELETED).len(), 2);
}

/// Behaviour: bulldozing a network piece on the border deletes the connection of its network kind just outside that edge. Why: each network kind has its own connection type.
#[test]
fn a_bulldozed_border_piece_deletes_the_connection_of_its_network() {
    for (network, ty) in [(4, 5), (11, 10), (0, 2), (6, 8), (12, 12), (2, 3), (7, 6), (8, 7), (9, 11), (1, 1)] {
        let w = World::new();
        w.connect(ty, (-1, 10), (3, 4));
        w.sim.delete_occupant_connection(Some(&Occupant::network_at(&[network], 0, 10).occupant()));
        assert!(w.sim.connections.borrow().is_empty(), "network {network} -> connection type {ty}");
    }
}

/// Behaviour: a corner piece deletes the connections on both edges, the far edges count too, and an interior piece deletes nothing. Why: a corner cell touches two neighbours.
#[test]
fn corner_far_edge_and_interior_pieces() {
    let w = World::new();
    w.connect(1, (-1, 0), (3, 4));
    w.connect(1, (0, -1), (4, 3));
    w.connect(1, (64, 63), (5, 4));
    w.connect(1, (63, 64), (4, 5));
    w.connect(1, (-1, 30), (3, 4));
    w.sim.delete_occupant_connection(Some(&Occupant::network_at(&[1], 30, 30).occupant()));
    assert_eq!(w.sim.connections.borrow().len(), 5);
    w.sim.delete_occupant_connection(Some(&Occupant::network_at(&[1], 0, 0).occupant()));
    assert_eq!(w.sim.connections.borrow().len(), 3);
    w.sim.delete_occupant_connection(Some(&Occupant::network_at(&[1], 63, 63).occupant()));
    let left: Vec<(i32, i32)> = w.sim.connections.borrow().iter().map(|c| cell_of(&**c)).collect();
    assert_eq!(left, vec![(-1, 30)]);
}

/// Behaviour: a power pole on the border deletes the power line connection (type 4); other occupants delete nothing. Why: poles carry no network kinds, so the original fixes the type.
#[test]
fn a_power_pole_deletes_the_power_connection() {
    let w = World::new();
    w.connect(4, (-1, 10), (3, 4));
    w.sim.delete_occupant_connection(Some(&Occupant::prop_at(false, 0, 10).occupant()));
    assert_eq!(w.sim.connections.borrow().len(), 1);
    w.sim.delete_occupant_connection(Some(&Occupant::pole_at(false, 0, 10).occupant()));
    assert!(w.sim.connections.borrow().is_empty());
}

/// Behaviour: the removed-occupant message deletes the connection of a real pole but not of a preview pole. Why: dragging a power line preview must not break the existing crossing.
#[test]
fn only_a_real_pole_removal_message_deletes_the_connection() {
    let w = World::new();
    w.connect(4, (-1, 10), (3, 4));
    for (preview, left) in [(true, 1), (false, 0)] {
        let pole = Occupant::pole_at(preview, 0, 10);
        let _keep = pole.occupant();
        let m = Msg::new().unknown(pole.occupant()).message(<msg::OccupantRemoved as MessageId>::ID);
        assert!(w.sim.do_message(&m));
        assert_eq!(w.sim.connections.borrow().len(), left, "preview {preview}");
    }
}

/// Behaviour: a destroyed network piece message deletes its border connection. Why: fires and disasters break crossings as bulldozing does.
#[test]
fn the_destroyed_network_message_deletes_the_connection() {
    let w = World::new();
    w.connect(1, (-1, 10), (3, 4));
    let piece = Occupant::network_at(&[1], 0, 10);
    let m = Msg::new().unknown(piece.occupant()).message(<msg::NetworkOccupantDestroyed as MessageId>::ID);
    assert!(w.sim.do_message(&m));
    assert!(w.sim.connections.borrow().is_empty());
}

/// Behaviour: after terrain editing, the sign props of connections inside the edited rectangle move to the new surface height, raised for elevated types; connections outside are untouched. Why: signs must not float or sink.
#[test]
fn terrain_edits_move_the_signs_in_the_edited_rectangle() {
    for (ty, height) in [(2, 80.0_f32), (3, 95.5)] {
        let w = World::new();
        w.terrain.surface.set(80.0);
        w.connect(ty, (-1, 10), (3, 4));
        w.connect(ty, (-1, 40), (3, 4));
        let sign = Occupant::prop_at(true, 0, 10);
        let other = Occupant::prop_at(false, 0, 10);
        w.props.existing.borrow_mut().extend([sign.clone(), other.clone()]);
        // Columns 0..=0 and rows 10..=10: each span packs (start + 1) high and the end low.
        let m = Msg::new()
            .data(1, u64::from(1_u32 << 16))
            .data(2, u64::from((0xb_u32 << 16) | 0xa))
            .message(<msg::TerrainEditA as MessageId>::ID);
        assert!(w.sim.do_message(&m));
        assert_eq!(sign.position.get(), [8.0, height, 168.0], "type {ty}");
        assert_eq!(other.position.get()[1], 0.0);
        assert_eq!(w.occupants.moved.get(), 1);
        assert_eq!(*w.props.queried.borrow(), vec![(0, 10, 0, 10)]);
    }
}

/// Behaviour: lookups need type and cell to match, and per-type lists keep the list order. Why: several networks may cross the border at one cell.
#[test]
fn connections_are_found_by_type_and_cell() {
    let w = World::new();
    w.connect(1, (-1, 10), (3, 4));
    w.connect(4, (-1, 10), (3, 4));
    w.connect(1, (-1, 20), (3, 4));
    assert!(w.sim.has_connection(conn_type(4), -1, 10));
    assert!(!w.sim.has_connection(conn_type(4), -1, 20));
    let mut out = Vec::new();
    w.sim.get_connections_of_type(conn_type(1), &mut out);
    assert_eq!(out.iter().map(|c| cell_of(&**c)).collect::<Vec<_>>(), vec![(-1, 10), (-1, 20)]);
    w.sim.get_all_connections(&mut out);
    assert_eq!(out.len(), 3);
    w.sim.get_connections_of_type(conn_type(7), &mut out);
    assert!(out.is_empty(), "the output is replaced");
}

/// Behaviour: connections to a city are selected by the city across their region cell, and the unvisited search skips visited ones. Why: the traffic and deal code work per neighbour.
#[test]
fn connections_are_selected_by_the_city_across() {
    let w = World::new();
    let west = w.west();
    let east = w.add_city((5, 4), (1, 1), true);
    let first = w.connect(1, (-1, 10), (3, 4));
    w.connect(1, (64, 10), (5, 4));
    w.connect(1, (-1, 20), (3, 4));
    let west = as_city(&west);
    let mut out = Vec::new();
    w.sim.get_connections_to_city(Some(&west), &mut out);
    assert_eq!(out.len(), 2);
    w.sim.get_connections_of_type_to_city(conn_type(1), Some(&as_city(&east)), &mut out);
    assert_eq!(out.len(), 1);
    first.set_visited_this_cycle(true);
    let found = w.sim.find_unvisited_connection(conn_type(1), Some(&west)).expect("the second west one");
    assert_eq!(cell_of(&*found), (-1, 20));
}

/// Behaviour: adjacent cities are those along the four sides (not the corners), listed once each, and only established ones unless asked for all. Why: corner cities share no border to cross.
#[test]
fn adjacent_cities_share_a_side() {
    let w = World::new();
    w.west();
    w.add_city((5, 4), (1, 2), true);
    w.add_city((4, 3), (1, 1), false);
    w.add_city((3, 3), (1, 1), true);
    w.add_city((5, 6), (1, 1), true);
    let mut out = Vec::new();
    w.sim.get_adjacent_cities(&mut out, false);
    assert_eq!(out.len(), 2);
    w.sim.get_adjacent_cities(&mut out, true);
    assert_eq!(out.len(), 3);
}

/// Behaviour: connected cities come from transport connections only (types 1-3 and 6-12), once each, established unless asked for all. Why: power and water lines (types 4, 5) do not let sims travel.
#[test]
fn connected_cities_need_a_transport_connection() {
    for ty in 0..14 {
        let w = World::new();
        w.west();
        w.connect(ty, (-1, 10), (3, 4));
        w.connect(ty, (-1, 20), (3, 4));
        let mut out = Vec::new();
        w.sim.get_connected_cities(&mut out, false);
        let expected = usize::from(matches!(ty, 1..=3 | 6..=12));
        assert_eq!(out.len(), expected, "type {ty}");
    }
}

/// Behaviour: all connected cities follow connections of the neighbours too, leave out the current city and, unless asked, unestablished ones (which still pass the search on). Why: the region graph is searched breadth first.
#[test]
fn all_connected_cities_walk_the_region_graph() {
    let w = World::new();
    let west = w.add_city((3, 4), (1, 1), false);
    w.add_city((2, 4), (1, 1), true);
    w.connect(1, (-1, 10), (3, 4));
    for region_cell in [(2, 4), (4, 4)] {
        let c = NeighborConnection::new();
        c.type_.set(1);
        c.region_cell.set(region_cell);
        west.links.borrow_mut().push(c as Rc<dyn NeighborConnectionInterface>);
    }
    let mut out = Vec::new();
    w.sim.get_all_connected_cities(&mut out, true);
    assert_eq!(out.len(), 2);
    w.sim.get_all_connected_cities(&mut out, false);
    assert_eq!(out.len(), 1);
    let (mut x, mut z) = (0, 0);
    out[0].get_position(&mut x, &mut z);
    assert_eq!((x, z), (2, 4));
}

fn trip(count: u32, kind: u8, index: u8, state: u8) -> Rc<TripData> {
    Rc::new(TripData { value_30: count, byte_34: kind, byte_35: index, byte_37: state, ..Default::default() })
}

fn counts(c: &NeighborConnection) -> Vec<(u32, u8, u8, u8, u8)> {
    c.get_trip_data_list().borrow().iter().map(|t| (t.value_30, t.byte_34, t.byte_35, t.byte_36, t.byte_37)).collect()
}

/// Behaviour: when the other side sends more travellers than this side holds, the missing number becomes a new trip, or is added to a trip already in state 5. Why: trips crossing the border must match on both sides.
#[test]
fn missing_trips_from_the_other_side_are_added() {
    let w = World::new();
    let west = w.west();
    let c = w.link_west(&west, 2);
    let far = west.far.borrow()[0].clone();
    far.holder.set(PROP_NEIGHBOR_TRIPS_LAST, V::Us(vec![7]));
    far.holder.set(PROP_NEIGHBOR_TRIPS_LAST + 1, V::Us(vec![0, 5]));
    c.get_trip_data_list().borrow_mut().push(trip(2, 1, 1, 5));
    c.update_traffic_volume();
    assert_eq!(counts(&c), vec![(5, 1, 1, 0, 5), (7, 0, 0, 4, 0)]);
}

/// Behaviour: surplus trips are trimmed from the front, and a fully used-up trip is removed. Why: this side must not hold more travellers than the neighbour sends.
#[test]
fn surplus_trips_are_trimmed() {
    let w = World::new();
    let west = w.west();
    let c = w.link_west(&west, 2);
    west.far.borrow()[0].holder.set(PROP_NEIGHBOR_TRIPS_LAST, V::Us(vec![3]));
    c.get_trip_data_list().borrow_mut().extend([trip(4, 0, 0, 5), trip(6, 0, 0, 5)]);
    c.update_traffic_volume();
    assert_eq!(counts(&c), vec![(3, 0, 0, 0, 5)]);
}

/// Behaviour: the volume is recomputed once per dirty flag, and a connection with nothing across drops its trips. Why: the original clears the flag first and clears the list when no partner exists.
#[test]
fn a_connection_without_a_partner_loses_its_trips_once() {
    let w = World::new();
    w.west();
    let c = w.connect(2, (-1, 10), (3, 4));
    c.get_trip_data_list().borrow_mut().push(trip(4, 0, 0, 5));
    c.update_traffic_volume();
    assert!(counts(&c).is_empty());
    c.get_trip_data_list().borrow_mut().push(trip(4, 0, 0, 5));
    c.update_traffic_volume();
    assert_eq!(counts(&c).len(), 1, "not dirty any more");
}

/// Behaviour: a connection's save record is version 1, the type, the four cells and the flag byte, and reads back the same. Why: city saves must stay compatible with the original's layout.
#[test]
fn a_connection_saves_and_reloads() {
    let _w = World::new();
    let a = NeighborConnection::new();
    a.type_.set(7);
    a.cell.set((-1, 63));
    a.region_cell.set((12, 34));
    a.state_flags.set(3);
    let seg = segment();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[..2], &1u16.to_le_bytes());
    assert_eq!(&rec[2..6], &7u32.to_le_bytes());
    assert_eq!(&rec[6..10], &(-1i32).to_le_bytes());
    assert_eq!(&rec[10..14], &63i32.to_le_bytes());
    assert_eq!(&rec[14..18], &12i32.to_le_bytes());
    assert_eq!(&rec[18..22], &34i32.to_le_bytes());
    assert_eq!(rec[22], 3);
    let b = NeighborConnection::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!((b.type_.get(), b.cell.get(), b.region_cell.get(), b.state_flags.get()), (7, (-1, 63), (12, 34), 3));

    let mut bad = rec;
    bad[0] = 2;
    seg.set_record(KEY.0, KEY.1, KEY.2, bad);
    assert!(!seg.read(&*NeighborConnection::new(), KEY.0, KEY.1, KEY.2), "only version 1 is read");
}

/// Behaviour: the simulator saves version 2, the connection count and each connection; reading appends them and ignores other versions. Why: deals live in the region, only crossings belong to the city save.
#[test]
fn the_simulator_saves_only_its_connections() {
    let w = World::new();
    w.connect(1, (-1, 10), (3, 4));
    w.connect(4, (10, -1), (4, 3));
    w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE);
    let seg = segment();
    assert!(seg.write(&*w.sim, KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[..2], &2u16.to_le_bytes());
    assert_eq!(&rec[2..6], &2u32.to_le_bytes());
    let b = NeighborsSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    let read: Vec<(i32, (i32, i32))> = b.connections.borrow().iter().map(|c| (c.get_type(), cell_of(&**c))).collect();
    assert_eq!(read, vec![(1, (-1, 10)), (4, (10, -1))]);
    assert!(b.deals.borrow().is_empty());
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(b.connections.borrow().len(), 4, "reading appends");

    let mut bad = rec;
    bad[0] = 1;
    seg.set_record(KEY.0, KEY.1, KEY.2, bad);
    let c = NeighborsSimulator::new();
    assert!(!seg.read(&*c, KEY.0, KEY.1, KEY.2));
    assert!(c.connections.borrow().is_empty());
}

/// Behaviour: an empty city saves an empty connection list. Why: a new city has no crossings yet.
#[test]
fn an_empty_simulator_saves_a_zero_count() {
    let _w = World::new();
    let seg = segment();
    assert!(seg.write(&*NeighborsSimulator::new(), KEY.0, KEY.1, KEY.2));
    assert_eq!(seg.record(KEY.0, KEY.1, KEY.2).unwrap(), vec![2, 0, 0, 0, 0, 0]);
}
