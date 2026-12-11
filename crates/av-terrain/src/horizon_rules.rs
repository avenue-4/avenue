//! The region-horizon render rules the terrain reads: whether the region edges get their cross-section walls, whether
//! the open city is drawn against its neighbours (and so with its border line), and whether its edge cells take the
//! seamless colours.
//!
//! Each answer is the published rule ([`framework::extension::rules`]). A rule changes the picture only where a live
//! view may: never in a deterministic run, inside a thumbnail scope or inside a readback scope, so thumbnails, saved
//! images and the differential suites look as the original's. With the original rules every answer is the original
//! game's.

use framework::extension::{render_scope::live_view_allows_rules, rules};

/// Whether the cliffs and the water box follow the installed geometry's edge wall mask instead of walling every
/// region edge: the `region_edge_walls` rule is off in a live view (the original walls every edge).
#[must_use]
pub fn edge_walls_follow_geometry() -> bool {
    !rules::with_current(|r| r.region_edge_walls) && live_view_allows_rules()
}

/// Whether the open city is drawn against its neighbours, with its border line: the `city_backdrop` rule is on in a
/// live view (the original draws no backdrop).
#[must_use]
pub fn city_backdrop() -> bool {
    rules::with_current(|r| r.city_backdrop) && live_view_allows_rules()
}

/// Whether the open city's edge cells take the seamless colours of the apron: the `seam_apron` rule is on in a live
/// view (the original lights the edges with the city's own colours).
#[must_use]
pub fn seam_apron() -> bool {
    rules::with_current(|r| r.seam_apron) && live_view_allows_rules()
}

/// Serialises the tests of this crate that publish rules or install a decision handler: both are one per process.
#[cfg(test)]
pub(crate) mod test_lock {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    static LOCK: Mutex<()> = Mutex::new(());

    /// Holds the lock; puts the original rules back and removes any decision handler when dropped.
    pub(crate) struct Held {
        _guard: MutexGuard<'static, ()>,
    }

    impl Drop for Held {
        fn drop(&mut self) {
            framework::extension::rules::reset();
            framework::extension::decide::uninstall();
        }
    }

    /// Holds the lock with the original rules and no decision handler.
    pub(crate) fn hold() -> Held {
        let guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        framework::extension::rules::reset();
        framework::extension::decide::uninstall();
        Held { _guard: guard }
    }

    /// Holds the lock with the rules of a drawn region horizon published: no edge walls, a city backdrop and a seam
    /// apron.
    pub(crate) fn horizon_on() -> Held {
        publish(framework::extension::rules::RuleSet {
            region_edge_walls: false,
            city_backdrop: true,
            seam_apron: true,
            ..Default::default()
        })
    }

    /// Holds the lock with `rules` published.
    pub(crate) fn publish(rules: framework::extension::rules::RuleSet) -> Held {
        let held = hold();
        framework::extension::rules::publish(rules);
        held
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use framework::extension::rules::RuleSet;

    fn live() -> framework::clock::ThreadDeterministic {
        framework::clock::deterministic_on_this_thread(false)
    }

    /// Behaviour: with the original rules, every region edge is walled, no backdrop and no seam
    /// apron is drawn.
    /// Why: the defaults are the original game's picture.
    #[test]
    fn original_rules_keep_the_original_picture() {
        let _lock = test_lock::hold();
        let _live = live();
        assert!(!edge_walls_follow_geometry());
        assert!(!city_backdrop());
        assert!(!seam_apron());
    }

    /// Behaviour: each rule turns its own behaviour on and only its own.
    /// Why: the rules are how any mod draws the region horizon, without the engine naming the mod.
    #[test]
    fn each_rule_turns_its_own_behaviour_on() {
        let _live = live();
        {
            let _lock = test_lock::publish(RuleSet { region_edge_walls: false, ..RuleSet::default() });
            assert_eq!((edge_walls_follow_geometry(), city_backdrop(), seam_apron()), (true, false, false));
        }
        {
            let _lock = test_lock::publish(RuleSet { city_backdrop: true, ..RuleSet::default() });
            assert_eq!((edge_walls_follow_geometry(), city_backdrop(), seam_apron()), (false, true, false));
        }
        {
            let _lock = test_lock::publish(RuleSet { seam_apron: true, ..RuleSet::default() });
            assert_eq!((edge_walls_follow_geometry(), city_backdrop(), seam_apron()), (false, false, true));
        }
    }

    /// Behaviour: inside a thumbnail scope, a readback scope or a deterministic run the rules change nothing.
    /// Why: thumbnails, saved images and the differential suites must look as the original's.
    #[test]
    fn the_rules_never_reach_thumbnails_readbacks_or_deterministic_runs() {
        let _lock = test_lock::publish(RuleSet {
            region_edge_walls: false,
            city_backdrop: true,
            seam_apron: true,
            ..RuleSet::default()
        });
        {
            let _live = live();
            assert_eq!((edge_walls_follow_geometry(), city_backdrop(), seam_apron()), (true, true, true));
            let _thumbnail = framework::extension::render_scope::ThumbnailScope::enter();
            assert_eq!((edge_walls_follow_geometry(), city_backdrop(), seam_apron()), (false, false, false));
        }
        {
            let _live = live();
            let _readback = framework::extension::render_scope::ReadbackScope::enter();
            assert_eq!((edge_walls_follow_geometry(), city_backdrop(), seam_apron()), (false, false, false));
        }
        let _deterministic = framework::clock::deterministic_on_this_thread(true);
        assert_eq!((edge_walls_follow_geometry(), city_backdrop(), seam_apron()), (false, false, false));
    }
}
