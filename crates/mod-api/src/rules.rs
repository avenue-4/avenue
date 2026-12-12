//! Rule values (API 1.1, [`Rule::PathPriorGroups`] 1.2): typed knobs a mod sets and the engine reads, each defaulting to the original game.
//!
//! A mod sets a rule with `Command::Rules(RuleCommand::Set(rule))` (capability `rules`). The engine merges every
//! running mod's rules in load order, the last one winning per [`RuleKind`], publishes the result at the next tick
//! boundary, and every site reads that snapshot. A kind no mod set keeps the original behaviour; rules are never
//! saved. [`RuleSet`] is that merge.
//!
//! `Rule` is a guest-to-host enum: a minor release may append variants (it is `#[non_exhaustive]`), each with the
//! next free tag; no tag is ever reused or moved.

use std::collections::BTreeMap;

use crate::types::Tgi;
use crate::ui::MAX_TEXT_BYTES;
use crate::wire::{wire_enum, wire_struct, wire_tag};

/// The widest city side a rule may ask for, in cells (the engine's own cap).
pub const MAX_CITY_SIDE: u32 = 1024;
/// City sides are whole region units of this many cells.
pub const REGION_UNIT_CELLS: u32 = 64;
/// The most region units a city may span per side.
pub const MAX_REGION_UNITS: u32 = MAX_CITY_SIDE / REGION_UNIT_CELLS;
/// The most network types one network-type list may name.
pub const MAX_NETWORK_TYPES: usize = 32;
/// The most entries of one of the small rule tables (ordinance fallbacks, travel-type flags).
pub const MAX_RULE_ENTRIES: usize = 64;
/// The most property read overrides.
pub const MAX_PROPERTY_OVERRIDES: usize = 256;
/// The most extra transport menu groups, and the most items in one.
pub const MAX_MENU_GROUPS: usize = 32;
/// The travel types a path search knows: walk, car, bus, train, truck, freight train, subway, light rail, monorail.
pub const TRAVEL_TYPES: usize = 9;
/// The most previous-connection groups a [`Rule::PathPriorGroups`] table may use (groups `0..MAX_PRIOR_GROUPS`).
pub const MAX_PRIOR_GROUPS: usize = 3;

/// How the plugin scan picks the files it reads.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PluginScan {
    /// Opens every file of the plugin folders (the original).
    OpenEveryFile,
    /// Opens only the files whose extension and magic bytes say they are packages.
    ExtensionAndMagic,
}

/// Which building styles the growth check accepts.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum StyleCheck {
    /// The current style only (the original).
    CurrentStyle,
    /// Every active style, as the original's lot-configuration check does.
    ActiveStyles,
}

/// How a night texture is looked up.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NightLookup {
    /// By instance id only (the original).
    IdOnly,
    /// In the model's group first, then by instance id.
    ModelGroupThenId,
}

/// The travel strategy an ordinance falls back to when its own does not apply.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OrdinanceTravelFallback {
    pub ordinance: u32,
    pub strategy: [i32; 9],
}

/// When a building type's `property` reads `when_value`, it reads as `read_as` instead.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PropertyReadOverride {
    pub building_type: u32,
    pub property: u32,
    pub when_value: u32,
    pub read_as: u32,
}

/// An extra group of the transport build menu.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MenuGroup {
    pub id: u32,
    pub label: String,
    pub icon: Option<Tgi>,
    /// The menu items the group holds.
    pub items: Vec<u32>,
}

/// The networks a travel type may use, one bit per network type.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TravelTypeFlags {
    pub travel_type: u8,
    pub networks: u32,
}

/// One row of a [`Rule::PathPriorGroups`] table: travel type `travel_type` checks the previous-connection words of
/// group `group`, and, when `rebuild_source`, its own paths rebuild that group's words when connections change.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PriorGroupRow {
    /// The travel type, `0..TRAVEL_TYPES`.
    pub travel_type: u8,
    /// The group whose words the travel type reads and writes, `0..MAX_PRIOR_GROUPS`.
    pub group: u8,
    /// Whether the travel type's paths rebuild the group's words; exactly one row per group in use says so.
    pub rebuild_source: bool,
}

