//! Abandonment decisions of the lot developer: the power, travel, water and desirability tests, the
//! day counters behind them, and the order in which `update_lot` lets them move a lot to state 4.
//!
//! The zot-prop bookkeeping is kept out of the way by pre-setting the lot's zot kind property to the
//! kind the test would add, so the prop manager is never asked to create a prop.
use super::*;
use ::av_lib::property::PropertyHolder;
use av_testkit::FakeGrid;
use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeBuildingOccupantInterface, FakeCityInterface,
    FakeGrowthDeveloperInterface, FakeLotConfigurationInterface, FakeLotInterface, FakeOccupantInterface,
    FakePlumbingSimulatorInterface, FakePowerSimulatorInterface, FakePropManagerInterface,
    FakeTrafficSimulatorInterface,
};
use framework::Object;
use std::cell::Cell;

/// A building occupant with a fixed bounding box.
struct BoxOcc {
    min: [f32; 3],
    max: [f32; 3],
}
impl Object for BoxOcc {}
impl FakeOccupantInterface for BoxOcc {
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        *out_min = self.min;
        *out_max = self.max;
    }
}
struct Bld(Rc<BoxOcc>);
impl Object for Bld {}
impl FakeBuildingOccupantInterface for Bld {
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        self.0.clone()
    }
}

/// A lot whose state is plain cells; records every `set_state` call.
struct Lot {
    holder: Rc<PropertyHolder>,
    state: Cell<u32>,
    condition: Cell<u32>,
    has_power: Cell<bool>,
    needs_power: Cell<bool>,
    building: RefCell<Option<Rc<dyn BuildingOccupantInterface>>>,
    location: (i32, i32),
    road: Cell<bool>,
    organic_road: Cell<bool>,
    job_access: Cell<bool>,
    travel_jobs: Cell<f32>,
    building_type: i32,
    set_states: RefCell<Vec<(u32, u32, i32)>>,
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn get_state(&self) -> Lot_HabitationState {
        Lot_HabitationState(self.state.get())
    }
    fn set_state(&self, state: Lot_HabitationState, wealth: BuildingOccupant_WealthType, reason: Lot_VacateReason) {
        self.set_states.borrow_mut().push((state.0, wealth.0, reason.0));
        self.state.set(state.0);
    }
    fn get_condition(&self) -> Lot_BuildingCondition {
        Lot_BuildingCondition(self.condition.get())
    }
    fn set_condition(&self, c: Lot_BuildingCondition) {
        self.condition.set(c.0);
    }
    fn get_has_power(&self) -> bool {
        self.has_power.get()
    }
    fn set_has_power(&self, v: bool) {
        self.has_power.set(v);
    }
    fn get_needs_power(&self) -> bool {
        self.needs_power.get()
    }
    fn get_building(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.building.borrow().clone()
    }
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = GridRect { x1: self.location.0, y1: self.location.1, x2: self.location.0, y2: self.location.1 };
    }
    fn get_location(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = self.location;
    }
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        Some(Rc::new(Cfg))
    }
    fn get_building_type(&self, _use_configuration: bool) -> i32 {
        self.building_type
    }
    fn is_in_livable_state(&self) -> bool {
        matches!(self.state.get(), 3)
    }
    fn get_occupant_wealth(&self) -> BuildingOccupant_WealthType {
        BuildingOccupant_WealthType(0)
    }
    fn get_occupancy(&self) -> f32 {
        1.0
    }
    fn get_days_since_last_state_change(&self) -> i32 {
        0
    }
    fn has_road_access(&self) -> bool {
        self.road.get()
    }
    fn has_organic_road_access(&self, _purpose: BuildingOccupant_PurposeType) -> bool {
        self.organic_road.get()
    }
    fn has_job_access(&self) -> bool {
        self.job_access.get()
    }
    fn get_jobs(&self, out: &mut [f32; 4]) -> f32 {
        *out = [0.0; 4];
        0.0
    }
    fn get_travel_jobs(&self, wealth: BuildingOccupant_WealthType) -> f32 {
        if wealth.0 == 1 { self.travel_jobs.get() } else { 0.0 }
    }
    fn get_unit(&self) -> Option<Rc<dyn BusinessUnitInterface>> {
        None
    }
    fn reset_travel_population(&self) {}
    fn add_travel_population(&self, _lot: Option<&Rc<dyn LotInterface>>) {}
}

/// Lot configuration with growth stage 2 (above the developer's water cap of 1).
struct Cfg;
impl Object for Cfg {}
impl FakeLotConfigurationInterface for Cfg {
    fn get_growth_stage(&self) -> i32 {
        2
    }
    fn get_primary_building_configuration_object(&self) -> Option<Rc<LotConfigObject>> {
        None
    }
}

