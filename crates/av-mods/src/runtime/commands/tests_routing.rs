//! The checks every mod command goes through in [`apply`]: the capability (all of a list, or any of a list), the
//! per-frame quota, the batch caps, then each command's own bounds and where it goes. Each test sends commands the
//! way a settled call does and reads what left as orders and what the mod's log says about the rest.

use avenue_mod_api::command::{MAX_BATCH_DEPTH, MAX_BATCH_OPS, MAX_LOG_BYTES};
use avenue_mod_api::support::{self, LIVE_ONLY, Support, command_support};
use avenue_mod_api::{
    CameraCommand, CameraMode, CameraPose, CellRect, CellXZ, CheatCommand, Command, Date, EconomyCommand, Edge,
    EnvCommand, ExportCommand, Holder, Hook, LogCommand, LotCommand, LotConfigId, Money, NetworkCommand, NetworkKind,
    ObjRef, OccupantKinds, PropertyEdit, RegionCommand, ResourceCommand, StorageCommand, SunPath, SystemId,
    TerrainBrush, TerrainCommand, Tgi, ToolCommand, ToolRef, ZoneType,
};
use avenue_mod_api::{
    CommandReceiptEvent, JobCommand, ReceiptReason, Rule, RuleCommand, RuleKind, UiCommand, WorldEditCommand,
};

use super::{Call, MAX_PENDING_RECEIPTS, apply, quota_per_frame};
use crate::id::ModId;
use crate::manifest::Capability;
use crate::runtime::ModKey;
use crate::runtime::attachments::holder_key;
use crate::runtime::limits::{ATTACHMENT_BYTES, Timing};
use crate::runtime::mods::{Instance, LoadedMod, Mods};
use crate::runtime::registration::Registration;
use crate::runtime::state::RunState;
use crate::screen::ModStatus;
use crate::world::{Order, WorldView};

/// A 64 x 64 city whose objects all have saved ids.
struct City;

impl WorldView for City {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(0)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        Some(object.raw())
    }
}

/// One running mod, `probe`, with the given capabilities.
struct Probe {
    mods: Mods,
    key: ModKey,
}

impl Probe {
    fn with(capabilities: &[Capability]) -> Probe {
        let mut mods = Mods::none();
        let mut loaded = LoadedMod::new(
            ModId::new("probe").expect("a valid id"),
            Instance::Content,
            Registration::default(),
            ModStatus::Loaded(RunState::Running),
            None,
        );
        loaded.capabilities = capabilities.iter().copied().collect();
        let key = mods.push_loaded(loaded);
        Probe { mods, key }
    }

    fn loaded(&mut self) -> &mut LoadedMod {
        self.mods.loaded.get_mut(self.key).expect("the mod")
    }

    /// The commands of one call of `hook`, applied in order; the commands that left as orders.
    fn call(&mut self, world: Option<&dyn WorldView>, hook: Option<Hook>, commands: Vec<Command>) -> Vec<Command> {
        let mut call = Call::new(hook);
        let mut out: Vec<Order> = Vec::new();
        let loaded = self.mods.loaded.get_mut(self.key).expect("the mod");
        for command in commands {
            apply(&mut self.mods.session, loaded, world, &mut call, command, &mut out);
        }
        assert!(out.iter().all(|order| order.owner == "probe"), "every order is the mod's own");
        out.into_iter().map(|order| order.command).collect()
    }

    /// A call of a plain sim hook in the city.
    fn send(&mut self, commands: Vec<Command>) -> Vec<Command> {
        self.call(Some(&City), Some(Hook::Tick), commands)
    }

    /// The mod's log, emptied.
    fn log(&mut self) -> Vec<String> {
        self.loaded().log.drain(..).collect()
    }
}

fn info(text: &str) -> Command {
    Command::Log(LogCommand::Info(text.to_owned()))
}

fn disarm() -> Command {
    Command::Tool(ToolCommand::Disarm)
}

fn plop(x: i32, z: i32) -> Command {
    Command::Lots(LotCommand::PlopLot { request: 1, lot: LotConfigId(9), cell: CellXZ { x, z }, facing: Edge::North })
}

fn dropped(group: &str, missing: Capability) -> String {
    format!("the {group} command was dropped: the manifest does not list the capability \"{missing}\"")
}

