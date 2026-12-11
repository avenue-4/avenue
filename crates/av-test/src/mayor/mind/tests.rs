use super::*;

/// R and C lots (`zone - 1 <= 5`) look only at the edge they face; other lots check all four edges.
/// Edge bits: 1 north, 2 east, 4 south, 8 west.
#[test]
fn frontage_follows_calculate_road_access() {
    let mut m = Mind::flat(16, 16, 10.0);
    for x in 0..16 {
        m.cell_mut(x, 5).net = STREET;
    }
    let lot = Rect::new(4, 6, 5, 8);
    assert!(m.has_frontage(&lot, 0, 1), "R facing north onto the street");
    assert!(!m.has_frontage(&lot, 2, 1), "R facing south: the street behind it does not count");
    assert!(m.has_frontage(&lot, 2, 15), "a plopped lot takes any edge");
    // A highway or a rail line is no access (0x449 has neither bit 2 nor bit 1).
    for x in 0..16 {
        m.cell_mut(x, 5).net = HIGHWAY | RAIL;
    }
    assert!(!m.has_frontage(&lot, 0, 1));
    assert!(!m.has_frontage(&lot, 0, 15));
}

/// Zoned cells look at the neighbourhood of their point with a range of 2, so two zones two cells apart share one wire component and a line bridges a wider gap.
/// The power grid is grown as a component over the wires.
#[test]
fn wires_spread_from_zones_lines_and_lots() {
    let mut m = Mind::flat(40, 10, 10.0);
    m.cell_mut(5, 5).zone = 1;
    m.cell_mut(10, 5).zone = 1;
    let lab = m.wire_components();
    assert_eq!(lab[m.idx(5, 5)], lab[m.idx(10, 5)], "gap of 4 cells: the neighbourhoods touch");
    m.cell_mut(30, 5).zone = 8;
    let lab = m.wire_components();
    assert_ne!(lab[m.idx(5, 5)], lab[m.idx(30, 5)]);
    for x in 14..27 {
        m.cell_mut(x, 5).net = POWERLINE;
    }
    let lab = m.wire_components();
    assert_eq!(lab[m.idx(5, 5)], lab[m.idx(30, 5)], "the line carries the wire");
}

#[test]
fn connections_reach_the_road_network() {
    let mut m = Mind::flat(20, 20, 0.0);
    m.lay((0, 3), (9, 3), ROAD);
    m.lay((15, 3), (15, 3), ROAD);
    assert!(m.outside_reach().iter().all(|&b| !b), "no connection, nothing reached");
    m.conns.push(Conn { ty: 2, x: -1, z: 3 });
    let r = m.outside_reach();
    assert!(r[m.idx(9, 3)] && !r[m.idx(15, 3)]);
    // A pipe or power line connection carries no cars.
    assert!(!drivable_connection(5) && !drivable_connection(4) && drivable_connection(2) && drivable_connection(0));
}

/// A street dragged up to the cell beside a road is a dead end; dragged from the road's own cell it forms the intersection and joins the network.
/// Connection checks read the piece's per-edge byte, and a drag joins only the cells it lays.
#[test]
fn roads_join_only_where_a_drag_passes() {
    let mut m = Mind::flat(20, 20, 0.0);
    m.lay((0, 10), (19, 10), ROAD);
    m.conns.push(Conn { ty: 2, x: -1, z: 10 });
    m.lay((5, 9), (5, 2), STREET);
    assert!(!m.outside_reach()[m.idx(5, 5)], "next to the road is not on it");
    m.lay((8, 10), (8, 2), STREET);
    assert!(m.outside_reach()[m.idx(8, 2)], "from the road's cell: an intersection");
    // A road along another one, one cell apart, is not joined to it either.
    m.lay((0, 11), (19, 11), ROAD);
    assert!(!m.outside_reach()[m.idx(4, 11)]);
}
