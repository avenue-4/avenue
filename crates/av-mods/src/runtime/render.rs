//! The render hints the mods asked for this session, after the host's checks. This exists only in
//! Avenue: the original has no mod API. A hint reaches this store only from a mod that holds the
//! `render-hints` capability, and only as [`RenderHint::clamped`] gives it back, so a reader never
//! sees NaN, a negative size or a pool past its safe range.

use avenue_mod_api::{RenderHint, RenderHintKind};

use crate::id::ModId;

/// The current hint of each kind (the last one applied wins) and who set it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RenderHints {
    hints: Vec<(RenderHint, ModId)>,
    revision: u64,
}

impl RenderHints {
    /// Stores a hint that already passed the host's checks, replacing the earlier one of its kind.
    pub(crate) fn set(&mut self, hint: RenderHint, by: ModId) {
        match self.hints.iter_mut().find(|(held, _)| held.kind() == hint.kind()) {
            Some(slot) => *slot = (hint, by),
            None => self.hints.push((hint, by)),
        }
        self.revision += 1;
    }

    /// The current hint of a kind.
    #[must_use]
    pub fn get(&self, kind: RenderHintKind) -> Option<RenderHint> {
        self.hints.iter().find(|(hint, _)| hint.kind() == kind).map(|(hint, _)| *hint)
    }

    /// The mod that set the current hint of a kind.
    #[must_use]
    pub fn set_by(&self, kind: RenderHintKind) -> Option<&ModId> {
        self.hints.iter().find(|(hint, _)| hint.kind() == kind).map(|(_, by)| by)
    }

    /// Every current hint, in the order its kind was first set.
    pub fn iter(&self) -> impl Iterator<Item = RenderHint> + '_ {
        self.hints.iter().map(|(hint, _)| *hint)
    }

    /// Goes up by one on every hint applied, so a reader can poll for changes cheaply.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }
}
