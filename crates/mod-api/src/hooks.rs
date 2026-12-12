//! The one trait a mod implements, and the list of its hooks.
//!
//! Hooks run in the mods' load order. A notice is delivered to every subscriber; a cancellable hook stops at the
//! first `Cancel`; a replacement stops at the first `Some`; a collection calls every subscriber; a gather joins every
//! subscriber's list. Every method has a default that means "do what the game does".

use crate::decide::DecisionSite;
use crate::events::{
    BridgeSpanEvent, BudgetRecalculatingEvent, CameraInputEvent, CheatCodeEvent, CitySavedEvent, CliCommandEvent,
    CommuteTripEvent, ConfirmAnsweredEvent, DayEvent, DemandEvent, EdgeDensityEvent, EdgeTableEvent, HeightOp,
    JobDoneEvent, KeyEvent, LocaleEvent, MonthEvent, MouseInputEvent, NetworkRulesEvent, PiecePlacement, PlaceLotEvent,
    PuzzlePieceEvent, RegionButtonEvent, RegionConvertedEvent, ScriptCommandEvent, SlopeCellsEvent, SystemAgentEvent,
    SystemMessageEvent, SystemStepEvent, TerrainChunkEvent, TickEvent, TileEdit, TileSubsetsEvent, TrafficDrawEvent,
    TrafficFrameEvent, TrafficNetworkEvent, TransportMapPaletteEvent, TripGoalCostEvent, UiActionEvent,
    VehicleDespawnEvent, VehiclePathEvent, VehicleReleaseEvent, VehicleSpawnEvent, WeatherEvent, WeekEvent,
};
use crate::events::{
    CommandReceiptEvent, CostDelta, GridPagesChangedEvent, InterfaceMessagesEvent, MapColour, ObjectChangeEvent,
    RouteCommittedEvent, RouteCostTransformEvent,
};
use crate::host::{DrawHost, JobHost, SimHost, SimView};
use crate::query::PropertyEdit;
use crate::registrar::Registrar;
use crate::settings::SettingDef;
use crate::types::{EventAction, Flow, JobKind, Money};
use crate::world_events::{
    BudgetClosedEvent, BuildMenuEvent, BuildingPlacedEvent, ConflictAnswer, DisasterEvent, ExemplarLoadedEvent,
    GrowthCandidateEvent, LotEvent, MenuEdit, NetworkChangedEvent, NetworkTilePairEvent, OrdinanceAvailableEvent,
    OrdinanceChangedEvent, OrdinanceMonthlyEvent, PairAnswer, PlacementConflictEvent, QueryEvent, QueryLine,
    ResourceEvent, ZoneChangedEvent,
};

pub trait Hooks: Send + Sync {
    /// Declares what the mod subscribes to and owns.
    fn register(&self, r: &mut dyn Registrar);

    /// The settings of the mod's page, with their translations, in page order. Asked of an instance that has not
    /// registered and that has no host: the registry reads it from a wasm package it never runs, and an answer that
    /// touches the host is thrown away. It must answer the same every time. When it declares settings, they are
    /// used instead of the `[settings.*]` tables of `mod.toml`.
    fn settings_schema(&self) -> Vec<SettingDef> {
        Vec::new()
    }

    // Sim, notice.
    fn tick(&self, _host: &mut dyn SimHost, _e: &mut TickEvent) {}
    fn day_ready(&self, _host: &mut dyn SimHost, _e: &mut DayEvent) {}
    fn month(&self, _host: &mut dyn SimHost, _e: &mut MonthEvent) {}
    fn vehicle_despawn(&self, _host: &mut dyn SimHost, _e: &mut VehicleDespawnEvent) {}
    fn commute_trip(&self, _host: &mut dyn SimHost, _e: &mut CommuteTripEvent) {}
    fn traffic_network(&self, _host: &mut dyn SimHost, _e: &mut TrafficNetworkEvent) {}
    fn settings_changed(&self, _host: &mut dyn SimHost) {}
    fn job_done(&self, _host: &mut dyn SimHost, _e: &mut JobDoneEvent) {}
    fn system_step(&self, _host: &mut dyn SimHost, _e: &mut SystemStepEvent) {}

    // Sim, cancellable: the first `Cancel` in load order stops the game's own action.
    fn place_lot(&self, _host: &mut dyn SimHost, _e: &mut PlaceLotEvent) -> Flow {
        Flow::Continue
    }
    fn vehicle_spawn(&self, _host: &mut dyn SimHost, _e: &mut VehicleSpawnEvent) -> Flow {
        Flow::Continue
    }
    fn vehicle_keep_alive(&self, _host: &mut dyn SimHost, _e: &mut VehicleReleaseEvent) -> Flow {
        Flow::Continue
    }
    fn script_command(&self, _host: &mut dyn SimHost, _e: &mut ScriptCommandEvent) -> Flow {
        Flow::Continue
    }

    // Sim, replacement: the first `Some` in load order wins.
    fn edge_density(&self, _view: &dyn SimView, _e: &EdgeDensityEvent) -> Option<f32> {
        None
    }
    fn trip_goal_cost(&self, _view: &dyn SimView, _e: &TripGoalCostEvent) -> Option<f32> {
        None
    }
    fn vehicle_path(&self, _view: &dyn SimView, _e: &VehiclePathEvent) -> Option<u32> {
        None
    }
    fn system_agent(&self, _host: &mut dyn SimHost, _e: &SystemAgentEvent) -> Option<AgentAnswer> {
        None
    }
    fn system_message(&self, _host: &mut dyn SimHost, _e: &SystemMessageEvent) -> Option<bool> {
        None
    }

    // Draw, collection: every subscriber is called.
    fn traffic_frame(&self, _host: &mut dyn DrawHost, _e: &TrafficFrameEvent) {}
    fn traffic_draw(&self, _host: &mut dyn DrawHost, _e: &TrafficDrawEvent) {}

    // Frame and input, notice: called once per drawn frame, also while the city is paused.
    fn camera_input(&self, _host: &mut dyn SimHost, _e: &mut CameraInputEvent) {}
    fn ui_action(&self, _host: &mut dyn SimHost, _e: &mut UiActionEvent) {}

    // Input, cancellable: the first `Cancel` consumes the key, so the game does not act on it.
    fn key(&self, _host: &mut dyn SimHost, _e: &mut KeyEvent) -> Flow {
        Flow::Continue
    }
    /// The first `Consume` in load order keeps the game from acting on the mouse event.
    fn mouse_input(&self, _host: &mut dyn SimHost, _e: &mut MouseInputEvent) -> EventAction {
        EventAction::Pass
    }

    // Input, notice: a cheat code this mod registered was typed.
    fn cheat_code(&self, _host: &mut dyn SimHost, _e: &mut CheatCodeEvent) {}

