//! Done-when item 4 as a machine check: every operation the support matrix says the game runs (`Support::runs()`:
//! supported, partial and mode-limited) names at least one behavioural test that reaches a mod through the game's own
//! call site and asserts what changed, or it is listed as a known gap. A mode-limited command also names the test of
//! its refusal (`command:X#refused`).
//!
//! An operation whose only evidence is gated (`Gate::Wasm32`, `Gate::OfficialDist`) stays a known gap unless it is
//! reviewed as provable at game level only with a compiled guest ([`GATED_ONLY`]).
//!
//! The rows live in one file per work packet (`support_evidence/{existing,p1,p2,p3}.rs`), each with its `EVIDENCE` and
//! its `KNOWN_GAPS`, so packets edit only their own file. A packet moves an operation from its gaps to its evidence.
//!
//! Operation ids: `hook:<Hook::name>`, `site:<DecisionSite:?>`, `rule:<RuleKind:?>`, `query:<query_support name>`,
//! `command:<command_support name>` (and `command:<name>#refused` for a `Mode` command),
//! `provider:<provider_support row>`, `slot:<SYSTEM_CATALOGUE name>`. A test is `crates/<path>.rs::<fn>`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use avenue_mod_api::command::{
    AudioCommand, CameraCommand, CheatCommand, Command, EconomyCommand, EnvCommand, ExportCommand, GroundCommand,
    InterfaceCommand, JobCommand, LogCommand, LotCommand, NetworkCommand, OverlayCommand, RegionCommand,
    ResourceCommand, StorageCommand, TerrainCommand, ToolCommand, ToolRef, UiCommand, WorldEditCommand,
};
use avenue_mod_api::provider::schema::ProviderOp;
use avenue_mod_api::query::Query;
use avenue_mod_api::support::{
    SYSTEM_CATALOGUE, Support, command_support, hook_support, provider_support, query_support, rule_support,
    site_support,
};
use avenue_mod_api::{DecisionSite, Hook, Rule, RuleCommand, RuleKind, Wire};

#[path = "support_evidence/existing.rs"]
mod existing;
#[path = "support_evidence/p1.rs"]
mod p1;
#[path = "support_evidence/p2.rs"]
mod p2;
#[path = "support_evidence/p3.rs"]
mod p3;

/// How the named tests run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gate {
    /// In a plain `cargo test`.
    Default,
    /// Only with the `wasm32-unknown-unknown` target (`#[ignore]` or a build of a guest).
    Wasm32,
    /// Only with `AVENUE_OFFICIAL_WASM_DIST` set (the test returns early without it).
    #[allow(dead_code, reason = "no row needs the official dist now; the checker keeps the gate for the next one")]
    OfficialDist,
}

/// One operation and the tests that show its effect (or its refusal, for a `#refused` id).
pub struct Row {
    pub op: &'static str,
    pub tests: &'static [&'static str],
    pub gate: Gate,
}

/// Every row file: its name, its evidence and its known gaps.
const PARTS: [(&str, &[Row], &[&str]); 4] = [
    ("existing", existing::EVIDENCE, existing::KNOWN_GAPS),
    ("p1", p1::EVIDENCE, p1::KNOWN_GAPS),
    ("p2", p2::EVIDENCE, p2::KNOWN_GAPS),
    ("p3", p3::EVIDENCE, p3::KNOWN_GAPS),
];

/// Operations reviewed as provable at game level only with a compiled guest: their game-level evidence is gated.
const GATED_ONLY: &[&str] = &["slot:traffic.routes@1", "hook:route_cost_transform", "hook:route_committed"];

/// The known gaps of all row files together. It may only go down: moving an operation to the evidence lowers it.
const KNOWN_GAPS_PINNED: usize = 0;

/// Files whose tests never count as evidence: support-matrix, declaration and byte-encoding checks, and the
/// no-city query defaults.
const NOT_EVIDENCE: &[&str] = &[
    "crates/mod-api/src/support.rs",
    "crates/avenue/tests/support_sites.rs",
    "crates/av-mods/tests/support_matrix.rs",
    "crates/mod-api/src/provider/schema_tests.rs",
    "crates/av-mods/src/wasm/abi_tests.rs",
    "crates/av-mods/src/wasm/imports/tests_host_calls.rs",
    "crates/avenue/src/mod_world/query.rs::every_query_has_an_answer_with_no_city_open",
];

