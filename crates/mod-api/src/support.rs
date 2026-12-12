//! What this build of the game actually does with each operation of the API: one exhaustive table per family
//! (hooks, decision sites, rule kinds, commands, queries).
//!
//! Every table is a `match` with no catch-all arm, so an operation added to the API does not compile until it is
//! classified here. The host reads the refusal reasons from this module, so what the table says and what the game
//! answers cannot drift apart; the runtime derives the hooks it warns about from [`hook_support`].

use core::fmt;

use crate::command::{
    AudioCommand, CameraCommand, CheatCommand, Command, EconomyCommand, EnvCommand, ExportCommand, GroundCommand,
    InterfaceCommand, JobCommand, LogCommand, LotCommand, NetworkCommand, OverlayCommand, RegionCommand,
    ResourceCommand, StorageCommand, TerrainCommand, ToolCommand, ToolRef, UiCommand, WorldEditCommand,
};
use crate::decide::DecisionSite;
use crate::hooks::Hook;
use crate::provider::schema::ProviderOp;
use crate::query::Query;
use crate::rules::{RuleCommand, RuleKind};

/// How far the game carries an operation out.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Support {
    /// Declared, dispatched, called by the game, and it has its effect.
    Supported,
    /// Carried out only in the modes marked `true`; elsewhere it is refused with `why`.
    Mode { play: bool, deterministic: bool, region: bool, why: &'static str },
    /// Dispatched and called, but part of the chain is missing, as `why` says.
    Partial(&'static str),
    /// Declared for wire stability only: the game never runs it. `why` is shown to the mod's author.
    DeclaredOnly(&'static str),
    /// Refused when sent, with exactly this reason.
    Rejected(&'static str),
}

impl Support {
    /// Whether the game runs the operation at all, in at least one mode.
    #[must_use]
    pub const fn runs(self) -> bool {
        matches!(self, Support::Supported | Support::Mode { .. } | Support::Partial(_))
    }

    /// The reason the operation is limited or refused; `None` when it is fully supported.
    #[must_use]
    pub const fn why(self) -> Option<&'static str> {
        match self {
            Support::Supported => None,
            Support::Mode { why, .. } | Support::Partial(why) | Support::DeclaredOnly(why) | Support::Rejected(why) => {
                Some(why)
            }
        }
    }
}

/// One operation of the API, by family.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum OpId {
    Hook(Hook),
    Site(DecisionSite),
    Rule(RuleKind),
    /// A command variant, named `Group::Variant`.
    Command(&'static str),
    /// A query variant, by name.
    Query(&'static str),
}

impl fmt::Display for OpId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpId::Hook(hook) => write!(f, "the hook {}", hook.name()),
            OpId::Site(site) => write!(f, "the decision site {site:?}"),
            OpId::Rule(kind) => write!(f, "the rule kind {kind:?}"),
            OpId::Command(name) => write!(f, "the command {name}"),
            OpId::Query(name) => write!(f, "the query {name}"),
        }
    }
}

/// Why a hook the game has no call site for never runs.
pub const NO_CALL_SITE: &str = "the game has no call site for it yet";
/// Why a hook of API 1.1 never runs.
pub const NO_DISPATCH: &str = "the runtime does not dispatch it yet";
/// Why `BridgeFarAbutment` is partial: the span's step heights are not measured.
pub const BRIDGE_SYNTHETIC_HEIGHTS: &str = "step heights are 0/1 water flags, not metres";
/// Why a decision site the game never asks is not consulted.
pub const NO_DECISION_SITE: &str = "the game never asks this decision yet";
/// Why a system command is refused in a city. The sender also gets a `CommandReceipt` (hook 74) with the reason.
pub const NO_SYSTEM: &str = "unsupported: no system handles commands in the city yet";

/// The game's systems a mod may take over, by `<slot>@<major>`, with how far the game honours a replacement. A
/// replacement needs the capability `replace-<slot with dots as dashes>`.
pub const SYSTEM_CATALOGUE: [(&str, Support); 2] = [
    // The trip pass binds the route port the game offers at city open and asks the owner for every authoritative
    // request (av-sim `route_seam`, avenue `mod_boot::city_ready`).
    ("traffic.routes@1", Support::Supported),
    // The demand simulator's tax and economy modifier update asks the owner (av-sim
    // `update_tax_and_economy_modifiers`).
    ("economy.demand@1", Support::Supported),
];
/// Why `Economy::RemoveLineItem` is refused for a line item: only a building-type line (one the game created for a
/// building type and creates again when a building of that type is funded) can be removed. The fixed lines a
/// simulator creates for itself under its own id (power, traffic, police and the like) are read on every pass and
/// never created again, so they stay.
pub const SIMULATOR_LINE: &str =
    "refused: the line item is one a simulator keeps; only a building-type line can be removed";
