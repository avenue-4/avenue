//! Tests for the demand simulator's bookkeeping and arithmetic: the demand table, the agent effect map, the census reset, the population summary, the neutral tax rate and the residential and business census extrapolations.
use super::*;
use ::av_lib::demand::Demand;
use ::av_networks::fakes::{FakeRegionalCityInterface, Val};

/// A demand with this id, held both as the concrete type (to read its accumulators) and as the interface.
fn make_demand(id: u32) -> (Rc<Demand>, Rc<dyn DemandInterface>) {
    let d = Demand::gzcom_create();
    DemandInterface::set_id(&*d, id);
    let i: Rc<dyn DemandInterface> = d.clone();
    (d, i)
}

fn sim_with(ids: &[u32]) -> (Rc<DemandSimulator>, Vec<Rc<Demand>>) {
    let t = DemandSimulator::new();
    let mut v = Vec::new();
    for &id in ids {
        let (c, i) = make_demand(id);
        t.add_demand_to_simulator(Some(i));
        v.push(c);
    }
    (t, v)
}

fn clear_effect_maps() {
    with_agent_effect_map(BTreeMap::clear);
    with_connection_effect_map(BTreeMap::clear);
    with_ordinance_effect_map(BTreeMap::clear);
}

fn effect(demand: u32, supply_effect: f32, demand_effect: f32) -> AgentEffect {
    AgentEffect { demand, supply_effect, demand_effect }
}

/// A regional city whose population per type comes from `pops`, with a workforce percentage of 1.0, logging every growth extrapolation.
type Growth = Rc<RefCell<Vec<(u32, f32)>>>;

fn fake_city(pops: &[(u32, i32)]) -> (Rc<FakeRegionalCityInterface>, Growth) {
    let city = FakeRegionalCityInterface::new("city");
    let table: BTreeMap<u32, i32> = pops.iter().copied().collect();
    city.on("GetPopulation_2", move |c| {
        let k = u32::try_from(c.int(0)).unwrap();
        c.ret = Val::from(table.get(&k).copied().unwrap_or(0));
    });
    city.ret("GetWorkforcePercentage", 1i32);
    let growth: Growth = Rc::default();
    let g = growth.clone();
    city.on("ExtrapolateGrowth", move |c| {
        g.borrow_mut().push((u32::try_from(c.int(0)).unwrap(), f32::from_bits(u32::try_from(c.int(1)).unwrap())));
    });
    (city, growth)
}

/// Behaviour: a new simulator starts with the original constructor's numbers. Why: the constructor sets the idle state to 3, the history length to 90 days and the trip factors to 1, 2, 20, 0.1 and 20, and leaves the flags and tables empty.
#[test]
fn new_simulator_has_constructor_defaults() {
    let t = DemandSimulator::new();
    assert_eq!(t.idle_state(), 3);
    assert_eq!(t.history_days(), 90);
    assert_eq!(t.airport_trip_factor(), 1.0);
    assert_eq!(t.seaport_trip_factor(), 2.0);
    assert_eq!(t.traffic_arrived_factor(), 20.0);
    assert_eq!(t.airport_trip_traffic_factor(), 0.1);
    assert_eq!(t.seaport_trip_utilization_factor(), 20.0);
    assert_eq!(t.initialized(), 0);
    assert_eq!(t.loaded_from_save(), 0);
    assert!(t.demands.borrow().is_empty());
    assert!(t.st.borrow().census.is_empty());
    assert_eq!(t.economy_modifiers(), [0.0; 4]);
}

/// Behaviour: the simulator reports its simulator type and its class id. Why: the type 664175063 is what the simulator registry knows it by, and 697352178 is the id its saved record is filed under.
#[test]
fn simulator_type_and_class_id() {
    let t = DemandSimulator::new();
    assert_eq!(DemandSimulatorInterface::get_simulator_type(&*t), 664_175_063);
    assert_eq!(Serializable::get_gzclsid(&*t), 697_352_178);
    assert_eq!(CLSID_DEMAND_SIMULATOR, 697_352_178);
}

