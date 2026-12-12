//! The API 1.1 extension surface: rules (E1), decision sites (E2), hooks 62..=72 (E3, E4), the new commands and
//! queries (E3, E5), the ABI v2 types the host and the guest share, and the test kit around them.

use avenue_mod_api::abi::{
    self, ABI_FLAG_BATCHED_NOTICES, ABI_V1, ABI_V2, BATCH_HOOK, BatchError, BatchHeader, EXPORT_ABI, EXPORT_CALL2,
    EXPORT_DECIDE, EXPORT_INBOX, INBOX_BYTES,
};
use avenue_mod_api::command::{JobCommand, WorldEditCommand, command_tag};
use avenue_mod_api::query::{
    BudgetHistoryLine, BuildingTypeCount, LineItem, MAX_ITEMS, NetworkTypeData, OccupantFilter, OccupantInfo,
};
use avenue_mod_api::rules::{
    MenuGroup, NightLookup, OrdinanceTravelFallback, PluginScan, PriorGroupRow, PropertyReadOverride, StyleCheck,
    TravelTypeFlags,
};
use avenue_mod_api::testing::{TestHost, TestRegistrar};
use avenue_mod_api::wire::{WireError, from_bytes, to_bytes};
use avenue_mod_api::*;

fn round<T: Wire + PartialEq + std::fmt::Debug>(value: &T) -> Vec<u8> {
    let bytes = to_bytes(value);
    assert_eq!(from_bytes::<T>(&bytes).as_ref(), Ok(value));
    bytes
}

fn date() -> Date {
    Date { day_number: 400, day: 5, month: 2, year: 2001 }
}