    // Lifecycle, notice. `enabled` follows a live enable or reload; `disabling` comes before a live disable, reload or
    // unload, while the mod can still issue commands; the city hooks follow the game's open, close and save.
    fn enabled(&self, _host: &mut dyn SimHost) {}
    fn disabling(&self, _host: &mut dyn SimHost) {}
    fn city_opened(&self, _host: &mut dyn SimHost) {}
    fn city_closed(&self, _host: &mut dyn SimHost) {}
    fn city_saving(&self, _host: &mut dyn SimHost) {}
    /// The save starts (before the save preview is taken): a camera mod can put the camera where the preview
    /// should be taken from.
    fn city_save_begin(&self, _host: &mut dyn SimHost) {}
    /// The save is done: a camera mod can put its camera back.
    fn city_save_end(&self, _host: &mut dyn SimHost) {}

    // World changes, notice.
    fn lot_developed(&self, _host: &mut dyn SimHost, _e: &mut LotEvent) {}
    fn lot_abandoned(&self, _host: &mut dyn SimHost, _e: &mut LotEvent) {}
    fn lot_demolished(&self, _host: &mut dyn SimHost, _e: &mut LotEvent) {}
    fn building_placed(&self, _host: &mut dyn SimHost, _e: &mut BuildingPlacedEvent) {}
    fn zone_changed(&self, _host: &mut dyn SimHost, _e: &mut ZoneChangedEvent) {}
    fn network_changed(&self, _host: &mut dyn SimHost, _e: &mut NetworkChangedEvent) {}
    fn disaster_started(&self, _host: &mut dyn SimHost, _e: &mut DisasterEvent) {}
    fn budget_closed(&self, _host: &mut dyn SimHost, _e: &mut BudgetClosedEvent) {}
    fn ordinance_changed(&self, _host: &mut dyn SimHost, _e: &mut OrdinanceChangedEvent) {}
    fn query_opened(&self, _host: &mut dyn SimHost, _e: &mut QueryEvent) {}

    // Lifecycle. `plugins_loaded` comes once, after the plugin index is built and before any city opens.
    fn plugins_loaded(&self, _host: &mut dyn SimHost) {}
    fn region_opened(&self, _host: &mut dyn SimHost) {}
    fn region_closed(&self, _host: &mut dyn SimHost) {}

    /// Cancellable: `Cancel` rejects the building the growth simulation picked.
    fn growth_candidate(&self, _host: &mut dyn SimHost, _e: &mut GrowthCandidateEvent) -> Flow {
        Flow::Continue
    }

    // Gather: the answers of all subscribers are joined in load order.
    fn query_lines(&self, _view: &dyn SimView, _e: &QueryEvent) -> Vec<QueryLine> {
        Vec::new()
    }
    fn build_menu_items(&self, _view: &dyn SimView, _e: &BuildMenuEvent) -> Vec<MenuEdit> {
        Vec::new()
    }
    fn exemplar_loaded(&self, _view: &dyn SimView, _e: &ExemplarLoadedEvent) -> Vec<PropertyEdit> {
        Vec::new()
    }

    // Replacement: the first `Some` in load order wins.
    fn resource_override(&self, _view: &dyn SimView, _e: &ResourceEvent) -> Option<Vec<u8>> {
        None
    }
    fn ordinance_monthly(&self, _view: &dyn SimView, _e: &OrdinanceMonthlyEvent) -> Option<Money> {
        None
    }
    fn ordinance_available(&self, _view: &dyn SimView, _e: &OrdinanceAvailableEvent) -> Option<bool> {
        None
    }
    fn placement_conflict(&self, _view: &dyn SimView, _e: &PlacementConflictEvent) -> Option<ConflictAnswer> {
        None
    }
    /// Native mods only: it runs on every network drag preview.
    fn network_tile_pair(&self, _view: &dyn SimView, _e: &NetworkTilePairEvent) -> Option<PairAnswer> {
        None
    }

    // API 1.1, notice.
    fn week_ready(&self, _host: &mut dyn SimHost, _e: &mut WeekEvent) {}
    /// A save finished, written or failed (`ok`). Comes after `city_save_end`.
    fn city_saved(&self, _host: &mut dyn SimHost, _e: &mut CitySavedEvent) {}
    /// The city is open and its simulation state restored: every read now answers for the loaded city. Comes after
    /// `city_opened`, which runs while the mod's records are read and before the simulation is restored.
    fn city_ready(&self, _host: &mut dyn SimHost) {}
    fn region_converted(&self, _host: &mut dyn SimHost, _e: &mut RegionConvertedEvent) {}
    fn weather_changed(&self, _host: &mut dyn SimHost, _e: &mut WeatherEvent) {}
    /// Lent only a view: it runs inside the demand pass, where no command may be queued.
    fn demand_updated(&self, _view: &dyn SimView, _e: &DemandEvent) {}
    /// A panel that shows text from `SimView::text` re-renders it here.
    fn locale_changed(&self, _host: &mut dyn SimHost, _e: &mut LocaleEvent) {}

    // API 1.1, replacement: the first `Some` in load order wins.
    /// The traffic of all sixteen ways through a tile in one call (see [`EdgeTableEvent`]); a mod that answers it
    /// spares the game sixteen `edge_density` calls per tile.
    fn edge_table(&self, _view: &dyn SimView, _e: &EdgeTableEvent) -> Option<[[u16; 4]; 4]> {
        None
    }

    // API 1.1, the extension hooks (62..=72).
    /// The budget is about to be recalculated: monthly, or after a department was edited.
    fn budget_recalculating(&self, _host: &mut dyn SimHost, _e: &mut BudgetRecalculatingEvent) {}
    /// Which way each cell of a terrain chunk is split (see [`TerrainChunkEvent`]); render only, so it never changes
    /// the simulation. The first `Some` wins.
    fn terrain_cell_diagonals(&self, _view: &dyn SimView, _e: &TerrainChunkEvent) -> Option<Vec<u8>> {
        None
    }
    /// The index of the step of a bridge drag the far abutment goes on. The first `Some` wins.
    fn bridge_far_abutment(&self, _view: &dyn SimView, _e: &BridgeSpanEvent) -> Option<u32> {
        None
    }
    /// A chunk of the network rules the game loaded, once per load.
    fn network_rules_loaded(&self, _host: &mut dyn SimHost, _e: &mut NetworkRulesEvent) {}
    /// Edits to the tiles of one drag solve, by candidate index; every subscriber's edits apply in load order.
    fn adjust_tile_subsets(&self, _view: &dyn SimView, _e: &TileSubsetsEvent) -> Vec<TileEdit> {
        Vec::new()
    }
    /// Heights for the cells of one drag solve; every subscriber's apply in load order.
    fn network_slope_constraints(&self, _view: &dyn SimView, _e: &SlopeCellsEvent) -> Vec<HeightOp> {
        Vec::new()
    }
    /// Where a puzzle piece goes instead of under the cursor. The first `Some` wins.
    fn puzzle_piece_placement(&self, _view: &dyn SimView, _e: &PuzzlePieceEvent) -> Option<PiecePlacement> {
        None
    }
    /// The player pressed one of the region buttons the mod registered.
    fn region_button_pressed(&self, _host: &mut dyn SimHost, _e: &mut RegionButtonEvent) {}
    /// The player answered one of the questions the mod showed.
    fn confirm_answered(&self, _host: &mut dyn SimHost, _e: &mut ConfirmAnsweredEvent) {}
    /// `avenue --mod-run <id> [args…]`: the answer is the exit code; `None` means the mod has no command line.
    fn cli_command(&self, _host: &mut dyn SimHost, _e: &CliCommandEvent) -> Option<i32> {
        None
    }

