//! Object handlers (`runtime/objects.rs`, hook 78): what the game's object sites hand the mods. A change reaches the
//! native Parts of its kind and type and every handler that selects its kind, type and change, once each, in order;
//! a batching guest gets its records in one crossing per flush; identities are the host's and given only while a
//! mod listens; a late change is dropped; a handler without its capability is refused; a reload leaves exactly the
//! new load's handlers.

use std::io::Write;
use std::path::Path;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::site_objects::ObjectChange;
use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModError, ModId, ModPaths, Mods, Timing, run_inline};
use avenue_mod_api::registrar::ObjectHandlerSpec;
use avenue_mod_api::{
    BuildingPart, CellXZ, ChangeKind, Date, Hooks, LotConfigId, LotPart, ObjRef, ObjectChangeEvent, ObjectKind,
    Registrar, SimHost, TickEvent, object_events,
};
use zip::write::SimpleFileOptions;

use super::support::{Bare as World, entry, load, native, note, take_journal};

/// Journals every record as `<mod> h<handler> <kind> <change> <saved>.<generation> #<live>`.
fn journal(tag: &str, e: &ObjectChangeEvent) {
    let kind = format!("{:?}", e.object_kind().expect("a known kind")).to_lowercase();
    let change = format!("{:?}", e.change_kind().expect("a known change")).to_lowercase();
    note(format!("{tag} h{} {kind} {change} {}.{} #{}", e.handler, e.key.saved, e.key.generation, e.live.raw()));
}

/// One handler: lots of configuration 0x1234, created and removed.
#[derive(Default)]
struct Queue;

impl Hooks for Queue {
    fn register(&self, r: &mut dyn Registrar) {
        r.object_handler(ObjectHandlerSpec {
            handler: 1,
            kind: ObjectKind::Lot,
            type_filter: Some(0x1234),
            events: object_events::CREATED | object_events::REMOVED,
        });
    }
    fn object_changed(&self, _host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
        journal("q", e);
    }
}

/// One handler: every vehicle change.
#[derive(Default)]
struct Buses;

impl Hooks for Buses {
    fn register(&self, r: &mut dyn Registrar) {
        let all = object_events::ALL;
        r.object_handler(ObjectHandlerSpec { handler: 9, kind: ObjectKind::Vehicle, type_filter: None, events: all });
    }
    fn object_changed(&self, _host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
        journal("v", e);
    }
}

/// Native Parts on lot 7 and building 3, the pattern of `tests/parts.rs`.
struct Watch;

impl LotPart for Watch {
    fn placed(&self, _host: &mut dyn SimHost, lot: ObjRef) {
        note(format!("placed lot #{}", lot.raw()));
    }
    fn removed(&self, _host: &mut dyn SimHost, lot: ObjRef) {
        note(format!("removed lot #{}", lot.raw()));
    }
}

impl BuildingPart for Watch {
    fn built(&self, _host: &mut dyn SimHost, building: ObjRef) {
        note(format!("built building #{}", building.raw()));
    }
}

#[derive(Default)]
struct Parted;

impl Hooks for Parted {
    fn register(&self, r: &mut dyn Registrar) {
        r.lot_part(LotConfigId(7), Box::new(Watch));
        r.building_part(avenue_mod_api::BuildingTypeId(3), Box::new(Watch));
    }
}

#[derive(Default)]
struct Plain;

impl Hooks for Plain {
    fn register(&self, _r: &mut dyn Registrar) {}
}

fn one<H: Hooks + Default + 'static>(dir: &Path, id: &str, capabilities: &str) -> Mods {
    let linked = vec![Linked { locales: &[], manifest: native(id, capabilities, ""), entry: entry::<H> }];
    load(dir, linked, &[id], Timing::Deterministic)
}

fn change(
    kind: ObjectKind,
    change: ChangeKind,
    holder: u64,
    live: u64,
    type_id: u32,
    cell: (i32, i32),
) -> ObjectChange {
    ObjectChange {
        kind,
        change,
        holder: ObjRef::from_raw(holder),
        live: ObjRef::from_raw(live),
        type_id,
        cell: CellXZ { x: cell.0, z: cell.1 },
    }
}

