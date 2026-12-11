//! Route query flags and labels for a dual network transit follow the transit rules.

use super::*;

/// Behaviour: with the original rules the elevated train (7) and monorail (8) route points match the original's
/// network flags 768 (Monorail and LightRail), and the rail query table has its three original rows.
/// Why: sTravelTypeAttrs read by MakeRoutePath; the rules' defaults must stay byte for byte.
#[test]
fn original_rules_keep_the_original_route_flags() {
    let _rules = crate::extension_seams::test_lock::hold();
    assert_eq!(travel_type_attrs(7).network_flags, 768);
    assert_eq!(travel_type_attrs(8).network_flags, 768);
    assert_eq!(TRAFFIC_TABLE_B.len(), 3);
}

/// Behaviour: the rail query table with the Monorail row (travel type 8, LTEXT 0xcc05a60f) comes after the original's
/// passenger and freight train rows and keeps the terminator.
#[test]
fn the_rail_table_with_monorail_adds_its_row() {
    assert_eq!(TRAFFIC_TABLE_B_WITH_MONORAIL[..2], TRAFFIC_TABLE_B[..2]);
    assert_eq!(TRAFFIC_TABLE_B_WITH_MONORAIL[2], (8, 0xcc05_a60f));
    assert_eq!(TRAFFIC_TABLE_B_WITH_MONORAIL[3], (9, 0));
}

/// Behaviour: the rail query lists the Monorail row when Rail and Monorail share a transit bit in the
/// `transit_network_types` rule; with the rule's default (the original) it lists the original rows.
/// Why: the rule is how a mod lets Rail carry Monorail traffic without the engine knowing the mod; the query then
/// names that traffic.
#[test]
fn the_transit_rule_adds_the_monorail_row() {
    use framework::extension::rules::RuleSet;
    {
        let _rules = crate::extension_seams::test_lock::hold();
        assert_eq!(rail_traffic_table(), TRAFFIC_TABLE_B);
    }
    let mut transit = RuleSet::default().transit_network_types;
    transit[1] |= transit[9];
    let _rules =
        crate::extension_seams::test_lock::publish(RuleSet { transit_network_types: transit, ..RuleSet::default() });
    assert_eq!(rail_traffic_table(), TRAFFIC_TABLE_B_WITH_MONORAIL);
}

/// Behaviour: the `travel_type_network_flags` rule replaces the route network flags of exactly the travel types it
/// names; with no entry (the original) every travel type keeps its flags.
/// Why: the rule is how a mod widens the networks a route arrow follows without the engine knowing the mod.
#[test]
fn the_travel_type_rule_replaces_the_route_flags() {
    use framework::extension::rules::{RuleSet, TravelTypeFlags};
    let _rules = crate::extension_seams::test_lock::publish(RuleSet {
        travel_type_network_flags: vec![TravelTypeFlags { travel_type: 7, networks: 0x349 }],
        ..RuleSet::default()
    });
    assert_eq!(travel_type_attrs(7).network_flags, 0x349);
    assert_eq!(travel_type_attrs(0).network_flags, TRAVEL_TYPE_ATTRS[0].network_flags);
    assert_eq!(travel_type_attrs(8).network_flags, 768);
}