/// Behaviour: a log line needs no capability, is not an order for the game, and is kept in the mod's own log; a line
/// over [`MAX_LOG_BYTES`] is cut on a character boundary.
#[test]
fn a_log_line_needs_no_capability_and_stays_in_the_mods_log() {
    let mut probe = Probe::with(&[]);
    let long = format!("{}é", "a".repeat(MAX_LOG_BYTES - 1));
    let sent = probe.send(vec![info("hello"), Command::Log(LogCommand::Warn("careful".into())), info(&long)]);
    assert!(sent.is_empty());
    let log = probe.log();
    assert_eq!(log[..2], ["hello", "careful"]);
    assert_eq!(log[2], "a".repeat(MAX_LOG_BYTES - 1), "the two-byte character over the cap is left out whole");
}

/// Behaviour: no system command reaches the game while the capability matrix says nothing handles them: one to a
/// system the mod owns is refused with the matrix's reason, one to any other system with a line naming it, and a mod
/// listening to `CommandReceipt` keeps a typed receipt of each (`NoHandler`, `NotOwned`) for after the step.
/// Why: contract failure matrix row 1; an unsupported command returns a typed refusal instead of vanishing.
#[test]
fn a_system_command_is_refused_with_a_receipt_while_nothing_handles_it() {
    let mut probe = Probe::with(&[]);
    probe.loaded().owned_systems.push(SystemId(7));
    probe.loaded().registration.subscribed.insert(Hook::CommandReceipt);
    let own = Command::System { system: SystemId(7), command: 3, arguments: vec![1, 2] };
    let other = Command::System { system: SystemId(8), command: 4, arguments: vec![] };
    assert!(probe.send(vec![own, other]).is_empty());
    assert_eq!(
        probe.log(),
        [
            format!("the system command was dropped: {}", support::NO_SYSTEM),
            "the system command was dropped: the mod does not own system 8".to_owned(),
        ]
    );
    assert_eq!(
        probe.loaded().receipts,
        [
            CommandReceiptEvent::refused(SystemId(7), 3, ReceiptReason::NoHandler),
            CommandReceiptEvent::refused(SystemId(8), 4, ReceiptReason::NotOwned),
        ]
    );
}

/// Behaviour: a mod that does not listen to `CommandReceipt` keeps no receipt (its log still has the refusal), and a
/// listening mod keeps at most [`MAX_PENDING_RECEIPTS`] until they are delivered. Why: a receipt nobody reads must
/// not grow the mod's memory, and a flood of refused commands is bounded.
#[test]
fn receipts_are_kept_only_for_a_listener_and_bounded() {
    let mut deaf = Probe::with(&[]);
    assert!(deaf.send(vec![Command::System { system: SystemId(8), command: 1, arguments: vec![] }]).is_empty());
    assert!(deaf.loaded().receipts.is_empty());
    let mut flooded = Probe::with(&[]);
    flooded.loaded().registration.subscribed.insert(Hook::CommandReceipt);
    let many = (0..MAX_PENDING_RECEIPTS + 5)
        .map(|n| Command::System { system: SystemId(8), command: u32::try_from(n).expect("small"), arguments: vec![] })
        .collect();
    assert!(flooded.send(many).is_empty());
    assert_eq!(flooded.loaded().receipts.len(), MAX_PENDING_RECEIPTS);
}

/// Behaviour: a command that needs several capabilities is dropped when any one is missing, and the line names the
/// first one missing; a zoning command needs sim-write, not lots, and the other lot commands the reverse.
#[test]
fn a_command_that_needs_all_of_a_list_names_the_first_missing_capability() {
    let flatten =
        Command::Terrain(TerrainCommand::Flatten { rect: CellRect { x0: 0, z0: 0, x1: 3, z1: 3 }, height: 5.0 });
    let mut terrain_only = Probe::with(&[Capability::Terrain]);
    assert!(terrain_only.send(vec![flatten.clone()]).is_empty());
    assert_eq!(terrain_only.log(), [dropped("terrain", Capability::WorldWrite)]);
    let mut both = Probe::with(&[Capability::Terrain, Capability::WorldWrite]);
    assert_eq!(both.send(vec![flatten.clone()]), [flatten]);
    assert!(both.log().is_empty());

    let zone = Command::Lots(LotCommand::SetZone { cell_x: 1, cell_z: 1, zone: 1, historical: false });
    let mut lots = Probe::with(&[Capability::Lots]);
    assert_eq!(lots.send(vec![zone.clone(), plop(2, 2)]), [plop(2, 2)]);
    assert_eq!(lots.log(), [dropped("lot", Capability::SimWrite)]);
    let mut sim_write = Probe::with(&[Capability::SimWrite]);
    assert_eq!(sim_write.send(vec![zone.clone(), plop(2, 2)]), [zone]);
    assert_eq!(sim_write.log(), [dropped("lot", Capability::Lots)]);
}

