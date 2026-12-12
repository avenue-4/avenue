//! The previous-connection policy of the path search: which travel types check the previous-trip connection of a
//! cell, which ones share a group of words apart from the cell record's own, and which one rebuilds each group when
//! connections change.
//!
//! The policy comes from two rules: `PathPriorCheckTravelTypes` (the checked mask) and `PathPriorGroups` (the
//! group table). A mod that publishes the table drives the grouping itself; a mod that publishes only the mask (a
//! mod older than the table) gets [`PriorPolicy::from_legacy_mask`], the one documented mapping of the old
//! contract. With no rule at all the policy is [`PriorPolicy::ORIGINAL`].
//!
//! The simulator holds one resolved policy and its revision ([`super::TrafficSimulator::prior_policy`]): the live
//! searches, the gathered snapshot, the connection rebuild and the worker copies all read that one value.

use std::fmt;

use framework::extension::rules::{ORIGINAL_PATH_PRIOR_CHECK_TRAVEL_TYPES, PriorGroupRow, RuleSet};

use crate::path_finder::K_TRAVEL_MODE_TO_TRANSIT_NETWORK;

/// The groups of previous-connection words a cell keeps apart from its record ([`super::RailPriorWords`]).
pub const MAX_PRIOR_GROUPS: usize = 3;
/// The travel types of a path search.
pub const TRAVEL_TYPES: usize = 9;

/// The resolved previous-connection policy. `Copy`, so a search reads it without a lock or an allocation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PriorPolicy {
    /// The travel types whose previous-trip connection is checked, one bit each.
    pub checked: u64,
    /// Per travel type, the group of words it reads and writes; `None` reads the cell record's own words.
    group: [Option<u8>; TRAVEL_TYPES],
    /// The travel types whose paths rebuild their group's words when connections change, one bit each; always a
    /// subset of `checked`.
    rebuild_sources: u16,
}

/// Why a group table was refused. A refused table is never reinterpreted: the policy is then the original.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PriorPolicyError {
    /// A row names a travel type past the last one.
    TravelType(u8),
    /// Two rows name the same travel type.
    Duplicate(u8),
    /// A row names a group past [`MAX_PRIOR_GROUPS`].
    Group { travel_type: u8, group: u8 },
    /// A group in use has no rebuild source, or more than one.
    Sources { group: u8, count: u8 },
    /// A rebuild source whose travel type is not checked: its words would be built and never read.
    SourceNotChecked(u8),
    /// A walking or road travel type is grouped: those always read the record's words, which the road mode builds.
    RecordWordsOnly(u8),
}

impl fmt::Display for PriorPolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TravelType(t) => write!(f, "travel type {t} is not 0..{TRAVEL_TYPES}"),
            Self::Duplicate(t) => write!(f, "travel type {t} has two rows"),
            Self::Group { travel_type, group } => {
                write!(f, "travel type {travel_type} names group {group}, not 0..{MAX_PRIOR_GROUPS}")
            }
            Self::Sources { group, count } => write!(f, "group {group} has {count} rebuild sources, not one"),
            Self::SourceNotChecked(t) => write!(f, "rebuild source {t} is not a checked travel type"),
            Self::RecordWordsOnly(t) => write!(f, "travel type {t} walks or drives a road and keeps the cell's words"),
        }
    }
}

impl PriorPolicy {
    /// The original game: road types 1, 2 and 4 checked against the record's words, no group, no rebuild.
    pub const ORIGINAL: PriorPolicy = PriorPolicy {
        checked: ORIGINAL_PATH_PRIOR_CHECK_TRAVEL_TYPES,
        group: [None; TRAVEL_TYPES],
        rebuild_sources: 0,
    };

    /// Legacy-guest compatibility only: a guest built against the older API publishes only the checked mask `mask`
    /// and gets the grouping the engine applied before the group table existed. Kept isolated here until those
    /// guests publish `PathPriorGroups`; new guests must publish the table. Each checked type of the rail modes of
    /// [`K_TRAVEL_MODE_TO_TRANSIT_NETWORK`] gets its mode's group: train 3 and freight train 5 (mode 2) group 0,
    /// light rail 7 (mode 4) group 1, monorail 8 (mode 5) group 2; the lowest travel type of each mode is its
    /// rebuild source. The subway (6, mode 3) is left out and keeps reading the record's words: that is the old
    /// contract's choice, not something the transport data says, which is why the mapping is this fixed table and
    /// lives only here.
    #[must_use]
    pub fn from_legacy_mask(mask: u64) -> PriorPolicy {
        const LEGACY_GROUPS: [(usize, u8, bool); 4] = [(3, 0, true), (5, 0, false), (7, 1, true), (8, 2, true)];
        let mut policy = PriorPolicy { checked: mask, ..PriorPolicy::ORIGINAL };
        for (travel_type, group, source) in LEGACY_GROUPS {
            if mask >> travel_type & 1 != 0 {
                policy.group[travel_type] = Some(group);
                if source {
                    policy.rebuild_sources |= 1 << travel_type;
                }
            }
        }
        policy
    }