fn lot(what: ChangeKind, live: u64, type_id: u32, cell: (i32, i32)) -> ObjectChange {
    change(ObjectKind::Lot, what, live, live, type_id, cell)
}

fn run(mods: &mut Mods, changes: &[ObjectChange]) {
    let mut out = Vec::new();
    for change in changes {
        mods.object_changed(&World, change, &mut out);
    }
}

/// Behaviour: a handler (lots of 0x1234, created and removed) gets exactly the creation and the removal of its lot,
/// with the host's key; the building on it, a lot of another type and an update reach it not.
#[test]
fn a_handler_gets_only_its_kind_type_and_events() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Queue>(dir.path(), "queue", "[\"sim-read\"]");
    assert_eq!(mods.object_handler_count("queue"), 1);
    run(
        &mut mods,
        &[
            lot(ChangeKind::Created, 11, 0x1234, (3, 4)),
            change(ObjectKind::Building, ChangeKind::Created, 11, 12, 0x1234, (3, 4)),
            lot(ChangeKind::Created, 13, 0x9999, (8, 8)),
            lot(ChangeKind::Updated, 11, 0x1234, (3, 4)),
            lot(ChangeKind::Removed, 11, 0x1234, (3, 4)),
        ],
    );
    assert_eq!(take_journal(), ["q h1 lot created 1.1 #11", "q h1 lot removed 1.1 #11"]);
}

/// Behaviour: a lot the game reports removed without a type (a demolished lot loses its configuration before it is
/// deleted) is removed as the type it was created with: its handler gets the removal; an unknown lot reported so is
/// dropped. Why: the bulldozer deletes a lot after clearing it; a handler filtered on the lot's type never heard the
/// removal of its own lot.
#[test]
fn a_lot_removed_without_its_type_is_removed_as_the_type_it_was_created_with() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Queue>(dir.path(), "queue", "[\"sim-read\"]");
    run(
        &mut mods,
        &[
            lot(ChangeKind::Created, 11, 0x1234, (3, 4)),
            lot(ChangeKind::Removed, 11, 0, (3, 4)),
            lot(ChangeKind::Removed, 15, 0, (5, 5)),
        ],
    );
    assert_eq!(take_journal(), ["q h1 lot created 1.1 #11", "q h1 lot removed 1.1 #11"]);
}

/// Behaviour: the native Parts fire from the object site: a lot creation calls `placed`, a building creation
/// `built`, a lot removal `removed`, each with the object's live handle.
#[test]
fn native_parts_fire_from_the_object_site() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Parted>(dir.path(), "parted", "[\"sim-read\"]");
    assert!(mods.wants_objects(ObjectKind::Lot) && mods.wants_objects(ObjectKind::Building));
    run(
        &mut mods,
        &[
            lot(ChangeKind::Created, 21, 7, (1, 1)),
            change(ObjectKind::Building, ChangeKind::Created, 21, 22, 3, (1, 1)),
            lot(ChangeKind::Removed, 21, 7, (1, 1)),
        ],
    );
    assert_eq!(take_journal(), ["placed lot #21", "built building #22", "removed lot #21"]);
}

/// Behaviour: with no handler and no Part, no kind is wanted, a change reaches nobody and no identity is given; a
/// vehicle handler makes only vehicles wanted.
/// Why: the engine skips building the change when nothing listens, and a vanilla save must gain no identity record.
#[test]
fn no_delivery_and_no_identity_without_a_matching_handler() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Plain>(dir.path(), "plain", "[\"sim-read\", \"traffic\"]");
    for kind in ObjectKind::ALL {
        assert!(!mods.wants_objects(kind), "{kind:?}");
    }
    run(&mut mods, &[lot(ChangeKind::Created, 11, 0x1234, (3, 4))]);
    assert!(take_journal().is_empty());
    assert_eq!(mods.saved_object_id(ObjRef::from_raw(11)), None, "nothing was allocated");
    assert_eq!(mods.object_ids_record(), None);

    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Buses>(dir.path(), "buses", "[\"sim-read\", \"traffic\"]");
    let wanted: Vec<ObjectKind> = ObjectKind::ALL.into_iter().filter(|&kind| mods.wants_objects(kind)).collect();
    assert_eq!(wanted, [ObjectKind::Vehicle]);
    run(
        &mut mods,
        &[
            lot(ChangeKind::Created, 11, 0x1234, (3, 4)),
            change(ObjectKind::Vehicle, ChangeKind::Created, 40, 40, 5, (0, 0)),
            change(ObjectKind::Vehicle, ChangeKind::Removed, 40, 40, 5, (0, 0)),
        ],
    );
    assert_eq!(take_journal(), ["v h9 vehicle created 0.1 #40", "v h9 vehicle removed 0.1 #40"]);
    assert_eq!(mods.object_ids_record(), None, "the lot nobody listens to got no id");
}

