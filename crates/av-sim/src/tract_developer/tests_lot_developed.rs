//! The `LotDeveloped` site in a real development: `TractDeveloper::build` redevelops an existing lot (candidate kind
//! 2: the picker chooses a building, the lot is demolished and construction starts on it), with a native mod on the
//! site. The fakes are those of the growth-candidate test in `tract_developer.rs`, plus the lot and the demolition.
use std::sync::Mutex;

use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeDemolitionInterface, FakeGrowthDeveloperInterface,
    FakeLotConfigurationInterface, FakeLotDeveloperInterface, FakeLotInterface, FakeZoneManagerInterface,
};
use avenue_mod_api::{Hooks, LotEvent, Registrar, SimHost};

use super::mod_test_support::with_mod;
use super::*;

const TYPE: u32 = 0x77;
/// The lot configuration the picker chooses.
const CONFIG_ID: i32 = 9;
/// The lot's creation serial (the mods' lot reference) and its cells.
const LOT_SERIAL: u64 = 0x5150;
const LOT_RECT: GridRect<i32> = GridRect { x1: 4, y1: 6, x2: 5, y2: 7 };

/// The lots the mod was told about, in order.
static DEVELOPED: Mutex<Vec<LotEvent>> = Mutex::new(Vec::new());

fn developed() -> std::sync::MutexGuard<'static, Vec<LotEvent>> {
    DEVELOPED.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Listens to developed lots.
struct Watch;
impl Hooks for Watch {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::LotDeveloped);
    }
    fn lot_developed(&self, _host: &mut dyn SimHost, e: &mut LotEvent) {
        developed().push(e.clone());
    }
}

struct Config;
impl Object for Config {}
impl FakeLotConfigurationInterface for Config {
    fn creation_serial(&self) -> u64 {
        1
    }
    fn get_id(&self) -> i32 {
        CONFIG_ID
    }
    fn get_size(&self, x: &mut u32, z: &mut u32) {
        (*x, *z) = (2, 2);
    }
    fn is_compatible_with_zone_type(&self, _: i32) -> bool {
        true
    }
    fn is_compatible_with_wealth_type(&self, _: i32) -> bool {
        true
    }
    fn get_growth_stage(&self) -> i32 {
        3
    }
    fn get_minimum_slope(&self) -> f32 {
        0.0
    }
    fn get_maximum_slope(&self) -> f32 {
        100.0
    }
    fn get_primary_building_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        Some(Rc::new(LotConfigObject { ids: vec![1], ..Default::default() }))
    }
}

struct Developer;
impl Object for Developer {}
impl FakeGrowthDeveloperInterface for Developer {
    fn get_type(&self) -> i32 {
        3
    }
    fn get_purpose(&self) -> i32 {
        2
    }
    fn get_wealth(&self) -> i32 {
        2
    }
    fn get_monopoly_use(&self) -> i32 {
        0
    }
    fn get_style_percentages(&self) -> BTreeMap<u32, Percentage> {
        BTreeMap::new()
    }
}

struct Zones;
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_type(&self, _: i32, _: i32) -> i32 {
        1
    }
}

/// The lot developer: counts the constructions it was asked to start.
#[derive(Default)]
struct LotDeveloper {
    started: Cell<u32>,
}
impl Object for LotDeveloper {}
impl FakeLotDeveloperInterface for LotDeveloper {
    fn needs_anchor_building(&self, _: &GridRect<i32>, _: BuildingOccupant_PurposeType) -> bool {
        false
    }
    fn get_area_slope(&self, _: &GridRect<i32>, _: bool) -> f32 {
        0.0
    }
    fn start_construction(
        &self,
        _lot: Option<&Rc<dyn LotInterface>>,
        _cfg: Option<&Rc<dyn LotConfigurationInterface>>,
        _building_type: u32,
        _crane: bool,
    ) -> bool {
        self.started.set(self.started.get() + 1);
        true
    }
}

struct Buildings(Rc<LotDeveloper>);
impl Object for Buildings {}
impl FakeBuildingDevelopmentSimulatorInterface for Buildings {
    fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
        Some(self.0.clone())
    }
    fn cheat_ignore_caps(&self) -> bool {
        true
    }
    fn get_building_types_by_family(&self, out: &mut framework::libcxx::UnorderedSet<u32>, _: u32) -> u64 {
        out.insert(TYPE);
        1
    }
    fn get_building_key_from_type(&self, _: u32, key: &mut PersistResourceKey) -> bool {
        *key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: TYPE };
        true
    }
    fn get_building_profile(&self, _: u32) -> Rc<BuildingOccupant_BuildingProfile> {
        Rc::new(BuildingOccupant_BuildingProfile { purpose: 2, wealth: 2, word_8: 60, ..Default::default() })
    }
    fn claim_construction_resources(&self, _: u16) -> bool {
        true
    }
}

