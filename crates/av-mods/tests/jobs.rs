//! Jobs: when a result arrives, in what order, and what a bad kind or a failing job does.

use std::path::Path;

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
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
fn start(dir: &Path, linked: Vec<Linked>, enabled: &[(&str, &str)], timing: Timing) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    for (id, version) in enabled {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@{version}"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions { paths: Some(paths), linked, build: "test".to_owned(), timing, spawn: run_inline() })
}

use av_mods::{Disabled, ModStatus, RunState};
use avenue_mod_api::{API, Hook, Hooks, JobDoneEvent, JobHost, JobKind, NativeMod, Registrar, SimHost, TickEvent};

const JOBBER: &str = manifest!("jobber", "1.0.0", "");
const BAD: &str = manifest!("bad", "1.0.0", "");

/// The tick's `speed` says what to do: 9 spawns a declared job joined after 2 ticks, 8 an undeclared kind.
struct Jobber;

impl Hooks for Jobber {
    fn register(&self, r: &mut dyn Registrar) {
        r.job_kind(JobKind(1));
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::JobDone);
    }
    fn tick(&self, host: &mut dyn SimHost, e: &mut TickEvent) {
        match e.speed {
            9 => {
                host.spawn_job(JobKind(1), b"in", 2);
            }
            8 => {
                host.spawn_job(JobKind(2), b"in", 2);
            }
            _ => {}
        }
    }
    fn job(&self, _kind: JobKind, host: &mut dyn JobHost) {
        let mut output = host.input().to_vec();
        output.push(b'!');
        host.output(&output);
    }
    fn job_done(&self, host: &mut dyn SimHost, e: &mut JobDoneEvent) {
        host.log(&format!("done {} {:?} late {}", e.job.0, e.output, e.late_ticks));
    }
}

struct Bad;

impl Hooks for Bad {
    fn register(&self, r: &mut dyn Registrar) {
        r.job_kind(JobKind(1));
        r.subscribe(Hook::Tick);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        host.spawn_job(JobKind(1), b"", 0);
    }
    fn job(&self, _kind: JobKind, _host: &mut dyn JobHost) {
        panic!("job boom");
    }
}

fn entry_jobber() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Jobber) } }
}
fn entry_bad() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Bad) } }
}

fn tick(mods: &mut Mods, speed: u8) {
    mods.tick(
        &World { population: 0 },
        &mut avenue_mod_api::TickEvent { date: Date::default(), speed },
        10.0,
        &mut Vec::new(),
    );
}

#[test]
fn a_job_arrives_at_its_join_tick_in_submission_order() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: JOBBER, entry: entry_jobber }];
    let mut mods = start(dir.path(), linked, &[("jobber", "1.0.0")], Timing::Deterministic);
    tick(&mut mods, 9);
    tick(&mut mods, 9);
    assert_eq!(mods.log_lines("jobber"), [] as [&str; 0]);
    tick(&mut mods, 0);
    assert_eq!(mods.log_lines("jobber"), ["done 1 [105, 110, 33] late 0"]);
    tick(&mut mods, 0);
    assert_eq!(mods.log_lines("jobber"), ["done 1 [105, 110, 33] late 0", "done 2 [105, 110, 33] late 0"]);
}

#[test]
fn a_job_of_an_undeclared_kind_queues_nothing() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: JOBBER, entry: entry_jobber }];
    let mut mods = start(dir.path(), linked, &[("jobber", "1.0.0")], Timing::Deterministic);
    tick(&mut mods, 8);
    tick(&mut mods, 0);
    tick(&mut mods, 0);
    tick(&mut mods, 0);
    assert_eq!(mods.log_lines("jobber"), ["job kind 2 was not declared; nothing was queued"]);
}

#[test]
fn a_job_that_panics_disables_its_mod() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: BAD, entry: entry_bad }];
    let mut mods = start(dir.path(), linked, &[("bad", "1.0.0")], Timing::Deterministic);
    tick(&mut mods, 1);
    tick(&mut mods, 1);
    let status = mods.rows().into_iter().next().expect("one row").status;
    assert_eq!(status, ModStatus::Loaded(RunState::Disabled(Disabled::JobFailed("job boom".to_owned()))));
}
