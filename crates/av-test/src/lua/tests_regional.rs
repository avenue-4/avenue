//! B0651: which fields of the demand rows a save and reload may change.
//!
//! The original's own save, quit and load of Fulham (scenarios/evidence/original-regdem/, every
//! regional row nudged by +0.5 supply and +0.25 demand before the save) recomputes on load, from the
//! neighbour cities' whole-number totals, the supply of rows 0x11xxx, 0x121xx, 0x13xxx and 0x14xxx
//! (9066.5 -> 9065) and the demand of rows 0x12000..=0x12030 (1605.75 -> 1605). The other field of
//! each row keeps its saved fraction, local rows do not change, and the 0x2xxxx rows follow the
//! fields that feed them.

use super::*;

/// Whether the save and reload comparison accepts dump `b` (after the reload) for dump `a` (before the save).
fn reload_same(a: &str, b: &str) -> bool {
    let (mut ba, mut bb) = (parse_dump(a), parse_dump(b));
    normalize_reload(&mut ba);
    normalize_reload(&mut bb);
    check_same(&ba[0], &bb[0]).is_ok()
}

const BEFORE: &str = "month 7\n\
    demand 00001010 supply=0 demand=20 active=20\n\
    demand 00011010 supply=7814.5 demand=0.25 active=-6000\n\
    demand 00012000 supply=1.5 demand=14729.9062 active=14728.4062\n\
    demand 00012100 supply=3934 demand=3 active=-3931\n\
    demand 00021010 supply=7814.5 demand=11187.7412 active=3932.6543\n\
    demand 00021011 supply=7074.5 demand=0.25 active=-7074.25\n\
    demand 00022000 supply=1.5 demand=6208.58057 active=6207.08057\n\
    end\n";

/// Behaviour: the demand of 0x12000 recomputed to the neighbours' whole total passes (14729.9062 -> 14729).
/// Why: the original's load sets the demand of rows 0x12000..=0x12030 from the neighbour cities (1605.75 -> 1605).
#[test]
fn reload_lets_the_region_fed_demand_of_0x12000_through() {
    assert!(reload_same(BEFORE, &BEFORE.replace("demand=14729.9062", "demand=14729")));
}

/// Behaviour: the supply of 0x11010 may change over the reload.
/// Why: the original's load sets the supply of rows 0x11xxx from the neighbour cities (9066.5 -> 9065).
#[test]
fn reload_lets_the_region_fed_supply_of_0x11010_through() {
    assert!(reload_same(BEFORE, &BEFORE.replace("supply=7814.5 demand=0.25", "supply=7814 demand=0.25")));
}

/// Behaviour: the demand of 0x11010 must come back exactly.
/// Why: the region feeds only the supply of 0x11xxx rows; their demand keeps its saved fraction (0x11000 demand 0.75).
#[test]
fn reload_compares_the_demand_of_0x11010() {
    let after = BEFORE.replace("demand 00011010 supply=7814.5 demand=0.25", "demand 00011010 supply=7814.5 demand=0");
    assert!(!reload_same(BEFORE, &after));
}

/// Behaviour: a local row (0x1010) must come back exactly.
/// Why: local rows do not change over the original's reload.
#[test]
fn reload_compares_a_local_row() {
    let after = BEFORE.replace("demand 00001010 supply=0 demand=20", "demand 00001010 supply=0 demand=19");
    assert!(!reload_same(BEFORE, &after));
}

/// Behaviour: the supply of 0x21010 (fed by the supply of 0x11010) and the demand of 0x22000 (fed by the
/// demand of 0x12000) may change over the reload.
/// Why: the original's 0x2xxxx rows follow their sources (0x22100 supply 3934 -> 3928).
#[test]
fn reload_lets_a_0x2xxxx_field_fed_by_a_region_fed_field_through() {
    let after = BEFORE
        .replace("supply=7814.5 demand=11187.7412", "supply=7814 demand=11187.7412")
        .replace("demand=6208.58057", "demand=6207.83057");
    assert!(reload_same(BEFORE, &after));
}

/// Behaviour: the supply of 0x22000 and the demand of 0x21011 must come back exactly.
/// Why: no region-fed field feeds them (0x12000's supply and 0x11011's demand keep their saved values), and the
/// original keeps them over the reload (0x22000 supply 1.5, 0x21011 demand 0.25).
#[test]
fn reload_compares_a_0x2xxxx_field_not_fed_by_the_region() {
    for after in [
        BEFORE.replace("demand 00022000 supply=1.5", "demand 00022000 supply=1"),
        BEFORE.replace("supply=7074.5 demand=0.25", "supply=7074.5 demand=0"),
    ] {
        assert!(!reload_same(BEFORE, &after), "{after}");
    }
}