/// One rule value. Its tag on the wire is its [`RuleKind`]'s.
#[non_exhaustive]
#[derive(Clone, PartialEq, Debug)]
pub enum Rule {
    /// Per start edge (west, north, east, south), the destination edges a neighbour commute may use, one bit per
    /// edge in the same order. The original allows every edge (`[0b1111; 4]`).
    NeighborCommuteEdges([u8; 4]),
    /// The travel types whose prior is checked before a path search (the original is `0x16`).
    PathPriorCheckTravelTypes(u64),
    /// For each wealth (low, medium, high), the wealth whose trip capacity it reads (each 0..=2).
    TripCapacityWealthSource([u8; 3]),
    PluginScan(PluginScan),
    OrdinanceTravelStrategyFallback(Vec<OrdinanceTravelFallback>),
    /// Whether the ordinance cuts car volume.
    OrdinanceCarVolumeCut {
        ordinance: u32,
        applies: bool,
    },
    PropertyReadOverrides(Vec<PropertyReadOverride>),
    /// The path types mirrored for left-hand traffic, one bit each.
    LeftHandMirroredPathTypes(u32),
    /// The order the two seaport trip factors are applied in: a permutation of `[0, 1]`.
    SeaportTripFactorOrder([u8; 2]),
    BuildingStyleCheck(StyleCheck),
    NightTextureLookup(NightLookup),
    /// The icon instance a menu item without one shows; `None` shows none (the original).
    MissingMenuIcon(Option<u32>),
    /// Whether an opaque overlay marks the cells under it as covered (the original does).
    OpaqueOverlayMarksCovered(bool),
    /// Whether the exemplar patch cohorts of the plugins are applied as exemplars load.
    ExemplarPatching(bool),
    /// Whether the mod's network rule overrides replace the game's for the rules it claims.
    ClaimRul2Overrides(bool),
    /// The networks that may only be dragged straight, one bit per network type; `None` restricts none.
    StraightOnlyNetworks(Option<u32>),
    /// The networks whose stubs connect on their own, one bit per network type.
    AutoConnectStubNetworks(u32),
    /// The network types routed through tunnels, in the order they are tried.
    TunnelRoutedNetworkTypes(Vec<u32>),
    /// The least clearance a ferry needs under a bridge, in metres (the original is 30).
    FerryMinClearance(f32),
    TransportMenuExtraGroups(Vec<MenuGroup>),
    /// The extra networks the transport map shows, one bit per network type.
    TransportMapExtraNetworks(u32),
    /// The networks that give a lot road access, one bit per network type (the original is `0x449`).
    LotRoadAccessNetworks(u32),
    /// The networks a lot may face, and those among them it faces only when nothing else is there.
    LotFacingNetworks {
        mask: u32,
        low_priority: u32,
    },
    /// The network type of each of the thirteen transit network slots.
    TransitNetworkTypes([u32; 13]),
    TravelTypeNetworkFlags(Vec<TravelTypeFlags>),
    /// The cells left free beside each bridge step (the original is 1).
    BridgeStepLateralPadding(u8),
    /// The widest city side, in cells: whole region units of [`REGION_UNIT_CELLS`], at most [`MAX_CITY_SIDE`]
    /// (the original is 256).
    MaxCitySide(u32),
    /// The most region units a city spans per side, 1..=[`MAX_REGION_UNITS`] (the original is 4).
    MaxRegionUnits(u32),
    /// Whether the region screen draws walls at the region's edge.
    RegionEdgeWalls(bool),
    /// Whether a backdrop is drawn around the city.
    CityBackdrop(bool),
    /// Whether an apron is drawn over the seams between cities.
    SeamApron(bool),
    /// API 1.2: which travel types share previous-connection words, and which one rebuilds each group. A travel
    /// type without a row reads its cell's own words. Without this rule the engine maps
    /// [`Rule::PathPriorCheckTravelTypes`] to its legacy grouping, so older mods keep their behaviour.
    PathPriorGroups(Vec<PriorGroupRow>),
}

