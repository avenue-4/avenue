//! The `IntersectionTabStep` decision: one Tab / Shift+Tab press delivered twice (the Mac input path) can be taken
//! without a second step by a mod's handler; unsubscribed, every key-down steps, as in the original.
use super::*;

/// A decision handler that keeps its own latch, as a mod would: a Tab key-down after the first of a press keeps
/// the rule.
fn latched_by_handler(site: framework::extension::decide::Site, args: [i64; 4], current: i64) -> i64 {
    let tab = i64::from(VK_TAB);
    if site == framework::extension::decide::Site::IntersectionTabStep && args[2] == tab && args[0] > 1 {
        args[1]
    } else {
        current
    }
}

/// A decision handler that answers no rule id.
fn no_rule(_: framework::extension::decide::Site, _: [i64; 4], _: i64) -> i64 {
    -1
}

/// The rule after each event of `keys` (`Some(vkey)` a key-down, `None` a Tab key-up), from rule 7 whose neighbour
/// is the next id; `None` for a press taken without a step.
fn steps_of(keys: &[Option<u32>]) -> Vec<Option<u32>> {
    let t = ViewInputControlNetworkIntxTool::new(7);
    let mut rule = 7;
    let mut out = Vec::new();
    for key in keys {
        let Some(vkey) = *key else {
            t.on_key_up(VK_TAB, 0);
            continue;
        };
        let count = t.count_tab_down(vkey);
        let next = fold_rule_key_step(count, rule, vkey, Some(rule + 1));
        rule = next.unwrap_or(rule);
        out.push(next);
    }
    out
}

/// Behaviour: the Tab key-downs of one press are counted from 1, a Tab key-up or any other key-down starts again.
#[test]
fn tab_key_downs_are_counted_per_press() {
    let t = ViewInputControlNetworkIntxTool::new(7);
    assert_eq!(t.count_tab_down(VK_TAB), 1);
    assert_eq!(t.count_tab_down(VK_TAB), 2);
    t.on_key_up(VK_TAB, 0);
    assert_eq!(t.count_tab_down(VK_TAB), 1);
    assert_eq!(t.count_tab_down(VK_HOME), 0);
    assert_eq!(t.count_tab_down(VK_TAB), 1);
}

/// Behaviour: unsubscribed, every Tab key-down steps the rule, the second delivery of a press too; a handler keeping
/// its own latch swallows the duplicate deliveries; an answer that is no rule id keeps the game's step.
/// Why: the `IntersectionTabStep` decision lets a mod change the game's step per key-down.
#[test]
fn tab_step_decision_folds_a_handler() {
    use framework::extension::decide::{Site, install};
    let _lock = crate::extension_hooks::test_lock::hold();
    let keys = [Some(VK_TAB), Some(VK_TAB), None, Some(VK_TAB), Some(VK_HOME), Some(VK_TAB), Some(VK_TAB)];
    let original = steps_of(&keys);
    assert_eq!(original, [Some(8), Some(9), Some(10), Some(11), Some(12), Some(13)]);
    install(latched_by_handler, Site::IntersectionTabStep.bit(), 0);
    assert_eq!(steps_of(&keys), [Some(8), None, Some(9), Some(10), Some(11), None]);
    install(no_rule, Site::IntersectionTabStep.bit(), 0);
    assert_eq!(steps_of(&keys), original, "no rule id: the game's step");
}
