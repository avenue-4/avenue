//! `PickBuilding`: which configuration and which building type a candidate lot gets, on hand-built inputs. Expected
//! values read off the original's `TractDeveloper::PickBuilding`: a style drawn from the developer's percentages
//! (or the anchor style when the lot developer needs an anchor building), the configurations that are compatible
//! with that style and with the candidate, the capacity bounds of the building to pick, and the building types of the
//! chosen configuration's families that pass `IsBuildingCompatible`.
use super::*;
use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeGrowthDeveloperInterface, FakeLotConfigurationInterface,
    FakeLotDeveloperInterface, FakeZoneManagerInterface,
};

/// The building type of the one family member the tests use.
const TYPE: u32 = 0x77;
/// The family of the configuration's building object.
const FAMILY: u32 = 0x1234;

/// A 2 x 2 configuration of growth stage 3 that fits every zone, wealth and slope, of the family [`FAMILY`].
struct Config {
    styles: bool,
}
impl Object for Config {}
impl FakeLotConfigurationInterface for Config {
    fn creation_serial(&self) -> u64 {
        1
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
    fn is_compatible_with_style(&self, _: u32) -> bool {
        self.styles
    }
    fn get_primary_building_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        Some(Rc::new(LotConfigObject { ids: vec![FAMILY], ..Default::default() }))
    }
}

/// A developer of type 3 (no road and cap checks after the slope), purpose 2, wealth 2, no monopoly pieces.
struct Developer(BTreeMap<u32, Percentage>);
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
        self.0.clone()
    }
}

struct Zones;
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_type(&self, _: i32, _: i32) -> i32 {
        1
    }
}

struct LotDeveloper;
impl Object for LotDeveloper {}
impl FakeLotDeveloperInterface for LotDeveloper {
    fn needs_anchor_building(&self, _: &GridRect<i32>, _: BuildingOccupant_PurposeType) -> bool {
        false
    }
    fn get_area_slope(&self, _: &GridRect<i32>, _: bool) -> f32 {
        0.0
    }
}

/// A building development simulator whose family has one type, of purpose 2, wealth 2 and capacity `capacity`.
struct Buildings {
    capacity: u32,
    lot_developer: Rc<LotDeveloper>,
}
impl Object for Buildings {}
impl FakeBuildingDevelopmentSimulatorInterface for Buildings {
    fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
        Some(self.lot_developer.clone())
    }
    fn cheat_ignore_caps(&self) -> bool {
        true
    }
    fn get_building_types_by_family(&self, out: &mut framework::libcxx::UnorderedSet<u32>, family: u32) -> u64 {
        assert_eq!(family, FAMILY);
        out.insert(TYPE);
        1
    }
    fn get_building_key_from_type(&self, _: u32, key: &mut PersistResourceKey) -> bool {
        *key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: TYPE };
        true
    }
    fn get_building_profile(&self, building_type: u32) -> Rc<BuildingOccupant_BuildingProfile> {
        assert_eq!(building_type, TYPE);
        Rc::new(BuildingOccupant_BuildingProfile { purpose: 2, wealth: 2, word_8: self.capacity, ..Default::default() })
    }
}

/// Clears the context's services when the test ends.
struct Services;
impl Drop for Services {
    fn drop(&mut self) {
        ctx().set_building_development_sim(None);
        ctx().set_rm(None);
    }
}

/// The developer, with the demand and built capacities of the tests: a demand target of 50, a limit of 100 and 10 built.
fn world(
    configs: Vec<Rc<dyn LotConfigurationInterface>>,
    styles: BTreeMap<u32, Percentage>,
    capacity: u32,
) -> (Rc<TractDeveloper>, Services) {
    let services = Services;
    let lot_developer = Rc::new(LotDeveloper);
    let bds: Rc<dyn BuildingDevelopmentSimulatorInterface> =
        Rc::new(Buildings { capacity, lot_developer: lot_developer.clone() });
    ctx().set_building_development_sim(Some(bds.clone()));
    ctx().set_rm(Some(av_iface::sl::FnResourceManager::get_resource(|_, _| None)));
    let t = TractDeveloper::new();
    *t.building_development_sim.borrow_mut() = Some(bds);
    *t.lot_developer.borrow_mut() = Some(lot_developer);
    *t.growth_developer.borrow_mut() = Some(Rc::new(Developer(styles)));
    *t.zone_manager.borrow_mut() = Some(Rc::new(Zones));
    *t.configurations.borrow_mut() = configs.into_iter().map(configuration_key).collect();
    t.set_demand_target(50);
    t.set_demand_limit(100);
    t.set_built_capacity(10);
    *t.outcome_counters_mut() = vec![vec![0; 28]; 13];
    (t, services)
}