/// Behaviour: the census reset writes zero under each of the 24 census keys. Why: the original resets exactly the residential, commercial and industrial census slots, whatever they held.
#[test]
fn zero_census_info_sets_every_census_key_to_zero() {
    let mut m = BTreeMap::new();
    m.insert(0x1011, 55.5);
    DemandSimulator::zero_census_info(&mut m);
    assert_eq!(m.len(), 24);
    assert!(m.values().all(|v| *v == 0.0));
    assert!(CENSUS_KEYS.iter().all(|k| m.contains_key(k)));
}

/// Behaviour: the census reset leaves keys that are not census slots alone. Why: only the listed keys are assigned; other entries of the map keep their values.
#[test]
fn zero_census_info_keeps_other_keys() {
    let mut m = BTreeMap::new();
    m.insert(0x9999, 3.0);
    DemandSimulator::zero_census_info(&mut m);
    assert_eq!(m.get(&0x9999), Some(&3.0));
    assert_eq!(m.len(), 25);
}

/// Behaviour: the census keys are 24 different ids. Why: the reset writes 24 distinct slots; a repeated key would leave fewer than 24 entries.
#[test]
fn census_keys_are_distinct() {
    let set: std::collections::BTreeSet<u32> = CENSUS_KEYS.into_iter().collect();
    assert_eq!(set.len(), 24);
}

/// Behaviour: adding a demand stores it under its own id and answers true. Why: `AddDemandToSimulator` reads the id from the demand and files it in the demand map.
#[test]
fn add_demand_files_it_under_its_id() {
    let t = DemandSimulator::new();
    let (_, d) = make_demand(0x1001);
    assert!(t.add_demand_to_simulator(Some(d)));
    assert!(t.demands.borrow().contains_key(&0x1001));
    assert_eq!(t.demands.borrow().len(), 1);
}

/// Behaviour: adding nothing does nothing and still answers true. Why: the original returns 1 at once when the pointer is null.
#[test]
fn add_null_demand_is_a_no_op() {
    let t = DemandSimulator::new();
    assert!(t.add_demand_to_simulator(None));
    assert!(t.demands.borrow().is_empty());
}

/// Behaviour: adding a second demand with the same id replaces the first. Why: an existing entry is shut down and released and the map slot takes the new pointer; there is one demand per id.
#[test]
fn add_demand_with_a_known_id_replaces_it() {
    let (t, old) = sim_with(&[0x3001]);
    old[0].set_supply_value(5.0);
    let (_, i) = make_demand(0x3001);
    assert!(t.add_demand_to_simulator(Some(i)));
    assert_eq!(t.demands.borrow().len(), 1);
    assert_eq!(t.demand_at(0x3001).query_supply_value(), 0.0, "the stored demand is the new one");
}

/// Behaviour: `GetDemand` finds the demand at kind id plus region id. Why: the original adds its two arguments and looks the sum up in the demand map.
#[test]
fn get_demand_adds_kind_and_region() {
    let (t, _) = sim_with(&[0x1001, 0x11001]);
    t.set_initialized(1);
    let d = DemandSimulatorInterface::get_demand(&*t, 0x1000, 1).expect("0x1001");
    assert_eq!(d.get_id(), 0x1001);
    let d = DemandSimulatorInterface::get_demand(&*t, 0x1001, 0x10000).expect("0x11001");
    assert_eq!(d.get_id(), 0x11001);
}

/// Behaviour: `GetDemand` answers nothing for an id with no demand, and for an empty simulator. Why: the original returns 0 when the lookup finds no node.
#[test]
fn get_demand_unknown_id_is_none() {
    let t = DemandSimulator::new();
    t.set_initialized(1);
    assert!(DemandSimulatorInterface::get_demand(&*t, 1, 2).is_none());
    let (t, _) = sim_with(&[0x1001]);
    t.set_initialized(1);
    assert!(DemandSimulatorInterface::get_demand(&*t, 0x1001, 1).is_none());
}