/// Behaviour: a tool command needs either the UI or the input capability; with neither, the line lists both. Running
/// a cheat needs the cheats capability even when the mod may register one.
#[test]
fn a_command_that_needs_any_of_a_list_passes_with_one_of_them() {
    let arm = Command::Tool(ToolCommand::Arm(ToolRef::Query));
    let mut none = Probe::with(&[]);
    assert!(none.send(vec![arm.clone()]).is_empty());
    assert_eq!(
        none.log(),
        ["the tool command was dropped: the manifest lists neither the capability \"ui\" nor \"input\""]
    );
    for capability in [Capability::Ui, Capability::Input] {
        let mut one = Probe::with(&[capability]);
        assert_eq!(one.send(vec![arm.clone()]), std::slice::from_ref(&arm), "{capability}");
    }

    let execute = Command::Cheat(CheatCommand::Execute { line: "weaknesspays".into() });
    let mut input = Probe::with(&[Capability::Input, Capability::Ui]);
    assert!(input.send(vec![execute.clone()]).is_empty());
    assert_eq!(input.log(), [dropped("cheat", Capability::Cheats)]);
    let mut cheats = Probe::with(&[Capability::Cheats]);
    assert_eq!(cheats.send(vec![execute.clone()]), [execute]);
    let blank = Command::Cheat(CheatCommand::Execute { line: "  ".into() });
    assert!(cheats.send(vec![blank]).is_empty(), "a blank cheat line is refused by its own check");
    assert_eq!(cheats.log().len(), 1);
}

/// Behaviour: each group has its own per-frame quota; past it the rest of the frame's commands of that group are
/// dropped with one line (not one per command), other groups are not touched, and the next frame starts again.
#[test]
fn a_groups_quota_drops_the_rest_of_the_frame_with_one_line() {
    assert_eq!(quota_per_frame(&disarm()), Some(4));
    assert_eq!(quota_per_frame(&Command::Storage(StorageCommand::RequestAutoSave)), None, "storage is not counted");
    assert_eq!(quota_per_frame(&Command::Batch(vec![disarm()])), None, "a batch is counted by its commands");

    let mut probe = Probe::with(&[Capability::Input]);
    assert_eq!(probe.mods.session.timing, Timing::Deterministic, "a deterministic run's frame is its step");
    let mut commands = vec![disarm(); 6];
    commands.push(info("still here"));
    assert_eq!(probe.send(commands).len(), 4);
    assert_eq!(probe.log(), ["more than 4 tool commands in one frame; the rest were dropped", "still here"]);
    assert!(probe.send(vec![disarm()]).is_empty(), "the frame's quota is spent across calls");
    assert!(probe.log().is_empty(), "the line is said once per frame");
    probe.mods.session.step += 1;
    assert_eq!(probe.send(vec![disarm(); 4]).len(), 4, "the next frame has a fresh quota");
    assert!(probe.log().is_empty());
}

/// Behaviour: a batch's commands are applied in order like loose ones, but a batch nested deeper than
/// [`MAX_BATCH_DEPTH`] is dropped whole while the levels above it still run.
#[test]
fn a_batch_nested_too_deep_is_dropped_and_the_levels_above_run() {
    assert_eq!(MAX_BATCH_DEPTH, 2);
    let mut probe = Probe::with(&[]);
    let nested = Command::Batch(vec![
        info("one"),
        Command::Batch(vec![info("two"), Command::Batch(vec![info("three")]), info("four")]),
        info("five"),
    ]);
    probe.send(vec![nested]);
    assert_eq!(probe.log(), ["one", "two", "a batch nested deeper than 2 was dropped", "four", "five"]);
}

