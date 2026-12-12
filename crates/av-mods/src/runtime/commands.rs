//! The one path of a mod's commands: each is checked for the mod's capability, its per-frame quota and its own
//! bounds, in that order, and then kept by the host (overlays, silenced sounds, UI, shapes, records, exports) or
//! queued as an [`Order`] for the game.

use avenue_mod_api::command::{MAX_BATCH_DEPTH, MAX_BATCH_OPS};
use avenue_mod_api::support::{self, Support};
use avenue_mod_api::world::in_city;
use avenue_mod_api::{
    CameraCommand, CellRect, CellXZ, CheatCommand, Command, CommandReceiptEvent, EconomyCommand, ExportCommand,
    GroundCommand, Hook, LotCommand, NetworkCommand, ReceiptReason, RegionCommand, ResourceCommand, StorageCommand,
    SystemId, TerrainCommand, UiCommand, command_op,
};

use super::limits::{ATTACHMENT_BYTES, Timing};
use super::mods::LoadedMod;
use super::ui::{ConfirmSpec, RegionButtonSpec, RegionProgress};
use super::{Session, frame_clock};
use crate::error::SettingError;
use crate::manifest::Capability;
use crate::world::{Order, WorldView};

#[cfg(test)]
mod tests_routing;

/// The command groups, each counted against its own quota.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Lots,
    Network,
    Terrain,
    Ground,
    Overlay,
    Economy,
    Camera,
    Ui,
    Env,
    Audio,
    Tool,
    Cheat,
    Region,
    Resources,
    Export,
    Storage,
    Log,
    System,
    Rules,
    WorldEdit,
    Job,
    Interface,
}

const GROUPS: usize = 22;