/// Behaviour: a lot removed and another made at the same anchor gets a new saved id and the next generation; the
/// saved id is what `saved_object_id` gives for the live handle, and the identities are a record to save.
#[test]
fn a_recycled_anchor_gets_a_new_saved_id_and_generation() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Queue>(dir.path(), "queue", "[\"sim-read\"]");
    run(&mut mods, &[lot(ChangeKind::Created, 11, 0x1234, (3, 4))]);
    assert_eq!(mods.saved_object_id(ObjRef::from_raw(11)), Some(1));
    run(&mut mods, &[lot(ChangeKind::Removed, 11, 0x1234, (3, 4)), lot(ChangeKind::Created, 12, 0x1234, (3, 4))]);
    assert_eq!(take_journal(), ["q h1 lot created 1.1 #11", "q h1 lot removed 1.1 #11", "q h1 lot created 2.2 #12"]);
    assert_eq!(mods.saved_object_id(ObjRef::from_raw(11)), None);
    assert_eq!(mods.saved_object_id(ObjRef::from_raw(12)), Some(2));
    assert!(mods.object_ids_record().is_some());
}

/// Behaviour: a change that names an object the host has no key for (a removal after the removal, an update of a
/// lot made while nobody listened) is dropped and counted, and reaches no mod.
#[test]
fn a_late_event_for_a_removed_key_is_dropped() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Queue>(dir.path(), "queue", "[\"sim-read\"]");
    run(
        &mut mods,
        &[
            lot(ChangeKind::Created, 11, 0x1234, (3, 4)),
            lot(ChangeKind::Removed, 11, 0x1234, (3, 4)),
            lot(ChangeKind::Removed, 11, 0x1234, (3, 4)),
            lot(ChangeKind::Updated, 11, 0x1234, (3, 4)),
            lot(ChangeKind::Removed, 77, 0x1234, (5, 5)),
        ],
    );
    assert_eq!(take_journal(), ["q h1 lot created 1.1 #11", "q h1 lot removed 1.1 #11"]);
    assert_eq!(mods.stale_object_events(), 3);
}

/// Behaviour: a live reload leaves exactly the new load's handler (one, not two), and the next change reaches the
/// mod once; a live disable leaves none and the kind is no longer wanted.
#[test]
fn a_package_reload_clears_the_registry() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Queue>(dir.path(), "queue", "[\"sim-read\"]");
    mods.reload_live("queue").expect("the mod reloads");
    assert_eq!(mods.object_handler_count("queue"), 1);
    run(&mut mods, &[lot(ChangeKind::Created, 11, 0x1234, (3, 4))]);
    assert_eq!(take_journal(), ["q h1 lot created 1.1 #11"]);
    mods.disable_live("queue").expect("the mod goes off");
    assert_eq!(mods.object_handler_count("queue"), 0);
    assert!(!mods.wants_objects(ObjectKind::Lot));
    run(&mut mods, &[lot(ChangeKind::Removed, 11, 0x1234, (3, 4))]);
    assert!(take_journal().is_empty());
}