/// Behaviour: the population summary lists the supply of region-use-1 demands and the demand of region-use-2 demands, cut toward zero. Why: the original stores the converted supply for use 1 and the converted demand for use 2, and ignores demands of any other use.
#[test]
fn population_summary_picks_supply_or_demand_by_region_use() {
    let (t, ds) = sim_with(&[0x1001, 0x3001, 0x4001, 0x5001]);
    ds[0].region_use.set(1);
    ds[0].set_supply_value(123.9);
    ds[0].set_demand_value(7.0);
    ds[1].region_use.set(2);
    ds[1].set_supply_value(9.0);
    ds[1].set_demand_value(-45.7);
    ds[2].region_use.set(0);
    ds[2].set_supply_value(100.0);
    ds[3].region_use.set(3);
    ds[3].set_supply_value(100.0);
    let mut out = BTreeMap::new();
    DemandSimulatorInterface::get_local_population_summary(&*t, &mut out);
    assert_eq!(out.get(&0x1001), Some(&123));
    assert_eq!(out.get(&0x3001), Some(&-45));
    assert_eq!(out.len(), 2);
}

/// Behaviour: the population summary empties the output map first. Why: the original clears the map before it adds the entries.
#[test]
fn population_summary_clears_the_output_first() {
    let t = DemandSimulator::new();
    let mut out = BTreeMap::new();
    out.insert(0xdead, 5);
    DemandSimulatorInterface::get_local_population_summary(&*t, &mut out);
    assert!(out.is_empty());
}

/// Behaviour: the jobs by census of a demand 0x1011, 0x1021 or 0x1031 is 0 without any lookup. Why: the original only computes the rates for ids outside these three, and answers 0 for them even when no demand exists.
#[test]
fn jobs_by_census_is_zero_for_the_three_residential_slots() {
    let t = DemandSimulator::new();
    for id in [0x1011, 0x1021, 0x1031] {
        assert_eq!(DemandSimulatorInterface::get_jobs_by_sensus(&*t, id), 0);
    }
}

fn identity_curve() -> ResponseCurve {
    let mut c = ResponseCurve::new();
    for (x, y) in [(0.0f32, 0.0f32), (1000.0, 1000.0)] {
        c.data.push(ResponseCurve_ResponseCurveData { x, y, ..Default::default() });
    }
    c.count = 2;
    c
}

/// Behaviour: the neutral tax rate is the tax curve applied to the sum of the supplies of demands 0x1001, 0x3001 and 0x4001. Why: the original adds the three supply values and passes the sum to the response curve it keeps for that purpose.
#[test]
fn neutral_tax_rate_is_the_curve_of_the_three_supplies() {
    let (t, ds) = sim_with(&[0x1001, 0x3001, 0x4001, 0x2001]);
    ds[0].set_supply_value(100.0);
    ds[1].set_supply_value(200.0);
    ds[2].set_supply_value(50.0);
    ds[3].set_supply_value(9999.0);
    t.st.borrow_mut().curve_138 = Some(Box::new(identity_curve()));
    assert_eq!(DemandSimulatorInterface::get_neutral_tax_rate(&*t), 350.0);
}

/// Behaviour: the neutral tax rate with all three supplies at zero is the curve's value at zero. Why: the sum is zero and the curve answers its first point.
#[test]
fn neutral_tax_rate_at_zero_supply() {
    let (t, _) = sim_with(&[0x1001, 0x3001, 0x4001]);
    t.st.borrow_mut().curve_138 = Some(Box::new(identity_curve()));
    assert_eq!(DemandSimulatorInterface::get_neutral_tax_rate(&*t), 0.0);
}

/// Behaviour: the three supplies are summed as (commercial + residential) + industrial in f32: residential 1e8, commercial -1e8 and industrial 1 give 1, and the identity curve answers 1.
/// Why: the original adds the 0x3001 supply to the 0x1001 supply first, then the 0x4001 supply (two addss); any other grouping loses the 1 against 1e8 and gives 0.
#[test]
fn neutral_tax_rate_sums_commercial_and_residential_first() {
    let (t, ds) = sim_with(&[0x1001, 0x3001, 0x4001]);
    ds[0].set_supply_value(1.0e8);
    ds[1].set_supply_value(-1.0e8);
    ds[2].set_supply_value(1.0);
    t.st.borrow_mut().curve_138 = Some(Box::new(identity_curve()));
    assert_eq!(DemandSimulatorInterface::get_neutral_tax_rate(&*t).to_bits(), 1.0f32.to_bits());
}

