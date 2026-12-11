//! Decision sites (API 1.1): points where the game computes an answer and lets mods change it.
//!
//! The game computes its own answer first, then folds it through every mod that registered the site
//! ([`crate::Registrar::decide`]), in load order: each gets the previous answer as `current` and returns a new one,
//! or `current` to leave it as it is. Two mods compose; there is no sentinel and no conflict table.
//!
//! A scalar site calls [`crate::Hooks::decide`] with four `i64` arguments (a float travels as its bits, `to_bits`);
//! a wasm guest answers it through the `avenue_decide` export, with no event to encode. A byte site
//! ([`DecisionSite::is_bytes`]) calls [`crate::Hooks::decide_bytes`] through [`crate::Hook::Decide`]. A decision is
//! pure: it is lent no host, so it can queue nothing, and its answer depends only on its inputs.

use crate::wire::{Wire, WireError};

/// A point where the game asks mods for a decision. The number is the site's wire id; a new site takes the next
/// free number at the end, and no number is ever reused or moved.
#[repr(u16)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DecisionSite {
    /// Args `(old_building_type, new_lot_config, stage, 0)`, `current = 0`; 1 retires the old stage's effect first.
    PortStageSwap = 0,
    /// Args `(dev_type, rail_width bits, avenue_width bits, road_width bits)` (`f32::to_bits`), `current` is 1 when
    /// the rail width is not zero.
    GrowthSideBonus = 1,
    /// Args `(row, width, start, 0)`, `current` is the game's end of the row.
    ThumbnailRowEnd = 2,
    /// Args `(x, z, network_type, is_tunnel)`, `current = 1`; asked at tunnel cells only.
    PriorRebuildCell = 3,
    /// Args `(deck_altitude bits, sea_level bits, gap, deck_obstructs)`, `current` is the game's answer.
    FerryCanPass = 4,
    /// Args `(tab_count, index, key, 0)`, `current` is the game's next index.
    IntersectionTabStep = 5,
    /// Args `(has_property, value, 0, 0)`, `current` is the game's answer.
    BridgeObstruction = 6,
    /// Args `(probability bits, viewport_width, viewport_height, 0)`, `current` is the game's answer.
    AccidentFirstCheck = 7,
    /// Args `(probability bits, viewport_width, viewport_height, 0)`, `current` is the game's probability bits.
    AccidentProbability = 8,
    /// Args `(occupied_wealth_mask, candidate_wealth_mask, 0, 0)`, `current = 1`; 0 keeps the occupant.
    GrowthReplaceOccupied = 9,
    /// Args `(command-line cursor type or -1, 0, 0, 0)`, `current` is the game's cursor type.
    CursorType = 10,
    /// Bytes: the input is the active advice ids loaded with the city (`u32` each, little-endian), the answer the
    /// ids to keep.
    AdvicesKeptOnLoad = 11,
}

impl DecisionSite {
    /// The number of sites: the ids are `0..COUNT`.
    pub const COUNT: usize = 12;

    /// Every site once, in id order: `ALL[id]` is the site of id `id`.
    pub const ALL: [DecisionSite; DecisionSite::COUNT] = [
        DecisionSite::PortStageSwap,
        DecisionSite::GrowthSideBonus,
        DecisionSite::ThumbnailRowEnd,
        DecisionSite::PriorRebuildCell,
        DecisionSite::FerryCanPass,
        DecisionSite::IntersectionTabStep,
        DecisionSite::BridgeObstruction,
        DecisionSite::AccidentFirstCheck,
        DecisionSite::AccidentProbability,
        DecisionSite::GrowthReplaceOccupied,
        DecisionSite::CursorType,
        DecisionSite::AdvicesKeptOnLoad,
    ];

    /// The site's stable wire id.
    #[must_use]
    pub const fn id(self) -> u16 {
        self as u16
    }