    // Decision sites: asked only of a mod that declared the site with `Registrar::decide`.
    /// A numeric decision at `site`: the arguments the site documents and the answer so far (the game's own, or the
    /// previous subscriber's in load order). Returning `current` leaves it alone.
    fn decide(&self, _site: DecisionSite, _args: [i64; 4], current: i64) -> i64 {
        current
    }
    /// A byte decision at a site whose answer is bytes ([`DecisionSite::is_bytes`]): the bytes so far (the game's,
    /// or the previous subscriber's in load order) go in; `None` leaves them.
    fn decide_bytes(&self, _site: DecisionSite, _input: &[u8]) -> Option<Vec<u8>> {
        None
    }

    // API 1.2, gather.
    /// The transport map builds its palette (see [`TransportMapPaletteEvent`]): a colour per extra network the mod
    /// styles. Every subscriber's colours apply in load order, so per network the last one wins; a network nobody
    /// styles is not drawn, and a colour for a network the event does not list is ignored.
    fn transport_map_palette(&self, _view: &dyn SimView, _e: &TransportMapPaletteEvent) -> Vec<MapColour> {
        Vec::new()
    }

    // API 1.3, notice.
    /// A command this mod sent was not carried out (see [`CommandReceiptEvent`]): delivered to the sender only, once
    /// per refused command, after the step it was sent in. Today a refused system command is answered this way.
    fn command_receipt(&self, _host: &mut dyn SimHost, _e: &mut CommandReceiptEvent) {}

    // API 1.3, notice (batched).
    /// An object one of the mod's object handlers selects changed ([`ObjectChangeEvent`],
    /// [`crate::Registrar::object_handler`]): one record per change and handler, in the order the changes happened.
    /// A host may gather them and deliver them together at the next tick.
    fn object_changed(&self, _host: &mut dyn SimHost, _e: &mut ObjectChangeEvent) {}

    // API 1.3, gather (capability `transform-traffic-costs`, `[runtime] deterministic = "run"`).
    /// The host is about to publish a new inputs revision of a route slot ([`RouteCostTransformEvent`]), on the game
    /// thread: the mod's cost adjustments, sorted by edge, each edge at most once, at most
    /// [`crate::events::MAX_COST_DELTAS`]. A malformed list is refused whole. The lists of every subscriber compose
    /// in load order with a checked signed 64-bit accumulator over the published cost; an unknown edge, an overflow
    /// or a negative cost refuses that mod's list. Pricing changes the search objective only, never money.
    fn route_cost_transform(&self, _view: &dyn SimView, _e: &RouteCostTransformEvent) -> Vec<CostDelta> {
        Vec::new()
    }

    // API 1.3, notice (capability `traffic`).
    /// A route a slot's provider answered was committed to the city ([`RouteCommittedEvent`]): one notice per
    /// request, after the commit, in commit order, delivered at the next observation boundary. The queue is bounded:
    /// when notices were lost, a resync notice comes first, with `request == 0` (no request has id 0) and `sequence`
    /// the number of notices lost.
    fn route_committed(&self, _host: &mut dyn SimHost, _e: &mut RouteCommittedEvent) {}

    // API 1.3, notice.
    /// Messages on the versioned interfaces the mod lists and opted in to ([`InterfaceMessagesEvent`],
    /// [`crate::Registrar::interface_handler`]): one batch per tick, at the start of the tick, in producer order.
    /// Commands queued here run under this mod's own capabilities; a message sent here is delivered next tick.
    fn interface_messages(&self, _host: &mut dyn SimHost, _e: &mut InterfaceMessagesEvent) {}

    // API 1.3, notice (capability `sim-read`).
    /// The pages of the maps the mods read ([`crate::Query::Grid`], [`crate::Query::GridRect`]) whose values changed
    /// since the last tick ([`GridPagesChangedEvent`]), at the start of the tick. Read again only those pages.
    fn grid_pages_changed(&self, _host: &mut dyn SimHost, _e: &mut GridPagesChangedEvent) {}

    // Worker.
    fn job(&self, _kind: JobKind, _host: &mut dyn JobHost) {}
}

/// What an agent of a system answers.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum AgentAnswer {
    /// The agent has finished.
    Done,
    /// The agent has more to do.
    More,
}

/// One variant per method of [`Hooks`] a mod can subscribe to.
///
/// The number of a variant is its wire id: what a wasm guest passes to `subscribe` and what the host passes to
/// the guest's `call`. Compiled mods carry these numbers, so every variant has an explicit, stable discriminant: a
/// new hook takes the next free number at the end, and no number is ever reused or moved (`tests::wire_ids`). The
/// ids are dense, so a host keeps a mod's subscriptions as one bit per id.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hook {
    Tick = 0,
    DayReady = 1,
    Month = 2,
    VehicleDespawn = 3,
    CommuteTrip = 4,
    TrafficNetwork = 5,
    SettingsChanged = 6,
    JobDone = 7,
    SystemStep = 8,
    PlaceLot = 9,
    VehicleSpawn = 10,
    VehicleKeepAlive = 11,
    ScriptCommand = 12,
    EdgeDensity = 13,
    TripGoalCost = 14,
    VehiclePath = 15,
    SystemAgent = 16,
    SystemMessage = 17,
    TrafficFrame = 18,
    TrafficDraw = 19,
    CameraInput = 20,
    Enabled = 21,
    Disabling = 22,
    CityOpened = 23,
    CityClosed = 24,
    CitySaving = 25,
    Key = 26,
    UiAction = 27,
    MouseInput = 28,
    CheatCode = 29,
    CitySaveBegin = 30,
    CitySaveEnd = 31,
    LotDeveloped = 32,
    LotAbandoned = 33,
    LotDemolished = 34,
    ZoneChanged = 35,
    NetworkChanged = 36,
    DisasterStarted = 37,
    BudgetClosed = 38,
    RegionOpened = 39,
    GrowthCandidate = 40,
    QueryOpened = 41,
    QueryLines = 42,
    BuildMenuItems = 43,
    PluginsLoaded = 44,
    ExemplarLoaded = 45,
    ResourceOverride = 46,
    OrdinanceMonthly = 47,
    OrdinanceAvailable = 48,
    OrdinanceChanged = 49,
    PlacementConflict = 50,
    RegionClosed = 51,
    NetworkTilePair = 52,
    BuildingPlaced = 53,
    // API 1.1.
    WeekReady = 54,
    CitySaved = 55,
    CityReady = 56,
    RegionConverted = 57,
    WeatherChanged = 58,
    DemandUpdated = 59,
    LocaleChanged = 60,
    EdgeTable = 61,
    BudgetRecalculating = 62,
    TerrainCellDiagonals = 63,
    BridgeFarAbutment = 64,
    NetworkRulesLoaded = 65,
    AdjustTileSubsets = 66,
    NetworkSlopeConstraints = 67,
    PuzzlePiecePlacement = 68,
    RegionButtonPressed = 69,
    ConfirmAnswered = 70,
    CliCommand = 71,
    /// The byte decisions of [`Hooks::decide_bytes`]; the numeric ones have their own guest export.
    Decide = 72,
    // API 1.2.
    TransportMapPalette = 73,
    // API 1.3.
    CommandReceipt = 74,
    /// The provider envelope ([`crate::provider::schema`]): delivered only to the instance bound to a slot, never
    /// subscribable.
    Provider = 75,
    /// A committed route of a provider, for read-only observers ([`crate::events::RouteCommittedEvent`]).
    RouteCommitted = 76,
    /// The ordered cost adjustments before a search ([`crate::events::RouteCostTransformEvent`]).
    RouteCostTransform = 77,
    /// A change of an object a handler selects ([`crate::events::ObjectChangeEvent`]); batched.
    ObjectChanged = 78,
    /// The changed pages of the maps the mods read ([`crate::events::GridPagesChangedEvent`]).
    GridPagesChanged = 79,
    /// The messages on a mod's versioned interfaces ([`crate::events::InterfaceMessagesEvent`]).
    InterfaceMessages = 80,
}

