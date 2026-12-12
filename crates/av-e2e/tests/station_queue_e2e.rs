//! This contract runs only in Avenue: the first durable per-object component on the real game. A mod keeps a
//! passenger queue per bus stop lot, keyed by the host's saved object id (hook 78 `ObjectChanged` and the host record
//! `avenue.object_ids`), on one attachment page of the city. The stop is plopped through the catalog, the city runs
//! 30 days, is saved, quit and opened again: the stop comes back under the same saved id with the queue it had. Then
//! it is bulldozed: its queue leaves the page, the identities keep no anchor for it, and a second save and reload
//! brings nothing of it back.
//!
//! The mod is a native mod written against the public SDK (`avenue-mod-api`) and linked into a mod host that replaces
//! the booted one, as a restart with that choice would. The original game has no mods, so there is no original to
//! compare with.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Btn, Game, Menu, child, ids};
use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};
use avenue_mod_api::registrar::ObjectHandlerSpec;
use avenue_mod_api::{
    API, AttachmentType, ChangeKind, Codec, DayEvent, Holder, Hook, Hooks, NativeMod, ObjectChangeEvent, ObjectKind,
    Registrar, SimHost, Wire, object_events,
};

const ID: &str = "station_queue";
const VERSION: &str = "1.0.0";
const MANIFEST: &str = "id = \"station_queue\"\nname = \"station_queue\"\nversion = \"1.0.0\"\napi = \"1.0\"\n\
                        kind = \"native\"\ncapabilities = [\"sim-read\", \"persistence\"]\n[native]\nbuild = \"test\"\n";

/// The bus stop's catalog item and lot configuration id (scenarios/lua/catalog.lua).
const BUS_STOP: (Menu, u32) = (Menu::Transit, 0x0500_0001);
/// The tool class the bulldozer button makes current (crates/av-view/src/view3_d_win.rs).
const DEMOLISH_TOOL: &str = "cSC4ViewInputControlDemolish";
/// Passengers arriving at each stop per day, and how many a stop serves per day: a queue grows by one a day.
const ARRIVALS: u32 = 3;
const CAPACITY: u32 = 2;
/// The days the city runs between the plop and the save.
const DAYS: i64 = 30;

/// Every stop's queue, by the stop's saved id: one compact page on the city (contract §7).
static QUEUES: AttachmentType<Vec<u8>> = AttachmentType::new(ID, "queues", Codec::<Vec<u8>>::BYTES);

/// One object record the mod was handed, with the queues as they were after it.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    change: String,
    saved: u64,
    generation: u32,
    cell: (i32, i32),
    queues: BTreeMap<u64, u32>,
}

/// What the mod saw, for the test body (the mod runs on the game thread of the same process).
#[derive(Default)]
struct Log {
    records: Vec<Seen>,
    /// The queues as the mod last wrote them.
    queues: BTreeMap<u64, u32>,
    /// Days served while at least one stop stood.
    days: u32,
}

static LOG: Mutex<Log> = Mutex::new(Log { records: Vec::new(), queues: BTreeMap::new(), days: 0 });

fn log() -> MutexGuard<'static, Log> {
    LOG.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read_queues(host: &dyn SimHost) -> BTreeMap<u64, u32> {
    let bytes = QUEUES.get(host, Holder::City).unwrap_or_default();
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

fn write_queues(host: &mut dyn SimHost, queues: &BTreeMap<u64, u32>) {
    let mut bytes = Vec::with_capacity(queues.len() * 12);
    for (saved, waiting) in queues {
        bytes.extend_from_slice(&saved.to_le_bytes());
        bytes.extend_from_slice(&waiting.to_le_bytes());
    }
    QUEUES.set(host, Holder::City, bytes);
    log().queues = queues.clone();
}

/// A passenger queue per bus stop lot: a stop made has an empty queue, a restored one the queue as saved, a removed
/// one none; each day [`ARRIVALS`] passengers come to every stop and each stop serves up to [`CAPACITY`].
#[derive(Default)]
struct Station;

impl Hooks for Station {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::DayReady);
        r.attachment(&QUEUES);
        let events = object_events::ALL;
        let spec = ObjectHandlerSpec { handler: 1, kind: ObjectKind::Lot, type_filter: Some(BUS_STOP.1), events };
        r.object_handler(spec);
    }
    fn object_changed(&self, host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
        let mut queues = read_queues(host);
        let Some(change) = e.change_kind() else { return };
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
        let seen = Seen {
            change: format!("{change:?}").to_lowercase(),
            saved: e.key.saved,
            generation: e.key.generation,
            cell: (e.cell.x, e.cell.z),
            queues,
        };
        log().records.push(seen);
    }
    fn day_ready(&self, host: &mut dyn SimHost, _e: &mut DayEvent) {
        let mut queues = read_queues(host);
        for waiting in queues.values_mut() {
            *waiting += ARRIVALS;
            *waiting -= (*waiting).min(CAPACITY);
        }
        write_queues(host, &queues);
        if !queues.is_empty() {
            log().days += 1;
        }
    }
}

