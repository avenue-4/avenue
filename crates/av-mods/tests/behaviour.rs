//! Behaviour of a loaded set of native mods that the other files do not reach: the byte caps, a worker that
//! dies, the overrun levels across ticks and the Parts.

use std::path::Path;

use av_mods::{
    ATTACHMENT_BYTES, ChoiceStore, Choices, JOB_INPUT_BYTES, JOBS_PER_MOD, LOG_LINE_BYTES, Linked, LoadOptions, ModId,
    ModPaths, Mods, Spawn, Timing, WorldView, run_inline,
};
use avenue_mod_api::{CellXZ, Date, Money, ObjRef, ZoneType};

/// A manifest of a native mod; `$extra` is a table that goes before `[native]`.
macro_rules! manifest {
    ($id:literal, $version:literal, $extra:literal) => {
        concat!(
            "id = \"",
            $id,
            "\"\nname = \"",
            $id,
            "\"\nversion = \"",
            $version,
            "\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]\n",
            $extra,
            "[native]\nbuild = \"test\"\n"
        )
    };
}

struct World {
    population: u32,
}

impl WorldView for World {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(1_000)
    }
    fn residential_population(&self) -> u32 {
        self.population
    }
    fn city_cells(&self) -> (u32, u32) {
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        Some(ZoneType(1))
    }
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        Some(object.raw())
    }
}

/// Loads the linked mods with the given (id, version) enabled and trusted, in a fresh folder.
fn start(dir: &Path, linked: Vec<Linked>, enabled: &[(&str, &str)], timing: Timing, spawn: Spawn) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    for (id, version) in enabled {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@{version}"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions { paths: Some(paths), linked, build: "test".to_owned(), timing, spawn })
}

use av_mods::{Disabled, ModStatus, RunState};
use avenue_mod_api::{
    API, AttachmentType, BuildingPart, BuildingTypeId, Codec, DayEvent, Holder, Hook, Hooks, JobDoneEvent, JobHost,
    JobKind, LotConfigId, LotPart, NativeMod, NetworkPart, NetworkType, Registrar, SimHost, TickEvent, VehicleId,
    VehiclePart, VehicleType,
};

const TALKER: &str = manifest!("talker", "1.0.0", "");
const SLOW: &str = manifest!("slow", "1.0.0", "");
const PARTY: &str = manifest!("party", "1.0.0", "");

static BLOB: AttachmentType<Vec<u8>> = AttachmentType::new("talker", "blob", Codec::<Vec<u8>>::BYTES);

/// The tick's `speed` picks what it does: 1 a long log line, 2 an attachment one byte over the cap, 3 an
/// attachment at the cap, 4 a job input over the cap, 5 more jobs than a call may queue, 6 one small job.
struct Talker;

impl Hooks for Talker {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::DayReady);
        r.attachment(&BLOB);
        r.job_kind(JobKind(1));
    }
    fn tick(&self, host: &mut dyn SimHost, e: &mut TickEvent) {
        match e.speed {
            1 => host.log(&"é".repeat(LOG_LINE_BYTES)),
            2 => BLOB.set(host, Holder::City, vec![0; ATTACHMENT_BYTES - 3]),
            3 => BLOB.set(host, Holder::City, vec![0; ATTACHMENT_BYTES - 4]),
            4 => {
                host.spawn_job(JobKind(1), &vec![0; JOB_INPUT_BYTES + 1], 0);
            }
            5 => {
                for _ in 0..=JOBS_PER_MOD {
                    host.spawn_job(JobKind(1), b"", 100);
                }
            }
            6 => {
                host.spawn_job(JobKind(1), b"", 0);
            }
            _ => {}
        }
    }
    fn day_ready(&self, host: &mut dyn SimHost, _e: &mut DayEvent) {
        let size = BLOB.get(&*host, Holder::City).map(|bytes| bytes.len());
        host.log(&format!("blob {size:?}"));
    }
    fn job(&self, _kind: JobKind, _host: &mut dyn JobHost) {}
    fn job_done(&self, _host: &mut dyn SimHost, _e: &mut JobDoneEvent) {}
}