/// Behaviour: one call may take at most [`MAX_BATCH_OPS`] commands out of batches; the batch that goes past the cap
/// is dropped whole, and the count starts again with the next call.
#[test]
fn one_call_takes_at_most_the_batch_cap_out_of_batches() {
    let mut probe = Probe::with(&[Capability::Persistence]);
    probe.mods.session.timing = Timing::Play;
    let save = Command::Storage(StorageCommand::RequestAutoSave);
    let full = Command::Batch(vec![save.clone(); MAX_BATCH_OPS]);
    let sent = probe.send(vec![full.clone(), Command::Batch(vec![save.clone()]), save.clone()]);
    assert_eq!(sent.len(), MAX_BATCH_OPS + 1, "the batch past the cap is dropped, a loose command is not");
    assert_eq!(probe.log(), [format!("a batch was dropped: over {MAX_BATCH_OPS} batched commands in one call")]);
    assert_eq!(probe.send(vec![Command::Batch(vec![save; MAX_BATCH_OPS + 1])]).len(), 0, "too big alone");
    assert_eq!(probe.log().len(), 1);
    assert_eq!(probe.send(vec![full]).len(), MAX_BATCH_OPS, "a new call has the whole cap again");
}

/// Behaviour: a region tile is bounded on each axis by the region limit; inside it, opening a city or saving goes to
/// the game in play. A deterministic run, whose result must not depend on them, does not carry out the region,
/// environment, autosave and export commands: each is refused with a line giving the reason the capability matrix
/// gives for it, never dropped without a word.
#[test]
fn live_only_commands_are_refused_with_the_matrix_reason_in_a_deterministic_run() {
    let mut probe = Probe::with(&[Capability::WorldWrite, Capability::Persistence, Capability::Export]);
    let far = Command::Region(RegionCommand::OpenCity { tile: [3, 1024] });
    assert!(probe.send(vec![far.clone()]).is_empty());
    assert_eq!(
        probe.log(),
        ["the region command was dropped: the region tile [3, 1024] is outside the 1024 tile region limit"]
    );
    let live = vec![
        Command::Region(RegionCommand::OpenCity { tile: [1023, 0] }),
        Command::Env(EnvCommand::SetPaused(true)),
        Command::Storage(StorageCommand::RequestAutoSave),
        Command::Export(ExportCommand::WriteFile { name: "out.csv".into(), bytes: vec![1] }),
    ];
    let expected: Vec<String> = live
        .iter()
        .zip(["region", "environment", "storage", "export"])
        .map(|(command, group)| {
            let (name, support) = command_support(command);
            let Support::Mode { play: true, deterministic: false, why, .. } = support else {
                panic!("{name} is classified {support:?}, not live play only");
            };
            format!("the {group} command was dropped: {why}")
        })
        .collect();
    assert!(probe.send(live.clone()).is_empty(), "nothing leaves a deterministic run");
    assert_eq!(probe.log(), expected, "each refusal names the matrix reason");
    let bad_speed = Command::Env(EnvCommand::SetSimSpeed(0));
    assert!(probe.send(vec![bad_speed]).is_empty());
    let log = probe.log();
    assert_eq!(log.len(), 1, "an environment command is checked before it is refused");
    assert!(!log[0].ends_with(LIVE_ONLY), "the bounds come first: {}", log[0]);

    let mut playing = Probe::with(&[Capability::WorldWrite, Capability::Persistence, Capability::Export]);
    playing.mods.session.timing = Timing::Play;
    assert_eq!(playing.send(live.clone()), live[..3], "an export is written by the host, not sent to the game");
    assert_eq!(playing.log(), ["the export command was dropped: there is no user folder"], "the export was tried");
}

/// Behaviour: the cells a lot command names must be inside the city, each corner of a rectangle too; with no city
/// open, a command that names a cell is refused, and one that names none is not.
#[test]
fn a_lot_command_must_name_cells_inside_the_city() {
    let mut probe = Probe::with(&[Capability::Lots, Capability::SimWrite]);
    let kinds = OccupantKinds::ALL;
    let inside = Command::Lots(LotCommand::Bulldoze { rect: CellRect { x0: 0, z0: 0, x1: 63, z1: 63 }, kinds });
    let past = Command::Lots(LotCommand::Bulldoze { rect: CellRect { x0: 10, z0: 10, x1: 64, z1: 12 }, kinds });
    let historical = Command::Lots(LotCommand::SetHistorical { cell: CellXZ { x: -1, z: 5 }, historical: true });
    let no_zone = Command::Lots(LotCommand::SetZone { cell_x: 1, cell_z: 1, zone: 99, historical: false });
    let sent = probe.send(vec![plop(63, 0), plop(64, 0), inside.clone(), past, historical, no_zone]);
    assert_eq!(sent, [plop(63, 0), inside]);
    assert_eq!(
        probe.log(),
        [
            "the lot command was dropped: the cell (64, 0) is outside the city",
            "the lot command was dropped: the cell (64, 12) is outside the city",
            "the lot command was dropped: the cell (-1, 5) is outside the city",
            "the lot command was dropped: 99 names no zone",
        ]
    );

    let prop = Command::Lots(LotCommand::PlaceProp {
        request: 1,
        prop: Tgi { type_id: 1, group_id: 2, instance_id: 3 },
        position: [1.0, 2.0, 3.0],
        rotation: 0,
    });
    assert_eq!(probe.call(None, Some(Hook::Tick), vec![plop(1, 1), prop.clone()]), [prop]);
    assert_eq!(probe.log(), ["the lot command was dropped: there is no city to place cells in"]);
}

