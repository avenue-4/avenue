//! `InsertIsolatedHighwayIntersection` does not check the cell against the map bounds, so a drag off the city edge would crash. This port returns the "no placement" result instead.
use super::*;

#[test]
fn off_map_origin_is_no_placement_not_a_panic() {
    let t = NetworkTool::blank();
    t.store_cell_count_x(64);
    t.store_cell_count_z(64);
    // No hooks and no rule table entry are needed: the guard returns before either is read.
    assert!(!t.insert_isolated_highway_intersection(-1, 5, 0x1234, false));
    assert!(!t.insert_isolated_highway_intersection(5, 64, 0x1234, true));
    assert!(!t.insert_isolated_highway_intersection(1000, 1000, 0x1234, false));
}
