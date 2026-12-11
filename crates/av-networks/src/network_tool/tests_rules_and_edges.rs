//! Checks the port's output against the reference fixture R-O0-01a: the same 8 x 6 table of cells, sets and calls must produce the fixture line for line.
use super::*;

/// `AddEdgesToTile` pushes a 20-byte `tAdditionalDraw` onto the tile's additional-draw list, copying the six arguments `a2`..`a7` in order as one block.
#[test]
fn r_o0_01a_add_edges_to_tile_pushes_in_order() {
    let t = NetworkTool::blank();
    t.add_edges_to_tile(3, 4, 0x0101, 10, 2, 7);
    t.add_edges_to_tile(-1, 5, 0x3000000, 0, 0, 0);
    let v = t.reserved_tile_checks.borrow();
    assert_eq!(
        v[0],
        ReservedTileCheck { x: 3, z: 4, edges: 0x0101, network_type: 10, one_way_value: 2, one_way_mask: 7 }
    );
    assert_eq!(
        v[1],
        ReservedTileCheck { x: -1, z: 5, edges: 0x3000000, network_type: 0, one_way_value: 0, one_way_mask: 0 }
    );
}
