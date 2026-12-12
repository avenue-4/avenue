//! The network add-on prototype (`nam`), a fixture rather than a public package, paired with the release of the
//! community fixes it requires, packed as real `.citymod` archives and loaded through `Mods::load` from an isolated
//! mods folder. The prototype adds the Dirt Road to the transport map (inclusion); the community fixes colour it
//! (style). The four public packages have their own suite (`official_wasm_public_e2e.rs`).
//!
//! The archives come from the folder `AVENUE_OFFICIAL_WASM_DIST` names, under the same rules as the public suite:
//! unnamed, the tests skip (they fail under `AVENUE_NO_SKIP`); named, the folder must hold both archives.

use std::path::PathBuf;

use av_mods::{ModId, ModStatus, Order, SkipReason, Timing};
use avenue_mod_api::{MapColour, Rule, RuleKind};

use crate::official_wasm_public_e2e::{
    City, DIRT_ROAD, HIGHWAY_COLOUR, PUBLIC, assert_running, boot_with, dist_holding, load, load_live, palette_event,
    status,
};

/// The prototype and the release it requires.
const PAIR: [&str; 2] = ["community_fixes", "nam"];

fn dist() -> Option<PathBuf> {
    dist_holding(&PAIR)
}

/// Behaviour: the prototype loads with its paired fixes and sets its network rules; in deterministic runs it is
/// skipped and sets nothing.
#[test]
fn nam_sets_its_network_rules_and_skips_when_deterministic() {
    let Some(dist) = dist() else { return };
    let (mods, root) = load_live(&dist, &PAIR);
    assert_running(&mods, "community_fixes");
    assert_running(&mods, "nam");
    let rules = mods.merged_rules();
    assert_eq!(rules.get(RuleKind::ExemplarPatching), Some(&Rule::ExemplarPatching(true)));
    // The game's seven tunnel networks, then Dirt Road, Street and Light Rail.
    assert_eq!(
        rules.get(RuleKind::TunnelRoutedNetworkTypes),
        Some(&Rule::TunnelRoutedNetworkTypes(vec![2, 6, 0, 1, 10, 12, 9, 11, 3, 8]))
    );
    let (det, root2) = load(&dist, &["nam"], Timing::Deterministic);
    assert!(matches!(status(&det, "nam"), ModStatus::Skipped(_)));
    assert!(det.merged_rules().is_empty());
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(root2);
}

/// Behaviour: with the experimental dirt-road access patch turned on, the prototype publishes its lot access rule.
#[test]
fn nam_publishes_the_dirt_road_access_rule_when_turned_on() {
    let Some(dist) = dist() else { return };
    let (mut mods, root) =
        boot_with(&dist, &PAIR, Timing::Play, true, &[("nam", "enable_dirt_road_access_patch = true\n")]);
    mods.notify_enabled(&City, &mut Vec::new());
    // Road | Street | Avenue | One-Way Road | Dirt Road.
    assert_eq!(
        mods.merged_rules().get(RuleKind::LotRoadAccessNetworks),
        Some(&Rule::LotRoadAccessNetworks(1 << 0 | 1 << 3 | 1 << 6 | 1 << 10 | 1 << 11))
    );
    let _ = std::fs::remove_dir_all(root);
}

/// Behaviour: the prototype adds the Dirt Road to the map and gives it no colour; its paired fixes give the colour
/// (the Highway's, with no colour table in the city).
/// Why: inclusion and style are separate: the prototype relies on the fixes' style now that the map no longer has
/// an implicit colour for extra networks.
#[test]
fn nam_and_its_fixes_draw_the_dirt_road_in_the_fixes_colour() {
    let Some(dist) = dist() else { return };
    let (mut mods, root) = load_live(&dist, &PAIR);
    let extra = match mods.merged_rules().get(RuleKind::TransportMapExtraNetworks) {
        Some(Rule::TransportMapExtraNetworks(mask)) => *mask,
        other => panic!("the prototype adds no network to the map: {other:?}"),
    };
    assert_eq!(extra, 1 << DIRT_ROAD);
    let mut out: Vec<Order> = Vec::new();
    let answers = mods.transport_map_palette(&City, &palette_event(extra), &mut out);
    let cf = ModId::new("community_fixes").expect("id");
    assert_eq!(answers, [(cf, vec![MapColour { network_type: DIRT_ROAD, argb: HIGHWAY_COLOUR }])]);
    let _ = std::fs::remove_dir_all(root);
}

/// Behaviour: the prototype without the fixes is not loaded, for its missing dependency.
/// Why: without the fixes' style the Dirt Road it adds would not be drawn.
#[test]
fn nam_alone_is_skipped_for_its_missing_dependency() {
    let Some(dist) = dist() else { return };
    let (mods, root) = boot_with(&dist, &["nam"], Timing::Play, true, &[]);
    assert!(
        matches!(
            status(&mods, "nam"),
            ModStatus::Skipped(SkipReason::MissingDependency { ref dep, .. }) if dep.as_str() == "community_fixes"
        ),
        "{:?}",
        status(&mods, "nam")
    );
    let _ = std::fs::remove_dir_all(root);
}

/// Behaviour: the prototype loads cleanly beside the four public packages.
#[test]
fn nam_loads_beside_the_public_packages() {
    let mut ids: Vec<&str> = PUBLIC.to_vec();
    ids.push("nam");
    let Some(dist) = dist_holding(&ids) else { return };
    let (mods, root) = load_live(&dist, &ids);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    for id in ids {
        assert_running(&mods, id);
    }
    let _ = std::fs::remove_dir_all(root);
}
