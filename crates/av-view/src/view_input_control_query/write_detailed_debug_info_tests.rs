//! The expected byte tables are checked against the immediates in the reference output. Each short string literal starts with a size byte equal to twice its length, followed by its bytes in little-endian order.
use super::*;

/// Builds libc++'s short string from written (offset, value, width).
fn short(len2: u8, writes: &[(usize, u64, usize)]) -> String {
    let mut b = [0u8; 24];
    for &(o, v, w) in writes {
        b[o..o + w].copy_from_slice(&v.to_le_bytes()[..w]);
    }
    String::from_utf8(b[..(len2 / 2) as usize].to_vec()).unwrap()
}

#[test]
fn lot_state_names_match_the_original_constants() {
    // GetState switch (slot 33): f140 = 2*len, f141.. the bytes.
    assert_eq!(detailed_lot_state_name(0), short(14, &[(0, 1634038371, 4), (4, 25972, 2), (6, 100, 1)]));
    assert_eq!(detailed_lot_state_name(1), short(10, &[(0, 1953525093, 4), (4, 121, 2)]));
    assert_eq!(detailed_lot_state_name(2), short(24, &[(0, 1936617315, 4), (4, 1668641396, 4), (8, 1735289204, 4)]));
    assert_eq!(detailed_lot_state_name(3), short(16, &[(0, 1969447791, 4), (4, 1684367728, 4)]));
    assert_eq!(detailed_lot_state_name(4), short(12, &[(0, 1633902966, 4), (4, 29806, 2)]));
    assert_eq!(detailed_lot_state_name(5), short(22, &[(0, 1953719652, 4), (4, 1952675186, 4), (8, 6778473, 4)]));
    assert_eq!(detailed_lot_state_name(6), short(18, &[(0, 1953719652, 4), (4, 1702457202, 4), (8, 100, 2)]));
    assert_eq!(detailed_lot_state_name(7), "");
}