/// How the game combines the answers of a hook's subscribers.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum HookKind {
    Notice,
    Cancellable,
    Replacement,
    Collection,
    /// On the sim thread: every subscriber answers with a list and the lists are joined in load order.
    Gather,
    /// The provider envelope: never subscribable, never batched, never in a subscriber list. The host calls only
    /// the instance bound to the slot.
    Provider,
}

impl Hook {
    /// The number of hooks: the wire ids are `0..COUNT`.
    pub const COUNT: usize = 81;

    /// Every hook once, in wire-id order: `ALL[id]` is the hook of wire id `id`.
    pub const ALL: [Hook; Hook::COUNT] = [
        Hook::Tick,
        Hook::DayReady,
        Hook::Month,
        Hook::VehicleDespawn,
        Hook::CommuteTrip,
        Hook::TrafficNetwork,
        Hook::SettingsChanged,
        Hook::JobDone,
        Hook::SystemStep,
        Hook::PlaceLot,
        Hook::VehicleSpawn,
        Hook::VehicleKeepAlive,
        Hook::ScriptCommand,
        Hook::EdgeDensity,
        Hook::TripGoalCost,
        Hook::VehiclePath,
        Hook::SystemAgent,
        Hook::SystemMessage,
        Hook::TrafficFrame,
        Hook::TrafficDraw,
        Hook::CameraInput,
        Hook::Enabled,
        Hook::Disabling,
        Hook::CityOpened,
        Hook::CityClosed,
        Hook::CitySaving,
        Hook::Key,
        Hook::UiAction,
        Hook::MouseInput,
        Hook::CheatCode,
        Hook::CitySaveBegin,
        Hook::CitySaveEnd,
        Hook::LotDeveloped,
        Hook::LotAbandoned,
        Hook::LotDemolished,
        Hook::ZoneChanged,
        Hook::NetworkChanged,
        Hook::DisasterStarted,
        Hook::BudgetClosed,
        Hook::RegionOpened,
        Hook::GrowthCandidate,
        Hook::QueryOpened,
        Hook::QueryLines,
        Hook::BuildMenuItems,
        Hook::PluginsLoaded,
        Hook::ExemplarLoaded,
        Hook::ResourceOverride,
        Hook::OrdinanceMonthly,
        Hook::OrdinanceAvailable,
        Hook::OrdinanceChanged,
        Hook::PlacementConflict,
        Hook::RegionClosed,
        Hook::NetworkTilePair,
        Hook::BuildingPlaced,
        Hook::WeekReady,
        Hook::CitySaved,
        Hook::CityReady,
        Hook::RegionConverted,
        Hook::WeatherChanged,
        Hook::DemandUpdated,
        Hook::LocaleChanged,
        Hook::EdgeTable,
        Hook::BudgetRecalculating,
        Hook::TerrainCellDiagonals,
        Hook::BridgeFarAbutment,
        Hook::NetworkRulesLoaded,
        Hook::AdjustTileSubsets,
        Hook::NetworkSlopeConstraints,
        Hook::PuzzlePiecePlacement,
        Hook::RegionButtonPressed,
        Hook::ConfirmAnswered,
        Hook::CliCommand,
        Hook::Decide,
        Hook::TransportMapPalette,
        Hook::CommandReceipt,
        Hook::Provider,
        Hook::RouteCommitted,
        Hook::RouteCostTransform,
        Hook::ObjectChanged,
        Hook::GridPagesChanged,
        Hook::InterfaceMessages,
    ];

    /// The lifecycle hooks: delivered once per event, never skipped by throttling.
    pub const LIFECYCLE: [Hook; 17] = [
        Hook::Enabled,
        Hook::Disabling,
        Hook::CityOpened,
        Hook::CityClosed,
        Hook::CitySaving,
        Hook::CitySaveBegin,
        Hook::CitySaveEnd,
        Hook::PluginsLoaded,
        Hook::RegionOpened,
        Hook::RegionClosed,
        Hook::CitySaved,
        Hook::CityReady,
        Hook::RegionConverted,
        Hook::LocaleChanged,
        Hook::NetworkRulesLoaded,
        Hook::RegionButtonPressed,
        Hook::ConfirmAnswered,
    ];

    /// The notices a host may deliver in batches under ABI v2 ([`crate::abi`]): high-rate events with no answer, whose
    /// order among themselves is all a mod may rely on.
    #[must_use]
    pub const fn is_batchable(self) -> bool {
        matches!(
            self,
            Hook::VehicleDespawn
                | Hook::CommuteTrip
                | Hook::TrafficNetwork
                | Hook::LotDeveloped
                | Hook::LotAbandoned
                | Hook::LotDemolished
                | Hook::ZoneChanged
                | Hook::NetworkChanged
                | Hook::BuildingPlaced
                | Hook::ObjectChanged
        )
    }

