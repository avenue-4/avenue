//! The rule values the running mods set (`Command::Rules`, capability `rules`), each mod's own set and their merge.
//!
//! Every mod keeps its own [`RuleSet`]. The engine reads one merged snapshot: the sets of the running mods laid
//! over each other in load order, the last one winning per [`avenue_mod_api::RuleKind`]. The snapshot is rebuilt at the
//! tick boundary and whenever the running set changes (a mod loaded, unloaded or switched off), so every site of one
//! tick reads the same rules. A kind no mod set keeps the game's own behaviour; rules are never saved.

use std::collections::BTreeMap;

use avenue_mod_api::{RuleCommand, RuleSet};

use crate::id::ModId;

/// The rules of every mod that set one, and the merged snapshot the engine reads.
#[derive(Debug, Default)]
pub struct RuleStore {
    per_mod: BTreeMap<ModId, RuleSet>,
    merged: RuleSet,
    /// Moves whenever the merged snapshot changes.
    revision: u64,
    /// A mod's set changed since the snapshot was merged.
    stale: bool,
}

impl RuleStore {
    /// Applies one checked rule command of `owner` to its own set; the snapshot follows at the next publish.
    pub(crate) fn apply(&mut self, owner: &ModId, command: &RuleCommand) {
        let set = self.per_mod.entry(owner.clone()).or_default();
        set.apply(command);
        if set.is_empty() {
            self.per_mod.remove(owner);
        }
        self.stale = true;
    }

    /// Drops every rule of a mod that is going away (unloaded or switched off).
    pub(crate) fn release(&mut self, owner: &ModId) {
        if self.per_mod.remove(owner).is_some() {
            self.stale = true;
        }
    }

    /// Makes the next publish merge again: the running set or its order changed.
    pub(crate) fn invalidate(&mut self) {
        self.stale = true;
    }

    /// Merges the sets of `order` (the running mods, in load order) into the snapshot when a set changed since the
    /// last merge; the revision moves only when the snapshot does.
    pub(crate) fn publish<'a>(&mut self, order: impl Iterator<Item = &'a ModId>) {
        if !self.stale {
            return;
        }
        self.stale = false;
        let mut merged = RuleSet::new();
        for id in order {
            if let Some(set) = self.per_mod.get(id) {
                merged.merge(set);
            }
        }
        if merged != self.merged {
            self.merged = merged;
            self.revision += 1;
        }
    }

    /// The rules of one mod, as it set them; `None` when it set none.
    #[must_use]
    pub fn of(&self, owner: &ModId) -> Option<&RuleSet> {
        self.per_mod.get(owner)
    }

    /// The published snapshot: every running mod's rules merged in load order.
    #[must_use]
    pub fn merged(&self) -> &RuleSet {
        &self.merged
    }

    /// Moves whenever [`RuleStore::merged`] changes.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::{Rule, RuleKind};

    use super::*;

    fn id(name: &str) -> ModId {
        ModId::new(name).expect("a valid id")
    }

    fn set(store: &mut RuleStore, owner: &str, rule: Rule) {
        store.apply(&id(owner), &RuleCommand::Set(rule));
    }

    /// Behaviour: two mods setting the same kind merge in load order, the later one winning; a kind only one sets
    /// is kept. Why: rules compose by load order, the same as every other mod override.
    #[test]
    fn rules_merge_last_wins_in_load_order() {
        let mut store = RuleStore::default();
        set(&mut store, "a", Rule::FerryMinClearance(10.0));
        set(&mut store, "a", Rule::OpaqueOverlayMarksCovered(false));
        set(&mut store, "b", Rule::FerryMinClearance(20.0));
        let (a, b) = (id("a"), id("b"));
        store.publish([&a, &b].into_iter());
        assert_eq!(store.merged().get(RuleKind::FerryMinClearance), Some(&Rule::FerryMinClearance(20.0)));
        assert_eq!(
            store.merged().get(RuleKind::OpaqueOverlayMarksCovered),
            Some(&Rule::OpaqueOverlayMarksCovered(false))
        );
        store.apply(&b, &RuleCommand::Reset(RuleKind::OpaqueOverlayMarksCovered));
        store.invalidate();
        store.publish([&b, &a].into_iter());
        assert_eq!(store.merged().get(RuleKind::FerryMinClearance), Some(&Rule::FerryMinClearance(10.0)));
    }

    /// Behaviour: with no mod's rules, the snapshot is empty: every rule is the original. A released mod's rules
    /// leave the snapshot at the next publish, and the revision moves only when the snapshot changes.
    #[test]
    fn no_mod_means_every_rule_is_the_original() {
        let mut store = RuleStore::default();
        store.publish(std::iter::empty());
        assert!(store.merged().is_empty());
        assert_eq!(store.revision(), 0);
        set(&mut store, "a", Rule::ExemplarPatching(true));
        let a = id("a");
        store.publish([&a].into_iter());
        assert_eq!(store.revision(), 1);
        store.publish([&a].into_iter());
        assert_eq!(store.revision(), 1, "nothing changed");
        store.release(&a);
        assert!(store.of(&a).is_none());
        store.publish([&a].into_iter());
        assert!(store.merged().is_empty());
        assert_eq!(store.revision(), 2);
    }

    /// Behaviour: a mod's rules reach the snapshot only while it is in the running order passed to the publish.
    #[test]
    fn only_running_mods_are_merged() {
        let mut store = RuleStore::default();
        set(&mut store, "a", Rule::ExemplarPatching(true));
        store.publish(std::iter::empty());
        assert!(store.merged().is_empty());
        assert!(store.of(&id("a")).is_some(), "kept for when it runs");
    }
}