fn declaration_problems(mods: &Mods) -> Vec<String> {
    mods.problems()
        .iter()
        .filter_map(|problem| match problem {
            ModError::Declaration { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

/// Behaviour: a lot handler without `sim-read`, and a vehicle handler without `traffic`, are refused at
/// registration with a problem naming the capability; the mod keeps no handler and nothing reaches it.
#[test]
fn an_object_handler_without_its_capability_is_refused() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Queue>(dir.path(), "queue", "[\"lots\"]");
    assert!(mods.is_running("queue"), "the mod still loads");
    assert_eq!(declaration_problems(&mods), ["the hook object_changed needs the capability \"sim-read\""]);
    assert_eq!(mods.object_handler_count("queue"), 0);
    assert!(!mods.wants_objects(ObjectKind::Lot));
    run(&mut mods, &[lot(ChangeKind::Created, 11, 0x1234, (3, 4))]);
    assert!(take_journal().is_empty());

    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Buses>(dir.path(), "buses", "[\"sim-read\"]");
    assert_eq!(declaration_problems(&mods), ["the vehicle object handler 9 needs the capability \"traffic\""]);
    assert_eq!(mods.object_handler_count("buses"), 0);
    assert!(!mods.wants_objects(ObjectKind::Vehicle));
    run(&mut mods, &[change(ObjectKind::Vehicle, ChangeKind::Created, 40, 40, 5, (0, 0))]);
    assert!(take_journal().is_empty());
}

/// Behaviour: the restore pass after a city opened: the saved identities are matched to the live lots, a lot still
/// there gets `restored` with its saved key, and a saved lot no longer there gets `removed`.
/// Why: this is what keeps a guest's per-object state across a save and drops the ghosts of lots lost meanwhile.
#[test]
fn the_restore_pass_restores_live_lots_and_removes_ghosts() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Queue>(dir.path(), "queue", "[\"sim-read\"]");
    run(&mut mods, &[lot(ChangeKind::Created, 11, 0x1234, (3, 4)), lot(ChangeKind::Created, 12, 0x1234, (6, 6))]);
    let record = mods.object_ids_record().expect("two ids were given");
    take_journal();
    mods.open_object_ids(Some(&record)).expect("the record decodes");
    let mut out = Vec::new();
    mods.objects_restored(&World, &[lot(ChangeKind::Restored, 50, 0x1234, (3, 4))], None, &mut out);
    assert_eq!(take_journal(), ["q h1 lot removed 2.1 #0"], "the handler takes created and removed only");
    assert_eq!(mods.saved_object_id(ObjRef::from_raw(50)), Some(1));
    assert!(mods.open_object_ids(Some(&[9, 9])).is_err());
}

/// The `abi2_batch.wat` guest (ABI v2, batched notices) with one object handler declared in `mod_register`: lots
/// of 0x1234, created and removed (declaration 7, the bytes of `ObjectHandlerSpec`).
fn load_batching_guest(dir: &Path) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let text = std::fs::read_to_string("tests/fixtures/abi2_batch.wat").expect("the fixture");
    let edits = [
        (
            "(import \"host\" \"log\" (func $log (param i32 i32)))",
            "(import \"host\" \"log\" (func $log (param i32 i32)))\n  \
             (import \"host\" \"declare\" (func $declare (param i32 i32 i32)))",
        ),
        (
            "(memory (export \"memory\") 3)",
            "(memory (export \"memory\") 3)\n  (data (i32.const 512) \"\\01\\00\\00\\00\\00\\01\\34\\12\\00\\00\\05\")",
        ),
        (
            "(func (export \"mod_register\")",
            "(func (export \"mod_register\")\n    (call $declare (i32.const 7) (i32.const 512) (i32.const 11))",
        ),
    ];
    let mut text = text;
    for (from, to) in edits {
        assert!(text.contains(from), "the fixture keeps {from}");
        text = text.replace(from, to);
    }
    let code = wat::parse_str(text).expect("valid text");
    let manifest = "id = \"guest\"\nname = \"guest\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\n\
                    capabilities = [\"sim-read\", \"traffic\"]\n";
    let file = std::fs::File::create(paths.mods_dir.join(format!("guest.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code.as_slice())] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("guest").expect("a valid id"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

/// Behaviour: a batching guest's records gather; at the next tick they cross once, as one batch of the three
/// selected records (an 8-byte header of hook 78 and 3 records of 38 bytes), and the call is charged once.
#[test]
fn a_batching_guest_gets_one_crossing_per_flush() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_batching_guest(dir.path());
    assert!(mods.is_running("guest"), "{:?}", mods.problems());
    assert_eq!(mods.object_handler_count("guest"), 1);
    run(
        &mut mods,
        &[
            lot(ChangeKind::Created, 11, 0x1234, (3, 4)),
            lot(ChangeKind::Created, 12, 0x9999, (5, 5)),
            lot(ChangeKind::Created, 13, 0x1234, (6, 6)),
            lot(ChangeKind::Removed, 11, 0x1234, (3, 4)),
        ],
    );
    assert!(mods.log_lines("guest").is_empty(), "nothing crosses before the flush");
    let mut out = Vec::new();
    mods.tick(&World, &mut TickEvent { date: Date::default(), speed: 1 }, f32::INFINITY, &mut out);
    assert_eq!(mods.log_lines("guest"), ["ffffffff 0000007a 0000004e"]);
    assert_eq!(mods.stats("guest").expect("loaded").calls, 1);
}

/// The station mod's one attachment page: every station's queue, by the station's saved id (contract §7: one compact
/// page on the city, not one attachment per object).
static QUEUES: avenue_mod_api::AttachmentType<Vec<u8>> =
    avenue_mod_api::AttachmentType::new("station", "queues", avenue_mod_api::Codec::<Vec<u8>>::BYTES);

/// How many waiting passengers one station serves per day.
const CAPACITY: u32 = 4;

fn read_queues(host: &dyn SimHost) -> std::collections::BTreeMap<u64, u32> {
    let bytes = QUEUES.get(host, avenue_mod_api::Holder::City).unwrap_or_default();
    bytes
        .chunks_exact(12)
        .map(|pair| {
            let (saved, waiting) = pair.split_at(8);
            (
                u64::from_le_bytes(saved.try_into().expect("8 bytes")),
                u32::from_le_bytes(waiting.try_into().expect("4 bytes")),
            )
        })
        .collect()
}

fn write_queues(host: &mut dyn SimHost, queues: &std::collections::BTreeMap<u64, u32>) {
    let mut bytes = Vec::with_capacity(queues.len() * 12);
    for (saved, waiting) in queues {
        bytes.extend_from_slice(&saved.to_le_bytes());
        bytes.extend_from_slice(&waiting.to_le_bytes());
    }
    QUEUES.set(host, avenue_mod_api::Holder::City, bytes);
}

/// The first durable component: a passenger queue per station lot (configuration 0x1234), keyed by the host's saved
/// id. A station made or restored has a queue (a new one empty, a restored one as saved), a removed one has none; each
/// month 10 passengers arrive at every station and each day a station serves up to [`CAPACITY`]. Journals
/// `<change> <saved>.<generation> <queues>` after each object record.
#[derive(Default)]
struct Station;

impl Hooks for Station {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(avenue_mod_api::Hook::Month);
        r.subscribe(avenue_mod_api::Hook::DayReady);
        r.attachment(&QUEUES);
        let events = object_events::ALL;
        r.object_handler(ObjectHandlerSpec { handler: 1, kind: ObjectKind::Lot, type_filter: Some(0x1234), events });
    }
    fn object_changed(&self, host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
        let mut queues = read_queues(host);
        let change = e.change_kind().expect("a known change");
        match change {
            ChangeKind::Created => {
                queues.insert(e.key.saved, 0);
            }
            ChangeKind::Restored => {
                queues.entry(e.key.saved).or_insert(0);
            }
            ChangeKind::Removed => {
                queues.remove(&e.key.saved);
            }
            ChangeKind::Updated => {}
        }
        write_queues(host, &queues);
        let change = format!("{change:?}").to_lowercase();
        note(format!("{change} {}.{} {queues:?}", e.key.saved, e.key.generation));
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut avenue_mod_api::MonthEvent) {
        let mut queues = read_queues(host);
        queues.values_mut().for_each(|waiting| *waiting += 10);
        write_queues(host, &queues);
    }
    fn day_ready(&self, host: &mut dyn SimHost, _e: &mut avenue_mod_api::DayEvent) {
        let mut queues = read_queues(host);
        queues.values_mut().for_each(|waiting| *waiting -= (*waiting).min(CAPACITY));
        write_queues(host, &queues);
        note(format!("served {queues:?}"));
    }
}

fn station_mod(dir: &Path) -> Mods {
    one::<Station>(dir, "station", "[\"sim-read\", \"persistence\"]")
}

fn month(mods: &mut Mods) {
    mods.month(&World, &mut avenue_mod_api::MonthEvent { date: Date::default() }, &mut Vec::new());
}

fn day(mods: &mut Mods) {
    mods.day_ready(&World, &mut avenue_mod_api::DayEvent { date: Date::default() }, &mut Vec::new());
}

/// Saves the city (the mods' records and the identities), closes it and opens it again with `live` as its lots, the
/// way the game does: records first, then the identities and the restore pass.
fn save_and_reopen(mods: &mut Mods, live: &[ObjectChange]) {
    let records = mods.city_saving();
    let ids = mods.object_ids_record().expect("the stations were given ids");
    mods.city_closed();
    mods.city_opened(records);
    mods.open_object_ids(Some(&ids)).expect("the identities decode");
    mods.objects_restored(&World, live, None, &mut Vec::new());
}

/// Behaviour: a station is built (queue 0), a month brings 10 passengers, a day serves 4 (capacity, not all); the city
/// is saved and opened again with the station's lot under a new live handle: it has the same saved id and its queue
/// is still 6; demolished, its queue is gone from the page, and the save no longer keeps it.
/// Why: the first durable component: per-object state that survives a save and leaves with its object.
#[test]
fn station_queue_build_enqueue_step_save_reload_demolish() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = station_mod(dir.path());
    run(&mut mods, &[lot(ChangeKind::Created, 11, 0x1234, (3, 4))]);
    month(&mut mods);
    day(&mut mods);
    assert_eq!(take_journal(), ["created 1.1 {1: 0}", "served {1: 6}"]);
    let before = mods.city_saving();

    save_and_reopen(&mut mods, &[lot(ChangeKind::Restored, 900, 0x1234, (3, 4))]);
    assert_eq!(take_journal(), ["restored 1.1 {1: 6}"], "the same saved id, the queue as saved");
    assert_eq!(mods.saved_object_id(ObjRef::from_raw(900)), Some(1));
    assert_eq!(mods.city_saving(), before, "the page and the generator come back exactly");
    day(&mut mods);
    day(&mut mods);
    assert_eq!(take_journal(), ["served {1: 2}", "served {1: 0}"], "a day serves what waits, up to the capacity");

    run(&mut mods, &[lot(ChangeKind::Removed, 900, 0x1234, (3, 4))]);
    assert_eq!(take_journal(), ["removed 1.1 {}"], "the queue left with its station");
    day(&mut mods);
    assert_eq!(take_journal(), ["served {}"], "no ghost queue is served");
    assert_ne!(mods.city_saving(), before, "the save no longer keeps the queue");
    assert_eq!(mods.object_ids_record().map(|bytes| bytes.len()), Some(30), "the identities keep no anchor");
}

/// Behaviour: a station demolished and another built at the same anchor gets a new saved id (and generation 2) and an
/// empty queue; the old id has no queue.
/// Why: a queue keyed by the anchor cell would hand the new station the old one's passengers.
#[test]
fn station_queue_recycled_anchor_starts_empty() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = station_mod(dir.path());
    run(&mut mods, &[lot(ChangeKind::Created, 11, 0x1234, (3, 4))]);
    month(&mut mods);
    run(&mut mods, &[lot(ChangeKind::Removed, 11, 0x1234, (3, 4)), lot(ChangeKind::Created, 12, 0x1234, (3, 4))]);
    assert_eq!(take_journal(), ["created 1.1 {1: 0}", "removed 1.1 {}", "created 2.2 {2: 0}"]);
}

/// Behaviour: a live disable and enable of the station mod keeps its page (parked while off), leaves exactly one
/// handler, and the next station built reaches the mod once.
/// Why: a package reload must neither lose the queues nor double the deliveries.
#[test]
fn station_queue_package_reload_keeps_state_without_duplicate_handlers() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = station_mod(dir.path());
    run(&mut mods, &[lot(ChangeKind::Created, 11, 0x1234, (3, 4))]);
    month(&mut mods);
    take_journal();
    mods.disable_live("station").expect("the mod goes off");
    run(&mut mods, &[lot(ChangeKind::Created, 13, 0x1234, (9, 9))]);
    assert!(take_journal().is_empty(), "nothing reaches a mod that is off");
    mods.enable_live("station").expect("the mod comes back");
    assert_eq!(mods.object_handler_count("station"), 1);
    run(&mut mods, &[lot(ChangeKind::Created, 12, 0x1234, (6, 6))]);
    assert_eq!(take_journal(), ["created 2.1 {1: 10, 2: 0}"], "once, with the queues kept");
}

