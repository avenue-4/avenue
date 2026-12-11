//! The plain-data scalars of the network tool live in one `Send + Sync` state; the generated accessors
//! round-trip values and never hold the borrow across calls.

use super::{NetworkTool, NetworkToolState};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn network_tool_state_is_send_and_sync() {
    assert_send_sync::<NetworkToolState>();
}

#[test]
fn blank_tool_has_default_state() {
    let t = NetworkTool::blank();
    assert_eq!(*t.st.borrow(), NetworkToolState::default());
    assert_eq!(t.cell_count_x(), 0);
    assert_eq!(t.corner_vert_offsets_a(), [0; 8]);
    assert_eq!(t.type_info(), None);
}

#[test]
fn constructor_sets_documented_defaults() {
    let t = NetworkTool::new(0);
    assert_eq!(t.fail_on_solve_failure(), 1);
    assert_eq!(t.insert_occupant_arg(), 1);
    assert_eq!(t.preview_update_enabled(), 1);
    assert_eq!(t.preferred_bridge(), -1);
    assert_eq!(t.bridge_altitude_override().to_bits(), 0xbf80_0000);
}

#[test]
fn accessors_round_trip_without_double_borrow() {
    let t = NetworkTool::blank();
    t.store_vert_count_x(t.vert_count_x() + 5);
    t.store_vert_count_z(t.vert_count_x() * 2);
    t.store_corner_vert_offsets_b([1, 2, 3, 4, 5, 6, 7, 8]);
    t.store_type_info(Some(7));
    t.store_cell_width(16.0);
    assert_eq!(t.vert_count_x(), 5);
    assert_eq!(t.vert_count_z(), 10);
    assert_eq!(t.corner_vert_offsets_b()[7], 8);
    assert_eq!(t.type_info(), Some(7));
    assert_eq!(t.cell_width(), 16.0);
}