/// The growth developer: purpose, water supply cap and a uniform desirability map.
struct Dev {
    purpose: i32,
    cap: i32,
    desirability: Rc<FakeGrid<i16>>,
}
impl Object for Dev {}
impl FakeGrowthDeveloperInterface for Dev {
    fn get_purpose(&self) -> i32 {
        self.purpose
    }
    fn get_water_supply_cap(&self) -> i32 {
        self.cap
    }
    fn get_desirability_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        Some(self.desirability.clone())
    }
}

struct Bds {
    purpose: Cell<u32>,
    ignore_power: Cell<bool>,
    ignore_plumbing: Cell<bool>,
    dev: Rc<Dev>,
}
impl Object for Bds {}
impl FakeBuildingDevelopmentSimulatorInterface for Bds {
    fn get_building_profile(&self, _t: u32) -> Rc<BuildingOccupant_BuildingProfile> {
        Rc::new(BuildingOccupant_BuildingProfile {
            purpose: self.purpose.get(),
            wealth: 0,
            word_8: 0,
            density: 0,
            lookup_maps: Vec::new(),
        })
    }
    fn cheat_ignore_power(&self) -> bool {
        self.ignore_power.get()
    }
    fn cheat_ignore_plumbing(&self) -> bool {
        self.ignore_plumbing.get()
    }
    fn cheat_coffee_bar(&self) -> bool {
        false
    }
    fn get_developer_type(
        &self,
        _p: BuildingOccupant_PurposeType,
        _w: BuildingOccupant_WealthType,
    ) -> BuildingDevelopmentSimulator_DeveloperType {
        BuildingDevelopmentSimulator_DeveloperType(0)
    }
    fn get_developer(
        &self,
        _p: BuildingOccupant_PurposeType,
        _w: BuildingOccupant_WealthType,
    ) -> Option<Rc<dyn GrowthDeveloperInterface>> {
        Some(self.dev.clone())
    }
    fn get_developer_by_type(
        &self,
        _t: BuildingDevelopmentSimulator_DeveloperType,
    ) -> Option<Rc<dyn GrowthDeveloperInterface>> {
        Some(self.dev.clone())
    }
}

struct Power {
    powered: Cell<bool>,
    asked: RefCell<Vec<(i32, i32)>>,
}
impl Object for Power {}
impl FakePowerSimulatorInterface for Power {
    fn is_powered(&self, x: i32, z: i32) -> bool {
        self.asked.borrow_mut().push((x, z));
        self.powered.get()
    }
}

struct Water {
    watered: Cell<bool>,
    asked: RefCell<Vec<(i32, i32)>>,
}
impl Object for Water {}
impl FakePlumbingSimulatorInterface for Water {
    fn is_cell_watered(&self, x: i32, z: i32) -> bool {
        self.asked.borrow_mut().push((x, z));
        self.watered.get()
    }
}

struct City;
impl Object for City {}
impl FakeCityInterface for City {
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

struct NoProps;
impl Object for NoProps {}
impl FakePropManagerInterface for NoProps {
    fn get_lot_props(&self, _out: &mut Vec<Rc<dyn OccupantInterface>>, _lot: Option<&Rc<dyn LotInterface>>) -> bool {
        true
    }
}

struct Traffic(Rc<FakeGrid<u8>>);
impl Object for Traffic {}
impl FakeTrafficSimulatorInterface for Traffic {
    fn get_trip_length_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        Some(self.0.clone())
    }
}

/// A developer wired to the fakes above, and the lot at cell (3, 5) in state 3 that it works on.
struct Rig {
    d: Rc<LotDeveloper>,
    lot: Rc<Lot>,
    dynlot: Rc<dyn LotInterface>,
    bds: Rc<Bds>,
    power: Rc<Power>,
    water: Rc<Water>,
    trip: Rc<FakeGrid<u8>>,
}