/// The capabilities a command needs.
#[derive(Clone, Copy, Debug)]
enum Needs {
    Nothing,
    /// All of them.
    All(&'static [Capability]),
    /// At least one of them.
    Any(&'static [Capability]),
}

impl Group {
    fn of(command: &Command) -> Option<Group> {
        Some(match command {
            Command::Lots(_) => Group::Lots,
            Command::Network(_) => Group::Network,
            Command::Terrain(_) => Group::Terrain,
            Command::Ground(_) => Group::Ground,
            Command::Overlay(_) => Group::Overlay,
            Command::Economy(_) => Group::Economy,
            Command::Camera(_) => Group::Camera,
            Command::Ui(_) => Group::Ui,
            Command::Env(_) => Group::Env,
            Command::Audio(_) => Group::Audio,
            Command::Tool(_) => Group::Tool,
            Command::Cheat(_) => Group::Cheat,
            Command::Region(_) => Group::Region,
            Command::Resources(_) => Group::Resources,
            Command::Export(_) => Group::Export,
            Command::Storage(_) => Group::Storage,
            Command::Log(_) => Group::Log,
            Command::System { .. } => Group::System,
            Command::Rules(_) => Group::Rules,
            Command::WorldEdit(_) => Group::WorldEdit,
            Command::Job(_) => Group::Job,
            Command::Interface(_) => Group::Interface,
            Command::Batch(_) => return None,
        })
    }

    const fn name(self) -> &'static str {
        match self {
            Group::Lots => "lot",
            Group::Network => "network",
            Group::Terrain => "terrain",
            Group::Ground => "ground shape",
            Group::Overlay => "overlay",
            Group::Economy => "economy",
            Group::Camera => "camera",
            Group::Ui => "UI",
            Group::Env => "environment",
            Group::Audio => "audio",
            Group::Tool => "tool",
            Group::Cheat => "cheat",
            Group::Region => "region",
            Group::Resources => "resource",
            Group::Export => "export",
            Group::Storage => "storage",
            Group::Log => "log",
            Group::System => "system",
            Group::Rules => "rules",
            Group::WorldEdit => "world edit",
            Group::Job => "job",
            Group::Interface => "interface",
        }
    }

    /// How many commands of the group one mod may send in one frame.
    const fn per_frame(self) -> u32 {
        match self {
            Group::Lots => 1024,
            Group::Terrain | Group::Env | Group::Audio | Group::WorldEdit => 16,
            Group::Overlay => 32,
            Group::Economy | Group::Log => 64,
            Group::Network | Group::Ui | Group::Rules => 256,
            Group::Tool | Group::Export => 4,
            Group::Cheat => 8,
            Group::Region => 2,
            Group::Resources => 4096,
            // Interface messages have their own per-tick quota, refused with a receipt (`runtime::interfaces`).
            Group::Ground | Group::Camera | Group::Storage | Group::System | Group::Job | Group::Interface => u32::MAX,
        }
    }
}

/// What a command needs of the mod's manifest.
fn needs(command: &Command) -> Needs {
    match command {
        Command::Lots(LotCommand::SetZone { .. } | LotCommand::PlaceZoneCells { .. }) => {
            Needs::All(&[Capability::SimWrite])
        }
        Command::Lots(_) => Needs::All(&[Capability::Lots]),
        Command::Network(_) => Needs::All(&[Capability::Networks]),
        Command::Terrain(_) => Needs::All(&[Capability::Terrain, Capability::WorldWrite]),
        Command::Ground(_) | Command::Overlay(_) => Needs::All(&[Capability::Terrain]),
        // A ledger transaction moves the city's money as a deposit does: `funds`, not `sim-write`.
        Command::Economy(
            EconomyCommand::Deposit(_) | EconomyCommand::Withdraw(_) | EconomyCommand::PostLedger { .. },
        ) => Needs::All(&[Capability::Funds]),
        Command::Economy(_) => Needs::All(&[Capability::SimWrite]),
        Command::Camera(CameraCommand::SetShaderParam { .. } | CameraCommand::SetSunPath(_)) => {
            Needs::All(&[Capability::Shaders])
        }
        Command::Camera(CameraCommand::SetRenderHint(_)) => Needs::All(&[Capability::RenderHints]),
        Command::Camera(CameraCommand::SetCursorCapture(_)) => Needs::Any(&[Capability::Camera, Capability::Ui]),
        Command::Camera(_) => Needs::All(&[Capability::Camera]),
        Command::Ui(_) => Needs::All(&[Capability::Ui]),
        Command::Env(_) | Command::Region(_) => Needs::All(&[Capability::WorldWrite]),
        Command::Audio(_) => Needs::All(&[Capability::Audio]),
        Command::Tool(_) | Command::Cheat(CheatCommand::Register { .. }) => {
            Needs::Any(&[Capability::Ui, Capability::Input])
        }
        Command::Cheat(CheatCommand::Execute { .. }) => Needs::All(&[Capability::Cheats]),
        Command::Resources(_) => Needs::All(&[Capability::Resources]),
        Command::Export(_) => Needs::All(&[Capability::Export]),
        Command::Storage(_) => Needs::All(&[Capability::Persistence]),
        Command::Rules(_) => Needs::All(&[Capability::Rules]),
        Command::WorldEdit(_) => Needs::All(&[Capability::WorldWrite, Capability::WorldEditBulk]),
        // Only a long job's own store may send one; `route` refuses it from a hook call. An interface command needs
        // no capability: the manifest's `[[interfaces]]` say where it may go, checked when it is delivered.
        Command::Log(_) | Command::System { .. } | Command::Batch(_) | Command::Job(_) | Command::Interface(_) => {
            Needs::Nothing
        }
    }
}

/// How many commands of the group `command` belongs to one mod may send in one frame; `None` for a command that is
/// not counted.
#[must_use]
pub fn quota_per_frame(command: &Command) -> Option<u32> {
    Group::of(command).map(Group::per_frame).filter(|quota| *quota != u32::MAX)
}

/// What one mod used of its quotas.
#[derive(Clone, Debug, Default)]
pub(crate) struct Quota {
    /// The frame the counts belong to.
    frame: u64,
    used: [u32; GROUPS],
    /// Bytes exported this session.
    pub(super) exported: usize,
    /// Files exported this session.
    pub(super) exported_files: usize,
}

impl Quota {
    /// Counts one command of `group` in `frame`; `Err(true)` for the first one past the quota, `Err(false)` for the
    /// later ones.
    fn take(&mut self, frame: u64, group: Group) -> Result<(), bool> {
        if self.frame != frame {
            self.frame = frame;
            self.used = [0; GROUPS];
        }
        let used = &mut self.used[group as usize];
        *used = used.saturating_add(1);
        if *used <= group.per_frame() { Ok(()) } else { Err(*used == group.per_frame() + 1) }
    }
}

/// What the commands of one hook call share.
pub(crate) struct Call {
    hook: Option<Hook>,
    /// How many batches deep the current command is.
    depth: usize,
    /// Commands taken out of batches so far.
    batched: usize,
}

impl Call {
    pub(crate) fn new(hook: Option<Hook>) -> Call {
        Call { hook, depth: 0, batched: 0 }
    }
}

/// Applies one command of the mod, in queue order.
pub(super) fn apply(
    session: &mut Session,
    loaded: &mut LoadedMod,
    world: Option<&dyn WorldView>,
    call: &mut Call,
    command: Command,
    out: &mut Vec<Order>,
) {
    let command = match command {
        Command::Batch(commands) => return batch(session, loaded, world, call, commands, out),
        other => other,
    };
    let Some(group) = Group::of(&command) else { return };
    let name = group.name();
    match needs(&command) {
        Needs::Nothing => {}
        Needs::All(capabilities) => {
            if let Some(missing) = capabilities.iter().find(|capability| !loaded.allows(**capability)) {
                loaded.push_log(format!(
                    "the {name} command was dropped: the manifest does not list the capability \"{missing}\""
                ));
                return;
            }
        }
        Needs::Any(capabilities) => {
            if !capabilities.iter().any(|capability| loaded.allows(*capability)) {
                let list = capabilities.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(" nor ");
                loaded.push_log(format!(
                    "the {name} command was dropped: the manifest lists neither the capability {list}"
                ));
                return;
            }
        }
    }
    if let Err(first) = loaded.quota.take(frame_clock(session), group) {
        if first {
            loaded.push_log(format!(
                "more than {} {name} commands in one frame; the rest were dropped",
                group.per_frame()
            ));
        }
        return;
    }
    // The op id is taken only for a sender that listens to receipts, before `route` takes the command; a system
    // command makes its own receipt there.
    let op = (loaded.registration.subscribed.contains(Hook::CommandReceipt)
        && !matches!(command, Command::System { .. }))
    .then(|| command_op(&command));
    if let Err(why) = route(session, loaded, world, call, command, out) {
        if let (Some(op), Some(reason)) = (op, ReceiptReason::of_refusal(&why)) {
            push_receipt(loaded, CommandReceiptEvent::refused(SystemId(0), op, reason));
        }
        loaded.push_log(format!("the {name} command was dropped: {why}"));
    }
}

/// The commands of a batch, in order, within the nesting and total caps.
fn batch(
    session: &mut Session,
    loaded: &mut LoadedMod,
    world: Option<&dyn WorldView>,
    call: &mut Call,
    commands: Vec<Command>,
    out: &mut Vec<Order>,
) {
    if call.depth >= MAX_BATCH_DEPTH {
        loaded.push_log(format!("a batch nested deeper than {MAX_BATCH_DEPTH} was dropped"));
        return;
    }
    call.batched = call.batched.saturating_add(commands.len());
    if call.batched > MAX_BATCH_OPS {
        loaded.push_log(format!("a batch was dropped: over {MAX_BATCH_OPS} batched commands in one call"));
        return;
    }
    call.depth += 1;
    for command in commands {
        apply(session, loaded, world, call, command, out);
    }
    call.depth -= 1;
}

/// The most receipts a mod may have waiting for the next step; later ones only reach its log.
pub(crate) const MAX_PENDING_RECEIPTS: usize = 256;

/// Keeps the receipt of a refused command for delivery after the step, when the mod listens to `CommandReceipt`.
fn push_receipt(loaded: &mut LoadedMod, receipt: CommandReceiptEvent) {
    if loaded.registration.subscribed.contains(Hook::CommandReceipt) && loaded.receipts.len() < MAX_PENDING_RECEIPTS {
        loaded.receipts.push(receipt);
    }
}

/// Keeps the receipt of `command`, which is not a system command, refused for `reason` after the mod's call (by the
/// game), when the mod listens to `CommandReceipt`. The op id is taken only then.
pub(super) fn push_refusal(loaded: &mut LoadedMod, command: &Command, reason: ReceiptReason) {
    if loaded.registration.subscribed.contains(Hook::CommandReceipt) {
        push_receipt(loaded, CommandReceiptEvent::refused_command(command, reason));
    }
}

/// Queues a checked command for the game.
fn queue(loaded: &LoadedMod, out: &mut Vec<Order>, command: Command) -> Result<(), String> {
    out.push(Order::new(loaded.id.as_str(), command));
    Ok(())
}

/// The refusal of a command the game carries out only in live play, sent in a deterministic run: the mod is told
/// why, with the reason the capability matrix gives, and nothing reaches the game.
fn play_only() -> Result<(), String> {
    Err(support::LIVE_ONLY.to_owned())
}

/// A command past its capability and quota: its bounds, then where it goes.
fn route(
    session: &mut Session,
    loaded: &mut LoadedMod,
    world: Option<&dyn WorldView>,
    call: &mut Call,
    command: Command,
    out: &mut Vec<Order>,
) -> Result<(), String> {
    // A deterministic run's result must not depend on what these ask: they are refused there, with the reason.
    let live = session.timing == Timing::Play;
    match command {
        Command::Batch(_) => Ok(()),
        Command::Overlay(command) => session.domain.overlay(&loaded.id, command),
        Command::Audio(command) => {
            command.check()?;
            session.domain.suppress(&loaded.id, command)
        }
        Command::Export(command) => {
            command.check()?;
            let ExportCommand::WriteFile { name, bytes } = command;
            if live { session.domain.export(&loaded.id, &mut loaded.quota, &name, &bytes) } else { play_only() }
        }
        Command::Log(command) => {
            loaded.push_log(command.line().to_owned());
            Ok(())
        }
        Command::System { system, command, arguments } => {
            if !loaded.owned_systems.contains(&system) {
                push_receipt(loaded, CommandReceiptEvent::refused(system, command, ReceiptReason::NotOwned));
                return Err(format!("the mod does not own system {}", system.0));
            }
            let routed = Command::System { system, command, arguments };
            // The capability matrix says whether anything in this build handles system commands: when nothing does,
            // the sender hears so in a receipt instead of the command vanishing in the game.
            if let (_, Support::Rejected(why) | Support::DeclaredOnly(why)) = support::command_support(&routed) {
                push_receipt(loaded, CommandReceiptEvent::refused(system, command, ReceiptReason::NoHandler));
                return Err(why.to_owned());
            }
            queue(loaded, out, routed)
        }
        Command::Storage(command) => storage(session, loaded, world, command, out),
        Command::Economy(command) => economy(loaded, command, out),
        Command::Camera(command) => camera(session, loaded, world, command, out),
        Command::Ui(command) => ui(session, loaded, command),
        Command::Ground(command) => {
            match command {
                GroundCommand::SetShape { id, shape } => session.ground.set(&loaded.id, id, shape)?,
                GroundCommand::ClearShape { id } => session.ground.remove(&loaded.id, id),
                GroundCommand::ClearShapes => session.ground.release(&loaded.id),
            }
            Ok(())
        }
        Command::Network(command) => {
            command.check()?;
            let NetworkCommand::Drag { from, to, .. } = &command;
            inside(world, &[*from, *to])?;
            queue(loaded, out, Command::Network(command))
        }
        Command::Lots(command) => {
            command.check()?;
            lot_in_city(world, &command)?;
            queue(loaded, out, Command::Lots(command))
        }
        Command::Terrain(command) => {
            command.check()?;
            terrain_in_city(world, &command)?;
            queue(loaded, out, Command::Terrain(command))
        }
        Command::Env(command) => {
            command.check()?;
            if live { queue(loaded, out, Command::Env(command)) } else { play_only() }
        }
        Command::Region(command) => {
            command.check()?;
            if let RegionCommand::OpenCity { tile } = &command
                && tile.iter().any(|axis| *axis >= MAX_REGION_TILE)
            {
                return Err(format!("the region tile {tile:?} is outside the {MAX_REGION_TILE} tile region limit"));
            }
            if !live {
                return play_only();
            }
            match command {
                // The host does the file work from the frame's pump; the runtime keeps the request until then.
                RegionCommand::SpawnRegionJob { kind, source, out: target, payload } => {
                    if !loaded.registration.job_kinds.contains(&kind) {
                        return Err(format!("job kind {} was not declared", kind.0));
                    }
                    session.jobs.request_region(&loaded.id, kind, source, target, payload).map(|_| ())
                }
                other => queue(loaded, out, Command::Region(other)),
            }
        }
        Command::Cheat(command) => {
            command.check()?;
            match command {
                CheatCommand::Register { code, help } => session.ui.register_cheat(&loaded.id, code, help),
                execute @ CheatCommand::Execute { .. } => queue(loaded, out, Command::Cheat(execute)),
            }
        }
        Command::Resources(command) => {
            command.check()?;
            if matches!(command, ResourceCommand::PatchExemplar { .. }) && call.hook != Some(Hook::PluginsLoaded) {
                return Err("an exemplar can only be patched while the plugins load".to_owned());
            }
            queue(loaded, out, Command::Resources(command))
        }
        Command::Tool(command) => queue(loaded, out, Command::Tool(command)),
        Command::Rules(command) => {
            command.check()?;
            session.rules.apply(&loaded.id, &command);
            Ok(())
        }
        Command::WorldEdit(command) => {
            command.check()?;
            queue(loaded, out, Command::WorldEdit(command))
        }
        Command::Job(_) => Err("only a long job may send it, from its own store".to_owned()),
        Command::Interface(command) => {
            command.check()?;
            session.interfaces.send(&loaded.id, session.step, command)
        }
    }
}

fn economy(loaded: &mut LoadedMod, command: EconomyCommand, out: &mut Vec<Order>) -> Result<(), String> {
    command.check()?;
    let command = match command {
        EconomyCommand::SetTaxRate { zone, wealth, rate } => {
            let applied = avenue_mod_api::sim::clamp_tax_rate(rate)
                .ok_or_else(|| format!("the tax rate {rate} is not a number"))?;
            if applied != rate {
                loaded.push_log(format!("the tax rate {rate} was clamped to {applied}"));
            }
            EconomyCommand::SetTaxRate { zone, wealth, rate: applied }
        }
        EconomyCommand::SetFunding { department, pct } => {
            let applied = avenue_mod_api::sim::clamp_funding(pct);
            if applied != pct {
                loaded.push_log(format!("the funding {pct}% was clamped to {applied}%"));
            }
            EconomyCommand::SetFunding { department, pct: applied }
        }
        other => other,
    };
    queue(loaded, out, Command::Economy(command))
}

fn storage(
    session: &mut Session,
    loaded: &mut LoadedMod,
    world: Option<&dyn WorldView>,
    command: StorageCommand,
    out: &mut Vec<Order>,
) -> Result<(), String> {
    match command {
        StorageCommand::SetAttachment { bytes, .. } if bytes.len() > ATTACHMENT_BYTES => {
            Err(format!("an attachment of {} bytes is over the {ATTACHMENT_BYTES} byte cap", bytes.len()))
        }
        StorageCommand::SetAttachment { holder, name, bytes } => {
            let (kind, id) = loaded.attachment_slot(world, holder, &name)?;
            loaded.store.set(&name, kind, id, bytes)
        }
        StorageCommand::ClearAttachment { holder, name } => {
            let (kind, id) = loaded.attachment_slot(world, holder, &name)?;
            loaded.store.clear(&name, kind, id);
            Ok(())
        }
        // A deterministic run never saves by itself: its files must not depend on what a mod asks.
        StorageCommand::RequestAutoSave => {
            if session.timing == Timing::Play {
                queue(loaded, out, Command::Storage(StorageCommand::RequestAutoSave))
            } else {
                play_only()
            }
        }
    }
}

fn camera(
    session: &mut Session,
    loaded: &mut LoadedMod,
    world: Option<&dyn WorldView>,
    command: CameraCommand,
    out: &mut Vec<Order>,
) -> Result<(), String> {
    let Session { render_hints, visuals, ui, .. } = session;
    let not_a_number = "a camera command with a value that is not a number (or inverted target bounds)";
    match command {
        CameraCommand::SetMode(mode) => {
            visuals.camera_owner = mode.is_mod_camera().then(|| loaded.id.clone());
            queue(loaded, out, Command::Camera(CameraCommand::SetMode(mode)))
        }
        CameraCommand::SetPose(asked) if asked.is_finite() => {
            let pose = clamped_pose(loaded, asked);
            queue(loaded, out, Command::Camera(CameraCommand::SetPose(pose)))
        }
        CameraCommand::SetLens(lens) if lens.is_finite() => {
            queue(loaded, out, Command::Camera(CameraCommand::SetLens(lens)))
        }
        CameraCommand::SetLimits(limits) if limits.is_valid() => {
            queue(loaded, out, Command::Camera(CameraCommand::SetLimits(limits)))
        }
        CameraCommand::AnimateTo { pose, seconds } if pose.is_finite() => {
            let pose = clamped_pose(loaded, pose);
            let applied = avenue_mod_api::camera::clamp_animation_seconds(seconds)
                .ok_or_else(|| format!("the camera animation of {seconds} s is not a number"))?;
            if applied != seconds {
                loaded.push_log(format!("the camera animation of {seconds} s was clamped to {applied} s"));
            }
            queue(loaded, out, Command::Camera(CameraCommand::AnimateTo { pose, seconds: applied }))
        }
        CameraCommand::SetPose(_)
        | CameraCommand::SetLens(_)
        | CameraCommand::SetLimits(_)
        | CameraCommand::AnimateTo { .. } => Err(not_a_number.to_owned()),
        CameraCommand::SetShaderParam { slot, index, value } => {
            if !avenue_mod_api::camera::shader_param_ok(slot, index, value) {
                return Err(format!(
                    "the shader parameter {index} of slot {slot} ({value:?}) is out of range or not a number"
                ));
            }
            visuals.set_param(index, value, &loaded.id);
            Ok(())
        }
        CameraCommand::SetSunPath(None) => {
            visuals.set_sun_path(None, &loaded.id);
            Ok(())
        }
        CameraCommand::SetSunPath(Some(path)) => {
            let path = path.clamped().ok_or_else(|| "a sun path with a value that is not a number".to_owned())?;
            visuals.set_sun_path(Some(path), &loaded.id);
            Ok(())
        }
        CameraCommand::SetCursorCapture(on) => {
            ui.set_cursor_capture(&loaded.id, on);
            Ok(())
        }
        CameraCommand::SetRenderHint(asked) => {
            let hint = asked.clamped().ok_or_else(|| format!("the render hint {asked:?} is not a number"))?;
            if hint != asked {
                loaded.push_log(format!("the render hint {asked:?} was clamped to {hint:?}"));
            }
            render_hints.set(hint, loaded.id.clone());
            // The world may want the hint at once, before the game reads `Mods::render_hints`.
            let _ = world;
            queue(loaded, out, Command::Camera(CameraCommand::SetRenderHint(hint)))
        }
    }
}

fn ui(session: &mut Session, loaded: &mut LoadedMod, command: UiCommand) -> Result<(), String> {
    command.check()?;
    let ui = &mut session.ui;
    let id = &loaded.id;
    match command {
        UiCommand::RegisterPanel(panel) => ui.register_panel(id, panel),
        UiCommand::RegisterHud(hud) => ui.register_hud(id, hud),
        UiCommand::RegisterToolbarButton(button) => ui.register_toolbar_button(id, button),
        UiCommand::RegisterKeybinding(binding) => ui.register_keybinding(id, binding),
        UiCommand::SetPanelOpen { id: panel, open } => ui.set_panel_open(id, &panel, open),
        UiCommand::SetValue { panel_id, widget_id, value } => ui.update_widget(id, &panel_id, &widget_id, value),
        UiCommand::ShowToast { text, seconds } => {
            let applied = avenue_mod_api::ui::clamp_toast_seconds(seconds)
                .ok_or_else(|| format!("the toast of {seconds} s is not a number"))?;
            if applied != seconds {
                loaded.push_log(format!("the toast of {seconds} s was clamped to {applied} s"));
            }
            ui.push_toast(&loaded.id, &text, applied);
            Ok(())
        }
        UiCommand::SetSetting { key, value } => {
            let LoadedMod { values, schema, pins, .. } = &mut *loaded;
            let set = match pins.get(&key) {
                Some(pin) => Err(SettingError::Pinned { key: key.clone(), by: pin.holders() }),
                None => values.set(schema, &key, value),
            };
            set.map_err(|why| format!("SetSetting {key} was dropped: {why}"))?;
            loaded.refresh_shown();
            loaded.settings_dirty = true;
            session.revision += 1;
            Ok(())
        }
        widgets @ (UiCommand::SetWidgets { .. } | UiCommand::UpdateWidget { .. } | UiCommand::ClearWidgets { .. }) => {
            ui.apply_widgets(id, widgets)
        }
        UiCommand::RegisterKeyConfig { tgi } => ui.register_key_config(id, tgi),
        UiCommand::RegisterRegionButton { id: button, label, enabled } => {
            ui.register_region_button(id, RegionButtonSpec { id: button, label, enabled })
        }
        UiCommand::ShowConfirm { id: confirm, text } => {
            ui.push_confirm(id, ConfirmSpec { id: confirm, text });
            Ok(())
        }
        UiCommand::SetRegionProgress { id: task, done, total } => {
            ui.set_region_progress(id, RegionProgress { id: task, done, total })
        }
    }
}

/// The region tiles a command may name on each axis.
const MAX_REGION_TILE: u32 = 1024;

/// Both corners of a rectangle, or a cell, inside the city; with no city known, a cell is refused.
fn inside(world: Option<&dyn WorldView>, cells: &[CellXZ]) -> Result<(), String> {
    let Some(city) = world.map(WorldView::city_cells) else {
        return if cells.is_empty() { Ok(()) } else { Err("there is no city to place cells in".to_owned()) };
    };
    match cells.iter().find(|cell| !in_city(**cell, city)) {
        Some(cell) => Err(format!("the cell ({}, {}) is outside the city", cell.x, cell.z)),
        None => Ok(()),
    }
}

fn corners(rect: CellRect) -> [CellXZ; 2] {
    [CellXZ { x: rect.x0, z: rect.z0 }, CellXZ { x: rect.x1, z: rect.z1 }]
}

fn lot_in_city(world: Option<&dyn WorldView>, command: &LotCommand) -> Result<(), String> {
    match command {
        LotCommand::PlopLot { cell, .. } | LotCommand::SetHistorical { cell, .. } => inside(world, &[*cell]),
        LotCommand::Bulldoze { rect, .. } => inside(world, &corners(*rect)),
        LotCommand::SetZone { cell_x, cell_z, zone, .. } => {
            if avenue_mod_api::ZoneKind::from_index(*zone).is_none() {
                return Err(format!("{zone} names no zone"));
            }
            inside(world, &[CellXZ { x: *cell_x, z: *cell_z }])
        }
        LotCommand::PlaceZoneCells { cells, .. } => inside(world, cells),
        _ => Ok(()),
    }
}

fn terrain_in_city(world: Option<&dyn WorldView>, command: &TerrainCommand) -> Result<(), String> {
    match command {
        TerrainCommand::Flatten { rect, .. } | TerrainCommand::Smooth { rect, .. } => inside(world, &corners(*rect)),
        _ => Ok(()),
    }
}

/// A pose's zoom pulled into `avenue_mod_api::ZOOM_MULT` / `ZOOM_STAGES` (the caller checked it is finite), with a line in
/// the mod's log when that changed it.
fn clamped_pose(loaded: &mut LoadedMod, asked: avenue_mod_api::CameraPose) -> avenue_mod_api::CameraPose {
    let pose = asked.clamped().unwrap_or(asked);
    if pose != asked {
        loaded.push_log(format!(
            "the camera zoom (stage {:?}, x{}) was clamped to (stage {:?}, x{})",
            asked.zoom_stage, asked.zoom_mult, pose.zoom_stage, pose.zoom_mult
        ));
    }
    pose
}
