//! The API a code mod is written against: the `Hooks` trait, the events, the hosts split by thread, commands,
//! Parts, attachments, the `Registrar`, the wire encoding and `export!`.
//!
//! The crate depends on nothing (the optional `serde` feature is for the host) and holds no state: the same source builds for the game and for
//! `wasm32-unknown-unknown`. Where a call runs is said by the trait that carries it: `SimHost` and `SimView` on
//! the sim thread, `DrawHost` on the sim thread inside the draw pass, `JobHost` on a worker.

pub mod abi;
pub mod attachment;
pub mod camera;
pub mod chunked;
pub mod command;
pub mod decide;
pub mod events;
pub mod export;
pub mod ground;
#[cfg(any(target_arch = "wasm32", test))]
#[doc(hidden)]
pub mod guest;
pub mod hooks;
pub mod host;
pub mod ledger;
pub mod parts;
pub mod provider;
pub mod query;
pub mod region_job;
pub mod registrar;
pub mod render;
pub mod rules;
pub mod settings;
pub mod sim;
pub mod support;
#[cfg(not(target_arch = "wasm32"))]
pub mod testing;
pub mod types;
pub mod ui;
pub mod version;
pub mod wire;
pub mod world;
pub mod world_events;

pub use attachment::{AnyAttachment, AttachmentType, Codec, Holder};
pub use camera::{
    CameraLens, CameraLimits, CameraMode, CameraPose, SHADER_PARAMS, SHADER_SLOTS, SunPath, ZOOM_MULT, ZOOM_STAGES,
};
pub use chunked::ChunkedAttachment;
pub use command::{
    AudioCommand, CameraCommand, CheatCommand, Command, EconomyCommand, EnvCommand, ExportCommand, GridOverlay,
    GroundCommand, InterfaceCommand, JobCommand, LogCommand, LotCommand, NetworkCommand, OverlayCommand, RegionCommand,
    ResourceCommand, SoundScope, StorageCommand, TerrainBrush, TerrainCommand, ToolCommand, ToolRef, UiCommand,
    WorldEditCommand,
};
pub use decide::{DecisionSet, DecisionSite};
pub use events::*;
pub use export::NativeMod;
pub use ground::{GroundShape, GroundVertex, MAX_GROUND_SHAPES, MAX_MOD_VERTICES, MAX_SHAPE_VERTICES, UvMap};
pub use hooks::{AgentAnswer, Hook, HookKind, Hooks};
pub use host::{DrawHost, JobHost, SimHost, SimView};
pub use parts::{BuildingPart, LotPart, NetworkPart, VehiclePart};
pub use query::{
    Developer, GRID_PAGE_CELLS, OccupantKind, OccupantKinds, PropertyEdit, PropertyValue, Query, QueryReply,
    ReadModelData, SimGrid, grid_pages,
};
pub use registrar::{ObjectHandlerSpec, Registrar, SettingKind, SettingSpec, SettingValue, SystemSpec};
pub use render::{RenderHint, RenderHintKind};
pub use rules::{Rule, RuleCommand, RuleKind, RuleSet};
pub use settings::{DESCRIBE_SETTINGS_EXPORT, LocalizedText, SettingDef, SettingOption, SettingSchema, SettingType};
pub use sim::{FUNDING_PCT, GRID_BYTES, GridData, GridMap, GridValueKind, TAX_RATE};
pub use types::*;
pub use ui::{HUD_SLOTS, HudAnchor, HudSpec, KeybindingSpec, PanelSpec, TabSpec, ToolbarButtonSpec, UiWidget};
pub use version::{API, ApiLine};
pub use wire::{Wire, WireError};
pub use world::{CellGrid, CellInfo, GRID_CELLS, MAX_ZONE_CELLS, NetworkKind, NetworkSet, ZoneKind};
pub use world_events::*;

/// Compile-time checks that what crosses a thread is `Send`.
const _: () = {
    const fn send<T: Send>() {}
    send::<Command>();
    send::<Holder>();
    send::<ObjRef>();
    send::<Money>();
    send::<CellXZ>();
    send::<CellRect>();
    send::<Date>();
    send::<VehicleId>();
    send::<LotConfigId>();
    send::<BuildingTypeId>();
    send::<VehicleType>();
    send::<NetworkType>();
    send::<ZoneType>();
    send::<SystemId>();
    send::<JobKind>();
    send::<JobId>();
    send::<SettingValue>();
    send::<RenderHint>();
    send::<CameraMode>();
    send::<CameraPose>();
    send::<CameraLens>();
    send::<CameraLimits>();
    send::<GridMap>();
    send::<GridData>();
    send::<CellGrid>();
    send::<NetworkKind>();
    send::<ZoneKind>();
    send::<GroundShape>();
    send::<NativeMod>();
    send::<TickEvent>();
    send::<DayEvent>();
    send::<MonthEvent>();
    send::<PlaceLotEvent>();
    send::<VehicleSpawnEvent>();
    send::<VehiclePathEvent>();
    send::<VehicleReleaseEvent>();
    send::<VehicleDespawnEvent>();
    send::<CommuteTripEvent>();
    send::<TripGoalCostEvent>();
    send::<EdgeDensityEvent>();
    send::<TrafficNetworkEvent>();
    send::<TrafficFrameEvent>();
    send::<TrafficDrawEvent>();
    send::<ScriptCommandEvent>();
    send::<JobDoneEvent>();
    send::<SystemStepEvent>();
    send::<SystemAgentEvent>();
    send::<SystemMessageEvent>();
    send::<MouseInputEvent>();
    send::<CheatCodeEvent>();
    send::<UiActionEvent>();
    send::<WeekEvent>();
    send::<CitySavedEvent>();
    send::<RegionConvertedEvent>();
    send::<WeatherEvent>();
    send::<DemandEvent>();
    send::<LocaleEvent>();
    send::<EdgeTableEvent>();
    send::<BudgetRecalculatingEvent>();
    send::<TerrainChunkEvent>();
    send::<BridgeSpanEvent>();
    send::<NetworkRulesEvent>();
    send::<TileSubsetsEvent>();
    send::<SlopeCellsEvent>();
    send::<PuzzlePieceEvent>();
    send::<RegionButtonEvent>();
    send::<ConfirmAnsweredEvent>();
    send::<CliCommandEvent>();
    send::<DecideBytesEvent>();
    send::<Rule>();
    send::<RuleSet>();
    send::<DecisionSet>();
    send::<PanelSpec>();
    send::<HudSpec>();
    send::<EventAction>();
    send::<Query>();
    send::<QueryReply>();
};