/// The existing lot being redeveloped: medium-density residential (zone 2) on [`LOT_RECT`].
struct Lot;
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn creation_serial(&self) -> u64 {
        LOT_SERIAL
    }
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = LOT_RECT;
    }
    fn get_zone_type(&self) -> i32 {
        2
    }
    fn get_slope(&self) -> f32 {
        0.0
    }
}

/// The demolition the redevelopment clears the lot with: counts the lots it was handed.
#[derive(Default)]
struct Demolition {
    lots: Cell<usize>,
}
impl Object for Demolition {}
impl FakeDemolitionInterface for Demolition {
    fn demolish_lots(
        &self,
        _first: bool,
        lots: &[Rc<dyn LotInterface>],
        _privilege: Demolition_PrivilegeType,
        _flags: u32,
        _water: bool,
        _filter: Option<&Rc<dyn OccupantFilterInterface>>,
        _cost: Option<&mut i64>,
        _occupants: Option<&mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>>,
    ) -> bool {
        self.lots.set(self.lots.get() + lots.len());
        true
    }
}

/// Redevelops [`Lot`] once: (the build's outcome, constructions started, lots demolished).
fn redevelop() -> (i32, u32, usize) {
    let lot_developer = Rc::new(LotDeveloper::default());
    let bds: Rc<dyn BuildingDevelopmentSimulatorInterface> = Rc::new(Buildings(lot_developer.clone()));
    let demolition = Rc::new(Demolition::default());
    ctx().set_building_development_sim(Some(bds.clone()));
    ctx().set_rm(Some(av_iface::sl::FnResourceManager::get_resource(|_, _| None)));
    ctx().set_demolition(Some(demolition.clone() as Rc<dyn DemolitionInterface>));
    let t = TractDeveloper::new();
    *t.building_development_sim.borrow_mut() = Some(bds);
    *t.lot_developer.borrow_mut() = Some(lot_developer.clone());
    *t.growth_developer.borrow_mut() = Some(Rc::new(Developer));
    *t.zone_manager.borrow_mut() = Some(Rc::new(Zones));
    let config: Rc<dyn LotConfigurationInterface> = Rc::new(Config);
    *t.configurations.borrow_mut() = [configuration_key(config)].into_iter().collect();
    t.set_demand_target(50);
    t.set_demand_limit(100);
    t.set_built_capacity(10);
    *t.outcome_counters_mut() = vec![vec![0; 28]; 13];
    let mut c = CandidateLot::new();
    (c.kind, c.size_x, c.size_z, c.capacity, c.state4_capacity) = (2, 2, 2, 0, 0);
    c.occupied_wealth_mask = 1 << 1;
    c.lot = Some(Rc::new(Lot));
    let outcome = t.build(&mut c).0;
    ctx().set_building_development_sim(None);
    ctx().set_rm(None);
    ctx().set_demolition(None);
    (outcome, lot_developer.started.get(), demolition.lots.get())
}

/// Behaviour: a redevelopment that starts construction on a lot (outcome 27) tells a `LotDeveloped` listener once,
/// naming the lot (its creation serial), its cells, its zone and the lot configuration the picker chose; the same
/// development with no mod goes the same way.
/// Why: `LotDeveloped` is supported only if the game's own development reaches it, once per lot built on.
#[test]
fn a_redevelopment_tells_the_lot_developed_listener_once() {
    developed().clear();
    let plain = redevelop();
    assert_eq!(plain, (27, 1, 1), "no mod: the lot is cleared and construction starts");
    with_mod(|| Box::new(Watch), "sim-read", || assert_eq!(redevelop(), plain, "the listener changes nothing"));
    let seen = developed();
    assert_eq!(seen.len(), 1, "one lot was developed while the mod listened: {seen:?}");
    let e = &seen[0];
    assert_eq!(e.lot.raw(), LOT_SERIAL);
    assert_eq!((e.rect.x0, e.rect.z0, e.rect.x1, e.rect.z1), (LOT_RECT.x1, LOT_RECT.y1, LOT_RECT.x2, LOT_RECT.y2));
    assert_eq!(e.zone, ZoneKind::ALL[2]);
    assert_eq!(e.lot_config.0, CONFIG_ID.cast_unsigned());
}