fn entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Station) } }
}

fn paths() -> ModPaths {
    let root = std::env::temp_dir().join(format!("av-e2e-station-queue-{}", std::process::id()));
    ModPaths { mods_dir: root.join("Mods"), settings_dir: root.join("ModSettings") }
}

/// Points the game at empty mod folders (runs in the child before the boot).
fn prepare_folders() {
    let paths = paths();
    let _ = std::fs::remove_dir_all(paths.mods_dir.parent().expect("a root"));
    std::fs::create_dir_all(&paths.mods_dir).expect("mods folder");
    std::fs::create_dir_all(&paths.settings_dir).expect("settings folder");
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("AVENUE_MODS", &paths.mods_dir);
        std::env::set_var("AVENUE_MODS_SETTINGS", &paths.settings_dir);
    }
}

/// Replaces the mod host with one started with the station mod enabled and trusted.
fn restart_with_station() -> Result<(), String> {
    let paths = paths();
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(ID).expect("id"), true);
    choices.set_trusted(format!("{ID}@{VERSION}"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices.toml");
    let mut session = av_mods::site::uninstall().ok_or("no mod session is installed")?;
    session.mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest: MANIFEST, entry }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    av_mods::site::install(session);
    Ok(())
}

/// The object records the mod was handed from index `from` on.
fn records_from(from: usize) -> Vec<Seen> {
    log().records.get(from..).map(<[Seen]>::to_vec).unwrap_or_default()
}

/// The anchors the open city's identities keep (the host record `avenue.object_ids`, read through the public wire
/// format): none while no id was ever given.
fn identity_anchors() -> Result<Vec<(i32, i32)>, String> {
    let record = av_mods::site::with_mods(|m| m.object_ids_record()).ok_or("no mod session is installed")?;
    let Some(bytes) = record else { return Ok(Vec::new()) };
    let mut input = bytes.as_slice();
    let bad = |e: avenue_mod_api::WireError| format!("avenue.object_ids does not decode: {e:?}");
    let _version = u16::decode(&mut input).map_err(bad)?;
    let _next_saved = u64::decode(&mut input).map_err(bad)?;
    let mut anchors = Vec::new();
    for _ in 0..u32::decode(&mut input).map_err(bad)? {
        anchors.push(<(i32, i32)>::decode(&mut input).map_err(bad)?);
        let _key_and_type = <(u64, u32, u32)>::decode(&mut input).map_err(bad)?;
    }
    Ok(anchors)
}

/// Picks the bus stop, clicks cell (x, z) with the place-lot tool, drops the tool and returns the placed lot.
fn plop_bus_stop(g: &Game, x: i32, z: i32) -> Result<LotInfo, String> {
    g.pick_item(BUS_STOP)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::PLACE_LOT),
        format!("the tool is {:?} after picking the bus stop", g.current_tool()),
    )?;
    g.map_click(x, z, Btn::Left)?;
    g.cancel()?;
    g.frames(2);
    let lots = g.city().lots_in(Area::new(x - 3, z - 3, x + 3, z + 3))?;
    match lots.iter().find(|l| l.config == BUS_STOP.1) {
        Some(l) => Ok(l.clone()),
        None => g.err(format!(
            "no bus stop near ({x}, {z}); lots there: {:?}",
            lots.iter().map(|l| (l.config, l.x, l.z)).collect::<Vec<_>>()
        )),
    }
}

/// Save, quit and open the open city again, the way a player does; paused after.
fn save_and_reload(g: &Game) -> Result<(), String> {
    let name = g.k.city_name().ok_or("no city name")?;
    g.pause();
    g.k.save_city()?;
    g.k.quit_city()?;
    g.reload_city(&name)?;
    g.ensure(g.in_city(), "the city did not open again")
}

