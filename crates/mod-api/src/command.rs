//! The changes a hook queues. The site applies them after the hook returns, in queue order.

mod city;
mod game;
mod interface;
mod job;
mod land;
mod view;
mod world_edit;

pub use city::{
    CHEAT_LINE_BYTES, CheatCommand, EXPORT_BYTES, EXPORT_NAME_BYTES, EconomyCommand, EnvCommand, ExportCommand,
    MAX_SIM_SPEED, RegionCommand, YEAR_MONTHS,
};
pub use game::{
    AudioCommand, LogCommand, MAX_LOG_BYTES, MAX_PROPERTY_EDITS, MAX_SOUND_IDS, MAX_STYLES, ResourceCommand,
    SoundScope, ToolCommand, ToolRef, UiCommand,
};
pub use interface::{
    INTERFACE_BYTES_PER_TICK, INTERFACE_MESSAGES_PER_TICK, InterfaceCommand, MAX_INTERFACE_MESSAGE_BYTES,
    MAX_INTERFACE_NAME_BYTES, MAX_READ_MODEL_BYTES,
};
pub use job::JobCommand;
pub use land::{
    GridOverlay, LotCommand, MAX_ALTITUDE_SIDE, MAX_GRID_OVERLAYS, NetworkCommand, OverlayCommand, TerrainBrush,
    TerrainCommand,
};
pub use view::{CameraCommand, GroundCommand, StorageCommand};
pub use world_edit::{CITY_NAME_BYTES, WorldEditCommand};

use crate::rules::RuleCommand;
use crate::types::SystemId;

/// The most [`Command::Batch`]es inside one another.
pub const MAX_BATCH_DEPTH: usize = 2;
/// The most commands inside the batches of one batch tree, and inside all batches of one hook call.
pub const MAX_BATCH_OPS: usize = 4096;

/// The first byte on the wire of every command: the group it belongs to.
pub mod command_tag {
    pub const BATCH: u8 = 0;
    pub const LOTS: u8 = 1;
    pub const NETWORK: u8 = 2;
    pub const TERRAIN: u8 = 3;
    pub const GROUND: u8 = 4;
    pub const OVERLAY: u8 = 5;
    pub const ECONOMY: u8 = 6;
    pub const CAMERA: u8 = 7;
    pub const UI: u8 = 8;
    pub const ENV: u8 = 9;
    pub const AUDIO: u8 = 10;
    pub const TOOL: u8 = 11;
    pub const CHEAT: u8 = 12;
    pub const REGION: u8 = 13;
    pub const RESOURCES: u8 = 14;
    pub const EXPORT: u8 = 15;
    pub const STORAGE: u8 = 16;
    pub const LOG: u8 = 17;
    pub const SYSTEM: u8 = 18;
    /// API 1.1.
    pub const RULES: u8 = 19;
    /// API 1.1.
    pub const WORLD_EDIT: u8 = 20;
    /// API 1.1.
    pub const JOB: u8 = 21;
    /// API 1.3.
    pub const INTERFACE: u8 = 22;
}

/// A change a hook queues. Every command belongs to one group, and the host checks the group's capability, its
/// quota and the command's own bounds before the game acts on it.
#[derive(Clone, PartialEq, Debug)]
pub enum Command {
    /// Several commands in one, applied in order, each checked as if sent alone. At most [`MAX_BATCH_DEPTH`] batches
    /// nest and at most [`MAX_BATCH_OPS`] commands go in the batches of one call; the host drops what passes either.
    Batch(Vec<Command>),
    /// Zoning, lots, props, flora and building styles. Needs `lots` (zone changes need `sim-write`).
    Lots(LotCommand),
    /// Lays networks the way the player's drag does. Needs `networks`.
    Network(NetworkCommand),
    /// Real terrain heights. Needs `terrain` and `world-write`.
    Terrain(TerrainCommand),
    /// Shapes painted on the ground. Needs `terrain`.
    Ground(GroundCommand),
    /// Draw-only data views on the ground. Needs `terrain`.
    Overlay(OverlayCommand),
    /// Funds, taxes, funding, ordinances and bonds. Funds need `funds`; the rest needs `sim-write`.
    Economy(EconomyCommand),
    /// The free camera, the shaders' inputs, the cursor and render hints. Needs `camera`, `shaders` or
    /// `render-hints`, as each command says.
    Camera(CameraCommand),
    /// Panels, HUD elements, toolbar buttons, key bindings, widget values, toasts and settings. Needs `ui`.
    Ui(UiCommand),
    /// Simulation speed, pause and time of day. Needs `world-write`; live play only.
    Env(EnvCommand),
    /// Declarative sound control. Needs `audio`.
    Audio(AudioCommand),
    /// Arms or disarms one of the game's tools. Needs `ui` or `input`.
    Tool(ToolCommand),
    /// Registers a cheat code or runs a line as the cheat box does. Needs `cheats` (to run) or `ui` / `input`
    /// (to register).
    Cheat(CheatCommand),
    /// The region screen. Needs `world-write`; live play only.
    Region(RegionCommand),
    /// Exemplar patches and registrations. Needs `resources`.
    Resources(ResourceCommand),
    /// Files written for the player. Needs `export`; live play only.
    Export(ExportCommand),
    /// Records saved with the city, and saving the city. Needs `persistence`.
    Storage(StorageCommand),
    /// A line in the mod's own log. Always allowed.
    Log(LogCommand),
    /// A command to a system the mod declared.
    System { system: SystemId, command: u32, arguments: Vec<u8> },
    /// API 1.1: sets or resets the mod's rule values ([`crate::rules`]). Needs `rules`.
    Rules(RuleCommand),
    /// API 1.1: bulk world edits and founding a city. Needs `world-write` and `world_edit_bulk`.
    WorldEdit(WorldEditCommand),
    /// API 1.1: a long job's progress and cancellation. Sent from the job itself.
    Job(JobCommand),
    /// API 1.3: a message on a versioned interface between mods, or its read model. Allowed on the interfaces the
    /// manifest lists (`[[interfaces]]`).
    Interface(InterfaceCommand),
}

impl Command {
    /// Whether the host takes the command, as far as the command alone can say (every command of a batch is
    /// checked); capabilities and quotas are the host's to check.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            Command::Batch(commands) => commands.iter().try_for_each(Command::check),
            Command::Lots(command) => command.check(),
            Command::Network(command) => command.check(),
            Command::Terrain(command) => command.check(),
            Command::Overlay(OverlayCommand::SetGridOverlay { overlay, .. }) => overlay.check(),
            Command::Economy(command) => command.check(),
            Command::Ui(command) => command.check(),
            Command::Env(command) => command.check(),
            Command::Audio(command) => command.check(),
            Command::Cheat(command) => command.check(),
            Command::Resources(command) => command.check(),
            Command::Export(command) => command.check(),
            Command::Rules(command) => command.check(),
            Command::WorldEdit(command) => command.check(),
            Command::Job(command) => command.check(),
            Command::Interface(command) => command.check(),
            Command::Region(command) => command.check(),
            Command::Overlay(_)
            | Command::Ground(_)
            | Command::Camera(_)
            | Command::Tool(_)
            | Command::Storage(_)
            | Command::Log(_)
            | Command::System { .. } => Ok(()),
        }
    }
}