fn rig() -> Rig {
    let d = LotDeveloper::new();
    let dev = Rc::new(Dev { purpose: 2, cap: 1, desirability: FakeGrid::uniform(50i16) });
    let bds =
        Rc::new(Bds { purpose: Cell::new(2), ignore_power: Cell::new(false), ignore_plumbing: Cell::new(false), dev });
    let power = Rc::new(Power { powered: Cell::new(true), asked: RefCell::default() });
    let water = Rc::new(Water { watered: Cell::new(true), asked: RefCell::default() });
    let trip = FakeGrid::uniform(1u8);
    *d.building_development_sim.borrow_mut() = Some(bds.clone());
    *d.power_sim.borrow_mut() = Some(power.clone());
    *d.plumbing_sim.borrow_mut() = Some(water.clone());
    *d.city.borrow_mut() = Some(Rc::new(City));
    *d.prop_manager.borrow_mut() = Some(Rc::new(NoProps));
    *d.traffic_sim.borrow_mut() = Some(Rc::new(Traffic(trip.clone())));
    let lot = Rc::new(Lot {
        holder: PropertyHolder::new().into_rc(),
        state: Cell::new(3),
        condition: Cell::new(1),
        has_power: Cell::new(true),
        needs_power: Cell::new(true),
        building: RefCell::new(None),
        location: (3, 5),
        road: Cell::new(true),
        organic_road: Cell::new(true),
        job_access: Cell::new(true),
        travel_jobs: Cell::new(0.0),
        building_type: 7,
        set_states: RefCell::default(),
    });
    let dynlot: Rc<dyn LotInterface> = lot.clone();
    Rig { d, lot, dynlot, bds, power, water, trip }
}

impl Rig {
    fn holder(&self) -> Rc<dyn PropertyHolderInterface> {
        self.lot.holder.clone()
    }
    /// Sets a day counter property.
    fn set_counter(&self, id: u32, n: u32) {
        counter_variant(&*self.holder(), id).set_val_uint32(n);
    }
    /// Reads a day counter property, `None` when the lot never got it.
    fn counter(&self, id: u32) -> Option<u32> {
        self.holder().get_property(id).map(|p| variant_u32(&*p.get_property_value_mut()))
    }
    /// Pre-sets the zot kind so that adding a zot prop of that kind leaves the prop manager alone.
    fn zot(&self, kind: u32) {
        self.set_counter(PROP_LOT_ZOT_KIND, kind);
    }
    fn profile(&self, purpose: u32) -> BuildingOccupant_BuildingProfile {
        BuildingOccupant_BuildingProfile { purpose, wealth: 0, word_8: 0, density: 0, lookup_maps: Vec::new() }
    }
}

// ------------------------------------------------------------------------------------------------
// TestPower
// ------------------------------------------------------------------------------------------------

/// Behaviour: the first day without power counts 1 and still passes (returns 1). Why: the original adds one to the no-power day counter and returns whether the new count is below 3.
#[test]
fn power_first_unpowered_day_counts_one_and_passes() {
    let r = rig();
    r.power.powered.set(false);
    r.zot(4);
    assert_eq!(r.d.test_power(&r.dynlot, 3, 5), 1);
    assert_eq!(r.counter(PROP_NO_POWER_DAYS), Some(1));
}

/// Behaviour: the second unpowered day still passes and the third fails (returns 0). Why: the original returns `count + 1 < 3`, so a lot is abandoned on its third consecutive day without power.
#[test]
fn power_fails_on_the_third_consecutive_unpowered_day() {
    let r = rig();
    r.power.powered.set(false);
    r.zot(4);
    r.set_counter(PROP_NO_POWER_DAYS, 1);
    assert_eq!(r.d.test_power(&r.dynlot, 3, 5), 1);
    assert_eq!(r.counter(PROP_NO_POWER_DAYS), Some(2));
    assert_eq!(r.d.test_power(&r.dynlot, 3, 5), 0);
    assert_eq!(r.counter(PROP_NO_POWER_DAYS), Some(3));
}

/// Behaviour: a powered lot returns 2 and zeroes the no-power counter. Why: the original resets the counter to 0 and returns 2 whenever power is present.
#[test]
fn power_present_resets_the_counter_and_returns_two() {
    let r = rig();
    r.set_counter(PROP_NO_POWER_DAYS, 2);
    assert_eq!(r.d.test_power(&r.dynlot, 3, 5), 2);
    assert_eq!(r.counter(PROP_NO_POWER_DAYS), Some(0));
}

/// Behaviour: a lot without a building is asked about power at its own location. Why: the original uses `GetLocation` of the lot when it has no building.
#[test]
fn power_without_building_queries_the_lot_location() {
    let r = rig();
    r.d.test_power(&r.dynlot, 99, 99);
    assert_eq!(*r.power.asked.borrow(), vec![(3, 5)]);
}

/// Behaviour: a lot with a building is asked about power at its bounding box centre divided by two cell widths. Why: the original adds the box corners and divides by twice the city's cell width, truncating.
#[test]
fn power_with_building_queries_the_box_centre_cell() {
    let r = rig();
    let b: Rc<dyn BuildingOccupantInterface> =
        Rc::new(Bld(Rc::new(BoxOcc { min: [32.0, 0.0, 64.0], max: [96.0, 9.0, 192.0] })));
    *r.lot.building.borrow_mut() = Some(b);
    r.zot(4);
    r.d.test_power(&r.dynlot, 99, 99);
    assert_eq!(*r.power.asked.borrow(), vec![(4, 8)]);
}

