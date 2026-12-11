//! The sim reads and writes of the mod API (`SimView::tax_rate` / `funding` / `ordinance_active` / `demand` /
//! `population_by_wealth` / `grid`, `EconomyCommand::SetTaxRate` / `SetFunding` / `SetOrdinance`) behind the `sim-read` and
//! `sim-write` capabilities. This exists only in Avenue: the original game has no mod API.

use std::path::Path;

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModPaths, Mods, Timing, WorldView, run_inline};
use avenue_mod_api::EconomyCommand;
use avenue_mod_api::{
    API, CellRect, CellXZ, Command, Date, GridData, GridMap, GridValueKind, Hook, Hooks, Money, MonthEvent, NativeMod,
    ObjRef, Registrar, SimHost, ZoneType,
};

/// A city whose sim reads answer fixed values.
struct World;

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
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        Some(object.raw())
    }
    fn tax_rate(&self, zone: u32, wealth: u32) -> Option<f32> {
        (zone == 0 && wealth == 1).then_some(9.0)
    }
    fn funding(&self, department: u32) -> Option<u32> {
        (department == 7).then_some(80)
    }
    fn ordinance_active(&self, id: u32) -> bool {
        id == 0x42
    }
    fn demand(&self, id: u32) -> f32 {
        if id == 0x1010 { 1500.0 } else { 0.0 }
    }
    fn population_by_wealth(&self, wealth: u32) -> u32 {
        wealth * 100
    }
    fn grid(&self, map: GridMap, _rect: CellRect) -> Option<GridData> {
        match map {
            GridMap::Crime => GridData::new(2, 1, 1, GridValueKind::U8, vec![3, 4]),
            GridMap::Traffic => Some(largest()),
            _ => None,
        }
    }
}

/// The largest grid there is (a grid past `GRID_BYTES` cannot be built at all): the host hands it on whole.
fn largest() -> GridData {
    GridData::new(256, 256, 0, GridValueKind::I16, vec![0; avenue_mod_api::GRID_BYTES])
        .expect("the largest grid is allowed")
}

/// Reads everything on the month and asks for every sim change, with values out of range.
struct Reader;

impl Hooks for Reader {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        let rect = CellRect { x0: 0, z0: 0, x1: 3, z1: 1 };
        let crime = host.grid(GridMap::Crime, rect).map(|g| g.bytes().to_vec());
        let traffic = host.grid(GridMap::Traffic, rect).map(|g| g.bytes().len());
        let line = format!(
            "tax={:?} funding={:?} ordinance={} demand={} wealth={} crime={crime:?} traffic={traffic:?}",
            host.tax_rate(0, 1),
            host.funding(7),
            host.ordinance_active(0x42),
            host.demand(0x1010),
            host.population_by_wealth(2),
        );
        host.log(&line);
        host.command(Command::Economy(EconomyCommand::SetTaxRate { zone: 1, wealth: 2, rate: 55.0 }));
        host.command(Command::Economy(EconomyCommand::SetTaxRate { zone: 1, wealth: 2, rate: f32::NAN }));
        host.command(Command::Economy(EconomyCommand::SetFunding { department: 7, pct: 400 }));
        host.command(Command::Economy(EconomyCommand::SetOrdinance { id: 0x42, enabled: false }));
    }
}

fn reader() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Reader) } }
}

fn manifest(extra: &str) -> &'static str {
    let text = format!(
        "id = \"reader\"\nname = \"reader\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n{extra}\n[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

fn load(dir: &Path, manifest: &'static str) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    let parsed = av_mods::Manifest::parse(manifest).expect("a valid manifest");
    let mut choices = Choices::default();
    choices.set_enabled(parsed.id.clone(), true);
    choices.set_trusted(parsed.trust_key(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest, entry: reader }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

fn month(mods: &mut Mods) -> Vec<Command> {
    let mut out = Vec::new();
    mods.month(&World, &mut MonthEvent { date: Date::default() }, &mut out);
    out.into_iter().map(|order| order.command).collect()
}

fn log(mods: &Mods) -> Vec<String> {
    mods.log_lines("reader").iter().map(|line| (*line).to_owned()).collect()
}

/// An explicit capability list without `sim-read` / `sim-write`: every read answers its default and every change is
/// dropped with a line in the mod's log.
#[test]
fn sim_reads_and_writes_are_denied_when_the_list_omits_them() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), manifest("capabilities = [\"funds\"]"));
    assert_eq!(month(&mut mods), []);
    let log = log(&mods);
    assert!(
        log.iter()
            .any(|l| l.contains("tax=None funding=None ordinance=false demand=0 wealth=0 crime=None traffic=None")),
        "{log:?}"
    );
    assert_eq!(log.iter().filter(|l| l.contains("\"sim-write\"")).count(), 4, "{log:?}");
}

/// `sim-read` and `sim-write` declared: the reads answer the world's values, the changes come out clamped (rate to
/// 20 %, funding to 120 %) and a rate that is not a number is dropped.
#[test]
fn sim_reads_and_writes_are_allowed_when_declared() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), manifest("capabilities = [\"sim-read\", \"sim-write\"]"));
    assert_eq!(
        month(&mut mods),
        [
            Command::Economy(EconomyCommand::SetTaxRate { zone: 1, wealth: 2, rate: 20.0 }),
            Command::Economy(EconomyCommand::SetFunding { department: 7, pct: 120 }),
            Command::Economy(EconomyCommand::SetOrdinance { id: 0x42, enabled: false }),
        ]
    );
    let log = log(&mods);
    let traffic = format!("traffic=Some({})", avenue_mod_api::GRID_BYTES);
    assert!(
        log.iter().any(|l| l.contains("tax=Some(9.0) funding=Some(80) ordinance=true demand=1500 wealth=200")
            && l.contains("crime=Some([3, 4])")
            && l.contains(&traffic)),
        "{log:?}"
    );
    assert!(log.iter().any(|l| l.contains("clamped to 20")), "{log:?}");
    assert!(log.iter().any(|l| l.contains("not a number")), "{log:?}");
    assert!(log.iter().any(|l| l.contains("clamped to 120%")), "{log:?}");
}

/// Only `sim-read`: the reads work, the changes are dropped.
#[test]
fn sim_read_alone_does_not_allow_writes() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), manifest("capabilities = [\"sim-read\"]"));
    assert_eq!(month(&mut mods), []);
    assert!(log(&mods).iter().any(|l| l.contains("tax=Some(9.0)")));
}

/// A manifest with no `capabilities` is granted nothing: no commands get through.
#[test]
fn a_manifest_without_capabilities_reads_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), manifest(""));
    assert!(month(&mut mods).is_empty());
    // The month ran, and every read answered its default (no commands from a mod that never ran would prove nothing).
    let log = log(&mods);
    assert!(
        log.iter()
            .any(|l| l.contains("tax=None funding=None ordinance=false demand=0 wealth=0 crime=None traffic=None")),
        "{log:?}"
    );
}