/// Behaviour: a city saved with two stations and opened with only one of their lots still there: the station there is
/// restored with its queue, the other is removed (once) and its queue leaves the page.
/// Why: a lot lost meanwhile (an external edit, a missing plugin) must not leave a ghost queue.
#[test]
fn station_queue_restore_drops_ghosts() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = station_mod(dir.path());
    run(&mut mods, &[lot(ChangeKind::Created, 11, 0x1234, (3, 4)), lot(ChangeKind::Created, 12, 0x1234, (6, 6))]);
    month(&mut mods);
    take_journal();
    save_and_reopen(&mut mods, &[lot(ChangeKind::Restored, 900, 0x1234, (3, 4))]);
    assert_eq!(take_journal(), ["restored 1.1 {1: 10, 2: 10}", "removed 2.1 {1: 10}"]);
    day(&mut mods);
    assert_eq!(take_journal(), ["served {1: 6}"]);
}

/// Behaviour: closing the city forgets its identities: no live handle keeps a saved id, there is nothing to save, and
/// the next city's first lot starts again at saved id 1, generation 1.
/// Why: a new city opened after another must neither inherit nor save the closed city's ids.
#[test]
fn closing_the_city_forgets_the_identities() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = one::<Queue>(dir.path(), "queue", "[\"sim-read\"]");
    run(&mut mods, &[lot(ChangeKind::Created, 11, 0x1234, (3, 4)), lot(ChangeKind::Created, 12, 0x1234, (6, 6))]);
    mods.city_closed();
    assert_eq!(mods.saved_object_id(ObjRef::from_raw(11)), None, "a handle of the closed city is nobody");
    assert_eq!(mods.object_ids_record(), None, "the next city saves no identity it did not give");
    run(&mut mods, &[lot(ChangeKind::Created, 21, 0x1234, (3, 4))]);
    assert_eq!(take_journal(), ["q h1 lot created 1.1 #11", "q h1 lot created 2.1 #12", "q h1 lot created 1.1 #21"]);
}

