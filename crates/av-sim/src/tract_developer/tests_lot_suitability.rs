//! `IsLotSuitable`: the outcome of every check, in the order the original makes them, and the
//! remembered outcome. The developer grows zone category 1 with purpose 2; the lot is at (4,5) with
//! the bounding rect (4,5)-(6,7). Expected values read off the original's
//! `TractDeveloper::IsLotSuitable` (its `CanCreateLot` table is the binary's 0, 4, 6, 3).
use super::*;
use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeGrowthDeveloperInterface, FakeLandValueSimulatorInterface,
    FakeLotConfigurationInterface, FakeLotInterface, FakeLotManager, FakeZoneManagerInterface,
};

/// A lot whose answers the test sets.
#[derive(Clone)]
struct Lot {
    livable: bool,
    days: i32,
    state: u32,
    capacity: bool,
    building: i32,
    historical: bool,
    stage: Option<i32>,
    organic: bool,
    road: bool,
}
impl Default for Lot {
    fn default() -> Self {
        Self {
            livable: false,
            days: 0,
            state: 1,
            capacity: false,
            building: 0,
            historical: false,
            stage: None,
            organic: false,
            road: true,
        }
    }
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_location(&self, out_x: &mut i32, out_z: &mut i32) {
        (*out_x, *out_z) = (4, 5);
    }
    fn get_bounding_rect(&self, out_rect: &mut GridRect<i32>) {
        *out_rect = GridRect { x1: 4, y1: 5, x2: 6, y2: 7 };
    }
    fn is_in_livable_state(&self) -> bool {
        self.livable
    }
    fn get_days_since_last_state_change(&self) -> i32 {
        self.days
    }
    fn get_state(&self) -> Lot_HabitationState {
        Lot_HabitationState(self.state)
    }
    fn has_capacity(&self) -> bool {
        self.capacity
    }
    fn get_building_type(&self, _: bool) -> i32 {
        self.building
    }
    fn is_historical(&self) -> bool {
        self.historical
    }
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        self.stage.map(|s| Rc::new(Config(s)) as Rc<dyn LotConfigurationInterface>)
    }
    fn has_organic_road_access(&self, _: BuildingOccupant_PurposeType) -> bool {
        self.organic
    }
    fn has_road_access(&self) -> bool {
        self.road
    }
}

struct Config(i32);
impl Object for Config {}
impl FakeLotConfigurationInterface for Config {
    fn get_growth_stage(&self) -> i32 {
        self.0
    }
}

struct Developer {
    profile: BuildingDevelopmentSimulator_ConstructionProfile,
    purpose: i32,
}
impl Object for Developer {}
impl FakeGrowthDeveloperInterface for Developer {
    fn get_purpose(&self) -> i32 {
        self.purpose
    }
    fn get_construction_info(&self, out: &mut BuildingDevelopmentSimulator_ConstructionProfile) {
        *out = self.profile;
    }
}

struct Zones(i32);
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_type(&self, _: i32, _: i32) -> i32 {
        self.0
    }
}

struct Values(u8);
impl Object for Values {}
impl FakeLandValueSimulatorInterface for Values {
    fn get_land_value(&self, _: i32, _: i32) -> u8 {
        self.0
    }
}

/// The arguments of one `CanCreateLot` call: x, z, width, height and the two ignore flags.
type CanCreateArgs = (i32, i32, i32, i32, bool, bool);

/// A lot manager whose `CanCreateLot` gives the set answer and records its arguments.
struct Lots(i32, RefCell<Vec<CanCreateArgs>>);
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn can_create_lot(
        &self,
        x: i32,
        z: i32,
        width: i32,
        height: i32,
        ignore_existing: bool,
        ignore_terrain: bool,
        _: Option<&Rc<dyn LotConfigurationInterface>>,
    ) -> i32 {
        self.1.borrow_mut().push((x, z, width, height, ignore_existing, ignore_terrain));
        self.0
    }
}

