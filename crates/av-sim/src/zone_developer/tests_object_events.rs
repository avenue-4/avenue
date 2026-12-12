//! This exists only in Avenue: the object site of lot deletion (`av_mods::site_objects`). Deleting a lot tells the
//! object mods that the building on it and then the lot are gone; a highlight pass deletes nothing and tells nothing.
use super::*;
use crate::tract_developer::mod_test_support::with_mod;
use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeBuildingOccupantInterface, FakeLotConfigurationInterface,
    FakeLotDeveloperInterface, FakeLotInterface, FakeOccupantInterface,
};
use avenue_mod_api::registrar::ObjectHandlerSpec;
use avenue_mod_api::{Hooks, ObjectChangeEvent, ObjectKind, Registrar, SimHost, object_events};
use std::cell::Cell;

thread_local! {
    static JOURNAL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn take_journal() -> Vec<String> {
    JOURNAL.with_borrow_mut(std::mem::take)
}

/// One handler for every lot change (1) and one for every building change (2); journals `h<handler> <kind> <change>`.
struct Listener;

impl Hooks for Listener {
    fn register(&self, r: &mut dyn Registrar) {
        let events = object_events::ALL;
        r.object_handler(ObjectHandlerSpec { handler: 1, kind: ObjectKind::Lot, type_filter: None, events });
        r.object_handler(ObjectHandlerSpec { handler: 2, kind: ObjectKind::Building, type_filter: None, events });
    }
    fn object_changed(&self, _host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
        let kind = format!("{:?}", e.object_kind().expect("a known kind")).to_lowercase();
        let change = format!("{:?}", e.change_kind().expect("a known change")).to_lowercase();
        let line = format!("h{} {kind} {change} {}.{} #{}", e.handler, e.key.saved, e.key.generation, e.live.raw());
        JOURNAL.with_borrow_mut(|journal| journal.push(line));
    }
}

struct Occ;
impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn creation_serial(&self) -> u64 {
        31
    }
}

struct Building;
impl Object for Building {}
impl FakeBuildingOccupantInterface for Building {
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        Rc::new(Occ)
    }
    fn get_building_type(&self) -> i32 {
        0x77
    }
}

struct Config;
impl Object for Config {}
impl FakeLotConfigurationInterface for Config {
    fn get_id(&self) -> i32 {
        0x1234
    }
}

/// A one-cell lot at (1, 2) with a building; counts its shutdowns.
struct Lot {
    shutdowns: Cell<u32>,
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn creation_serial(&self) -> u64 {
        30
    }
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = GridRect { x1: 1, y1: 2, x2: 1, y2: 2 };
    }
    fn get_facing(&self) -> i32 {
        0
    }
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        Some(Rc::new(Config))
    }
    fn get_building(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        Some(Rc::new(Building))
    }
    fn get_unit(&self) -> Option<Rc<dyn BusinessUnitInterface>> {
        None
    }
    fn shutdown(&self) -> bool {
        self.shutdowns.set(self.shutdowns.get() + 1);
        true
    }
}

/// The lot developer of the deletion: no zot prop and no base texture to remove.
struct Developer;
impl Object for Developer {}
impl FakeLotDeveloperInterface for Developer {
    fn remove_building_zot_prop(&self, _lot: Option<&Rc<dyn LotInterface>>) {}
    fn get_lot_base_texture_occupant(
        &self,
        _lot: Option<&Rc<dyn LotInterface>>,
        out: &mut Option<Rc<dyn LotBaseTextureOccupantInterface>>,
        _create_missing: bool,
    ) -> bool {
        *out = None;
        false
    }
}

struct Bds;
impl Object for Bds {}
impl FakeBuildingDevelopmentSimulatorInterface for Bds {
    fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
        Some(Rc::new(Developer))
    }
}

fn developer() -> Rc<ZoneDeveloper> {
    let zd = ZoneDeveloper::new();
    *zd.lot_map.borrow_mut() = vec![vec![None; 4]; 4];
    *zd.lot_developer.borrow_mut() = Some(Rc::new(Developer));
    *zd.building_development_sim.borrow_mut() = Some(Rc::new(Bds));
    zd
}

/// Behaviour: while highlighting, deleting a lot only marks its cells and tells the mods nothing; a real deletion
/// tells them the building on the lot is removed, then the lot, once each and before the lot is shut down.
/// Why: a highlight is a preview of a bulldoze, not a removal; a mod keeping state for the lot must drop it once.
#[test]
fn delete_lot_reports_removal_once_and_not_while_highlighting() {
    take_journal();
    with_mod(
        || Box::new(Listener),
        "sim-read",
        || {
            let zd = developer();
            let lot = Rc::new(Lot { shutdowns: Cell::new(0) });
            let dynlot: Rc<dyn LotInterface> = lot.clone();
            // The lot was made while the mod listened: it has a key.
            crate::lot_developer::report_object(avenue_mod_api::ChangeKind::Created, &*dynlot, None);
            assert_eq!(take_journal(), ["h1 lot created 1.1 #30"]);

            zd.put_not_highlighting(0);
            zd.delete_lot_impl(&dynlot);
            assert_eq!(take_journal(), Vec::<String>::new(), "a highlight removes nothing");
            assert_eq!(lot.shutdowns.get(), 0);

            zd.put_not_highlighting(1);
            zd.delete_lot_impl(&dynlot);
            assert_eq!(take_journal(), ["h2 building removed 1.1 #31", "h1 lot removed 1.1 #30"]);
            assert_eq!(lot.shutdowns.get(), 1);
            assert_eq!(av_mods::site_objects::saved_object_id(avenue_mod_api::ObjRef::from_raw(30)), None);
        },
    );
}
