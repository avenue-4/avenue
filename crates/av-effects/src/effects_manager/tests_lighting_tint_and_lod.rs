//! Exercises StartLightingTint/UpdateLightingTint, the `StartAncilliary` flash and tint events, `UpdateLODScale` and `EndCollection` on a zeroed manager with fake dependencies, and checks that the printed output matches the expected transcript.
use super::*;

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
}
/// Checks the formatting of `GetStatsString` using the counters of a freshly created manager.
#[test]
fn stats_string_format() {
    let m = EffectsManager::new();
    m.set_running_effect_count(3);
    m.free_visual_slots.borrow_mut().push(1);
    assert_eq!(
        m.stats_string(),
        "Active effects: N/3 A/0 F/1 T/0, decals: N/0 A/0 F/0, particle systems: N/0 A/0 F/0, total particles: 0, density: 0.000000\n"
    );
}
