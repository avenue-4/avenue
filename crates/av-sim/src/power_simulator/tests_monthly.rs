//! Monthly update, pole funding, tunables and cell geometry.
use super::tests_support::*;
use super::*;

/// Behaviour: the month counter runs through twelve lines of statistics. Why: it advances by one and wraps to 0 once it is above 10.
#[test]
fn month_wraps_after_the_twelfth_line() {
    let r = Rig::new();
    r.sim.set_month_index(10);
    r.sim.do_monthly_simulation();
    assert_eq!(r.sim.month_index(), 11);
    r.sim.do_monthly_simulation();
    assert_eq!(r.sim.month_index(), 0);
}

/// Behaviour: the yearly consumption forgets the month being overwritten. Why: the new month's old line is subtracted from the year total and zeroed.
#[test]
fn monthly_update_drops_the_old_line_from_the_year() {
    let r = Rig::new();
    r.sim.st.borrow_mut().monthly_production_by_type[1][2] = 40;
    r.sim.st.borrow_mut().annual_consumption_by_type[2] = 100;
    r.sim.st.borrow_mut().annual_consumption_by_type[4] = 5;
    r.sim.do_monthly_simulation();
    assert_eq!(PowerSimulatorInterface::get_annual_consumption_by_power_type(&*r.sim, 2), 60);
    assert_eq!(PowerSimulatorInterface::get_annual_consumption(&*r.sim), 65);
    assert_eq!(r.sim.st.borrow().monthly_production_by_type[1][2], 0);
}

/// Behaviour: the shortfall figure is zero unless consumption exceeds a positive production, and is then a whole-number quotient. Why: the original divides the two integers before storing a float.
#[test]
fn monthly_shortfall_ratio() {
    let r = Rig::new();
    for (made, used, expected) in [(100, 250, -1.0f32), (100, 150, 0.0), (250, 100, 0.0), (0, 100, 0.0)] {
        r.sim.set_grid_production(made);
        r.sim.set_grid_consumption(used);
        r.sim.do_monthly_simulation();
        assert_eq!(r.sim.shortfall_ratio(), expected, "made {made} used {used}");
    }
}

/// Behaviour: each month asks for a new cycle and an ageing pass, and picks up ordinance changes. Why: both flags are set and the ordinance factor is read again.
#[test]
fn monthly_update_requests_cycle_and_ageing() {
    let r = Rig::new();
    r.ordinances.factor.set(0.75);
    r.sim.do_monthly_simulation();
    assert_eq!((r.sim.needs_restart(), r.sim.needs_aging()), (1, 1));
    assert_eq!(r.sim.ordinance_factor(), 0.75);
}

/// Behaviour: unfunded power lines decay by two points a month. Why: the default pole curve gives -0.02 at 0% funding and it is subtracted from the distress share.
#[test]
fn no_funding_raises_pole_distress() {
    let r = Rig::new();
    r.sim.apply_pole_funding(&Percentage(0.0));
    assert_eq!(r.sim.pole_distress(), 0.0f32 - (-0.02f32));
}

/// Behaviour: pole distress stays between 0 and 100%. Why: the share is clamped to [0, 1] after the curve is applied.
#[test]
fn pole_distress_is_clamped() {
    let r = Rig::new();
    r.sim.set_pole_distress(0.995);
    r.sim.apply_pole_funding(&Percentage(0.0));
    assert_eq!(r.sim.pole_distress(), 1.0);
    r.sim.set_pole_distress(0.001);
    r.sim.apply_pole_funding(&Percentage(1.2));
    assert_eq!(r.sim.pole_distress(), 0.0);
}

fn ten_poles(r: &Rig) -> Vec<Rc<Pole>> {
    let poles: Vec<Rc<Pole>> = (0..10).map(|i| pole(i, 0, 0, false).1).collect();
    for p in &poles {
        r.sim.power_poles.borrow_mut().push(Some(p.clone()));
    }
    r.sim.set_power_pole_count(10);
    poles
}

/// Behaviour: the matching share of poles shows as distressed. Why: the target is the pole count times the distress share, truncated, and healthy poles are marked until it is met.
#[test]
fn distressed_poles_follow_the_share() {
    let r = Rig::new();
    let poles = ten_poles(&r);
    r.sim.set_pole_distress(0.49);
    r.sim.apply_pole_funding(&Percentage(0.0));
    assert_eq!(r.sim.distressed_pole_count(), 5);
    assert_eq!(poles.iter().filter(|p| p.distressed.get()).count(), 5);
}

