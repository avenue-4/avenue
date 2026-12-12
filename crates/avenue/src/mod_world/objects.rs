//! This exists only in Avenue: the object identities of an opened city (`av_mods::site_objects`). The save keeps
//! them in the host record `avenue.object_ids` (`crate::mod_save`); once a loaded city is open they are given back to
//! the mods and matched to the city's live lots, and each live lot and building is restored to the object mods while
//! each saved lot no longer there is removed. A city no object mod listens to walks nothing.

use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{CityInterface, GridRect, LotInterface};
use av_mods::site_objects::{self, ObjectChange};
use avenue_mod_api::{CellXZ, ChangeKind, ObjRef, ObjectKind};

/// A loaded city was read (its mod records already given to the mods): the identities its save kept go to the mods,
/// so an object made from here on takes the next saved id. The walk of the live objects is handed to the mods too, for
/// a mod enabled live later. The restore pass waits for the city's init ([`city_initialised`]).
pub(crate) fn city_read() {
    register_walk();
    open_saved_ids();
}

/// A loaded city's init ran: the restore pass over its lots and the buildings on them. It cannot run at read time:
/// a lot finds its building through the city's occupant manager, which the init sets.
pub(crate) fn city_initialised(city: &Rc<dyn CityInterface>) {
    let lots = if ObjectKind::ALL.into_iter().any(site_objects::wants_objects) { city_lots(city) } else { Vec::new() };
    restore_pass(&lots);
}

/// Hands the mods the walk of the open city's live objects, for the restore pass of a mod enabled or reloaded live.
pub(crate) fn register_walk() {
    site_objects::set_object_walk(Some(live_objects));
}

/// The open city's live lots and the buildings on them, each `Restored`; none while no city is open.
fn live_objects() -> Vec<ObjectChange> {
    ctx().try_city().map_or_else(Vec::new, |city| restored(&city_lots(&city)))
}

/// Every lot of `city`, in the lot manager's order.
fn city_lots(city: &Rc<dyn CityInterface>) -> Vec<Rc<dyn LotInterface>> {
    let mut lots = Vec::new();
    if let Some(manager) = city.get_lot_manager() {
        let walk = manager.get_safe_lot_iterator();
        while let Some(lot) = walk.next_value().map(|lot| lot.0) {
            lots.push(lot);
        }
        walk.release();
    }
    lots
}

/// The identities the save read last, given to the mods.
fn open_saved_ids() {
    let record = crate::mod_save::take_object_ids();
    if let Err(error) = site_objects::open_object_ids(record.as_deref()) {
        crate::log_line!("avenue: the object identities of the save could not be read: {error}");
    }
}

/// `lots` restored to the object mods, with the buildings on them; nothing while no mod listens to objects.
fn restore_pass(lots: &[Rc<dyn LotInterface>]) {
    if ObjectKind::ALL.into_iter().any(site_objects::wants_objects) {
        site_objects::objects_restored(&restored(lots));
    }
}

/// The restore list of `lots`: every lot, then every building standing on one (a building has its lot's key).
fn restored(lots: &[Rc<dyn LotInterface>]) -> Vec<ObjectChange> {
    let mut list: Vec<ObjectChange> = lots.iter().map(|lot| change(&**lot, None)).collect();
    list.extend(lots.iter().filter_map(|lot| lot.get_building().map(|b| change(&**lot, Some(&b)))));
    list
}