/// The kind of a [`Rule`], without its value. The number is the wire tag of the kind and of its rule.
#[non_exhaustive]
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum RuleKind {
    NeighborCommuteEdges = 0,
    PathPriorCheckTravelTypes = 1,
    TripCapacityWealthSource = 2,
    PluginScan = 3,
    OrdinanceTravelStrategyFallback = 4,
    OrdinanceCarVolumeCut = 5,
    PropertyReadOverrides = 6,
    LeftHandMirroredPathTypes = 7,
    SeaportTripFactorOrder = 8,
    BuildingStyleCheck = 9,
    NightTextureLookup = 10,
    MissingMenuIcon = 11,
    OpaqueOverlayMarksCovered = 12,
    ExemplarPatching = 13,
    ClaimRul2Overrides = 14,
    StraightOnlyNetworks = 15,
    AutoConnectStubNetworks = 16,
    TunnelRoutedNetworkTypes = 17,
    FerryMinClearance = 18,
    TransportMenuExtraGroups = 19,
    TransportMapExtraNetworks = 20,
    LotRoadAccessNetworks = 21,
    LotFacingNetworks = 22,
    TransitNetworkTypes = 23,
    TravelTypeNetworkFlags = 24,
    BridgeStepLateralPadding = 25,
    MaxCitySide = 26,
    MaxRegionUnits = 27,
    RegionEdgeWalls = 28,
    CityBackdrop = 29,
    SeamApron = 30,
    PathPriorGroups = 31,
}

impl RuleKind {
    /// The number of kinds: the tags are `0..COUNT`.
    pub const COUNT: usize = 32;

    /// Every kind once, in tag order: `ALL[tag]` is the kind of tag `tag`.
    pub const ALL: [RuleKind; RuleKind::COUNT] = [
        RuleKind::NeighborCommuteEdges,
        RuleKind::PathPriorCheckTravelTypes,
        RuleKind::TripCapacityWealthSource,
        RuleKind::PluginScan,
        RuleKind::OrdinanceTravelStrategyFallback,
        RuleKind::OrdinanceCarVolumeCut,
        RuleKind::PropertyReadOverrides,
        RuleKind::LeftHandMirroredPathTypes,
        RuleKind::SeaportTripFactorOrder,
        RuleKind::BuildingStyleCheck,
        RuleKind::NightTextureLookup,
        RuleKind::MissingMenuIcon,
        RuleKind::OpaqueOverlayMarksCovered,
        RuleKind::ExemplarPatching,
        RuleKind::ClaimRul2Overrides,
        RuleKind::StraightOnlyNetworks,
        RuleKind::AutoConnectStubNetworks,
        RuleKind::TunnelRoutedNetworkTypes,
        RuleKind::FerryMinClearance,
        RuleKind::TransportMenuExtraGroups,
        RuleKind::TransportMapExtraNetworks,
        RuleKind::LotRoadAccessNetworks,
        RuleKind::LotFacingNetworks,
        RuleKind::TransitNetworkTypes,
        RuleKind::TravelTypeNetworkFlags,
        RuleKind::BridgeStepLateralPadding,
        RuleKind::MaxCitySide,
        RuleKind::MaxRegionUnits,
        RuleKind::RegionEdgeWalls,
        RuleKind::CityBackdrop,
        RuleKind::SeamApron,
        RuleKind::PathPriorGroups,
    ];

    /// The kind's wire tag.
    #[must_use]
    pub const fn tag(self) -> u8 {
        self as u8
    }

    /// The kind of wire tag `tag`; `None` for a tag no kind has.
    #[must_use]
    pub const fn from_tag(tag: u8) -> Option<RuleKind> {
        let index = tag as usize;
        if index < RuleKind::COUNT { Some(RuleKind::ALL[index]) } else { None }
    }
}