/// One value of every rule, in tag order.
fn every_rule() -> Vec<Rule> {
    vec![
        Rule::NeighborCommuteEdges([0b0101, 0b1010, 0b0101, 0b1010]),
        Rule::PathPriorCheckTravelTypes(0x16),
        Rule::TripCapacityWealthSource([0, 1, 2]),
        Rule::PluginScan(PluginScan::ExtensionAndMagic),
        Rule::OrdinanceTravelStrategyFallback(vec![OrdinanceTravelFallback {
            ordinance: 0x2a,
            strategy: [1, 2, 3, 4, 5, 6, 7, 8, 9],
        }]),
        Rule::OrdinanceCarVolumeCut { ordinance: 0x2b, applies: true },
        Rule::PropertyReadOverrides(vec![PropertyReadOverride {
            building_type: 1,
            property: 2,
            when_value: 3,
            read_as: 4,
        }]),
        Rule::LeftHandMirroredPathTypes(0b110),
        Rule::SeaportTripFactorOrder([1, 0]),
        Rule::BuildingStyleCheck(StyleCheck::ActiveStyles),
        Rule::NightTextureLookup(NightLookup::ModelGroupThenId),
        Rule::MissingMenuIcon(Some(0x1234)),
        Rule::OpaqueOverlayMarksCovered(false),
        Rule::ExemplarPatching(true),
        Rule::ClaimRul2Overrides(true),
        Rule::StraightOnlyNetworks(Some(0x3)),
        Rule::AutoConnectStubNetworks(0x449),
        Rule::TunnelRoutedNetworkTypes(vec![2, 6, 0, 1, 10, 12, 9, 11, 3, 8]),
        Rule::FerryMinClearance(30.0),
        Rule::TransportMenuExtraGroups(vec![MenuGroup {
            id: 7,
            label: "RHW".to_owned(),
            icon: Some(Tgi { type_id: 1, group_id: 2, instance_id: 3 }),
            items: vec![10, 11],
        }]),
        Rule::TransportMapExtraNetworks(0x800),
        Rule::LotRoadAccessNetworks(0x449),
        Rule::LotFacingNetworks { mask: 0x449, low_priority: 0x8 },
        Rule::TransitNetworkTypes([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
        Rule::TravelTypeNetworkFlags(vec![TravelTypeFlags { travel_type: 1, networks: 0x41 }]),
        Rule::BridgeStepLateralPadding(2),
        Rule::MaxCitySide(1024),
        Rule::MaxRegionUnits(16),
        Rule::RegionEdgeWalls(false),
        Rule::CityBackdrop(true),
        Rule::SeamApron(true),
        Rule::PathPriorGroups(vec![PriorGroupRow { travel_type: 3, group: 0, rebuild_source: true }]),
    ]
}

/// Behaviour: every rule kind and every decision site keeps the number pinned here, on the wire and in its lookup;
/// a set of sites is one bit per site id.
/// Why: compiled mods carry these numbers. A rule or site takes the next free number at the end; none is reused or
/// moved, or a mod built before would set another knob or answer another site.
#[test]
fn rule_and_decision_ids_are_pinned() {
    let kinds: [(RuleKind, u8); 32] = [
        (RuleKind::NeighborCommuteEdges, 0),
        (RuleKind::PathPriorCheckTravelTypes, 1),
        (RuleKind::TripCapacityWealthSource, 2),
        (RuleKind::PluginScan, 3),
        (RuleKind::OrdinanceTravelStrategyFallback, 4),
        (RuleKind::OrdinanceCarVolumeCut, 5),
        (RuleKind::PropertyReadOverrides, 6),
        (RuleKind::LeftHandMirroredPathTypes, 7),
        (RuleKind::SeaportTripFactorOrder, 8),
        (RuleKind::BuildingStyleCheck, 9),
        (RuleKind::NightTextureLookup, 10),
        (RuleKind::MissingMenuIcon, 11),
        (RuleKind::OpaqueOverlayMarksCovered, 12),
        (RuleKind::ExemplarPatching, 13),
        (RuleKind::ClaimRul2Overrides, 14),
        (RuleKind::StraightOnlyNetworks, 15),
        (RuleKind::AutoConnectStubNetworks, 16),
        (RuleKind::TunnelRoutedNetworkTypes, 17),
        (RuleKind::FerryMinClearance, 18),
        (RuleKind::TransportMenuExtraGroups, 19),
        (RuleKind::TransportMapExtraNetworks, 20),
        (RuleKind::LotRoadAccessNetworks, 21),
        (RuleKind::LotFacingNetworks, 22),
        (RuleKind::TransitNetworkTypes, 23),
        (RuleKind::TravelTypeNetworkFlags, 24),
        (RuleKind::BridgeStepLateralPadding, 25),
        (RuleKind::MaxCitySide, 26),
        (RuleKind::MaxRegionUnits, 27),
        (RuleKind::RegionEdgeWalls, 28),
        (RuleKind::CityBackdrop, 29),
        (RuleKind::SeamApron, 30),
        (RuleKind::PathPriorGroups, 31),
    ];
    assert_eq!(RuleKind::COUNT, kinds.len());
    assert_eq!(RuleKind::ALL.len(), kinds.len());
    let rules = every_rule();
    assert_eq!(rules.len(), kinds.len(), "one sample per kind");
    for ((kind, tag), rule) in kinds.into_iter().zip(&rules) {
        assert_eq!(kind.tag(), tag, "{kind:?}");
        assert_eq!(RuleKind::from_tag(tag), Some(kind), "{kind:?}");
        assert_eq!(RuleKind::ALL[usize::from(tag)], kind, "ALL is in tag order");
        assert_eq!(round(&kind), [tag], "{kind:?}");
        assert_eq!(rule.kind(), kind, "{rule:?}");
        assert_eq!(round(rule)[0], tag, "a rule's first byte is its kind's tag: {rule:?}");
        assert_eq!(rule.check(), Ok(()), "{rule:?}");
    }
    assert_eq!(RuleKind::from_tag(32), None);
    assert_eq!(from_bytes::<RuleKind>(&[32]), Err(WireError::BadTag(32)));
    assert_eq!(from_bytes::<Rule>(&[32]), Err(WireError::BadTag(32)));

    let sites: [(DecisionSite, u16); 12] = [
        (DecisionSite::PortStageSwap, 0),
        (DecisionSite::GrowthSideBonus, 1),
        (DecisionSite::ThumbnailRowEnd, 2),
        (DecisionSite::PriorRebuildCell, 3),
        (DecisionSite::FerryCanPass, 4),
        (DecisionSite::IntersectionTabStep, 5),
        (DecisionSite::BridgeObstruction, 6),
        (DecisionSite::AccidentFirstCheck, 7),
        (DecisionSite::AccidentProbability, 8),
        (DecisionSite::GrowthReplaceOccupied, 9),
        (DecisionSite::CursorType, 10),
        (DecisionSite::AdvicesKeptOnLoad, 11),
    ];
    assert_eq!(DecisionSite::COUNT, sites.len());
    assert_eq!(DecisionSite::ALL.len(), sites.len());
    for (site, id) in sites {
        assert_eq!(site.id(), id, "{site:?}");
        assert_eq!(site as u16, id, "{site:?}");
        assert_eq!(DecisionSite::from_id(u32::from(id)), Some(site), "{site:?}");
        assert_eq!(DecisionSite::ALL[usize::from(id)], site, "ALL is in id order");
        assert_eq!(round(&site), id.to_le_bytes(), "a site is its id as a u16");
        assert_eq!(site.is_bytes(), site == DecisionSite::AdvicesKeptOnLoad, "{site:?}");
    }
    assert_eq!(DecisionSite::from_id(12), None);
    assert_eq!(DecisionSite::from_id(u32::MAX), None);
    assert_eq!(from_bytes::<DecisionSite>(&12u16.to_le_bytes()), Err(WireError::TooLarge));

    let set = DecisionSet::EMPTY.with(DecisionSite::GrowthReplaceOccupied).with(DecisionSite::PortStageSwap);
    assert_eq!(set.bits(), (1 << 9) | 1);
    assert!(set.contains(DecisionSite::PortStageSwap) && set.contains(DecisionSite::GrowthReplaceOccupied));
    assert!(!set.contains(DecisionSite::CursorType));
    assert_eq!(set.iter().collect::<Vec<_>>(), [DecisionSite::PortStageSwap, DecisionSite::GrowthReplaceOccupied]);
    assert_eq!(round(&set), ((1u64 << 9) | 1).to_le_bytes());
    assert!(DecisionSet::EMPTY.is_empty() && !set.is_empty());
    assert_eq!(DecisionSet::from_bits(u64::MAX).bits(), (1 << DecisionSite::COUNT) - 1, "unknown bits are dropped");
    assert_eq!(DecisionSet::of(&[DecisionSite::CursorType, DecisionSite::CursorType]).bits(), 1 << 10);
}

/// Behaviour: hooks 62..=72 keep their numbers, names, kinds and flags, after the frozen 0..=61; the table lookup
/// still finds every hook and nothing past the last.
/// Why: compiled mods subscribe by number and the host combines answers by kind; a moved number re-routes guests.
#[test]
fn hooks_62_to_72_are_pinned() {
    use HookKind::{Gather, Notice, Replacement};
    let pinned: [(Hook, u32, &str, HookKind); 11] = [
        (Hook::BudgetRecalculating, 62, "budget_recalculating", Notice),
        (Hook::TerrainCellDiagonals, 63, "terrain_cell_diagonals", Replacement),
        (Hook::BridgeFarAbutment, 64, "bridge_far_abutment", Replacement),
        (Hook::NetworkRulesLoaded, 65, "network_rules_loaded", Notice),
        (Hook::AdjustTileSubsets, 66, "adjust_tile_subsets", Gather),
        (Hook::NetworkSlopeConstraints, 67, "network_slope_constraints", Gather),
        (Hook::PuzzlePiecePlacement, 68, "puzzle_piece_placement", Replacement),
        (Hook::RegionButtonPressed, 69, "region_button_pressed", Notice),
        (Hook::ConfirmAnswered, 70, "confirm_answered", Notice),
        (Hook::CliCommand, 71, "cli_command", Replacement),
        (Hook::Decide, 72, "decide_bytes", Replacement),
    ];
    assert_eq!(
        Hook::COUNT,
        81,
        "1.2 appends the palette hook (73), 1.3 the receipt hook (74), the provider hooks (75 to 77), the object \
         hook (78), the reserved grid page hook (79) and the interface hook (80) after them"
    );
    assert_eq!(Hook::ALL.len(), 81);
    assert_eq!(Hook::ALL[61], Hook::EdgeTable, "the 1.0/1.1 hooks before stay where they are");
    for (position, (hook, id, name, kind)) in pinned.into_iter().enumerate() {
        assert_eq!(hook.wire_id(), id, "{hook:?}");
        assert_eq!(Hook::from_index(id), Some(hook), "{hook:?}");
        assert_eq!(Hook::ALL[62 + position], hook, "{hook:?}");
        assert_eq!(hook.name(), name, "{hook:?}");
        assert_eq!(hook.kind(), kind, "{hook:?}");
        assert!(!hook.is_native_only() && !hook.is_scoped(), "{hook:?}");
        assert!(!hook.is_batchable(), "{hook:?} is delivered at once");
    }
    assert_eq!(Hook::from_index(73), Some(Hook::TransportMapPalette));
    const LAST: Option<Hook> = Hook::from_index(72);
    assert_eq!(LAST, Some(Hook::Decide));

    let view_only = [
        Hook::TerrainCellDiagonals,
        Hook::BridgeFarAbutment,
        Hook::AdjustTileSubsets,
        Hook::NetworkSlopeConstraints,
        Hook::PuzzlePiecePlacement,
        Hook::Decide,
    ];
    let behaviour = [
        Hook::BridgeFarAbutment,
        Hook::AdjustTileSubsets,
        Hook::NetworkSlopeConstraints,
        Hook::PuzzlePiecePlacement,
        Hook::Decide,
    ];
    let lifecycle = [Hook::NetworkRulesLoaded, Hook::RegionButtonPressed, Hook::ConfirmAnswered];
    for (hook, ..) in pinned {
        assert_eq!(hook.is_view_only(), view_only.contains(&hook), "{hook:?} view only");
        assert_eq!(hook.changes_behaviour(), behaviour.contains(&hook), "{hook:?} changes behaviour");
        assert_eq!(hook.is_lifecycle(), lifecycle.contains(&hook), "{hook:?} lifecycle");
    }

    let batchable = [
        Hook::VehicleDespawn,
        Hook::CommuteTrip,
        Hook::TrafficNetwork,
        Hook::LotDeveloped,
        Hook::LotAbandoned,
        Hook::LotDemolished,
        Hook::ZoneChanged,
        Hook::NetworkChanged,
        Hook::BuildingPlaced,
        Hook::ObjectChanged,
    ];
    for hook in Hook::ALL {
        assert_eq!(hook.is_batchable(), batchable.contains(&hook), "{hook:?}");
        assert!(!hook.is_batchable() || hook.kind() == Notice, "only notices are batched: {hook:?}");
    }
}

/// Behaviour: every command API 1.1 adds keeps its group tag and its variant tag on the wire and decodes back to
/// itself; the first free group tag is refused.
/// Why: the host decodes a wasm mod's commands from exactly these bytes; the groups and variants only append.
#[test]
fn every_1_1_command_round_trips() {
    assert_eq!((command_tag::RULES, command_tag::WORLD_EDIT, command_tag::JOB), (19, 20, 21));
    let tgi = Tgi { type_id: 1, group_id: 2, instance_id: 3 };
    let commands: Vec<(Command, [u8; 2])> = vec![
        (Command::Rules(RuleCommand::Set(Rule::MaxCitySide(1024))), [19, 0]),
        (Command::Rules(RuleCommand::Reset(RuleKind::ExemplarPatching)), [19, 1]),
        (Command::Rules(RuleCommand::ResetAll), [19, 2]),
        (Command::WorldEdit(WorldEditCommand::BeginBulk), [20, 0]),
        (Command::WorldEdit(WorldEditCommand::EndBulk), [20, 1]),
        (
            Command::WorldEdit(WorldEditCommand::FoundCity {
                name: "Mega".into(),
                funds: Money(100_000),
                date: date(),
            }),
            [20, 2],
        ),
        (Command::Job(JobCommand::Progress { done: 3, total: 9 }), [21, 0]),
        (Command::Job(JobCommand::Cancel), [21, 1]),
        (
            Command::Economy(EconomyCommand::SetLineItemFullExpenses { department: 1, item: 2, amount: Money(300) }),
            [6, 6],
        ),
        (Command::Economy(EconomyCommand::RemoveLineItem { department: 1, item: 2 }), [6, 7]),
        (
            Command::Economy(EconomyCommand::SetTransientCapRelief {
                building_type: BuildingTypeId(0x55),
                amount: 2.5,
            }),
            [6, 8],
        ),
        (Command::Economy(EconomyCommand::SetYearToDate { line: 4, values: vec![Money(1), Money(-2)] }), [6, 9]),
        (Command::Env(EnvCommand::SetDate { year: 2001, month: 2, day: 28 }), [9, 3]),
        (Command::Env(EnvCommand::StepTimePassage), [9, 4]),
        (Command::Ui(UiCommand::RegisterKeyConfig { tgi }), [8, 11]),
        (
            Command::Ui(UiCommand::RegisterRegionButton {
                id: "convert".into(),
                label: "Convert".into(),
                enabled: true,
            }),
            [8, 12],
        ),
        (Command::Ui(UiCommand::ShowConfirm { id: "convert".into(), text: "Sure?".into() }), [8, 13]),
        (Command::Ui(UiCommand::SetRegionProgress { id: "convert".into(), done: 1, total: 2 }), [8, 14]),
    ];
    for (command, head) in &commands {
        let bytes = round(command);
        assert_eq!(bytes[..2], *head, "{command:?}");
        assert_eq!(command.check(), Ok(()), "{command:?}");
    }
    for rule in every_rule() {
        let bytes = round(&Command::Rules(RuleCommand::Set(rule.clone())));
        assert_eq!(bytes[..3], [19, 0, rule.kind().tag()]);
    }

    assert_eq!(round(&Command::Rules(RuleCommand::Set(Rule::MaxCitySide(1024)))), [19, 0, 26, 0, 4, 0, 0]);
    assert_eq!(round(&Command::Rules(RuleCommand::Reset(RuleKind::ExemplarPatching))), [19, 1, 13]);
    assert_eq!(round(&Command::Rules(RuleCommand::ResetAll)), [19, 2]);
    assert_eq!(round(&Command::Job(JobCommand::Progress { done: 3, total: 9 })), [21, 0, 3, 0, 0, 0, 9, 0, 0, 0]);
    assert_eq!(
        round(&Command::Env(EnvCommand::SetDate { year: 2001, month: 2, day: 28 })),
        [9, 3, 0xd1, 0x07, 0, 0, 2, 28]
    );
    let batch = Command::Batch(commands.iter().map(|(command, _)| command.clone()).collect());
    round(&batch);
    assert_eq!(from_bytes::<Command>(&[23]), Err(WireError::BadTag(23)));
    assert_eq!(from_bytes::<Command>(&[22, 2]), Err(WireError::BadTag(2)));
    assert_eq!(from_bytes::<Command>(&[19, 3]), Err(WireError::BadTag(3)));
    assert_eq!(from_bytes::<Command>(&[20, 3]), Err(WireError::BadTag(3)));
    assert_eq!(from_bytes::<Command>(&[21, 2]), Err(WireError::BadTag(2)));
}

/// Behaviour: the ABI v2 constants and the batch header have the values and the layout `w372` §2(e) fixes; a batch
/// is its header then its records, and reads back in order.
/// Why: the host and every v2 guest share these numbers and bytes; a guest built before a change would read garbage.
#[test]
fn abi_v2_header_layout_is_pinned() {
    assert_eq!((ABI_V1, ABI_V2, ABI_FLAG_BATCHED_NOTICES), (1, 2, 1 << 16));
    assert_eq!(
        (EXPORT_ABI, EXPORT_INBOX, EXPORT_CALL2, EXPORT_DECIDE),
        ("mod_abi", "mod_inbox", "mod_call2", "avenue_decide")
    );
    assert_eq!(INBOX_BYTES, 64 << 10);
    assert_eq!(BATCH_HOOK, u32::MAX);
    assert_eq!(Hook::from_index(BATCH_HOOK), None, "the batch call is no hook");
    assert_eq!(abi::revision(ABI_V2 | ABI_FLAG_BATCHED_NOTICES), ABI_V2);
    assert!(abi::batches_notices(ABI_V2 | ABI_FLAG_BATCHED_NOTICES));
    assert!(!abi::batches_notices(ABI_V2));
    assert_eq!(abi::pack(0x1234, 0x56), 0x0000_1234_0000_0056);
    assert_eq!(abi::unpack(abi::pack(u32::MAX, 7)), (u32::MAX, 7));

    assert_eq!(std::mem::size_of::<BatchHeader>(), 8);
    assert_eq!(std::mem::align_of::<BatchHeader>(), 4);
    assert_eq!(std::mem::offset_of!(BatchHeader, hook), 0);
    assert_eq!(std::mem::offset_of!(BatchHeader, count), 4);
    assert_eq!(BatchHeader::BYTES, 8);
    assert_eq!(round(&BatchHeader { hook: 35, count: 2 }), [35, 0, 0, 0, 2, 0, 0, 0]);

    let rect = CellRect { x0: 1, z0: 2, x1: 3, z1: 4 };
    let zones = [
        ZoneChangedEvent { rect, zone: ZoneKind::ResidentialLow },
        ZoneChangedEvent { rect, zone: ZoneKind::CommercialHigh },
    ];
    let mut batch = Vec::new();
    abi::push_batch(&mut batch, Hook::ZoneChanged, &zones);
    assert_eq!(batch[..8], [35, 0, 0, 0, 2, 0, 0, 0]);
    assert_eq!(batch.len(), 8 + 2 * 17);
    assert_eq!(batch[8..25], to_bytes(&zones[0])[..]);
}

/// A mod that writes down the batched notices it gets.
#[derive(Default)]
struct Watcher;

impl Hooks for Watcher {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::ZoneChanged);
        r.subscribe(Hook::LotDeveloped);
    }
    fn zone_changed(&self, host: &mut dyn SimHost, e: &mut ZoneChangedEvent) {
        host.log(&format!("zone {:?}", e.zone));
    }
    fn lot_developed(&self, host: &mut dyn SimHost, e: &mut LotEvent) {
        host.log(&format!("lot {}", e.lot_config.0));
    }
}

