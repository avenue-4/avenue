//! The monthly census, the economic factors, the criminal base and the number of crimes to draw.

use super::tests_support::*;
use super::*;
use av_testkit::World;
use av_testkit::api::{FakeDemandInterface, FakeDemandSimulatorInterface, FakeResidentialSimulatorInterface};

struct Residents {
    pop: [Rc<dyn SimGridInterface<u16>>; 3],
    eq: [Rc<dyn SimGridInterface<f32>>; 3],
}
impl Object for Residents {}
impl FakeResidentialSimulatorInterface for Residents {
    fn get_population_grids(
        &self,
        a: &mut Option<Rc<dyn SimGridInterface<u16>>>,
        b: &mut Option<Rc<dyn SimGridInterface<u16>>>,
        c: &mut Option<Rc<dyn SimGridInterface<u16>>>,
    ) {
        for g in &self.pop {
            framework::refcount::add_ref(&**g);
        }
        *a = Some(self.pop[0].clone());
        *b = Some(self.pop[1].clone());
        *c = Some(self.pop[2].clone());
    }
    fn get_eq_grids(
        &self,
        a: &mut Option<Rc<dyn SimGridInterface<f32>>>,
        b: &mut Option<Rc<dyn SimGridInterface<f32>>>,
        c: &mut Option<Rc<dyn SimGridInterface<f32>>>,
    ) {
        for g in &self.eq {
            framework::refcount::add_ref(&**g);
        }
        *a = Some(self.eq[0].clone());
        *b = Some(self.eq[1].clone());
        *c = Some(self.eq[2].clone());
    }
}

fn residents() -> Rc<Residents> {
    Rc::new(Residents {
        pop: [grid::<u16>(2, 4, 0), grid::<u16>(2, 4, 0), grid::<u16>(2, 4, 0)],
        eq: [grid::<f32>(2, 4, 0.0), grid::<f32>(2, 4, 0.0), grid::<f32>(2, 4, 0.0)],
    })
}

/// Behaviour: residents are counted by wealth and by education quarter. Why: the original files each tract's population under the band EQ / 50, truncated, for each of the three wealths.
#[test]
fn census_groups_residents_by_wealth_and_education() {
    let r = residents();
    for (w, x, z, p, eq) in [(0, 0, 0, 5, 0.0), (0, 1, 0, 7, 49.0), (0, 0, 1, 11, 50.0), (2, 1, 1, 13, 199.0)] {
        put(&r.pop[w], x, z, p);
        put(&r.eq[w], x, z, eq);
    }
    let _w = World::builder().residential_sim(r).build();
    let s = CrimeSimulator::new();
    s.put_census([99; 12]);
    s.do_census();
    assert_eq!(s.census(), [12, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 13]);
}

/// Behaviour: an empty city has an empty census. Why: each wealth row is cleared before counting.
#[test]
fn empty_city_clears_the_census() {
    let _w = World::builder().residential_sim(residents()).build();
    let s = CrimeSimulator::new();
    s.put_census([7; 12]);
    s.do_census();
    assert_eq!(s.census(), [0; 12]);
}

/// Behaviour: education of 200 spills into the next wealth row, which is then cleared. Why: the original does not bound the band, so the low-wealth overflow is wiped when the next row is reset.
#[test]
fn education_past_the_last_band_is_lost_for_low_wealth() {
    let r = residents();
    put(&r.pop[0], 0, 0, 9);
    put(&r.eq[0], 0, 0, 200.0);
    let _w = World::builder().residential_sim(r).build();
    let s = CrimeSimulator::new();
    s.do_census();
    assert_eq!(s.census(), [0; 12]);
}

struct Demand(f32, f32, f32);
impl Object for Demand {}
impl FakeDemandInterface for Demand {
    fn query_active_demand_value(&self) -> f32 {
        self.0
    }
    fn query_active_demand_max(&self) -> f32 {
        self.1
    }
    fn query_active_demand_min(&self) -> f32 {
        self.2
    }
}
struct Demands;
impl Object for Demands {}
impl FakeDemandSimulatorInterface for Demands {
    fn get_demand(&self, id: u32, _region: u32) -> Option<Rc<dyn DemandInterface>> {
        let d = match id {
            0x4100 | 0x4200 | 0x4300 | 0x3110 | 0x3120 => Demand(75.0, 100.0, 0.0),
            0x4400 | 0x3320 | 0x3130 => Demand(-100.0, 100.0, -100.0),
            0x3330 => Demand(30.0, 40.0, -40.0),
            _ => return None,
        };
        Some(Rc::new(d))
    }
}