/// A building development simulator whose every building has the set purpose and wealth.
struct Bds(u32, u32);
impl Object for Bds {}
impl FakeBuildingDevelopmentSimulatorInterface for Bds {
    fn get_building_profile(&self, _: u32) -> Rc<BuildingOccupant_BuildingProfile> {
        Rc::new(BuildingOccupant_BuildingProfile { purpose: self.0, wealth: self.1, ..Default::default() })
    }
}

/// The world of one check.
struct Case {
    zone: i32,
    density: (u8, u8),
    land_value: u8,
    can_create: i32,
    purpose: i32,
    building: (u32, u32),
    wealth: i32,
    developer_purpose: i32,
    allow_higher_wealth: bool,
    stage_limit: i32,
}
impl Default for Case {
    fn default() -> Self {
        Self {
            zone: 1,
            density: (0, 0),
            land_value: 0,
            can_create: 7,
            purpose: 2,
            building: (1, 2),
            wealth: 2,
            developer_purpose: 1,
            allow_higher_wealth: false,
            stage_limit: 3,
        }
    }
}

impl Case {
    fn developer(&self) -> (Rc<TractDeveloper>, Rc<Lots>) {
        let t = TractDeveloper::new();
        let profile = BuildingDevelopmentSimulator_ConstructionProfile {
            zone_category: 1,
            density_min: self.density.0,
            density_max: self.density.1,
            ..Default::default()
        };
        *t.growth_developer.borrow_mut() = Some(Rc::new(Developer { profile, purpose: self.purpose }));
        *t.zone_manager.borrow_mut() = Some(Rc::new(Zones(self.zone)));
        *t.land_value_sim.borrow_mut() = Some(Rc::new(Values(self.land_value)));
        let lots = Rc::new(Lots(self.can_create, RefCell::new(Vec::new())));
        *t.lot_manager.borrow_mut() = Some(lots.clone());
        *t.building_development_sim.borrow_mut() = Some(Rc::new(Bds(self.building.0, self.building.1)));
        t.construction_info.set([0, 0, self.wealth, self.developer_purpose]);
        t.set_allow_higher_wealth(self.allow_higher_wealth);
        t.set_profile_stage(self.stage_limit);
        *t.outcome_counters_mut() = vec![vec![0; 32]; 10];
        (t, lots)
    }

    /// The outcome for `lot`, remembered or not.
    fn check(&self, lot: &Lot, remember: bool) -> i32 {
        let (t, _) = self.developer();
        t.is_lot_suitable(&(Rc::new(lot.clone()) as Rc<dyn LotInterface>), remember).0
    }
}

/// Behaviour: a free lot with road access in a zone of the developer's category is suitable (27),
/// and `CanCreateLot` is asked for the lot's rect as x, z, width, height, without ignoring anything.
/// The outcome is counted in list 8 and, remembered, stored for the lot.
/// Why: `TractDeveloper::IsLotSuitable` ends on the road check, passes `1 - x1 + x2` and
/// `1 - z1 + z2`, and always increments the outcome's counter in its eighth list.
#[test]
fn a_free_lot_with_road_access_is_suitable() {
    let (t, lots) = Case::default().developer();
    let lot: Rc<dyn LotInterface> = Rc::new(Lot::default());
    assert_eq!(t.is_lot_suitable(&lot, true).0, 27);
    assert_eq!(*lots.1.borrow(), [(4, 5, 3, 3, false, false)]);
    assert_eq!(t.outcome_counters_ref()[8][27], 1);
    assert_eq!(t.lot_outcomes.borrow().get(&ByAddress(lot.clone())).map(|o| o.0), Some(27));
}

/// Behaviour: a remembered outcome is returned as is, without any check or count; without
/// remembering the lot is checked again and nothing is stored.
/// Why: `IsLotSuitable` looks the lot up in its outcome map first only when asked to remember.
#[test]
fn a_remembered_outcome_is_returned_without_a_check() {
    let (t, lots) = Case::default().developer();
    let lot: Rc<dyn LotInterface> = Rc::new(Lot::default());
    t.lot_outcomes.borrow_mut().insert(ByAddress(lot.clone()), TractDeveloper_Outcome(9));
    assert_eq!(t.is_lot_suitable(&lot, true).0, 9);
    assert!(lots.1.borrow().is_empty());
    assert_eq!(t.outcome_counters_ref()[8][9], 0);
    assert_eq!(t.is_lot_suitable(&lot, false).0, 27);
    assert_eq!(t.lot_outcomes.borrow().get(&ByAddress(lot)).map(|o| o.0), Some(9));
}

