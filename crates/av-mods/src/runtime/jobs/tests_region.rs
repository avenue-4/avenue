//! Region jobs end to end through the runtime: the command, the host's pack, the job, the host's publish and the
//! `JobDone` the mod gets, with a host that keeps region folders in memory.

use std::collections::BTreeMap;

use avenue_mod_api::region_job::{RegionFile, RegionJobInput, RegionJobOutput, RegionSnapshot};
use avenue_mod_api::wire::{from_bytes, to_bytes};
use avenue_mod_api::{
    API, CellXZ, CliCommandEvent, Command, Date, Hook, Hooks, JobDoneEvent, JobHost, JobKind, Money, NativeMod, ObjRef,
    RegionCommand, Registrar, Scope, SimHost, TickEvent, ZoneType,
};

use super::{RegionJobHost, RegionJobReport};
use crate::runtime::Mods;
use crate::runtime::limits::{JOB_INPUT_BYTES, JOB_OUTPUT_BYTES, REGION_JOB_INPUT_BYTES};
use crate::world::WorldView;
use crate::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Timing, run_inline};

const KIND: JobKind = JobKind(4);

const MANIFEST: &str = "id = \"maker\"\nname = \"maker\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"world-write\"]\n[native]\nbuild = \"test\"\n";

/// `cli <source> <out> <payload> [kind]` spawns a region job; the job does what the payload says: `echo` hands the
/// snapshot's files back reversed plus the payload, `fail` gives up, `junk` hands back bytes that are no output.
struct Maker;

impl Hooks for Maker {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::CliCommand);
        r.subscribe(Hook::JobDone);
        r.job_kind(KIND);
    }

    fn cli_command(&self, host: &mut dyn SimHost, e: &CliCommandEvent) -> Option<i32> {
        let arg = |n: usize| e.args.get(n).cloned().unwrap_or_default();
        if arg(0) == "plain" {
            host.spawn_job(KIND, b"plain", 0);
            return Some(0);
        }
        let kind = e.args.get(3).map_or(KIND, |k| JobKind(k.parse().unwrap_or(0)));
        let payload = arg(2).into_bytes();
        host.command(Command::Region(RegionCommand::SpawnRegionJob { kind, source: arg(0), out: arg(1), payload }));
        Some(0)
    }

    fn job(&self, _kind: JobKind, host: &mut dyn JobHost) {
        if host.input() == b"plain" {
            host.output(b"plain!");
            return;
        }
        let input: RegionJobInput = from_bytes(host.input()).expect("the host packs a region job input");
        let output = match input.payload.as_slice() {
            b"echo" => {
                let mut files: Vec<RegionFile> = input
                    .snapshot
                    .files
                    .into_iter()
                    .map(|f| RegionFile { path: f.path, bytes: f.bytes.into_iter().rev().collect() })
                    .collect();
                files.push(RegionFile { path: "sub/payload.txt".into(), bytes: input.payload });
                RegionJobOutput::Published { report: format!("{} files", files.len()), files }
            }
            b"fail" => RegionJobOutput::Failed { message: "the guest gave up".into() },
            _ => {
                host.output(b"junk");
                return;
            }
        };
        host.output(&to_bytes(&output));
    }

    fn job_done(&self, host: &mut dyn SimHost, e: &mut JobDoneEvent) {
        let line = match from_bytes::<RegionJobOutput>(&e.output) {
            Ok(RegionJobOutput::Published { report, files }) => {
                format!("done {} published {report} ({})", e.job.0, files.len())
            }
            Ok(RegionJobOutput::Failed { message }) => format!("done {} failed: {message}", e.job.0),
            Err(error) => format!("done {} undecodable: {error}", e.job.0),
        };
        host.log(&line);
    }
}

fn entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Maker) } }
}

struct World(Scope);

impl WorldView for World {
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
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
    fn scope(&self) -> Scope {
        self.0
    }
}