/// Behaviour: a building type with no agent effects changes no demand. Why: `AddAgentEffect` finds nothing in the effect map for the type and returns.
#[test]
fn agent_effect_of_unknown_building_does_nothing() {
    clear_effect_maps();
    let (t, ds) = sim_with(&[0x1001]);
    t.add_agent_effect(0x55, true, Percentage(1.0));
    assert_eq!(ds[0].query_new_supply(), 0.0);
    assert_eq!(ds[0].query_new_demand(), 0.0);
}

/// Behaviour: occupying a building adds its supply and demand effect, scaled by the percentage, to the demand's accumulators. Why: `AddAgentEffect` multiplies each non-zero effect by the percentage and adds it to the demand.
#[test]
fn agent_effect_adds_scaled_supply_and_demand() {
    clear_effect_maps();
    let (t, ds) = sim_with(&[0x1001]);
    with_agent_effect_map(|m| m.insert(0x77, vec![effect(0x1001, 10.0, 4.0)]));
    t.add_agent_effect(0x77, true, Percentage(0.5));
    assert_eq!(ds[0].query_new_supply(), 5.0);
    assert_eq!(ds[0].query_new_demand(), 2.0);
    clear_effect_maps();
}

/// Behaviour: removing a building takes the same amount back out. Why: with the add flag clear the original negates both products before adding them.
#[test]
fn agent_effect_remove_is_the_opposite() {
    clear_effect_maps();
    let (t, ds) = sim_with(&[0x1001]);
    with_agent_effect_map(|m| m.insert(0x77, vec![effect(0x1001, 10.0, 4.0)]));
    t.add_agent_effect(0x77, true, Percentage(1.0));
    t.add_agent_effect(0x77, false, Percentage(1.0));
    assert_eq!(ds[0].query_new_supply(), 0.0);
    assert_eq!(ds[0].query_new_demand(), 0.0);
    clear_effect_maps();
}

/// Behaviour: an effect with a zero supply part touches only the demand part and the other way round. Why: each of the two parts is applied only when it is not zero.
#[test]
fn agent_effect_skips_zero_parts() {
    clear_effect_maps();
    let (t, ds) = sim_with(&[0x1001, 0x3001]);
    with_agent_effect_map(|m| m.insert(1, vec![effect(0x1001, 0.0, 6.0), effect(0x3001, 8.0, 0.0)]));
    t.add_agent_effect(1, true, Percentage(1.0));
    assert_eq!((ds[0].query_new_supply(), ds[0].query_new_demand()), (0.0, 6.0));
    assert_eq!((ds[1].query_new_supply(), ds[1].query_new_demand()), (8.0, 0.0));
    clear_effect_maps();
}

/// Behaviour: several effects of one building all apply, each to its own demand. Why: the original walks the whole list of effects of the building type.
#[test]
fn agent_effect_applies_every_entry() {
    clear_effect_maps();
    let (t, ds) = sim_with(&[0x1001, 0x3001, 0x4001]);
    with_agent_effect_map(|m| {
        m.insert(9, vec![effect(0x1001, 1.0, 0.0), effect(0x3001, 2.0, 0.0), effect(0x4001, 3.0, 0.0)])
    });
    t.add_agent_effect(9, true, Percentage(1.0));
    let got: Vec<f32> = ds.iter().map(|d| d.query_new_supply()).collect();
    assert_eq!(got, vec![1.0, 2.0, 3.0]);
    clear_effect_maps();
}

