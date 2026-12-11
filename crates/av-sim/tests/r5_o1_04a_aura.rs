//! Checks the aura simulator's lookup tables and helper routines (assign-with-factor, add-with-factor, add-curve) against reference values.

/// `sDeveloperTypeToBaseAuraMap` is a table of 20-byte rows: type, kind, tax index, base, current.
/// A row with type 0 ends the table.
#[test]
fn developer_type_table_matches_binary() {
    use ::av_sim::aura_simulator::DEVELOPER_TYPE_TO_BASE_AURA_INIT as T;
    let rows: Vec<(u32, u32, u32, i32, i32)> =
        T.iter().map(|e| (e.developer_type, e.kind, e.tax_index, e.base, e.current)).collect();
    assert_eq!(rows, vec![(0x1010, 0, 0, 0, 0), (0x1020, 1, 1, 0, 0), (0x1030, 2, 2, 0, 0), (0, 0, 0, 0, 0)]);
}