/// Behaviour: a flatten or smooth rectangle and a network drag must lie inside the city; a brush stroke is placed in
/// world units and is not cell-checked.
#[test]
fn terrain_and_network_commands_are_bounded_by_the_city() {
    let mut probe = Probe::with(&[Capability::Terrain, Capability::WorldWrite, Capability::Networks]);
    let smooth =
        |x1| Command::Terrain(TerrainCommand::Smooth { rect: CellRect { x0: 0, z0: 0, x1, z1: 1 }, strength: 0.5 });
    let brush = Command::Terrain(TerrainCommand::ApplyBrush {
        brush: TerrainBrush::Raise,
        center: [9000.0, 9000.0],
        radius: 10.0,
        strength: 0.5,
    });
    let drag = |to| Command::Network(NetworkCommand::Drag { kind: NetworkKind::Road, from: CellXZ { x: 0, z: 0 }, to });
    let road = drag(CellXZ { x: 5, z: 0 });
    let sent = probe.send(vec![smooth(63), smooth(70), brush.clone(), road.clone(), drag(CellXZ { x: 0, z: 64 })]);
    assert_eq!(sent, [smooth(63), brush.clone(), road.clone()]);
    assert_eq!(
        probe.log(),
        [
            "the terrain command was dropped: the cell (70, 1) is outside the city",
            "the network command was dropped: the cell (0, 64) is outside the city",
        ]
    );
    assert_eq!(probe.call(None, Some(Hook::Tick), vec![brush.clone(), road]), [brush]);
    assert_eq!(probe.log(), ["the network command was dropped: there is no city to place cells in"]);
}

/// Behaviour: an attachment over [`ATTACHMENT_BYTES`] is refused before anything else; an attachment the mod did not
/// declare cannot be set or cleared; a declared one needs a world to find its holder, and clearing it removes what
/// was set.
#[test]
fn attachments_are_capped_declared_and_cleared_through_storage() {
    let mut probe = Probe::with(&[Capability::Persistence]);
    let set = |bytes: Vec<u8>| {
        Command::Storage(StorageCommand::SetAttachment { holder: Holder::City, name: "note".into(), bytes })
    };
    let clear = || Command::Storage(StorageCommand::ClearAttachment { holder: Holder::City, name: "note".into() });
    probe.send(vec![set(vec![0; ATTACHMENT_BYTES + 1]), clear()]);
    assert_eq!(
        probe.log(),
        [
            format!(
                "the storage command was dropped: an attachment of {} bytes is over the {ATTACHMENT_BYTES} byte cap",
                ATTACHMENT_BYTES + 1
            ),
            "the storage command was dropped: the attachment note was not declared; the command was dropped".to_owned(),
        ]
    );

    probe.loaded().registration.attachments.push(("bytes".into(), "note".into()));
    let (kind, id) = holder_key(&City, Holder::City).expect("the city has a key");
    probe.send(vec![set(vec![4, 2])]);
    assert_eq!(probe.loaded().store.get("note", kind, id), Some(&[4u8, 2][..]));
    probe.call(None, Some(Hook::Tick), vec![clear()]);
    assert_eq!(
        probe.log(),
        ["the storage command was dropped: the attachment note was set with no world; the command was dropped"]
    );
    assert!(probe.loaded().store.get("note", kind, id).is_some(), "a refused clear leaves the value");
    probe.send(vec![clear()]);
    assert_eq!(probe.loaded().store.get("note", kind, id), None);
    assert!(probe.log().is_empty());
}