/// Behaviour: funding repairs distressed poles. Why: above the target, distressed poles are cleared until the count matches.
#[test]
fn funding_repairs_poles() {
    let r = Rig::new();
    let poles = ten_poles(&r);
    for p in &poles[..8] {
        p.distressed.set(true);
    }
    r.sim.set_distressed_pole_count(8);
    r.sim.set_pole_distress(0.36);
    r.sim.apply_pole_funding(&Percentage(1.2));
    assert_eq!(r.sim.distressed_pole_count(), 3);
    assert_eq!(poles.iter().filter(|p| p.distressed.get()).count(), 3);
}

/// Behaviour: with no tuning file the simulator uses its built-in values. Why: radius 2, 10% margin, 120% maximum funding and 50% strike efficiency are the defaults.
#[test]
fn default_tunables() {
    let r = Rig::new();
    assert_eq!(r.sim.neighborhood_radius.get(), 2);
    assert_eq!(r.sim.supply_margin_factor(), 1.1);
    assert_eq!(r.sim.max_funding().0, 1.2);
    assert_eq!(PowerSimulatorInterface::get_strike_efficiency_percent(&*r.sim).0, 0.5);
    assert_eq!(r.sim.tunable_3fc(), 10);
    assert_eq!(r.sim.tunable_400(), 0.9);
    assert_eq!(r.sim.tunable_3f0(), 0.6);
    assert_eq!(curve_output(&r.sim.st.borrow().curve_408, 50.0), 50.0);
    assert_eq!(curve_output(&r.sim.st.borrow().curve_408, 500.0), 110.0);
    assert_eq!(curve_output(&r.sim.st.borrow().curve_428, 0.0), 20.0);
}

struct Tuning(Rc<dyn ResExemplarInterface>);
impl ::av_res::exemplar_cache::PersistResourceManagerSlots for Tuning {
    fn get_resource(&self, k: &PersistResourceKey, _iid: u32) -> Option<framework::DynObj> {
        (*k == TUNING_KEY).then(|| framework::answer!(dyn ResExemplarInterface, self.0.clone()))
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

/// Behaviour: the tuning exemplar overrides the defaults, percentages given as whole numbers. Why: the margin is divided by 100, the other percentages are multiplied by 0.01, and the radius and the integer are taken as they are.
#[test]
fn tuning_exemplar_overrides_defaults() {
    use ::av_lib::property::PropertyHelp;
    let r = Rig::new();
    let ex: Rc<dyn ResExemplarInterface> = ::av_lib::sc_res_exemplar::ResExemplar::new();
    let h = ex.as_isc_property_holder().unwrap();
    PropertyHelp::set_property_value_uint32(&*h, PROP_F314, 4);
    PropertyHelp::set_property_value_float32(&*h, PROP_F318, 150.0);
    PropertyHelp::set_property_value_float32(&*h, PROP_F3F0, 40.0);
    PropertyHelp::set_property_value_float32(&*h, PROP_MAX_FUNDING, 200.0);
    PropertyHelp::set_property_value_float32(&*h, PROP_F3F8, 25.0);
    PropertyHelp::set_property_value_sint32(&*h, PROP_F3FC, 33);
    PropertyHelp::set_property_value_float32(&*h, PROP_F400, 75.0);
    PropertyHelp::set_property_value_float32_array(&*h, PROP_CURVE_408, &[0.0, 7.0, 10.0, 7.0]);
    av_iface::prelude::ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(Tuning(ex))))));
    r.sim.read_simulator_tunable_values();
    assert_eq!(r.sim.neighborhood_radius.get(), 4);
    assert_eq!(r.sim.supply_margin_factor(), 1.5);
    assert_eq!(r.sim.tunable_3f0(), 40.0f32 * 0.01);
    assert_eq!(r.sim.max_funding().0, 200.0f32 * 0.01);
    assert_eq!(r.sim.strike_efficiency().0, 25.0f32 * 0.01);
    assert_eq!(r.sim.tunable_3fc(), 33);
    assert_eq!(r.sim.tunable_400(), 75.0f32 * 0.01);
    assert_eq!(curve_output(&r.sim.st.borrow().curve_408, 5.0), 7.0);
    av_iface::prelude::ctx().set_rm(None);
}

/// Behaviour: a wire serves a square around it, cut at the map border. Why: low sides within the radius become 0 and high sides that would leave the map become the last cell.
#[test]
fn neighborhood_is_cut_at_the_borders() {
    let r = Rig::new();
    let mut a = GridRect { x1: 1, y1: 2, x2: 61, y2: 62 };
    r.sim.expand_rect_to_include_neighborhood(&mut a);
    assert_eq!(a, GridRect { x1: 0, y1: 0, x2: 63, y2: 63 });
    let mut b = GridRect::default();
    r.sim.get_neighborhood_of_point(10, 20, &mut b);
    assert_eq!(b, GridRect { x1: 8, y1: 18, x2: 12, y2: 22 });
    r.sim.get_neighborhood_of_point(0, 63, &mut b);
    assert_eq!(b, GridRect { x1: 0, y1: 61, x2: 2, y2: 63 });
}