    #[must_use]
    pub const fn kind(self) -> HookKind {
        match self {
            Hook::Tick
            | Hook::DayReady
            | Hook::Month
            | Hook::VehicleDespawn
            | Hook::CommuteTrip
            | Hook::TrafficNetwork
            | Hook::SettingsChanged
            | Hook::JobDone
            | Hook::SystemStep
            | Hook::CameraInput
            | Hook::Enabled
            | Hook::Disabling
            | Hook::CityOpened
            | Hook::CityClosed
            | Hook::CitySaving
            | Hook::CitySaveBegin
            | Hook::CitySaveEnd
            | Hook::CheatCode
            | Hook::UiAction
            | Hook::LotDeveloped
            | Hook::LotAbandoned
            | Hook::LotDemolished
            | Hook::ZoneChanged
            | Hook::NetworkChanged
            | Hook::DisasterStarted
            | Hook::BudgetClosed
            | Hook::BuildingPlaced
            | Hook::QueryOpened
            | Hook::OrdinanceChanged
            | Hook::PluginsLoaded
            | Hook::RegionOpened
            | Hook::RegionClosed
            | Hook::WeekReady
            | Hook::CitySaved
            | Hook::CityReady
            | Hook::RegionConverted
            | Hook::WeatherChanged
            | Hook::DemandUpdated
            | Hook::LocaleChanged
            | Hook::BudgetRecalculating
            | Hook::NetworkRulesLoaded
            | Hook::RegionButtonPressed
            | Hook::ConfirmAnswered
            | Hook::CommandReceipt
            | Hook::RouteCommitted
            | Hook::ObjectChanged
            | Hook::GridPagesChanged
            | Hook::InterfaceMessages => HookKind::Notice,
            Hook::PlaceLot
            | Hook::VehicleSpawn
            | Hook::VehicleKeepAlive
            | Hook::ScriptCommand
            | Hook::Key
            | Hook::MouseInput
            | Hook::GrowthCandidate => HookKind::Cancellable,
            Hook::EdgeDensity
            | Hook::TripGoalCost
            | Hook::VehiclePath
            | Hook::SystemAgent
            | Hook::SystemMessage
            | Hook::ResourceOverride
            | Hook::OrdinanceMonthly
            | Hook::OrdinanceAvailable
            | Hook::PlacementConflict
            | Hook::NetworkTilePair
            | Hook::EdgeTable
            | Hook::TerrainCellDiagonals
            | Hook::BridgeFarAbutment
            | Hook::PuzzlePiecePlacement
            | Hook::CliCommand
            | Hook::Decide => HookKind::Replacement,
            Hook::TrafficFrame | Hook::TrafficDraw => HookKind::Collection,
            Hook::QueryLines
            | Hook::BuildMenuItems
            | Hook::ExemplarLoaded
            | Hook::AdjustTileSubsets
            | Hook::NetworkSlopeConstraints
            | Hook::TransportMapPalette
            | Hook::RouteCostTransform => HookKind::Gather,
            Hook::Provider => HookKind::Provider,
        }
    }

    /// The name of the method of [`Hooks`] this hook calls.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Hook::Tick => "tick",
            Hook::DayReady => "day_ready",
            Hook::Month => "month",
            Hook::VehicleDespawn => "vehicle_despawn",
            Hook::CommuteTrip => "commute_trip",
            Hook::TrafficNetwork => "traffic_network",
            Hook::SettingsChanged => "settings_changed",
            Hook::JobDone => "job_done",
            Hook::SystemStep => "system_step",
            Hook::PlaceLot => "place_lot",
            Hook::VehicleSpawn => "vehicle_spawn",
            Hook::VehicleKeepAlive => "vehicle_keep_alive",
            Hook::ScriptCommand => "script_command",
            Hook::EdgeDensity => "edge_density",
            Hook::TripGoalCost => "trip_goal_cost",
            Hook::VehiclePath => "vehicle_path",
            Hook::SystemAgent => "system_agent",
            Hook::SystemMessage => "system_message",
            Hook::TrafficFrame => "traffic_frame",
            Hook::TrafficDraw => "traffic_draw",
            Hook::CameraInput => "camera_input",
            Hook::Enabled => "enabled",
            Hook::Disabling => "disabling",
            Hook::CityOpened => "city_opened",
            Hook::CityClosed => "city_closed",
            Hook::CitySaving => "city_saving",
            Hook::Key => "key",
            Hook::UiAction => "ui_action",
            Hook::MouseInput => "mouse_input",
            Hook::CheatCode => "cheat_code",
            Hook::CitySaveBegin => "city_save_begin",
            Hook::CitySaveEnd => "city_save_end",
            Hook::LotDeveloped => "lot_developed",
            Hook::LotAbandoned => "lot_abandoned",
            Hook::LotDemolished => "lot_demolished",
            Hook::ZoneChanged => "zone_changed",
            Hook::NetworkChanged => "network_changed",
            Hook::DisasterStarted => "disaster_started",
            Hook::BudgetClosed => "budget_closed",
            Hook::RegionOpened => "region_opened",
            Hook::GrowthCandidate => "growth_candidate",
            Hook::QueryOpened => "query_opened",
            Hook::QueryLines => "query_lines",
            Hook::BuildMenuItems => "build_menu_items",
            Hook::PluginsLoaded => "plugins_loaded",
            Hook::ExemplarLoaded => "exemplar_loaded",
            Hook::ResourceOverride => "resource_override",
            Hook::OrdinanceMonthly => "ordinance_monthly",
            Hook::OrdinanceAvailable => "ordinance_available",
            Hook::OrdinanceChanged => "ordinance_changed",
            Hook::PlacementConflict => "placement_conflict",
            Hook::RegionClosed => "region_closed",
            Hook::NetworkTilePair => "network_tile_pair",
            Hook::BuildingPlaced => "building_placed",
            Hook::WeekReady => "week_ready",
            Hook::CitySaved => "city_saved",
            Hook::CityReady => "city_ready",
            Hook::RegionConverted => "region_converted",
            Hook::WeatherChanged => "weather_changed",
            Hook::DemandUpdated => "demand_updated",
            Hook::LocaleChanged => "locale_changed",
            Hook::EdgeTable => "edge_table",
            Hook::BudgetRecalculating => "budget_recalculating",
            Hook::TerrainCellDiagonals => "terrain_cell_diagonals",
            Hook::BridgeFarAbutment => "bridge_far_abutment",
            Hook::NetworkRulesLoaded => "network_rules_loaded",
            Hook::AdjustTileSubsets => "adjust_tile_subsets",
            Hook::NetworkSlopeConstraints => "network_slope_constraints",
            Hook::PuzzlePiecePlacement => "puzzle_piece_placement",
            Hook::RegionButtonPressed => "region_button_pressed",
            Hook::ConfirmAnswered => "confirm_answered",
            Hook::CliCommand => "cli_command",
            Hook::Decide => "decide_bytes",
            Hook::TransportMapPalette => "transport_map_palette",
            Hook::CommandReceipt => "command_receipt",
            Hook::Provider => "provider",
            Hook::RouteCommitted => "route_committed",
            Hook::RouteCostTransform => "route_cost_transform",
            Hook::ObjectChanged => "object_changed",
            Hook::GridPagesChanged => "grid_pages_changed",
            Hook::InterfaceMessages => "interface_messages",
        }
    }

    /// The hook's stable wire id (its explicit discriminant).
    #[must_use]
    pub const fn wire_id(self) -> u32 {
        self as u32
    }

    /// The hook whose wire id is `index`; `None` for a number no hook has. One lookup in [`Hook::ALL`].
    #[must_use]
    pub const fn from_index(index: u32) -> Option<Hook> {
        let index = index as usize;
        if index < Hook::COUNT { Some(Hook::ALL[index]) } else { None }
    }

    /// Whether the hook is lent only a read-only view: it cannot queue commands.
    #[must_use]
    pub const fn is_view_only(self) -> bool {
        matches!(
            self,
            Hook::EdgeDensity
                | Hook::TripGoalCost
                | Hook::VehiclePath
                | Hook::QueryLines
                | Hook::BuildMenuItems
                | Hook::ExemplarLoaded
                | Hook::ResourceOverride
                | Hook::OrdinanceMonthly
                | Hook::OrdinanceAvailable
                | Hook::PlacementConflict
                | Hook::NetworkTilePair
                | Hook::DemandUpdated
                | Hook::EdgeTable
                | Hook::TerrainCellDiagonals
                | Hook::BridgeFarAbutment
                | Hook::AdjustTileSubsets
                | Hook::NetworkSlopeConstraints
                | Hook::PuzzlePiecePlacement
                | Hook::Decide
                | Hook::TransportMapPalette
                | Hook::RouteCommitted
                | Hook::RouteCostTransform
        )
    }

    /// Whether only a natively linked mod may subscribe.
    #[must_use]
    pub const fn is_native_only(self) -> bool {
        matches!(self, Hook::NetworkTilePair)
    }

    /// Whether the hook's events carry a [`crate::Scope`]: the frame, input and UI hooks, which the region screen
    /// raises too. The host delivers a region event only to a mod that lists `region` in its `scopes`.
    #[must_use]
    pub const fn is_scoped(self) -> bool {
        matches!(self, Hook::CameraInput | Hook::Key | Hook::MouseInput | Hook::UiAction)
    }

    /// Whether an answer to the hook changes how the simulation or the game's data behaves, so a city saved while a
    /// mod subscribes to it may not play the same without the mod. The host records such a mod in the compatibility
    /// stamp of every save it makes.
    #[must_use]
    pub const fn changes_behaviour(self) -> bool {
        matches!(
            self,
            Hook::GrowthCandidate
                | Hook::PlaceLot
                | Hook::OrdinanceMonthly
                | Hook::OrdinanceAvailable
                | Hook::PlacementConflict
                | Hook::NetworkTilePair
                | Hook::ExemplarLoaded
                | Hook::ResourceOverride
                | Hook::BridgeFarAbutment
                | Hook::AdjustTileSubsets
                | Hook::NetworkSlopeConstraints
                | Hook::PuzzlePiecePlacement
                | Hook::Decide
                | Hook::RouteCostTransform
        )
    }

    /// Whether a mod may subscribe to the hook. Only [`Hook::Provider`] is closed: its calls go to the instance bound
    /// to a slot by the manifest and the registration, never to a subscriber list.
    #[must_use]
    pub const fn is_subscribable(self) -> bool {
        !matches!(self.kind(), HookKind::Provider)
    }

    /// Whether the hook is one of [`Hook::LIFECYCLE`].
    #[must_use]
    pub fn is_lifecycle(self) -> bool {
        Hook::LIFECYCLE.contains(&self)
    }
}