/// The game's live objects as the engine's walk gives them: two station lots.
fn two_station_lots() -> Vec<ObjectChange> {
    vec![lot(ChangeKind::Restored, 11, 0x1234, (3, 4)), lot(ChangeKind::Restored, 13, 0x1234, (9, 9))]
}

/// Behaviour: a mod with object handlers enabled live is restored every live object, alone: a lot followed before
/// keeps its saved id, a lot made while nobody listened gets one now; a live reload restores them again with the same
/// ids, once each.
/// Why: a mod switched on in a running city must learn the objects already there, or its per-object state starts
/// empty and the objects it never heard of have no key for their attachments.
#[test]
fn a_mod_enabled_live_gets_the_live_objects_restored() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = station_mod(dir.path());
    run(&mut mods, &[lot(ChangeKind::Created, 11, 0x1234, (3, 4))]);
    mods.disable_live("station").expect("the mod goes off");
    run(&mut mods, &[lot(ChangeKind::Created, 13, 0x1234, (9, 9))]);
    assert_eq!(mods.saved_object_id(ObjRef::from_raw(13)), None, "nobody listened: no key");
    take_journal();
    av_mods::site_objects::set_object_walk(Some(two_station_lots));
    mods.enable_live("station").expect("the mod comes back");
    assert_eq!(take_journal(), ["restored 1.1 {1: 0}", "restored 2.1 {1: 0, 2: 0}"]);
    assert_eq!(mods.saved_object_id(ObjRef::from_raw(13)), Some(2));
    mods.reload_live("station").expect("the mod reloads");
    av_mods::site_objects::set_object_walk(None);
    assert_eq!(take_journal(), ["restored 1.1 {1: 0, 2: 0}", "restored 2.1 {1: 0, 2: 0}"]);
}
