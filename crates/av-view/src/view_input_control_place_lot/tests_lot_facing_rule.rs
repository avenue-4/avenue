//! The lot-facing street masks of `get_lot_facing_street_count` follow the `lot_facing_networks` rule.

use super::*;

/// Behaviour: with the original rules the facing-street count looks for network mask 0x449 and counts the
/// low-priority flags 0x408 as 1.
/// Why: cSC4ViewInputControlPlaceLot::GetLotFacingStreetCount; the rule's default must stay byte for byte.
#[test]
fn original_rules_keep_the_original_facing_masks() {
    let _rules = crate::extension_seams::test_lock::hold();
    assert_eq!(facing_street_masks(), (0x449, 0x408));
}

/// Behaviour: the `lot_facing_networks` rule gives the facing-street masks.
/// Why: the rule is how a mod adds the networks a lot may face without the engine knowing the mod.
#[test]
fn the_lot_facing_rule_gives_the_masks() {
    use framework::extension::rules::{LotFacingNetworks, RuleSet};
    let _rules = crate::extension_seams::test_lock::publish(RuleSet {
        lot_facing_networks: LotFacingNetworks { mask: 0x1449, low_priority: 0x1008 },
        ..RuleSet::default()
    });
    assert_eq!(facing_street_masks(), (0x1449, 0x1008));
}
