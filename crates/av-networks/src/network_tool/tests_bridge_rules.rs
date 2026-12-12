//! Bridge rules: the occupant query of `is_step_good_for_bridge`, straight-only drags and the obstruction decision.
use super::*;
use crate::fakes::{FakeOccupantManagerInterface, Val};
use std::cell::RefCell as StdRefCell;

/// The cell rectangle `is_step_good_for_bridge` asks the occupant manager about for the step from (10, 20) to
/// (10, 25), with the drag running along `z` (the pen direction flag set) or along `x`.
fn queried(along_z: bool) -> ([i32; 2], [i32; 2]) {
    let (x1, z1) = if along_z { (10, 25) } else { (15, 20) };
    PEN_DIR_IS_X.with(|b| b.set(along_z));
    let seen = Rc::new(StdRefCell::new(([0; 2], [0; 2])));
    let om = FakeOccupantManagerInterface::new("om");
    let sink = seen.clone();
    om.on("GetOccupantsByStandardCityCells_2", move |c| {
        // SAFETY: the fake passes the addresses of the two `[i32; 2]` cell corners the caller owns.
        let lo = unsafe { *(c.int(1).wrap::<usize>() as *const [i32; 2]) };
        // SAFETY: as above, for the second corner.
        let hi = unsafe { *(c.int(2).wrap::<usize>() as *const [i32; 2]) };
        *sink.borrow_mut() = (lo, hi);
        c.ret = Val::Int(1);
    });
    assert!(is_step_good_for_bridge(&*om, None, 10, 20, x1, z1));
    *seen.borrow()
}

/// Behaviour: the step's neighbourhood is the step grown by one cell on every side.
/// Why: `NetworkTool::IsStepGoodForBridge` queries the cells from the lower to the upper corner, each grown by one.
#[test]
fn off_checks_one_cell_around_the_step() {
    // The lateral margin is a published rule: hold the original rules while another test changes them.
    let _lock = crate::extension_hooks::test_lock::hold();
    assert_eq!(queried(true), ([9, 19], [11, 26]));
    assert_eq!(queried(false), ([9, 19], [16, 21]));
}

/// Behaviour: the published `bridge_step_lateral_padding` rule sets the margin beside the drag: 0 drops it, 2 widens
/// it; the original rules keep the original's one.
/// Why: the rule's default is the original game's.
#[test]
fn the_padding_rule_sets_the_lateral_margin() {
    use framework::extension::rules::RuleSet;
    {
        let _lock = crate::extension_hooks::test_lock::hold();
        assert_eq!(bridge_step_lateral_padding(), 1);
        assert_eq!(queried(true), ([9, 19], [11, 26]));
    }
    {
        let _lock = crate::extension_hooks::test_lock::publish(RuleSet {
            bridge_step_lateral_padding: 0,
            ..RuleSet::default()
        });
        assert_eq!(queried(true), ([10, 19], [10, 26]), "padding 0: no lateral margin");
        assert_eq!(queried(false), ([9, 20], [16, 20]));
    }
    let _lock =
        crate::extension_hooks::test_lock::publish(RuleSet { bridge_step_lateral_padding: 2, ..RuleSet::default() });
    assert_eq!(queried(true), ([8, 19], [12, 26]));
}

/// Behaviour: the published `straight_only_networks` rule decides by network type; without it the placement byte
/// decides.
/// Why: the rule's default (none) leaves the placement data to decide, as the original.
#[test]
fn the_straight_only_rule_decides_by_network_type() {
    use framework::extension::rules::RuleSet;
    {
        let _lock = crate::extension_hooks::test_lock::hold();
        assert!(straight_only_by(true, Some(3)));
        assert!(!straight_only_by(false, Some(3)));
    }
    let _lock = crate::extension_hooks::test_lock::publish(RuleSet {
        straight_only_networks: Some(1 << 3),
        ..RuleSet::default()
    });
    assert!(straight_only_by(false, Some(3)), "the rule makes Street straight-only");
    assert!(!straight_only_by(true, Some(0)), "the rule frees Road whatever the placement byte");
    assert!(!straight_only_by(true, Some(40)), "a type past the mask is not in it");
    assert!(straight_only_by(true, None), "no type: the placement byte");
    drop(_lock);
    let _none =
        crate::extension_hooks::test_lock::publish(RuleSet { straight_only_networks: Some(0), ..RuleSet::default() });
    assert!(!straight_only_by(true, Some(3)), "an empty mask: no network straight-only");
}

/// A decision handler that answers from the property's value.
fn value_decides(site: framework::extension::decide::Site, args: [i64; 4], current: i64) -> i64 {
    if site == framework::extension::decide::Site::BridgeObstruction { args[1] } else { current }
}

/// Behaviour: unsubscribed, a piece obstructs when its exemplar has the property; a subscriber answering the value
/// makes the value decide.
/// Why: the `BridgeObstruction` decision lets a mod change the original's answer.
#[test]
fn the_obstruction_decision_folds_a_subscriber() {
    use framework::extension::decide::{Site, install};
    let _lock = crate::extension_hooks::test_lock::hold();
    let cases = [(false, false), (true, false), (true, true)];
    let original: Vec<bool> = cases.iter().map(|&(has, value)| bridge_piece_obstructs(has, value)).collect();
    assert_eq!(original, [false, true, true]);
    install(value_decides, Site::BridgeObstruction.bit(), 0);
    let folded: Vec<bool> = cases.iter().map(|&(has, value)| bridge_piece_obstructs(has, value)).collect();
    assert_eq!(folded, [false, false, true]);
}