/// Behaviour: a building that needs no power is never counted as unpowered, whatever the grid says. Why: the original takes the powered answer as true when the building does not need power, then clears the counter.
#[test]
fn power_not_needed_always_passes() {
    let r = rig();
    r.power.powered.set(false);
    r.lot.needs_power.set(false);
    let b: Rc<dyn BuildingOccupantInterface> = Rc::new(Bld(Rc::new(BoxOcc { min: [0.0; 3], max: [16.0; 3] })));
    *r.lot.building.borrow_mut() = Some(b);
    r.set_counter(PROP_NO_POWER_DAYS, 2);
    assert_eq!(r.d.test_power(&r.dynlot, 3, 5), 2);
    assert_eq!(r.counter(PROP_NO_POWER_DAYS), Some(0));
    assert!(r.power.asked.borrow().is_empty());
}

/// Behaviour: the ignore-power cheat makes every lot powered. Why: the original skips the power grid query when the building development simulator's cheat flag is set.
#[test]
fn power_cheat_ignores_missing_power() {
    let r = rig();
    r.power.powered.set(false);
    r.bds.ignore_power.set(true);
    assert_eq!(r.d.test_power(&r.dynlot, 3, 5), 2);
    assert!(r.power.asked.borrow().is_empty());
}

/// Behaviour: losing power clears the lot's has-power flag and turns condition 0 into 1. Why: the original writes the new has-power flag when it differs and raises a perfect condition to 1 on a power loss.
#[test]
fn power_loss_flips_flag_and_condition() {
    let r = rig();
    r.power.powered.set(false);
    r.lot.condition.set(0);
    r.zot(4);
    r.d.test_power(&r.dynlot, 3, 5);
    assert!(!r.lot.has_power.get());
    assert_eq!(r.lot.condition.get(), 1);
}

/// Behaviour: regaining power sets the flag and turns condition 1 back into 0. Why: the original restores condition 0 from 1 when the lot becomes powered again.
#[test]
fn power_regained_restores_flag_and_condition() {
    let r = rig();
    r.lot.has_power.set(false);
    r.lot.condition.set(1);
    assert_eq!(r.d.test_power(&r.dynlot, 3, 5), 2);
    assert!(r.lot.has_power.get());
    assert_eq!(r.lot.condition.get(), 0);
}

/// Behaviour: a lot that already lacks power keeps counting days on every visit. Why: the original counts a day whenever the lot is unpowered and needs power, not only on the transition.
#[test]
fn power_stays_out_keeps_counting() {
    let r = rig();
    r.power.powered.set(false);
    r.lot.has_power.set(false);
    r.zot(4);
    r.set_counter(PROP_NO_POWER_DAYS, 4);
    assert_eq!(r.d.test_power(&r.dynlot, 3, 5), 0);
    assert_eq!(r.counter(PROP_NO_POWER_DAYS), Some(5));
}

// ------------------------------------------------------------------------------------------------
// TestTravel
// ------------------------------------------------------------------------------------------------

/// Behaviour: a lot in a state other than 1, 3 or 4 passes without a road and zeroes its counter. Why: the original only runs the access check for states 1, 3 and 4 (bit mask 26).
#[test]
fn travel_ignores_states_outside_one_three_four() {
    for s in [0u32, 2, 5, 6] {
        let r = rig();
        r.lot.state.set(s);
        r.lot.road.set(false);
        r.lot.travel_jobs.set(5.0);
        r.set_counter(PROP_NO_TRAVEL_DAYS, 2);
        assert!(r.d.test_travel(&r.dynlot, &r.profile(2), 3, 5), "state {s}");
        assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(0), "state {s}");
    }
}

/// Behaviour: a lot with travel jobs but no road fails on its third consecutive day. Why: the original adds one to the no-travel counter and returns whether it is below 3 when road access is missing.
#[test]
fn travel_without_road_fails_on_the_third_day() {
    let r = rig();
    r.lot.road.set(false);
    r.lot.travel_jobs.set(1.0);
    r.zot(6);
    let p = r.profile(2);
    assert!(r.d.test_travel(&r.dynlot, &p, 3, 5));
    assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(1));
    assert!(r.d.test_travel(&r.dynlot, &p, 3, 5));
    assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(2));
    assert!(!r.d.test_travel(&r.dynlot, &p, 3, 5));
    assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(3));
}

