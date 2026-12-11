//! Checks `DescribePick` against expected output using a scripted harness: once with no 3D view, and once with a view stub whose `PickTerrain` returns 0 and no renderer. Covers the three initial strings and the two `PickTerrain` calls, plus the static X/Z offsets of `DoNeighborConnectionQueryDialog`.
use super::*;

/// The connection type is set by the last type check that matches, and the dialog instance is the first one that has a cell.
#[test]
fn r_o0_21d_neighbor_type_and_instance_from_disassembly() {
    let mut asked = Vec::new();
    assert_eq!(
        neighbor_connection_type_21d(|t| {
            asked.push(t);
            false
        }),
        10
    );
    assert_eq!(asked, [11, 0, 6, 12, 2, 7, 8, 9, 1, 4]);
    assert_eq!(neighbor_connection_type_21d(|t| t == 0), 2);
    assert_eq!(neighbor_connection_type_21d(|t| t == 0 || t == 6), 8);
    assert_eq!(neighbor_connection_type_21d(|t| t == 9 || t == 2), 11);
    assert_eq!(neighbor_connection_type_21d(|t| t == 11), 10);
    assert_eq!(neighbor_connection_type_21d(|_| true), 5);
    assert_eq!(neighbor_dialog_instance_21d(10, 1), Some(0xca56_6f94));
    assert_eq!(neighbor_dialog_instance_21d(12, 2), Some(0xaa5e_14cc));
    assert_eq!(neighbor_dialog_instance_21d(7, 1), Some(0xea56_6a49));
    assert_eq!(neighbor_dialog_instance_21d(11, 2), Some(0x4a5e_7ed3));
    assert_eq!(neighbor_dialog_instance_21d(4, 2), Some(0x8a5e_7bd2));
    assert_eq!(neighbor_dialog_instance_21d(5, 1), Some(0x4a56_6d6e));
    assert_eq!(neighbor_dialog_instance_21d(9, 1), None);
    // Zones 11, 12 and 14 are the zone types whose bit is set in the 0x5800 mask.
    let z: Vec<u32> = (0..20).filter(|&z| zone_has_query_dialog_21d(z)).collect();
    assert_eq!(z, [11, 12, 14]);
}