fn entry_talker() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Talker) } }
}

fn talker(spawn: Spawn) -> (tempfile::TempDir, Mods) {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: TALKER, entry: entry_talker }];
    let mods = start(dir.path(), linked, &[("talker", "1.0.0")], Timing::Deterministic, spawn);
    (dir, mods)
}

fn tick(mods: &mut Mods, speed: u8) {
    mods.tick(&World { population: 0 }, &mut TickEvent { date: Date::default(), speed }, 10.0, &mut Vec::new());
}

fn status(mods: &Mods) -> ModStatus {
    mods.rows().into_iter().next().expect("one row").status
}

#[test]
fn a_log_line_over_the_cap_is_cut_at_a_character_boundary_and_marked() {
    let (_dir, mut mods) = talker(run_inline());
    tick(&mut mods, 1);
    let lines = mods.log_lines("talker");
    assert_eq!(lines.len(), 1);
    // 1,024 bytes of two-byte characters is exactly 512 characters: the cut lands on a boundary.
    assert_eq!(lines[0], format!("{} [line cut at 1024 bytes]", "é".repeat(512)));
}

#[test]
fn an_attachment_over_the_cap_is_dropped_with_a_line_and_one_at_the_cap_is_kept() {
    let (_dir, mut mods) = talker(run_inline());
    tick(&mut mods, 2);
    mods.day_ready(&World { population: 0 }, &mut DayEvent { date: Date::default() }, &mut Vec::new());
    let lines = mods.log_lines("talker");
    assert_eq!(lines[0], "the storage command was dropped: an attachment of 65537 bytes is over the 65536 byte cap");
    assert_eq!(lines[1], "blob None");
    tick(&mut mods, 3);
    mods.day_ready(&World { population: 0 }, &mut DayEvent { date: Date::default() }, &mut Vec::new());
    assert_eq!(mods.log_lines("talker")[2], "blob Some(65532)");
}

#[test]
fn a_job_input_over_the_cap_is_dropped_with_a_line() {
    let (_dir, mut mods) = talker(run_inline());
    tick(&mut mods, 4);
    assert_eq!(mods.log_lines("talker"), ["a job input of 1048577 bytes is over the 1048576 byte cap; it was dropped"]);
}

#[test]
fn a_call_cannot_queue_more_jobs_than_the_cap() {
    let (_dir, mut mods) = talker(run_inline());
    tick(&mut mods, 5);
    assert_eq!(mods.log_lines("talker"), ["more than 64 jobs in one call; the job was dropped"]);
    // The 64 that fit are queued, so another call finds the queue full.
    tick(&mut mods, 5);
    assert_eq!(mods.log_lines("talker").len(), 3);
    assert_eq!(mods.log_lines("talker")[2], "talker: 64 jobs are queued already; 64 dropped");
}

#[test]
fn a_worker_that_is_dropped_settles_its_job_as_failed_instead_of_hanging() {
    let dropped: Spawn = Box::new(drop);
    let (_dir, mut mods) = talker(dropped);
    tick(&mut mods, 6);
    tick(&mut mods, 0);
    assert_eq!(
        status(&mods),
        ModStatus::Loaded(RunState::Disabled(Disabled::JobFailed("the worker stopped before it answered".to_owned())))
    );
}

/// Sleeps in every tick so that its share of the step is always passed.
struct Slow;

impl Hooks for Slow {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
        r.share(0.01);
    }
    fn tick(&self, _host: &mut dyn SimHost, _e: &mut TickEvent) {
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
}

fn entry_slow() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Slow) } }
}