/// Behaviour: with no travel jobs of wealth 1, 2 or 3 a missing road does not matter: the lot passes and a running no-travel count goes back to 0. Why: the original only asks for road access when one of the three travel job counts is positive; on a pass it zeroes the counter property if the lot has one.
#[test]
fn travel_without_jobs_does_not_need_a_road() {
    let r = rig();
    r.lot.road.set(false);
    r.lot.travel_jobs.set(0.0);
    r.set_counter(PROP_NO_TRAVEL_DAYS, 2);
    assert!(r.d.test_travel(&r.dynlot, &r.profile(2), 3, 5));
    assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(0));
}

/// Behaviour: a lot that passes the travel test and never failed it gets no no-travel counter. Why: on a pass the original looks the counter property up and zeroes it only when it exists; only a failing day creates it.
#[test]
fn passing_the_travel_test_does_not_create_the_counter() {
    let r = rig();
    r.lot.travel_jobs.set(0.0);
    assert!(r.d.test_travel(&r.dynlot, &r.profile(2), 3, 5));
    assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), None);
}

/// Behaviour: purposes 5 to 8 are judged by organic road access, not by plain road access. Why: the original calls `HasOrganicRoadAccess` for purposes 5..8 and ignores `HasRoadAccess`.
#[test]
fn travel_purposes_five_to_eight_use_organic_access() {
    for purpose in [5u32, 6, 7, 8] {
        let r = rig();
        r.zot(6);
        r.lot.road.set(true);
        r.lot.organic_road.set(false);
        assert!(r.d.test_travel(&r.dynlot, &r.profile(purpose), 3, 5), "day 1 purpose {purpose}");
        assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(1), "purpose {purpose}");
        r.lot.road.set(false);
        r.lot.organic_road.set(true);
        assert!(r.d.test_travel(&r.dynlot, &r.profile(purpose), 3, 5));
        assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(0), "purpose {purpose}");
    }
}

/// Behaviour: purpose 1 needs both road access and job access. Why: the original takes the job access answer only when road access is present, and fails otherwise.
#[test]
fn travel_purpose_one_needs_road_and_jobs() {
    let r = rig();
    r.zot(6);
    r.lot.job_access.set(false);
    r.d.test_travel(&r.dynlot, &r.profile(1), 3, 5);
    assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(1));
    r.lot.job_access.set(true);
    r.lot.road.set(false);
    r.d.test_travel(&r.dynlot, &r.profile(1), 3, 5);
    assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(2));
    r.lot.road.set(true);
    r.d.test_travel(&r.dynlot, &r.profile(1), 3, 5);
    assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(0));
}

/// Behaviour: a livable (state 3) purpose 1 lot with access but a zero trip length is counted too, and it fails only from the 7th day on. Why: the original counts the day, adds zot prop 7 from day 3 and returns false once the count reaches 7.
#[test]
fn travel_zero_trip_length_fails_from_the_seventh_day() {
    let r = rig();
    r.trip.value.set(0);
    r.zot(7);
    let p = r.profile(1);
    for day in 1..=6u32 {
        r.zot(7);
        assert!(r.d.test_travel(&r.dynlot, &p, 3, 5), "day {day}");
        assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(day));
    }
    assert!(!r.d.test_travel(&r.dynlot, &p, 3, 5));
    assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(7));
}

/// Behaviour: below day 3 a zero trip length only counts and clears the travel zot props; from day 3 the zot prop 7 stays. Why: the original removes zot kinds 6 and 7 unless the lot is in state 3 with a count of 3 or more.
#[test]
fn travel_zero_trip_length_zot_seven_starts_on_day_three() {
    let r = rig();
    r.trip.value.set(0);
    r.zot(7);
    r.set_counter(PROP_NO_TRAVEL_DAYS, 1);
    r.d.test_travel(&r.dynlot, &r.profile(1), 3, 5);
    assert_eq!(r.counter(PROP_LOT_ZOT_KIND), Some(0));
    r.zot(7);
    r.d.test_travel(&r.dynlot, &r.profile(1), 3, 5);
    assert_eq!(r.counter(PROP_NO_TRAVEL_DAYS), Some(3));
    assert_eq!(r.counter(PROP_LOT_ZOT_KIND), Some(7));
}

/// Behaviour: a zero trip length in an abandoned lot (state 4) never fails. Why: the original only escalates the zero trip length case for state 3.
#[test]
fn travel_zero_trip_length_in_state_four_always_passes() {
    let r = rig();
    r.lot.state.set(4);
    r.trip.value.set(0);
    r.set_counter(PROP_NO_TRAVEL_DAYS, 20);
    assert!(r.d.test_travel(&r.dynlot, &r.profile(1), 3, 5));
}

// ------------------------------------------------------------------------------------------------
// TestWater
// ------------------------------------------------------------------------------------------------