/// Behaviour: a sun path is pulled into its ranges and kept by the host, and `SetSunPath(None)` gives the game's own
/// path back; a pose that is not a number is refused, a zoom out of range is clamped with a line, and taking the
/// free camera makes the mod its owner.
#[test]
fn camera_commands_are_clamped_refused_or_kept_by_the_host() {
    let mut probe = Probe::with(&[Capability::Camera, Capability::Shaders]);
    let path = SunPath {
        sunrise: -3.0,
        noon: 12.0,
        sunset: 30.0,
        twilight_hours: 1.0,
        peak_elevation_deg: 60.0,
        rise_heading_deg: 450.0,
    };
    assert!(probe.send(vec![Command::Camera(CameraCommand::SetSunPath(Some(path)))]).is_empty());
    let kept = probe.mods.sun_path().expect("the path is kept");
    assert_eq!((kept.sunrise, kept.sunset, kept.rise_heading_deg), (0.0, 24.0, 90.0));
    probe.send(vec![Command::Camera(CameraCommand::SetSunPath(None))]);
    assert_eq!(probe.mods.sun_path(), None);
    let nan_path = SunPath { noon: f32::NAN, ..path };
    probe.send(vec![Command::Camera(CameraCommand::SetSunPath(Some(nan_path)))]);
    assert_eq!(probe.log(), ["the camera command was dropped: a sun path with a value that is not a number"]);
    assert_eq!(probe.mods.sun_path(), None);

    let nan = CameraPose { yaw: f32::NAN, ..CameraPose::DEFAULT };
    assert!(probe.send(vec![Command::Camera(CameraCommand::SetPose(nan))]).is_empty());
    assert_eq!(
        probe.log(),
        [
            "the camera command was dropped: a camera command with a value that is not a number (or inverted target bounds)"
        ]
    );
    let far = CameraPose { zoom_mult: 1.0e6, ..CameraPose::DEFAULT };
    let sent = probe.send(vec![Command::Camera(CameraCommand::SetPose(far))]);
    let [Command::Camera(CameraCommand::SetPose(applied))] = sent.as_slice() else { panic!("{sent:?}") };
    assert_eq!(*applied, far.clamped().expect("finite"));
    assert!(applied.zoom_mult < far.zoom_mult);
    assert_eq!(probe.log().len(), 1, "the clamp is said");

    assert_eq!(probe.mods.camera_owner(), None);
    probe.send(vec![Command::Camera(CameraCommand::SetMode(CameraMode::Free))]);
    assert_eq!(probe.mods.camera_owner().map(ModId::as_str), Some("probe"));
    probe.send(vec![Command::Camera(CameraCommand::SetMode(CameraMode::Classic))]);
    assert_eq!(probe.mods.camera_owner(), None, "the game's camera has no mod owner");
}

/// Behaviour: a tax rate is pulled into its range with a line and the clamped rate is what the game gets; a rate
/// that is not a number is refused; funding over its top is pulled down; a bond must be positive.
#[test]
fn economy_values_are_clamped_or_refused_before_they_go_out() {
    let mut probe = Probe::with(&[Capability::SimWrite]);
    let sent = probe.send(vec![
        Command::Economy(EconomyCommand::SetTaxRate { zone: 1, wealth: 2, rate: 25.0 }),
        Command::Economy(EconomyCommand::SetTaxRate { zone: 1, wealth: 2, rate: f32::NAN }),
        Command::Economy(EconomyCommand::SetFunding { department: 3, pct: 500 }),
        Command::Economy(EconomyCommand::SetFunding { department: 3, pct: 80 }),
        Command::Economy(EconomyCommand::IssueBond { amount: Money(0) }),
    ]);
    assert_eq!(
        sent,
        [
            Command::Economy(EconomyCommand::SetTaxRate { zone: 1, wealth: 2, rate: 20.0 }),
            Command::Economy(EconomyCommand::SetFunding { department: 3, pct: 120 }),
            Command::Economy(EconomyCommand::SetFunding { department: 3, pct: 80 }),
        ]
    );
    let log = probe.log();
    assert_eq!(log[0], "the tax rate 25 was clamped to 20");
    assert!(log[1].starts_with("the economy command was dropped: the tax rate NaN is not a number"), "{}", log[1]);
    assert_eq!(log[2], "the funding 500% was clamped to 120%");
    assert_eq!(log[3], "the economy command was dropped: a bond must be positive");
    assert_eq!(log.len(), 4);
}