/// Behaviour: a batch is delivered to the mod's notice methods in the order it was written, header by header; a
/// batch naming a hook that is not batched, or cut short, is refused with what went wrong.
/// Why: a v2 host gathers notices within a tick and delivers them in one call; the mod must see them in order.
#[test]
fn a_batch_is_delivered_in_order_to_the_notice_methods() {
    let rect = CellRect { x0: 1, z0: 2, x1: 3, z1: 4 };
    let mut batch = Vec::new();
    abi::push_batch(
        &mut batch,
        Hook::ZoneChanged,
        &[
            ZoneChangedEvent { rect, zone: ZoneKind::ResidentialLow },
            ZoneChangedEvent { rect, zone: ZoneKind::Plopped },
        ],
    );
    let lot = LotEvent { lot: ObjRef::from_raw(9), rect, zone: ZoneKind::Plopped, lot_config: LotConfigId(77) };
    abi::push_batch(&mut batch, Hook::LotDeveloped, std::slice::from_ref(&lot));
    abi::push_batch(&mut batch, Hook::ZoneChanged, &[ZoneChangedEvent { rect, zone: ZoneKind::None }]);

    let mut host = TestHost::new();
    assert_eq!(host.deliver_batch(&Watcher, &batch), Ok(4));
    assert_eq!(host.logs(), ["zone ResidentialLow", "zone Plopped", "lot 77", "zone None"]);

    let mut month = Vec::new();
    abi::push_batch(&mut month, Hook::Month, &[MonthEvent { date: date() }]);
    assert_eq!(host.deliver_batch(&Watcher, &month), Err(BatchError::NotBatchable(2)));
    let mut unknown = to_bytes(&BatchHeader { hook: 200, count: 1 });
    unknown.push(0);
    assert_eq!(host.deliver_batch(&Watcher, &unknown), Err(BatchError::NotBatchable(200)));
    assert_eq!(host.deliver_batch(&Watcher, &batch[..batch.len() - 1]), Err(BatchError::Wire(WireError::Truncated)));
    assert_eq!(host.deliver_batch(&Watcher, &batch[..5]), Err(BatchError::Wire(WireError::Truncated)));
    assert_eq!(host.deliver_batch(&Watcher, &[]), Ok(0), "an empty batch delivers nothing");
}