/// Behaviour: a lot that needs water and has none passes on days 1 and 2 and fails on day 3. Why: the original increments the no-water counter and returns false once it is above 2.
#[test]
fn water_fails_on_the_third_dry_day() {
    let r = rig();
    r.water.watered.set(false);
    r.zot(5);
    assert!(r.d.test_water(&r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_NO_WATER_DAYS), Some(1));
    assert!(r.d.test_water(&r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_NO_WATER_DAYS), Some(2));
    assert!(!r.d.test_water(&r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_NO_WATER_DAYS), Some(3));
    assert_eq!(*r.water.asked.borrow(), vec![(3, 5); 3]);
}

/// Behaviour: a watered cell resets the counter and passes. Why: the original zeroes the no-water counter and removes zot prop 5 when the cell is watered.
#[test]
fn water_present_resets_the_counter() {
    let r = rig();
    r.set_counter(PROP_NO_WATER_DAYS, 2);
    r.zot(5);
    assert!(r.d.test_water(&r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_NO_WATER_DAYS), Some(0));
    assert_eq!(r.counter(PROP_LOT_ZOT_KIND), Some(0));
}

/// Behaviour: a lot whose growth stage does not exceed the developer's water supply cap needs no water. Why: the original treats the lot as served when stage <= the developer's cap.
#[test]
fn water_not_needed_below_the_supply_cap() {
    let mut r = rig();
    r.water.watered.set(false);
    r.bds = Rc::new(Bds {
        purpose: Cell::new(2),
        ignore_power: Cell::new(false),
        ignore_plumbing: Cell::new(false),
        dev: Rc::new(Dev { purpose: 2, cap: 2, desirability: FakeGrid::uniform(50i16) }),
    });
    *r.d.building_development_sim.borrow_mut() = Some(r.bds.clone());
    r.set_counter(PROP_NO_WATER_DAYS, 2);
    assert!(r.d.test_water(&r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_NO_WATER_DAYS), Some(0));
}

/// Behaviour: a lot in a state other than 2, 3 or 4 never needs water. Why: the original only looks at the building when the state minus 2 is below 3.
#[test]
fn water_not_needed_outside_states_two_to_four() {
    for s in [0u32, 1, 5] {
        let r = rig();
        r.lot.state.set(s);
        r.water.watered.set(false);
        r.set_counter(PROP_NO_WATER_DAYS, 2);
        assert!(r.d.test_water(&r.dynlot, 3, 5), "state {s}");
        assert_eq!(r.counter(PROP_NO_WATER_DAYS), Some(0), "state {s}");
    }
}

/// Behaviour: a lot whose building purpose is 0 always needs water. Why: the original sets the no-water-needed flag to false for purpose 0 without comparing growth stages.
#[test]
fn water_purpose_zero_always_needs_water() {
    let r = rig();
    r.bds.purpose.set(0);
    r.water.watered.set(false);
    r.zot(5);
    assert!(r.d.test_water(&r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_NO_WATER_DAYS), Some(1));
}

/// Behaviour: the plumbing cheat makes every lot watered. Why: the original resets the counter when the building development simulator's ignore-plumbing flag is set.
#[test]
fn water_cheat_ignores_missing_water() {
    let r = rig();
    r.bds.ignore_plumbing.set(true);
    r.water.watered.set(false);
    r.set_counter(PROP_NO_WATER_DAYS, 2);
    assert!(r.d.test_water(&r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_NO_WATER_DAYS), Some(0));
}

// ------------------------------------------------------------------------------------------------
// TestDesirability
// ------------------------------------------------------------------------------------------------

/// Behaviour: a livable lot whose desirability (cell value / 100) is below 0.2 counts a day, and the first two days always pass. Why: the original passes while the count is at most 2 plus RandomSint32RangeUniform(0, 7), a value in 0 to 6.
#[test]
fn desirability_first_two_low_days_always_pass() {
    let r = rig();
    r.bds.dev.desirability.value.set(19);
    assert!(r.d.test_desirability(&*r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_LOW_DESIRABILITY_DAYS), Some(1));
    assert!(r.d.test_desirability(&*r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_LOW_DESIRABILITY_DAYS), Some(2));
}

