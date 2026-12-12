//! This exists only in Avenue: the object sites of the lot developer (`av_mods::site_objects`). Construction tells the
//! object mods of the lot and of the building on it, once and only when the building was really made; a game where no
//! mod listens builds nothing.
use super::*;
use crate::tract_developer::mod_test_support::with_mod;
use ::av_lib::property::PropertyHolder;
use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeBuildingOccupantInterface, FakeCityInterface,
    FakeDemolitionInterface, FakeLotConfigurationInterface, FakeLotInterface, FakeOccupantInterface,
    FakeOccupantManagerInterface, FakeTerrainInterface, FakeTerrainMapInterface,
};
use avenue_mod_api::registrar::ObjectHandlerSpec;
use avenue_mod_api::{Hooks, ObjectChangeEvent, ObjectKind, Registrar, SimHost, object_events};
use framework::Object;
use std::cell::Cell;

const CONFIG: i32 = 0x1234;
const BUILDING: u32 = 0x77;
const LOT_SERIAL: u64 = 500;
const BUILDING_SERIAL: u64 = 501;

thread_local! {
    static JOURNAL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn take_journal() -> Vec<String> {
    JOURNAL.with_borrow_mut(std::mem::take)
}

/// A mod with one handler for every lot change (1) and one for every building change (2); journals each record as
/// `h<handler> <kind> <change> type <type> #<live>`.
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
        let line = format!("h{} {kind} {change} type {:#x} #{}", e.handler, e.type_id, e.live.raw());
        JOURNAL.with_borrow_mut(|journal| journal.push(line));
    }
}

/// A mod that listens to no object.
struct Deaf;

impl Hooks for Deaf {
    fn register(&self, _r: &mut dyn Registrar) {}
}

struct Occ;
impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        (*out_min, *out_max) = ([16.0, 0.0, 16.0], [32.0, 10.0, 32.0]);
    }
    fn creation_serial(&self) -> u64 {
        BUILDING_SERIAL
    }
}

struct Building;
impl Object for Building {}
impl FakeBuildingOccupantInterface for Building {
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        Rc::new(Occ)
    }
    fn get_building_type(&self) -> i32 {
        BUILDING.cast_signed()
    }
}

/// Makes the building when `makes`, else fails as a building type the game cannot place.
struct Bds {
    makes: bool,
}
impl Object for Bds {}
impl FakeBuildingDevelopmentSimulatorInterface for Bds {
    fn get_building_profile(&self, _t: u32) -> Rc<BuildingOccupant_BuildingProfile> {
        Rc::new(BuildingOccupant_BuildingProfile::default())
    }
    fn add_new_building_occupant_at(
        &self,
        _building_type: u32,
        _pos: &mut [f32; 3],
        _rotation: i32,
    ) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.makes.then(|| Rc::new(Building) as Rc<dyn BuildingOccupantInterface>)
    }
}

struct Config;
impl Object for Config {}
impl FakeLotConfigurationInterface for Config {
    fn get_id(&self) -> i32 {
        CONFIG
    }
    fn is_compatible_with_water(&self) -> bool {
        false
    }
    fn get_primary_building_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        None
    }
}

/// A one-cell lot at (1, 1); counts how often its creation serial is read (the object site's change builder reads it).
struct Lot {
    holder: Rc<PropertyHolder>,
    config: RefCell<Option<Rc<dyn LotConfigurationInterface>>>,
    flags: Cell<i32>,
    states: RefCell<Vec<u32>>,
    serial_reads: Cell<u32>,
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn creation_serial(&self) -> u64 {
        self.serial_reads.set(self.serial_reads.get() + 1);
        LOT_SERIAL
    }
    fn set_lot_configuration(&self, cfg: Option<&Rc<dyn LotConfigurationInterface>>) {
        *self.config.borrow_mut() = cfg.cloned();
    }
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        self.config.borrow().clone()
    }
    fn set_building_type(&self, _t: u32) {}
    fn get_building_type(&self, _use_configuration: bool) -> i32 {
        0
    }
    fn set_state(&self, state: Lot_HabitationState, _w: BuildingOccupant_WealthType, _r: Lot_VacateReason) {
        self.states.borrow_mut().push(state.0);
    }
    fn set_condition(&self, _c: Lot_BuildingCondition) {}
    fn get_flags(&self) -> i32 {
        self.flags.get()
    }
    fn set_flags(&self, flags: i32) {
        self.flags.set(flags);
    }
    fn set_vertices_are_locked(&self, _locked: bool) {}
    fn get_location(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = (1, 1);
    }
    fn get_unit(&self) -> Option<Rc<dyn BusinessUnitInterface>> {
        None
    }
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = GridRect { x1: 1, y1: 1, x2: 1, y2: 1 };
    }
}