/// Behaviour: an exemplar can be patched only from the `PluginsLoaded` call, when the game has not read it yet.
#[test]
fn an_exemplar_is_patched_only_while_the_plugins_load() {
    let mut probe = Probe::with(&[Capability::Resources]);
    let patch = Command::Resources(ResourceCommand::PatchExemplar {
        target: Tgi { type_id: 0x6534_284A, group_id: 1, instance_id: 2 },
        edits: vec![PropertyEdit { property: 0x20, value: None }],
    });
    assert!(probe.send(vec![patch.clone()]).is_empty());
    assert_eq!(
        probe.log(),
        ["the resource command was dropped: an exemplar can only be patched while the plugins load"]
    );
    assert!(probe.call(None, None, vec![patch.clone()]).is_empty(), "nor from a part's call");
    probe.log();
    assert_eq!(probe.call(Some(&City), Some(Hook::PluginsLoaded), vec![patch.clone()]), [patch]);
    assert!(probe.log().is_empty());
}

/// Behaviour: a rule command needs the `rules` capability; a taken one is kept by the host as the mod's rule (no
/// order leaves for the game), and a rule out of its bounds is dropped with the reason.
/// Why: the engine reads rules from one merged snapshot, never from a command queue.
#[test]
fn a_rule_needs_the_rules_capability_and_is_kept_by_the_host() {
    let set = Command::Rules(RuleCommand::Set(Rule::FerryMinClearance(12.0)));
    let mut without = Probe::with(&[]);
    assert!(without.send(vec![set.clone()]).is_empty());
    assert_eq!(without.log(), [dropped("rules", Capability::Rules)]);
    assert!(without.mods.session.rules.of(&ModId::new("probe").expect("id")).is_none());

    let mut probe = Probe::with(&[Capability::Rules]);
    assert!(probe.send(vec![set]).is_empty(), "a rule is no order for the game");
    assert!(probe.log().is_empty());
    let own = probe.mods.session.rules.of(&ModId::new("probe").expect("id")).cloned().expect("kept");
    assert_eq!(own.get(RuleKind::FerryMinClearance), Some(&Rule::FerryMinClearance(12.0)));
    let bad = Command::Rules(RuleCommand::Set(Rule::FerryMinClearance(f32::NAN)));
    assert!(probe.send(vec![bad]).is_empty());
    assert_eq!(probe.log().len(), 1);
    probe.send(vec![Command::Rules(RuleCommand::ResetAll)]);
    assert!(probe.mods.session.rules.of(&ModId::new("probe").expect("id")).is_none());
}

/// Behaviour: a bulk world edit needs both `world-write` and `world-edit-bulk`, and leaves as an order; a city name
/// out of bounds is dropped.
#[test]
fn a_world_edit_needs_world_write_and_bulk() {
    let begin = Command::WorldEdit(WorldEditCommand::BeginBulk);
    let mut half = Probe::with(&[Capability::WorldWrite]);
    assert!(half.send(vec![begin.clone()]).is_empty());
    assert_eq!(half.log(), [dropped("world edit", Capability::WorldEditBulk)]);
    let mut probe = Probe::with(&[Capability::WorldWrite, Capability::WorldEditBulk]);
    let found = |name: &str| {
        Command::WorldEdit(WorldEditCommand::FoundCity {
            name: name.to_owned(),
            funds: Money(10),
            date: Date::default(),
        })
    };
    assert_eq!(probe.send(vec![begin.clone(), found("A"), found("")]), [begin, found("A")]);
    assert_eq!(probe.log().len(), 1, "the empty name is dropped");
}

/// Behaviour: a job command sent from a hook call is dropped: only a long job's own store may send one.
#[test]
fn a_job_command_from_a_hook_is_dropped() {
    let mut probe = Probe::with(&Capability::ALL);
    assert!(probe.send(vec![Command::Job(JobCommand::Cancel)]).is_empty());
    let log = probe.log();
    assert_eq!(log.len(), 1);
    assert!(log[0].starts_with("the job command was dropped"), "{}", log[0]);
}