/// Region folders in memory; `refuse_publish` makes every publish fail.
#[derive(Default)]
struct Folders {
    folders: BTreeMap<String, Vec<RegionFile>>,
    /// Folders of one zero-filled file of this many bytes, made at pack time and never touched by the test, so a
    /// folder over the region cap costs no resident memory unless something copies it.
    zeroed: BTreeMap<String, usize>,
    packed: Vec<String>,
    refuse_publish: bool,
}

impl RegionJobHost for Folders {
    fn pack(&mut self, source: &str) -> Result<RegionSnapshot, String> {
        self.packed.push(source.to_owned());
        if let Some(&len) = self.zeroed.get(source) {
            return Ok(RegionSnapshot {
                files: vec![RegionFile { path: "big".into(), bytes: vec![0; len] }],
                cities: Vec::new(),
            });
        }
        let files = self.folders.get(source).cloned().ok_or_else(|| format!("there is no region {source:?}"))?;
        Ok(RegionSnapshot { files, cities: Vec::new() })
    }

    fn publish(&mut self, out: &str, files: Vec<RegionFile>) -> Result<(), String> {
        if self.refuse_publish {
            return Err("the disk is full".to_owned());
        }
        self.folders.insert(out.to_owned(), files);
        Ok(())
    }
}

fn source() -> Folders {
    let file = |path: &str, bytes: &[u8]| RegionFile { path: path.into(), bytes: bytes.to_vec() };
    let mut folders = Folders::default();
    folders.folders.insert("Src".into(), vec![file("City - a.sc4", b"abc"), file("region.ini", b"xy")]);
    folders
}

fn start(dir: &std::path::Path, timing: Timing) -> Mods {
    start_with(dir, timing, run_inline())
}

fn start_with(dir: &std::path::Path, timing: Timing, spawn: crate::Spawn) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("maker").expect("a valid id"), true);
    choices.set_trusted("maker@1.0.0".to_owned(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    let linked = vec![Linked { locales: &[], manifest: MANIFEST, entry }];
    Mods::load(LoadOptions { paths: Some(paths), linked, build: "test".to_owned(), timing, spawn })
}

fn cli(mods: &mut Mods, world: &World, args: &[&str]) {
    let args = args.iter().map(|a| (*a).to_owned()).collect();
    let answer = mods.cli_command_to(world, "maker", &CliCommandEvent { args }, &mut Vec::new());
    assert_eq!(answer, Ok(0));
}

fn outcomes(reports: &[RegionJobReport]) -> Vec<(&str, &str, RegionJobOutput)> {
    reports.iter().map(|r| (r.owner.as_str(), r.out.as_str(), r.outcome.clone())).collect()
}

/// Behaviour: on the region screen, one pump packs the named folder, runs the job over it, publishes the files it
/// hands back as the named target and delivers `JobDone` with `Published` (report, no files); no job is left.
#[test]
fn a_region_job_is_packed_run_published_and_delivered_on_the_region_screen() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(dir.path(), Timing::Play);
    let world = World(Scope::Region);
    let mut host = source();
    cli(&mut mods, &world, &["Src", "Dst", "echo"]);
    assert_eq!(mods.queued_jobs(), 1, "the request counts as a queued job until it is delivered");
    let reports = mods.pump_region_jobs(&mut host, &world, &mut Vec::new());
    let published = RegionJobOutput::Published { report: "3 files".into(), files: vec![] };
    assert_eq!(outcomes(&reports), [("maker", "Dst", published)]);
    assert_eq!(host.packed, ["Src"]);
    let out = &host.folders["Dst"];
    let paths: Vec<&str> = out.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["City - a.sc4", "region.ini", "sub/payload.txt"]);
    assert_eq!(out[0].bytes, b"cba");
    assert_eq!(mods.log_lines("maker"), ["done 1 published 3 files (0)"]);
    assert_eq!(mods.queued_jobs(), 0);
}