/// Behaviour: a zone the developer's category does not fit gives 6 before anything else, even for
/// a lot that changed state yesterday.
/// Why: `IsLotSuitable` tests `BuildingFitsInZone` first.
#[test]
fn a_zone_of_another_kind_gives_6() {
    let fresh = Lot { livable: true, days: 1, ..Lot::default() };
    assert_eq!(Case { zone: 4, ..Case::default() }.check(&fresh, true), 6);
    assert_eq!(Case { zone: 2, ..Case::default() }.check(&fresh, false), 27);
}

/// Behaviour: when remembering, a livable lot whose state changed less than 180 days ago gives 19;
/// at 180 days, or without remembering, the checks go on.
/// Why: `IsLotSuitable` checks `IsInLivableState` and the days since the last state change only
/// when its second argument is set.
#[test]
fn a_recently_changed_livable_lot_gives_19_when_remembering() {
    let c = Case::default();
    assert_eq!(c.check(&Lot { livable: true, days: 179, ..Lot::default() }, true), 19);
    assert_eq!(c.check(&Lot { livable: true, days: 180, ..Lot::default() }, true), 27);
    assert_eq!(c.check(&Lot { livable: true, days: 0, ..Lot::default() }, false), 27);
    assert_eq!(c.check(&Lot { livable: false, days: 0, ..Lot::default() }, true), 27);
}

/// Behaviour: with a land value range in the profile, a value outside it gives 22 and is kept as the
/// last land value; the bounds themselves pass.
/// Why: `IsLotSuitable` asks the land value simulator only when either profile bound is set and
/// stores the value it rejects.
#[test]
fn a_land_value_outside_the_range_gives_22() {
    for (value, outcome) in [(49, 22), (50, 27), (100, 27), (101, 22)] {
        let case = Case { density: (50, 100), land_value: value, ..Case::default() };
        let (t, _) = case.developer();
        let got = t.is_lot_suitable(&(Rc::new(Lot::default()) as Rc<dyn LotInterface>), false).0;
        assert_eq!(got, outcome, "land value {value}");
        let kept = if outcome == 22 { i32::from(value) } else { 0 };
        assert_eq!(t.last_land_value(), kept, "land value {value}");
    }
}

/// Behaviour: lot states 2 and 5 give 4; states 0, 1, 3 and 4 go on.
/// Why: `IsLotSuitable` rejects state 2 and states above 4.
#[test]
fn a_lot_being_built_or_past_abandoned_gives_4() {
    for (state, outcome) in [(0, 27), (1, 27), (2, 4), (3, 27), (4, 27), (5, 4)] {
        assert_eq!(Case::default().check(&Lot { state, ..Lot::default() }, false), outcome, "state {state}");
    }
}

/// Behaviour: a `CanCreateLot` answer other than 7 or 8 ends the check: 0, 1, 2, 3 map to 0, 4, 6,
/// 3, anything above to 0.
/// Why: `IsLotSuitable` goes on only for answers 7 and 8 and maps the rest through its table.
#[test]
fn a_lot_that_cannot_be_rebuilt_maps_the_lot_manager_answer() {
    for (answer, outcome) in [(0, 0), (1, 4), (2, 6), (3, 3), (5, 0), (7, 27), (8, 27), (9, 0)] {
        let case = Case { can_create: answer, ..Case::default() };
        assert_eq!(case.check(&Lot::default(), false), outcome, "answer {answer}");
    }
}