/// Behaviour: each wealth's economy factor places its job demand between -1 and 1. Why: the original sums value, max and min of that wealth's demand ids and maps the position in the range to 2x - 1.
#[test]
fn economic_factors_place_demand_in_its_range() {
    let _w = World::builder().demand_sim(Rc::new(Demands)).build();
    let s = CrimeSimulator::new();
    s.calculate_economic_factors();
    assert_eq!(s.economic_factors(), [0.5, -1.0, 0.75]);
}

/// Behaviour: criminals come from education and economy, rounded down per wealth. Why: the original sums population times the education curve at 0, 25, 50 and 75 plus the total times the economy curve, and truncates each wealth separately.
#[test]
fn criminal_base_truncates_each_wealth() {
    let s = CrimeSimulator::new();
    for c in s.eq_curves.borrow_mut().iter_mut() {
        *c = curve(&[(0.0, 1.0), (128.0, 0.0)]);
    }
    {
        let mut e = s.economic_curves.borrow_mut();
        e[0] = curve(&[(0.0, 0.0)]);
        e[1] = curve(&[(0.0, 0.5)]);
        e[2] = curve(&[(0.0, 0.5)]);
    }
    s.put_census([128, 128, 128, 128, 3, 0, 0, 0, 1, 0, 0, 0]);
    // (128 + 103 + 78 + 53) + trunc(3 + 1.5) + trunc(1 + 0.5).
    assert_eq!(s.compute_criminal_base(), 367);
}

/// Behaviour: no residents means no criminals. Why: every term of the original is a population times a curve.
#[test]
fn empty_census_has_no_criminals() {
    let s = CrimeSimulator::new();
    for c in s.eq_curves.borrow_mut().iter_mut().chain(s.economic_curves.borrow_mut().iter_mut()) {
        *c = curve(&[(0.0, 0.5)]);
    }
    assert_eq!(s.compute_criminal_base(), 0);
}

fn crimes_to_draw(base: u32, jail: i32, unjailed: i32, factor: f32, laws: f32, points: &[(f32, f32)]) -> u32 {
    let _w = World::builder().police_sim(police(0, jail, unjailed)).build();
    let s = CrimeSimulator::new();
    s.put_criminal_base(base);
    s.put_unjailed_factor(factor);
    s.put_crime_factor(laws);
    *s.criminal_curve.borrow_mut() = curve(points);
    s.put_idle_state(3);
    s.do_idle(0);
    assert_eq!(s.idle_state(), 4);
    s.crimes_to_add()
}

/// Behaviour: free criminals and escaped ones commit the month's crimes. Why: with jail below the base the original adds the curve of (base - jail) to the unjailed count times its factor.
#[test]
fn free_criminals_and_escapees_commit_crimes() {
    assert_eq!(crimes_to_draw(100, 40, 7, 1.0, 1.0, &[(0.0, 0.0), (1000.0, 500.0)]), 37);
}

/// Behaviour: with enough jail space only escapees commit crimes. Why: the original uses the criminal curve only when the jail population is strictly below the base, and truncates the escapee term.
#[test]
fn full_jails_leave_only_escapees() {
    assert_eq!(crimes_to_draw(10, 50, 9, 0.5, 1.0, &[(0.0, 100.0)]), 4);
    assert_eq!(crimes_to_draw(5, 5, 0, 1.0, 1.0, &[(0.0, 100.0)]), 0);
}

/// Behaviour: laws scale the crime count, rounding to the nearest with ties to even. Why: the original multiplies by the ordinance factor and converts with the float magic-number trick.
#[test]
fn law_factor_rounds_to_nearest_even() {
    assert_eq!(crimes_to_draw(0, 0, 5, 1.0, 0.5, &[(0.0, 0.0)]), 2);
    assert_eq!(crimes_to_draw(0, 0, 7, 1.0, 0.5, &[(0.0, 0.0)]), 4);
    assert_eq!(crimes_to_draw(0, 0, 10, 1.0, 0.0, &[(0.0, 0.0)]), 0);
}
