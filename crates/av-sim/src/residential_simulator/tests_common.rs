//! Fixtures shared by the residential simulator's test modules: a resource manager that serves the
//! tunables exemplar (or none), square tract grids of 4-cell tracts, and a simulator wired with
//! population and quality grids.
use super::*;
use ::av_lib::sim_grid::{SimGrid, SimGridCity};
use av_iface::prelude::ctx;

/// A resource manager that only knows the residential tunables exemplar.
pub struct TuningOnly(pub Option<Rc<dyn ResExemplarInterface>>);

impl ::av_res::exemplar_cache::PersistResourceManagerSlots for TuningOnly {
    fn get_resource(&self, k: &PersistResourceKey, _iid: u32) -> Option<framework::DynObj> {
        if *k != K_TUNING_KEY {
            return None;
        }
        self.0.clone().map(|e| framework::answer!(dyn ResExemplarInterface, e))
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

/// Keeps the resource manager installed; removes it when dropped, so tests do not leak it.
pub struct Tuning {
    /// The tunables' property holder, when the exemplar is served.
    pub holder: Option<Rc<dyn PropertyHolderInterface>>,
}

impl Drop for Tuning {
    fn drop(&mut self) {
        ctx().set_rm(None);
    }
}

impl Tuning {
    /// Sets a float property on the tunables exemplar.
    pub fn set_f32(&self, id: u32, v: f32) {
        ::av_lib::property::PropertyHelp::set_property_value_float32(&**self.holder.as_ref().unwrap(), id, v);
    }
    /// Sets a float array property on the tunables exemplar.
    pub fn set_f32s(&self, id: u32, v: &[f32]) {
        ::av_lib::property::PropertyHelp::set_property_value_float32_array(&**self.holder.as_ref().unwrap(), id, v);
    }
    /// Sets an unsigned 32-bit property on the tunables exemplar.
    pub fn set_u32(&self, id: u32, v: u32) {
        ::av_lib::property::PropertyHelp::set_property_value_uint32(&**self.holder.as_ref().unwrap(), id, v);
    }
    /// Sets a signed 32-bit property on the tunables exemplar.
    pub fn set_i32(&self, id: u32, v: i32) {
        ::av_lib::property::PropertyHelp::set_property_value_sint32(&**self.holder.as_ref().unwrap(), id, v);
    }
    /// Sets an unsigned 8-bit property on the tunables exemplar.
    pub fn set_u8(&self, id: u32, v: u8) {
        ::av_lib::property::PropertyHelp::set_property_value_uint8(&**self.holder.as_ref().unwrap(), id, v);
    }
    /// Sets an unsigned 32-bit array property on the tunables exemplar.
    pub fn set_u32s(&self, id: u32, v: &[u32]) {
        ::av_lib::property::PropertyHelp::set_property_value_uint32_array(&**self.holder.as_ref().unwrap(), id, v);
    }
}

/// Serves an empty tunables exemplar: every tunable keeps its default until a property is set.
pub fn install_tuning() -> Tuning {
    let ex: Rc<dyn ResExemplarInterface> = ::av_lib::sc_res_exemplar::ResExemplar::new();
    let holder = ex.as_isc_property_holder().expect("the exemplar is a property holder");
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(TuningOnly(Some(ex)))))));
    Tuning { holder: Some(holder) }
}

/// A resource manager that does not have the tunables exemplar at all.
pub fn install_without_tuning() -> Tuning {
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(TuningOnly(None))))));
    Tuning { holder: None }
}

/// A square city of `n` x `n` tracts (the field is `n`), each tract 4 cells wide.
pub struct Tracts(pub i32);

impl SimGridCity for Tracts {
    fn cell_count_x(&self) -> i32 {
        4 * self.0
    }
    fn cell_count_z(&self) -> i32 {
        4 * self.0
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

/// A float grid of `n` x `n` tracts with the given `(tract x, tract z, value)` cells set.
pub fn grid_f32(n: i32, cells: &[(i32, i32, f32)]) -> Rc<dyn SimGridInterface<f32>> {
    let g = SimGrid::<f32>::new();
    g.set_tract_size_on(4, &Tracts(n));
    for &(x, z, v) in cells {
        g.set_tract_value(x, z, v);
    }
    g
}

/// A 16-bit grid of `n` x `n` tracts with the given `(tract x, tract z, value)` cells set.
pub fn grid_u16(n: i32, cells: &[(i32, i32, u16)]) -> Rc<dyn SimGridInterface<u16>> {
    let g = SimGrid::<u16>::new();
    g.set_tract_size_on(4, &Tracts(n));
    for &(x, z, v) in cells {
        g.set_tract_value(x, z, v);
    }
    g
}

/// A byte grid of `n` x `n` tracts.
pub fn grid_u8(n: i32) -> Rc<dyn SimGridInterface<u8>> {
    let g = SimGrid::<u8>::new();
    g.set_tract_size_on(4, &Tracts(n));
    g
}

/// Cells of a float grid: `(tract x, tract z, value)`.
pub type F32Cells<'a> = &'a [(i32, i32, f32)];
/// Cells of a 16-bit grid: `(tract x, tract z, value)`.
pub type U16Cells<'a> = &'a [(i32, i32, u16)];

/// A simulator on an `n` x `n` tract map whose population, EQ and HQ grids hold the given cells for
/// wealth levels 1, 2 and 3. `population` is the simulator's city population counter.
pub fn quality_sim(
    n: i32,
    population: u32,
    pops: [U16Cells; 3],
    eq: [F32Cells; 3],
    hq: [F32Cells; 3],
) -> Rc<ResidentialSimulator> {
    let s = ResidentialSimulator::new();
    for i in 0..3 {
        *s.population_grids[i].borrow_mut() = Some(grid_u16(n, pops[i]));
        *s.eq_grids[i].borrow_mut() = Some(grid_f32(n, eq[i]));
        *s.hq_grids[i].borrow_mut() = Some(grid_f32(n, hq[i]));
    }
    s.set_population(population);
    s
}

/// Asserts two floats are bit-for-bit equal. The original computes in f32, so the expected value
/// is written as the original's own f32 expression (for example `30.0f32 * 0.01` for a percentage
/// scaled by 0.01f), which rounds exactly as the original does.
pub fn assert_exact(actual: f32, expected: f32) {
    assert_eq!(actual.to_bits(), expected.to_bits(), "expected {expected}, got {actual}");
}