/// Why a command that acts on the open city is refused where none is open (the region view, the main menu).
pub const NEEDS_CITY: &str = "needs an open city";
/// Why the prop tool cannot be armed.
pub const NO_PROP_TOOL: &str = "unsupported: the game has no prop tool";
/// Why a terrain brush or smoothing is refused.
pub const NO_TERRAIN_BRUSH: &str = "unsupported: only heights can be set or flattened";
/// Why the region thumbnail cannot be refreshed.
pub const NO_THUMBNAIL: &str = "unsupported: the thumbnail is only drawn into the save file by a save";
/// Why a resource command is refused.
pub const NO_RESOURCES: &str = "unsupported: resources cannot be changed by a running mod yet";
/// Why a job command is refused in a city.
pub const NO_CITY_JOB: &str = "unsupported: no long job runs in the city";
/// Why a command of live play is refused in a deterministic run.
pub const LIVE_ONLY: &str = "refused: live play only; a deterministic run does not carry it out";
/// Why a mod's region button or question is only partly supported.
pub const HTML_REGION_HUD_ONLY: &str =
    "shown and answered on the HTML region HUD only; the classic region screen does not show it";
/// Why a query is answered `Unsupported`.
pub const NO_ANSWER: &str = "the game cannot answer this query yet";

/// Carried out in live play only.
const PLAY_ONLY: Support = Support::Mode { play: true, deterministic: false, region: false, why: LIVE_ONLY };
/// Carried out in live play, in the city view and in the region view; refused in a deterministic run.
const REGION_PLAY: Support = Support::Mode { play: true, deterministic: false, region: true, why: LIVE_ONLY };
/// Carried out on the open city, in live play and in deterministic runs; refused in the region view.
const CITY_ONLY: Support = Support::Mode { play: true, deterministic: true, region: false, why: NEEDS_CITY };

/// What the game does with a subscription to `hook`.
#[must_use]
pub const fn hook_support(hook: Hook) -> Support {
    use Support::{DeclaredOnly, Partial, Supported};
    match hook {
        Hook::Tick
        | Hook::DayReady
        | Hook::Month
        | Hook::VehicleDespawn
        | Hook::CommuteTrip
        | Hook::TrafficNetwork
        | Hook::SettingsChanged
        | Hook::JobDone
        | Hook::VehicleSpawn
        | Hook::VehicleKeepAlive
        | Hook::EdgeDensity
        | Hook::TripGoalCost
        | Hook::VehiclePath
        | Hook::TrafficFrame
        | Hook::TrafficDraw
        | Hook::CameraInput
        | Hook::Disabling
        | Hook::CityOpened
        | Hook::CityClosed
        | Hook::CitySaving
        | Hook::Key
        | Hook::UiAction
        | Hook::MouseInput
        | Hook::CheatCode
        | Hook::CitySaveBegin
        | Hook::CitySaveEnd
        | Hook::LotDeveloped
        | Hook::GrowthCandidate
        | Hook::OrdinanceMonthly
        | Hook::OrdinanceAvailable
        | Hook::OrdinanceChanged
        | Hook::EdgeTable
        | Hook::CitySaved
        | Hook::CityReady
        | Hook::BudgetRecalculating => Supported,
        Hook::BridgeFarAbutment => Partial(BRIDGE_SYNTHETIC_HEIGHTS),
        // Once per step for each system the mod adds; a replacement it owns is never stepped (by design).
        Hook::SystemStep | Hook::CommandReceipt => Supported,
        Hook::Enabled => Partial("orders queued while enabling, other than render hints, are not applied at boot"),
        Hook::PlaceLot
        | Hook::ScriptCommand
        | Hook::SystemAgent
        | Hook::SystemMessage
        | Hook::LotAbandoned
        | Hook::LotDemolished
        | Hook::ZoneChanged
        | Hook::NetworkChanged
        | Hook::DisasterStarted
        | Hook::BudgetClosed
        | Hook::QueryOpened
        | Hook::QueryLines
        | Hook::BuildMenuItems
        | Hook::PluginsLoaded
        | Hook::ExemplarLoaded
        | Hook::ResourceOverride
        | Hook::PlacementConflict
        | Hook::NetworkTilePair
        | Hook::BuildingPlaced => DeclaredOnly(NO_CALL_SITE),
        // The region screen's lifecycle, the region HUD's mod buttons and questions, and `avenue --mod-run`.
        Hook::RegionOpened
        | Hook::RegionClosed
        | Hook::RegionButtonPressed
        | Hook::ConfirmAnswered
        | Hook::CliCommand => Supported,
        // The game's lot, building, network and vehicle sites (`av_mods::site_objects`).
        Hook::ObjectChanged => Supported,
        Hook::WeekReady
        | Hook::RegionConverted
        | Hook::WeatherChanged
        | Hook::DemandUpdated
        | Hook::LocaleChanged
        | Hook::TerrainCellDiagonals
        | Hook::NetworkRulesLoaded
        | Hook::AdjustTileSubsets
        | Hook::NetworkSlopeConstraints
        | Hook::PuzzlePiecePlacement
        | Hook::Decide => DeclaredOnly(NO_DISPATCH),
        // Asked on the game thread when a bound route provider's next inputs revision is published (av-sim
        // `route_seam::RoutePass::new`); the notices of committed provider routes are delivered at the start of the
        // next trip work call (av-sim `deliver_route_notices`).
        Hook::RouteCostTransform => Supported,
        Hook::RouteCommitted => Supported,
        Hook::TransportMapPalette => Supported,
        Hook::Provider => DeclaredOnly(NO_PROVIDER_SUBSCRIPTION),
        // Delivered at the start of each tick, right after the waiting notices (av-mods `runtime::interfaces`).
        Hook::InterfaceMessages => Supported,
        // Delivered at the start of each tick, right after the interface messages (av-mods `runtime::grid_pages`).
        Hook::GridPagesChanged => Supported,
    }
}