    /// The site of wire id `id`; `None` for a number no site has. One lookup in [`DecisionSite::ALL`].
    #[must_use]
    pub const fn from_id(id: u32) -> Option<DecisionSite> {
        let index = id as usize;
        if index < DecisionSite::COUNT { Some(DecisionSite::ALL[index]) } else { None }
    }

    /// Whether the site takes and answers bytes ([`crate::Hooks::decide_bytes`]) rather than a scalar.
    #[must_use]
    pub const fn is_bytes(self) -> bool {
        matches!(self, DecisionSite::AdvicesKeptOnLoad)
    }

    /// The site's bit in a [`DecisionSet`].
    const fn bit(self) -> u64 {
        1 << self as u16
    }
}

impl Wire for DecisionSite {
    fn encode(&self, out: &mut Vec<u8>) {
        self.id().encode(out);
    }
    /// A number no site has is `TooLarge`: the tag is two bytes, so it cannot be named in a `BadTag`.
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        DecisionSite::from_id(u32::from(u16::decode(input)?)).ok_or(WireError::TooLarge)
    }
}

/// A set of [`DecisionSite`]s, one bit per site id.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct DecisionSet(u64);

impl DecisionSet {
    pub const EMPTY: DecisionSet = DecisionSet(0);
    /// The bits a set may hold.
    const MASK: u64 = (1 << DecisionSite::COUNT) - 1;

    /// The set of the listed sites.
    #[must_use]
    pub fn of(sites: &[DecisionSite]) -> DecisionSet {
        sites.iter().fold(DecisionSet::EMPTY, |set, site| set.with(*site))
    }

    /// The set of `bits`, without the bits no site has.
    #[must_use]
    pub const fn from_bits(bits: u64) -> DecisionSet {
        DecisionSet(bits & DecisionSet::MASK)
    }

    #[must_use]
    pub const fn bits(self) -> u64 {
        self.0
    }

    #[must_use]
    pub const fn with(self, site: DecisionSite) -> DecisionSet {
        DecisionSet(self.0 | site.bit())
    }

    /// The sites of either set.
    #[must_use]
    pub const fn union(self, other: DecisionSet) -> DecisionSet {
        DecisionSet(self.0 | other.0)
    }

    pub fn insert(&mut self, site: DecisionSite) {
        *self = self.with(site);
    }

    #[must_use]
    pub const fn contains(self, site: DecisionSite) -> bool {
        self.0 & site.bit() != 0
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The sites in the set, in id order.
    pub fn iter(self) -> impl Iterator<Item = DecisionSite> {
        DecisionSite::ALL.into_iter().filter(move |site| self.contains(*site))
    }
}

impl Wire for DecisionSet {
    fn encode(&self, out: &mut Vec<u8>) {
        self.0.encode(out);
    }
    /// Bits no site has are `TooLarge`: a newer guest's set is refused rather than silently narrowed.
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        let bits = u64::decode(input)?;
        if bits & !DecisionSet::MASK != 0 {
            return Err(WireError::TooLarge);
        }
        Ok(DecisionSet(bits))
    }
}

#[cfg(test)]
mod tests {
    use super::{DecisionSet, DecisionSite};
    use crate::wire::{WireError, from_bytes, to_bytes};

    /// Behaviour: a set's bits decode back; a bit no site has is refused.
    /// Why: the host reads the set a guest declares; a set it cannot honour must not pass as a narrower one.
    #[test]
    fn a_set_with_unknown_bits_does_not_decode() {
        let set = DecisionSet::of(&[DecisionSite::AdvicesKeptOnLoad]);
        assert_eq!(from_bytes::<DecisionSet>(&to_bytes(&set)), Ok(set));
        assert_eq!(from_bytes::<DecisionSet>(&(1u64 << 12).to_le_bytes()), Err(WireError::TooLarge));
        let mut grown = DecisionSet::EMPTY;
        grown.insert(DecisionSite::CursorType);
        assert_eq!(grown, DecisionSet::from_bits(1 << 10));
    }
}