/// Behaviour: in the city view the pump still publishes, but `JobDone` waits for the simulator's tick, so a city's
/// jobs keep arriving at the step they always did.
#[test]
fn in_the_city_view_the_job_done_waits_for_the_tick() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(dir.path(), Timing::Play);
    let world = World(Scope::City);
    let mut host = source();
    cli(&mut mods, &world, &["Src", "Dst", "echo"]);
    let reports = mods.pump_region_jobs(&mut host, &world, &mut Vec::new());
    assert_eq!(reports.len(), 1);
    assert!(host.folders.contains_key("Dst"));
    assert_eq!(mods.log_lines("maker"), [] as [&str; 0], "no JobDone outside a tick in the city view");
    assert_eq!(mods.queued_jobs(), 1);
    mods.tick(&world, &mut TickEvent { date: Date::default(), speed: 1 }, 10.0, &mut Vec::new());
    assert_eq!(mods.log_lines("maker"), ["done 1 published 3 files (0)"]);
    assert_eq!(mods.queued_jobs(), 0);
}

/// Behaviour: every way a region job can fail reaches the mod as `JobDone` with `Failed` and the reason, and nothing
/// is published: a missing source, a snapshot over the region job input cap (refused before it is copied), the guest's own failure, bytes that are no
/// region job output, and a publish the host refuses.
#[test]
fn every_failure_reaches_the_mod_as_failed_and_publishes_nothing() {
    let world = World(Scope::Region);
    let mut host = source();
    host.zeroed.insert("Huge".into(), REGION_JOB_INPUT_BYTES + 1);
    // A fresh session per case: the region group's per-frame quota is counted on the wall clock in live play.
    let run = |host: &mut Folders, args: &[&str]| {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut mods = start(dir.path(), Timing::Play);
        cli(&mut mods, &world, args);
        let reports = mods.pump_region_jobs(host, &world, &mut Vec::new());
        assert_eq!(reports.len(), 1, "{args:?}");
        let RegionJobOutput::Failed { message } = reports[0].outcome.clone() else {
            panic!("{args:?} must fail: {reports:?}");
        };
        assert_eq!(mods.log_lines("maker"), [format!("done 1 failed: {message}")], "JobDone carries the failure");
        assert_eq!(mods.queued_jobs(), 0);
        message
    };
    assert_eq!(run(&mut host, &["Gone", "Dst", "echo"]), "there is no region \"Gone\"");
    let message = run(&mut host, &["Huge", "Dst", "echo"]);
    assert!(message.contains(&format!("over the {REGION_JOB_INPUT_BYTES} byte region job input cap")), "{message}");
    assert_eq!(run(&mut host, &["Src", "Dst", "fail"]), "the guest gave up");
    let message = run(&mut host, &["Src", "Dst", "junk"]);
    assert!(message.starts_with("the job's output is not a region job output"), "{message}");
    host.refuse_publish = true;
    assert_eq!(run(&mut host, &["Src", "Dst", "echo"]), "the job's files were not published: the disk is full");
    assert!(!host.folders.contains_key("Dst"), "nothing was published");
    assert_eq!(host.packed, ["Gone", "Huge", "Src", "Src", "Src"]);
}

/// Behaviour: the command is refused before anything is packed when its job kind is undeclared, a folder name could
/// leave the regions folder, or the run is deterministic.
#[test]
fn a_bad_or_deterministic_request_is_dropped_before_the_host_packs() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let world = World(Scope::Region);
    let mut mods = start(dir.path(), Timing::Play);
    let mut host = source();
    cli(&mut mods, &world, &["Src", "Dst", "echo", "9"]);
    cli(&mut mods, &world, &["Src", "../Dst", "echo"]);
    assert_eq!(mods.queued_jobs(), 0);
    assert!(mods.pump_region_jobs(&mut host, &world, &mut Vec::new()).is_empty());
    let log = mods.log_lines("maker");
    assert!(log[0].contains("job kind 9 was not declared"), "{log:?}");
    assert!(log[1].contains("is refused"), "{log:?}");
    let other = tempfile::tempdir().expect("a temp folder");
    let mut deterministic = start(other.path(), Timing::Deterministic);
    cli(&mut deterministic, &world, &["Src", "Dst", "echo"]);
    assert!(deterministic.pump_region_jobs(&mut host, &world, &mut Vec::new()).is_empty());
    assert!(deterministic.log_lines("maker")[0].contains("live play only"), "{:?}", deterministic.log_lines("maker"));
    assert!(host.packed.is_empty());
}

