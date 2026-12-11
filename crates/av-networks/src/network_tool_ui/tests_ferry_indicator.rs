//! The "suitable for ferries" indicator follows the clearance that ferry routing uses: the passage ceiling minus the water level must be at least 20. The ceiling is the deck altitude minus the bridge type's gap value, as set when the bridge piece is inserted.
//! This replaces a fixed sea level plus 30 rule.
use super::*;

/// A type with a 10 m ceiling gap gets the original's answer at the original's boundary: a deck
/// 30 m above the sea gives a 20 m clearance, just enough; a hair lower is not.
#[test]
fn ten_metre_gap_matches_the_original_thirty_metre_line() {
    let sea = 250.0f32;
    assert!(ferry_can_pass(sea + 30.0, sea, 10.0, false));
    assert!(!ferry_can_pass(sea + 29.9, sea, 10.0, false));
}

/// NAM's lowered bridges (+20.1 m, no gap): the routing lets ferries through, so the indicator
/// now says so (the original's +30 test said "not suitable").
#[test]
fn lowered_bridge_with_real_clearance_is_suitable() {
    let sea = 250.0f32;
    assert!(ferry_can_pass(sea + 20.1, sea, 0.0, false));
    assert!(!(sea + 20.1 >= sea + 30.0), "the original's line rejects it");
}

/// A deck that is a "Bridge Obstruction" (0xabe1b5a3 true) gets no passage ceiling, so ferries
/// never pass, however high the bridge.
#[test]
fn obstruction_deck_is_never_suitable() {
    assert!(!ferry_can_pass(400.0, 250.0, 0.0, true));
}

/// NaN compares false, as the original's ucomiss/setae.
#[test]
fn nan_altitude_is_not_suitable() {
    assert!(!ferry_can_pass(f32::NAN, 250.0, 0.0, false));
}

/// The routing threshold is the navigability test's `l60 - s >= 20.0`.
#[test]
fn threshold_is_the_routing_twenty_metres() {
    assert_eq!(FERRY_MIN_CLEARANCE, 20.0);
}

/// A network tool whose major bridge (type 0) has its deck at `altitude`.
struct MajorBridge {
    altitude: f32,
}
impl Object for MajorBridge {}
impl av_testkit::api::FakeNetworkToolInterface for MajorBridge {
    fn get_major_bridge(&self) -> i32 {
        0
    }
    fn get_major_bridge_altitude(&self, out: &mut f32) -> bool {
        *out = self.altitude;
        true
    }
}
/// Terrain whose sea level is 250.
struct Sea;
impl Object for Sea {}
impl av_testkit::api::FakeTerrainMapInterface for Sea {
    fn get_sea_level(&self) -> f32 {
        250.0
    }
}
impl av_testkit::api::FakeTerrainInterface for Sea {}

/// The (suitable, not suitable) indicator flags the bridge dialog shows for a road bridge (no ceiling gap, a
/// plain deck) whose deck is `altitude`.
fn ferry_indicators(altitude: f32) -> (bool, bool) {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let _w = av_testkit::World::builder().terrain(Rc::new(Sea)).build();
    crate::network_tool::with_s_network_type_info(|v| {
        v[0].bridge_types = vec![crate::network_tool_read_data::NetworkBridgeTypeInfo::new_zeroed()];
    });
    let dialog: av_win::WinRef = av_win::controls::r#gen::WinGen::new();
    for id in [0x4000, 0x4001, 0x2000] {
        let child: av_win::WinRef = av_win::controls::r#gen::WinGen::new();
        child.set_id(id);
        assert!(dialog.child_add(&child));
    }
    let ui = NetworkToolUI::new_rc();
    *ui.bridge_dialog.borrow_mut() = Some(dialog.clone());
    *ui.tool.borrow_mut() = Some(Rc::new(MajorBridge { altitude }));
    ui.update_indicators(true);
    let flag = |id| dialog.get_child_window_from_id(id).expect("indicator").get_flag(1);
    (flag(0x4000), flag(0x4001))
}

/// Behaviour: a road bridge 25 m above the sea shows 'not suitable for ferries'; one 30 m above shows 'suitable'.
/// Why: the original's indicator tests sea level + 30.
#[test]
fn the_dialog_indicator_uses_the_thirty_metre_line() {
    assert_eq!(ferry_indicators(275.0), (false, true));
    assert_eq!(ferry_indicators(280.0), (true, false));
}

/// A decision handler that lets ferries pass whenever the deck is no obstruction, whatever its height.
fn any_open_deck(site: framework::extension::decide::Site, args: [i64; 4], current: i64) -> i64 {
    if site == framework::extension::decide::Site::FerryCanPass { i64::from(args[3] == 0) } else { current }
}

/// A decision handler that answers the routing rule from its arguments.
fn routing_rule(site: framework::extension::decide::Site, args: [i64; 4], current: i64) -> i64 {
    if site != framework::extension::decide::Site::FerryCanPass {
        return current;
    }
    let bits = |v: i64| f32::from_bits(u32::try_from(v).unwrap_or(0));
    i64::from(ferry_can_pass(bits(args[0]), bits(args[1]), args[2].to_f32_lossy(), args[3] != 0))
}

/// Behaviour: with the original rules and no subscriber the indicator is the original's sea level + 30 line; a
/// published `ferry_min_clearance` moves it.
/// Why: the clearance is a rule whose default is the original game's.
#[test]
fn the_clearance_rule_moves_the_line_and_defaults_to_the_original() {
    use framework::extension::rules::RuleSet;
    let sea = 250.0f32;
    {
        let _lock = crate::extension_hooks::test_lock::hold();
        for alt in [sea + 29.9, sea + 30.0, sea + 20.0, sea + 19.9, f32::NAN] {
            assert_eq!(ferry_indicator_high(alt, sea, None), alt >= sea + 30.0, "{alt}");
            assert_eq!(ferry_indicator_high(alt, sea, Some((10.0, false))), alt >= sea + 30.0, "data unused");
        }
    }
    let _lock = crate::extension_hooks::test_lock::publish(RuleSet { ferry_min_clearance: 20.0, ..RuleSet::default() });
    assert!(ferry_indicator_high(sea + 20.0, sea, None), "the rule lowers the line");
    assert!(!ferry_indicator_high(sea + 19.9, sea, None));
}

/// Behaviour: a `FerryCanPass` subscriber folds the indicator: one answering the routing rule from the arguments
/// uses the bridge type's gap and obstruction; one opening every unobstructed deck passes a low deck but not an
/// obstruction.
/// Why: the `FerryCanPass` decision lets a mod change the game's answer.
#[test]
fn the_ferry_decision_folds_a_subscriber() {
    use framework::extension::decide::{Site, install};
    let _lock = crate::extension_hooks::test_lock::hold();
    let sea = 250.0f32;
    let cases =
        [(sea + 20.1, 0.0, false), (sea + 30.0, 10.0, false), (sea + 29.9, 10.0, false), (sea + 60.0, 0.0, true)];
    install(routing_rule, Site::FerryCanPass.bit(), 0);
    let folded: Vec<bool> =
        cases.iter().map(|&(alt, gap, obs)| ferry_indicator_high(alt, sea, Some((gap, obs)))).collect();
    assert_eq!(folded, [true, true, false, false]);
    install(any_open_deck, Site::FerryCanPass.bit(), 0);
    assert!(ferry_indicator_high(sea + 1.0, sea, Some((0.0, false))));
    assert!(!ferry_indicator_high(sea + 99.0, sea, Some((0.0, true))));
    assert!(ferry_indicator_high(sea + 1.0, sea, None), "unknown data: no obstruction");
}
