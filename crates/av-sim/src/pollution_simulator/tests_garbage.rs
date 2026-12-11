//! Tests of the garbage bookkeeping the pollution simulator keeps for the sanitation budget and the UI: the supply, the capacity, last month's totals, the building counts, the tuned values and their defaults.
use super::*;

struct NoTuning;
impl ::av_res::exemplar_cache::PersistResourceManagerSlots for NoTuning {
    fn get_resource(&self, _k: &PersistResourceKey, _iid: u32) -> Option<framework::DynObj> {
        None
    }
    fn db_segment_keys(&self, _s: u32) -> Option<Vec<PersistResourceKey>> {
        None
    }
    fn find_db_segment_by_id(&self, _: u32) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!()
    }
    fn find_db_segment_for_key(&self, _: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!()
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!()
    }
    fn get_available_resource_list(
        &self,
        _: Option<&dyn for<'a> Fn(&'a PersistResourceKey) -> bool>,
    ) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_available_resource_list_for_type(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_new_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn get_private_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn register_db_segment_back(&self, _: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!()
    }
    fn save_resource(
        &self,
        _: &Rc<dyn PersistResourceInterface>,
        _: &PersistResourceKey,
        _: Option<&Rc<dyn PersistDBSegment>>,
    ) -> bool {
        unreachable!()
    }
    fn test_for_key(&self, _: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn unregister_db_segment(&self, _: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!()
    }
}

/// Behaviour: adding garbage raises the supply, and removing more than there is empties it without going below zero. Why: the original clamps a negative amount to minus the current supply, so the result is at least 0.
#[test]
fn garbage_supply_never_goes_below_zero() {
    let s = PollutionSimulator::new();
    s.add_to_garbage_supply(10);
    s.add_to_garbage_supply(5);
    assert_eq!(s.get_garbage_supply(), 15);
    s.add_to_garbage_supply(-3);
    assert_eq!(s.get_garbage_supply(), 12);
    s.add_to_garbage_supply(-25);
    assert_eq!(s.get_garbage_supply(), 0);
    s.add_to_garbage_supply(-1);
    assert_eq!(s.get_garbage_supply(), 0);
}

/// Behaviour: removing exactly the supply leaves zero. Why: the sum 10 + (-10) is not negative, so the clamp does not change it.
#[test]
fn garbage_supply_can_be_emptied_exactly() {
    let s = PollutionSimulator::new();
    s.add_to_garbage_supply(10);
    s.add_to_garbage_supply(-10);
    assert_eq!(s.get_garbage_supply(), 0);
}

/// Behaviour: a supply that wrapped negative on overflow is stored as 0. Why: the original adds in 32 bits and then replaces a negative sum by 0.
#[test]
fn garbage_supply_overflow_is_stored_as_zero() {
    let s = PollutionSimulator::new();
    s.add_to_garbage_supply(i32::MAX);
    s.add_to_garbage_supply(1);
    assert_eq!(s.garbage_supply(), 0);
}

/// Behaviour: reading a negative supply answers 0 and also stores 0. Why: `GetGarbageSupply` writes the clamped value back before returning it.
#[test]
fn reading_a_negative_garbage_supply_resets_it() {
    let s = PollutionSimulator::new();
    s.set_garbage_supply(-5);
    assert_eq!(s.get_garbage_supply(), 0);
    assert_eq!(s.garbage_supply(), 0);
}

/// Behaviour: the garbage capacity is whatever was set last. Why: `SetGarbageCapacity` and `GetGarbageCapacity` are a plain store and load.
#[test]
fn garbage_capacity_is_stored_as_set() {
    let s = PollutionSimulator::new();
    assert_eq!(s.get_garbage_capacity(), 0);
    s.set_garbage_capacity(48_000);
    assert_eq!(s.get_garbage_capacity(), 48_000);
    s.set_garbage_capacity(-1);
    assert_eq!(s.get_garbage_capacity(), -1);
}

/// Behaviour: putting garbage in a landfill adds to this month's landfilled total. Why: `GarbagePutInLandfill` adds the amount, widened to 64 bits, to the running counter.
#[test]
fn landfilled_garbage_accumulates_in_the_month_total() {
    let s = PollutionSimulator::new();
    s.garbage_put_in_landfill(1000);
    s.garbage_put_in_landfill(234);
    assert_eq!(s.garbage_landfilled(), 1234);
    s.garbage_put_in_landfill(i32::MAX);
    s.garbage_put_in_landfill(i32::MAX);
    assert_eq!(s.garbage_landfilled(), 1234 + 2 * i64::from(i32::MAX), "a 64-bit total does not wrap");
}

/// Behaviour: last month's totals are what the monthly step copied into the previous-month slots; the recycled amount is the stored double cut toward zero. Why: the original getters return the stored 64-bit values, and the recycled one converts its double with a truncating cast.
#[test]
fn previous_month_getters_return_the_stored_totals() {
    let s = PollutionSimulator::new();
    s.set_garbage_abducted_prev_month(11);
    s.set_garbage_produced_prev_month(2000);
    s.set_garbage_imported_prev_month(300);
    s.set_garbage_exported_prev_month(40);
    s.set_garbage_recycled_prev_month(12.9);
    s.set_garbage_incinerated_prev_month(6);
    s.set_garbage_converted_to_energy_prev_month(7);
    s.set_garbage_landfilled_prev_month(8);
    assert_eq!(s.get_garbage_abducted_prev_month(), 11);
    assert_eq!(s.get_garbage_produced_prev_month(), 2000);
    assert_eq!(s.get_garbage_imported_prev_month(), 300);
    assert_eq!(s.get_garbage_exported_prev_month(), 40);
    assert_eq!(s.get_garbage_recycled_prev_month(), 12);
    assert_eq!(s.get_garbage_incinerated_prev_month(), 6);
    assert_eq!(s.get_garbage_converted_to_energy_prev_month(), 7);
    assert_eq!(s.get_garbage_landfilled_prev_month(), 8);
}

/// Behaviour: a new city has no garbage history, no buildings and no uncollected garbage. Why: the constructor zeroes every counter and list.
#[test]
fn a_new_simulator_is_empty() {
    let s = PollutionSimulator::new();
    assert_eq!(s.get_incinerator_count(), 0);
    assert_eq!(s.get_waste_to_energy_building_count(), 0);
    assert_eq!(s.get_recycling_center_count(), 0);
    assert_eq!(s.get_water_treatment_plant_count(), 0);
    assert_eq!(s.get_garbage_supply(), 0);
    assert_eq!(s.get_garbage_capacity(), 0);
    assert_eq!(s.get_total_garbage_uncollected(), 0);
    assert!(!s.is_garbage_uncollected());
    assert_eq!(s.get_monthly_incinerator_capacity(), 0);
    assert_eq!(s.get_monthly_waste_to_energy_capacity(), 0);
    assert_eq!(s.get_recycling_center_effect().0, 0.0);
    let mut out = Vec::new();
    s.get_garbage_buildings(&mut out);
    assert!(out.is_empty());
}

/// Behaviour: garbage counts as uncollected when the flag byte is non-zero, and the total is returned as stored. Why: the getters read the flag set by `EndOfCycle` and the stored total.
#[test]
fn uncollected_garbage_is_reported() {
    let s = PollutionSimulator::new();
    s.set_garbage_uncollected(1);
    s.set_total_garbage_uncollected(4321);
    assert!(s.is_garbage_uncollected());
    assert_eq!(s.get_total_garbage_uncollected(), 4321);
}

/// Behaviour: removing a building that is not in the list finds nothing. Why: the original walks the list for the pointer and answers 0 when it reaches the end.
#[test]
fn removing_an_unknown_occupant_from_an_empty_list_fails() {
    let mut list: Vec<Option<Rc<dyn OccupantInterface>>> = Vec::new();
    assert!(!PollutionSimulator::add_or_remove_occupant(&mut list, None, false));
    assert!(list.is_empty());
}

/// Behaviour: the process-wide setup sets the update period to 30 and creates the six curves; shutting down drops them. Why: `StaticInit` writes 30 to the update period and allocates each null curve; `StaticShutdown` frees them and clears the flag.
#[test]
fn static_init_sets_the_update_period_and_curves() {
    PollutionSimulator::static_shutdown(std::ptr::null_mut());
    assert!(PollutionSimulator::static_init(std::ptr::null_mut()));
    {
        let st = statics();
        assert!(st.static_initialized);
        assert_eq!(st.update_period, 30);
        assert!(st.prop_request_curve.is_some());
        assert!(st.wp_effect_alpha_curve.is_some());
        assert!(st.ap_effect_alpha_curve.is_some());
        assert!(st.rp_effect_alpha_curve.is_some());
        assert!(st.gp_effect_alpha_curve.is_some());
        assert!(st.garbage_transport_capacity.is_some());
    }
    PollutionSimulator::static_shutdown(std::ptr::null_mut());
    let st = statics();
    assert!(!st.static_initialized);
    assert!(st.garbage_transport_capacity.is_none());
}

/// Behaviour: running the static setup twice changes nothing the second time. Why: `StaticInit` returns at once when the initialized flag is already set.
#[test]
fn static_init_runs_only_once() {
    PollutionSimulator::static_shutdown(std::ptr::null_mut());
    assert!(PollutionSimulator::static_init(std::ptr::null_mut()));
    statics().update_period = 99;
    assert!(PollutionSimulator::static_init(std::ptr::null_mut()));
    assert_eq!(statics().update_period, 99);
    PollutionSimulator::static_shutdown(std::ptr::null_mut());
}

/// Behaviour: without a tuning exemplar the simulator keeps its built-in values: air factor 8, UI maxima 27000/27000/32000/32000, deltas 50, thresholds 16000 (radiation 1), abduction 5000, scaling 0.125, landfill tile 32767, valve 655340. Why: `ReadSimulatorTunableValues` writes these defaults first and only overrides them with properties found in the exemplar.
#[test]
fn tunables_default_without_an_exemplar() {
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(NoTuning)))));
    PollutionSimulator::static_shutdown(std::ptr::null_mut());
    PollutionSimulator::static_init(std::ptr::null_mut());
    let s = PollutionSimulator::new();
    assert_eq!(s.read_simulator_tunable_values(), 0);
    ctx().set_rm(None);
    {
        let st = statics();
        assert_eq!(st.traffic_air_factor, 8.0);
        assert_eq!(st.max_garbage_pollute_for_ui, 27000);
        assert_eq!(st.max_air_pollute_for_ui, 27000);
        assert_eq!(st.max_water_pollute_for_ui, 32000);
        assert_eq!(st.max_radiation_pollute_for_ui, 32000);
        assert_eq!(st.max_air_pollution_delta, 50);
        assert_eq!(st.max_water_pollution_delta, 50);
        assert_eq!(st.air_polluted_threshold, 16000);
        assert_eq!(st.water_polluted_threshold, 16000);
        assert_eq!(st.garbage_polluted_threshold, 16000);
        assert_eq!(st.radiation_polluted_threshold, 1);
        assert_eq!(st.garbage_abduction_amount, 5000);
        assert_eq!(st.garbage_scaling_factor, 0.125);
        assert_eq!(st.landfill_tile_capacity, 32767);
        assert_eq!(st.max_garbage_on_valve, 655_340);
    }
    assert_eq!(s.get_max_air_pollution_level_for_ui(), 27000);
    assert_eq!(s.get_max_water_pollution_level_for_ui(), 32000);
    assert_eq!(s.get_max_garbage_pollution_level_for_ui(), 27000);
    assert_eq!(s.get_max_radiation_pollution_level_for_ui(), 32000);
    assert_eq!(s.get_landfill_tile_capacity(), 32767);
    assert_eq!(s.get_garbage_scaling_factor(), 0.125);
    PollutionSimulator::static_shutdown(std::ptr::null_mut());
}