/// A mod that keeps the occupant of a lot unless both wealth masks overlap, and swaps port stages.
#[derive(Default)]
struct NoKickOut;

impl Hooks for NoKickOut {
    fn register(&self, r: &mut dyn Registrar) {
        r.decide(&[DecisionSite::GrowthReplaceOccupied, DecisionSite::PortStageSwap]);
    }
    fn decide(&self, site: DecisionSite, args: [i64; 4], current: i64) -> i64 {
        match site {
            DecisionSite::GrowthReplaceOccupied => i64::from(args[0] & args[1] != 0 && current != 0),
            DecisionSite::PortStageSwap => 1,
            _ => current,
        }
    }
}

/// A mod that doubles the answer of one site.
#[derive(Default)]
struct Doubler;

impl Hooks for Doubler {
    fn register(&self, r: &mut dyn Registrar) {
        r.decide(&[DecisionSite::ThumbnailRowEnd]);
    }
    fn decide(&self, _site: DecisionSite, _args: [i64; 4], current: i64) -> i64 {
        current * 2
    }
    fn decide_bytes(&self, _site: DecisionSite, input: &[u8]) -> Option<Vec<u8>> {
        Some(input.iter().map(|byte| byte * 2).collect())
    }
}

/// A mod that adds three to the answer of one site, and drops the first advice id.
#[derive(Default)]
struct AddThree;

