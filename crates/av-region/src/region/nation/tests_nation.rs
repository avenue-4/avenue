//! Behaviour of the nation over real region directories: discovering regions on disk (the region screen's read
//! path and the game's nation object), reading region.ini and the city records of each region, choosing, adding
//! and deleting regions, matching the region named in the preferences, and the nation's own save record and
//! messages. Every test works in its own temporary regions directory.

use super::*;
use crate::region::region::{REGIONAL_CITY_GROUP, REGIONAL_CITY_TYPE, Region, RegionImpl};
use crate::region::regional_city::tests_read::bytes_of;
use crate::region::regional_city::{BytesIStream, RegionalCity};
use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use av_iface::*;
use framework::message2::{MessageRef, MessageTarget2Interface, StandardMessage};
use persist::dbpf::TGI;
use persist::dbpf_writer::DBPFWriter;
use std::cell::RefCell;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A temporary regions directory, removed when dropped.
struct Regions(PathBuf);

impl Regions {
    fn new(tag: &str) -> Regions {
        let d = std::env::temp_dir().join(format!("sc4region_nation_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Regions(d)
    }

    /// The directory with a trailing slash, as the game passes it.
    fn dir(&self) -> String {
        format!("{}/", self.0.display())
    }

    /// Creates the region directory `name`, with a region.ini holding `ini` when given.
    fn region(&self, name: &str, ini: Option<&str>) -> PathBuf {
        let d = self.0.join(name);
        std::fs::create_dir_all(&d).unwrap();
        if let Some(text) = ini {
            std::fs::write(d.join("region.ini"), text).unwrap();
        }
        d
    }
}

impl Drop for Regions {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The record bytes of an established regional city at `(x, y)` of `w` x `h` units with the given population, as a
/// city save stores them: a leading u16, then the city's fields.
fn city_record(x: i32, y: i32, w: i32, h: i32, population: i32) -> Vec<u8> {
    let c = RegionalCity::new();
    {
        let mut d = c.data.borrow_mut();
        (d.tile_x, d.tile_y, d.size_x, d.size_y, d.population) = (x, y, w, h, population);
        d.established = 1;
    }
    let mut rec = vec![1, 0];
    rec.extend(bytes_of(&c));
    rec
}

/// A city save (DBPF) holding `records`.
fn save(records: &[(TGI, Vec<u8>)]) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    for (tgi, data) in records {
        w.write_record(&mut out, *tgi, data).unwrap();
    }
    w.flush(&mut out).unwrap();
    out.into_inner()
}

fn city_save(x: i32, y: i32, w: i32, h: i32, population: i32) -> Vec<u8> {
    let tgi = TGI { type_id: REGIONAL_CITY_TYPE, group_id: REGIONAL_CITY_GROUP, instance_id: 0 };
    save(&[(tgi, city_record(x, y, w, h, population))])
}

/// An app that answers the regions directory and the nation, the two things the region code asks it.
struct App {
    dir: String,
    nation: RefCell<Option<Rc<dyn NationInterface>>>,
}

impl Object for App {}

impl FakeApplicationInterface for App {
    fn get_nation(&self) -> Option<Rc<dyn NationInterface>> {
        self.nation.borrow().clone()
    }
    fn get_regions_directory(&self, out: &mut EngineString) {
        *out = EngineString::from_str(&self.dir);
    }
}

/// Installs an app over `dir` whose nation is `nation`, and points the nation's shared directory at `dir`; both
/// are cleared when dropped.
struct Installed;

impl Installed {
    fn new(dir: &str, nation: &Rc<NationImpl>) -> Installed {
        set_region_directory(dir);
        let app = App { dir: dir.to_string(), nation: RefCell::new(Some(nation.clone() as Rc<dyn NationInterface>)) };
        ctx().set_app(Some(Rc::new(app) as Rc<dyn ApplicationInterface>));
        Installed
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        ctx().set_app(None);
        set_region_directory("");
    }
}

fn names(n: &NationImpl) -> Vec<String> {
    (0..NationInterface::get_region_count(n).trunc::<u32>())
        .map(|i| NationInterface::get_region(n, i).unwrap().get_directory_name().as_str().to_string())
        .collect()
}

// --- The region screen's read path --------------------------------------------------------------------------------

/// Behaviour: only subdirectories holding a region.ini are regions; they are listed sorted by name, files and other
/// directories are skipped, and the first one becomes active.
/// Why: the region screen lists the regions in name order and opens the first one when the preferences name none.
#[test]
fn read_path_discovers_regions_sorted_by_name() {
    let r = Regions::new("discover");
    r.region("Zeta", Some("[Regional Settings]\nName = Zeta Bay\n"));
    r.region("Alpha", Some("[Regional Settings]\nName = Alpha Plains\n"));
    r.region("NoIni", None);
    r.region("Downloads", None);
    std::fs::write(r.0.join("stray.txt"), "x").unwrap();
    let n = Nation::new();
    assert!(n.init_with_directory(&r.dir()));
    assert_eq!(n.region_names(), ["Alpha", "Zeta"]);
    assert_eq!(n.get_region_count(), 2);
    assert_eq!(n.get_active_region_index(), 0);
    assert_eq!(n.get_region_directory(), r.dir());
    assert_eq!(n.get_active_region().unwrap().name().as_deref(), Some("Alpha Plains"));
    assert_eq!(n.get_region(1).unwrap().name().as_deref(), Some("Zeta Bay"));
}

/// Behaviour: a missing regions directory fails and leaves no region; an empty one succeeds with no active
/// region.
/// Why: a first run has no regions yet; the screen must show an empty list rather than an index into nothing.
#[test]
fn read_path_missing_or_empty_directory() {
    let n = Nation::new();
    assert!(!n.init_with_directory("/nonexistent/av-region/regions/"));
    assert_eq!((n.get_region_count(), n.get_active_region_index()), (0, -1));
    let r = Regions::new("empty");
    assert!(n.init_with_directory(&r.dir()));
    assert_eq!((n.get_region_count(), n.get_active_region_index()), (0, -1));
    assert!(n.get_active_region().is_none());
    assert!(!Nation::new().init(), "without the app there is no regions directory");
}

/// Behaviour: only an index inside the list can become active; negative and past-the-end lookups give no region.
/// Why: the region picker sends whatever index the user clicked; an out-of-range one must be refused.
#[test]
fn read_path_active_region_bounds() {
    let r = Regions::new("bounds");
    for name in ["A", "B", "C"] {
        r.region(name, Some("[Regional Settings]\n"));
    }
    let n = Nation::new();
    assert!(n.init_with_directory(&r.dir()));
    assert!(n.set_active_region(2));
    assert_eq!(n.get_active_region_index(), 2);
    for bad in [-1, 3, i32::MAX, i32::MIN] {
        assert!(!n.set_active_region(bad), "index {bad}");
        assert!(n.get_region(bad).is_none(), "index {bad}");
    }
    assert_eq!(n.get_active_region_index(), 2, "a refused index keeps the active one");
}

/// Behaviour: loading again after a region was removed from disk drops it and makes the first region active.
/// Why: the region screen reloads the list after a region is deleted; it must not keep a stale entry.
#[test]
fn read_path_reload_follows_the_disk() {
    let r = Regions::new("reload");
    r.region("A", Some("[Regional Settings]\n"));
    let b = r.region("B", Some("[Regional Settings]\n"));
    let n = Nation::new();
    assert!(n.init_with_directory(&r.dir()));
    assert!(n.set_active_region(1));
    std::fs::remove_dir_all(b).unwrap();
    assert!(n.load_regions());
    assert_eq!(n.region_names(), ["A"]);
    assert_eq!(n.get_active_region_index(), 0);
}

/// Behaviour: region.ini is read only inside the `[Regional Settings]` section (matched case-insensitively); keys
/// and values are trimmed, lines without `=` are skipped, a value keeps any later `=`, and `Name` is looked up
/// case-sensitively.
/// Why: region.ini files are hand-edited by players; other sections and stray lines must not leak into the name.
#[test]
fn region_ini_reads_only_the_regional_settings_section() {
    let r = Regions::new("ini");
    let d = r.region(
        "R",
        Some(
            "Name = Outside\n[Other]\nName = Wrong\n[regional settings]\n  Name   =  Sunny = Isles  \njunk line\n\
             Terrain type=1\n[Later]\nWater Min = 9\n",
        ),
    );
    let region = Region::new();
    assert!(region.init(d.to_str().unwrap()));
    assert_eq!(region.name().as_deref(), Some("Sunny = Isles"));
    let settings = region.data.borrow().settings.clone();
    assert_eq!(settings, [("Name".to_string(), "Sunny = Isles".to_string()), ("Terrain type".into(), "1".into())]);
    let lower = r.region("L", Some("[Regional Settings]\nname = lower\n"));
    let region = Region::new();
    assert!(region.init(lower.to_str().unwrap()));
    assert_eq!(region.name(), None, "the key is case-sensitive");
    assert!(!Region::new().init(r.0.join("missing").to_str().unwrap()));
}

/// Behaviour: a region reads one city per `.sc4` file (any case of the extension) in path order, skipping files
/// that are not saves or have no regional city record; each city's population and footprint come from its record.
/// Why: the region screen draws every city from these records without loading the cities themselves, and a
/// damaged save must only lose its own entry.
#[test]
fn region_reads_city_records_and_skips_broken_saves() {
    let r = Regions::new("cities");
    let d = r.region("R", Some("[Regional Settings]\nName = R\n"));
    std::fs::write(d.join("b.sc4"), city_save(4, 0, 4, 4, 900)).unwrap();
    std::fs::write(d.join("A.SC4"), city_save(0, 0, 1, 1, 10)).unwrap();
    std::fs::write(d.join("broken.sc4"), b"not a save at all").unwrap();
    std::fs::write(d.join("empty.sc4"), save(&[(TGI { type_id: 1, group_id: 2, instance_id: 3 }, vec![0; 8])]))
        .unwrap();
    std::fs::write(d.join("notes.txt"), city_save(9, 9, 1, 1, 1)).unwrap();
    let region = Region::new();
    assert!(region.init(d.to_str().unwrap()));
    let paths: Vec<String> =
        region.city_paths().iter().map(|p| Path::new(p).file_name().unwrap().to_str().unwrap().to_string()).collect();
    assert_eq!(paths, ["A.SC4", "b.sc4"]);
    let cities = region.cities();
    assert_eq!(cities.iter().map(|c| c.get_population()).collect::<Vec<_>>(), [10, 900]);
    let (mut w, mut h) = (0, 0);
    cities[1].get_city_size(&mut w, &mut h);
    assert_eq!((w, h), (4, 4));
}

// --- The nation object ----------------------------------------------------------------------------------------------

/// Behaviour: every subdirectory of the regions directory is a region except `Downloads` (in any case); files are
/// skipped; each region gets its directory name as name and directory, then its region.ini name; an empty regions
/// directory adds none.
/// Why: `Downloads` holds cities moved out of their regions, not a region of its own.
#[test]
fn nation_load_regions_skips_downloads() {
    let r = Regions::new("load");
    r.region("Plains", Some("[Regional Settings]\nName=Green Plains\n"));
    r.region("Coast", None);
    r.region("downloads", None);
    std::fs::write(r.0.join("readme.txt"), "x").unwrap();
    let n = NationImpl::new();
    let _app = Installed::new(&r.dir(), &n);
    assert!(n.load_regions());
    let mut got = names(&n);
    got.sort();
    assert_eq!(got, ["Coast", "Plains"]);
    for i in 0..2 {
        let region = NationInterface::get_region(&*n, i).unwrap();
        let want = if region.get_directory_name().as_str() == "Plains" { "Green Plains" } else { "Coast" };
        assert_eq!(region.get_name().as_str(), want);
    }
    let empty = Regions::new("load_empty");
    let n = NationImpl::new();
    let _app = Installed::new(&empty.dir(), &n);
    assert!(!n.load_regions());
    assert_eq!(NationInterface::get_region_count(&*n), 0);
}

/// Behaviour: the active region is none for a negative or past-the-end index, and a missing entry in the list
/// reads as no region.
/// Why: the nation starts with index -1 while it chooses; callers must get `None`, not a panic.
#[test]
fn nation_region_lookups_are_bounded() {
    let n = NationImpl::new();
    assert!(NationInterface::get_active_region(&*n).is_none());
    n.active_region_index.set(-1);
    assert!(NationInterface::get_active_region(&*n).is_none());
    n.regions.borrow_mut().push(None);
    n.regions.borrow_mut().push(Some(RegionImpl::new() as Rc<dyn RegionInterface>));
    assert!(NationInterface::get_region(&*n, 0).is_none());
    assert!(NationInterface::get_region(&*n, 1).is_some());
    assert!(NationInterface::get_region(&*n, 2).is_none());
    assert!(NationInterface::get_region(&*n, u32::MAX).is_none());
    n.active_region_index.set(1);
    assert!(NationInterface::get_active_region(&*n).is_some());
    n.active_region_index.set(5);
    assert!(NationInterface::get_active_region(&*n).is_none());
}

/// Behaviour: activating another region shuts the old one down (which writes its region.ini back) and initialises
/// the new one; activating the active region does nothing.
/// Why: only one region is open at a time; its settings are saved when the player switches away.
#[test]
fn nation_switching_regions_shuts_down_the_old_one() {
    let r = Regions::new("switch");
    let a = r.region("A", None);
    let b = r.region("B", None);
    let n = NationImpl::new();
    let _app = Installed::new(&r.dir(), &n);
    for name in ["A", "B"] {
        n.regions.borrow_mut().push(Some(RegionImpl::new() as Rc<dyn RegionInterface>));
        let region = NationInterface::get_region(&*n, n.regions.borrow().len().trunc::<u32>() - 1).unwrap();
        region.set_name(&EngineString::from_str(name));
        region.set_directory_name(&EngineString::from_str(name));
    }
    NationInterface::get_region(&*n, 0).unwrap().init();
    NationInterface::set_active_region(&*n, 0);
    assert!(!a.join("region.ini").exists(), "re-activating the active region does nothing");
    NationInterface::set_active_region(&*n, 1);
    assert_eq!(NationInterface::get_active_region_index(&*n), 1);
    let ini = std::fs::read_to_string(a.join("region.ini")).unwrap();
    assert!(ini.contains("Name=A") || ini.contains("Name = A"), "region.ini written on shutdown: {ini}");
    assert!(!b.join("region.ini").exists(), "the new region is only opened");
    NationInterface::set_active_region(&*n, 0);
    assert!(b.join("region.ini").exists());
}

/// Behaviour: deleting the active last region removes its directory and activates the previous one; deleting the
/// active first region activates the next one, which then takes index 0.
/// Why: the region screen must always show an existing region after a delete.
#[test]
fn nation_delete_region_moves_the_active_index() {
    let r = Regions::new("delete");
    for name in ["A", "B", "C"] {
        r.region(name, Some("[Regional Settings]\n"));
    }
    let n = NationImpl::new();
    let _app = Installed::new(&r.dir(), &n);
    for name in ["A", "B", "C"] {
        let region: Rc<dyn RegionInterface> = RegionImpl::new();
        region.set_name(&EngineString::from_str(name));
        region.set_directory_name(&EngineString::from_str(name));
        n.regions.borrow_mut().push(Some(region));
    }
    NationInterface::delete_region(&*n, 2);
    assert_eq!(names(&n), ["A", "B"]);
    assert_eq!(NationInterface::get_active_region_index(&*n), 1);
    assert!(!r.0.join("C").exists());
    NationInterface::set_active_region(&*n, 0);
    NationInterface::delete_region(&*n, 0);
    assert_eq!(names(&n), ["B"]);
    assert_eq!(NationInterface::get_active_region_index(&*n), 0);
    assert!(!r.0.join("A").exists());
    assert!(r.0.join("B").exists());
}

/// Behaviour: adding a region appends it, returns its index and creates its directory; a second region of the
/// same name gets a numbered directory.
/// Why: the player may name two regions alike; their files must never share a directory.
#[test]
fn nation_add_new_region_appends_with_a_free_directory() {
    let r = Regions::new("add");
    let n = NationImpl::new();
    let _app = Installed::new(&r.dir(), &n);
    assert_eq!(NationInterface::add_new_region(&*n, &EngineString::from_str("New Land")), 0);
    assert_eq!(NationInterface::add_new_region(&*n, &EngineString::from_str("New Land")), 1);
    assert_eq!(names(&n), ["New Land", "New Land (2)"]);
    assert!(r.0.join("New Land").is_dir() && r.0.join("New Land (2)").is_dir());
    assert_eq!(NationInterface::get_region(&*n, 1).unwrap().get_name().as_str(), "New Land");
}

/// Behaviour: the preferences' region setting matches a region by the first 64 bytes of its name, up to the
/// setting's first NUL; no match gives `None` and the preference lookup's default index 0.
/// Why: the preferences store the name in a 64-byte field; a longer name is cut there and must still match.
#[test]
fn nation_matches_the_preferred_region_by_name() {
    let n = NationImpl::new();
    let long = "L".repeat(70);
    for name in ["Alpha", "Beta", long.as_str()] {
        let region: Rc<dyn RegionInterface> = RegionImpl::new();
        region.set_name(&EngineString::from_str(name));
        n.regions.borrow_mut().push(Some(region));
    }
    let field = |s: &str| {
        let mut f = [0u8; 64];
        let b = s.as_bytes();
        let k = b.len().min(64);
        f[..k].copy_from_slice(&b[..k]);
        f
    };
    assert_eq!(n.index_of_region_named(&field("Beta")), Some(1));
    assert_eq!(n.index_of_region_named(&field("Alpha")), Some(0));
    assert_eq!(n.index_of_region_named(&field(&long)), Some(2), "a full field without a NUL");
    assert_eq!(n.index_of_region_named(&field("Alph")), None, "a prefix is not a match");
    assert_eq!(n.index_of_region_named(&field("alpha")), None, "the match is case-sensitive");
    assert_eq!(n.index_of_region_named(b"Beta\0garbage after the terminator"), Some(1));
    assert_eq!(n.index_of_region_named(&[0; 64]), None, "no region has an empty name");
}

/// An output stream that keeps the bytes written to it.
#[derive(Default)]
struct Out(RefCell<Vec<u8>>);

impl Object for Out {}

impl av_testkit::api::FakeOStream for Out {
    fn set_uint16(&self, v: u16) -> bool {
        self.0.borrow_mut().extend_from_slice(&v.to_le_bytes());
        true
    }
    fn get_error(&self) -> bool {
        false
    }
}

/// Behaviour: the nation's record is a version number 1; reading accepts only version 1, and a truncated or
/// empty stream is refused.
/// Why: the record carries no data, so the version is the only thing that can be wrong.
#[test]
fn nation_record_is_version_1() {
    let n = NationImpl::new();
    let out = Out::default();
    assert!(NationInterface::write(&*n, &out));
    assert_eq!(*out.0.borrow(), 1u16.to_le_bytes());
    for (bytes, ok) in [(vec![1, 0], true), (vec![1, 0, 9, 9], true), (vec![2, 0], false), (vec![0, 0], false)] {
        assert_eq!(NationInterface::read(&*n, &BytesIStream::new(bytes.clone())), ok, "{bytes:?}");
    }
    for bytes in [vec![], vec![1]] {
        assert!(!NationInterface::read(&*n, &BytesIStream::new(bytes.clone())), "{bytes:?}");
    }
    assert_eq!(NationInterface::get_gzclsid(&*n).cast_unsigned(), CLSID_NATION);
}

/// Behaviour: both message entry points answer true; the preferences-exit message asks for the tutorial cities to
/// be reset, which does nothing without the app, and any other message is ignored.
/// Why: the message server keeps delivering to a target that answers true; a nation without its app (tools,
/// tests) must stay harmless.
#[test]
fn nation_messages_without_the_app_are_harmless() {
    let n = NationImpl::new();
    for id in [MSG_RESET_TUTORIAL_CITIES, MSG_NATION_A, MSG_NATION_B, 0x1234_5678] {
        let m = StandardMessage::with_type(id) as MessageRef;
        assert!(MessageTarget2Interface::do_message(&*n, &m));
        let legacy: Rc<dyn framework::message::Message2> = Rc::new(framework::message::StandardMessage::new(id));
        assert!(NationInterface::do_message(&*n, Some(&legacy)));
    }
    assert_eq!(MSG_RESET_TUTORIAL_CITIES, <msg::GamePrefsExit as MessageId>::ID);
}

/// Behaviour: without a resource manager the simulator tunables are three zero difficulty modifiers and no
/// economy curve.
/// Why: the economy modifier indexes the modifiers by difficulty (0 to 2); they must exist even when the
/// exemplar cannot be read.
#[test]
fn tunables_without_resources_are_three_zero_modifiers() {
    let n = NationImpl::new();
    assert_eq!(n.read_simulator_tunable_values(), 0);
    assert_eq!(*n.difficulty_modifiers.borrow(), [0.0; 3]);
    assert!(n.economy_curves.borrow().is_empty());
}

/// Behaviour: every demand type the tunables list gets an economy curve, created once; without the demand-type
/// list nothing is created.
/// Why: `GetEconomyModifier` looks a curve up by demand type and falls back only to type 0.
#[test]
fn tunables_create_one_curve_per_demand_type() {
    let n = NationImpl::new();
    let holder = av_testkit::FakePropertyHolder::default();
    n.apply_tunables(&holder);
    assert!(n.economy_curves.borrow().is_empty());
    holder.set(PROP_DEMAND_TYPES, av_testkit::FakeValue::Uint32s(vec![0x1010, 0x3110, 0x1010, 0]));
    n.apply_tunables(&holder);
    assert_eq!(n.economy_curves.borrow().keys().copied().collect::<Vec<_>>(), [0, 0x1010, 0x3110]);
}

/// Behaviour: copying region files reproduces the source tree (nested directories included) under the target,
/// creating directories as needed, and leaves each copy readable and writable by its owner.
/// Why: new user regions are copied from the install; read-only install files must become editable saves.
#[test]
fn copy_region_files_reproduces_the_tree() {
    let r = Regions::new("copy");
    let src = r.region("src", Some("[Regional Settings]\nName=Src\n"));
    std::fs::create_dir_all(src.join("Sub/Deep")).unwrap();
    std::fs::write(src.join("config.bmp"), b"BM").unwrap();
    std::fs::write(src.join("Sub/Deep/City.sc4"), b"DBPF").unwrap();
    let dst = r.0.join("dst");
    copy_region_files(&format!("{}/", dst.display()), &format!("{}/", src.display()));
    assert_eq!(std::fs::read(dst.join("region.ini")).unwrap(), std::fs::read(src.join("region.ini")).unwrap());
    assert_eq!(std::fs::read(dst.join("config.bmp")).unwrap(), b"BM");
    assert_eq!(std::fs::read(dst.join("Sub/Deep/City.sc4")).unwrap(), b"DBPF");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dst.join("Sub/Deep/City.sc4")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    copy_region_files(&format!("{}/", r.0.join("none").display()), "/nonexistent/av-region/src/");
    assert!(!r.0.join("none").exists(), "a missing source copies nothing");
}

/// Behaviour: copying the new user regions fails at once when the regions directory is unset or missing.
/// Why: without a regions directory there is nowhere to copy to, and the nation falls back to a starter region.
#[test]
fn copy_new_user_regions_needs_a_regions_directory() {
    let n = NationImpl::new();
    set_region_directory("");
    assert!(!n.copy_new_user_regions());
    set_region_directory("/nonexistent/av-region/regions/");
    assert!(!n.copy_new_user_regions());
    set_region_directory("");
}

/// Behaviour: the static setup takes the regions directory from the app, creates it and its `Downloads/`
/// directory, and records both; without the app it does nothing.
/// Why: cities that do not fit their region are moved to `Downloads/`, which must exist before the first move.
#[test]
fn static_init_creates_the_regions_and_downloads_directories() {
    let r = Regions::new("static");
    let dir = format!("{}/", r.0.join("Regions").display());
    let n = NationImpl::new();
    let _app = Installed::new(&dir, &n);
    set_region_directory("");
    assert!(NationImpl::static_init());
    assert_eq!(region_directory(), dir);
    assert!(r.0.join("Regions/Downloads").is_dir());
    assert_eq!(NationInterface::get_region_download_directory(&*n).as_str(), format!("{dir}Downloads/"));
    assert_eq!(NationInterface::get_region_directory(&*n).as_str(), dir);
    assert!(NationImpl::static_init(), "a second call does nothing");
}

/// Behaviour: initialising an initialised nation does nothing; shutting it down shuts the active region (writing
/// its region.ini), empties the region list and the economy curves, and a second shutdown does nothing.
/// Why: the app shuts the nation down once at exit; the open region's settings must be saved then.
#[test]
fn nation_shutdown_saves_the_active_region_and_empties_the_lists() {
    let r = Regions::new("shutdown");
    let d = r.region("Open", None);
    let n = NationImpl::new();
    let _app = Installed::new(&r.dir(), &n);
    let region: Rc<dyn RegionInterface> = RegionImpl::new();
    region.set_name(&EngineString::from_str("Open Region"));
    region.set_directory_name(&EngineString::from_str("Open"));
    region.init();
    n.regions.borrow_mut().push(Some(region));
    n.economy_curves.borrow_mut().insert(1, Box::new(ResponseCurve::new()));
    n.initialized.set(true);
    assert!(NationInterface::init(&*n), "already initialised");
    assert_eq!(NationInterface::get_region_count(&*n), 1);
    assert!(NationInterface::shutdown(&*n));
    assert!(std::fs::read_to_string(d.join("region.ini")).unwrap().contains("Open Region"));
    assert_eq!(NationInterface::get_region_count(&*n), 0);
    assert!(n.economy_curves.borrow().is_empty());
    assert!(!n.initialized.get());
    assert!(NationInterface::shutdown(&*n));
}

/// Behaviour: removing a region directory takes its whole tree; a missing directory is not an error.
/// Why: deleted regions must not come back empty because a stray file kept their directory alive.
#[test]
fn remove_directory_recursive_takes_the_whole_tree() {
    let r = Regions::new("remove");
    let d = r.region("Gone", Some("[Regional Settings]\n"));
    std::fs::create_dir_all(d.join("a/b")).unwrap();
    std::fs::write(d.join("a/b/.DS_Store"), b"x").unwrap();
    remove_directory_recursive(&format!("{}/", d.display()));
    assert!(!d.exists());
    remove_directory_recursive(&format!("{}/", d.display()));
}
