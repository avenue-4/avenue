//! Systems: who wins a replacement, who is refused, who is asked, and when a step runs.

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

/// Loads the linked mods with the given (id, version) enabled and trusted and the `trusted_off` ones only trusted, in a
/// fresh folder.
fn start(
    dir: &Path,
    linked: Vec<Linked>,
    enabled: &[(&str, &str)],
    trusted_off: &[(&str, &str)],
    timing: Timing,
) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    for (id, version) in enabled {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@{version}"), true);
    }
    for (id, version) in trusted_off {
        choices.set_trusted(format!("{id}@{version}"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions { paths: Some(paths), linked, build: "test".to_owned(), timing, spawn: run_inline() })
}

use av_mods::{BaseSystem, ModStatus, Refused};
use avenue_mod_api::{
    API, AgentAnswer, Hook, Hooks, NativeMod, Registrar, SimHost, SystemAgentEvent, SystemId, SystemSpec,
    SystemStepEvent, TickEvent,
};

const ADDER: &str = manifest!("adder", "1.0.0", "");
/// A replacer of the route slot at API 1.3: its grant, its `[[providers]]` row and a load order.
macro_rules! replacer {
    ($id:literal, $after:literal) => {
        concat!(
            "id = \"",
            $id,
            "\"\nname = \"",
            $id,
            "\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\ncapabilities = [\"replace-traffic-routes\"]\n",
            "[load]\nafter = [\"",
            $after,
            "\"]\n[[providers]]\nname = \"traffic\"\nreplaces = \"traffic.routes@1\"\n[native]\nbuild = \"test\"\n"
        )
    };
}

const FIRST: &str = replacer!("first", "adder");
const SECOND: &str = replacer!("second", "first");
const THIRD: &str = manifest!("third", "1.0.0", "[load]\nafter = [\"second\"]\n");

struct Adder;

impl Hooks for Adder {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "extra", replaces: None });
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::SystemStep);
        r.subscribe(Hook::SystemAgent);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        host.log("tick");
    }
    fn system_step(&self, host: &mut dyn SimHost, e: &mut SystemStepEvent) {
        host.log(&format!("step {}", e.system.0));
    }
    fn system_agent(&self, _host: &mut dyn SimHost, _e: &SystemAgentEvent) -> Option<AgentAnswer> {
        Some(AgentAnswer::More)
    }
}

struct Replacer<const TARGET: u8>;

impl<const TARGET: u8> Hooks for Replacer<TARGET> {
    fn register(&self, r: &mut dyn Registrar) {
        let (name, slot) = if TARGET == 0 { ("traffic", "traffic.routes@1") } else { ("ghost", "ghost") };
        r.system(SystemSpec { name, replaces: Some(slot) });
        r.subscribe(Hook::SystemAgent);
    }
    fn system_agent(&self, _host: &mut dyn SimHost, _e: &SystemAgentEvent) -> Option<AgentAnswer> {
        Some(AgentAnswer::Done)
    }
}

fn entry_adder() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Adder) } }
}
fn entry_traffic() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Replacer::<0>) } }
}
fn entry_ghost() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Replacer::<1>) } }
}

fn bound() -> (tempfile::TempDir, Mods) {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: ADDER, entry: entry_adder },
        Linked { locales: &[], manifest: FIRST, entry: entry_traffic },
        Linked { locales: &[], manifest: SECOND, entry: entry_traffic },
        Linked { locales: &[], manifest: THIRD, entry: entry_ghost },
    ];
    // `second` claims the same slot as `first`: enabled at cold start, both would be refused (system_cascade.rs).
    let enabled = [("adder", "1.0.0"), ("first", "1.0.0"), ("third", "1.0.0")];
    let mut mods = start(dir.path(), linked, &enabled, &[("second", "1.0.0")], Timing::Deterministic);
    mods.bind_systems(&[BaseSystem { id: SystemId(100), name: "traffic.routes@1" }]);
    (dir, mods)
}

fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("the row exists").status
}

/// Behaviour: the bound replacement owns its slot, a second claimant enabled live is refused naming the owner, and a
/// claim of a system the game does not have is refused. Why: the first claim keeps a slot against a live edit (the
/// previous valid plan stays); competing claims at cold start are covered in system_cascade.rs.
#[test]
fn the_owner_keeps_its_slot_a_live_second_is_taken_and_an_unknown_name_is_refused() {
    let (_dir, mut mods) = bound();
    assert!(mods.replaces(SystemId(100)));
    assert!(!mods.replaces(SystemId(101)));
    let refused = mods.enable_live("second").expect_err("the slot is taken");
    assert!(refused.to_string().contains("already replaced by first"), "{refused}");
    assert!(mods.is_running("first") && !mods.is_running("second"));
    assert_eq!(status(&mods, "third"), ModStatus::Refused(Refused::UnknownSystem { name: "ghost".to_owned() }));
    assert!(!mods.wants(Hook::TrafficDraw));
}

#[test]
fn an_agent_is_asked_of_the_system_owner_only() {
    let (_dir, mut mods) = bound();
    let event = SystemAgentEvent { system: SystemId(100), agent: 3 };
    let answer = mods.system_agent(&World { population: 0 }, &event, &mut Vec::new());
    assert_eq!(answer, Some(AgentAnswer::Done));
}

#[test]
fn the_system_step_runs_after_the_tick_hooks() {
    let (_dir, mut mods) = bound();
    mods.tick(&World { population: 0 }, &mut TickEvent { date: Date::default(), speed: 1 }, 10.0, &mut Vec::new());
    assert_eq!(mods.log_lines("adder"), ["tick", "step 2709258114"]);
}