#[test]
fn an_overrun_climbs_the_levels_across_ticks_and_never_comes_back() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: SLOW, entry: entry_slow }];
    // Play timing charges wall time, so the sleeping hook is over its 1% share of a 1 ms budget at every check.
    let mut mods = start(dir.path(), linked, &[("slow", "1.0.0")], Timing::Play, run_inline());
    let mut seen: Vec<ModStatus> = Vec::new();
    for _ in 0..16 {
        mods.tick(&World { population: 0 }, &mut TickEvent { date: Date::default(), speed: 0 }, 1.0, &mut Vec::new());
        let now = status(&mods);
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    assert_eq!(
        seen,
        [
            ModStatus::Loaded(RunState::Running),
            ModStatus::Loaded(RunState::Throttled(2)),
            ModStatus::Loaded(RunState::Throttled(4)),
            ModStatus::Loaded(RunState::Disabled(Disabled::Overrun)),
        ]
    );
}

/// One Part of each kind; every method logs what it was given.
struct Everything;

impl LotPart for Everything {
    fn placed(&self, host: &mut dyn SimHost, lot: avenue_mod_api::ObjRef) {
        host.log(&format!("lot placed {}", lot.raw()));
    }
    fn removed(&self, host: &mut dyn SimHost, lot: avenue_mod_api::ObjRef) {
        host.log(&format!("lot removed {}", lot.raw()));
    }
}

impl BuildingPart for Everything {
    fn built(&self, host: &mut dyn SimHost, building: avenue_mod_api::ObjRef) {
        host.log(&format!("building built {}", building.raw()));
    }
    fn demolished(&self, host: &mut dyn SimHost, building: avenue_mod_api::ObjRef) {
        host.log(&format!("building demolished {}", building.raw()));
    }
}

impl NetworkPart for Everything {
    fn changed(&self, host: &mut dyn SimHost, cell: CellXZ) {
        host.log(&format!("network changed {} {}", cell.x, cell.z));
    }
}

impl VehiclePart for Everything {
    fn spawned(&self, host: &mut dyn SimHost, vehicle: VehicleId) {
        host.log(&format!("vehicle spawned {}", vehicle.0));
    }
    fn despawned(&self, host: &mut dyn SimHost, vehicle: VehicleId) {
        host.log(&format!("vehicle despawned {}", vehicle.0));
    }
}

struct Party;

impl Hooks for Party {
    fn register(&self, r: &mut dyn Registrar) {
        r.lot_part(LotConfigId(7), Box::new(Everything));
        r.building_part(BuildingTypeId(8), Box::new(Everything));
        r.network_part(NetworkType(1), Box::new(Everything));
        r.vehicle_part(VehicleType(9), Box::new(Everything));
    }
}

fn entry_party() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Party) } }
}

#[test]
fn each_part_method_reaches_the_part_of_its_kind_and_no_other() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: PARTY, entry: entry_party }];
    let mut mods = start(dir.path(), linked, &[("party", "1.0.0")], Timing::Deterministic, run_inline());
    assert!(mods.has_parts());
    let world = World { population: 0 };
    let out = &mut Vec::new();
    mods.lot_placed(&world, LotConfigId(7), avenue_mod_api::ObjRef::from_raw(1), out);
    mods.lot_placed(&world, LotConfigId(70), avenue_mod_api::ObjRef::from_raw(99), out);
    mods.lot_removed(&world, LotConfigId(7), avenue_mod_api::ObjRef::from_raw(2), out);
    mods.building_built(&world, BuildingTypeId(8), avenue_mod_api::ObjRef::from_raw(3), out);
    mods.building_demolished(&world, BuildingTypeId(8), avenue_mod_api::ObjRef::from_raw(4), out);
    mods.network_changed(&world, NetworkType(1), CellXZ { x: 5, z: 6 }, out);
    mods.network_changed(&world, NetworkType(2), CellXZ { x: 50, z: 60 }, out);
    mods.vehicle_spawned(&world, VehicleType(9), VehicleId(10), out);
    mods.vehicle_despawned(&world, VehicleType(9), VehicleId(11), out);
    assert_eq!(
        mods.log_lines("party"),
        [
            "lot placed 1",
            "lot removed 2",
            "building built 3",
            "building demolished 4",
            "network changed 5 6",
            "vehicle spawned 10",
            "vehicle despawned 11",
        ]
    );
}