/// Behaviour: changing a building's occupancy percentage removes the old effect and adds the new one. Why: `UpdateOccupantEffects` applies the old percentage as a removal and the new one as an addition.
#[test]
fn occupant_effects_swap_old_for_new_percentage() {
    clear_effect_maps();
    let (t, ds) = sim_with(&[0x1001]);
    with_agent_effect_map(|m| m.insert(0x77, vec![effect(0x1001, 10.0, 4.0)]));
    t.add_agent_effect(0x77, true, Percentage(0.25));
    DemandSimulatorInterface::update_occupant_effects(&*t, 0x77, &Percentage(0.25), &Percentage(0.75));
    assert_eq!(ds[0].query_new_supply(), 7.5);
    assert_eq!(ds[0].query_new_demand(), 3.0);
    clear_effect_maps();
}

/// Behaviour: an unchanged percentage changes nothing. Why: `UpdateOccupantEffects` returns at once when the two percentages are equal.
#[test]
fn occupant_effects_with_equal_percentages_do_nothing() {
    clear_effect_maps();
    let (t, ds) = sim_with(&[0x1001]);
    with_agent_effect_map(|m| m.insert(0x77, vec![effect(0x1001, 10.0, 4.0)]));
    DemandSimulatorInterface::update_occupant_effects(&*t, 0x77, &Percentage(0.5), &Percentage(0.5));
    assert_eq!(ds[0].query_new_supply(), 0.0);
    assert_eq!(ds[0].query_new_demand(), 0.0);
    clear_effect_maps();
}

/// Behaviour: a percentage that is NaN counts as changed. Why: equality fails for NaN, so the original does not take the early return.
#[test]
fn occupant_effects_with_nan_percentage_still_apply() {
    clear_effect_maps();
    let (t, ds) = sim_with(&[0x1001]);
    with_agent_effect_map(|m| m.insert(0x77, vec![effect(0x1001, 10.0, 0.0)]));
    DemandSimulatorInterface::update_occupant_effects(&*t, 0x77, &Percentage(f32::NAN), &Percentage(f32::NAN));
    assert!(ds[0].query_new_supply().is_nan());
    clear_effect_maps();
}

/// Behaviour: shutting down the static part clears the three effect maps and the initialized flag. Why: `StaticShutdown`, when initialized, resets the flag and empties the agent, connection and ordinance effect maps.
#[test]
fn static_shutdown_clears_the_effect_maps() {
    clear_effect_maps();
    STATIC_INITIALIZED.with(|c| c.set(true));
    with_agent_effect_map(|m| m.insert(1, vec![effect(1, 1.0, 1.0)]));
    with_connection_effect_map(|m| m.insert(2, vec![effect(2, 1.0, 1.0)]));
    assert!(DemandSimulator::static_shutdown());
    assert!(!DemandSimulator::static_initialized());
    assert!(with_agent_effect_map(|m| m.is_empty()));
    assert!(with_connection_effect_map(|m| m.is_empty()));
}

/// Behaviour: shutting down the static part when it never started leaves the maps alone. Why: the original returns true at once when the initialized flag is clear.
#[test]
fn static_shutdown_without_init_keeps_the_maps() {
    clear_effect_maps();
    STATIC_INITIALIZED.with(|c| c.set(false));
    with_agent_effect_map(|m| m.insert(1, vec![effect(1, 1.0, 1.0)]));
    assert!(DemandSimulator::static_shutdown());
    assert!(with_agent_effect_map(|m| m.contains_key(&1)));
    clear_effect_maps();
}