/// Behaviour: world positions map to 16 m cells, truncating toward zero. Why: the position is multiplied by the reciprocal of the cell width and cut to an integer.
#[test]
fn positions_and_cells() {
    let r = Rig::new();
    let (mut x, mut z) = (9, 9);
    PowerSimulatorInterface::position_to_cell(&*r.sim, -8.0, 47.9, &mut x, &mut z);
    assert_eq!((x, z), (0, 2));
    let (mut px, mut pz) = (0.0, 0.0);
    PowerSimulatorInterface::cell_to_position(&*r.sim, 3, 63, &mut px, &mut pz);
    assert_eq!((px, pz), (48.0, 1008.0));
}

/// Behaviour: the power department never strikes. Why: the strike queries are stubs and an unset start date reports a length of -1.
#[test]
fn power_workers_never_strike() {
    let r = Rig::new();
    assert!(!PowerSimulatorInterface::is_on_strike(&*r.sim));
    assert!(!PowerSimulatorInterface::begin_strike(&*r.sim));
    assert_eq!(PowerSimulatorInterface::get_chance_of_strike(&*r.sim), 0.0);
    assert_eq!(PowerSimulatorInterface::get_strike_length(&*r.sim), -1);
}

/// Behaviour: the poles marked distressed are the first ones of the shuffled copy of the list. Why: the original shuffles a copy with `std::random_shuffle` over the process-wide generator (fresh start, 10 elements: 6 0 3 5 7 8 4 1 2 9) and marks healthy poles in that order until the target of 5 is met, so poles 6, 0, 3, 5 and 7 are marked.
#[test]
fn marked_poles_follow_the_shuffled_order() {
    framework::libcxx::rs_default_reset();
    let r = Rig::new();
    let poles = ten_poles(&r);
    r.sim.set_pole_distress(0.49);
    r.sim.apply_pole_funding(&Percentage(0.0));
    let marked: Vec<usize> = (0..10).filter(|&i| poles[i].distressed.get()).collect();
    assert_eq!(marked, vec![0, 3, 5, 6, 7]);
}

/// Behaviour: funding repairs the distressed poles that the shuffled order reaches first. Why: from the shuffled order 6 0 3 5 7 8 4 1 2 9 the original clears distressed poles until 3 remain; with poles 0 to 7 distressed, the ones reached first are 6, 0, 3, 5 and 7, leaving 1, 2 and 4.
#[test]
fn repaired_poles_follow_the_shuffled_order() {
    framework::libcxx::rs_default_reset();
    let r = Rig::new();
    let poles = ten_poles(&r);
    for p in &poles[..8] {
        p.distressed.set(true);
    }
    r.sim.set_distressed_pole_count(8);
    r.sim.set_pole_distress(0.36);
    r.sim.apply_pole_funding(&Percentage(1.2));
    let left: Vec<usize> = (0..10).filter(|&i| poles[i].distressed.get()).collect();
    assert_eq!(left, vec![1, 2, 4]);
}

/// Behaviour: changing the pole count draws one shuffle of the list from the shared generator and nothing else. Why: the original shuffles once per call; a 10-element `random_shuffle` consumes 14 outputs of the Mersenne generator from the fresh start (some draws are rejected), so the next output is 2348838239.
#[test]
fn pole_funding_consumes_one_shuffle() {
    framework::libcxx::rs_default_reset();
    let r = Rig::new();
    ten_poles(&r);
    r.sim.set_pole_distress(0.49);
    r.sim.apply_pole_funding(&Percentage(0.0));
    assert_eq!(framework::libcxx::rs_default_next(), 2_348_838_239);
}

/// Behaviour: when the distressed count already equals the target, the generator is not touched. Why: the original returns before copying and shuffling the pole list, so the next output is still the first one of the fresh generator, 3499211612.
#[test]
fn pole_funding_without_change_does_not_draw() {
    framework::libcxx::rs_default_reset();
    let r = Rig::new();
    ten_poles(&r);
    r.sim.set_pole_distress(0.0);
    r.sim.apply_pole_funding(&Percentage(1.2));
    assert_eq!(framework::libcxx::rs_default_next(), 3_499_211_612);
}