/// The `Restored` change of `lot`, or of `building` on it.
fn change(lot: &dyn LotInterface, building: Option<&Rc<dyn av_iface::BuildingOccupantInterface>>) -> ObjectChange {
    let mut rect = GridRect::<i32>::default();
    lot.get_bounding_rect(&mut rect);
    let holder = ObjRef::from_raw(lot.creation_serial());
    let (kind, live, type_id) = match building {
        Some(b) => (ObjectKind::Building, ObjRef::from_raw(b.as_occupant().creation_serial()), b.get_building_type()),
        None => (ObjectKind::Lot, holder, lot.get_lot_configuration().map_or(0, |c| c.get_id())),
    };
    ObjectChange {
        kind,
        change: ChangeKind::Restored,
        holder,
        live,
        type_id: type_id.cast_unsigned(),
        cell: CellXZ { x: rect.x1.min(rect.x2), z: rect.y1.min(rect.y2) },
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::Path;

    use av_iface::{EngineString, LotConfigurationInterface, PersistDBSegment};
    use av_mods::site::Session;
    use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
    use av_testkit::api::{FakeLotConfigurationInterface, FakeLotInterface};
    use avenue_mod_api::registrar::ObjectHandlerSpec;
    use avenue_mod_api::{
        API, AttachmentType, Codec, Holder, Hooks, NativeMod, ObjectChangeEvent, Registrar, SimHost, object_events,
    };
    use framework::Object;

    use super::*;
    use crate::db_segment::DBSegmentPackedFile;
    use crate::mod_world::CityWorld;

    thread_local! {
        static JOURNAL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// Lots of configuration 0x1234, every change; journals `<change> <saved>.<generation> #<live>`.
    #[derive(Default)]
    struct Stations;

    impl Hooks for Stations {
        fn register(&self, r: &mut dyn Registrar) {
            let events = object_events::ALL;
            r.object_handler(ObjectHandlerSpec {
                handler: 1,
                kind: ObjectKind::Lot,
                type_filter: Some(0x1234),
                events,
            });
        }
        fn object_changed(&self, _host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
            let change = format!("{:?}", e.change_kind().expect("a known change")).to_lowercase();
            let line = format!("{change} {}.{} #{}", e.key.saved, e.key.generation, e.live.raw());
            JOURNAL.with_borrow_mut(|journal| journal.push(line));
        }
    }

    fn install(dir: &Path) {
        install_mod::<Stations>(dir, "stations", "\"sim-read\"");
    }

    /// Installs a session with the native mod `H` as `id`, with `capabilities` (the inside of the manifest list).
    fn install_mod<H: Hooks + Default + 'static>(dir: &Path, id: &str, capabilities: &str) {
        let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).unwrap();
        std::fs::create_dir_all(&paths.settings_dir).unwrap();
        let mut choices = Choices::default();
        choices.set_enabled(ModId::new(id).unwrap(), true);
        choices.set_trusted(format!("{id}@1.0.0"), true);
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
        let manifest = format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n\
             capabilities = [{capabilities}]\n[native]\nbuild = \"test\"\n"
        );
        let manifest: &'static str = manifest.leak();
        let entry = || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(H::default()) } };
        let mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![Linked { locales: &[], manifest, entry }],
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        assert!(mods.problems().is_empty());
        av_mods::site::install(Session { mods, world: Box::new(CityWorld) });
    }

    struct Config;
    impl Object for Config {}
    impl FakeLotConfigurationInterface for Config {
        fn get_id(&self) -> i32 {
            0x1234
        }
    }

    /// A one-cell lot of configuration 0x1234 with no building.
    struct Lot {
        serial: u64,
        cell: (i32, i32),
    }
    impl Object for Lot {}
    impl FakeLotInterface for Lot {
        fn creation_serial(&self) -> u64 {
            self.serial
        }
        fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
            *out = GridRect { x1: self.cell.0, y1: self.cell.1, x2: self.cell.0, y2: self.cell.1 };
        }
        fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
            Some(Rc::new(Config))
        }
        fn get_building(&self) -> Option<Rc<dyn av_iface::BuildingOccupantInterface>> {
            None
        }
    }

    fn lot(serial: u64, cell: (i32, i32)) -> Rc<dyn LotInterface> {
        Rc::new(Lot { serial, cell })
    }

    fn segment(path: &Path, read: bool) -> Rc<DBSegmentPackedFile> {
        let seg = DBSegmentPackedFile::new();
        assert!(seg.init());
        seg.set_path(&EngineString::from_str(path.to_str().unwrap()));
        assert!(PersistDBSegment::open(&*seg, read, !read));
        seg
    }

    /// Behaviour: a lot made while an object mod listens gets a saved id; the save writes the identities, the load
    /// sets them aside from the mod records, and the restore pass gives the same lot (a new live handle at the same
    /// anchor) the same saved id, which `CityWorld::saved_id` answers, while a saved lot no longer there is removed.
    /// Why: a mod's state keyed by the saved id must find its object again after a save and a load.
    #[test]
    fn saved_id_survives_save_and_reload() {
        // The site's `ACTIVE` flag is the process's: one session test at a time.
        let _turn = crate::mod_boot::decide_turn();
        let dir = tempfile::tempdir().unwrap();
        install(dir.path());
        JOURNAL.with_borrow_mut(Vec::clear);
        for (serial, cell) in [(500, (3, 4)), (501, (6, 6))] {
            site_objects::object_changed(|| ObjectChange {
                change: ChangeKind::Created,
                ..change(&*lot(serial, cell), None)
            });
        }
        assert_eq!(CityWorld.saved_id(ObjRef::from_raw(500)), Some(1));
        assert_eq!(CityWorld.saved_id(ObjRef::from_raw(501)), Some(2));

        let path = dir.path().join("city.sc4");
        let seg = segment(&path, false);
        crate::mod_save::write_city_records(&*seg);
        seg.close();
        av_mods::site::city_closed();

        let records = crate::mod_save::read_city_records(&*segment(&path, true));
        assert!(records.iter().all(|record| record.key != crate::mod_save::object_ids_key()), "not a mod record");
        av_mods::site::city_opened(records);
        JOURNAL.with_borrow_mut(Vec::clear);
        open_saved_ids();
        restore_pass(&[lot(900, (3, 4))]);
        assert_eq!(CityWorld.saved_id(ObjRef::from_raw(900)), Some(1), "the same lot has the same saved id");
        assert_eq!(CityWorld.saved_id(ObjRef::from_raw(500)), None, "a handle of the last run is nobody");
        assert_eq!(JOURNAL.with_borrow_mut(std::mem::take), ["restored 1.1 #900", "removed 2.1 #0"]);
        assert_eq!(crate::mod_save::take_object_ids(), None, "the identities were taken once");
        av_mods::site::uninstall();
    }

    /// Behaviour: a loaded city's saved identities are open as soon as it is read, so a lot made before its init ends
    /// takes the next saved id, while the restore pass over its lots waits for the init (`city_initialised`): nothing is
    /// restored at read time, and the pass then restores the saved lot under its id and removes the one gone.
    /// Why: the restore pass asks each lot for its building, which needs the city's occupant manager, set only by the
    /// city's init; at read time it panicked ("spOccupantManager is null") on every reload of a city with a lot.
    #[test]
    fn identities_open_at_read_and_the_restore_pass_waits_for_the_init() {
        let _turn = crate::mod_boot::decide_turn();
        let dir = tempfile::tempdir().unwrap();
        install(dir.path());
        for (serial, cell) in [(500, (3, 4)), (501, (6, 6))] {
            site_objects::object_changed(|| ObjectChange {
                change: ChangeKind::Created,
                ..change(&*lot(serial, cell), None)
            });
        }
        let path = dir.path().join("city.sc4");
        let seg = segment(&path, false);
        crate::mod_save::write_city_records(&*seg);
        seg.close();
        av_mods::site::city_closed();
        av_mods::site::city_opened(crate::mod_save::read_city_records(&*segment(&path, true)));
        JOURNAL.with_borrow_mut(Vec::clear);

        city_read();
        assert_eq!(JOURNAL.with_borrow_mut(std::mem::take), Vec::<String>::new(), "nothing is restored at read time");
        site_objects::object_changed(|| ObjectChange {
            change: ChangeKind::Created,
            ..change(&*lot(700, (9, 9)), None)
        });
        assert_eq!(CityWorld.saved_id(ObjRef::from_raw(700)), Some(3), "the saved identities were open");
        restore_pass(&[lot(900, (3, 4)), lot(700, (9, 9))]);
        assert_eq!(CityWorld.saved_id(ObjRef::from_raw(900)), Some(1), "the same lot has the same saved id");
        let journal = JOURNAL.with_borrow_mut(std::mem::take);
        assert_eq!(journal, ["created 3.1 #700", "restored 1.1 #900", "restored 3.1 #700", "removed 2.1 #0"]);
        av_mods::site::uninstall();
    }

    /// Behaviour: while a city closes, the lots its shutdown takes down are not reported: no mod hears `Removed` for
    /// them and no change is built; once it closed, a removal is reported again.
    /// Why: a city that closes keeps its objects in its save (they come back `Restored` when it opens again); reported
    /// as removed, an object mod dropped the state of every object of the city at each quit.
    #[test]
    fn a_closing_city_reports_no_removals() {
        let _turn = crate::mod_boot::decide_turn();
        let dir = tempfile::tempdir().unwrap();
        install(dir.path());
        JOURNAL.with_borrow_mut(Vec::clear);
        let removed = |serial| ObjectChange { change: ChangeKind::Removed, ..change(&*lot(serial, (3, 4)), None) };
        site_objects::object_changed(|| ObjectChange { change: ChangeKind::Created, ..removed(500) });
        site_objects::while_city_closes(|| {
            assert!(!site_objects::wants_objects(ObjectKind::Lot), "nothing listens while the city closes");
            site_objects::object_changed(|| removed(500));
        });
        assert_eq!(JOURNAL.with_borrow_mut(std::mem::take), ["created 1.1 #500"]);
        site_objects::object_changed(|| removed(500));
        assert_eq!(JOURNAL.with_borrow_mut(std::mem::take), ["removed 1.1 #500"]);
        av_mods::site::uninstall();
    }

    /// A note per station lot, held on the lot itself (`Holder::Lot`).
    static NOTE: AttachmentType<Vec<u8>> = AttachmentType::new("notes", "note", Codec::<Vec<u8>>::BYTES);

    /// Lots of configuration 0x1234: a lot made gets the note `[7, saved]`; a lot restored journals
    /// `restored <its note>`.
    #[derive(Default)]
    struct Notes;

    impl Hooks for Notes {
        fn register(&self, r: &mut dyn Registrar) {
            r.attachment(&NOTE);
            let events = object_events::CREATED | object_events::RESTORED;
            r.object_handler(ObjectHandlerSpec {
                handler: 1,
                kind: ObjectKind::Lot,
                type_filter: Some(0x1234),
                events,
            });
        }
        fn object_changed(&self, host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
            let holder = Holder::Lot(e.live);
            match e.change_kind().expect("a known change") {
                ChangeKind::Created => NOTE.set(host, holder, vec![7, u8::try_from(e.key.saved).expect("small")]),
                change => {
                    let line = format!("{change:?} {:?}", NOTE.get(host, holder)).to_lowercase();
                    JOURNAL.with_borrow_mut(|journal| journal.push(line));
                }
            }
        }
    }

    /// Behaviour: a mod sets an attachment on a lot from inside its object call; the attachment is kept under the
    /// lot's saved id, saved with the city, and read back from inside the restore call on the same lot's new live
    /// handle after a reload.
    /// Why: a mod call has the session taken, so `CityWorld::saved_id` must still answer there, or every
    /// `Holder::Lot`/`Holder::Occupant` attachment is dropped for want of a key.
    #[test]
    fn a_lot_attachment_set_inside_a_mod_call_survives_save_and_reload() {
        let _turn = crate::mod_boot::decide_turn();
        let dir = tempfile::tempdir().unwrap();
        install_mod::<Notes>(dir.path(), "notes", "\"sim-read\", \"persistence\"");
        JOURNAL.with_borrow_mut(Vec::clear);
        site_objects::object_changed(|| ObjectChange {
            change: ChangeKind::Created,
            ..change(&*lot(500, (3, 4)), None)
        });
        let log = av_mods::site::with_mods(|mods| mods.log_lines("notes").join("\n")).unwrap();
        assert!(log.is_empty(), "the attachment was kept: {log}");

        let path = dir.path().join("city.sc4");
        let seg = segment(&path, false);
        crate::mod_save::write_city_records(&*seg);
        seg.close();
        av_mods::site::city_closed();
        av_mods::site::city_opened(crate::mod_save::read_city_records(&*segment(&path, true)));
        open_saved_ids();
        restore_pass(&[lot(900, (3, 4))]);
        assert_eq!(JOURNAL.with_borrow_mut(std::mem::take), ["restored some([7, 1])"]);
        av_mods::site::uninstall();
    }
}