#[cfg(test)]
mod tests {
    use super::Hook;

    /// Compiled wasm mods carry these numbers; changing one silently re-routes every guest built before. A new
    /// hook is appended here with the next number, never inserted.
    #[test]
    fn wire_ids() {
        let pinned: [(Hook, u32); 81] = [
            (Hook::Tick, 0),
            (Hook::DayReady, 1),
            (Hook::Month, 2),
            (Hook::VehicleDespawn, 3),
            (Hook::CommuteTrip, 4),
            (Hook::TrafficNetwork, 5),
            (Hook::SettingsChanged, 6),
            (Hook::JobDone, 7),
            (Hook::SystemStep, 8),
            (Hook::PlaceLot, 9),
            (Hook::VehicleSpawn, 10),
            (Hook::VehicleKeepAlive, 11),
            (Hook::ScriptCommand, 12),
            (Hook::EdgeDensity, 13),
            (Hook::TripGoalCost, 14),
            (Hook::VehiclePath, 15),
            (Hook::SystemAgent, 16),
            (Hook::SystemMessage, 17),
            (Hook::TrafficFrame, 18),
            (Hook::TrafficDraw, 19),
            (Hook::CameraInput, 20),
            (Hook::Enabled, 21),
            (Hook::Disabling, 22),
            (Hook::CityOpened, 23),
            (Hook::CityClosed, 24),
            (Hook::CitySaving, 25),
            (Hook::Key, 26),
            (Hook::UiAction, 27),
            (Hook::MouseInput, 28),
            (Hook::CheatCode, 29),
            (Hook::CitySaveBegin, 30),
            (Hook::CitySaveEnd, 31),
            (Hook::LotDeveloped, 32),
            (Hook::LotAbandoned, 33),
            (Hook::LotDemolished, 34),
            (Hook::ZoneChanged, 35),
            (Hook::NetworkChanged, 36),
            (Hook::DisasterStarted, 37),
            (Hook::BudgetClosed, 38),
            (Hook::RegionOpened, 39),
            (Hook::GrowthCandidate, 40),
            (Hook::QueryOpened, 41),
            (Hook::QueryLines, 42),
            (Hook::BuildMenuItems, 43),
            (Hook::PluginsLoaded, 44),
            (Hook::ExemplarLoaded, 45),
            (Hook::ResourceOverride, 46),
            (Hook::OrdinanceMonthly, 47),
            (Hook::OrdinanceAvailable, 48),
            (Hook::OrdinanceChanged, 49),
            (Hook::PlacementConflict, 50),
            (Hook::RegionClosed, 51),
            (Hook::NetworkTilePair, 52),
            (Hook::BuildingPlaced, 53),
            (Hook::WeekReady, 54),
            (Hook::CitySaved, 55),
            (Hook::CityReady, 56),
            (Hook::RegionConverted, 57),
            (Hook::WeatherChanged, 58),
            (Hook::DemandUpdated, 59),
            (Hook::LocaleChanged, 60),
            (Hook::EdgeTable, 61),
            (Hook::BudgetRecalculating, 62),
            (Hook::TerrainCellDiagonals, 63),
            (Hook::BridgeFarAbutment, 64),
            (Hook::NetworkRulesLoaded, 65),
            (Hook::AdjustTileSubsets, 66),
            (Hook::NetworkSlopeConstraints, 67),
            (Hook::PuzzlePiecePlacement, 68),
            (Hook::RegionButtonPressed, 69),
            (Hook::ConfirmAnswered, 70),
            (Hook::CliCommand, 71),
            (Hook::Decide, 72),
            (Hook::TransportMapPalette, 73),
            (Hook::CommandReceipt, 74),
            (Hook::Provider, 75),
            (Hook::RouteCommitted, 76),
            (Hook::RouteCostTransform, 77),
            (Hook::ObjectChanged, 78),
            (Hook::GridPagesChanged, 79),
            (Hook::InterfaceMessages, 80),
        ];
        assert_eq!(pinned.len(), Hook::ALL.len(), "every hook is pinned");
        for (hook, id) in pinned {
            assert_eq!(hook.wire_id(), id, "{hook:?}");
            assert_eq!(hook as u8, u8::try_from(id).expect("fits a byte"), "{hook:?}");
            assert_eq!(Hook::from_index(id), Some(hook), "{hook:?}");
        }
        for (position, hook) in Hook::ALL.into_iter().enumerate() {
            assert_eq!(usize::try_from(hook.wire_id()).ok(), Some(position), "ALL is in wire-id order");
        }
        assert_eq!(Hook::from_index(81), None);
        assert!(Hook::ALL.len() <= 128, "a host's hook set is one u128");
        assert_eq!(Hook::from_index(u32::MAX), None);
    }