/// Behaviour: lot (3, 5) passes its seventh low-desirability day and fails its eighth.
/// Why: the original seeds Random with (x << 16) + z = 196613; the first LCG step
/// (196613 * 1103515245 + 12345 = 216965442877530) gives bits 16..47 = 3310629926, and
/// RandomSint32RangeUniform(0, 7) = 3310629926 * 7 >> 32 = 5, so the limit is 2 + 5 = 7.
#[test]
fn desirability_edge_for_lot_three_five_is_seven_days() {
    let r = rig();
    r.bds.dev.desirability.value.set(0);
    r.set_counter(PROP_LOW_DESIRABILITY_DAYS, 6);
    assert!(r.d.test_desirability(&*r.dynlot, 3, 5), "day 7 is still within 2 + 5");
    assert_eq!(r.counter(PROP_LOW_DESIRABILITY_DAYS), Some(7));
    assert!(!r.d.test_desirability(&*r.dynlot, 3, 5), "day 8 is past 2 + 5");
    assert_eq!(r.counter(PROP_LOW_DESIRABILITY_DAYS), Some(8));
}

/// Behaviour: once the count passes 8 (2 plus the largest random value 6) every lot fails.
/// Why: RandomSint32RangeUniform(0, 7) returns (bits * 7) >> 32, never 7, so the limit is at most 8.
#[test]
fn desirability_fails_beyond_eight_low_days_for_any_lot() {
    let r = rig();
    r.bds.dev.desirability.value.set(0);
    for (x, z) in [(0, 0), (3, 5), (17, 42), (63, 63), (255, 1)] {
        r.set_counter(PROP_LOW_DESIRABILITY_DAYS, 8);
        assert!(!r.d.test_desirability(&*r.dynlot, x, z), "lot ({x}, {z})");
        assert_eq!(r.counter(PROP_LOW_DESIRABILITY_DAYS), Some(9), "lot ({x}, {z})");
    }
}

/// Behaviour: a desirability of exactly 0.2 is not low and resets the counter. Why: the original counts a day only when the 0.2 threshold is greater than value / 100.
#[test]
fn desirability_at_the_threshold_passes_and_resets() {
    let r = rig();
    r.bds.dev.desirability.value.set(20);
    r.set_counter(PROP_LOW_DESIRABILITY_DAYS, 6);
    assert!(r.d.test_desirability(&*r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_LOW_DESIRABILITY_DAYS), Some(0));
}

/// Behaviour: a lot that is not livable passes and resets the counter, however low the desirability. Why: the original only runs the desirability check for livable lots.
#[test]
fn desirability_ignored_for_lots_that_are_not_livable() {
    let r = rig();
    r.lot.state.set(4);
    r.bds.dev.desirability.value.set(0);
    r.set_counter(PROP_LOW_DESIRABILITY_DAYS, 12);
    assert!(r.d.test_desirability(&*r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_LOW_DESIRABILITY_DAYS), Some(0));
}

/// Behaviour: a lot of developer purpose 5 passes at once and its counter is left as it was. Why: the original returns true as soon as the developer's purpose is 5, before it touches the counter.
#[test]
fn desirability_purpose_five_is_exempt() {
    let mut r = rig();
    r.bds = Rc::new(Bds {
        purpose: Cell::new(2),
        ignore_power: Cell::new(false),
        ignore_plumbing: Cell::new(false),
        dev: Rc::new(Dev { purpose: 5, cap: 1, desirability: FakeGrid::uniform(0i16) }),
    });
    *r.d.building_development_sim.borrow_mut() = Some(r.bds.clone());
    r.set_counter(PROP_LOW_DESIRABILITY_DAYS, 12);
    assert!(r.d.test_desirability(&*r.dynlot, 3, 5));
    assert_eq!(r.counter(PROP_LOW_DESIRABILITY_DAYS), Some(12));
}

// ------------------------------------------------------------------------------------------------
// UpdateLot
// ------------------------------------------------------------------------------------------------

/// Makes every test of a state 3 lot fail today: power and water at their third day, desirability past nine days, and no organic road for purpose 6.
fn fail_all(r: &Rig) {
    r.power.powered.set(false);
    r.zot(4);
    r.set_counter(PROP_NO_POWER_DAYS, 2);
    r.water.watered.set(false);
    r.set_counter(PROP_NO_WATER_DAYS, 2);
    r.bds.dev.desirability.value.set(0);
    r.set_counter(PROP_LOW_DESIRABILITY_DAYS, 9);
    r.bds.purpose.set(6);
    r.lot.organic_road.set(false);
    r.set_counter(PROP_NO_TRAVEL_DAYS, 2);
}

/// Behaviour: a lot that passes every test keeps its state and the visit reports no change. Why: the original only sets the state when the combined result differs from the current one.
#[test]
fn update_lot_healthy_lot_is_unchanged() {
    let r = rig();
    assert!(!r.d.update_lot(&r.dynlot));
    assert!(r.lot.set_states.borrow().is_empty());
    assert_eq!(r.lot.state.get(), 3);
}