impl Hooks for AddThree {
    fn register(&self, r: &mut dyn Registrar) {
        r.decide(&[DecisionSite::ThumbnailRowEnd, DecisionSite::AdvicesKeptOnLoad]);
    }
    fn decide(&self, _site: DecisionSite, _args: [i64; 4], current: i64) -> i64 {
        current + 3
    }
    fn decide_bytes(&self, _site: DecisionSite, input: &[u8]) -> Option<Vec<u8>> {
        input.get(1..).map(<[u8]>::to_vec)
    }
}

/// A mod that would answer every site, but registers none.
#[derive(Default)]
struct Unregistered;

impl Hooks for Unregistered {
    fn register(&self, _r: &mut dyn Registrar) {}
    fn decide(&self, _site: DecisionSite, _args: [i64; 4], _current: i64) -> i64 {
        999
    }
    fn decide_bytes(&self, _site: DecisionSite, _input: &[u8]) -> Option<Vec<u8>> {
        Some(vec![9, 9, 9])
    }
}

/// Behaviour: the registrar keeps the sites a mod decides; `TestHost::decide` folds the game's answer through the
/// mods that registered the site, in load order, each getting the previous answer; a mod that did not register the
/// site is never asked.
/// Why: this is the fold the game runs at a decision site; two mods compose and the order is the load order.
#[test]
fn decisions_fold_through_the_subscribers_in_load_order() {
    let registrar = TestRegistrar::of(&NoKickOut);
    assert_eq!(
        registrar.decisions(),
        DecisionSet::EMPTY.with(DecisionSite::GrowthReplaceOccupied).with(DecisionSite::PortStageSwap)
    );
    assert!(registrar.decides(DecisionSite::PortStageSwap));
    assert!(!registrar.decides(DecisionSite::CursorType));
    assert!(TestRegistrar::of(&Unregistered).decisions().is_empty());

    let host = TestHost::new();
    let site = DecisionSite::ThumbnailRowEnd;
    assert_eq!(host.decide(&[&Doubler, &Unregistered, &AddThree], site, [0; 4], 5), 13, "(5 * 2) + 3");
    assert_eq!(host.decide(&[&AddThree, &Doubler], site, [0; 4], 5), 16, "(5 + 3) * 2");
    assert_eq!(host.decide(&[&Unregistered], site, [0; 4], 5), 5, "nobody registered the site");
    assert_eq!(host.decide(&[], site, [0; 4], 5), 5);

    let replace = DecisionSite::GrowthReplaceOccupied;
    assert_eq!(host.decide(&[&NoKickOut], replace, [0b001, 0b110, 0, 0], 1), 0, "no wealth in common: kept");
    assert_eq!(host.decide(&[&NoKickOut], replace, [0b011, 0b010, 0, 0], 1), 1, "a shared wealth: replaced");
    assert_eq!(host.decide(&[&NoKickOut], replace, [0b011, 0b010, 0, 0], 0), 0, "the game said no already");

    let advices = DecisionSite::AdvicesKeptOnLoad;
    assert_eq!(host.decide_bytes(&[&Doubler, &AddThree], advices, &[1, 2, 3]), Some(vec![2, 3]));
    assert_eq!(host.decide_bytes(&[&Unregistered], advices, &[1, 2, 3]), None, "nobody changed the answer");
    assert_eq!(host.decide_bytes(&[&AddThree, &AddThree], advices, &[1, 2, 3]), Some(vec![3]));
}