impl Rule {
    /// The kind of the rule.
    #[must_use]
    pub const fn kind(&self) -> RuleKind {
        match self {
            Rule::NeighborCommuteEdges(_) => RuleKind::NeighborCommuteEdges,
            Rule::PathPriorCheckTravelTypes(_) => RuleKind::PathPriorCheckTravelTypes,
            Rule::TripCapacityWealthSource(_) => RuleKind::TripCapacityWealthSource,
            Rule::PluginScan(_) => RuleKind::PluginScan,
            Rule::OrdinanceTravelStrategyFallback(_) => RuleKind::OrdinanceTravelStrategyFallback,
            Rule::OrdinanceCarVolumeCut { .. } => RuleKind::OrdinanceCarVolumeCut,
            Rule::PropertyReadOverrides(_) => RuleKind::PropertyReadOverrides,
            Rule::LeftHandMirroredPathTypes(_) => RuleKind::LeftHandMirroredPathTypes,
            Rule::SeaportTripFactorOrder(_) => RuleKind::SeaportTripFactorOrder,
            Rule::BuildingStyleCheck(_) => RuleKind::BuildingStyleCheck,
            Rule::NightTextureLookup(_) => RuleKind::NightTextureLookup,
            Rule::MissingMenuIcon(_) => RuleKind::MissingMenuIcon,
            Rule::OpaqueOverlayMarksCovered(_) => RuleKind::OpaqueOverlayMarksCovered,
            Rule::ExemplarPatching(_) => RuleKind::ExemplarPatching,
            Rule::ClaimRul2Overrides(_) => RuleKind::ClaimRul2Overrides,
            Rule::StraightOnlyNetworks(_) => RuleKind::StraightOnlyNetworks,
            Rule::AutoConnectStubNetworks(_) => RuleKind::AutoConnectStubNetworks,
            Rule::TunnelRoutedNetworkTypes(_) => RuleKind::TunnelRoutedNetworkTypes,
            Rule::FerryMinClearance(_) => RuleKind::FerryMinClearance,
            Rule::TransportMenuExtraGroups(_) => RuleKind::TransportMenuExtraGroups,
            Rule::TransportMapExtraNetworks(_) => RuleKind::TransportMapExtraNetworks,
            Rule::LotRoadAccessNetworks(_) => RuleKind::LotRoadAccessNetworks,
            Rule::LotFacingNetworks { .. } => RuleKind::LotFacingNetworks,
            Rule::TransitNetworkTypes(_) => RuleKind::TransitNetworkTypes,
            Rule::TravelTypeNetworkFlags(_) => RuleKind::TravelTypeNetworkFlags,
            Rule::BridgeStepLateralPadding(_) => RuleKind::BridgeStepLateralPadding,
            Rule::MaxCitySide(_) => RuleKind::MaxCitySide,
            Rule::MaxRegionUnits(_) => RuleKind::MaxRegionUnits,
            Rule::RegionEdgeWalls(_) => RuleKind::RegionEdgeWalls,
            Rule::CityBackdrop(_) => RuleKind::CityBackdrop,
            Rule::SeamApron(_) => RuleKind::SeamApron,
            Rule::PathPriorGroups(_) => RuleKind::PathPriorGroups,
        }
    }