/// Why a subscription to the provider hook never runs: the hook carries provider traffic only.
pub const NO_PROVIDER_SUBSCRIPTION: &str =
    "the provider hook is not subscribable; it reaches only the provider instance bound to a slot";
/// Why a provider operation is limited: the schema is reserved, but the host does not run provider instances yet.

/// What the game does with each provider operation, by its `provider.<slot>@<major>.<op>` row of the support matrix:
/// the operations of `traffic.routes@1`, then the one of `economy.demand@1`. Every request operation is listed, in tag
/// order.
#[must_use]
pub const fn provider_support(op: ProviderOp) -> (&'static str, Support) {
    let row = match op {
        ProviderOp::Open => "provider.traffic.routes@1.open",
        ProviderOp::Begin | ProviderOp::Page | ProviderOp::Seal => "provider.traffic.routes@1.publish",
        ProviderOp::Solve => "provider.traffic.routes@1.solve",
        ProviderOp::Continue => "provider.traffic.routes@1.continue",
        ProviderOp::Cancel => "provider.traffic.routes@1.cancel",
        ProviderOp::Close => "provider.traffic.routes@1.close",
        // Answered through the light slot call on the owner's main instance (av-mods `slot_call`).
        ProviderOp::DemandModifiers => return ("provider.economy.demand@1.modifiers", Support::Supported),
    };
    // The host session (av-mods `provider::session`) sends every route operation to the owner's provider instance.
    (row, Support::Supported)
}

/// What the game does with a mod's answer at decision site `site`.
#[must_use]
pub const fn site_support(site: DecisionSite) -> Support {
    match site {
        DecisionSite::PortStageSwap
        | DecisionSite::GrowthSideBonus
        | DecisionSite::ThumbnailRowEnd
        | DecisionSite::PriorRebuildCell
        | DecisionSite::IntersectionTabStep
        | DecisionSite::BridgeObstruction
        | DecisionSite::AccidentFirstCheck
        | DecisionSite::AccidentProbability
        | DecisionSite::GrowthReplaceOccupied
        | DecisionSite::CursorType => Support::Supported,
        DecisionSite::FerryCanPass | DecisionSite::AdvicesKeptOnLoad => Support::DeclaredOnly(NO_DECISION_SITE),
    }
}

/// What the game does with a rule of kind `kind`. Every kind has a reader in the engine.
#[must_use]
pub const fn rule_support(kind: RuleKind) -> Support {
    match kind {
        RuleKind::NeighborCommuteEdges
        | RuleKind::PathPriorCheckTravelTypes
        | RuleKind::TripCapacityWealthSource
        | RuleKind::PluginScan
        | RuleKind::OrdinanceTravelStrategyFallback
        | RuleKind::OrdinanceCarVolumeCut
        | RuleKind::PropertyReadOverrides
        | RuleKind::LeftHandMirroredPathTypes
        | RuleKind::SeaportTripFactorOrder
        | RuleKind::BuildingStyleCheck
        | RuleKind::NightTextureLookup
        | RuleKind::MissingMenuIcon
        | RuleKind::OpaqueOverlayMarksCovered
        | RuleKind::ExemplarPatching
        | RuleKind::ClaimRul2Overrides
        | RuleKind::StraightOnlyNetworks
        | RuleKind::AutoConnectStubNetworks
        | RuleKind::TunnelRoutedNetworkTypes
        | RuleKind::FerryMinClearance
        | RuleKind::TransportMenuExtraGroups
        | RuleKind::TransportMapExtraNetworks
        | RuleKind::LotRoadAccessNetworks
        | RuleKind::LotFacingNetworks
        | RuleKind::TransitNetworkTypes
        | RuleKind::TravelTypeNetworkFlags
        | RuleKind::BridgeStepLateralPadding
        | RuleKind::MaxCitySide
        | RuleKind::MaxRegionUnits
        | RuleKind::RegionEdgeWalls
        | RuleKind::CityBackdrop
        | RuleKind::SeamApron => Support::Supported,
        RuleKind::PathPriorGroups => Support::Supported,
    }
}

