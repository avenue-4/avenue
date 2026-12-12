//! This exists only in Avenue. The mod host's records in the city's save are not part of the original game.
//! They are stored in the city's DBPF as extra records of type [`av_mods::RECORD_TYPE`] (group 0, instance = the
//! mod's record key).
//! With no loaded mod and no kept record, `city_saving` is empty and [`write_city_records`] does nothing at all, so
//! a vanilla save stays byte-identical to the original's.

use std::ffi::c_void;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{PersistDBSegment, PersistResourceKey, PersistResourceKeyList, PersistResourceKeyListInterface};
use av_mods::{RECORD_TYPE, SavedRecord, site};
use av_sim::budget_simulator::BudgetSimulator;
use framework::object::RoleLookup;

/// The reserved name of the host record that keeps the open city's object identities (`av_mods::site_objects`);
/// like the compatibility stamp it sits under [`RECORD_TYPE`] and is never a mod's.
pub const OBJECT_IDS_NAME: &str = "avenue.object_ids";

/// The key the object identities are saved under.
#[must_use]
pub fn object_ids_key() -> u32 {
    av_mods::record_key(OBJECT_IDS_NAME)
}

/// The reserved name of the host record that keeps the open city's mod ledger (`av_sim::budget_simulator::ModLedger`):
/// the year to date of each mod's budget lines and the transactions waiting for the month. Written only when a mod
/// posted to the ledger, so a vanilla save never gains it.
pub const LEDGER_NAME: &str = "avenue.ledger";

/// The key the mod ledger is saved under.
#[must_use]
pub fn ledger_key() -> u32 {
    av_mods::record_key(LEDGER_NAME)
}

thread_local! {
    /// The object identities of the save read last, until the opened city takes them ([`take_object_ids`]).
    static READ_OBJECT_IDS: std::cell::RefCell<Option<Vec<u8>>> = const { std::cell::RefCell::new(None) };
}

/// Writes the mod records into the open, writable `seg`, and the object identities when an object mod gave any;
/// touches nothing when there are none.
pub fn write_city_records(seg: &dyn PersistDBSegment) {
    write_city_records_with(seg, open_ledger_record());
}

/// The `avenue.ledger` record of the open city's budget; `None` with no city or an empty ledger.
fn open_ledger_record() -> Option<Vec<u8>> {
    let budget = ctx().try_city()?.get_budget_simulator()?;
    budget.role::<BudgetSimulator>()?.ledger_record()
}

/// [`write_city_records`] with the open city's ledger record `ledger`.
fn write_city_records_with(seg: &dyn PersistDBSegment, ledger: Option<Vec<u8>>) {
    let mut records = site::city_saving();
    // The host writes its identities and its ledger itself: never a copy kept under their keys.
    let (key, ledger_key) = (object_ids_key(), ledger_key());
    records.retain(|record| record.key != key && record.key != ledger_key);
    if let Some(bytes) = av_mods::site_objects::object_ids_record() {
        records.push(SavedRecord { key, bytes });
    }
    if let Some(bytes) = ledger {
        records.push(SavedRecord { key: ledger_key, bytes });
    }
    write_records(seg, &records);
}

/// The object identities of the save read last by [`read_city_records`], once; `None` for a save without them.
#[must_use]
pub fn take_object_ids() -> Option<Vec<u8>> {
    READ_OBJECT_IDS.with_borrow_mut(Option::take)
}

/// One record per entry, under (`RECORD_TYPE`, 0, key).
fn write_records(seg: &dyn PersistDBSegment, records: &[SavedRecord]) {
    for record in records {
        let key = PersistResourceKey { type_id: RECORD_TYPE, group_id: 0, instance_id: record.key };
        let mut bytes = record.bytes.clone();
        let len = u32::try_from(bytes.len()).expect("a mod record is smaller than 4 GiB");
        seg.write_record(&key, bytes.as_mut_ptr().cast::<c_void>(), len);
    }
}

/// The largest mod record read from a save. The size comes from the file, so a damaged one must not
/// decide how much memory is allocated.
const MAX_RECORD_SIZE: u32 = 64 * 1024 * 1024;