    /// Behaviour: the wire ids are exactly `0..ALL.len()`, each the position of its hook in `ALL`, and
    /// `from_index` gives back the hook of every id and nothing past the last.
    /// Why: the host and the guest look a hook up by its id on every call, so the ids stay a dense table.
    #[test]
    fn hook_ids_are_dense_and_pinned() {
        for (position, hook) in Hook::ALL.into_iter().enumerate() {
            let id = u32::try_from(position).expect("fits");
            assert_eq!(hook.wire_id(), id, "{hook:?}");
            assert_eq!(Hook::from_index(id), Some(hook), "{hook:?}");
        }
        let count = u32::try_from(Hook::ALL.len()).expect("fits");
        for id in count..=count + 200 {
            assert_eq!(Hook::from_index(id), None, "{id}");
        }
        assert_eq!(Hook::COUNT, Hook::ALL.len());
    }

    /// Behaviour: `from_index` is a `const fn` (a table lookup), so it can run in a constant.
    /// Why: it runs on every guest call and every host subscription; a linear search over the list cost one compare
    /// per hook, and an iterator search cannot be `const`.
    #[test]
    fn from_index_is_a_constant_table_lookup() {
        const FIRST: Option<Hook> = Hook::from_index(0);
        const LAST: Option<Hook> = Hook::from_index(80);
        const PAST: Option<Hook> = Hook::from_index(81);
        assert_eq!(FIRST, Some(Hook::Tick));
        assert_eq!(LAST, Some(Hook::InterfaceMessages));
        assert_eq!(PAST, None);
    }

    /// Behaviour: the hooks of API 1.1 have their kinds, names and flags.
    /// Why: the host picks how it combines the answers (and whether it lends commands) from these.
    #[test]
    fn the_1_1_hooks_have_their_kinds() {
        use super::HookKind;
        let notices = [
            (Hook::WeekReady, "week_ready"),
            (Hook::CitySaved, "city_saved"),
            (Hook::CityReady, "city_ready"),
            (Hook::RegionConverted, "region_converted"),
            (Hook::WeatherChanged, "weather_changed"),
            (Hook::DemandUpdated, "demand_updated"),
            (Hook::LocaleChanged, "locale_changed"),
        ];
        for (hook, name) in notices {
            assert_eq!(hook.kind(), HookKind::Notice, "{hook:?}");
            assert_eq!(hook.name(), name);
            assert!(!hook.is_native_only() && !hook.is_scoped() && !hook.changes_behaviour(), "{hook:?}");
        }
        assert_eq!(Hook::EdgeTable.kind(), HookKind::Replacement);
        assert_eq!(Hook::EdgeTable.name(), "edge_table");
        assert!(Hook::EdgeTable.is_view_only(), "like edge_density, it answers inside the path finder");
        assert!(!Hook::EdgeTable.changes_behaviour(), "like edge_density, it is not stamped");
        assert!(Hook::DemandUpdated.is_view_only(), "the demand pass is no place to queue commands");
        for hook in [Hook::WeekReady, Hook::CitySaved, Hook::CityReady, Hook::RegionConverted, Hook::WeatherChanged] {
            assert!(!hook.is_view_only(), "{hook:?}");
        }
        for hook in [Hook::CitySaved, Hook::CityReady, Hook::RegionConverted, Hook::LocaleChanged] {
            assert!(hook.is_lifecycle(), "{hook:?} comes once per event and is never throttled");
        }
        for hook in [Hook::WeekReady, Hook::WeatherChanged, Hook::DemandUpdated, Hook::EdgeTable] {
            assert!(!hook.is_lifecycle(), "{hook:?} is periodic");
        }
    }

    /// Behaviour: the palette hook of API 1.2 is a view-only gather that changes nothing the simulation reads.
    /// Why: every subscriber's colours are joined (the host merges them per network), it runs while the map is
    /// built, where no command may be queued, and it is render only, so a save made under it is not stamped.
    #[test]
    fn the_1_2_palette_hook_is_a_view_only_gather() {
        use super::HookKind;
        let hook = Hook::TransportMapPalette;
        assert_eq!(hook.kind(), HookKind::Gather);
        assert_eq!(hook.name(), "transport_map_palette");
        assert!(hook.is_view_only());
        assert!(!hook.changes_behaviour() && !hook.is_lifecycle() && !hook.is_batchable());
        assert!(!hook.is_native_only() && !hook.is_scoped());
    }

    /// Behaviour: the receipt hook of API 1.3 is a plain notice with a host: delivered at once, never batched or
    /// throttled away as a lifecycle event, and it changes nothing a save records.
    /// Why: it answers one mod's own command, so it goes to that mod only; the mod may send a new command from it.
    #[test]
    fn the_1_3_receipt_hook_is_a_plain_notice() {
        use super::HookKind;
        let hook = Hook::CommandReceipt;
        assert_eq!(hook.wire_id(), 74);
        assert_eq!(hook.kind(), HookKind::Notice);
        assert_eq!(hook.name(), "command_receipt");
        assert!(!hook.is_view_only() && !hook.changes_behaviour() && !hook.is_lifecycle() && !hook.is_batchable());
        assert!(!hook.is_native_only() && !hook.is_scoped());
    }

    /// Behaviour: the provider hooks of API 1.3 have their ids, kinds and flags: `Provider` (75) is its own kind and
    /// the only hook no mod may subscribe to; `RouteCommitted` (76) is a read-only notice; `RouteCostTransform` (77) is
    /// a view-only gather whose answer changes outcomes, so a save made under it is stamped.
    /// Why: provider traffic goes only to the instance bound to a slot, never through the subscriber lists, and
    /// pricing moves routes, so it must not pass as a passive observer.
    #[test]
    fn the_1_3_provider_hooks_have_their_kinds() {
        use super::HookKind;
        let provider = Hook::Provider;
        assert_eq!((provider.wire_id(), provider.kind(), provider.name()), (75, HookKind::Provider, "provider"));
        assert!(!provider.is_subscribable());
        assert!(!provider.is_batchable() && !provider.is_lifecycle() && !provider.changes_behaviour());
        let committed = Hook::RouteCommitted;
        assert_eq!(
            (committed.wire_id(), committed.kind(), committed.name()),
            (76, HookKind::Notice, "route_committed")
        );
        assert!(committed.is_view_only() && !committed.changes_behaviour() && !committed.is_batchable());
        let transform = Hook::RouteCostTransform;
        assert_eq!(
            (transform.wire_id(), transform.kind(), transform.name()),
            (77, HookKind::Gather, "route_cost_transform")
        );
        assert!(transform.is_view_only() && transform.changes_behaviour() && !transform.is_lifecycle());
        let closed: Vec<Hook> = Hook::ALL.into_iter().filter(|hook| !hook.is_subscribable()).collect();
        assert_eq!(closed, [Hook::Provider]);
        let own_kind: Vec<Hook> = Hook::ALL.into_iter().filter(|hook| hook.kind() == HookKind::Provider).collect();
        assert_eq!(own_kind, [Hook::Provider]);
        for hook in [provider, committed, transform] {
            assert!(!hook.is_native_only() && !hook.is_scoped(), "{hook:?}");
        }
    }

