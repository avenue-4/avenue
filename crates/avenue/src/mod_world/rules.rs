//! The mods' rule values (`Command::Rules`), translated for the engine.
//!
//! Each mod's rules are kept apart, by owner, in the order the owners first set one (the order the mods register,
//! which is load order). [`publish_current`] merges them, the later owner winning per kind, turns the merge into
//! the engine's own [`framework::extension::rules::RuleSet`] and publishes it; it runs once per frame, outside every
//! mod call, and only when a rule changed. A kind no mod set keeps the original game's value. Rules are never saved.
//!
//! The runtime keeps the rules of the running mods itself (`av_mods::Mods::merged_rules`); [`sync_session`] takes
//! that merge whenever its revision moves, and it lies under the rules set through the table here.

use std::sync::{Mutex, PoisonError};

use avenue_mod_api::{Rule, RuleCommand};
use framework::extension::rules as engine;

/// Every mod's own rules, in the order the owners first set one.
#[derive(Default, Debug)]
struct RuleTable {
    /// The running mods' merge as the runtime keeps it, under every owner's rules; `None` while it holds no rule.
    session: Option<avenue_mod_api::RuleSet>,
    /// The runtime's rules revision `session` was taken at; `None` before the first take.
    session_revision: Option<u64>,
    owners: Vec<(String, avenue_mod_api::RuleSet)>,
    /// Whether a rule changed since the last publish.
    changed: bool,
}

impl RuleTable {
    const fn new() -> Self {
        RuleTable { session: None, session_revision: None, owners: Vec::new(), changed: false }
    }

    /// Takes the runtime's merge when `revision` is not the one taken last.
    fn sync_session(&mut self, revision: u64, merged: &avenue_mod_api::RuleSet) {
        if self.session_revision == Some(revision) {
            return;
        }
        self.session_revision = Some(revision);
        let same = match &self.session {
            Some(held) => held == merged,
            None => merged.is_empty(),
        };
        if !same {
            self.session = (!merged.is_empty()).then(|| merged.clone());
            self.changed = true;
        }
    }

    /// Forgets the runtime's merge (its session ended, or a new one starts).
    fn forget_session(&mut self) {
        self.session_revision = None;
        if self.session.take().is_some() {
            self.changed = true;
        }
    }

    /// Applies one of `owner`'s commands. An owner left with no rule is dropped.
    fn apply(&mut self, owner: &str, command: &RuleCommand) {
        let index = match self.owners.iter().position(|(held, _)| held == owner) {
            Some(index) => index,
            None if matches!(command, RuleCommand::Set(_)) => {
                self.owners.push((owner.to_owned(), avenue_mod_api::RuleSet::new()));
                self.owners.len() - 1
            }
            None => return,
        };
        let rules = &mut self.owners[index].1;
        let before = rules.clone();
        rules.apply(command);
        if *rules != before {
            self.changed = true;
        }
        if rules.is_empty() {
            self.owners.remove(index);
        }
    }

    /// Drops every rule of `owner` (the mod stopped).
    fn clear(&mut self, owner: &str) {
        let before = self.owners.len();
        self.owners.retain(|(held, _)| held != owner);
        self.changed |= self.owners.len() != before;
    }

    /// Every owner's rules laid over the earlier owners', in order.
    fn merged(&self) -> avenue_mod_api::RuleSet {
        let mut merged = self.session.clone().unwrap_or_else(avenue_mod_api::RuleSet::new);
        for (_, rules) in &self.owners {
            merged.merge(rules);
        }
        merged
    }

    /// The engine's rule set when a rule changed since the last call; `None` when nothing did.
    fn take_changed(&mut self) -> Option<engine::RuleSet> {
        std::mem::take(&mut self.changed).then(|| to_framework_rules(&self.merged()))
    }
}

/// The rules of the running mods. Written from mod calls on the game thread; read when publishing.
static TABLE: Mutex<RuleTable> = Mutex::new(RuleTable::new());

