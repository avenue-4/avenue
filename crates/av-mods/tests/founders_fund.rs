//! The guide's mod as a linked native mod over a test world.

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

use avenue_mod_api::{
    API, AttachmentType, Codec, Command, Holder, Hook, Hooks, MonthEvent, NativeMod, Registrar, SimHost,
};

use avenue_mod_api::EconomyCommand;

const FUND: &str = manifest!("founders-fund", "0.1.0", "");

static LAST_POPULATION: AttachmentType<u32> = AttachmentType::new("founders-fund", "last_population", Codec::U32);

#[derive(Default)]
struct FoundersFund;

impl Hooks for FoundersFund {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.attachment(&LAST_POPULATION);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        let now = host.residential_population();
        let before = LAST_POPULATION.get(&*host, Holder::City).unwrap_or(0);
        let fresh = i64::from(now.saturating_sub(before));
        host.command(Command::Economy(EconomyCommand::Deposit(Money(fresh * 50 / 1000))));
        LAST_POPULATION.set(host, Holder::City, now);
        host.log("paid the fund");
    }
}

fn entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(FoundersFund) } }
}

fn month(mods: &mut Mods, population: u32) -> Vec<Command> {
    let mut out = Vec::new();
    mods.month(&World { population }, &mut MonthEvent { date: Date::default() }, &mut out);
    out.into_iter().map(|order| order.command).collect()
}

#[test]
fn it_pays_fifty_per_thousand_new_residents_and_remembers_the_count_after_the_call() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: FUND, entry }];
    let mut mods = start(dir.path(), linked, &[("founders-fund", "0.1.0")], Timing::Deterministic);
    assert_eq!(month(&mut mods, 4000), [Command::Economy(EconomyCommand::Deposit(Money(200)))]);
    assert_eq!(month(&mut mods, 4000), [Command::Economy(EconomyCommand::Deposit(Money(0)))]);
    assert_eq!(month(&mut mods, 6000), [Command::Economy(EconomyCommand::Deposit(Money(100)))]);
    assert_eq!(mods.log_lines("founders-fund"), ["paid the fund", "paid the fund", "paid the fund"]);
}
