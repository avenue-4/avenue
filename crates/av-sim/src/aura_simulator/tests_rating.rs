//! The mayor rating, the hotspot list and the riot check.

use super::tests_support::*;
use super::*;
use av_testkit::api::{
    FakeDisasterLayerInterface, FakeDisasterManagerInterface, FakeHistoryWarehouseInterface,
    FakeResidentialSimulatorInterface,
};
use av_testkit::{FakeCity, World};
use std::cell::RefCell;

struct Residents([Rc<dyn SimGridInterface<u16>>; 3]);
impl Object for Residents {}
impl FakeResidentialSimulatorInterface for Residents {
    fn get_population_grids(
        &self,
        a: &mut Option<Rc<dyn SimGridInterface<u16>>>,
        b: &mut Option<Rc<dyn SimGridInterface<u16>>>,
        c: &mut Option<Rc<dyn SimGridInterface<u16>>>,
    ) {
        for g in &self.0 {
            framework::refcount::add_ref(&**g);
        }
        *a = Some(self.0[0].clone());
        *b = Some(self.0[1].clone());
        *c = Some(self.0[2].clone());
    }
}

#[derive(Default)]
struct History(RefCell<Vec<(u32, i32)>>);
impl Object for History {}
impl FakeHistoryWarehouseInterface for History {
    fn record_history_data(&self, key: u32, value: i32) {
        self.0.borrow_mut().push((key, value));
    }
}

#[derive(Default)]
struct Riots(RefCell<Vec<(i32, i32)>>);
impl Object for Riots {}
impl FakeDisasterManagerInterface for Riots {
    fn attempt_disaster_start_at(&self, x: i32, z: i32) -> bool {
        self.0.borrow_mut().push((x, z));
        true
    }
}
struct Layer(Rc<Riots>);
impl Object for Layer {}
impl FakeDisasterLayerInterface for Layer {
    fn get_disaster_manager(&self, id: u32) -> Option<Rc<dyn DisasterManagerInterface>> {
        (id == 0xca38_0b06).then(|| self.0.clone() as Rc<dyn DisasterManagerInterface>)
    }
}

struct Rating {
    sim: Rc<AuraSimulator>,
    residents: Rc<Residents>,
    history: Rc<History>,
    _world: World,
}

/// An 8-cell city with 4-cell tracts (2x2); every tract starts "no aura".
fn rating() -> Rating {
    let residents = Rc::new(Residents([grid::<u16>(4, 8, 0), grid::<u16>(4, 8, 0), grid::<u16>(4, 8, 0)]));
    let history = Rc::new(History::default());
    let world = World::builder().residential_sim(residents.clone()).history_warehouse(history.clone()).build();
    let sim = AuraSimulator::new();
    *sim.aura_grid.borrow_mut() = Some(grid::<i8>(4, 8, 55));
    *sim.grid_68.borrow_mut() = Some(grid::<i8>(4, 8, -128));
    *sim.transient_aura_grid.borrow_mut() = Some(grid::<i8>(4, 8, 0));
    Rating { sim, residents, history, _world: world }
}

fn g(slot: &Grid8) -> Rc<dyn SimGridInterface<i8>> {
    slot.borrow().clone().unwrap()
}

/// Behaviour: the aura map is the long-term aura plus transient effects; tracts with no aura read 0. Why: the original writes 0 where the blended grid holds -128 and otherwise adds the two grids.
#[test]
fn aura_map_adds_transient_effects() {
    let r = rating();
    put(&g(&r.sim.grid_68), 0, 0, 40);
    put(&g(&r.sim.transient_aura_grid), 0, 0, -15);
    put(&g(&r.sim.transient_aura_grid), 1, 1, 50);
    r.sim.update_aura_grid();
    let a = g(&r.sim.aura_grid);
    assert_eq!((get(&a, 0, 0), get(&a, 1, 1), get(&a, 1, 0)), (25, 0, 0));
}

/// Behaviour: the aura map saturates at -127 and 127. Why: the original clamps the integer sum of the two grids.
#[test]
fn aura_map_saturates() {
    let r = rating();
    put(&g(&r.sim.grid_68), 0, 0, 100);
    put(&g(&r.sim.transient_aura_grid), 0, 0, 100);
    put(&g(&r.sim.grid_68), 1, 0, -100);
    put(&g(&r.sim.transient_aura_grid), 1, 0, -100);
    r.sim.update_aura_grid();
    let a = g(&r.sim.aura_grid);
    assert_eq!((get(&a, 0, 0), get(&a, 1, 0)), (127, -127));
}

/// Behaviour: the mayor rating is the population-weighted aura and goes to the city history. Why: the original sums the three wealth populations per tract, divides the weighted sum by the total (integer division) and records it.
#[test]
fn mayor_rating_is_weighted_by_population() {
    let r = rating();
    put(&g(&r.sim.grid_68), 0, 0, 10);
    put(&g(&r.sim.grid_68), 1, 0, -20);
    put(&r.residents.0[0], 0, 0, 1);
    put(&r.residents.0[2], 0, 0, 2);
    put(&r.residents.0[1], 1, 0, 4);
    r.sim.update_aura_grid();
    // (10 * 3 - 20 * 4) / 7 = -50 / 7, truncated toward zero.
    assert_eq!(AuraSimulatorInterface::get_mayor_rating(&*r.sim), -7);
    assert_eq!(r.history.0.borrow().as_slice(), &[(0x0a5c_bf37, -7)]);
}