    /// Whether the host takes the rule: values in their ranges, lists within their caps.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            Rule::NeighborCommuteEdges(edges) if edges.iter().any(|mask| *mask > 0b1111) => {
                Err("a commute edge mask has bits past the four edges".to_owned())
            }
            Rule::TripCapacityWealthSource(sources) if sources.iter().any(|wealth| *wealth > 2) => {
                Err("a trip capacity wealth is not 0..=2".to_owned())
            }
            Rule::SeaportTripFactorOrder(order) if *order != [0, 1] && *order != [1, 0] => {
                Err(format!("the seaport factor order {order:?} is not a permutation of [0, 1]"))
            }
            Rule::FerryMinClearance(metres) if !metres.is_finite() || *metres < 0.0 => {
                Err(format!("the ferry clearance {metres} is not a distance"))
            }
            Rule::MaxCitySide(cells)
                if !(REGION_UNIT_CELLS..=MAX_CITY_SIDE).contains(cells) || cells % REGION_UNIT_CELLS != 0 =>
            {
                Err(format!("a city side of {cells} cells is not whole region units up to {MAX_CITY_SIDE}"))
            }
            Rule::MaxRegionUnits(units) if !(1..=MAX_REGION_UNITS).contains(units) => {
                Err(format!("{units} region units is not 1..={MAX_REGION_UNITS}"))
            }
            Rule::TunnelRoutedNetworkTypes(types) => within("tunnel network types", types.len(), MAX_NETWORK_TYPES),
            Rule::OrdinanceTravelStrategyFallback(entries) => {
                within("ordinance fallbacks", entries.len(), MAX_RULE_ENTRIES)
            }
            Rule::TravelTypeNetworkFlags(entries) => within("travel type flags", entries.len(), MAX_RULE_ENTRIES),
            Rule::PropertyReadOverrides(entries) => {
                within("property read overrides", entries.len(), MAX_PROPERTY_OVERRIDES)
            }
            Rule::TransportMenuExtraGroups(groups) => {
                within("menu groups", groups.len(), MAX_MENU_GROUPS)?;
                groups.iter().try_for_each(|group| {
                    if group.label.len() > MAX_TEXT_BYTES {
                        return Err(format!("a menu group label is over {MAX_TEXT_BYTES} bytes"));
                    }
                    within("menu group items", group.items.len(), MAX_MENU_GROUPS)
                })
            }
            Rule::PathPriorGroups(rows) => check_prior_groups(rows),
            _ => Ok(()),
        }
    }
}

/// The structural checks of a [`Rule::PathPriorGroups`] table.
fn check_prior_groups(rows: &[PriorGroupRow]) -> Result<(), String> {
    within("prior group rows", rows.len(), TRAVEL_TYPES)?;
    let mut seen = 0u16;
    let mut sources = [0u8; MAX_PRIOR_GROUPS];
    let mut used = [false; MAX_PRIOR_GROUPS];
    for row in rows {
        let travel_type = usize::from(row.travel_type);
        if travel_type >= TRAVEL_TYPES {
            return Err(format!("travel type {travel_type} is not 0..{TRAVEL_TYPES}"));
        }
        if seen & (1 << travel_type) != 0 {
            return Err(format!("travel type {travel_type} has two rows"));
        }
        seen |= 1 << travel_type;
        let group = usize::from(row.group);
        if group >= MAX_PRIOR_GROUPS {
            return Err(format!("prior group {group} is not 0..{MAX_PRIOR_GROUPS}"));
        }
        used[group] = true;
        sources[group] += u8::from(row.rebuild_source);
    }
    match (0..MAX_PRIOR_GROUPS).find(|&group| used[group] && sources[group] != 1) {
        Some(group) => Err(format!("prior group {group} has {} rebuild sources, not one", sources[group])),
        None => Ok(()),
    }
}

fn within(what: &str, count: usize, cap: usize) -> Result<(), String> {
    if count > cap { Err(format!("{count} {what} is over the cap of {cap}")) } else { Ok(()) }
}

/// What a mod does to its rules.
#[derive(Clone, PartialEq, Debug)]
pub enum RuleCommand {
    /// Sets one rule, replacing the mod's earlier value of the same kind.
    Set(Rule),
    /// Drops the mod's value of one kind; the engine reads the next mod's, or the original.
    Reset(RuleKind),
    /// Drops every rule of the mod.
    ResetAll,
}

impl RuleCommand {
    /// Whether the host takes the command.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            RuleCommand::Set(rule) => rule.check(),
            RuleCommand::Reset(_) | RuleCommand::ResetAll => Ok(()),
        }
    }
}