/// A mod that sets, overrides and resets rules when it is enabled.
#[derive(Default)]
struct Giant;

impl Hooks for Giant {
    fn register(&self, _r: &mut dyn Registrar) {}
    fn enabled(&self, host: &mut dyn SimHost) {
        host.command(Command::Rules(RuleCommand::Set(Rule::MaxCitySide(512))));
        host.command(Command::Rules(RuleCommand::Set(Rule::ExemplarPatching(true))));
        host.command(Command::Batch(vec![
            Command::Rules(RuleCommand::Set(Rule::MaxCitySide(1024))),
            Command::Rules(RuleCommand::Set(Rule::MaxRegionUnits(16))),
        ]));
        host.command(Command::Rules(RuleCommand::Reset(RuleKind::ExemplarPatching)));
    }
    fn disabling(&self, host: &mut dyn SimHost) {
        host.command(Command::Rules(RuleCommand::ResetAll));
    }
}

/// Behaviour: the rules a mod sets are kept per kind, the last one winning, inside batches too; a reset drops one
/// kind and `ResetAll` drops every kind.
/// Why: the game merges a mod's rule commands the same way, so a test sees what the game would read.
#[test]
fn the_test_host_keeps_the_rules_a_mod_sets() {
    let mut host = TestHost::new();
    assert!(host.rules().is_empty());
    Giant.enabled(&mut host);
    assert_eq!(host.rules().get(RuleKind::MaxCitySide), Some(&Rule::MaxCitySide(1024)));
    assert_eq!(host.rules().get(RuleKind::MaxRegionUnits), Some(&Rule::MaxRegionUnits(16)));
    assert_eq!(host.rules().get(RuleKind::ExemplarPatching), None, "reset");
    assert_eq!(host.rules().len(), 2);
    assert_eq!(
        host.rules().iter().map(Rule::kind).collect::<Vec<_>>(),
        [RuleKind::MaxCitySide, RuleKind::MaxRegionUnits]
    );
    host.reset();
    assert_eq!(host.rules().len(), 2, "reset keeps what the commands changed");
    Giant.disabling(&mut host);
    assert!(host.rules().is_empty());
}

