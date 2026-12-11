//! `GetPopulationServed`: how many residents a school or hospital of a given capacity serves over its
//! covered tracts, on a 4 x 4 tract map (64 m tracts) with the building in tract (1,0). Expected
//! values worked out by hand from the original's `ResidentialSimulator::GetPopulationServed`.
use super::tests_common::*;
use super::*;
use ::av_lib::sim_grid::SimGrid;
use av_testkit::api::FakeOccupantInterface;

/// A building standing at (96, 0, 32): tract (1,0).
struct Building;
impl Object for Building {}
impl FakeOccupantInterface for Building {
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = [96.0, 0.0, 32.0];
    }
}

/// A curve through `points`.
fn curve(points: &[(f32, f32)]) -> ResponseCurve {
    let mut c = ResponseCurve::new();
    c.set_response_curve_data(&points.iter().map(|&(x, y)| GridPoint { x, y }).collect::<Vec<_>>());
    c
}

/// A byte grid of the 4 x 4 tract map holding `cells`.
fn bytes(cells: &[(i32, i32, u8)]) -> Rc<dyn SimGridInterface<u8>> {
    let g = SimGrid::<u8>::new();
    g.set_tract_size_on(4, &Tracts(4));
    for &(x, z, v) in cells {
        g.set_tract_value(x, z, v);
    }
    g
}

fn tracts(cells: &[(u32, u32)]) -> Vec<GridPoint<u32>> {
    cells.iter().map(|&(x, y)| GridPoint { x, y }).collect()
}

/// The residential simulator with population `pops` per wealth level and every tract aged 40.
fn sim(pops: [U16Cells; 3]) -> Rc<ResidentialSimulator> {
    let s = quality_sim(4, 0, pops, [&[]; 3], [&[]; 3]);
    let all: Vec<(i32, i32, u8)> = (0..4).flat_map(|x| (0..4).map(move |z| (x, z, 40))).collect();
    *s.average_age_map.borrow_mut() = Some(bytes(&all));
    s
}

/// The curves of the main case: age 0 -> 0 up to 80 -> 100 (age 40 gives 50), wealth 0 -> 100 down
/// to 2 -> 0 (100, 50, 0 for the three levels), distance 0 -> 100 down to 100 -> 0 (in percent of
/// the radius).
fn curves() -> [ResponseCurve; 3] {
    [curve(&[(0.0, 0.0), (80.0, 100.0)]), curve(&[(0.0, 100.0), (2.0, 0.0)]), curve(&[(0.0, 100.0), (100.0, 0.0)])]
}

/// Behaviour: capacity 300 shared by 3 gives 100 per tract share. The building's own tract (shared
/// by 2, 10/20/30 residents) serves 50 * 10 * 0.5 + 50 * 20 * 0.5 * 0.5 = 500; tract (3,0) with no
/// coverage count is skipped; tract (1,2), two tracts down (distance 20% of the radius 10, factor
/// 0.8, shared by 4, 8 residents) serves 25 * 8 * 0.5 * 0.8 = 80; tract (0,0), one tract left
/// (factor 0.9, 4 residents) serves 180; tract (2,0), one tract right, serves nothing because its
/// x offset wraps around as an unsigned number and lands past the distance curve. Total 760.
/// Why: `GetPopulationServed` computes the tract offsets as unsigned differences, converts the x one
/// to float before squaring it but squares the z one as an integer, and sums
/// share / coverage * population * age factor * wealth factor * distance factor per wealth level.
#[test]
fn served_population_sums_each_covered_tract_by_wealth() {
    let s = sim([&[(1, 0, 10), (1, 2, 8), (0, 0, 4), (2, 0, 50)], &[(1, 0, 20)], &[(1, 0, 30)]]);
    let coverage = bytes(&[(1, 0, 2), (1, 2, 4), (0, 0, 1), (2, 0, 1)]);
    let [age, wealth, distance] = curves();
    let covered = tracts(&[(1, 0), (3, 0), (1, 2), (0, 0), (2, 0)]);
    let served =
        s.get_population_served(&Building, 10.0, 300, &age, &wealth, &distance, &[], &*coverage, 3, &covered, None);
    assert_eq!(served, 760);
}

/// Behaviour: the capacity is divided by the divisor as integers (7 / 2 = 3), and the sum is rounded
/// to the nearest integer with ties to even: shares of 2.5 and 3.5 residents give 2 and 4.
/// Why: `GetPopulationServed` takes `capacity / divisor` unsigned and rounds with the
/// `x + 1.5 * 2^23` float trick.
#[test]
fn the_share_is_an_integer_and_the_total_rounds_half_to_even() {
    let flat = curve(&[(0.0, 100.0), (1000.0, 100.0)]);
    let only_first_level = curve(&[(0.0, 100.0), (0.5, 0.0)]);
    let own = tracts(&[(1, 0)]);
    let s = sim([&[(1, 0, 1)], &[], &[]]);
    let served = |capacity, divisor, shared| {
        let coverage = bytes(&[(1, 0, shared)]);
        s.get_population_served(
            &Building,
            10.0,
            capacity,
            &flat,
            &only_first_level,
            &flat,
            &[],
            &*coverage,
            divisor,
            &own,
            None,
        )
    };
    assert_eq!(served(7, 2, 1), 3);
    assert_eq!(served(5, 1, 2), 2);
    assert_eq!(served(7, 1, 2), 4);
}

/// /// Behaviour: each ordinance effect multiplies the distance factor by its distance curve and
/// the
/// /// age factor by its age curve (both in percent): two effects at 50% each quarter the result.
/// /// Why: `GetPopulationServed` walks the effect list per tract and scales both factors by the
/// /// effect's curves at `distance_curve` and `age_curve`.
#[test]
fn ordinance_effects_scale_the_distance_and_age_factors() {
    let s = sim([&[(1, 0, 10)], &[], &[]]);
    let coverage = bytes(&[(1, 0, 1)]);
    let [age, wealth, distance] = curves();
    let half = OrdinanceEffects {
        curve_8: curve(&[(0.0, 50.0), (1000.0, 50.0)]),
        curve_30: curve(&[(0.0, 50.0), (1000.0, 50.0)]),
        ..OrdinanceEffects::default()
    };
    let own = tracts(&[(1, 0)]);
    let run = |effects: &[OrdinanceEffects]| {
        s.get_population_served(&Building, 10.0, 100, &age, &wealth, &distance, effects, &*coverage, 1, &own, None)
    };
    assert_eq!(run(&[]), 500);
    assert_eq!(run(&[half]), 125);
}

/// Behaviour: a building without a positive radius serves nobody.
/// Why: `GetPopulationServed` returns 0 when the radius is not above 0.
#[test]
fn no_radius_serves_nobody() {
    let s = sim([&[(1, 0, 10)], &[], &[]]);
    let coverage = bytes(&[(1, 0, 1)]);
    let [age, wealth, distance] = curves();
    for radius in [0.0, -5.0] {
        let own = tracts(&[(1, 0)]);
        let served =
            s.get_population_served(&Building, radius, 100, &age, &wealth, &distance, &[], &*coverage, 1, &own, None);
        assert_eq!(served, 0);
    }
}