/// Rules merged by kind, the last set winning: one mod's rules, or every running mod's in load order.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct RuleSet {
    rules: BTreeMap<RuleKind, Rule>,
}

impl RuleSet {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one command.
    pub fn apply(&mut self, command: &RuleCommand) {
        match command {
            RuleCommand::Set(rule) => self.set(rule.clone()),
            RuleCommand::Reset(kind) => {
                self.rules.remove(kind);
            }
            RuleCommand::ResetAll => self.rules.clear(),
        }
    }

    /// Sets a rule, replacing the value of its kind.
    pub fn set(&mut self, rule: Rule) {
        self.rules.insert(rule.kind(), rule);
    }

    /// Lays `later` over this set: every kind `later` holds wins (the next mod in load order).
    pub fn merge(&mut self, later: &RuleSet) {
        for rule in later.iter() {
            self.set(rule.clone());
        }
    }

    /// The value of a kind; `None` keeps the original behaviour.
    #[must_use]
    pub fn get(&self, kind: RuleKind) -> Option<&Rule> {
        self.rules.get(&kind)
    }

    /// The rules, in kind order.
    pub fn iter(&self) -> impl Iterator<Item = &Rule> {
        self.rules.values()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }
}

wire_tag!(PluginScan { OpenEveryFile = 0, ExtensionAndMagic = 1 });
wire_tag!(StyleCheck { CurrentStyle = 0, ActiveStyles = 1 });
wire_tag!(NightLookup { IdOnly = 0, ModelGroupThenId = 1 });
wire_struct!(OrdinanceTravelFallback { ordinance, strategy });
wire_struct!(PropertyReadOverride { building_type, property, when_value, read_as });
wire_struct!(MenuGroup { id, label, icon, items });
wire_struct!(TravelTypeFlags { travel_type, networks });
wire_struct!(PriorGroupRow { travel_type, group, rebuild_source });
wire_tag!(RuleKind {
    NeighborCommuteEdges = 0,
    PathPriorCheckTravelTypes = 1,
    TripCapacityWealthSource = 2,
    PluginScan = 3,
    OrdinanceTravelStrategyFallback = 4,
    OrdinanceCarVolumeCut = 5,
    PropertyReadOverrides = 6,
    LeftHandMirroredPathTypes = 7,
    SeaportTripFactorOrder = 8,
    BuildingStyleCheck = 9,
    NightTextureLookup = 10,
    MissingMenuIcon = 11,
    OpaqueOverlayMarksCovered = 12,
    ExemplarPatching = 13,
    ClaimRul2Overrides = 14,
    StraightOnlyNetworks = 15,
    AutoConnectStubNetworks = 16,
    TunnelRoutedNetworkTypes = 17,
    FerryMinClearance = 18,
    TransportMenuExtraGroups = 19,
    TransportMapExtraNetworks = 20,
    LotRoadAccessNetworks = 21,
    LotFacingNetworks = 22,
    TransitNetworkTypes = 23,
    TravelTypeNetworkFlags = 24,
    BridgeStepLateralPadding = 25,
    MaxCitySide = 26,
    MaxRegionUnits = 27,
    RegionEdgeWalls = 28,
    CityBackdrop = 29,
    SeamApron = 30,
    PathPriorGroups = 31,
});
wire_enum!(Rule {
    0 => NeighborCommuteEdges(edges),
    1 => PathPriorCheckTravelTypes(mask),
    2 => TripCapacityWealthSource(sources),
    3 => PluginScan(scan),
    4 => OrdinanceTravelStrategyFallback(entries),
    5 => OrdinanceCarVolumeCut { ordinance, applies },
    6 => PropertyReadOverrides(entries),
    7 => LeftHandMirroredPathTypes(mask),
    8 => SeaportTripFactorOrder(order),
    9 => BuildingStyleCheck(check),
    10 => NightTextureLookup(lookup),
    11 => MissingMenuIcon(icon),
    12 => OpaqueOverlayMarksCovered(covered),
    13 => ExemplarPatching(on),
    14 => ClaimRul2Overrides(on),
    15 => StraightOnlyNetworks(mask),
    16 => AutoConnectStubNetworks(mask),
    17 => TunnelRoutedNetworkTypes(types),
    18 => FerryMinClearance(metres),
    19 => TransportMenuExtraGroups(groups),
    20 => TransportMapExtraNetworks(mask),
    21 => LotRoadAccessNetworks(mask),
    22 => LotFacingNetworks { mask, low_priority },
    23 => TransitNetworkTypes(types),
    24 => TravelTypeNetworkFlags(entries),
    25 => BridgeStepLateralPadding(cells),
    26 => MaxCitySide(cells),
    27 => MaxRegionUnits(units),
    28 => RegionEdgeWalls(on),
    29 => CityBackdrop(on),
    30 => SeamApron(on),
    31 => PathPriorGroups(rows),
});
wire_enum!(RuleCommand { 0 => Set(rule), 1 => Reset(kind), 2 => ResetAll });

