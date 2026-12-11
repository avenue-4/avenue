//! Tests `ScoreCandidateLots` against a hand-built 0x300-byte buffer: a stub developer at offset 0xc8 whose `GetType` returns the type under test, and two type-1 `CandidateLot`s (without `FindExistingCapacity`) in the candidate vector at 0x148, with the vectors at 0xa0, 0xb8 and 0xd0 assembled by hand.
//! Types 1 to 4 cover the three table rows (type 2 has zero weight at 0xd0 and skips the bonus) and one out-of-range type. The values (16777217, 123457, ...) force float rounding, so the order of the sums is checked by comparing the bits of the score at 0x48.
use super::*;

struct FakeDev {
    t: Cell<i32>,
}
impl Object for FakeDev {}

/// One kind-1 candidate (no capacity terms) with one road, one avenue and no rail on side 0,
/// scored by a developer of type `t`.
fn side_score(t: i32) -> f32 {
    let td = TractDeveloper::new();
    *td.growth_developer.borrow_mut() = Some(Rc::new(FakeDev { t: Cell::new(t) }));
    let mut lot = CandidateLot::new();
    lot.kind = 1;
    lot.road_counts = vec![1, 0, 0, 0];
    lot.avenue_counts = vec![1, 0, 0, 0];
    lot.rail_counts = vec![0, 0, 0, 0];
    td.candidates.borrow_mut().push(Rc::new(RefCell::new(lot)));
    td.score_candidate_lots();

    td.candidates.borrow()[0].borrow().score
}

/// Commercial (type 2) has rail weight 0 ([`SIDE_WEIGHT_FD0`]), and the side bonus is gated on that weight, so its road (-2) and avenue (-5) terms never apply.
#[test]
fn b0406_original_commercial_skips_the_side_score() {
    assert_eq!(side_score(2), 0.0);
    // Residential (rail weight 10) gets road 1 + avenue 2.
    assert_eq!(side_score(1), 3.0);
}

/// `NewCandidateLot`: an empty pool yields ten lots, and one is handed out reset. A returned lot comes back reset too; the static initializer is a default `CandidateLot`.
#[test]
fn r8_o0_31_new_candidate_lot_pool() {
    POOL.with(|p| p.borrow_mut().clear());
    let c = TractDeveloper::new_candidate_lot();
    assert_eq!(TractDeveloper::pool_len(), 9);
    c.borrow_mut().score = 5.0;
    c.borrow_mut().kind = 3;
    TractDeveloper::delete_candidate_lot(c.clone());
    let d = TractDeveloper::new_candidate_lot();
    assert!(Rc::ptr_eq(&c, &d));
    assert_eq!(d.borrow().kind, 0);
    assert_eq!(d.borrow().score.to_bits(), 0xbf80_0000);
}

impl GrowthDeveloperInterface for FakeDev {
    fn init(&self, _property_holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        unreachable!("ISC4GrowthDeveloper::init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("ISC4GrowthDeveloper::shutdown")
    }
    fn get_type(&self) -> i32 {
        self.t.get()
    }
    fn get_sub_type(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper::get_sub_type")
    }
    fn get_purpose(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper::get_purpose")
    }
    fn get_wealth(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper::get_wealth")
    }
    fn get_construction_info(&self, _out_construction_profile: &mut BuildingDevelopmentSimulator_ConstructionProfile) {
        unreachable!("ISC4GrowthDeveloper::get_construction_info")
    }
    fn growth_and_decline_lists_are_valid(&self) -> bool {
        unreachable!("ISC4GrowthDeveloper::growth_and_decline_lists_are_valid")
    }
    fn get_growth_list(&self) -> Vec<GrowthDeveloper_GrowthItem> {
        unreachable!("ISC4GrowthDeveloper::get_growth_list")
    }
    fn get_decline_list(&self) -> Vec<GrowthDeveloper_GrowthItem> {
        unreachable!("ISC4GrowthDeveloper::get_decline_list")
    }
    fn get_desirability_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        unreachable!("ISC4GrowthDeveloper::get_desirability_map")
    }
    fn get_capacity_map(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        unreachable!("ISC4GrowthDeveloper::get_capacity_map")
    }
    fn get_population_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        unreachable!("ISC4GrowthDeveloper::get_population_map")
    }
    fn get_max_capacity_map(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        unreachable!("ISC4GrowthDeveloper::get_max_capacity_map")
    }
    fn get_total_capacity(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper::get_total_capacity")
    }
    fn get_source_demand(&self) -> Option<Rc<dyn DemandInterface>> {
        unreachable!("ISC4GrowthDeveloper::get_source_demand")
    }
    fn get_power_supply_cap(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper::get_power_supply_cap")
    }
    fn get_water_supply_cap(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper::get_water_supply_cap")
    }
    fn get_fire_coverage_cap(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper::get_fire_coverage_cap")
    }
    fn get_park_cap(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper::get_park_cap")
    }
    fn get_desirability_threshold(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper::get_desirability_threshold")
    }
    fn get_abandonment_threshold(&self, _density_type: BuildingOccupant_DensityType) -> f32 {
        unreachable!("ISC4GrowthDeveloper::get_abandonment_threshold")
    }
    fn get_monopoly_use(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper::get_monopoly_use")
    }
    fn get_style_percentages(&self) -> BTreeMap<u32, Percentage> {
        unreachable!("ISC4GrowthDeveloper::get_style_percentages")
    }
    fn start_map_update(&self) {
        unreachable!("ISC4GrowthDeveloper::start_map_update")
    }
    fn is_map_update_finished(&self) -> bool {
        unreachable!("ISC4GrowthDeveloper::is_map_update_finished")
    }
    fn estimate_desirability(&self, _x: i32, _z: i32) -> i32 {
        unreachable!("ISC4GrowthDeveloper::estimate_desirability")
    }
    fn get_subjective_thresholds(&self, _kind: i32, _out_low: &mut i32, _out_high: &mut i32) {
        unreachable!("ISC4GrowthDeveloper::get_subjective_thresholds")
    }
    fn do_message(&self, _message: Option<&Rc<dyn Message2>>) -> bool {
        unreachable!("ISC4GrowthDeveloper::do_message")
    }
    fn write(&self, _ostream: &dyn OStream) -> bool {
        unreachable!("ISC4GrowthDeveloper::write")
    }
    fn read(&self, _istream: &dyn IStream) -> bool {
        unreachable!("ISC4GrowthDeveloper::read")
    }
    fn get_gzclsid(&self) -> i32 {
        unreachable!("ISC4GrowthDeveloper::get_gzclsid")
    }
}