    /// Behaviour: the object hook of API 1.3 (78) is a batchable notice with a host: never a lifecycle event, never
    /// view only (a handler may queue commands), and it changes nothing a save records.
    /// Why: object changes come at the rate lots grow and vehicles spawn, so a batching guest takes them in one
    /// crossing per flush, in order; they report what happened and decide nothing.
    #[test]
    fn the_1_3_object_hook_is_a_batched_notice() {
        use super::HookKind;
        let hook = Hook::ObjectChanged;
        assert_eq!((hook.wire_id(), hook.kind(), hook.name()), (78, HookKind::Notice, "object_changed"));
        assert!(hook.is_batchable() && hook.is_subscribable());
        assert!(!hook.is_view_only() && !hook.changes_behaviour() && !hook.is_lifecycle());
        assert!(!hook.is_native_only() && !hook.is_scoped());
    }

    /// Behaviour: the interface hook of API 1.3 (80) is a plain notice with a host, delivered one call per tick:
    /// not batchable, not view only (a receiver may answer with commands, under its own grants), not a lifecycle
    /// event, and it changes nothing a save records. 79 is reserved for the grid page notice.
    /// Why: messages between mods are delivered once per tick boundary as one batch per receiver; a reply is a
    /// command that waits for the next tick.
    #[test]
    fn the_1_3_interface_hook_is_a_notice() {
        use super::HookKind;
        let hook = Hook::InterfaceMessages;
        assert_eq!((hook.wire_id(), hook.kind(), hook.name()), (80, HookKind::Notice, "interface_messages"));
        assert!(hook.is_subscribable() && !hook.is_batchable() && !hook.is_view_only());
        assert!(!hook.changes_behaviour() && !hook.is_lifecycle() && !hook.is_native_only() && !hook.is_scoped());
        assert_eq!((Hook::GridPagesChanged.wire_id(), Hook::GridPagesChanged.name()), (79, "grid_pages_changed"));
    }

    /// Behaviour: the grid page hook (79) is a subscribable notice: not batchable, not view only, no lifecycle event,
    /// and it changes nothing a save records.
    /// Why: it is one event per tick listing the changed pages; a listener answers with queries and commands.
    #[test]
    fn the_grid_page_hook_is_a_notice() {
        use super::HookKind;
        let hook = Hook::GridPagesChanged;
        assert_eq!((hook.wire_id(), hook.kind(), hook.name()), (79, HookKind::Notice, "grid_pages_changed"));
        assert!(hook.is_subscribable() && !hook.is_batchable() && !hook.is_view_only());
        assert!(!hook.changes_behaviour() && !hook.is_lifecycle() && !hook.is_native_only() && !hook.is_scoped());
    }

    /// Behaviour: `PlaceLot` is one of the hooks whose answer changes the city.
    /// Why: a `Cancel` keeps a lot from being placed, so a city saved under such a mod may not play the same
    /// without it; the host stamps the save of every mod subscribed to such a hook.
    #[test]
    fn place_lot_changes_behaviour() {
        assert!(Hook::PlaceLot.changes_behaviour());
        assert!(Hook::GrowthCandidate.changes_behaviour());
        assert!(!Hook::Month.changes_behaviour());
    }

    #[test]
    fn new_hooks_have_their_kinds() {
        use super::HookKind;
        assert_eq!(Hook::MouseInput.kind(), HookKind::Cancellable);
        assert_eq!(Hook::CheatCode.kind(), HookKind::Notice);
        assert!(Hook::CitySaveBegin.is_lifecycle());
        assert!(Hook::CitySaveEnd.is_lifecycle());
        assert!(!Hook::MouseInput.is_lifecycle());
        assert_eq!(Hook::MouseInput.name(), "mouse_input");
    }

    /// The tags a guest's decoder accepts as the first byte of `T`: every byte not refused as a bad tag (a tag
    /// with fields runs out of input instead).
    fn decoded_tags<T: crate::wire::Wire>() -> Vec<u8> {
        use crate::wire::{WireError, from_bytes};
        (0..=u8::MAX)
            .filter(|&tag| !matches!(from_bytes::<T>(&[tag]), Err(WireError::BadTag(bad)) if bad == tag))
            .collect()
    }

    /// Behaviour: every enum the host sends a guest (inside a hook's event or a 1.0 query's reply) decodes
    /// exactly the tags `0..count` pinned here.
    /// Why: a guest built against 1.0 refuses a tag it does not know, and the hook then silently answers its
    /// default; a variant added within major 1 would break every older guest that meets it. A new variant
    /// needs a new event or hook in a minor, or a new major. The enums a guest sends the host (answers,
    /// commands, render hints) may grow and are not listed.
    #[test]
    fn host_to_guest_enums_are_frozen_for_1_x() {
        use crate::events::{MouseAction, MouseButton, ReleaseReason, RoadKind};
        use crate::query::{OccupantKind, PropertyValue};
        use crate::registrar::SettingValue;
        use crate::sim::GridValueKind;
        use crate::types::{Edge, Scope};
        use crate::world::{NetworkKind, ZoneKind};
        use crate::world_events::QueryTarget;
        let frozen: [(&str, Vec<u8>, u8); 13] = [
            ("Edge", decoded_tags::<Edge>(), 4),
            ("Scope", decoded_tags::<Scope>(), 2),
            ("ReleaseReason", decoded_tags::<ReleaseReason>(), 3),
            ("RoadKind", decoded_tags::<RoadKind>(), 7),
            ("MouseButton", decoded_tags::<MouseButton>(), 5),
            ("MouseAction", decoded_tags::<MouseAction>(), 4),
            ("SettingValue", decoded_tags::<SettingValue>(), 4),
            ("NetworkKind", decoded_tags::<NetworkKind>(), 13),
            ("ZoneKind", decoded_tags::<ZoneKind>(), 16),
            ("OccupantKind", decoded_tags::<OccupantKind>(), 6),
            ("QueryTarget", decoded_tags::<QueryTarget>(), 3),
            ("PropertyValue", decoded_tags::<PropertyValue>(), 8),
            ("GridValueKind", decoded_tags::<GridValueKind>(), 5),
        ];
        for (name, tags, count) in frozen {
            assert_eq!(tags, (0..count).collect::<Vec<u8>>(), "{name} is frozen for API 1.x");
        }
    }
}
