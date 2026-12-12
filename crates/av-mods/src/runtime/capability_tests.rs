//! Capabilities fail closed: a load holds only what its manifest lists, and a hook that needs one is dropped
//! without it.

use std::io::Write;
use std::path::Path;

use avenue_mod_api::{CameraLens, CellXZ, Command, Date, Hook, Money, MonthEvent, ObjRef, Wire, ZoneType};
use zip::write::SimpleFileOptions;

use super::limits::{Timing, run_inline};
use super::mods::{Instance, LoadOptions, LoadedMod, Mods, check_declarations};
use super::registration::Registration;
use super::state::RunState;
use crate::choices::{ChoiceStore, Choices};
use crate::id::ModId;
use crate::manifest::{Capability, Manifest};
use crate::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use crate::paths::ModPaths;
use crate::screen::ModStatus;
use crate::world::{Order, WorldView};
use avenue_mod_api::{CameraCommand, EconomyCommand};

const GATED: [(Hook, Capability); 4] = [
    (Hook::Key, Capability::Input),
    (Hook::MouseInput, Capability::Input),
    (Hook::CameraInput, Capability::Camera),
    (Hook::TrafficFrame, Capability::Traffic),
];

fn manifest(capabilities: &str) -> Manifest {
    let text = "id = \"m\"\nname = \"m\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n";
    Manifest::parse(&format!("{text}{capabilities}")).expect("it parses")
}

fn load(manifest: &Manifest) -> LoadedMod {
    let mut registration = Registration::default();
    for (hook, _) in GATED {
        registration.subscribed.insert(hook);
    }
    registration.subscribed.insert(Hook::Tick);
    let status = ModStatus::Loaded(RunState::Running);
    let id = ModId::new("m").expect("valid");
    let mut loaded = LoadedMod::new(id, Instance::Content, registration, status, None);
    loaded.capabilities = manifest.effective_capabilities().into_iter().collect();
    loaded
}

#[test]
fn a_new_load_holds_no_capability() {
    let status = ModStatus::Loaded(RunState::Running);
    let id = ModId::new("m").expect("valid");
    let loaded = LoadedMod::new(id, Instance::Content, Registration::default(), status, None);
    assert!(Capability::ALL.iter().all(|capability| !loaded.allows(*capability)));
}

#[test]
fn input_camera_and_traffic_hooks_are_dropped_without_their_capability() {
    let manifest = manifest("");
    let mut loaded = load(&manifest);
    let mut problems = Vec::new();
    check_declarations(&mut loaded, &manifest, &mut problems, &mut Vec::new());
    assert!(loaded.registration.subscribed.contains(Hook::Tick));
    for (hook, capability) in GATED {
        assert!(!loaded.registration.subscribed.contains(hook), "{}", hook.name());
        let wanted = format!("the hook {} needs the capability \"{capability}\"", hook.name());
        assert!(problems.iter().any(|problem| problem.to_string().contains(&wanted)), "{problems:?}");
    }
}

#[test]
fn each_capability_keeps_only_its_own_hooks() {
    for listed in [Capability::Input, Capability::Camera, Capability::Traffic] {
        let manifest = manifest(&format!("capabilities = [\"{listed}\"]\n"));
        let mut loaded = load(&manifest);
        check_declarations(&mut loaded, &manifest, &mut Vec::new(), &mut Vec::new());
        for (hook, capability) in GATED {
            assert_eq!(loaded.registration.subscribed.contains(hook), capability == listed, "{}", hook.name());
        }
    }
}

// ---- the real loader with a real wasm guest ----------------------------------------------------------------

struct World;