/// Behaviour: a bus stop plopped while the station mod runs is `created` with a new saved id (generation 1) at its
/// lot's corner cell and an empty queue; after 30 days its queue holds one passenger per day served; saved, quit and
/// opened again, it is `restored` under the same saved id with that queue (and not created again). Bulldozed, it is
/// `removed`: its queue leaves the page and the identities keep no anchor at its cell; a second save and reload
/// restores nothing and a day later the page is still empty.
/// Why: port-only; per-object state of a mod must survive a save with its object and leave with it, on the game's
/// own plop, save, load and bulldoze paths (not only on the runtime's).
#[test]
fn a_bus_stop_queue_survives_save_and_reload_and_leaves_when_bulldozed() {
    child::before_boot(prepare_folders);
    child::run(
        concat!(module_path!(), "::a_bus_stop_queue_survives_save_and_reload_and_leaves_when_bulldozed"),
        |g: &mut Game| -> Result<(), String> {
            restart_with_station()?;
            g.ensure(av_mods::site::with_mods(|m| m.is_running(ID)) == Some(true), "the station mod is not running")?;
            g.load_template(av_e2e::Template::FlatEmpty)?;
            g.setup().funds(1_000_000)?;
            g.show_cells(4, 4, 34, 24)?;

            // Plop: one record, a new id, an empty queue.
            let start = log().records.len();
            let stop = plop_bus_stop(g, 16, 12)?;
            g.wait_until("the stop's created record", 60, |_| !records_from(start).is_empty())?;
            let made = records_from(start);
            g.ensure(made.len() == 1, format!("the plop handed the mod {made:?}"))?;
            let made = made[0].clone();
            let corner = (stop.rect.0.min(stop.rect.2), stop.rect.1.min(stop.rect.3));
            g.ensure(
                made.change == "created" && made.generation == 1 && made.cell == corner,
                format!("the plop record is {made:?}; the lot covers {:?}", stop.rect),
            )?;
            let id = made.saved;
            g.ensure(made.queues == BTreeMap::from([(id, 0)]), format!("a new stop's queues are {:?}", made.queues))?;

            // 30 days: one passenger more each day.
            g.run_days(DAYS)?;
            g.pause();
            let (days, queues) = {
                let l = log();
                (l.days, l.queues.clone())
            };
            g.ensure(i64::from(days) >= DAYS, format!("the mod served {days} days in {DAYS} sim days"))?;
            g.ensure(
                queues == BTreeMap::from([(id, days)]),
                format!("after {days} days the queues are {queues:?} (one passenger more a day)"),
            )?;

            // Save and reload: the same id, the queue as saved, no new id.
            let reopened = log().records.len();
            save_and_reload(g)?;
            let back = records_from(reopened);
            let restored: Vec<&Seen> = back.iter().filter(|s| s.saved == id).collect();
            g.ensure(
                restored.len() == 1
                    && restored[0].change == "restored"
                    && restored[0].generation == 1
                    && restored[0].cell == corner
                    && restored[0].queues.get(&id) == Some(&days),
                format!("after the reload stop {id} (queue {days}) was handed as {back:?}"),
            )?;
            g.ensure(!back.iter().any(|s| s.change == "created"), format!("the reload created objects: {back:?}"))?;

            // Bulldoze: removed, the queue leaves the page, no anchor is kept.
            let dozed = log().records.len();
            g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
            let (x1, z1, x2, z2) = stop.rect;
            g.drag_cells(&[(x1.min(x2) - 1, z1.min(z2) - 1), (x1.max(x2) + 1, z1.max(z2) + 1)])?;
            g.cancel()?;
            let area = Area::new(x1.min(x2), z1.min(z2), x1.max(x2), z1.max(z2));
            if let Err(e) = g.wait_until("the stop's removed record", 60, |_| !records_from(dozed).is_empty()) {
                let lots = g.city().lots_in(area)?;
                let standing: Vec<_> = lots.iter().map(|l| (l.config, l.x, l.z)).collect();
                return Err(format!("{e}\nlots on the stop's cells after the bulldozer: {standing:?}"));
            }
            let gone = records_from(dozed);
            g.ensure(
                gone.len() == 1
                    && gone[0].change == "removed"
                    && gone[0].saved == id
                    && gone[0].generation == 1
                    && gone[0].queues.is_empty(),
                format!("the bulldozer handed the mod {gone:?}"),
            )?;
            let left = g.city().lots_in(area)?;
            g.ensure(
                !left.iter().any(|l| l.config == BUS_STOP.1),
                format!(
                    "the bus stop is still there: {:?}",
                    left.iter().map(|l| (l.config, l.x, l.z)).collect::<Vec<_>>()
                ),
            )?;
            let anchors = identity_anchors()?;
            g.ensure(!anchors.contains(&corner), format!("the identities still anchor {corner:?}: {anchors:?}"))?;

            // Save and reload again: nothing of the stop comes back, the page stays empty.
            let again = log().records.len();
            save_and_reload(g)?;
            let back = records_from(again);
            g.ensure(
                !back.iter().any(|s| s.saved == id),
                format!("the second reload handed back stop {id}: {back:?}"),
            )?;
            g.run_days(1)?;
            g.pause();
            let queues = log().queues.clone();
            g.ensure(queues.is_empty(), format!("the saved page still holds queues: {queues:?}"))?;
            let anchors = identity_anchors()?;
            g.ensure(!anchors.contains(&corner), format!("the saved identities anchor {corner:?}: {anchors:?}"))?;
            g.check_invariants()
        },
    );
}