/// Behaviour: a missing road (travel failure) wins over every other reason and gives reason 4. Why: the original picks the reason 4 first, then 3 for water, then 2 for power, then 1 for desirability.
#[test]
fn update_lot_travel_failure_wins_over_all() {
    let r = rig();
    fail_all(&r);
    assert!(r.d.update_lot(&r.dynlot));
    assert_eq!(*r.lot.set_states.borrow(), vec![(4, 0, 4)]);
}

/// Behaviour: with water, power and desirability failing, the reason is 3 (no water). Why: the original reports the water failure before power and desirability.
#[test]
fn update_lot_water_failure_wins_over_power_and_desirability() {
    let r = rig();
    fail_all(&r);
    r.bds.purpose.set(2);
    assert!(r.d.update_lot(&r.dynlot));
    assert_eq!(*r.lot.set_states.borrow(), vec![(4, 0, 3)]);
}

/// Behaviour: with power and desirability failing, the reason is 2 (no power). Why: the original reports the power failure before the desirability failure.
#[test]
fn update_lot_power_failure_wins_over_desirability() {
    let r = rig();
    fail_all(&r);
    r.bds.purpose.set(2);
    r.water.watered.set(true);
    assert!(r.d.update_lot(&r.dynlot));
    assert_eq!(*r.lot.set_states.borrow(), vec![(4, 0, 2)]);
}

/// Behaviour: a lot that only fails desirability moves to state 4 with reason 1. Why: the original reports reason 1 when no other test failed.
#[test]
fn update_lot_desirability_alone_gives_reason_one() {
    let r = rig();
    r.bds.dev.desirability.value.set(0);
    r.set_counter(PROP_LOW_DESIRABILITY_DAYS, 9);
    assert!(r.d.update_lot(&r.dynlot));
    assert_eq!(*r.lot.set_states.borrow(), vec![(4, 0, 1)]);
}

/// Behaviour: a lot that only lost water for the third day moves to state 4 with reason 3. Why: the original abandons when `TestWater` returns false.
#[test]
fn update_lot_water_alone_gives_reason_three() {
    let r = rig();
    r.water.watered.set(false);
    r.zot(5);
    r.set_counter(PROP_NO_WATER_DAYS, 2);
    assert!(r.d.update_lot(&r.dynlot));
    assert_eq!(*r.lot.set_states.borrow(), vec![(4, 0, 3)]);
}

/// Behaviour: a lot that only lost power for the third day moves to state 4 with reason 2. Why: the original abandons when `TestPower` returns 0.
#[test]
fn update_lot_power_alone_gives_reason_two() {
    let r = rig();
    r.power.powered.set(false);
    r.zot(4);
    r.set_counter(PROP_NO_POWER_DAYS, 2);
    assert!(r.d.update_lot(&r.dynlot));
    assert_eq!(*r.lot.set_states.borrow(), vec![(4, 0, 2)]);
}

/// Behaviour: the first and second day without power do not abandon the lot. Why: `TestPower` returns 1 for counts below 3 and the original only abandons on 0.
#[test]
fn update_lot_power_loss_is_tolerated_for_two_days() {
    let r = rig();
    r.power.powered.set(false);
    r.zot(4);
    assert!(!r.d.update_lot(&r.dynlot));
    assert!(!r.d.update_lot(&r.dynlot));
    assert_eq!(r.lot.state.get(), 3);
    assert!(r.d.update_lot(&r.dynlot));
    assert_eq!(r.lot.state.get(), 4);
}

/// Behaviour: a lot already abandoned (state 4) that fails again is not set again and the visit reports no change. Why: the original compares the new state with the current one and only then sets it.
#[test]
fn update_lot_abandoned_lot_is_not_set_again() {
    let r = rig();
    r.lot.state.set(4);
    r.power.powered.set(false);
    r.zot(4);
    r.set_counter(PROP_NO_POWER_DAYS, 5);
    assert!(!r.d.update_lot(&r.dynlot));
    assert!(r.lot.set_states.borrow().is_empty());
}

/// Behaviour: a lot whose building has purpose 0 never changes state, but a power loss turns condition 0 into 1. Why: the original handles purpose 0 with `TestPower` and the condition only, and does not call `SetState`.
#[test]
fn update_lot_purpose_zero_only_touches_the_condition() {
    let r = rig();
    r.bds.purpose.set(0);
    r.power.powered.set(false);
    r.zot(4);
    r.lot.condition.set(0);
    r.set_counter(PROP_NO_POWER_DAYS, 2);
    assert!(!r.d.update_lot(&r.dynlot));
    assert!(r.lot.set_states.borrow().is_empty());
    assert_eq!(r.lot.condition.get(), 1);
}