fn with_table<R>(f: impl FnOnce(&mut RuleTable) -> R) -> R {
    f(&mut TABLE.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Carries out one rule command of `owner`, after the command's own check. Takes effect at the next
/// [`publish_current`].
///
/// # Errors
/// Why the command is refused (a value out of its range, a list over its cap).
pub fn apply_rule_command(owner: &str, command: &RuleCommand) -> Result<(), String> {
    command.check()?;
    with_table(|table| table.apply(owner, command));
    Ok(())
}

/// Drops every rule of `owner` (the mod stopped or was unloaded). Takes effect at the next [`publish_current`].
pub fn clear_owner(owner: &str) {
    with_table(|table| table.clear(owner));
}

/// Takes the running mods' merged rules from the runtime when `mods.rules_revision()` moved since the last take.
/// Takes effect at the next [`publish_current`].
pub fn sync_session(mods: &av_mods::Mods) {
    with_table(|table| table.sync_session(mods.rules_revision(), mods.merged_rules()));
}

/// Forgets the runtime's rules (the session ended, or a new one is about to start). Takes effect at the next
/// [`publish_current`].
pub fn forget_session() {
    with_table(RuleTable::forget_session);
}

/// Publishes the merge of every mod's rules when one changed since the last publish. Returns whether it published.
pub fn publish_current() -> bool {
    let Some(rules) = with_table(RuleTable::take_changed) else { return false };
    engine::publish(rules);
    true
}

/// The engine's rule set of a mod API rule set: every kind `src` holds, and the original game's value for the rest.
#[must_use]
pub fn to_framework_rules(src: &avenue_mod_api::RuleSet) -> engine::RuleSet {
    let mut rules = engine::RuleSet::default();
    for rule in src.iter() {
        set_rule(&mut rules, rule);
    }
    rules
}

/// Writes one mod API rule into the engine's set.
fn set_rule(rules: &mut engine::RuleSet, rule: &Rule) {
    match rule {
        Rule::NeighborCommuteEdges(edges) => rules.neighbor_commute_edges = *edges,
        Rule::PathPriorCheckTravelTypes(mask) => rules.path_prior_check_travel_types = *mask,
        Rule::TripCapacityWealthSource(sources) => rules.trip_capacity_wealth_source = *sources,
        Rule::PluginScan(scan) => rules.plugin_scan = plugin_scan(*scan),
        Rule::OrdinanceTravelStrategyFallback(entries) => {
            rules.ordinance_travel_strategy_fallback = entries
                .iter()
                .map(|e| engine::OrdinanceTravelFallback { ordinance: e.ordinance, strategy: e.strategy })
                .collect();
        }
        Rule::OrdinanceCarVolumeCut { ordinance, applies } => {
            rules.ordinance_car_volume_cut =
                Some(engine::OrdinanceCarVolumeCut { ordinance: *ordinance, applies: *applies });
        }
        Rule::PropertyReadOverrides(entries) => {
            rules.property_read_overrides = entries
                .iter()
                .map(|e| engine::PropertyReadOverride {
                    building_type: e.building_type,
                    property: e.property,
                    when_value: e.when_value,
                    read_as: e.read_as,
                })
                .collect();
        }
        Rule::LeftHandMirroredPathTypes(mask) => rules.left_hand_mirrored_path_types = *mask,
        Rule::SeaportTripFactorOrder(order) => rules.seaport_trip_factor_order = *order,
        Rule::BuildingStyleCheck(check) => rules.building_style_check = style_check(*check),
        Rule::NightTextureLookup(lookup) => rules.night_texture_lookup = night_lookup(*lookup),
        Rule::MissingMenuIcon(icon) => rules.missing_menu_icon = *icon,
        Rule::OpaqueOverlayMarksCovered(covered) => rules.opaque_overlay_marks_covered = *covered,
        Rule::ExemplarPatching(on) => rules.exemplar_patching = *on,
        Rule::ClaimRul2Overrides(on) => rules.claim_rul2_overrides = *on,
        Rule::StraightOnlyNetworks(mask) => rules.straight_only_networks = *mask,
        Rule::AutoConnectStubNetworks(mask) => rules.auto_connect_stub_networks = *mask,
        Rule::TunnelRoutedNetworkTypes(types) => rules.tunnel_routed_network_types.clone_from(types),
        Rule::FerryMinClearance(metres) => rules.ferry_min_clearance = *metres,
        Rule::TransportMenuExtraGroups(groups) => {
            rules.transport_menu_extra_groups = groups
                .iter()
                .map(|g| engine::MenuGroup {
                    id: g.id,
                    label: g.label.clone(),
                    icon: g.icon.map(|t| engine::Tgi {
                        type_id: t.type_id,
                        group_id: t.group_id,
                        instance_id: t.instance_id,
                    }),
                    items: g.items.clone(),
                })
                .collect();
        }
        Rule::TransportMapExtraNetworks(mask) => rules.transport_map_extra_networks = *mask,
        Rule::LotRoadAccessNetworks(mask) => rules.lot_road_access_networks = *mask,
        Rule::LotFacingNetworks { mask, low_priority } => {
            rules.lot_facing_networks = engine::LotFacingNetworks { mask: *mask, low_priority: *low_priority };
        }
        Rule::TransitNetworkTypes(types) => rules.transit_network_types = *types,
        Rule::TravelTypeNetworkFlags(entries) => {
            rules.travel_type_network_flags = entries
                .iter()
                .map(|e| engine::TravelTypeFlags { travel_type: e.travel_type, networks: e.networks })
                .collect();
        }
        Rule::BridgeStepLateralPadding(cells) => rules.bridge_step_lateral_padding = *cells,
        Rule::MaxCitySide(cells) => rules.max_city_side = *cells,
        Rule::MaxRegionUnits(units) => rules.max_region_units = *units,
        Rule::RegionEdgeWalls(on) => rules.region_edge_walls = *on,
        Rule::CityBackdrop(on) => rules.city_backdrop = *on,
        Rule::SeamApron(on) => rules.seam_apron = *on,
        Rule::PathPriorGroups(rows) => {
            rules.path_prior_groups = Some(
                rows.iter()
                    .map(|r| engine::PriorGroupRow {
                        travel_type: r.travel_type,
                        group: r.group,
                        rebuild_source: r.rebuild_source,
                    })
                    .collect(),
            );
        }
        // A kind of a newer mod API than this engine knows keeps the original.
        _ => {}
    }
}

fn plugin_scan(scan: avenue_mod_api::rules::PluginScan) -> engine::PluginScan {
    match scan {
        avenue_mod_api::rules::PluginScan::OpenEveryFile => engine::PluginScan::OpenEveryFile,
        avenue_mod_api::rules::PluginScan::ExtensionAndMagic => engine::PluginScan::ExtensionAndMagic,
    }
}

fn style_check(check: avenue_mod_api::rules::StyleCheck) -> engine::StyleCheck {
    match check {
        avenue_mod_api::rules::StyleCheck::CurrentStyle => engine::StyleCheck::CurrentStyle,
        avenue_mod_api::rules::StyleCheck::ActiveStyles => engine::StyleCheck::ActiveStyles,
    }
}

fn night_lookup(lookup: avenue_mod_api::rules::NightLookup) -> engine::NightLookup {
    match lookup {
        avenue_mod_api::rules::NightLookup::IdOnly => engine::NightLookup::IdOnly,
        avenue_mod_api::rules::NightLookup::ModelGroupThenId => engine::NightLookup::ModelGroupThenId,
    }
}

/// The engine rules a test publishes, taken back to the original when dropped. One test at a time holds them:
/// the engine's rules are the process's.
#[cfg(test)]
pub(crate) struct PublishedRules {
    _turn: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for PublishedRules {
    fn drop(&mut self) {
        engine::reset();
    }
}

/// Publishes `rules` for the engine until the guard drops; waits for any other test holding them.
#[cfg(test)]
pub(crate) fn publish_for_test(rules: engine::RuleSet) -> PublishedRules {
    static TURN: Mutex<()> = Mutex::new(());
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    engine::publish(rules);
    PublishedRules { _turn: turn }
}

#[cfg(test)]
mod tests {
    use super::*;
    use avenue_mod_api::rules::{
        MenuGroup, NightLookup, OrdinanceTravelFallback, PluginScan, PriorGroupRow, PropertyReadOverride, StyleCheck,
        TravelTypeFlags,
    };
    use avenue_mod_api::{RuleKind, Tgi};

    /// One rule of every kind, each off the original.
    fn every_rule() -> Vec<Rule> {
        vec![
            Rule::NeighborCommuteEdges([0b0101, 0b1010, 0b0101, 0b1010]),
            Rule::PathPriorCheckTravelTypes(0x196),
            Rule::TripCapacityWealthSource([0, 1, 2]),
            Rule::PluginScan(PluginScan::ExtensionAndMagic),
            Rule::OrdinanceTravelStrategyFallback(vec![OrdinanceTravelFallback { ordinance: 9, strategy: [1; 9] }]),
            Rule::OrdinanceCarVolumeCut { ordinance: 9, applies: false },
            Rule::PropertyReadOverrides(vec![PropertyReadOverride {
                building_type: 1,
                property: 2,
                when_value: 3,
                read_as: 4,
            }]),
            Rule::LeftHandMirroredPathTypes(0xfa),
            Rule::SeaportTripFactorOrder([1, 0]),
            Rule::BuildingStyleCheck(StyleCheck::ActiveStyles),
            Rule::NightTextureLookup(NightLookup::ModelGroupThenId),
            Rule::MissingMenuIcon(Some(0x77)),
            Rule::OpaqueOverlayMarksCovered(false),
            Rule::ExemplarPatching(true),
            Rule::ClaimRul2Overrides(true),
            Rule::StraightOnlyNetworks(Some(0)),
            Rule::AutoConnectStubNetworks(0),
            Rule::TunnelRoutedNetworkTypes(vec![2, 6, 0, 1, 10, 12, 9, 11, 3, 8]),
            Rule::FerryMinClearance(12.5),
            Rule::TransportMenuExtraGroups(vec![MenuGroup {
                id: 5,
                label: "Extra".to_owned(),
                icon: Some(Tgi { type_id: 1, group_id: 2, instance_id: 3 }),
                items: vec![6, 7],
            }]),
            Rule::TransportMapExtraNetworks(0x800),
            Rule::LotRoadAccessNetworks(0xc49),
            Rule::LotFacingNetworks { mask: 0xc49, low_priority: 0xc08 },
            Rule::TransitNetworkTypes([1; 13]),
            Rule::TravelTypeNetworkFlags(vec![TravelTypeFlags { travel_type: 7, networks: 0x349 }]),
            Rule::BridgeStepLateralPadding(0),
            Rule::MaxCitySide(1024),
            Rule::MaxRegionUnits(16),
            Rule::RegionEdgeWalls(false),
            Rule::CityBackdrop(true),
            Rule::SeamApron(true),
            Rule::PathPriorGroups(vec![PriorGroupRow { travel_type: 7, group: 1, rebuild_source: true }]),
        ]
    }

    /// Behaviour: an empty mod API set is the original game; one rule of every kind moves every engine field.
    /// Why: the engine reads only its own set; a kind lost in translation would silently keep the original.
    #[test]
    fn every_rule_kind_reaches_the_engine() {
        assert!(to_framework_rules(&avenue_mod_api::RuleSet::new()).is_original());
        let rules = every_rule();
        assert_eq!(rules.len(), RuleKind::COUNT);
        let mut set = avenue_mod_api::RuleSet::new();
        for rule in rules {
            set.set(rule);
        }
        assert_eq!(set.len(), RuleKind::COUNT, "one of each kind");
        let engine = to_framework_rules(&set);
        let expected = engine::RuleSet {
            neighbor_commute_edges: [0b0101, 0b1010, 0b0101, 0b1010],
            path_prior_check_travel_types: 0x196,
            trip_capacity_wealth_source: [0, 1, 2],
            plugin_scan: engine::PluginScan::ExtensionAndMagic,
            ordinance_travel_strategy_fallback: vec![engine::OrdinanceTravelFallback {
                ordinance: 9,
                strategy: [1; 9],
            }],
            ordinance_car_volume_cut: Some(engine::OrdinanceCarVolumeCut { ordinance: 9, applies: false }),
            property_read_overrides: vec![engine::PropertyReadOverride {
                building_type: 1,
                property: 2,
                when_value: 3,
                read_as: 4,
            }],
            left_hand_mirrored_path_types: 0xfa,
            seaport_trip_factor_order: [1, 0],
            building_style_check: engine::StyleCheck::ActiveStyles,
            night_texture_lookup: engine::NightLookup::ModelGroupThenId,
            missing_menu_icon: Some(0x77),
            opaque_overlay_marks_covered: false,
            exemplar_patching: true,
            claim_rul2_overrides: true,
            straight_only_networks: Some(0),
            auto_connect_stub_networks: 0,
            tunnel_routed_network_types: vec![2, 6, 0, 1, 10, 12, 9, 11, 3, 8],
            ferry_min_clearance: 12.5,
            transport_menu_extra_groups: vec![engine::MenuGroup {
                id: 5,
                label: "Extra".to_owned(),
                icon: Some(engine::Tgi { type_id: 1, group_id: 2, instance_id: 3 }),
                items: vec![6, 7],
            }],
            transport_map_extra_networks: 0x800,
            lot_road_access_networks: 0xc49,
            lot_facing_networks: engine::LotFacingNetworks { mask: 0xc49, low_priority: 0xc08 },
            transit_network_types: [1; 13],
            travel_type_network_flags: vec![engine::TravelTypeFlags { travel_type: 7, networks: 0x349 }],
            bridge_step_lateral_padding: 0,
            max_city_side: 1024,
            max_region_units: 16,
            region_edge_walls: false,
            city_backdrop: true,
            seam_apron: true,
            path_prior_groups: Some(vec![engine::PriorGroupRow { travel_type: 7, group: 1, rebuild_source: true }]),
        };
        assert_eq!(engine, expected);
    }

    /// Behaviour: a merge holding only an old mod's `PathPriorCheckTravelTypes(0x1be)` reaches the engine with no
    /// group table, which the traffic simulator maps to the legacy groups; a later mod's table rides along with it.
    /// Why: a mod built before the group table must keep its behaviour, and the table is the policy when present.
    #[test]
    fn an_old_guest_mask_alone_resolves_to_the_legacy_groups() {
        use av_sim::traffic_simulator::prior_groups::PriorPolicy;
        let mut old = avenue_mod_api::RuleSet::new();
        old.set(Rule::PathPriorCheckTravelTypes(0x1be));
        let rules = to_framework_rules(&old);
        assert_eq!(rules.path_prior_groups, None);
        assert_eq!(PriorPolicy::resolve(&rules), PriorPolicy::from_legacy_mask(0x1be));
        assert_eq!(PriorPolicy::resolve(&rules).group_of(8), Some(2));
        let mut new = old.clone();
        new.set(Rule::PathPriorGroups(vec![
            PriorGroupRow { travel_type: 7, group: 0, rebuild_source: true },
            PriorGroupRow { travel_type: 8, group: 0, rebuild_source: false },
        ]));
        let rules = to_framework_rules(&new);
        assert_eq!(PriorPolicy::resolve(&rules).group_of(8), Some(0), "the table drives the grouping");
    }

    /// Behaviour: the later owner wins per kind, an owner's reset brings the earlier owner's value back, and a
    /// stopped owner's rules are gone; nothing is published when nothing changed.
    /// Why: the engine merges the running mods' rules in load order, the last one winning per kind.
    #[test]
    fn the_later_owner_wins_per_kind_and_resets_fall_back() {
        let mut table = RuleTable::new();
        assert_eq!(table.take_changed(), None, "nothing set");
        table.apply("first", &RuleCommand::Set(Rule::MaxCitySide(512)));
        table.apply("first", &RuleCommand::Set(Rule::SeamApron(true)));
        table.apply("second", &RuleCommand::Set(Rule::MaxCitySide(1024)));
        let merged = table.take_changed().expect("changed");
        assert_eq!((merged.max_city_side, merged.seam_apron), (1024, true));
        assert_eq!(table.take_changed(), None, "published once");

        table.apply("second", &RuleCommand::Set(Rule::MaxCitySide(1024)));
        assert_eq!(table.take_changed(), None, "the same value again is no change");

        table.apply("second", &RuleCommand::Reset(RuleKind::MaxCitySide));
        assert_eq!(table.take_changed().expect("changed").max_city_side, 512, "the earlier owner's value");
        assert_eq!(table.owners.len(), 1, "an owner with no rule is dropped");

        table.apply("nobody", &RuleCommand::ResetAll);
        assert_eq!(table.take_changed(), None, "an owner with no rule resets nothing");

        table.clear("first");
        assert!(table.take_changed().expect("changed").is_original());
        table.clear("first");
        assert_eq!(table.take_changed(), None);
    }

    /// Behaviour: the runtime's merge is taken only when its revision moves, lies under the owners' rules, and
    /// forgetting it brings the original back.
    /// Why: the runtime keeps the running mods' rules itself; the engine must read them, and only rebuild its set
    /// when they changed.
    #[test]
    fn the_session_rules_lie_under_the_owners_and_follow_its_revision() {
        let mut table = RuleTable::new();
        let mut session = avenue_mod_api::RuleSet::new();
        session.set(Rule::MaxCitySide(512));
        session.set(Rule::SeamApron(true));
        table.sync_session(1, &session);
        let merged = table.take_changed().expect("taken");
        assert_eq!((merged.max_city_side, merged.seam_apron), (512, true));

        session.set(Rule::MaxCitySide(1024));
        table.sync_session(1, &session);
        assert_eq!(table.take_changed(), None, "the same revision is not read again");
        table.sync_session(2, &session);
        assert_eq!(table.take_changed().expect("moved").max_city_side, 1024);
        table.sync_session(3, &session);
        assert_eq!(table.take_changed(), None, "a moved revision with the same rules publishes nothing");

        table.apply("owner", &RuleCommand::Set(Rule::MaxCitySide(768)));
        let merged = table.take_changed().expect("changed");
        assert_eq!((merged.max_city_side, merged.seam_apron), (768, true), "an owner's rule lies over the session's");

        table.clear("owner");
        table.forget_session();
        assert!(table.take_changed().expect("forgotten").is_original());
        table.forget_session();
        assert_eq!(table.take_changed(), None);
        table.sync_session(3, &session);
        assert_eq!(table.take_changed().expect("a new session is read").max_city_side, 1024);
    }

    /// Behaviour: a command out of its range is refused before it reaches the table.
    /// Why: the engine reads the values as they are; the host checks every command.
    #[test]
    fn an_out_of_range_rule_is_refused() {
        assert!(apply_rule_command("test-mod", &RuleCommand::Set(Rule::MaxCitySide(100))).is_err());
        assert!(apply_rule_command("test-mod", &RuleCommand::Set(Rule::SeaportTripFactorOrder([1, 1]))).is_err());
    }
}

#[cfg(test)]
#[path = "tests_rule_effects.rs"]
mod tests_rule_effects;