fn repo() -> PathBuf {
    // cargo test runs from the package directory, `crates/avenue`.
    PathBuf::from("../..")
}

/// A value read from zeros: the first variant of every enum, empty lists and strings, zero numbers.
fn z<T: Wire>() -> T {
    let zeros = [0u8; 256];
    T::decode(&mut &zeros[..]).expect("the value decodes from zeros")
}

/// One query of each variant.
fn every_query() -> Vec<Query> {
    vec![
        Query::HeightField { rect: z() },
        Query::SeaLevel,
        Query::LotAt { cell: z() },
        Query::LotsInRect { rect: z() },
        Query::OccupantsInRect { rect: z(), kinds: z() },
        Query::BudgetSummary,
        Query::DemandDetail { id: 0 },
        Query::Ordinances,
        Query::RegionInfo,
        Query::Clock,
        Query::Exemplar(z()),
        Query::NetworkTilesInRect { rect: z() },
        Query::ResourceList { type_id: 0, group_id: None, cursor: 0 },
        Query::OccupantProperty { object: z(), property: 0 },
        Query::BuildingStyles,
        Query::LanePolylines { rect: z() },
        Query::MenuCatalog { menu: 0 },
        Query::Grid { kind: z() },
        Query::PlacedObjects { request: 0 },
        Query::Text { key: String::new() },
        Query::GridRect { kind: z(), rect: z() },
        Query::BudgetLineItems { department: 0 },
        Query::BudgetHistory,
        Query::OccupiedBuildingTypes,
        Query::OccupantsIn { rect: z(), filter: z() },
        Query::NetworkTypeInfo { network_type: 0 },
        Query::TrafficTable { kind: RuleKind::PathPriorGroups },
        Query::LedgerLines,
        Query::ReadModel { provider: String::new(), interface: String::new(), major: 1 },
    ]
}

/// The slot of a query's variant. No `_` arm: a new variant does not compile until it has a slot and a sample.
fn query_slot(query: &Query) -> usize {
    match query {
        Query::HeightField { .. } => 0,
        Query::SeaLevel => 1,
        Query::LotAt { .. } => 2,
        Query::LotsInRect { .. } => 3,
        Query::OccupantsInRect { .. } => 4,
        Query::BudgetSummary => 5,
        Query::DemandDetail { .. } => 6,
        Query::Ordinances => 7,
        Query::RegionInfo => 8,
        Query::Clock => 9,
        Query::Exemplar(..) => 10,
        Query::NetworkTilesInRect { .. } => 11,
        Query::ResourceList { .. } => 12,
        Query::OccupantProperty { .. } => 13,
        Query::BuildingStyles => 14,
        Query::LanePolylines { .. } => 15,
        Query::MenuCatalog { .. } => 16,
        Query::Grid { .. } => 17,
        Query::PlacedObjects { .. } => 18,
        Query::Text { .. } => 19,
        Query::GridRect { .. } => 20,
        Query::BudgetLineItems { .. } => 21,
        Query::BudgetHistory => 22,
        Query::OccupiedBuildingTypes => 23,
        Query::OccupantsIn { .. } => 24,
        Query::NetworkTypeInfo { .. } => 25,
        Query::TrafficTable { .. } => 26,
        Query::LedgerLines => 27,
        Query::ReadModel { .. } => 28,
    }
}

const QUERY_SLOTS: usize = 29;