/// Behaviour: residential extrapolation splits the growth among the four wealth groups in proportion to their populations; ratio 43 / 13, workforce 3 and amount 0.3 over groups of 11, 13, 17 and 19 give 0.5457693, 0.6449999, 0.84346145 and 0.94269234.
/// Why: the original computes x = ((ratio * workforce) * amount) and each share as (group * x) / total, all in f32 (mulss, mulss, then mulss and divss per group); these inputs give other values under any other grouping. The same share goes to the demand supply and to the city's growth.
#[test]
fn residential_extrapolation_splits_by_population() {
    let (t, ds) = sim_with(&[0x12111, 0x12112, 0x12113, 0x12114]);
    let (city, growth) =
        fake_city(&[(0x1010, 13), (0x1011, 43), (0x2111, 11), (0x2112, 13), (0x2113, 17), (0x2114, 19)]);
    city.ret("GetWorkforcePercentage", 3i32);
    let c: Rc<dyn RegionalCityInterface> = city;
    t.extrapolate_residential_census(&*c, 0x1010, 0.3);
    let expected = [0.545_769_3f32, 0.644_999_9, 0.843_461_45, 0.942_692_34];
    let bits = |v: &[f32]| v.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
    let supplies: Vec<f32> = ds.iter().map(|d| d.query_new_supply()).collect();
    assert_eq!(bits(&supplies), bits(&expected));
    let g = growth.borrow();
    assert_eq!(g.iter().map(|e| e.0).collect::<Vec<_>>(), vec![0x2111, 0x2112, 0x2113, 0x2114]);
    assert_eq!(bits(&g.iter().map(|e| e.1).collect::<Vec<_>>()), bits(&expected));
}

/// Behaviour: with no population in any group the whole amount goes to the first group. Why: a zero sum is bumped to 1 together with the first group's population, so the first share is the full amount.
#[test]
fn residential_extrapolation_with_empty_groups_feeds_the_first() {
    let (t, ds) = sim_with(&[0x12111, 0x12112, 0x12113, 0x12114]);
    let (city, growth) = fake_city(&[(0x1010, 100), (0x1011, 100)]);
    let c: Rc<dyn RegionalCityInterface> = city;
    t.extrapolate_residential_census(&*c, 0x1010, 8.0);
    let supplies: Vec<f32> = ds.iter().map(|d| d.query_new_supply()).collect();
    assert_eq!(supplies, vec![8.0, 0.0, 0.0, 0.0]);
    assert_eq!(growth.borrow()[0], (0x2111, 8.0));
}

/// Behaviour: a city with no population of the type uses the ratio 0.8; with workforce 3 and amount 0.9 the first group gets 2.16.
/// Why: the original substitutes 0.8 when the first population is not positive and computes (0.8 * 3) * 0.9 in f32 (2.16; 0.8 * (3 * 0.9) and (0.8 * 0.9) * 3 give 2.1599998); with no group population the whole amount goes to the first group.
#[test]
fn residential_extrapolation_defaults_the_ratio_to_point_eight() {
    let (t, ds) = sim_with(&[0x12111, 0x12112, 0x12113, 0x12114]);
    let (city, _) = fake_city(&[(0x1010, 0), (0x1011, 500)]);
    city.ret("GetWorkforcePercentage", 3i32);
    let c: Rc<dyn RegionalCityInterface> = city;
    t.extrapolate_residential_census(&*c, 0x1010, 0.9);
    assert_eq!(ds[0].query_new_supply().to_bits(), 2.16f32.to_bits());
}

/// Behaviour: the same split applies to the second and third residential densities, at their own ids. Why: the original accepts 0x1010, 0x1020 and 0x1030 and offsets every other id from the given one.
#[test]
fn residential_extrapolation_accepts_the_three_densities() {
    for base in [0x1020u32, 0x1030] {
        let first = base + 0x11101;
        let ids = [first, first + 1, first + 2, first + 3];
        let (t, ds) = sim_with(&ids);
        let (city, growth) = fake_city(&[(base, 10), (base + 1, 10), (base + 0x1101, 1)]);
        let c: Rc<dyn RegionalCityInterface> = city;
        t.extrapolate_residential_census(&*c, base, 4.0);
        assert_eq!(ds[0].query_new_supply(), 4.0);
        assert_eq!(growth.borrow().len(), 4);
        assert_eq!(growth.borrow()[0].0, base + 0x1101);
    }
}

/// Behaviour: any other demand id is ignored by the residential extrapolation. Why: the original tests the id against the three densities and does nothing for any other id.
#[test]
fn residential_extrapolation_ignores_other_ids() {
    let t = DemandSimulator::new();
    let (city, growth) = fake_city(&[(0x1011, 10)]);
    let c: Rc<dyn RegionalCityInterface> = city;
    for id in [0, 0x1011, 0x1040, 0x3110] {
        t.extrapolate_residential_census(&*c, id, 10.0);
    }
    assert!(growth.borrow().is_empty());
}