#[test]
fn facing_wealth_reason_stage_match_the_original_constants() {
    // GetFacing (slot 23), fd8/fd9.
    assert_eq!(detailed_facing_name(0), short(10, &[(0, 1953656686, 4), (4, 104, 2)]));
    assert_eq!(detailed_facing_name(1), short(8, &[(0, 1953718629, 4)]));
    assert_eq!(detailed_facing_name(2), short(10, &[(0, 1953853299, 4), (4, 104, 2)]));
    assert_eq!(detailed_facing_name(3), short(8, &[(0, 1953719671, 4)]));
    assert_eq!(detailed_facing_name(-1), "");
    // GetOccupantWealth (slot 41): default "unknown" (f3a8 = 14) and 3/1/2.
    assert_eq!(detailed_former_wealth_name(0), short(14, &[(0, 1852534389, 4), (4, 30575, 2), (6, 110, 1)]));
    assert_eq!(detailed_former_wealth_name(3), short(8, &[(0, 1751607656, 4)]));
    assert_eq!(detailed_former_wealth_name(1), short(6, &[(0, 7827308, 4)]));
    assert_eq!(detailed_former_wealth_name(2), short(12, &[(0, 1768187245, 4), (4, 28021, 2)]));
    // GetVacateReason (slot 45): pattern f118 = 26 with two movabs.
    assert_eq!(detailed_vacate_reason_name(0), short(26, &[(0, 2336936577129475701, 8), (5, 7310315681287794295, 8)]));
    assert_eq!(
        detailed_vacate_reason_name(1),
        short(32, &[(0, 544698220, 4), (4, 1769170276, 4), (8, 1768055154, 4), (12, 2037672300, 4)])
    );
    assert_eq!(
        detailed_vacate_reason_name(2),
        short(26, &[(0, 1801675116, 4), (4, 543584032, 4), (5, 1881171567, 4), (9, 1919252335, 4)])
    );
    assert_eq!(
        detailed_vacate_reason_name(3),
        short(26, &[(0, 1801675116, 4), (4, 543584032, 4), (5, 1998612079, 4), (9, 1919251553, 4)])
    );
    assert_eq!(
        detailed_vacate_reason_name(4),
        short(32, &[(0, 1920099700, 4), (4, 1701601897, 4), (8, 1836016416, 4), (12, 1702131053, 4)])
    );
    assert_eq!(detailed_vacate_reason_name(5), short(20, &[(0, 1801677163, 4), (4, 1864393829, 4), (8, 29813, 2)]));
    assert_eq!(
        detailed_vacate_reason_name(6),
        short(30, &[(0, 1634166126, 4), (4, 1702259060, 4), (7, 7236828773711356005, 8)])
    );
    // Stage of the construction occupant: pattern "error" (0x6f727265, 0x72).
    assert_eq!(detailed_construction_stage_name(9), short(10, &[(0, 0x6f72_7265, 4), (4, 0x72, 2)]));
    assert_eq!(
        detailed_construction_stage_name(0),
        short(20, &[(0, 1818850626, 4), (4, 1631723620, 4), (8, 25971, 2)])
    );
    assert_eq!(
        detailed_construction_stage_name(1),
        short(28, &[(0, 1818850626, 4), (4, 1666392164, 4), (6, 1717658451, 4), (10, 1684828006, 4)])
    );
    assert_eq!(
        detailed_construction_stage_name(2),
        short(36, &[(0, 1936617283, 4), (4, 1668641396, 4), (8, 1967267956, 4), (12, 1768189033, 4), (16, 26478, 2)])
    );
    assert_eq!(
        detailed_construction_stage_name(3),
        short(30, &[(0, 1869440338, 4), (4, 1394632054, 4), (7, 7236281186872550227, 8)])
    );
    assert_eq!(detailed_construction_stage_name(4), short(16, &[(0, 1953851475, 4), (4, 1853321060, 4)]));
    // GetLandValueType (spLandValueSim slot 5): 3/2/1.
    assert_eq!(detailed_land_value_type_name(3), short(8, &[(0, 1751607624, 4)]));
    assert_eq!(detailed_land_value_type_name(2), short(12, &[(0, 1768187213, 4), (4, 28021, 2)]));
    assert_eq!(detailed_land_value_type_name(1), short(6, &[(0, 7827276, 4)]));
    assert_eq!(detailed_land_value_type_name(0), "");
}

#[test]
fn network_table_matches_binary() {
    // The connection-type table holds 13 32-bit integers. The bitmask `7127ul >> i` selects which entries apply.
    assert_eq!(DETAILED_CONNECTION_TYPE, [2, 1, 3, 0, 5, 0, 8, 6, 7, 11, 0, 10, 12]);
    assert_eq!(DETAILED_NETWORK_MASK, 7127);
    // Network names are stored as short literals. The first holds the bytes `Road`, which are the little-endian encoding of `0x6461_6f52`.
    assert_eq!(DETAILED_NETWORK_NAMES[0], short(8, &[(0, 0x6461_6f52, 4)]));
    assert_eq!(DETAILED_NETWORK_NAMES[1], short(8, &[(0, 0x6c69_6152, 4)]));
    assert_eq!(DETAILED_NETWORK_NAMES[2], short(14, &[(0, 1751607624, 4), (4, 24951, 2), (6, 121, 1)]));
    assert_eq!(DETAILED_NETWORK_NAMES[5], short(20, &[(0, 1702326096, 4), (4, 1766596722, 4), (8, 25966, 2)]));
    assert_eq!(DETAILED_NETWORK_NAMES[9], short(16, &[(0, 7811882172774510413, 8)]));
    assert_eq!(DETAILED_NETWORK_NAMES[10], short(24, &[(0, 761622095, 4), (4, 544825687, 4), (8, 1684107090, 4)]));
    assert_eq!(DETAILED_NETWORK_NAMES[11], short(18, &[(0, 1953655108, 4), (4, 1634685472, 4), (8, 100, 1)]));
    assert_eq!(
        DETAILED_NETWORK_NAMES[12],
        short(28, &[(0, 1970238023, 4), (4, 1210082414, 4), (6, 1734952992, 4), (10, 2036430696, 4)])
    );
}