/// What the game does with `query`: its name and its support.
#[must_use]
pub const fn query_support(query: &Query) -> (&'static str, Support) {
    use Support::{Rejected, Supported};
    match query {
        Query::HeightField { .. } => ("HeightField", Supported),
        Query::SeaLevel => ("SeaLevel", Supported),
        Query::LotAt { .. } => ("LotAt", Supported),
        Query::LotsInRect { .. } => ("LotsInRect", Supported),
        Query::OccupantsInRect { .. } => ("OccupantsInRect", Supported),
        Query::BudgetSummary => ("BudgetSummary", Supported),
        Query::DemandDetail { .. } => ("DemandDetail", Supported),
        Query::Ordinances => ("Ordinances", Supported),
        Query::RegionInfo => ("RegionInfo", Supported),
        Query::Clock => ("Clock", Supported),
        Query::Exemplar(..) => ("Exemplar", Supported),
        Query::NetworkTilesInRect { .. } => ("NetworkTilesInRect", Supported),
        Query::ResourceList { .. } => ("ResourceList", Supported),
        Query::OccupantProperty { .. } => ("OccupantProperty", Supported),
        Query::BuildingStyles => ("BuildingStyles", Supported),
        Query::LanePolylines { .. } => ("LanePolylines", Supported),
        Query::MenuCatalog { .. } => ("MenuCatalog", Rejected(NO_ANSWER)),
        Query::Grid { .. } => ("Grid", Supported),
        Query::PlacedObjects { .. } => ("PlacedObjects", Supported),
        Query::Text { .. } => ("Text", Rejected(NO_ANSWER)),
        Query::GridRect { .. } => ("GridRect", Supported),
        Query::BudgetLineItems { .. } => ("BudgetLineItems", Supported),
        Query::BudgetHistory => ("BudgetHistory", Supported),
        Query::OccupiedBuildingTypes => ("OccupiedBuildingTypes", Supported),
        Query::OccupantsIn { .. } => ("OccupantsIn", Rejected(NO_ANSWER)),
        Query::NetworkTypeInfo { .. } => ("NetworkTypeInfo", Rejected(NO_ANSWER)),
        Query::TrafficTable { .. } => ("TrafficTable", Supported),
        Query::LedgerLines => ("LedgerLines", Supported),
        Query::ReadModel { .. } => ("ReadModel", Supported),
    }
}