    /// The policy of the checked mask `mask` and the group table `rows`, checked whole.
    ///
    /// # Errors
    /// The first reason the table is refused.
    pub fn from_table(mask: u64, rows: &[PriorGroupRow]) -> Result<PriorPolicy, PriorPolicyError> {
        let mut policy = PriorPolicy { checked: mask, ..PriorPolicy::ORIGINAL };
        let mut sources = [0u8; MAX_PRIOR_GROUPS];
        for row in rows {
            let travel_type = usize::from(row.travel_type);
            if travel_type >= TRAVEL_TYPES {
                return Err(PriorPolicyError::TravelType(row.travel_type));
            }
            if policy.group[travel_type].is_some() {
                return Err(PriorPolicyError::Duplicate(row.travel_type));
            }
            if usize::from(row.group) >= MAX_PRIOR_GROUPS {
                return Err(PriorPolicyError::Group { travel_type: row.travel_type, group: row.group });
            }
            if K_TRAVEL_MODE_TO_TRANSIT_NETWORK[travel_type] <= 1 {
                return Err(PriorPolicyError::RecordWordsOnly(row.travel_type));
            }
            policy.group[travel_type] = Some(row.group);
            if row.rebuild_source {
                if mask >> travel_type & 1 == 0 {
                    return Err(PriorPolicyError::SourceNotChecked(row.travel_type));
                }
                sources[usize::from(row.group)] += 1;
                policy.rebuild_sources |= 1 << travel_type;
            }
        }
        for (group, count) in (0u8..).zip(sources) {
            let used = policy.group.contains(&Some(group));
            if used && count != 1 {
                return Err(PriorPolicyError::Sources { group, count });
            }
        }
        Ok(policy)
    }

    /// The policy `rules` give: the table when a mod published one, else the old contract's mapping of the mask.
    ///
    /// # Errors
    /// The reason a published table is refused.
    pub fn try_resolve(rules: &RuleSet) -> Result<PriorPolicy, PriorPolicyError> {
        match &rules.path_prior_groups {
            Some(rows) => PriorPolicy::from_table(rules.path_prior_check_travel_types, rows),
            None => Ok(PriorPolicy::from_legacy_mask(rules.path_prior_check_travel_types)),
        }
    }

    /// [`PriorPolicy::try_resolve`], with a refused table giving [`PriorPolicy::ORIGINAL`] (never the mask's
    /// legacy mapping, which would silently reinterpret the mod's data).
    #[must_use]
    pub fn resolve(rules: &RuleSet) -> PriorPolicy {
        PriorPolicy::try_resolve(rules).unwrap_or(PriorPolicy::ORIGINAL)
    }

    /// Whether travel type `travel_type` checks the previous-trip connection.
    #[must_use]
    pub fn checks(&self, travel_type: usize) -> bool {
        self.checked >> (travel_type & 63) & 1 != 0
    }

    /// The group of words travel type `travel_type` reads and writes; `None` for the cell record's own words.
    #[must_use]
    pub fn group_of(&self, travel_type: usize) -> Option<usize> {
        self.group.get(travel_type).copied().flatten().map(usize::from)
    }

    /// Whether travel type `travel_type`'s paths rebuild its group's words.
    #[must_use]
    pub fn rebuilds(&self, travel_type: usize) -> bool {
        travel_type < TRAVEL_TYPES && self.rebuild_sources >> travel_type & 1 != 0
    }

    /// Whether any group is rebuilt (the connection rebuild then asks about tunnel cells).
    #[must_use]
    pub fn any_rebuild(&self) -> bool {
        self.rebuild_sources != 0
    }

    /// The policy's group table, one row per grouped travel type in travel type order.
    #[must_use]
    pub fn rows(&self) -> Vec<PriorGroupRow> {
        (0u8..)
            .zip(self.group)
            .filter_map(|(travel_type, group)| {
                let group = group?;
                let rebuild_source = self.rebuilds(usize::from(travel_type));
                Some(PriorGroupRow { travel_type, group, rebuild_source })
            })
            .collect()
    }
}

impl Default for PriorPolicy {
    fn default() -> Self {
        PriorPolicy::ORIGINAL
    }
}