/// The mod records of the open `seg`; empty when the save has none (every save of the original).
/// A record claiming more than [`MAX_RECORD_SIZE`] is reported and left out. The object identities are not a mod's
/// record: they are set aside for the city to take ([`take_object_ids`]); nor is the mod ledger, handed to the budget
/// simulator the load reads next.
#[must_use]
pub fn read_city_records(seg: &dyn PersistDBSegment) -> Vec<SavedRecord> {
    let mut records = read_records(seg, MAX_RECORD_SIZE);
    let mut take = |key: u32| records.iter().position(|record| record.key == key).map(|at| records.remove(at).bytes);
    let (ids, ledger) = (take(object_ids_key()), take(ledger_key()));
    READ_OBJECT_IDS.set(ids);
    // The city's budget simulator, read next from the same save, takes it (none for a vanilla save).
    av_sim::budget_simulator::stash_ledger_record(ledger);
    records
}

fn read_records(seg: &dyn PersistDBSegment, max_size: u32) -> Vec<SavedRecord> {
    let list = PersistResourceKeyList::new();
    let as_list: Rc<dyn PersistResourceKeyListInterface> = list.clone();
    seg.get_resource_key_list(Some(&as_list), None);
    let mut records = Vec::new();
    for key in list.keys().into_iter().filter(|key| key.type_id == RECORD_TYPE) {
        let size = seg.get_record_size(&key);
        if size == u32::MAX {
            continue;
        }
        if size > max_size {
            crate::log_line!(
                "avenue: mod record {:08x}: {size} bytes is over the {max_size} byte limit",
                key.instance_id
            );
            continue;
        }
        let mut bytes = vec![0u8; size as usize];
        let mut read = size;
        if size != 0 && seg.read_record(&key, bytes.as_mut_ptr().cast::<c_void>(), &mut read) == u32::MAX {
            continue;
        }
        bytes.truncate(read as usize);
        records.push(SavedRecord { key: key.instance_id, bytes });
    }
    records
}

/// Why the last city that was refused could not be opened (see [`missing_required_mods`]); `None` after any city
/// that was not refused.
static LOAD_REFUSAL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Set while a refused open has not yet been followed by the region screen's fallback (see [`take_refused_open`]).
static REFUSED_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Records why the city being opened is refused, or clears it when it is not.
pub fn set_load_refusal(message: Option<String>) {
    REFUSED_OPEN.store(message.is_some(), std::sync::atomic::Ordering::Relaxed);
    *LOAD_REFUSAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = message;
}