/// Behaviour: the API 1.1 economy and environment commands keep their capability and bounds: a negative line item
/// and an impossible date are dropped; the environment ones leave only in live play.
#[test]
fn the_1_1_economy_and_environment_commands_are_checked() {
    let mut probe = Probe::with(&[Capability::SimWrite, Capability::WorldWrite]);
    probe.mods.session.timing = Timing::Play;
    let remove = Command::Economy(EconomyCommand::RemoveLineItem { department: 1, item: 2 });
    let negative =
        Command::Economy(EconomyCommand::SetLineItemFullExpenses { department: 1, item: 2, amount: Money(-1) });
    let date = Command::Env(EnvCommand::SetDate { year: 2001, month: 2, day: 28 });
    let not_a_date = Command::Env(EnvCommand::SetDate { year: 2001, month: 2, day: 29 });
    let step = Command::Env(EnvCommand::StepTimePassage);
    let sent = probe.send(vec![remove.clone(), negative, date.clone(), not_a_date, step.clone()]);
    assert_eq!(sent, [remove, date.clone(), step]);
    assert_eq!(probe.log().len(), 2);
    probe.mods.session.timing = Timing::Deterministic;
    assert!(probe.send(vec![date]).is_empty(), "a deterministic run keeps its own calendar");
    assert_eq!(probe.log(), [format!("the environment command was dropped: {LIVE_ONLY}")]);
    let mut without = Probe::with(&[]);
    assert!(without.send(vec![Command::Env(EnvCommand::StepTimePassage)]).is_empty());
    assert_eq!(without.log(), [dropped("environment", Capability::WorldWrite)]);
}

/// Behaviour: the API 1.1 UI commands land in the UI state under the mod: a key configuration, a region button
/// (replaced by id), a confirmation and a region progress; a progress past its total is dropped.
#[test]
fn the_1_1_ui_commands_land_in_the_ui_state() {
    let mut probe = Probe::with(&[Capability::Ui]);
    let tgi = Tgi { type_id: 1, group_id: 2, instance_id: 3 };
    let button = |label: &str| {
        Command::Ui(UiCommand::RegisterRegionButton { id: "go".into(), label: label.into(), enabled: true })
    };
    let sent = probe.send(vec![
        Command::Ui(UiCommand::RegisterKeyConfig { tgi }),
        button("First"),
        button("Second"),
        Command::Ui(UiCommand::ShowConfirm { id: "ask".into(), text: "Sure?".into() }),
        Command::Ui(UiCommand::SetRegionProgress { id: "job".into(), done: 1, total: 4 }),
        Command::Ui(UiCommand::SetRegionProgress { id: "job".into(), done: 5, total: 4 }),
    ]);
    assert!(sent.is_empty());
    assert_eq!(probe.log().len(), 1, "the progress past its total");
    let ui = probe.mods.ui_state();
    assert_eq!(ui.key_configs().iter().map(|entry| entry.spec).collect::<Vec<_>>(), [tgi]);
    let buttons = ui.region_buttons();
    assert_eq!(buttons.len(), 1);
    assert_eq!((buttons[0].spec.label.as_str(), buttons[0].owner.as_str()), ("Second", "probe"));
    assert_eq!(ui.pending_confirms()[0].spec.text, "Sure?");
    assert_eq!((ui.region_progress()[0].spec.done, ui.region_progress()[0].spec.total), (1, 4));
    let mut without = Probe::with(&[]);
    assert!(without.send(vec![Command::Ui(UiCommand::RegisterKeyConfig { tgi })]).is_empty());
    assert_eq!(without.log(), [dropped("UI", Capability::Ui)]);
}

/// Behaviour: what a mod registered on the region screen goes with it.
#[test]
fn a_released_mod_takes_its_region_ui_with_it() {
    let mut probe = Probe::with(&[Capability::Ui]);
    probe.send(vec![
        Command::Ui(UiCommand::RegisterRegionButton { id: "go".into(), label: "Go".into(), enabled: false }),
        Command::Ui(UiCommand::ShowConfirm { id: "ask".into(), text: "Sure?".into() }),
        Command::Ui(UiCommand::SetRegionProgress { id: "job".into(), done: 0, total: 1 }),
        Command::Ui(UiCommand::RegisterKeyConfig { tgi: Tgi::default() }),
    ]);
    let id = ModId::new("probe").expect("id");
    assert!(probe.mods.session.ui.release(&id));
    let ui = probe.mods.ui_state();
    assert!(ui.region_buttons().is_empty() && ui.pending_confirms().is_empty());
    assert!(ui.region_progress().is_empty() && ui.key_configs().is_empty());
}

/// Behaviour: every 1.1 command group has its own name and a per-frame quota (a job command is not counted).
#[test]
fn the_1_1_command_groups_have_quotas() {
    assert_eq!(quota_per_frame(&Command::Rules(RuleCommand::ResetAll)), Some(256));
    assert_eq!(quota_per_frame(&Command::WorldEdit(WorldEditCommand::EndBulk)), Some(16));
    assert_eq!(quota_per_frame(&Command::Job(JobCommand::Cancel)), None);
}
