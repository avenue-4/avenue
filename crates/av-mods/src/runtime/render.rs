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

    /// Forgets the hints `id` still holds (a kind another mod set since is not its any more) and gives back, in kind
    /// order, the value that puts the renderer back as it is with no mod for each of those kinds that has one
    /// ([`renderer_default`]). Nothing for a mod that holds none.
    pub(crate) fn release(&mut self, id: &ModId) -> Vec<RenderHint> {
        let mut defaults: Vec<RenderHint> = self
            .hints
            .iter()
            .filter(|(_, by)| by == id)
            .filter_map(|(hint, _)| renderer_default(hint.kind()))
            .collect();
        defaults.sort_by_key(|hint| hint.kind());
        let before = self.hints.len();
        self.hints.retain(|(_, by)| by != id);
        if self.hints.len() != before {
            self.revision += 1;
        }
        defaults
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

/// The hint of `kind` that puts the renderer back as it draws with no mod: `CasStrength(0)` (no sharpening) and
/// `Anisotropy(1)` (the original's sampler level). `None` for the kinds the renderer reads only from the store, which
/// then holds no hint of that kind, and for `ZoomLodBias`, whose property the game may hold at a value of its own.
#[must_use]
pub(crate) fn renderer_default(kind: RenderHintKind) -> Option<RenderHint> {
    match kind {
        RenderHintKind::CasStrength => Some(RenderHint::CasStrength(0)),
        RenderHintKind::Anisotropy => Some(RenderHint::Anisotropy(1)),
        RenderHintKind::VehicleFadeDistance
        | RenderHintKind::MaxAutomataVehicles
        | RenderHintKind::TexturePoolMb
        | RenderHintKind::LabelCacheMb
        | RenderHintKind::PauseSimOnScroll
        | RenderHintKind::ZoomLodBias => None,
    }
}