/// A resource manager that serves one exemplar, at the key `key`.
struct JobsOnly {
    key: PersistResourceKey,
    exemplar: Rc<dyn ResExemplarInterface>,
}

impl ::av_res::exemplar_cache::PersistResourceManagerSlots for JobsOnly {
    fn get_resource(&self, k: &PersistResourceKey, _iid: u32) -> Option<framework::DynObj> {
        (*k == self.key).then(|| framework::answer!(dyn ResExemplarInterface, self.exemplar.clone()))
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

/// Removes the installed resource manager when dropped.
struct RmGuard;

impl Drop for RmGuard {
    fn drop(&mut self) {
        ctx().set_rm(None);
    }
}

/// Serves an exemplar at `key` whose `property` is the `u32` array `values`.
fn install_exemplar(key: PersistResourceKey, property: u32, values: &[u32]) -> RmGuard {
    let exemplar: Rc<dyn ResExemplarInterface> = ::av_lib::sc_res_exemplar::ResExemplar::new();
    let holder = exemplar.as_isc_property_holder().expect("the exemplar is a property holder");
    ::av_lib::property::PropertyHelp::set_property_value_uint32_array(&*holder, property, values);
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(JobsOnly { key, exemplar })))));
    RmGuard
}

/// Serves a jobs exemplar for `instance` whose jobs-per-demand list is `pairs` (demand id, jobs x 100).
fn install_jobs(instance: u32, pairs: &[u32]) -> RmGuard {
    let key = PersistResourceKey { type_id: JOBS_KEY_TYPE, group_id: JOBS_KEY_GROUP, instance_id: instance };
    install_exemplar(key, PROP_JOBS_PER_DEMAND, pairs)
}

/// Behaviour: business extrapolation of commercial service ($) with ratio 43 / 13 and amount 0.3 adds x to the supply of 0x13111 and to the growth of 0x3111, then adds the jobs it creates (25%, 10% and 3% of x) to the demand of 0x12010, 0x12020 and 0x12030 and to their growth.
/// Why: the original computes x = (q / p) * amount in f32, posts x, then reads the jobs-per-unit list of the business type (each value / 100) and posts jobs1 * x, jobs2 * x and x * jobs3, in that order.
#[test]
fn business_extrapolation_posts_supply_and_the_jobs_it_creates() {
    let _rm = install_jobs(0x3111, &[0x2010, 25, 0x2020, 10, 0x2030, 3]);
    let (t, ds) = sim_with(&[0x13111, 0x12010, 0x12020, 0x12030]);
    let (city, growth) = fake_city(&[(0x3110, 13), (0x3111, 43)]);
    let c: Rc<dyn RegionalCityInterface> = city;
    t.extrapolate_business_census(&*c, 0x3110, 0.3);
    let x = (43.0f32 / 13.0) * 0.3;
    let jobs = [(25.0f32 / 100.0) * x, (10.0f32 / 100.0) * x, x * (3.0f32 / 100.0)];
    assert_eq!(ds[0].query_new_supply().to_bits(), x.to_bits());
    for i in 0..3 {
        assert_eq!(ds[i + 1].query_new_demand().to_bits(), jobs[i].to_bits(), "jobs {i}");
    }
    let g: Vec<(u32, u32)> = growth.borrow().iter().map(|e| (e.0, e.1.to_bits())).collect();
    assert_eq!(
        g,
        vec![
            (0x3111, x.to_bits()),
            (0x2010, jobs[0].to_bits()),
            (0x2020, jobs[1].to_bits()),
            (0x2030, jobs[2].to_bits())
        ]
    );
}