#[cfg(test)]
mod tests {
    use super::{MAX_PRIOR_GROUPS, PriorGroupRow, Rule, RuleCommand, RuleKind, RuleSet};

    /// Behaviour: merging a later mod's set lays its kinds over the earlier one's and keeps the kinds only the
    /// earlier one set.
    /// Why: the engine merges the running mods' rules in load order, the last one winning per kind.
    #[test]
    fn a_later_set_wins_per_kind() {
        let mut first = RuleSet::new();
        first.apply(&RuleCommand::Set(Rule::MaxCitySide(512)));
        first.apply(&RuleCommand::Set(Rule::SeamApron(true)));
        let mut second = RuleSet::new();
        second.apply(&RuleCommand::Set(Rule::MaxCitySide(1024)));
        first.merge(&second);
        assert_eq!(first.get(RuleKind::MaxCitySide), Some(&Rule::MaxCitySide(1024)));
        assert_eq!(first.get(RuleKind::SeamApron), Some(&Rule::SeamApron(true)));
        assert_eq!(first.len(), 2);
        assert_eq!(second.len(), 1, "the later set is unchanged");
    }

    fn row(travel_type: u8, group: u8, rebuild_source: bool) -> PriorGroupRow {
        PriorGroupRow { travel_type, group, rebuild_source }
    }

    /// Behaviour: a prior group table is taken when every travel type is below 9 and named once, every group is
    /// below [`MAX_PRIOR_GROUPS`] and every group in use has exactly one rebuild source; any other table is refused
    /// whole.
    /// Why: the engine keeps one word set per group and rebuilds each from one source's paths; a malformed table
    /// would index past the words or leave a group without a source.
    #[test]
    fn a_prior_group_table_is_checked() {
        let legacy = vec![row(3, 0, true), row(5, 0, false), row(7, 1, true), row(8, 2, true)];
        assert_eq!(Rule::PathPriorGroups(legacy).check(), Ok(()));
        assert_eq!(Rule::PathPriorGroups(Vec::new()).check(), Ok(()), "no group at all");
        assert_eq!(Rule::PathPriorGroups(vec![row(7, 0, true), row(8, 0, false)]).check(), Ok(()));
        let refused = [
            ("travel type 9", vec![row(9, 0, true)]),
            ("group past the cap", vec![row(3, MAX_PRIOR_GROUPS as u8, true)]),
            ("duplicate travel type", vec![row(3, 0, true), row(3, 1, true)]),
            ("group without a source", vec![row(3, 0, false)]),
            ("group with two sources", vec![row(3, 0, true), row(7, 0, true)]),
        ];
        for (why, rows) in refused {
            assert!(Rule::PathPriorGroups(rows).check().is_err(), "{why}");
        }
        let too_many: Vec<_> = (0..10).map(|t| row(t, 0, t == 0)).collect();
        assert!(Rule::PathPriorGroups(too_many).check().is_err(), "more rows than travel types");
    }
}