/// Behaviour: a rule or a command out of its bounds is refused by `check`, with a reason.
/// Why: the host drops such a command before the engine reads it; a mod's own test sees the same verdict.
#[test]
fn out_of_bounds_rules_and_commands_are_refused() {
    let refused = [
        Rule::NeighborCommuteEdges([0b1_0000, 0, 0, 0]),
        Rule::TripCapacityWealthSource([3, 0, 0]),
        Rule::SeaportTripFactorOrder([0, 0]),
        Rule::SeaportTripFactorOrder([2, 0]),
        Rule::FerryMinClearance(f32::NAN),
        Rule::FerryMinClearance(-1.0),
        Rule::MaxCitySide(0),
        Rule::MaxCitySide(2048),
        Rule::MaxCitySide(100),
        Rule::MaxRegionUnits(0),
        Rule::MaxRegionUnits(17),
        Rule::TunnelRoutedNetworkTypes(vec![0; 33]),
        Rule::PropertyReadOverrides(vec![
            PropertyReadOverride {
                building_type: 0,
                property: 0,
                when_value: 0,
                read_as: 0
            };
            257
        ]),
        Rule::OrdinanceTravelStrategyFallback(vec![OrdinanceTravelFallback { ordinance: 0, strategy: [0; 9] }; 65]),
        Rule::TravelTypeNetworkFlags(vec![TravelTypeFlags { travel_type: 0, networks: 0 }; 65]),
        Rule::TransportMenuExtraGroups(vec![
            MenuGroup { id: 0, label: String::new(), icon: None, items: Vec::new() };
            33
        ]),
        Rule::TransportMenuExtraGroups(vec![MenuGroup {
            id: 0,
            label: "x".repeat(257),
            icon: None,
            items: Vec::new(),
        }]),
    ];
    for rule in refused {
        assert!(rule.check().is_err(), "{rule:?}");
        assert!(Command::Rules(RuleCommand::Set(rule.clone())).check().is_err(), "{rule:?}");
    }
    assert_eq!(Rule::SeaportTripFactorOrder([1, 0]).check(), Ok(()));
    assert_eq!(Rule::MaxCitySide(64).check(), Ok(()));
    assert_eq!(Rule::MaxRegionUnits(1).check(), Ok(()));
    assert_eq!(Rule::FerryMinClearance(0.0).check(), Ok(()));
    assert_eq!(RuleCommand::Reset(RuleKind::SeamApron).check(), Ok(()));
    assert_eq!(RuleCommand::ResetAll.check(), Ok(()));

    let commands = [
        Command::WorldEdit(WorldEditCommand::FoundCity { name: String::new(), funds: Money(0), date: date() }),
        Command::WorldEdit(WorldEditCommand::FoundCity { name: "a\nb".into(), funds: Money(0), date: date() }),
        Command::WorldEdit(WorldEditCommand::FoundCity { name: "x".repeat(65), funds: Money(0), date: date() }),
        Command::WorldEdit(WorldEditCommand::FoundCity { name: "Mega".into(), funds: Money(-1), date: date() }),
        Command::Job(JobCommand::Progress { done: 3, total: 2 }),
        Command::Env(EnvCommand::SetDate { year: 2000, month: 0, day: 1 }),
        Command::Env(EnvCommand::SetDate { year: 2000, month: 13, day: 1 }),
        Command::Env(EnvCommand::SetDate { year: 2000, month: 2, day: 30 }),
        Command::Env(EnvCommand::SetDate { year: 2000, month: 1, day: 0 }),
        Command::Economy(EconomyCommand::SetTransientCapRelief { building_type: BuildingTypeId(1), amount: f32::NAN }),
        Command::Economy(EconomyCommand::SetYearToDate { line: 1, values: vec![Money(0); 13] }),
        Command::Economy(EconomyCommand::SetLineItemFullExpenses { department: 1, item: 2, amount: Money(-1) }),
        Command::Ui(UiCommand::RegisterRegionButton { id: String::new(), label: "x".into(), enabled: true }),
        Command::Ui(UiCommand::RegisterRegionButton { id: "b".into(), label: "x".repeat(257), enabled: true }),
        Command::Ui(UiCommand::ShowConfirm { id: "c".into(), text: "x".repeat(257) }),
        Command::Ui(UiCommand::ShowConfirm { id: "bad id".into(), text: "ok".into() }),
        Command::Ui(UiCommand::SetRegionProgress { id: "p".into(), done: 5, total: 4 }),
    ];
    for command in commands {
        assert!(command.check().is_err(), "{command:?}");
    }
    assert_eq!(Command::Env(EnvCommand::SetDate { year: 2000, month: 2, day: 29 }).check(), Ok(()), "a leap day");
    assert_eq!(Command::Env(EnvCommand::SetDate { year: 2000, month: 12, day: 31 }).check(), Ok(()));
    assert_eq!(Command::Job(JobCommand::Progress { done: 0, total: 0 }).check(), Ok(()));
    assert_eq!(Command::Economy(EconomyCommand::SetYearToDate { line: 1, values: vec![Money(0); 12] }).check(), Ok(()));
    assert!(Command::Batch(vec![Command::Job(JobCommand::Progress { done: 3, total: 2 })]).check().is_err());
}

/// Behaviour: the demand-addressed cap relief is economy command 11 and carries the demand, the building type and the
/// amount in that order; an amount that is no number is refused like the old relief's. Why: SCHEMA R1 (Wave 9) pins
/// tag 11, and a guest names the demand it relieves instead of the host picking the I-HT cap.
#[test]
fn demand_cap_relief_is_economy_command_11() {
    let relief = |amount| {
        Command::Economy(EconomyCommand::SetDemandCapRelief {
            demand: 0x4c00,
            building_type: BuildingTypeId(0x0384_0000),
            amount,
        })
    };
    assert_eq!(round(&relief(2.5)), [6, 11, 0x00, 0x4c, 0, 0, 0, 0, 0x84, 0x03, 0x00, 0x00, 0x20, 0x40]);
    assert_eq!(relief(2.5).check(), Ok(()));
    assert!(relief(f32::NAN).check().is_err());
    assert!(relief(f32::INFINITY).check().is_err());
}