/// A kind 1 candidate of size 2 x 2 whose existing capacity is already known to be 0.
fn candidate() -> CandidateLot {
    let mut c = CandidateLot::new();
    c.kind = 1;
    c.size_x = 2;
    c.size_z = 2;
    c.capacity = 0;
    c.state4_capacity = 0;
    c
}

fn one_config(styles: bool) -> Vec<Rc<dyn LotConfigurationInterface>> {
    vec![Rc::new(Config { styles })]
}

/// Behaviour: with no configuration to choose from, nothing is picked and the outcome is 0.
/// Why: `PickBuilding` returns 0 when its set of compatible configurations ends up empty, before it draws one.
#[test]
fn no_configuration_gives_outcome_0() {
    let (t, _s) = world(Vec::new(), BTreeMap::new(), 60);
    assert_eq!(t.pick_building(&mut candidate()).0, 0);
    assert!(t.picked_configuration.borrow().is_none());
}

/// Behaviour: a style drawn from the percentages that no configuration supports empties the set (outcome 0) and
/// counts the rejected configuration in the compatibility statistics (list 10, slot 9).
/// Why: with a style other than 0, `PickBuilding` asks each configuration whether it is compatible with that
/// style first and increments the counter of list 10 slot 9 for each one that is not. A single style at 100% is drawn
/// whatever the random number (it is below 100 and the threshold is 100).
#[test]
fn a_style_no_configuration_supports_empties_the_set() {
    let styles = BTreeMap::from([(0x2000, Percentage(1.0))]);
    let (t, _s) = world(one_config(false), styles, 60);
    assert_eq!(t.pick_building(&mut candidate()).0, 0);
    assert_eq!(t.outcome_counters_ref()[10][9], 1);
    assert!(t.picked_configuration.borrow().is_none());
}

/// Behaviour: one compatible configuration with one compatible building type gives outcome 27 and picks both; the
/// capacity bounds for the building are (demand target - built + existing, demand limit - built + existing) = (40, 90).
/// Why: the original computes the lower bound as `demandTarget - builtCapacity + existing` (at least the existing
/// capacity) and the upper bound as `demandLimit - builtCapacity + existing` (above the lower one, else lower + 1); the
/// type passes `IsBuildingCompatible` with the developer's purpose and wealth and a capacity inside the bounds.
#[test]
fn one_compatible_configuration_and_type_are_picked() {
    let (t, _s) = world(one_config(true), BTreeMap::new(), 60);
    assert_eq!(t.pick_building(&mut candidate()).0, 27);
    assert_eq!(t.picked_building_type.get(), i32::try_from(TYPE).unwrap());
    assert!(t.picked_configuration.borrow().is_some());
    assert_eq!((t.min_building_capacity(), t.max_building_capacity()), (40, 90));
}

/// Behaviour: when every type of the family is rejected, the outcome is the last rejection (13, capacity above the
/// maximum) and no type is picked, while the configuration stays chosen.
/// Why: the original keeps the last `IsBuildingCompatible` outcome it saw and returns it when both of its type sets
/// are empty. A building of capacity 95 is above the upper bound 90.
#[test]
fn a_family_of_rejected_types_returns_the_last_rejection() {
    let (t, _s) = world(one_config(true), BTreeMap::new(), 95);
    assert_eq!(t.pick_building(&mut candidate()).0, 13);
    assert_eq!(t.picked_building_type.get(), 0);
    assert!(t.picked_configuration.borrow().is_some());
}

/// Behaviour: a subdivision candidate (kind 4) divides the lower bound by its number of lots; a retry lap makes
/// the lower bound the existing capacity plus one before that division.
/// Why: the original adds the subdivision capacity to the lower bound, takes at least the existing capacity, and for
/// kind 4 divides by the candidate's subdivision count; on a retry lap it starts from existing capacity + 1. The upper
/// bound is untouched: 100 - 10 + 0 = 90.
#[test]
fn subdivision_divides_the_lower_capacity_bound() {
    let (t, _s) = world(one_config(true), BTreeMap::new(), 60);
    let mut c = candidate();
    c.kind = 4;
    c.subdivision_count = 5;
    t.set_subdivision_capacity(10);
    // (50 - 10 + 0 + 10) / 5
    assert_eq!(t.pick_building(&mut c).0, 27);
    assert_eq!((t.min_building_capacity(), t.max_building_capacity()), (10, 90));
    // Retry lap: (0 + 1) / 5 = 0, and the upper bound stays 90.
    t.set_is_retry_lap(1);
    assert_eq!(t.pick_building(&mut c).0, 27);
    assert_eq!((t.min_building_capacity(), t.max_building_capacity()), (0, 90));
}