/// One command of each variant, nested groups included; `Tool::Arm` once with the prop tool and once without.
fn every_command() -> Vec<Command> {
    let rule = Rule::MaxCitySide(1024);
    let commands = vec![
        Command::Batch(Vec::new()),
        Command::Lots(LotCommand::SetZone { cell_x: 0, cell_z: 0, zone: 0, historical: false }),
        Command::Lots(LotCommand::PlaceZoneCells { zone: z(), cells: Vec::new(), auto_streets: false }),
        Command::Lots(LotCommand::PlaceProp { request: 0, prop: z(), position: [0.0; 3], rotation: 0 }),
        Command::Lots(LotCommand::PlaceFlora { request: 0, flora: z(), position: [0.0; 2] }),
        Command::Lots(LotCommand::PlopLot { request: 0, lot: z(), cell: z(), facing: z() }),
        Command::Lots(LotCommand::Bulldoze { rect: z(), kinds: z() }),
        Command::Lots(LotCommand::RemoveOccupant { object: z() }),
        Command::Lots(LotCommand::SetHistorical { cell: z(), historical: false }),
        Command::Lots(LotCommand::SetActiveStyles { styles: Vec::new(), one_at_a_time: false }),
        Command::Network(NetworkCommand::Drag { kind: z(), from: z(), to: z() }),
        Command::Terrain(TerrainCommand::SetAltitudes { origin: z(), width: 0, height: 0, heights: Vec::new() }),
        Command::Terrain(TerrainCommand::Flatten { rect: z(), height: 0.0 }),
        Command::Terrain(TerrainCommand::Smooth { rect: z(), strength: 0.0 }),
        Command::Terrain(TerrainCommand::ApplyBrush { brush: z(), center: [0.0; 2], radius: 0.0, strength: 0.0 }),
        Command::Ground(GroundCommand::SetShape { id: 0, shape: z() }),
        Command::Ground(GroundCommand::ClearShape { id: 0 }),
        Command::Ground(GroundCommand::ClearShapes),
        Command::Overlay(OverlayCommand::SetGridOverlay { id: 0, overlay: z() }),
        Command::Overlay(OverlayCommand::ClearGridOverlay { id: 0 }),
        Command::Overlay(OverlayCommand::ClearGridOverlays),
        Command::Economy(EconomyCommand::Deposit(z())),
        Command::Economy(EconomyCommand::Withdraw(z())),
        Command::Economy(EconomyCommand::SetTaxRate { zone: 0, wealth: 0, rate: 0.0 }),
        Command::Economy(EconomyCommand::SetFunding { department: 0, pct: 0 }),
        Command::Economy(EconomyCommand::SetOrdinance { id: 0, enabled: false }),
        Command::Economy(EconomyCommand::IssueBond { amount: z() }),
        Command::Economy(EconomyCommand::SetLineItemFullExpenses { department: 0, item: 0, amount: z() }),
        Command::Economy(EconomyCommand::RemoveLineItem { department: 0, item: 0 }),
        Command::Economy(EconomyCommand::SetTransientCapRelief { building_type: z(), amount: 0.0 }),
        Command::Economy(EconomyCommand::SetYearToDate { line: 0, values: Vec::new() }),
        Command::Economy(EconomyCommand::PostLedger { transaction: z() }),
        Command::Economy(EconomyCommand::SetDemandCapRelief { demand: 0, building_type: z(), amount: 0.0 }),
        Command::Camera(CameraCommand::SetMode(z())),
        Command::Camera(CameraCommand::SetPose(z())),
        Command::Camera(CameraCommand::SetLens(z())),
        Command::Camera(CameraCommand::SetLimits(z())),
        Command::Camera(CameraCommand::AnimateTo { pose: z(), seconds: 0.0 }),
        Command::Camera(CameraCommand::SetShaderParam { slot: 0, index: 0, value: [0.0; 4] }),
        Command::Camera(CameraCommand::SetSunPath(None)),
        Command::Camera(CameraCommand::SetCursorCapture(false)),
        Command::Camera(CameraCommand::SetRenderHint(z())),
        Command::Ui(UiCommand::RegisterPanel(z())),
        Command::Ui(UiCommand::RegisterHud(z())),
        Command::Ui(UiCommand::RegisterToolbarButton(z())),
        Command::Ui(UiCommand::RegisterKeybinding(z())),
        Command::Ui(UiCommand::SetPanelOpen { id: String::new(), open: false }),
        Command::Ui(UiCommand::SetValue { panel_id: String::new(), widget_id: String::new(), value: z() }),
        Command::Ui(UiCommand::ShowToast { text: String::new(), seconds: 0.0 }),
        Command::Ui(UiCommand::SetSetting { key: String::new(), value: z() }),
        Command::Ui(UiCommand::SetWidgets { panel_id: String::new(), tab_id: String::new(), widgets: Vec::new() }),
        Command::Ui(UiCommand::UpdateWidget { panel_id: String::new(), widget: z() }),
        Command::Ui(UiCommand::ClearWidgets { panel_id: String::new(), tab_id: String::new() }),
        Command::Ui(UiCommand::RegisterKeyConfig { tgi: z() }),
        Command::Ui(UiCommand::RegisterRegionButton { id: String::new(), label: String::new(), enabled: false }),
        Command::Ui(UiCommand::ShowConfirm { id: String::new(), text: String::new() }),
        Command::Ui(UiCommand::SetRegionProgress { id: String::new(), done: 0, total: 0 }),
        Command::Env(EnvCommand::SetSimSpeed(0)),
        Command::Env(EnvCommand::SetPaused(false)),
        Command::Env(EnvCommand::SetTimeOfDay { hour: 0.0 }),
        Command::Env(EnvCommand::SetDate { year: 0, month: 0, day: 0 }),
        Command::Env(EnvCommand::StepTimePassage),
        Command::Audio(AudioCommand::SuppressSounds { ids: Vec::new(), scope: z() }),
        Command::Tool(ToolCommand::Arm(ToolRef::Prop { prop: z() })),
        Command::Tool(ToolCommand::Arm(ToolRef::Query)),
        Command::Tool(ToolCommand::Disarm),
        Command::Cheat(CheatCommand::Register { code: String::new(), help: String::new() }),
        Command::Cheat(CheatCommand::Execute { line: String::new() }),
        Command::Region(RegionCommand::OpenCity { tile: [0; 2] }),
        Command::Region(RegionCommand::RefreshThumbnail),
        Command::Region(RegionCommand::SpawnRegionJob {
            kind: z(),
            source: String::new(),
            out: String::new(),
            payload: Vec::new(),
        }),
        Command::Resources(ResourceCommand::PatchExemplar { target: z(), edits: Vec::new() }),
        Command::Resources(ResourceCommand::RegisterBuildingStyle { id: 0, name: String::new() }),
        Command::Resources(ResourceCommand::RegisterOrdinance { exemplar: z() }),
        Command::Resources(ResourceCommand::RegisterQueryToken { token: String::new() }),
        Command::Resources(ResourceCommand::SetScriptGlobal { name: String::new(), value: z() }),
        Command::Export(ExportCommand::WriteFile { name: String::new(), bytes: Vec::new() }),
        Command::Storage(StorageCommand::SetAttachment { holder: z(), name: "a".into(), bytes: Vec::new() }),
        Command::Storage(StorageCommand::ClearAttachment { holder: z(), name: "a".into() }),
        Command::Storage(StorageCommand::RequestAutoSave),
        Command::Log(LogCommand::Info(String::new())),
        Command::Log(LogCommand::Warn(String::new())),
        Command::System { system: z(), command: 0, arguments: Vec::new() },
        Command::Rules(RuleCommand::Set(rule)),
        Command::Rules(RuleCommand::Reset(RuleKind::MaxCitySide)),
        Command::Rules(RuleCommand::ResetAll),
        Command::WorldEdit(WorldEditCommand::BeginBulk),
        Command::WorldEdit(WorldEditCommand::EndBulk),
        Command::WorldEdit(WorldEditCommand::FoundCity { name: String::new(), funds: z(), date: z() }),
        Command::Job(JobCommand::Progress { done: 0, total: 0 }),
        Command::Job(JobCommand::Cancel),
        Command::Interface(InterfaceCommand::Send { interface: String::new(), major: 1, kind: 0, bytes: Vec::new() }),
        Command::Interface(InterfaceCommand::Publish { interface: String::new(), major: 1, bytes: Vec::new() }),
    ];
    commands
}

