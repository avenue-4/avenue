use super::*;
use ::av_lib::sim_grid::{SimGrid, SimGridCity};
use av_iface::prelude::ctx;

struct TuningOnly(Rc<dyn ResExemplarInterface>);
impl ::av_res::exemplar_cache::PersistResourceManagerSlots for TuningOnly {
    fn get_resource(&self, k: &PersistResourceKey, _iid: u32) -> Option<framework::DynObj> {
        (*k == K_TUNING_KEY).then(|| framework::answer!(dyn ResExemplarInterface, self.0.clone()))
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

/// A 4x4-cell city of 16 m cells: one tract per grid with tract size 4.
struct City;
impl SimGridCity for City {
    fn cell_count_x(&self) -> i32 {
        4
    }
    fn cell_count_z(&self) -> i32 {
        4
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

fn sim_with(hq: f32, pop: u16) -> Rc<ResidentialSimulator> {
    let ex: Rc<dyn ResExemplarInterface> = ::av_lib::sc_res_exemplar::ResExemplar::new();
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(TuningOnly(ex))))));
    let s = ResidentialSimulator::new();
    for i in 0..3 {
        let h = SimGrid::<f32>::new();
        h.set_tract_size_on(4, &City);
        h.set_tract_value(0, 0, hq);
        *s.hq_grids[i].borrow_mut() = Some(h);
        let p = SimGrid::<u16>::new();
        p.set_tract_size_on(4, &City);
        p.set_tract_value(0, 0, if i == 0 { pop } else { 0 });
        *s.population_grids[i].borrow_mut() = Some(p);
    }
    s.set_population(pop.into());
    s
}

/// Behaviour: the workforce getters turn the curve's percentage into a fraction. Why: the original
/// scales the curve output by 0.01; its built-in curve runs from (0, 0) to (200, 100), so a life
/// expectancy of 50 gives 25 percent.
#[test]
fn workforce_percent_is_a_fraction() {
    assert_eq!(WORKFORCE_PERCENT_SCALE.to_bits(), 0x3c23_d70a, "the float");
    let s = sim_with(50.0, 10);
    assert_eq!(ResidentialSimulatorInterface::get_cell_life_expectancy(&*s, 1, 2), 50);
    assert_eq!(ResidentialSimulatorInterface::get_cell_workforce_percent(&*s, 1, 2), 25.0 * 0.01f32);
    assert_eq!(ResidentialSimulatorInterface::get_global_le(&*s), 50);
    assert_eq!(ResidentialSimulatorInterface::get_global_workforce_percent(&*s), 25.0 * 0.01f32);
    ctx().set_rm(None);
}