/// Behaviour: the six queries of API 1.1 take the numbers 40..=45 and their replies carry the same numbers; an
/// over-long list reply passes no cap check.
/// Why: query numbers are append-only and a reply names the query it answers.
#[test]
fn the_1_1_queries_are_pinned_and_capped() {
    let rect = CellRect { x0: 1, z0: 2, x1: 3, z1: 4 };
    let filter = OccupantFilter {
        kinds: OccupantKinds::NONE.with(OccupantKind::Network),
        networks: NetworkSet::EMPTY.with(NetworkKind::PowerLine),
    };
    let queries = [
        (Query::BudgetLineItems { department: 7 }, 40),
        (Query::BudgetHistory, 41),
        (Query::OccupiedBuildingTypes, 42),
        (Query::OccupantsIn { rect, filter }, 43),
        (Query::NetworkTypeInfo { network_type: 6 }, 44),
        (Query::TrafficTable { kind: RuleKind::TransitNetworkTypes }, 45),
    ];
    for (query, number) in queries {
        assert_eq!(round(&query)[0], number, "{query:?}");
    }
    assert_eq!(round(&Query::BudgetLineItems { department: 7 }), [40, 7, 0, 0, 0]);
    assert_eq!(round(&Query::TrafficTable { kind: RuleKind::TransitNetworkTypes }), [45, 23]);

    let item = LineItem { id: 3, full_expense: Money(10), expense: Money(8), income: Money(1) };
    let history = BudgetHistoryLine { line: 2, values: vec![Money(5); 12] };
    let count = BuildingTypeCount { building_type: BuildingTypeId(0x99), count: 4 };
    let network = NetworkTypeData {
        network_type: 6,
        name: "Rail".into(),
        max_slope: 0.1,
        max_slope_change: 0.05,
        travel_types: 0x40,
    };
    let replies = [
        (QueryReply::LineItems(vec![item.clone()]), 40),
        (QueryReply::BudgetHistory(vec![history.clone()]), 41),
        (QueryReply::BuildingTypes(vec![count.clone()]), 42),
        (QueryReply::OccupantsIn(Vec::new()), 43),
        (QueryReply::NetworkType(Some(network)), 44),
        (QueryReply::TrafficTable(Some(Rule::TransitNetworkTypes([3; 13]))), 45),
        (QueryReply::NetworkType(None), 44),
        (QueryReply::TrafficTable(None), 45),
    ];
    for (reply, number) in replies {
        assert_eq!(round(&reply)[0], number, "{reply:?}");
        assert!(reply.within_caps(), "{reply:?}");
    }
    assert!(!QueryReply::LineItems(vec![item; MAX_ITEMS + 1]).within_caps());
    assert!(!QueryReply::BuildingTypes(vec![count; MAX_ITEMS + 1]).within_caps());
    assert!(!QueryReply::BudgetHistory(vec![BudgetHistoryLine { line: 1, values: vec![Money(0); 13] }]).within_caps());
    let occupant = OccupantInfo {
        id: ObjRef::from_raw(1),
        kind: OccupantKind::Network,
        exemplar: Tgi::default(),
        position: [0.0; 3],
        rotation: 0,
        bounds: [[0.0; 3]; 2],
    };
    assert!(!QueryReply::OccupantsIn(vec![occupant; MAX_ITEMS + 1]).within_caps());
}

/// Behaviour: the queries of API 1.1 answer what a test seeded through the test host, and `text` reads `[strings]`.
/// Why: a mod reads budgets and traffic tables through these; a mod's own test seeds them the same way.
#[test]
fn the_1_1_queries_answer_what_the_test_seeded() {
    let mut host = TestHost::new();
    let item = LineItem { id: 3, full_expense: Money(10), expense: Money(8), income: Money(0) };
    host.seed_query(Query::BudgetLineItems { department: 7 }, QueryReply::LineItems(vec![item.clone()]))
        .set_text("button.convert", "Converter");
    assert_eq!(host.query(&Query::BudgetLineItems { department: 7 }), QueryReply::LineItems(vec![item]));
    assert_eq!(host.query(&Query::BudgetLineItems { department: 8 }), QueryReply::Unsupported);
    assert_eq!(host.text("button.convert").as_deref(), Some("Converter"));
    assert_eq!(host.text("button.other"), None);
}

/// A mod that answers none of the 1.1 hooks.
#[derive(Default)]
struct Silent;

impl Hooks for Silent {
    fn register(&self, _r: &mut dyn Registrar) {}
}

/// Behaviour: a mod that does not override the hooks of API 1.1 answers "do what the game does" for each: no
/// replacement, an empty list, the game's own decision.
/// Why: every hook's default must leave the game unchanged, so a mod pays nothing for hooks it ignores.
#[test]
fn the_defaults_of_the_1_1_hooks_leave_the_game_alone() {
    let mut host = TestHost::new();
    let cell = CellXZ { x: 1, z: 2 };
    Silent.budget_recalculating(&mut host, &mut BudgetRecalculatingEvent { date: date(), department: None });
    Silent.network_rules_loaded(&mut host, &mut NetworkRulesEvent { chunk: 0, last: true, lines: Vec::new() });
    Silent.region_button_pressed(&mut host, &mut RegionButtonEvent { id: "b".into() });
    Silent.confirm_answered(&mut host, &mut ConfirmAnsweredEvent { id: "b".into(), yes: true });
    assert!(host.commands().is_empty() && host.logs().is_empty());
    let chunk = TerrainChunkEvent { chunk_x: 0, chunk_z: 0, width: 1, height: 1, heights: vec![0.0; 4] };
    assert_eq!(Silent.terrain_cell_diagonals(&host, &chunk), None);
    assert_eq!(Silent.bridge_far_abutment(&host, &BridgeSpanEvent { steps: Vec::new() }), None);
    assert!(Silent.adjust_tile_subsets(&host, &TileSubsetsEvent { candidates: Vec::new() }).is_empty());
    assert!(Silent.network_slope_constraints(&host, &SlopeCellsEvent { cells: Vec::new() }).is_empty());
    let piece = PuzzlePieceEvent { piece_id: 1, cursor: cell, rot_flip: 0, neighbours: [0; 8] };
    assert_eq!(Silent.puzzle_piece_placement(&host, &piece), None);
    assert_eq!(Silent.cli_command(&mut host, &CliCommandEvent { args: vec!["run".into()] }), None);
    for site in DecisionSite::ALL {
        assert_eq!(Silent.decide(site, [1, 2, 3, 4], 42), 42, "{site:?}");
        assert_eq!(Silent.decide_bytes(site, &[1, 2]), None, "{site:?}");
    }
    assert!(TestRegistrar::of(&Silent).decisions().is_empty());
}