/// The slot of a command's variant. No `_` arm: a new variant does not compile until it has a slot and a sample.
fn command_slot(command: &Command) -> usize {
    match command {
        Command::Batch(_) => 0,
        Command::Lots(lots) => match lots {
            LotCommand::SetZone { .. } => 1,
            LotCommand::PlaceZoneCells { .. } => 2,
            LotCommand::PlaceProp { .. } => 3,
            LotCommand::PlaceFlora { .. } => 4,
            LotCommand::PlopLot { .. } => 5,
            LotCommand::Bulldoze { .. } => 6,
            LotCommand::RemoveOccupant { .. } => 7,
            LotCommand::SetHistorical { .. } => 8,
            LotCommand::SetActiveStyles { .. } => 9,
        },
        Command::Network(NetworkCommand::Drag { .. }) => 10,
        Command::Terrain(terrain) => match terrain {
            TerrainCommand::SetAltitudes { .. } => 11,
            TerrainCommand::Flatten { .. } => 12,
            TerrainCommand::Smooth { .. } => 13,
            TerrainCommand::ApplyBrush { .. } => 14,
        },
        Command::Ground(ground) => match ground {
            GroundCommand::SetShape { .. } => 15,
            GroundCommand::ClearShape { .. } => 16,
            GroundCommand::ClearShapes => 17,
        },
        Command::Overlay(overlay) => match overlay {
            OverlayCommand::SetGridOverlay { .. } => 18,
            OverlayCommand::ClearGridOverlay { .. } => 19,
            OverlayCommand::ClearGridOverlays => 20,
        },
        Command::Economy(economy) => match economy {
            EconomyCommand::Deposit(_) => 21,
            EconomyCommand::Withdraw(_) => 22,
            EconomyCommand::SetTaxRate { .. } => 23,
            EconomyCommand::SetFunding { .. } => 24,
            EconomyCommand::SetOrdinance { .. } => 25,
            EconomyCommand::IssueBond { .. } => 26,
            EconomyCommand::SetLineItemFullExpenses { .. } => 27,
            EconomyCommand::RemoveLineItem { .. } => 28,
            EconomyCommand::SetTransientCapRelief { .. } => 29,
            EconomyCommand::SetYearToDate { .. } => 30,
            EconomyCommand::PostLedger { .. } => 31,
            EconomyCommand::SetDemandCapRelief { .. } => 32,
        },
        Command::Camera(camera) => match camera {
            CameraCommand::SetMode(_) => 33,
            CameraCommand::SetPose(_) => 34,
            CameraCommand::SetLens(_) => 35,
            CameraCommand::SetLimits(_) => 36,
            CameraCommand::AnimateTo { .. } => 37,
            CameraCommand::SetShaderParam { .. } => 38,
            CameraCommand::SetSunPath(_) => 39,
            CameraCommand::SetCursorCapture(_) => 40,
            CameraCommand::SetRenderHint(_) => 41,
        },
        Command::Ui(ui) => match ui {
            UiCommand::RegisterPanel(_) => 42,
            UiCommand::RegisterHud(_) => 43,
            UiCommand::RegisterToolbarButton(_) => 44,
            UiCommand::RegisterKeybinding(_) => 45,
            UiCommand::SetPanelOpen { .. } => 46,
            UiCommand::SetValue { .. } => 47,
            UiCommand::ShowToast { .. } => 48,
            UiCommand::SetSetting { .. } => 49,
            UiCommand::SetWidgets { .. } => 50,
            UiCommand::UpdateWidget { .. } => 51,
            UiCommand::ClearWidgets { .. } => 52,
            UiCommand::RegisterKeyConfig { .. } => 53,
            UiCommand::RegisterRegionButton { .. } => 54,
            UiCommand::ShowConfirm { .. } => 55,
            UiCommand::SetRegionProgress { .. } => 56,
        },
        Command::Env(env) => match env {
            EnvCommand::SetSimSpeed(_) => 57,
            EnvCommand::SetPaused(_) => 58,
            EnvCommand::SetTimeOfDay { .. } => 59,
            EnvCommand::SetDate { .. } => 60,
            EnvCommand::StepTimePassage => 61,
        },
        Command::Audio(AudioCommand::SuppressSounds { .. }) => 62,
        Command::Tool(tool) => match tool {
            ToolCommand::Arm(ToolRef::Prop { .. }) => 63,
            ToolCommand::Arm(
                ToolRef::PlopLot { .. }
                | ToolRef::Network { .. }
                | ToolRef::Flora { .. }
                | ToolRef::Zone { .. }
                | ToolRef::Query
                | ToolRef::Bulldoze,
            ) => 64,
            ToolCommand::Disarm => 65,
        },
        Command::Cheat(cheat) => match cheat {
            CheatCommand::Register { .. } => 66,
            CheatCommand::Execute { .. } => 67,
        },
        Command::Region(region) => match region {
            RegionCommand::OpenCity { .. } => 68,
            RegionCommand::RefreshThumbnail => 69,
            RegionCommand::SpawnRegionJob { .. } => 70,
        },
        Command::Resources(resources) => match resources {
            ResourceCommand::PatchExemplar { .. } => 71,
            ResourceCommand::RegisterBuildingStyle { .. } => 72,
            ResourceCommand::RegisterOrdinance { .. } => 73,
            ResourceCommand::RegisterQueryToken { .. } => 74,
            ResourceCommand::SetScriptGlobal { .. } => 75,
        },
        Command::Export(ExportCommand::WriteFile { .. }) => 76,
        Command::Storage(storage) => match storage {
            StorageCommand::SetAttachment { .. } => 77,
            StorageCommand::ClearAttachment { .. } => 78,
            StorageCommand::RequestAutoSave => 79,
        },
        Command::Log(log) => match log {
            LogCommand::Info(_) => 80,
            LogCommand::Warn(_) => 81,
        },
        Command::System { .. } => 82,
        Command::Rules(rules) => match rules {
            RuleCommand::Set(_) => 83,
            RuleCommand::Reset(_) => 84,
            RuleCommand::ResetAll => 85,
        },
        Command::WorldEdit(edit) => match edit {
            WorldEditCommand::BeginBulk => 86,
            WorldEditCommand::EndBulk => 87,
            WorldEditCommand::FoundCity { .. } => 88,
        },
        Command::Job(job) => match job {
            JobCommand::Progress { .. } => 89,
            JobCommand::Cancel => 90,
        },
        Command::Interface(interface) => match interface {
            InterfaceCommand::Send { .. } => 91,
            InterfaceCommand::Publish { .. } => 92,
        },
    }
}