/// Behaviour: an occupied lot (with capacity) without a building gives 4; a building of purpose 5,
/// or of purpose 7 for a developer of purpose 6, gives 15; purpose 7 for another developer goes on.
/// Why: `IsLotSuitable` reads the building type and its profile's purpose before the wealth check.
#[test]
fn an_occupied_lot_without_a_building_or_with_a_special_one() {
    let occupied = Lot { capacity: true, building: 0x10, ..Lot::default() };
    assert_eq!(Case::default().check(&Lot { building: 0, ..occupied.clone() }, false), 4);
    assert_eq!(Case { building: (5, 2), ..Case::default() }.check(&occupied, false), 15);
    let case = Case { building: (7, 2), developer_purpose: 6, ..Case::default() };
    assert_eq!(case.check(&occupied, false), 15);
    let case = Case { building: (7, 2), developer_purpose: 7, ..Case::default() };
    assert_eq!(case.check(&occupied, false), 27);
}

/// Behaviour: when remembering, the building must have the developer's wealth (or a lower one when
/// higher wealth is allowed) and, at the same or a higher wealth, the developer's purpose; else 16.
/// Without remembering the wealth is not checked.
/// Why: the check compares the profile's wealth and purpose with the two stored fields,
/// using >= instead of == when the flag is set.
#[test]
fn an_occupied_lot_of_another_wealth_or_purpose_gives_16_when_remembering() {
    let occupied = Lot { capacity: true, building: 0x10, ..Lot::default() };
    let cases = [
        ((1, 2), false, 27),
        ((1, 1), false, 16),
        ((1, 3), false, 16),
        ((1, 1), true, 27),
        ((1, 3), true, 16),
        ((3, 2), false, 16),
        ((3, 2), true, 16),
        ((3, 1), true, 27),
    ];
    for (building, allow_higher_wealth, outcome) in cases {
        let case = Case { building, allow_higher_wealth, ..Case::default() };
        assert_eq!(case.check(&occupied, true), outcome, "{building:?} {allow_higher_wealth}");
        assert_eq!(case.check(&occupied, false), 27, "{building:?} {allow_higher_wealth}");
    }
}

/// Behaviour: an occupied historical lot gives 18.
/// Why: `IsLotSuitable` checks `IsHistorical` after the building checks.
#[test]
fn an_occupied_historical_lot_gives_18() {
    let lot = Lot { capacity: true, building: 0x10, historical: true, ..Lot::default() };
    assert_eq!(Case::default().check(&lot, false), 18);
    assert_eq!(Case::default().check(&Lot { historical: true, ..Lot::default() }, false), 27);
}

/// Behaviour: the lot configuration's growth stage must be under the developer's stage limit (3)
/// for a building of the same wealth, or at most the limit for another wealth; else 17. A lot
/// without a configuration skips the check.
/// Why: the check compares the growth stage with > when the building's wealth equals the
/// developer's and with >= otherwise.
#[test]
fn an_occupied_lot_at_the_stage_limit_gives_17() {
    let lot = |stage| Lot { capacity: true, building: 0x10, stage, ..Lot::default() };
    let same = Case::default();
    assert_eq!(same.check(&lot(Some(2)), false), 27);
    assert_eq!(same.check(&lot(Some(3)), false), 17);
    assert_eq!(same.check(&lot(None), false), 27);
    let other = Case { building: (1, 1), ..Case::default() };
    assert_eq!(other.check(&lot(Some(3)), false), 27);
    assert_eq!(other.check(&lot(Some(4)), false), 17);
}

/// Behaviour: the road check is organic road access for developer purposes 6 to 8 and plain road
/// access for others: 27 with access, 21 without.
/// Why: `IsLotSuitable` ends with `HasOrganicRoadAccess(purpose)` for purposes 6..=8 and
/// `HasRoadAccess` for purposes other than 1.
#[test]
fn the_road_check_depends_on_the_developer_purpose() {
    let organic_only = Lot { organic: true, road: false, ..Lot::default() };
    let road_only = Lot { organic: false, road: true, ..Lot::default() };
    for purpose in [6, 7, 8] {
        let case = Case { purpose, ..Case::default() };
        assert_eq!((case.check(&organic_only, false), case.check(&road_only, false)), (27, 21), "{purpose}");
    }
    for purpose in [2, 5, 9] {
        let case = Case { purpose, ..Case::default() };
        assert_eq!((case.check(&organic_only, false), case.check(&road_only, false)), (21, 27), "{purpose}");
    }
}