/// Behaviour: any other demand id is ignored by the business extrapolation. Why: the original only handles the nine commercial and industrial census ids.
#[test]
fn business_extrapolation_ignores_other_ids() {
    let t = DemandSimulator::new();
    let (city, growth) = fake_city(&[(0x3110, 10), (0x3111, 10)]);
    let c: Rc<dyn RegionalCityInterface> = city;
    for id in [0, 0x1010, 0x3111, 0x3140, 0x4500] {
        t.extrapolate_business_census(&*c, id, 10.0);
    }
    assert!(growth.borrow().is_empty());
}

/// A lot manager with no lots that counts the cells the census asks it about.
struct CountingLots(Cell<u32>);
impl framework::Object for CountingLots {}
impl av_testkit::api::FakeLotManager for CountingLots {
    fn get_lot(&self, _x: i32, _z: i32, _include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        self.0.set(self.0.get() + 1);
        None
    }
}

/// Behaviour: before the simulator calibrates the limit timer (coefficient 1.0), a census slice of
/// 4 ms gets a budget of 4 clock units, so with the clock moving on every read the first check (on
/// the first cell, the history step being 1024) finds the time up: no cell is counted and the scan
/// does not move.
/// Why: `DemandSimulator::DoIdle` builds its inline dynamic limit timer with a deadline of
/// `mach_absolute_time() + (float)ms * LimitTimer::sMillisecsToCyclesCoeff`, the process-wide
/// coefficient that starts at 1.0f and is only rewritten by the simulator's calibration (B0606).
#[test]
fn census_slice_budget_uses_the_limit_timer_coefficient() {
    let (t, _) = sim_with(&[]);
    let lots = Rc::new(CountingLots(Cell::new(0)));
    *t.lot_manager.borrow_mut() = Some(lots.clone());
    t.st.borrow_mut().cell_scan =
        Some(Box::new(CellScan { state_flags: 0, x: 0, z: 0, step: 12, min_x: 0, min_z: 0, max_x: 0, max_z: 0 }));
    t.set_idle_state(1);
    let clock = crate::tests_limit_timer_clock::LimitTimerClock::install();
    TIMER_HISTORY_DO_IDLE.interval.store(1024, std::sync::atomic::Ordering::Relaxed);
    {
        let _step = framework::clock::begin_step();
        t.census_slice(4);
    }
    drop(clock);
    assert_eq!(lots.0.get(), 0);
    assert_eq!(t.st.borrow().cell_scan.as_ref().unwrap().state_flags, 0);
    assert_eq!(t.idle_state(), 1);
}

/// Behaviour: the I-HT cap supply holds only the transient cap relief mods set: a building whose exemplar ships no
/// cap relief (the Space Port's `RW80x60_launchpad_0384` key, with a demand effect only) adds nothing, a mod's relief
/// of one building type adds its amount, a second building type adds its own, and clearing takes them all out.
/// Why: the engine holds no relief of its own; the cap relief is the mods' (an old guest's `SetTransientCapRelief`
/// lands on the I-HT cap).
#[test]
fn transient_cap_relief_is_the_only_relief() {
    clear_effect_maps();
    let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x8a38_58d8, instance_id: 0x0384_0000 };
    let _rm = install_exemplar(key, PROP_AGENT_EFFECT_F18, &[DEMAND_IHT_CAP, 5]);
    let (t, ds) = sim_with(&[DEMAND_IHT_CAP]);
    ds[0].set_supply_value(1000.0);
    t.add_to_agent_effect_map(0x0384_0000, &key);
    t.sync_transient_cap_relief();
    assert_eq!(ds[0].query_supply_value(), 1000.0, "no mod, no relief");
    t.set_transient_cap_relief(0x1234, 50.0);
    assert_eq!(ds[0].query_supply_value(), 1050.0);
    t.set_transient_cap_relief(0x5678, 25.0);
    assert_eq!(ds[0].query_supply_value(), 1075.0, "two building types sum");
    t.sync_transient_cap_relief();
    assert_eq!(ds[0].query_supply_value(), 1075.0, "a sync keeps the sum");
    t.clear_transient_cap_relief();
    assert_eq!(ds[0].query_supply_value(), 1000.0);
    clear_effect_maps();
}
