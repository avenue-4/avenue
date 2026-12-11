//! This exists only in Avenue: whether the view reaches past the open city, read from the published rule values
//! ([`framework::extension::rules`]).
//!
//! Three rules shape what lies around the city: `region_edge_walls` (the terrain's edge walls; the original draws
//! them), `city_backdrop` (the neighbouring cities drawn around the city) and `seam_apron` (an apron over the seams
//! between cities). With every rule at its default, which is always the case with no mod running, nothing here
//! differs from the original. A rule asks for the horizon only in a live view: never in a deterministic run, nor
//! inside a [`framework::extension::render_scope::ThumbnailScope`] or
//! [`framework::extension::render_scope::ReadbackScope`], which must look as the original's.

use framework::extension::render_scope::live_view_allows_rules;
use framework::extension::rules::{self, RuleSet};

/// Whether `rules` ask for anything past the city's edge: no edge walls, a city backdrop or a seam apron.
#[must_use]
pub fn asks_for_horizon(rules: &RuleSet) -> bool {
    !rules.region_edge_walls || rules.city_backdrop || rules.seam_apron
}

/// Whether the view reaches past the city now: a rule asks for it in a live view.
#[must_use]
pub fn active() -> bool {
    rules::with_current(asks_for_horizon) && live_view_allows_rules()
}

/// Whether the neighbouring cities are drawn around the city now: the `city_backdrop` rule is on in a live view.
#[must_use]
pub fn city_backdrop() -> bool {
    rules::with_current(|r| r.city_backdrop) && live_view_allows_rules()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::publish_rules;
    use framework::extension::render_scope::{ReadbackScope, ThumbnailScope};

    /// Behaviour: the rules ask for the horizon when the edge walls are off, or a city backdrop or a seam apron is
    /// on; the defaults ask for nothing. Why: the defaults are the original game, which draws walls at
    /// the city's edge and nothing past it.
    #[test]
    fn each_rule_alone_asks_for_the_horizon() {
        assert!(!asks_for_horizon(&RuleSet::default()));
        assert!(asks_for_horizon(&RuleSet { region_edge_walls: false, ..RuleSet::default() }));
        assert!(asks_for_horizon(&RuleSet { city_backdrop: true, ..RuleSet::default() }));
        assert!(asks_for_horizon(&RuleSet { seam_apron: true, ..RuleSet::default() }));
    }

    /// Behaviour: the published rules decide: the default rules draw nothing past the
    /// city, the backdrop rule draws the horizon and the backdrop, the edge-walls and apron rules the horizon only;
    /// inside a thumbnail or readback scope nothing is drawn past the city whatever the rules say.
    /// Why: a mod draws the region
    /// around the city through the rules; thumbnails and read-back frames must look as the original's.
    #[test]
    fn the_rules_draw_the_horizon_in_a_live_view_only() {
        let _live = framework::clock::deterministic_on_this_thread(false);
        {
            let _rules = publish_rules(RuleSet::default());
            assert!(!active() && !city_backdrop());
        }
        {
            let _rules = publish_rules(RuleSet { city_backdrop: true, ..RuleSet::default() });
            assert!(active() && city_backdrop());
            {
                let _thumbnail = ThumbnailScope::enter();
                assert!(!active() && !city_backdrop(), "a thumbnail looks as the original's");
            }
            {
                let _readback = ReadbackScope::enter();
                assert!(!active() && !city_backdrop(), "a read-back frame looks as the original's");
            }
            let _deterministic = framework::clock::deterministic_on_this_thread(true);
            assert!(!active() && !city_backdrop(), "a deterministic run looks as the original's");
        }
        for rules in [
            RuleSet { region_edge_walls: false, ..RuleSet::default() },
            RuleSet { seam_apron: true, ..RuleSet::default() },
        ] {
            let _rules = publish_rules(rules.clone());
            assert!(active(), "{rules:?}");
            assert!(!city_backdrop(), "{rules:?}");
        }
    }
}