/// Behaviour: the UI maxima and the landfill tile capacity come from the tuned values, not from constants. Why: the getters return the class statics that the exemplar overrides.
#[test]
fn ui_maxima_follow_the_tuned_values() {
    let s = PollutionSimulator::new();
    {
        let mut st = statics();
        st.max_air_pollute_for_ui = 1;
        st.max_water_pollute_for_ui = 2;
        st.max_garbage_pollute_for_ui = 3;
        st.max_radiation_pollute_for_ui = 4;
        st.landfill_tile_capacity = 5;
    }
    assert_eq!(s.get_max_air_pollution_level_for_ui(), 1);
    assert_eq!(s.get_max_water_pollution_level_for_ui(), 2);
    assert_eq!(s.get_max_garbage_pollution_level_for_ui(), 3);
    assert_eq!(s.get_max_radiation_pollution_level_for_ui(), 4);
    assert_eq!(s.get_landfill_tile_capacity(), 5);
}

/// Behaviour: the sanitation department may be funded up to 120%. Why: the original sets the department's maximum funding to the float 1.2 (`0x3f99999a`).
#[test]
fn maximum_sanitation_funding_is_one_hundred_twenty_percent() {
    assert_eq!(MAX_SANITATION_FUNDING_PERCENTAGE.0.to_bits(), 0x3f99_999a);
    assert!((MAX_SANITATION_FUNDING_PERCENTAGE.0 - 1.2).abs() < 1e-6);
}