const COMMAND_SLOTS: usize = 93;

/// Asserts that `slots` hits every slot below `count` exactly once.
fn assert_each_slot_once(family: &str, slots: impl Iterator<Item = usize>, count: usize) {
    let mut hits = vec![0u32; count];
    for slot in slots {
        hits[slot] += 1;
    }
    let wrong: Vec<(usize, u32)> = hits.into_iter().enumerate().filter(|(_, hits)| *hits != 1).collect();
    assert!(wrong.is_empty(), "{family} samples hit these slots not exactly once (slot, hits): {wrong:?}");
}

/// The ids every running operation must have evidence (or a known gap) for.
fn required_ids() -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let mut keep = |id: String, support: Support| {
        if support.runs() {
            if matches!(support, Support::Mode { .. }) {
                ids.insert(format!("{id}#refused"));
            }
            ids.insert(id);
        }
    };
    for hook in Hook::ALL {
        keep(format!("hook:{}", hook.name()), hook_support(hook));
    }
    for site in DecisionSite::ALL {
        keep(format!("site:{site:?}"), site_support(site));
    }
    for kind in RuleKind::ALL {
        keep(format!("rule:{kind:?}"), rule_support(kind));
    }
    for op in ProviderOp::ALL {
        let (row, support) = provider_support(*op);
        keep(format!("provider:{row}"), support);
    }
    for (slot, support) in SYSTEM_CATALOGUE {
        keep(format!("slot:{slot}"), support);
    }
    for query in every_query() {
        let (name, support) = query_support(&query);
        keep(format!("query:{name}"), support);
    }
    for command in every_command() {
        let (name, support) = command_support(&command);
        keep(format!("command:{name}"), support);
    }
    ids
}

