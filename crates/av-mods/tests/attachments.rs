//! Records saved with the city: the bytes, the round trip, absent mods, removed objects and the fixed keys.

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

use av_mods::{HolderKind, SavedRecord, added_system_id, record_key};
use avenue_mod_api::{
    API, AttachmentType, Codec, DayEvent, Holder, Hook, Hooks, MonthEvent, NativeMod, Registrar, SimHost, SystemId,
};

const KEEPER: &str = manifest!("keeper", "1.0.0", "");

static NOTE: AttachmentType<Vec<u8>> = AttachmentType::new("keeper", "note", Codec::<Vec<u8>>::BYTES);

struct Keeper;

impl Hooks for Keeper {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::DayReady);
        r.attachment(&NOTE);
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        NOTE.set(host, Holder::City, vec![1, 2, 3]);
        NOTE.set(host, Holder::Lot(ObjRef::from_raw(5)), vec![9]);
    }
    fn day_ready(&self, host: &mut dyn SimHost, _e: &mut DayEvent) {
        let city = NOTE.get(&*host, Holder::City);
        let lot = NOTE.get(&*host, Holder::Lot(ObjRef::from_raw(5)));
        let draw = host.rand();
        host.log(&format!("{city:?} {lot:?} {draw}"));
    }
}

fn entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Keeper) } }
}

fn keeper() -> (tempfile::TempDir, Mods) {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = start(
        dir.path(),
        vec![Linked { locales: &[], manifest: KEEPER, entry }],
        &[("keeper", "1.0.0")],
        Timing::Deterministic,
    );
    (dir, mods)
}

fn month(mods: &mut Mods) {
    mods.month(&World { population: 0 }, &mut MonthEvent { date: Date::default() }, &mut Vec::new());
}

fn day(mods: &mut Mods) {
    mods.day_ready(&World { population: 0 }, &mut DayEvent { date: Date::default() }, &mut Vec::new());
}

#[test]
fn saving_then_opening_gives_the_same_reads_and_the_same_draws() {
    let (_first_dir, mut first) = keeper();
    month(&mut first);
    let records = first.city_saving();
    day(&mut first);
    let (_second_dir, mut second) = keeper();
    second.city_opened(records);
    day(&mut second);
    assert_eq!(first.log_lines("keeper"), second.log_lines("keeper"));
    assert!(first.log_lines("keeper")[0].starts_with("Some([1, 2, 3]) Some([9]) "));
}

#[test]
fn the_record_of_a_fixed_store_is_these_bytes() {
    let (_dir, mut mods) = keeper();
    month(&mut mods);
    mods.object_removed(HolderKind::Lot, 5);
    let records = mods.city_saving();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].key, 0xd063_4cd2);
    assert_eq!(
        records[0].bytes,
        [
            1, 0, 6, 0, 0, 0, 107, 101, 101, 112, 101, 114, 211, 76, 99, 208, 185, 121, 55, 158, 1, 0, 0, 0, 4, 0, 0,
            0, 110, 111, 116, 101, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 3, 0, 0, 0, 1, 2, 3
        ]
    );
}

#[test]
fn the_record_of_an_absent_mod_comes_back_unchanged() {
    let (_dir, mut mods) = keeper();
    let foreign = SavedRecord { key: 7, bytes: vec![4, 5, 6] };
    mods.city_opened(vec![foreign.clone()]);
    let saved = mods.city_saving();
    assert!(saved.contains(&foreign));
    assert_eq!(saved.len(), 2);
}

#[test]
fn a_removed_object_loses_its_records_and_a_closed_city_loses_all() {
    let (_dir, mut mods) = keeper();
    month(&mut mods);
    mods.object_removed(HolderKind::Lot, 5);
    day(&mut mods);
    assert!(mods.log_lines("keeper")[0].starts_with("Some([1, 2, 3]) None "));
    mods.city_closed();
    day(&mut mods);
    assert!(mods.log_lines("keeper")[1].starts_with("None None "));
}

#[test]
fn keys_and_system_ids_of_fixed_inputs() {
    assert_eq!(record_key("a"), 97);
    assert_eq!(record_key("ab"), 3138);
    let id = ModId::new("adder").expect("a valid id");
    assert_eq!(added_system_id(&id, "extra"), SystemId(2_709_258_114));
}