/// Behaviour: on the region screen in live play the pump delivers any due job, a plain one too, with no tick (the
/// region screen has none); in a deterministic run it delivers nothing, so a replay's jobs still arrive at a tick.
#[test]
fn the_region_screen_delivers_plain_jobs_in_live_play_only() {
    let world = World(Scope::Region);
    for (timing, delivered) in [(Timing::Play, 1), (Timing::Deterministic, 0)] {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut mods = start(dir.path(), timing);
        cli(&mut mods, &world, &["plain"]);
        assert_eq!(mods.queued_jobs(), 1);
        assert!(mods.pump_region_jobs(&mut source(), &world, &mut Vec::new()).is_empty());
        assert_eq!(mods.log_lines("maker").len(), delivered, "{timing:?}: {:?}", mods.log_lines("maker"));
        assert_eq!(mods.queued_jobs(), 1 - delivered, "{timing:?}");
    }
}

/// Behaviour: a region job whose result a tick finds first (it came back between two pumps) is not delivered raw:
/// the tick holds it for the host, the next pump publishes it, and only then does a tick deliver `Published`.
#[test]
fn a_result_a_tick_finds_first_still_goes_through_the_host() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let held: std::sync::Arc<std::sync::Mutex<Vec<crate::Job>>> = std::sync::Arc::default();
    let keep = std::sync::Arc::clone(&held);
    let spawn: crate::Spawn = Box::new(move |job| keep.lock().expect("the jobs").push(job));
    let mut mods = start_with(dir.path(), Timing::Play, spawn);
    let world = World(Scope::City);
    let mut host = source();
    let tick = |mods: &mut Mods| {
        mods.tick(&world, &mut TickEvent { date: Date::default(), speed: 1 }, 10.0, &mut Vec::new());
    };
    cli(&mut mods, &world, &["Src", "Dst", "echo"]);
    assert!(mods.pump_region_jobs(&mut host, &world, &mut Vec::new()).is_empty(), "started, not finished");
    for job in held.lock().expect("the jobs").drain(..) {
        job();
    }
    tick(&mut mods);
    assert_eq!(mods.log_lines("maker"), [] as [&str; 0], "the tick does not deliver an unpublished result");
    assert!(!host.folders.contains_key("Dst"));
    assert_eq!(mods.pump_region_jobs(&mut host, &world, &mut Vec::new()).len(), 1);
    assert!(host.folders.contains_key("Dst"));
    tick(&mut mods);
    assert_eq!(mods.log_lines("maker"), ["done 1 published 3 files (0)"]);
}

/// Behaviour: a region bigger than a plain job's 1 MiB input, whose job hands back more than a plain job's 16 MiB
/// output, is still packed, run and published whole under the region bounds. Why: a real region's city saves are
/// several MiB each; the plain job caps refused every real region.
#[test]
fn a_region_over_the_plain_job_caps_is_packed_run_and_published() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(dir.path(), Timing::Play);
    let world = World(Scope::Region);
    let mut host = Folders::default();
    let len = JOB_OUTPUT_BYTES + (1 << 20);
    assert!(len > JOB_INPUT_BYTES && len < REGION_JOB_INPUT_BYTES);
    let bytes: Vec<u8> = (0..len).map(|i| u8::try_from(i % 251).expect("small")).collect();
    host.folders.insert("Real".into(), vec![RegionFile { path: "City - big.sc4".into(), bytes }]);
    cli(&mut mods, &world, &["Real", "Out", "echo"]);
    let reports = mods.pump_region_jobs(&mut host, &world, &mut Vec::new());
    let published = RegionJobOutput::Published { report: "2 files".into(), files: vec![] };
    assert_eq!(outcomes(&reports), [("maker", "Out", published)]);
    let out = &host.folders["Out"];
    assert_eq!(out[0].bytes.len(), len);
    assert!(out[0].bytes.iter().rev().enumerate().all(|(i, &b)| usize::from(b) == i % 251), "the whole file, reversed");
    assert_eq!(mods.log_lines("maker"), ["done 1 published 2 files (0)"]);
}