/// Behaviour: an unpopulated city rates 0. Why: the original divides only when the population is positive.
#[test]
fn empty_city_rates_zero() {
    let r = rating();
    put(&g(&r.sim.grid_68), 0, 0, 90);
    r.sim.set_mayor_rating(33);
    r.sim.update_aura_grid();
    assert_eq!(AuraSimulatorInterface::get_mayor_rating(&*r.sim), 0);
    assert_eq!(r.history.0.borrow().as_slice(), &[(0x0a5c_bf37, 0)]);
}

/// Behaviour: the best and worst tracts are reported at their center cells. Why: the original keeps the first strictly lower and higher tract and stores tract * size + size / 2.
#[test]
fn best_and_worst_tract_centers_are_remembered() {
    let r = rating();
    put(&g(&r.sim.grid_68), 1, 0, 70);
    put(&g(&r.sim.grid_68), 0, 1, -30);
    put(&g(&r.sim.grid_68), 1, 1, 70);
    r.sim.update_aura_grid();
    let mut p = GridPoint { x: 0, y: 0 };
    assert_eq!(AuraSimulatorInterface::get_max_mayor_rating(&*r.sim, &mut p), 70);
    assert_eq!((p.x, p.y), (6, 2));
    assert_eq!(AuraSimulatorInterface::get_min_mayor_rating(&*r.sim, &mut p), -30);
    assert_eq!((p.x, p.y), (2, 6));
}

/// Behaviour: only tracts with aura below the hotspot threshold become hotspots. Why: the original compares the threshold strictly above the tract aura and skips tracts without aura.
#[test]
fn unhappy_tracts_become_hotspots() {
    let r = rating();
    r.sim.set_hotspot_aura_threshold(10);
    put(&g(&r.sim.grid_68), 0, 0, 9);
    put(&g(&r.sim.grid_68), 0, 1, 10);
    put(&g(&r.sim.grid_68), 1, 1, -50);
    r.sim.st.borrow_mut().hotspots.push(Hotspot { x: 9, z: 9, value: 1 });
    r.sim.update_aura_grid();
    assert_eq!(r.sim.st.borrow().hotspots, vec![Hotspot { x: 0, z: 0, value: 1 }, Hotspot { x: 1, z: 1, value: 1 }]);
}

fn hotspots(near: i32, min: i32, at: &[(i32, i32)]) -> Vec<Hotspot> {
    let s = AuraSimulator::new();
    s.set_hotspot_merge_distance(near);
    s.set_hotspot_min_count(min);
    s.st.borrow_mut().hotspot_list.push_back(Hotspot { x: 99, z: 99, value: 99 });
    s.st.borrow_mut().hotspots.extend(at.iter().map(|&(x, z)| Hotspot { x, z, value: 1 }));
    s.compute_hotspot_list();
    s.st.borrow().hotspot_list.iter().copied().collect()
}

/// Behaviour: neighboring unhappy tracts merge into one hotspot at their running average. Why: the original adds the x spread and the z spread and, below the merge distance, averages the position weighted by the count.
#[test]
fn near_hotspots_merge_by_average() {
    assert_eq!(hotspots(8, 1, &[(0, 0), (2, 2)]), vec![Hotspot { x: 1, z: 1, value: 2 }]);
}

/// Behaviour: tracts at the merge distance stay apart. Why: the original merges only when the distance is strictly below the setting.
#[test]
fn hotspots_at_the_merge_distance_stay_apart() {
    assert_eq!(hotspots(4, 1, &[(0, 0), (2, 2)]).len(), 2);
}

/// Behaviour: small clusters are dropped and the list is rebuilt each time. Why: the original clears the list first and erases entries with fewer tracts than the minimum.
#[test]
fn small_clusters_are_dropped() {
    assert_eq!(hotspots(8, 2, &[(0, 0), (1, 0), (40, 40)]), vec![Hotspot { x: 0, z: 0, value: 2 }]);
}

fn riot(points: &[(f32, f32)], list: &[Hotspot]) -> Vec<(i32, i32)> {
    let riots = Rc::new(Riots::default());
    let city = FakeCity::new().with_disaster_layer(Rc::new(Layer(riots.clone()))).rc();
    let _w = World::builder().city(city).build();
    let s = AuraSimulator::new();
    *s.aura_grid.borrow_mut() = Some(grid::<i8>(4, 16, 0));
    s.st.borrow_mut().curve_1e8 = Some(Box::new(curve(points)));
    s.st.borrow_mut().hotspot_list.extend(list.iter().copied());
    for _ in 0..20 {
        s.check_for_starting_riot();
    }
    riots.0.borrow().clone()
}

/// Behaviour: a big hotspot can start a riot at its tract center. Why: the original starts a riot when the curve of the hotspot size beats a draw in 0..100, at tract * size + size / 2.
#[test]
fn certain_riot_starts_at_the_hotspot_center() {
    let r = riot(&[(0.0, 1000.0)], &[Hotspot { x: 2, z: 3, value: 20 }]);
    assert_eq!(r.len(), 20);
    assert!(r.iter().all(|&p| p == (10, 14)));
}

/// Behaviour: no riot with a zero chance or without hotspots. Why: the original requires the curve value to be above the draw and returns early for an empty list.
#[test]
fn zero_chance_or_no_hotspot_never_riots() {
    assert!(riot(&[(0.0, 0.0)], &[Hotspot { x: 2, z: 3, value: 20 }]).is_empty());
    assert!(riot(&[(0.0, 1000.0)], &[]).is_empty());
}