impl WorldView for World {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(1_000)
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

const LENS: CameraLens = CameraLens { fov_y_deg: 60.0, near: 1.0, far: 1000.0 };

/// The three gated commands the guest sends on every month: a funds, a sim-write and a camera command.
fn gated_commands() -> [Command; 3] {
    [
        Command::Economy(EconomyCommand::Deposit(Money(5))),
        Command::Economy(EconomyCommand::SetOrdinance { id: 0x42, enabled: true }),
        Command::Camera(CameraCommand::SetLens(LENS)),
    ]
}

/// A guest that subscribes to `Month` and to the four hooks the `input`, `camera` and `traffic` capabilities
/// guard, and sends `commands` on every call.
fn guest(commands: &[Command]) -> String {
    let mut data = String::new();
    let mut calls = String::new();
    for (index, command) in commands.iter().enumerate() {
        let mut bytes = Vec::new();
        command.encode(&mut bytes);
        let offset = 4096 + index * 256;
        let escaped: String = bytes.iter().map(|byte| format!("\\{byte:02x}")).collect();
        data.push_str(&format!("(data (i32.const {offset}) \"{escaped}\")\n"));
        calls.push_str(&format!("(call $command (i32.const {offset}) (i32.const {}))\n", bytes.len()));
    }
    format!(
        r#"(module
  (import "host" "command" (func $command (param i32 i32)))
  (import "host" "subscribe" (func $subscribe (param i32)))
  (import "host" "share" (func $share (param f32)))
  (memory (export "memory") 1)
  {data}
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const {api}))
  (func (export "mod_register")
    (call $subscribe (i32.const {month}))
    (call $subscribe (i32.const {key}))
    (call $subscribe (i32.const {mouse}))
    (call $subscribe (i32.const {camera}))
    (call $subscribe (i32.const {traffic}))
    (call $share (f32.const 0.01)))
  (func (export "mod_call") (param i32 i32 i32) (result i64) {calls} (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#,
        api = avenue_mod_api::API.packed(),
        month = Hook::Month as u32,
        key = Hook::Key as u32,
        mouse = Hook::MouseInput as u32,
        camera = Hook::CameraInput as u32,
        traffic = Hook::TrafficFrame as u32,
    )
}

/// Packs the guest as the wasm mod `m` holding exactly `capabilities`, enabled, and loads it with the real loader.
fn load_guest(dir: &Path, capabilities: &[Capability]) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let code = wat::parse_str(guest(&gated_commands())).expect("valid text");
    let listed: Vec<String> = capabilities.iter().map(|capability| format!("\"{capability}\"")).collect();
    let manifest = format!(
        "id = \"m\"\nname = \"m\"\nversion = \"1.0.0\"\napi = \"{}\"\nkind = \"wasm\"\ncapabilities = [{}]\n",
        avenue_mod_api::API,
        listed.join(", ")
    );
    let file = std::fs::File::create(paths.mods_dir.join(format!("m.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code.as_slice())] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("m").expect("valid"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

/// The commands the month hook owes the game, in order.
fn month(mods: &mut Mods) -> Vec<Command> {
    let mut out: Vec<Order> = Vec::new();
    mods.month(&World, &mut MonthEvent { date: Date::default() }, &mut out);
    out.into_iter().map(|order| order.command).collect()
}

/// What a granted capability lets through, as the command it admits and the hooks it keeps.
fn effect(capability: Capability) -> (Option<Command>, &'static [Hook]) {
    match capability {
        Capability::Funds => (Some(Command::Economy(EconomyCommand::Deposit(Money(5)))), &[]),
        Capability::SimWrite => (Some(Command::Economy(EconomyCommand::SetOrdinance { id: 0x42, enabled: true })), &[]),
        Capability::Camera => (Some(Command::Camera(CameraCommand::SetLens(LENS))), &[Hook::CameraInput]),
        Capability::Traffic => (None, &[Hook::TrafficFrame]),
        Capability::Input => (None, &[Hook::Key, Hook::MouseInput]),
        // These guard parts and queries this guest does not use: they admit no command or hook of it.
        Capability::RenderHints
        | Capability::Persistence
        | Capability::Shaders
        | Capability::SimRead
        | Capability::Terrain
        | Capability::Lots
        | Capability::Networks
        | Capability::Disasters
        | Capability::Audio
        | Capability::Ui
        | Capability::Cheats
        | Capability::WorldWrite
        | Capability::Resources
        | Capability::Export
        | Capability::Rules
        | Capability::WorldEditBulk
        | Capability::ReplaceTrafficRoutes
        | Capability::TransformTrafficCosts
        | Capability::ReplaceEconomyDemand => (None, &[]),
    }
}

const ALL_GUARDED_HOOKS: [Hook; 4] = [Hook::Key, Hook::MouseInput, Hook::CameraInput, Hook::TrafficFrame];

#[test]
fn every_capability_is_accounted_for_and_named_once() {
    // `effect` matches every variant without a wildcard, so a new capability fails to compile until it is placed.
    let mut names = std::collections::BTreeSet::new();
    for capability in Capability::ALL {
        let _ = effect(capability);
        assert!(names.insert(capability.name()), "{capability} is listed twice");
        let text = format!(
            "id = \"m\"\nname = \"m\"\nversion = \"1.0.0\"\napi = \"{}\"\nkind = \"wasm\"\ncapabilities = [\"{}\"]\n",
            avenue_mod_api::API,
            capability.name()
        );
        let manifest = Manifest::parse(&text).expect("it parses");
        assert!(manifest.allows(capability), "{capability} does not parse back from its name");
    }
    assert_eq!(names.len(), Capability::ALL.len());
}

#[test]
fn a_real_guest_without_capabilities_loses_its_commands_and_hooks_but_stays_healthy() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_guest(dir.path(), &[]);
    assert_eq!(mods.rows().first().map(|row| row.status.clone()), Some(ModStatus::Loaded(RunState::Running)));
    assert!(mods.wants(Hook::Month));
    for hook in ALL_GUARDED_HOOKS {
        assert!(!mods.wants(hook), "{} stayed subscribed without its capability", hook.name());
    }
    assert_eq!(month(&mut mods), [], "no gated command gets through");
    let log = mods.log_lines("m").join("\n");
    for what in [
        "the economy command was dropped: the manifest does not list the capability \"funds\"",
        "the economy command was dropped: the manifest does not list the capability \"sim-write\"",
        "the camera command was dropped: the manifest does not list the capability \"camera\"",
    ] {
        assert!(log.contains(what), "{log}");
    }
    let stats = mods.stats("m").expect("loaded");
    assert_eq!((stats.calls, stats.cuts), (1, 0), "the guest ran and was not cut");
    assert_eq!(mods.rows().first().map(|row| row.status.clone()), Some(ModStatus::Loaded(RunState::Running)));
}

#[test]
fn a_real_guest_gets_through_exactly_what_each_capability_grants() {
    for granted in Capability::ALL {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut mods = load_guest(dir.path(), &[granted]);
        let (command, hooks) = effect(granted);
        assert_eq!(month(&mut mods), command.into_iter().collect::<Vec<_>>(), "{granted}");
        for hook in ALL_GUARDED_HOOKS {
            assert_eq!(mods.wants(hook), hooks.contains(&hook), "{granted}: {}", hook.name());
        }
    }
}

#[test]
fn a_real_guest_with_every_capability_gets_everything_through() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_guest(dir.path(), &Capability::ALL);
    assert_eq!(
        month(&mut mods),
        [
            Command::Economy(EconomyCommand::Deposit(Money(5))),
            Command::Economy(EconomyCommand::SetOrdinance { id: 0x42, enabled: true }),
            Command::Camera(CameraCommand::SetLens(LENS)),
        ]
    );
    for hook in ALL_GUARDED_HOOKS {
        assert!(mods.wants(hook), "{}", hook.name());
    }
}