/// The message of the last refused open, for the screen or a test; `None` when the last open was not refused.
#[must_use]
pub fn load_refusal() -> Option<String> {
    LOAD_REFUSAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

/// Whether the open that just failed was a refusal, once. The region screen answers a failed load with a brand new
/// city on the same tile; after a refusal that would replace the stamped city with an empty one, so the new city is
/// not made.
pub fn take_refused_open() -> bool {
    REFUSED_OPEN.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// The reason a city cannot be opened with the mods that run now, or `None` when it can.
///
/// A save made with a mod that declares `breaks_original_saves` carries a stamp naming that mod. Opening the city
/// without the mod would load it half broken, so every stamped mod must be running. The message names each missing
/// mod, its version and why it changes the save. A city saved under a ruleset needs that ruleset (same id, its saved
/// version or a later one): the message names the ruleset and its package first, in place of the package's own
/// line. With no mod session at all, no mod runs.
#[must_use]
pub fn missing_required_mods(records: &[SavedRecord]) -> Option<String> {
    let saved_ruleset = av_mods::Mods::saved_ruleset_in(records);
    let ruleset = saved_ruleset
        .as_ref()
        .and_then(|saved| site::with_mods(|mods| mods.ruleset_refusal(records)).unwrap_or_else(|| saved.refusal(None)));
    let package = saved_ruleset.filter(|_| ruleset.is_some()).map(|saved| saved.package);
    let missing: Vec<String> = av_mods::Mods::compat_stamp_in(records)
        .into_iter()
        .filter(|(id, ..)| package.as_ref() != Some(id))
        .filter(|(id, ..)| !site::with_mods(|mods| mods.is_running(id)).unwrap_or(false))
        .map(|(id, version, reason)| {
            let why = if reason.is_empty() {
                String::new()
            } else {
                format!(" (which changes save compatibility: {reason})")
            };
            format!("This city was saved with mod '{id}' {version}{why}. Enable '{id}' before opening this city.")
        })
        .collect();
    let lines: Vec<String> = ruleset.into_iter().chain(missing).collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::db_segment::DBSegmentPackedFile;
    use av_iface::EngineString;
    use av_mods::site::Session;
    use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
    use avenue_mod_api::{
        API, AttachmentType, CellXZ, Codec, Date, DayEvent, Holder, Hook, Hooks, Money, MonthEvent, NativeMod, ObjRef,
        Registrar, SimHost, ZoneType,
    };

    use super::*;

    const KEEPER: &str = "id = \"keeper\"\nname = \"keeper\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n\
                          [native]\nbuild = \"test\"\n";

    /// The keeper, declaring that it breaks the original game's saves.
    const BREAKING_KEEPER: &str = "id = \"keeper\"\nname = \"keeper\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n\
                                   [native]\nbuild = \"test\"\n[compatibility]\nbreaks_original_saves = true\n\
                                   reason = \"Adds zones the original cannot load\"\n";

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
        }
        fn day_ready(&self, host: &mut dyn SimHost, _e: &mut DayEvent) {
            let city = NOTE.get(&*host, Holder::City);
            let draw = host.rand();
            host.log(&format!("{city:?} {draw}"));
        }
    }

    fn entry() -> NativeMod {
        NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Keeper) } }
    }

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
    }

    /// A session with the `keeper` mod loaded, enabled and trusted, in a fresh folder.
    fn install_keeper(dir: &Path) {
        install_mod(dir, KEEPER, true);
    }

    /// A session with the `keeper` mod of manifest `manifest`, on or off, in a fresh folder.
    fn install_mod(dir: &Path, manifest: &'static str, enabled: bool) {
        let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).unwrap();
        std::fs::create_dir_all(&paths.settings_dir).unwrap();
        let mut choices = Choices::default();
        choices.set_enabled(ModId::new("keeper").unwrap(), enabled);
        choices.set_trusted("keeper@1.0.0".to_owned(), true);
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
        let mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![Linked { locales: &[], manifest, entry }],
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        site::install(Session { mods, world: Box::new(World) });
    }

    fn open_new(path: &Path) -> Rc<DBSegmentPackedFile> {
        let seg = DBSegmentPackedFile::new();
        assert!(seg.init());
        seg.set_path(&EngineString::from_str(path.to_str().unwrap()));
        assert!(PersistDBSegment::open(&*seg, false, true));
        seg
    }

    fn open_read(path: &Path) -> Rc<DBSegmentPackedFile> {
        let seg = DBSegmentPackedFile::new();
        assert!(seg.init());
        seg.set_path(&EngineString::from_str(path.to_str().unwrap()));
        assert!(PersistDBSegment::open(&*seg, true, false));
        seg
    }

    fn vanilla_record() -> (PersistResourceKey, Vec<u8>) {
        (PersistResourceKey { type_id: 0x1234, group_id: 5, instance_id: 6 }, vec![9, 8, 7, 6])
    }

    fn write_vanilla(seg: &dyn PersistDBSegment) {
        let (key, mut bytes) = vanilla_record();
        seg.write_record(&key, bytes.as_mut_ptr().cast::<c_void>(), 4);
    }

    /// Behaviour: a record whose size is over the limit is left out instead of being allocated.
    #[test]
    fn an_oversized_record_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.sc4");
        let seg = open_new(&path);
        write_records(&*seg, &[SavedRecord { key: 1, bytes: vec![1; 8] }, SavedRecord { key: 2, bytes: vec![2; 9] }]);
        seg.close();
        let records = read_records(&*open_read(&path), 8);
        assert_eq!(records.iter().map(|r| r.key).collect::<Vec<_>>(), [1]);
    }

    /// Behaviour: with no mod record, a save gets no record of the mod type and the same records as without the call.
    /// Why: port-only; saves must stay byte-identical to the original's when no mod is involved (no `site` session
    /// here means `city_saving` is empty and `write_city_records` never touches the segment).
    #[test]
    fn a_save_without_mod_records_gets_no_extra_record() {
        site::uninstall();
        let dir = tempfile::tempdir().unwrap();
        let (plain, with_call) = (dir.path().join("plain.sc4"), dir.path().join("call.sc4"));
        let seg = open_new(&plain);
        write_vanilla(&*seg);
        seg.close();
        let seg = open_new(&with_call);
        write_vanilla(&*seg);
        write_city_records(&*seg);
        seg.close();
        let (a, b) = (open_read(&plain), open_read(&with_call));
        assert!(read_city_records(&*b).is_empty());
        let keys = |seg: &DBSegmentPackedFile| {
            let list = PersistResourceKeyList::new();
            let as_list: Rc<dyn PersistResourceKeyListInterface> = list.clone();
            seg.get_resource_key_list(Some(&as_list), None);
            list.keys()
        };
        assert_eq!(keys(&a), keys(&b));
        assert!(keys(&b).iter().all(|key| key.type_id != RECORD_TYPE));
        let (key, bytes) = vanilla_record();
        for seg in [&a, &b] {
            let mut read = 4u32;
            let mut out = [0u8; 4];
            seg.read_record(&key, out.as_mut_ptr().cast::<c_void>(), &mut read);
            assert_eq!(out.to_vec(), bytes);
        }
    }

    /// Behaviour: with a mod running that listens to no object, lots made in the city give no identity and the save
    /// gains no `avenue.object_ids` record (only the mod's own); reading it back sets no identities aside.
    /// Why: port-only; the identity record exists for object mods alone, so a city without one saves as before.
    #[test]
    fn a_vanilla_save_gets_no_identity_record() {
        // The site's `ACTIVE` flag is the process's: one session test at a time.
        let _turn = crate::mod_boot::decide_turn();
        let dir = tempfile::tempdir().unwrap();
        install_keeper(dir.path());
        av_mods::site_objects::object_changed(|| av_mods::site_objects::ObjectChange {
            kind: avenue_mod_api::ObjectKind::Lot,
            change: avenue_mod_api::ChangeKind::Created,
            holder: ObjRef::from_raw(500),
            live: ObjRef::from_raw(500),
            type_id: 0x1234,
            cell: CellXZ { x: 3, z: 4 },
        });
        let path = dir.path().join("plain.sc4");
        let seg = open_new(&path);
        write_city_records(&*seg);
        seg.close();
        let list = PersistResourceKeyList::new();
        let as_list: Rc<dyn PersistResourceKeyListInterface> = list.clone();
        open_read(&path).get_resource_key_list(Some(&as_list), None);
        let keys: Vec<u32> = list.keys().iter().map(|key| key.instance_id).collect();
        assert_eq!(keys, [av_mods::record_key("keeper")], "the mod's record and nothing else");
        assert!(read_city_records(&*open_read(&path)).iter().all(|record| record.key != object_ids_key()));
        assert_eq!(take_object_ids(), None);
        site::uninstall();
    }

    /// Behaviour: a mod's record is written under (`RECORD_TYPE`, 0, key) and loads back with the same attachment
    /// bytes and the same generator state (so the same draws).
    /// Why: port-only; the whole point of the record is that a reloaded city continues exactly where it was saved.
    #[test]
    fn a_mod_record_round_trips_through_the_segment() {
        let dir = tempfile::tempdir().unwrap();
        install_keeper(dir.path());
        site::with_mods(|mods| {
            mods.month(&World, &mut MonthEvent { date: Date::default() }, &mut Vec::new());
        })
        .unwrap();
        let saved = site::city_saving();
        assert_eq!(saved.len(), 1);
        let path = dir.path().join("city.sc4");
        let seg = open_new(&path);
        write_vanilla(&*seg);
        write_city_records(&*seg);
        seg.close();
        let expected_draws = site::with_mods(|mods| {
            mods.day_ready(&World, &mut DayEvent { date: Date::default() }, &mut Vec::new());
            mods.log_lines("keeper").iter().map(|line| (*line).to_owned()).collect::<Vec<_>>()
        })
        .unwrap();

        let loaded = read_city_records(&*open_read(&path));
        assert_eq!(loaded, saved, "the exact record bytes come back");
        site::city_closed();
        site::city_opened(loaded);
        assert_eq!(site::city_saving(), saved, "the store and the generator state are restored");
        let draws = site::with_mods(|mods| {
            mods.day_ready(&World, &mut DayEvent { date: Date::default() }, &mut Vec::new());
            mods.log_lines("keeper").iter().map(|line| (*line).to_owned()).collect::<Vec<_>>()
        })
        .unwrap();
        assert_eq!(draws.last(), expected_draws.last());
        site::uninstall();
    }

    /// A budget simulator whose ledger holds a year to date of 1200 on `housing`'s levy and a levy of 300 waiting.
    fn posted_budget() -> Rc<BudgetSimulator> {
        use avenue_mod_api::ledger::{LedgerAccount, LedgerEntry, LedgerTransaction};
        let budget = BudgetSimulator::new();
        budget.ledger.borrow_mut().year_to_date.insert(("housing".to_owned(), "housing_levy".to_owned()), 1200);
        let entries = vec![
            LedgerEntry { account: LedgerAccount::CityFunds, amount: 300 },
            LedgerEntry { account: LedgerAccount::Mod { name: "households".to_owned() }, amount: -300 },
        ];
        budget.post_ledger("housing", &LedgerTransaction { line: "housing_levy".to_owned(), entries }).unwrap();
        budget
    }

    /// Reads a fresh budget simulator from the simulator record of `budget`, the way a load does after
    /// [`read_city_records`].
    fn reload_budget(budget: &BudgetSimulator) -> Rc<BudgetSimulator> {
        let ram = av_testkit::RamSegment::new();
        assert!(ram.write(budget, 0xe990_be01, 0, 1));
        let loaded = BudgetSimulator::new();
        assert!(ram.read(&*loaded, 0xe990_be01, 0, 1));
        loaded
    }

    /// Behaviour: a city whose ledger holds lines saves them under the reserved `avenue.ledger` key; the load never
    /// hands that record to the mods and gives it to the budget simulator it reads next, which comes back with the
    /// same year to date and waiting levy. A city no mod posted to saves no record at all, and its load leaves the
    /// budget's ledger empty.
    /// Why: 6.1d: the ledger's year to date survives a save and reload, and a vanilla save never gains the record.
    #[test]
    fn the_ledger_round_trips_and_a_vanilla_save_never_gains_it() {
        let _turn = crate::mod_boot::decide_turn();
        site::uninstall();
        let dir = tempfile::tempdir().unwrap();
        let budget = posted_budget();
        let path = dir.path().join("ledger.sc4");
        let seg = open_new(&path);
        write_vanilla(&*seg);
        write_city_records_with(&*seg, budget.ledger_record());
        seg.close();
        let list = PersistResourceKeyList::new();
        let as_list: Rc<dyn PersistResourceKeyListInterface> = list.clone();
        open_read(&path).get_resource_key_list(Some(&as_list), None);
        let ours: Vec<u32> =
            list.keys().iter().filter(|key| key.type_id == RECORD_TYPE).map(|key| key.instance_id).collect();
        assert_eq!(ours, [ledger_key()]);
        assert!(read_city_records(&*open_read(&path)).is_empty(), "the ledger is not a mod's record");
        let loaded = reload_budget(&budget);
        assert_eq!(*loaded.ledger.borrow(), *budget.ledger.borrow());
        assert_eq!(loaded.ledger_lines().len(), 1);

        let plain = dir.path().join("plain.sc4");
        let seg = open_new(&plain);
        write_vanilla(&*seg);
        write_city_records_with(&*seg, BudgetSimulator::new().ledger_record());
        seg.close();
        let list = PersistResourceKeyList::new();
        let as_list: Rc<dyn PersistResourceKeyListInterface> = list.clone();
        open_read(&plain).get_resource_key_list(Some(&as_list), None);
        assert!(list.keys().iter().all(|key| key.type_id != RECORD_TYPE), "a vanilla save gains no record");
        assert!(read_city_records(&*open_read(&plain)).is_empty());
        assert_eq!(reload_budget(&posted_budget()).ledger_record(), None, "the load restores an empty ledger");
    }

    /// The records of a city saved now, written to a file and read back the way a load does.
    fn save_and_read(path: &Path) -> Vec<SavedRecord> {
        let seg = open_new(path);
        write_vanilla(&*seg);
        write_city_records(&*seg);
        seg.close();
        read_city_records(&*open_read(path))
    }

    fn stamped(records: &[SavedRecord]) -> bool {
        records.iter().any(|r| r.key == av_mods::record_key("avenue.compat"))
    }

    /// Behaviour: a running mod that does not declare `breaks_original_saves` leaves no stamp in the save.
    /// Why: port-only; only a save that really needs a mod may be tied to it.
    #[test]
    fn a_mod_that_breaks_nothing_writes_no_stamp() {
        let dir = tempfile::tempdir().unwrap();
        install_keeper(dir.path());
        let records = save_and_read(&dir.path().join("plain.sc4"));
        assert!(!stamped(&records));
        assert_eq!(missing_required_mods(&records), None);
        site::uninstall();
    }

    /// Behaviour: a running save-breaking mod writes the stamp; with the mod still running the city may open; with
    /// the mod off (its record and the stamp both stay in the save) the open is refused naming the mod, its version
    /// and its reason; with no mod session at all it is refused too.
    /// Why: port-only; a city saved with such a mod must not open half broken without it.
    #[test]
    fn a_stamped_city_is_refused_without_its_mod() {
        let dir = tempfile::tempdir().unwrap();
        install_mod(dir.path(), BREAKING_KEEPER, true);
        let records = save_and_read(&dir.path().join("breaking.sc4"));
        assert!(stamped(&records));
        assert_eq!(missing_required_mods(&records), None, "the mod is running");
        site::uninstall();

        let off_dir = tempfile::tempdir().unwrap();
        install_mod(off_dir.path(), BREAKING_KEEPER, false);
        let message = missing_required_mods(&records).expect("the mod is off");
        assert!(message.contains("'keeper'") && message.contains("1.0.0"), "{message}");
        assert!(message.contains("Adds zones the original cannot load"), "{message}");
        assert!(message.contains("Enable 'keeper' before opening this city."), "{message}");
        site::uninstall();
        assert!(missing_required_mods(&records).is_some(), "no session means no mod runs");
    }

    /// Behaviour: the stamp survives a load and re-save with the mod off, so the city stays tied to the mod.
    /// Why: port-only; turning a mod off does not repair what it already changed in the city.
    #[test]
    fn the_stamp_survives_a_resave_with_the_mod_off() {
        let dir = tempfile::tempdir().unwrap();
        install_mod(dir.path(), BREAKING_KEEPER, true);
        let first = save_and_read(&dir.path().join("first.sc4"));
        site::uninstall();

        let off_dir = tempfile::tempdir().unwrap();
        install_mod(off_dir.path(), BREAKING_KEEPER, false);
        site::city_opened(first.clone());
        let second = save_and_read(&off_dir.path().join("second.sc4"));
        let key = av_mods::record_key("avenue.compat");
        let stamp = |records: &[SavedRecord]| records.iter().find(|r| r.key == key).map(|r| r.bytes.clone());
        assert!(stamp(&second).is_some());
        assert_eq!(stamp(&second), stamp(&first));
        site::uninstall();
    }

    /// The keeper as a ruleset package (API 1.3): its `[ruleset]` is `isle` version 2.
    const RULESET_KEEPER: &str = "id = \"keeper\"\nname = \"keeper\"\nversion = \"1.0.0\"\napi = \"1.3\"\n\
                                  kind = \"native\"\n[native]\nbuild = \"test\"\n[ruleset]\nid = \"isle\"\nversion = 2\n";

    /// Behaviour: a city saved while a ruleset runs opens while it runs; with the ruleset package off, or with no
    /// mod session, it is refused by one message naming the ruleset, its version and its package (not a second line
    /// for the package). Why: A6 6.6 / SCHEMA R8; a scenario's city must not open without its rules.
    #[test]
    fn a_city_saved_under_a_ruleset_is_refused_without_it() {
        let dir = tempfile::tempdir().unwrap();
        install_mod(dir.path(), RULESET_KEEPER, true);
        let records = save_and_read(&dir.path().join("ruleset.sc4"));
        assert!(stamped(&records));
        assert_eq!(missing_required_mods(&records), None, "the ruleset runs");
        site::uninstall();

        let off_dir = tempfile::tempdir().unwrap();
        install_mod(off_dir.path(), RULESET_KEEPER, false);
        let message = missing_required_mods(&records).expect("the ruleset is off");
        assert!(message.contains("ruleset 'isle' version 2 from mod 'keeper'"), "{message}");
        assert!(!message.contains("saved with mod 'keeper'"), "one line names the package: {message}");
        site::uninstall();
        let message = missing_required_mods(&records).expect("no session means no ruleset runs");
        assert!(message.contains("'isle'"), "{message}");
    }

    /// Behaviour: a damaged stamp never refuses a city or panics.
    #[test]
    fn a_damaged_stamp_does_not_refuse_the_city() {
        let key = av_mods::record_key("avenue.compat");
        for bytes in [vec![], vec![1], vec![1, 0, 1, 0, 255, 255, 255, 255], vec![7, 7, 7, 7, 7, 7]] {
            assert_eq!(missing_required_mods(&[SavedRecord { key, bytes }]), None);
        }
    }
}
