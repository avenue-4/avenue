use super::*;

/// Init: the template and the record count come from the array allocation, then the buffer is filled
/// with 0x12 zero bytes and 0x12 0xff bytes, and a field is set to 0.
#[test]
fn r5_o0_11b_cell_path_record_template() {
    assert_eq!(CELL_PATH_RECORD_COUNT, 65536);
    assert_eq!(CellPathRecord::INIT.connection_masks, [0; 9]);
    assert_eq!(CellPathRecord::INIT.edge_transitions, [0xffff; 9]);
    assert_eq!(CellPathRecord::INIT.flags, 0);
}

/// Shutdown and Init return true without doing anything when the state flag already matches:
/// Init if it has already started, Shutdown if it has not started.
#[test]
fn r5_o0_11b_init_shutdown_guards() {
    let s = TrafficSimulator::new();
    assert!(TrafficSimulatorInterface::shutdown(&*s));
    assert_eq!(s.initialized(), 0);
    s.put_initialized(1);
    assert!(TrafficSimulatorInterface::init(&*s));
    assert!(s.city.borrow().is_none() && s.cell_path_records.borrow().is_none());
}