fn all_rows() -> impl Iterator<Item = (&'static str, &'static Row)> {
    PARTS.iter().flat_map(|(part, rows, _)| rows.iter().map(move |row| (*part, row)))
}

fn all_gaps() -> impl Iterator<Item = (&'static str, &'static str)> {
    PARTS.iter().flat_map(|(part, _, gaps)| gaps.iter().map(move |gap| (*part, *gap)))
}

/// Behaviour: every operation the game runs has evidence or is a known gap, never both, and no row or gap names an
/// operation that does not exist or does not run; the samples cover every query and command variant once. Why:
/// Done-when item 4 (every advertised operation has an effect or refusal test) stays true as the matrix grows.
#[test]
fn every_running_op_has_evidence_or_a_known_gap() {
    assert_each_slot_once("query", every_query().iter().map(query_slot), QUERY_SLOTS);
    assert_each_slot_once("command", every_command().iter().map(command_slot), COMMAND_SLOTS);
    let required = required_ids();
    let mut problems = Vec::new();
    let mut evidenced: BTreeMap<&str, &str> = BTreeMap::new();
    for (part, row) in all_rows() {
        if row.tests.is_empty() {
            problems.push(format!("{part}: {} names no test", row.op));
        }
        if let Some(other) = evidenced.insert(row.op, part) {
            problems.push(format!("{part}: {} already has a row in {other}", row.op));
        }
        if !required.contains(row.op) {
            problems.push(format!("{part}: {} is not a running operation", row.op));
        }
    }
    let mut gaps: BTreeMap<&str, &str> = BTreeMap::new();
    for (part, gap) in all_gaps() {
        if let Some(other) = gaps.insert(gap, part) {
            problems.push(format!("{part}: the gap {gap} is already listed in {other}"));
        }
        if !required.contains(gap) {
            problems.push(format!("{part}: the gap {gap} is not a running operation"));
        }
        // A gap may keep gated evidence: it is a gap until a test of a plain `cargo test` shows the effect.
        if all_rows().any(|(_, row)| row.op == gap && row.gate == Gate::Default) {
            let evidence = evidenced.get(gap).copied().unwrap_or_default();
            problems.push(format!("{part}: {gap} is a gap and has evidence in {evidence}"));
        }
    }
    for id in &required {
        if !evidenced.contains_key(id.as_str()) && !gaps.contains_key(id.as_str()) {
            problems.push(format!("{id} has neither evidence nor a known gap"));
        }
    }
    for (part, row) in all_rows() {
        let gated_only =
            all_rows().filter(|(_, other)| other.op == row.op).all(|(_, other)| other.gate != Gate::Default);
        if gated_only && !GATED_ONLY.contains(&row.op) && !gaps.contains_key(row.op) {
            problems.push(format!("{part}: {} has only gated evidence and is not reviewed as gated only", row.op));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The test functions of `text` named `name`: the attribute lines above the `fn` and the body.
fn find_test<'a>(text: &'a str, name: &str) -> Option<(Vec<&'a str>, &'a str)> {
    let lines: Vec<&str> = text.lines().collect();
    let needle = format!("fn {name}(");
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if !(trimmed.starts_with(&needle) || trimmed.starts_with(&format!("pub {needle}"))) {
            continue;
        }
        let mut attributes = Vec::new();
        for above in lines[..index].iter().rev() {
            let above = above.trim();
            if above.starts_with("#[") {
                attributes.push(above);
            } else if !above.starts_with("///") && !above.starts_with("//") {
                break;
            }
        }
        let indent = &line[..line.len() - trimmed.len()];
        let close = format!("{indent}}}");
        let start = text.find(*line).unwrap_or(0);
        let rest = &text[start..];
        let end = rest.lines().position(|body| body == close).map_or(rest.len(), |count| {
            rest.lines().take(count + 1).map(|body| body.len() + 1).sum::<usize>().min(rest.len())
        });
        return Some((attributes, &rest[..end]));
    }
    None
}

/// Whether the module file `file` (`crates/<crate>/src/...`) is compiled into its crate's tests.
fn reachable_src(root: &Path, file: &str) -> Result<(), String> {
    let path = Path::new(file);
    let name = path.file_name().and_then(|name| name.to_str()).ok_or("no file name")?;
    let stem = name.trim_end_matches(".rs");
    let dir = path.parent().ok_or("no folder")?;
    if dir.file_name().and_then(|name| name.to_str()) == Some("src") && matches!(stem, "lib" | "main") {
        return Ok(());
    }
    let (owner_dir, module) = if stem == "mod" {
        let module = dir.file_name().and_then(|name| name.to_str()).ok_or("no folder name")?;
        (dir.parent().ok_or("no parent folder")?, module)
    } else {
        (dir, stem)
    };
    let mut parents = Vec::new();
    if owner_dir.file_name().and_then(|name| name.to_str()) == Some("src") {
        parents.push(owner_dir.join("lib.rs"));
        parents.push(owner_dir.join("main.rs"));
    }
    let folder = owner_dir.file_name().and_then(|name| name.to_str()).ok_or("no owner folder")?;
    if let Some(above) = owner_dir.parent() {
        parents.push(above.join(format!("{folder}.rs")));
    }
    parents.push(owner_dir.join("mod.rs"));
    // A `#[path]` module may sit beside its parent file.
    for entry in fs::read_dir(root.join(owner_dir)).map_err(|error| format!("{}: {error}", owner_dir.display()))? {
        let entry = entry.map_err(|error| error.to_string())?;
        let sibling = entry.file_name().into_string().unwrap_or_default();
        if sibling.ends_with(".rs") && sibling != name {
            parents.push(owner_dir.join(sibling));
        }
    }
    for parent in parents {
        let Ok(text) = fs::read_to_string(root.join(&parent)) else { continue };
        let declared = [format!("mod {module};"), format!("mod {module} {{")].iter().any(|decl| text.contains(decl));
        let by_path = text.contains(&format!("/{name}\"]")) || text.contains(&format!("\"{name}\"]"));
        if declared || by_path {
            let parent = parent.to_str().ok_or("a path that is not text")?.to_owned();
            return reachable_src(root, &parent);
        }
    }
    Err(format!("{file} is not declared as a module by any parent"))
}

/// Whether the integration test file `file` (`crates/<crate>/tests/...`) is built.
fn reachable_test(root: &Path, file: &str) -> Result<(), String> {
    let (krate, rel) = file.split_once("/tests/").ok_or("not an integration test")?;
    let manifest = fs::read_to_string(root.join(krate).join("Cargo.toml")).map_err(|error| error.to_string())?;
    if manifest.contains(&format!("path = \"tests/{rel}\"")) {
        return Ok(());
    }
    if let Ok(it) = fs::read_to_string(root.join(krate).join("tests/it.rs"))
        && it.contains(&format!("#[path = \"{rel}\"]"))
    {
        return Ok(());
    }
    if !manifest.contains("autotests = false") && !rel.contains('/') {
        return Ok(());
    }
    Err(format!("{file} is neither in tests/it.rs nor a [[test]] of {krate}"))
}

/// Behaviour: every named test exists as a `#[test]` fn in a file its crate compiles, and a test that is ignored or
/// skips without the official build is named with a gate. Why: a row naming a renamed, unlisted or silently skipped
/// test would count evidence that never runs.
#[test]
fn every_named_test_exists_and_runs() {
    let root = repo();
    let mut problems = Vec::new();
    for (part, row) in all_rows() {
        for test in row.tests {
            let Some((file, name)) = test.split_once("::") else {
                problems.push(format!("{part}: {test} is not <file>::<fn>"));
                continue;
            };
            if !file.starts_with("crates/") || !file.ends_with(".rs") {
                problems.push(format!("{part}: {file} is not a crates/<path>.rs file"));
                continue;
            }
            let Ok(text) = fs::read_to_string(root.join(file)) else {
                problems.push(format!("{part}: {file} does not exist"));
                continue;
            };
            let Some((attributes, body)) = find_test(&text, name) else {
                problems.push(format!("{part}: {file} has no fn {name}"));
                continue;
            };
            if !attributes.iter().any(|attribute| *attribute == "#[test]") {
                problems.push(format!("{part}: {file}::{name} is not a #[test]"));
            }
            let gated = attributes.iter().any(|attribute| attribute.starts_with("#[ignore"))
                || body.contains("dist() else { return")
                || body.contains("child::skip(");
            if gated && row.gate == Gate::Default {
                problems.push(format!("{part}: {file}::{name} is gated but its row ({}) says Default", row.op));
            }
            let reach = if file.contains("/tests/") {
                reachable_test(&root, file)
            } else if file.contains("/src/") {
                reachable_src(&root, file)
            } else {
                Err(format!("{file} is neither in src/ nor in tests/"))
            };
            if let Err(why) = reach {
                problems.push(format!("{part}: {why}"));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Behaviour: no evidence names a support-matrix, declaration or byte-encoding test, nor the no-city query defaults.
/// Why: those show that an operation is declared or encoded, not that the game does anything with it.
#[test]
fn evidence_is_not_a_declaration_check() {
    let banned: Vec<String> = all_rows()
        .flat_map(|(part, row)| row.tests.iter().map(move |test| (part, row.op, *test)))
        .filter(|(_, _, test)| {
            NOT_EVIDENCE.iter().any(|not| *test == *not || test.split_once("::").is_some_and(|(file, _)| file == *not))
        })
        .map(|(part, op, test)| format!("{part}: {op} names {test}"))
        .collect();
    assert!(banned.is_empty(), "{}", banned.join("\n"));
}

/// Behaviour: the known gaps only shrink: never more than the pinned count (lower the pin when gaps close). Why: a gap
/// closes when a packet lands its evidence; a new operation must land with its evidence, not as one more gap.
/// Done-when item 4 holds when the list is empty.
#[test]
fn known_gaps_only_shrink() {
    let count = all_gaps().count();
    assert!(count <= KNOWN_GAPS_PINNED, "{count} known gaps, more than the pinned {KNOWN_GAPS_PINNED}");
}