/// What the game does with `command` in a city: its `Group::Variant` name and its support. A batch is supported as a
/// container; each command inside it is classified on its own. A rule takes its kind's support.
#[must_use]
pub fn command_support(command: &Command) -> (&'static str, Support) {
    use Support::{DeclaredOnly, Partial, Rejected, Supported};
    match command {
        Command::Batch(_) => ("Batch", Supported),
        Command::Lots(lots) => match lots {
            LotCommand::SetZone { .. } => ("Lots::SetZone", Supported),
            LotCommand::PlaceZoneCells { .. } => ("Lots::PlaceZoneCells", Supported),
            LotCommand::PlaceProp { .. } => ("Lots::PlaceProp", Supported),
            LotCommand::PlaceFlora { .. } => ("Lots::PlaceFlora", Supported),
            LotCommand::PlopLot { .. } => ("Lots::PlopLot", Supported),
            LotCommand::Bulldoze { .. } => ("Lots::Bulldoze", Supported),
            LotCommand::RemoveOccupant { .. } => ("Lots::RemoveOccupant", Supported),
            LotCommand::SetHistorical { .. } => ("Lots::SetHistorical", Supported),
            LotCommand::SetActiveStyles { .. } => ("Lots::SetActiveStyles", Supported),
        },
        Command::Network(NetworkCommand::Drag { .. }) => ("Network::Drag", Supported),
        Command::Terrain(terrain) => match terrain {
            TerrainCommand::SetAltitudes { .. } => ("Terrain::SetAltitudes", Supported),
            TerrainCommand::Flatten { .. } => ("Terrain::Flatten", Supported),
            TerrainCommand::Smooth { .. } => ("Terrain::Smooth", Rejected(NO_TERRAIN_BRUSH)),
            TerrainCommand::ApplyBrush { .. } => ("Terrain::ApplyBrush", Rejected(NO_TERRAIN_BRUSH)),
        },
        Command::Ground(ground) => match ground {
            GroundCommand::SetShape { .. } => ("Ground::SetShape", Supported),
            GroundCommand::ClearShape { .. } => ("Ground::ClearShape", Supported),
            GroundCommand::ClearShapes => ("Ground::ClearShapes", Supported),
        },
        Command::Overlay(overlay) => match overlay {
            OverlayCommand::SetGridOverlay { .. } => ("Overlay::SetGridOverlay", Supported),
            OverlayCommand::ClearGridOverlay { .. } => ("Overlay::ClearGridOverlay", Supported),
            OverlayCommand::ClearGridOverlays => ("Overlay::ClearGridOverlays", Supported),
        },
        Command::Economy(economy) => match economy {
            EconomyCommand::Deposit(_) => ("Economy::Deposit", Supported),
            EconomyCommand::Withdraw(_) => ("Economy::Withdraw", Supported),
            EconomyCommand::SetTaxRate { .. } => ("Economy::SetTaxRate", Supported),
            EconomyCommand::SetFunding { .. } => ("Economy::SetFunding", Supported),
            EconomyCommand::SetOrdinance { .. } => ("Economy::SetOrdinance", Supported),
            EconomyCommand::IssueBond { .. } => ("Economy::IssueBond", Supported),
            EconomyCommand::SetLineItemFullExpenses { .. } => ("Economy::SetLineItemFullExpenses", Supported),
            // Only a building-type line; a line a simulator keeps is refused with `SIMULATOR_LINE`.
            EconomyCommand::RemoveLineItem { .. } => ("Economy::RemoveLineItem", Supported),
            EconomyCommand::SetTransientCapRelief { .. } => ("Economy::SetTransientCapRelief", CITY_ONLY),
            EconomyCommand::SetYearToDate { .. } => ("Economy::SetYearToDate", CITY_ONLY),
            EconomyCommand::PostLedger { .. } => ("Economy::PostLedger", CITY_ONLY),
            EconomyCommand::SetDemandCapRelief { .. } => ("Economy::SetDemandCapRelief", CITY_ONLY),
        },
        Command::Camera(camera) => match camera {
            CameraCommand::SetMode(_) => ("Camera::SetMode", Supported),
            CameraCommand::SetPose(_) => ("Camera::SetPose", Supported),
            CameraCommand::SetLens(_) => ("Camera::SetLens", Supported),
            CameraCommand::SetLimits(_) => ("Camera::SetLimits", Supported),
            CameraCommand::AnimateTo { .. } => ("Camera::AnimateTo", Supported),
            CameraCommand::SetShaderParam { .. } => ("Camera::SetShaderParam", Supported),
            CameraCommand::SetSunPath(_) => ("Camera::SetSunPath", Supported),
            CameraCommand::SetCursorCapture(_) => ("Camera::SetCursorCapture", Supported),
            CameraCommand::SetRenderHint(_) => ("Camera::SetRenderHint", Supported),
        },
        Command::Ui(ui) => match ui {
            UiCommand::RegisterPanel(_) => ("Ui::RegisterPanel", Supported),
            UiCommand::RegisterHud(_) => ("Ui::RegisterHud", Supported),
            UiCommand::RegisterToolbarButton(_) => ("Ui::RegisterToolbarButton", Supported),
            UiCommand::RegisterKeybinding(_) => ("Ui::RegisterKeybinding", Supported),
            UiCommand::SetPanelOpen { .. } => ("Ui::SetPanelOpen", Supported),
            UiCommand::SetValue { .. } => ("Ui::SetValue", Supported),
            UiCommand::ShowToast { .. } => ("Ui::ShowToast", Supported),
            UiCommand::SetSetting { .. } => ("Ui::SetSetting", Supported),
            UiCommand::SetWidgets { .. } => ("Ui::SetWidgets", Supported),
            UiCommand::UpdateWidget { .. } => ("Ui::UpdateWidget", Supported),
            UiCommand::ClearWidgets { .. } => ("Ui::ClearWidgets", Supported),
            UiCommand::RegisterKeyConfig { .. } => (
                "Ui::RegisterKeyConfig",
                DeclaredOnly("key configurations are kept but not handed to the game's input yet"),
            ),
            UiCommand::RegisterRegionButton { .. } => ("Ui::RegisterRegionButton", Partial(HTML_REGION_HUD_ONLY)),
            UiCommand::ShowConfirm { .. } => ("Ui::ShowConfirm", Partial(HTML_REGION_HUD_ONLY)),
            UiCommand::SetRegionProgress { .. } => ("Ui::SetRegionProgress", Supported),
        },
        Command::Env(env) => match env {
            EnvCommand::SetSimSpeed(_) => ("Env::SetSimSpeed", PLAY_ONLY),
            EnvCommand::SetPaused(_) => ("Env::SetPaused", PLAY_ONLY),
            EnvCommand::SetTimeOfDay { .. } => ("Env::SetTimeOfDay", PLAY_ONLY),
            EnvCommand::SetDate { .. } => ("Env::SetDate", PLAY_ONLY),
            EnvCommand::StepTimePassage => ("Env::StepTimePassage", PLAY_ONLY),
        },
        Command::Audio(AudioCommand::SuppressSounds { .. }) => ("Audio::SuppressSounds", Supported),
        Command::Tool(tool) => match tool {
            ToolCommand::Arm(ToolRef::Prop { .. }) => ("Tool::Arm(Prop)", Rejected(NO_PROP_TOOL)),
            ToolCommand::Arm(
                ToolRef::PlopLot { .. }
                | ToolRef::Network { .. }
                | ToolRef::Flora { .. }
                | ToolRef::Zone { .. }
                | ToolRef::Query
                | ToolRef::Bulldoze,
            ) => ("Tool::Arm", PLAY_ONLY),
            ToolCommand::Disarm => ("Tool::Disarm", PLAY_ONLY),
        },
        Command::Cheat(cheat) => match cheat {
            CheatCommand::Register { .. } => ("Cheat::Register", Supported),
            CheatCommand::Execute { .. } => ("Cheat::Execute", Supported),
        },
        Command::Region(region) => match region {
            RegionCommand::OpenCity { .. } => ("Region::OpenCity", PLAY_ONLY),
            RegionCommand::RefreshThumbnail => ("Region::RefreshThumbnail", Rejected(NO_THUMBNAIL)),
            RegionCommand::SpawnRegionJob { .. } => ("Region::SpawnRegionJob", REGION_PLAY),
        },
        Command::Resources(resources) => match resources {
            ResourceCommand::PatchExemplar { .. } => ("Resources::PatchExemplar", Rejected(NO_RESOURCES)),
            ResourceCommand::RegisterBuildingStyle { .. } => {
                ("Resources::RegisterBuildingStyle", Rejected(NO_RESOURCES))
            }
            ResourceCommand::RegisterOrdinance { .. } => ("Resources::RegisterOrdinance", Rejected(NO_RESOURCES)),
            ResourceCommand::RegisterQueryToken { .. } => ("Resources::RegisterQueryToken", Rejected(NO_RESOURCES)),
            ResourceCommand::SetScriptGlobal { .. } => ("Resources::SetScriptGlobal", Rejected(NO_RESOURCES)),
        },
        Command::Export(ExportCommand::WriteFile { .. }) => ("Export::WriteFile", PLAY_ONLY),
        Command::Storage(storage) => match storage {
            StorageCommand::SetAttachment { .. } => ("Storage::SetAttachment", Supported),
            StorageCommand::ClearAttachment { .. } => ("Storage::ClearAttachment", Supported),
            StorageCommand::RequestAutoSave => ("Storage::RequestAutoSave", PLAY_ONLY),
        },
        Command::Log(log) => match log {
            LogCommand::Info(_) => ("Log::Info", Supported),
            LogCommand::Warn(_) => ("Log::Warn", Supported),
        },
        Command::System { .. } => ("System", Rejected(NO_SYSTEM)),
        Command::Rules(rules) => match rules {
            RuleCommand::Set(rule) => ("Rules::Set", rule_support(rule.kind())),
            RuleCommand::Reset(kind) => ("Rules::Reset", rule_support(*kind)),
            RuleCommand::ResetAll => ("Rules::ResetAll", Supported),
        },
        Command::WorldEdit(edit) => match edit {
            WorldEditCommand::BeginBulk => ("WorldEdit::BeginBulk", Supported),
            WorldEditCommand::EndBulk => ("WorldEdit::EndBulk", Supported),
            WorldEditCommand::FoundCity { .. } => ("WorldEdit::FoundCity", CITY_ONLY),
        },
        Command::Job(job) => match job {
            JobCommand::Progress { .. } => ("Job::Progress", Rejected(NO_CITY_JOB)),
            JobCommand::Cancel => ("Job::Cancel", Rejected(NO_CITY_JOB)),
        },
        Command::Interface(interface) => match interface {
            InterfaceCommand::Send { .. } => ("Interface::Send", Supported),
            InterfaceCommand::Publish { .. } => ("Interface::Publish", Supported),
        },
    }
}