struct Flat;
impl Object for Flat {}
impl FakeTerrainMapInterface for Flat {
    fn get_altitude_by_index(&self, _index: i32) -> f32 {
        0.0
    }
    fn get_water_level_by_index(&self, _index: i32) -> f32 {
        0.0
    }
}
impl FakeTerrainInterface for Flat {}

struct Nothing;
impl Object for Nothing {}
impl FakeOccupantManagerInterface for Nothing {
    fn get_occupants_by_b_box_filter(
        &self,
        _list: &mut Vec<Rc<dyn OccupantInterface>>,
        _min: Option<&[f32; 3]>,
        _max: Option<&[f32; 3]>,
        _filter: Option<&Rc<dyn OccupantFilterInterface>>,
        _max_count: u32,
    ) -> bool {
        false
    }
}
impl FakeDemolitionInterface for Nothing {}

struct City;
impl Object for City {}
impl FakeCityInterface for City {
    fn position_to_cell(&self, x: f32, z: f32, out_x: &mut i32, out_z: &mut i32) {
        (*out_x, *out_z) = ((x / 16.0).floor().trunc_sat::<i32>(), (z / 16.0).floor().trunc_sat::<i32>());
    }
}

fn developer(makes: bool) -> Rc<LotDeveloper> {
    let d = LotDeveloper::new();
    *d.building_development_sim.borrow_mut() = Some(Rc::new(Bds { makes }));
    *d.terrain.borrow_mut() = Some(Rc::new(Flat));
    *d.occupant_manager.borrow_mut() = Some(Rc::new(Nothing));
    *d.demolition.borrow_mut() = Some(Rc::new(Nothing));
    *d.city.borrow_mut() = Some(Rc::new(City));
    d
}

fn lot() -> Rc<Lot> {
    Rc::new(Lot {
        holder: PropertyHolder::new().into_rc(),
        config: RefCell::new(None),
        flags: Cell::new(0),
        states: RefCell::default(),
        serial_reads: Cell::new(0),
    })
}

/// A plop: `construct_default_lot` of a configuration with a building type, without a crane. Returns the result,
/// the states the lot went through and how often the object site read the lot's serial.
fn plop(makes: bool) -> (bool, Vec<u32>, u32) {
    let d = developer(makes);
    let lot = lot();
    let dynlot: Rc<dyn LotInterface> = lot.clone();
    let cfg: Rc<dyn LotConfigurationInterface> = Rc::new(Config);
    let ok = LotDeveloperInterface::construct_default_lot(&*d, Some(&dynlot), Some(&cfg), BUILDING, false);
    let states = lot.states.borrow().clone();
    (ok, states, lot.serial_reads.get())
}

/// Behaviour: a plop with a mod listening reports exactly the lot (its configuration, its own handle) then the
/// building (its type, its handle), once each; a plop whose building cannot be made reports nothing.
/// Why: a station is one object to a mod (the building shares its lot's key), and a failed construction made none.
#[test]
fn start_construction_reports_one_lot_and_one_building() {
    take_journal();
    with_mod(
        || Box::new(Listener),
        "sim-read",
        || {
            assert!(plop(true).0);
            assert_eq!(take_journal(), ["h1 lot created type 0x1234 #500", "h2 building created type 0x77 #501"]);
            assert!(!plop(false).0, "the building could not be made");
            assert_eq!(take_journal(), Vec::<String>::new(), "a failed construction reports nothing");
        },
    );
}

/// Behaviour: with no mod listening to objects (no mod at all, or one with no object handler) a plop goes exactly as
/// before and the object site does not even build the change (the lot's serial is never read).
/// Why: the sites sit on the game's construction path; a vanilla game must do nothing more there.
#[test]
fn no_object_event_without_a_listener() {
    take_journal();
    let vanilla = plop(true);
    assert_eq!(vanilla, (true, vec![2, 3], 0));
    with_mod(
        || Box::new(Deaf),
        "sim-read",
        || {
            assert_eq!(plop(true), vanilla, "the same construction and no change built");
        },
    );
    assert!(take_journal().is_empty());
}
