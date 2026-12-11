//! Rebasing the connections of a transplanted tile and dropping the seams between merged tiles. No city or region
//! is needed: only the connection and deal lists change.
use super::*;

fn conn_at(ty: i32, x: i32, z: i32) -> Rc<NeighborConnection> {
    let c = NeighborConnection::new();
    c.type_.set(ty);
    c.cell.set((x, z));
    c.region_cell.set((9, 9));
    c
}

fn cells(sim: &NeighborsSimulator) -> Vec<(i32, i32)> {
    sim.connections
        .borrow()
        .iter()
        .map(|c| {
            let (mut x, mut z) = (0, 0);
            c.get_connection_cell(&mut x, &mut z);
            (x, z)
        })
        .collect()
}

/// Behaviour: only a cell with one coordinate just outside the city and the other inside it is on the outer ring.
#[test]
fn the_outer_ring_is_one_cell_outside_the_city() {
    for (x, z, outer) in [
        (-1, 0, true),
        (-1, 511, true),
        (512, 300, true),
        (10, -1, true),
        (10, 512, true),
        (-1, -1, false),
        (512, 512, false),
        (-1, 512, false),
        (255, 100, false),
        (256, 100, false),
        (100, 255, false),
        (-2, 10, false),
        (513, 10, false),
    ] {
        assert_eq!(is_outer_edge_connection_cell(x, z, 512, 512), outer, "({x}, {z})");
    }
}

/// Behaviour: of the four 256-cell tiles of a giant city, only the connections on its outside stay, shifted by the
/// tile's offset; the ones that meet the other tiles are dropped.
#[test]
fn inner_seam_connections_go_and_outer_edge_ones_rebase() {
    let sim = NeighborsSimulator::new();
    // The south-east tile at (256, 256): its west and north edges are seams, its east and south edges are outside.
    let tile = [
        conn_at(1, -1, 10),  // west seam -> (255, 266), inner
        conn_at(2, 10, -1),  // north seam -> (266, 255), inner
        conn_at(3, 256, 40), // east edge -> (512, 296), outer
        conn_at(4, 40, 256), // south edge -> (296, 512), outer
    ];
    assert_eq!(sim.rebase_neighbor_connections(&tile, 256, 256, 512, 512), 2);
    assert_eq!(cells(&sim), [(512, 296), (296, 512)]);
    let types: Vec<i32> = sim.connections.borrow().iter().map(|c| c.get_type()).collect();
    assert_eq!(types, [3, 4]);
    // The region cell is left for the caller.
    let (mut rx, mut rz) = (0, 0);
    sim.connections.borrow()[0].get_region_cell_on_other_side_of_connection(&mut rx, &mut rz);
    assert_eq!((rx, rz), (9, 9));
}

/// Behaviour: the north-west tile keeps its west and north edges untouched (offset 0) and loses east and south.
#[test]
fn the_tile_at_the_origin_keeps_its_west_and_north_edges() {
    let sim = NeighborsSimulator::new();
    let tile = [conn_at(1, -1, 10), conn_at(2, 10, -1), conn_at(3, 256, 40), conn_at(4, 40, 256)];
    assert_eq!(sim.rebase_neighbor_connections(&tile, 0, 0, 512, 512), 2);
    assert_eq!(cells(&sim), [(-1, 10), (10, -1)]);
}

/// Behaviour: a list already holding seam connections is cleaned without touching the outer ones.
#[test]
fn remove_inner_seam_connections_keeps_the_ring() {
    let sim = NeighborsSimulator::new();
    for (x, z) in [(-1, 5), (255, 100), (256, 100), (300, 512), (512, 7), (7, 255)] {
        sim.connections.borrow_mut().push(conn_at(1, x, z));
    }
    assert_eq!(sim.remove_inner_seam_connections(512, 512), 3);
    assert_eq!(cells(&sim), [(-1, 5), (300, 512), (512, 7)]);
}

fn deal(city: (i32, i32), other: (i32, i32)) -> Rc<dyn NeighborDealInterface> {
    let d = NeighborDeal::new();
    d.city_cell.set(city);
    d.other_cell.set(other);
    d
}

/// Behaviour: deals between two cities of the merged 2 x 2 block go; a deal with a city outside the block stays.
#[test]
fn deals_between_merged_cities_are_removed() {
    let sim = NeighborsSimulator::new();
    sim.set_local_deals_dirty(0);
    for d in [deal((2, 2), (3, 2)), deal((3, 3), (2, 3)), deal((3, 3), (4, 3)), deal((1, 2), (2, 2))] {
        sim.deals.borrow_mut().push(d);
    }
    assert_eq!(sim.remove_deals_within_region_block((2, 2), (3, 3)), 2);
    assert_eq!(sim.deals.borrow().len(), 2);
    assert_eq!(sim.local_deals_dirty() & 1, 1);
    // Nothing left to remove.
    assert_eq!(sim.remove_deals_within_region_block((2, 2), (3, 3)), 0);
}

#[test]
fn deals_are_left_alone_while_they_are_simulated() {
    let sim = NeighborsSimulator::new();
    sim.deals.borrow_mut().push(deal((2, 2), (3, 2)));
    sim.set_in_simulate_deals(1);
    assert_eq!(sim.remove_deals_within_region_block((2, 2), (3, 3)), 0);
    assert_eq!(sim.deals.borrow().len(), 1);
}