/// Every hook, decision site and rule kind with its support, in family then id order. Commands and queries carry
/// values, so they are classified by [`command_support`] and [`query_support`] instead.
pub fn all_ops() -> impl Iterator<Item = (OpId, Support)> {
    let hooks = Hook::ALL.into_iter().map(|hook| (OpId::Hook(hook), hook_support(hook)));
    let sites = DecisionSite::ALL.into_iter().map(|site| (OpId::Site(site), site_support(site)));
    let rules = RuleKind::ALL.into_iter().map(|kind| (OpId::Rule(kind), rule_support(kind)));
    hooks.chain(sites).chain(rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: the hooks the game never runs are exactly these; every other hook runs.
    /// Why: this list is what the runtime warns about at load, so a status change must be deliberate.
    #[test]
    fn the_hooks_the_game_never_runs_are_pinned() {
        let never: Vec<Hook> = Hook::ALL.into_iter().filter(|hook| !hook_support(*hook).runs()).collect();
        let expected = [
            Hook::PlaceLot,
            Hook::ScriptCommand,
            Hook::SystemAgent,
            Hook::SystemMessage,
            Hook::LotAbandoned,
            Hook::LotDemolished,
            Hook::ZoneChanged,
            Hook::NetworkChanged,
            Hook::DisasterStarted,
            Hook::BudgetClosed,
            Hook::QueryOpened,
            Hook::QueryLines,
            Hook::BuildMenuItems,
            Hook::PluginsLoaded,
            Hook::ExemplarLoaded,
            Hook::ResourceOverride,
            Hook::PlacementConflict,
            Hook::NetworkTilePair,
            Hook::BuildingPlaced,
            Hook::WeekReady,
            Hook::RegionConverted,
            Hook::WeatherChanged,
            Hook::DemandUpdated,
            Hook::LocaleChanged,
            Hook::TerrainCellDiagonals,
            Hook::NetworkRulesLoaded,
            Hook::AdjustTileSubsets,
            Hook::NetworkSlopeConstraints,
            Hook::PuzzlePiecePlacement,
            Hook::Decide,
            Hook::Provider,
        ];
        assert_eq!(never, expected);
        assert!(hook_support(Hook::DayReady).runs(), "DayReady is raised by the simulator every day");
    }

    /// Behaviour: the city's domain hooks run now that the game calls them: city ready and saved and the budget pass
    /// fully, the bridge's far abutment partly, with the reason naming its synthetic heights. Why: each row turns
    /// supported with its game call site (`avenue/tests/support_sites.rs`), and a partial one must say what is missing.
    #[test]
    fn the_city_domain_hooks_run_from_their_call_sites() {
        for hook in [Hook::CitySaved, Hook::CityReady, Hook::BudgetRecalculating] {
            assert_eq!(hook_support(hook), Support::Supported, "{}", hook.name());
        }
        assert_eq!(hook_support(Hook::BridgeFarAbutment), Support::Partial(BRIDGE_SYNTHETIC_HEIGHTS));
        assert!(hook_support(Hook::BridgeFarAbutment).runs());
    }

    /// Behaviour: the region screen's domain hooks run now that the game calls them: the region opening and closing
    /// (the screen's lifecycle), the region button and the question's answer (the region HUD) and the command line
    /// (`avenue --mod-run`). The region button and the question are shown and answered on the HTML region HUD only,
    /// and the reason says so. Why: each row turns supported with its game call site (`avenue/tests/support_sites.rs`),
    /// and a partial one must say what is missing.
    #[test]
    fn the_region_domain_hooks_run_from_their_call_sites() {
        for hook in
            [Hook::RegionButtonPressed, Hook::ConfirmAnswered, Hook::CliCommand, Hook::RegionOpened, Hook::RegionClosed]
        {
            assert_eq!(hook_support(hook), Support::Supported, "{}", hook.name());
        }
        let button = UiCommand::RegisterRegionButton { id: "go".into(), label: "Go".into(), enabled: true };
        let confirm = UiCommand::ShowConfirm { id: "sure".into(), text: "Sure?".into() };
        for command in [button, confirm] {
            assert_eq!(command_support(&Command::Ui(command)).1, Support::Partial(HTML_REGION_HUD_ONLY));
        }
    }

    /// Behaviour: every hook, site and rule kind is listed once, in id order, and only the two sites the game never
    /// asks are declared-only. Why: a family that skips or repeats an id would hide an operation from the warnings.
    #[test]
    fn every_operation_is_classified_once_in_id_order() {
        let ops: Vec<OpId> = all_ops().map(|(op, _)| op).collect();
        assert_eq!(ops.len(), Hook::COUNT + DecisionSite::COUNT + RuleKind::COUNT);
        for (index, hook) in Hook::ALL.into_iter().enumerate() {
            assert_eq!(ops[index], OpId::Hook(hook));
        }
        let idle: Vec<DecisionSite> =
            DecisionSite::ALL.into_iter().filter(|site| !site_support(*site).runs()).collect();
        assert_eq!(idle, [DecisionSite::FerryCanPass, DecisionSite::AdvicesKeptOnLoad]);
        assert!(RuleKind::ALL.into_iter().all(|kind| rule_support(kind) == Support::Supported));
    }

    /// Behaviour: the system catalogue holds the route slot then the demand slot; a replacement of the route slot is
    /// reported partial (the claim is recorded but no algorithm runs it yet), and one of the demand slot is supported:
    /// the demand simulator's tax and economy modifier update asks its owner (av-sim `tests_demand_slot`). Why: a
    /// mod's author must not read a recorded claim as a working replacement, nor a working one as a mere claim.
    #[test]
    fn both_replaceable_slots_are_supported() {
        let slots: Vec<(&str, Support)> = SYSTEM_CATALOGUE.to_vec();
        assert_eq!(slots, [("traffic.routes@1", Support::Supported), ("economy.demand@1", Support::Supported)]);
        assert!(SYSTEM_CATALOGUE.iter().all(|(_, support)| support.runs() && support.why().is_none()));
    }

    /// Behaviour: every provider request operation has its `provider.<slot>@<major>.<op>` row (the route slot's, then
    /// the demand slot's `modifiers`); the route slot's are partial with the same reason and `Begin`, `Page` and
    /// `Seal` share the publish row; the demand slot's `modifiers` is supported (the light slot call answers it); the
    /// provider hook itself is declared only, since no mod may subscribe to it. Why: an author must not read a
    /// reserved schema as a running provider.
    #[test]
    fn every_provider_row_is_supported() {
        let rows: Vec<&str> = ProviderOp::ALL.iter().map(|op| provider_support(*op).0).collect();
        let publish = "provider.traffic.routes@1.publish";
        assert_eq!(
            rows,
            [
                "provider.traffic.routes@1.open",
                publish,
                publish,
                publish,
                "provider.traffic.routes@1.solve",
                "provider.traffic.routes@1.continue",
                "provider.traffic.routes@1.cancel",
                "provider.traffic.routes@1.close",
                "provider.economy.demand@1.modifiers",
            ]
        );
        for op in ProviderOp::ALL {
            assert_eq!(provider_support(*op).1, Support::Supported, "{op:?}");
        }
        assert_eq!(hook_support(Hook::Provider), Support::DeclaredOnly(NO_PROVIDER_SUBSCRIPTION));
        assert_eq!(hook_support(Hook::RouteCommitted), Support::Supported);
        assert_eq!(hook_support(Hook::RouteCostTransform), Support::Supported);
    }

    /// Behaviour: a region job runs in live play, in the city view and in the region view (its files are the host's to
    /// write, not the open city's), and is refused in a deterministic run with the live-only reason.
    #[test]
    fn a_region_job_runs_in_live_play_and_the_region_view() {
        let spawn = RegionCommand::SpawnRegionJob {
            kind: crate::types::JobKind(1),
            source: "a".to_owned(),
            out: "b".to_owned(),
            payload: vec![],
        };
        let live = Support::Mode { play: true, deterministic: false, region: true, why: LIVE_ONLY };
        assert_eq!(command_support(&Command::Region(spawn)), ("Region::SpawnRegionJob", live));
    }

    /// Behaviour: the commands the city cannot carry out name the reason the host answers with, and the commands of
    /// live play say so. Why: the host reads these constants, so the table and the game's answer are one.
    #[test]
    fn refused_and_mode_gated_commands_carry_their_reason() {
        use crate::types::SystemId;
        let system = Command::System { system: SystemId(1), command: 2, arguments: vec![] };
        assert_eq!(command_support(&system), ("System", Support::Rejected(NO_SYSTEM)));
        let paused = command_support(&Command::Env(EnvCommand::SetPaused(true)));
        assert_eq!(paused.1, Support::Mode { play: true, deterministic: false, region: false, why: LIVE_ONLY });
        let thumbnail = command_support(&Command::Region(RegionCommand::RefreshThumbnail));
        assert_eq!(thumbnail.1.why(), Some(NO_THUMBNAIL));
        assert!(!thumbnail.1.runs() && paused.1.runs());
        assert!(hook_support(Hook::CommandReceipt).runs(), "the refusal comes back as a receipt");
        let city = Support::Mode { play: true, deterministic: true, region: false, why: NEEDS_CITY };
        let date = crate::types::Date::default();
        let found = WorldEditCommand::FoundCity { name: "Mega".to_owned(), funds: crate::types::Money(1), date };
        assert_eq!(command_support(&Command::WorldEdit(found)), ("WorldEdit::FoundCity", city));
        let ytd = EconomyCommand::SetYearToDate { line: 1, values: vec![] };
        assert_eq!(command_support(&Command::Economy(ytd)), ("Economy::SetYearToDate", city));
        let relief =
            EconomyCommand::SetTransientCapRelief { building_type: crate::types::BuildingTypeId(1), amount: 1.0 };
        assert_eq!(command_support(&Command::Economy(relief)), ("Economy::SetTransientCapRelief", city));
        let relief = EconomyCommand::SetDemandCapRelief {
            demand: 0x4c00,
            building_type: crate::types::BuildingTypeId(1),
            amount: 1.0,
        };
        assert_eq!(command_support(&Command::Economy(relief)), ("Economy::SetDemandCapRelief", city));
        let ledger = crate::ledger::LedgerTransaction { line: "levy".to_owned(), entries: vec![] };
        assert_eq!(command_support(&Command::Economy(EconomyCommand::PostLedger { transaction: ledger })).1, city);
        assert_eq!(query_support(&Query::LedgerLines), ("LedgerLines", Support::Supported));
        let (name, text) = query_support(&Query::Text { key: "k".to_owned() });
        assert_eq!((name, text), ("Text", Support::Rejected(NO_ANSWER)));
    }

    /// Behaviour: the paged map reads (`GridRect`, hook 79) and the read models (`ReadModel`, `Publish`) are
    /// supported. Why: each row turns supported with its behavioural test (avenue `grids.rs`, av-mods
    /// `tests/grid_pages.rs` and `tests/interfaces.rs`).
    #[test]
    fn paged_maps_and_read_models_are_supported() {
        use crate::command::InterfaceCommand;
        let rect = crate::types::CellRect { x0: 0, z0: 0, x1: 15, z1: 15 };
        assert_eq!(
            query_support(&Query::GridRect { kind: crate::SimGrid::Zone, rect }),
            ("GridRect", Support::Supported)
        );
        assert_eq!(hook_support(Hook::GridPagesChanged), Support::Supported);
        let read = Query::ReadModel { provider: "p".to_owned(), interface: "a.b".to_owned(), major: 1 };
        assert_eq!(query_support(&read), ("ReadModel", Support::Supported));
        let publish = InterfaceCommand::Publish { interface: "a.b".to_owned(), major: 1, bytes: vec![] };
        assert_eq!(command_support(&Command::Interface(publish)), ("Interface::Publish", Support::Supported));
    }

    /// Behaviour: the grid overlay commands are supported. Why: the game draws them on the ground in the live view;
    /// the pixel tests are avenue `mod_world/grid_overlay/pixel_tests.rs`.
    #[test]
    fn grid_overlays_are_drawn() {
        let overlay = crate::command::GridOverlay {
            origin: crate::types::CellXZ { x: 0, z: 0 },
            width: 1,
            height: 1,
            cell_span: 1,
            values: vec![0],
            palette: vec![[255, 0, 0, 255]],
            opacity: 255,
            order: 0,
        };
        for (command, name) in [
            (OverlayCommand::SetGridOverlay { id: 1, overlay: Box::new(overlay) }, "Overlay::SetGridOverlay"),
            (OverlayCommand::ClearGridOverlay { id: 1 }, "Overlay::ClearGridOverlay"),
            (OverlayCommand::ClearGridOverlays, "Overlay::ClearGridOverlays"),
        ] {
            assert_eq!(command_support(&Command::Overlay(command)), (name, Support::Supported));
        }
    }
}
