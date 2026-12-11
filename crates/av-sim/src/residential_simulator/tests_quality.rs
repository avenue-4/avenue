//! Education quality (EQ) and health quality (HQ) of the residential simulator: the tract and
//! cell quotients, the city-wide average, the best/worst tract search, life expectancy and the
//! workforce fraction. All maps use 4-cell tracts.
use super::tests_common::*;
use super::*;

const NONE: &[(i32, i32, f32)] = &[];
const NO_POP: &[(i32, i32, u16)] = &[];

fn w(n: u32) -> BuildingOccupant_WealthType {
    BuildingOccupant_WealthType(n)
}

/// Behaviour: with nobody living in the city the global EQ and HQ are 0, whatever the grids hold.
/// Why: the original answers 0 right away when the population counter is 0.
#[test]
fn global_quality_is_zero_in_an_empty_city() {
    let s = quality_sim(
        2,
        0,
        [&[(0, 0, 10)], NO_POP, NO_POP],
        [&[(0, 0, 100.0)], NONE, NONE],
        [&[(0, 0, 100.0)], NONE, NONE],
    );
    assert_eq!(s.get_global_eq(), 0.0);
    assert_eq!(s.get_global_hq(), 0.0);
}

/// Behaviour: the global EQ is the population-weighted sum of the tract grades over the whole
/// map: 10 people at grade 100 and 30 people at grade 40 give (1000 + 1200) / 40 = 55. Why: the
/// original sums population times grade over every tract and wealth level, then divides by the
/// city population.
#[test]
fn global_eq_is_weighted_by_population() {
    let s = quality_sim(
        4,
        40,
        [&[(0, 0, 10)], &[(1, 1, 30)], NO_POP],
        [&[(0, 0, 100.0)], &[(1, 1, 40.0)], NONE],
        [NONE, NONE, NONE],
    );
    assert_exact(s.get_global_eq(), 55.0);
}

/// Behaviour: the global HQ reads the health grids, not the education ones. Why: the original has
/// the same loop for both with the HQ grids at the other field offsets.
#[test]
fn global_hq_reads_the_health_grids() {
    let s = quality_sim(
        2,
        10,
        [&[(0, 0, 10)], NO_POP, NO_POP],
        [&[(0, 0, 90.0)], NONE, NONE],
        [&[(0, 0, 20.0)], NONE, NONE],
    );
    assert_exact(s.get_global_hq(), 20.0);
    assert_exact(s.get_global_eq(), 90.0);
}

/// Behaviour: the divisor of the global average is the simulator's population counter, not the sum
/// of the population grids. Why: the original divides by `GetPopulation()`; a counter of 80 over a
/// grid weight of 40 halves the result.
#[test]
fn global_eq_divides_by_the_population_counter() {
    let s = quality_sim(
        4,
        80,
        [&[(0, 0, 10)], &[(1, 1, 30)], NO_POP],
        [&[(0, 0, 100.0)], &[(1, 1, 40.0)], NONE],
        [NONE, NONE, NONE],
    );
    assert_exact(s.get_global_eq(), 27.5);
}

/// Behaviour: all three wealth levels of a tract count in the global average. Why: the original adds
/// the product for each of the three population and grade grids.
#[test]
fn global_eq_counts_all_three_wealth_levels() {
    let s = quality_sim(
        2,
        60,
        [&[(1, 1, 10)], &[(1, 1, 20)], &[(1, 1, 30)]],
        [&[(1, 1, 10.0)], &[(1, 1, 20.0)], &[(1, 1, 30.0)]],
        [NONE, NONE, NONE],
    );
    assert_exact(s.get_global_eq(), (100.0 + 400.0 + 900.0) / 60.0);
}

/// Behaviour: a cell's EQ is the weighted grade of the tract that contains the cell: cells
/// (4..7, 8..11) all belong to tract (1, 2). Why: the original divides the cell coordinates by the
/// tract size and averages the three wealth levels of that tract by population.
#[test]
fn cell_eq_is_the_tract_quotient() {
    let s = quality_sim(
        4,
        20,
        [&[(1, 2, 10)], &[(1, 2, 10)], NO_POP],
        [&[(1, 2, 60.0)], &[(1, 2, 80.0)], NONE],
        [NONE, NONE, NONE],
    );
    for (x, z) in [(4, 8), (5, 9), (7, 11)] {
        assert_exact(s.get_cell_eq(x, z), 70.0);
    }
    assert_eq!(s.get_cell_eq(8, 8), 0.0, "the next tract is empty");
    assert_eq!(s.get_cell_eq(3, 8), 0.0, "the previous tract is empty");
}

/// Behaviour: a tract with no residents has quotient 0 even when its grids hold values. Why: the
/// original answers 0 when the three population counts of the tract add up to 0, avoiding a
/// division by zero.
#[test]
fn cell_quotient_of_an_empty_tract_is_zero() {
    let s = quality_sim(2, 5, [NO_POP, NO_POP, NO_POP], [&[(0, 0, 75.0)], NONE, NONE], [&[(0, 0, 75.0)], NONE, NONE]);
    assert_eq!(s.get_cell_eq(1, 1), 0.0);
    assert_eq!(s.get_cell_hq(1, 1), 0.0);
}

/// Behaviour: the cell HQ uses the health grids. Why: the original has a separate method for HQ
/// that reads the other three grids with the same population weights.
#[test]
fn cell_hq_reads_the_health_grids() {
    let s = quality_sim(
        2,
        10,
        [&[(0, 0, 10)], NO_POP, NO_POP],
        [&[(0, 0, 11.0)], NONE, NONE],
        [&[(0, 0, 22.0)], NONE, NONE],
    );
    assert_exact(s.get_cell_hq(2, 3), 22.0);
    assert_exact(s.get_cell_eq(2, 3), 11.0);
}

/// Behaviour: the quotient weights wealth levels by their population: 30 people at grade 20 and
/// 10 people at grade 100 average to 40. Why: weights are the three population counts of the tract.
#[test]
fn tract_quotient_weights_wealth_levels() {
    let s = quality_sim(
        2,
        40,
        [&[(0, 0, 30)], &[(0, 0, 10)], NO_POP],
        [&[(0, 0, 20.0)], &[(0, 0, 100.0)], NONE],
        [NONE, NONE, NONE],
    );
    assert_exact(s.get_cell_eq(0, 0), 40.0);
}

/// Behaviour: the EQ of a cell by wealth is the raw grade of that wealth level at the cell's tract,
/// whatever the population. Why: the original indexes the grade grids by wealth minus one and reads
/// the tract value directly.
#[test]
fn cell_eq_by_wealth_reads_that_wealth_grid() {
    let s = quality_sim(
        4,
        0,
        [NO_POP, NO_POP, NO_POP],
        [&[(1, 2, 11.0)], &[(1, 2, 22.0)], &[(1, 2, 33.0)]],
        [&[(1, 2, 44.0)], &[(1, 2, 55.0)], &[(1, 2, 66.0)]],
    );
    assert_eq!(s.get_cell_eq_by_wealth(5, 9, w(1)), 11.0);
    assert_eq!(s.get_cell_eq_by_wealth(5, 9, w(2)), 22.0);
    assert_eq!(s.get_cell_eq_by_wealth(5, 9, w(3)), 33.0);
    assert_eq!(s.get_cell_hq_by_wealth(5, 9, w(1)), 44.0);
    assert_eq!(s.get_cell_hq_by_wealth(5, 9, w(2)), 55.0);
    assert_eq!(s.get_cell_hq_by_wealth(5, 9, w(3)), 66.0);
}

/// Behaviour: the by-wealth lookup is per tract: a cell one tract over sees a different value.
/// Why: the cell is divided by the tract size before the grid is read.
#[test]
fn cell_eq_by_wealth_follows_the_tract() {
    let s = quality_sim(4, 0, [NO_POP, NO_POP, NO_POP], [&[(1, 2, 11.0), (0, 2, 7.0)], NONE, NONE], [NONE, NONE, NONE]);
    assert_eq!(s.get_cell_eq_by_wealth(4, 8, w(1)), 11.0);
    assert_eq!(s.get_cell_eq_by_wealth(3, 8, w(1)), 7.0);
    assert_eq!(s.get_cell_eq_by_wealth(8, 8, w(1)), 0.0);
}

fn coords(s: &ResidentialSimulator, hq: bool) -> (bool, [u32; 4], f32, f32) {
    let (mut a, mut b, mut c, mut d) = (9, 9, 9, 9);
    let (mut lo, mut hi) = (9.0, 9.0);
    let r = if hq {
        s.get_hq_min_and_max_cell_coords(&mut a, &mut b, &mut c, &mut d, &mut lo, &mut hi)
    } else {
        s.get_eq_min_and_max_cell_coords(&mut a, &mut b, &mut c, &mut d, &mut lo, &mut hi)
    };
    (r, [a, b, c, d], lo, hi)
}

/// Behaviour: with no population the search answers false and reports zero coordinates and values.
/// Why: the original zeroes all six outputs and returns false when the population is 0.
#[test]
fn best_and_worst_tract_in_an_empty_city() {
    let s = quality_sim(2, 0, [NO_POP, NO_POP, NO_POP], [NONE, NONE, NONE], [NONE, NONE, NONE]);
    assert_eq!(coords(&s, false), (false, [0, 0, 0, 0], 0.0, 0.0));
    assert_eq!(coords(&s, true), (false, [0, 0, 0, 0], 0.0, 0.0));
}

/// Behaviour: the worst and best tracts are reported by the centre cell of the tract: tract
/// (0, 0) at grade 10 gives cell (2, 2) and tract (2, 3) at grade 80 gives cell (10, 14). Why: the
/// original returns tract size times the index plus half the tract size.
#[test]
fn best_and_worst_tract_report_centre_cells() {
    let s = quality_sim(
        4,
        10,
        [&[(0, 0, 5), (2, 3, 5)], NO_POP, NO_POP],
        [&[(0, 0, 10.0), (2, 3, 80.0)], NONE, NONE],
        [NONE, NONE, NONE],
    );
    assert_eq!(coords(&s, false), (true, [2, 2, 10, 14], 10.0, 80.0));
}

/// Behaviour: tracts with nobody living in them are ignored by the search, even when their grade
/// is lower than every populated tract. Why: the original skips a tract when all three population
/// counts are 0.
#[test]
fn best_and_worst_tract_skip_empty_tracts() {
    let s = quality_sim(
        2,
        10,
        [&[(1, 1, 10)], NO_POP, NO_POP],
        [&[(0, 0, 1.0), (1, 1, 50.0)], NONE, NONE],
        [NONE, NONE, NONE],
    );
    assert_eq!(coords(&s, false), (true, [6, 6, 6, 6], 50.0, 50.0));
}

/// Behaviour: a populated tract with grade 0 is the worst one, not skipped. Why: the original
/// decides on the population, not on the grade, so grade 0 beats the starting bound of 200.
#[test]
fn best_and_worst_tract_include_a_zero_grade() {
    let s = quality_sim(
        4,
        10,
        [&[(0, 0, 5), (3, 3, 5)], NO_POP, NO_POP],
        [&[(0, 0, 50.0)], NONE, NONE],
        [NONE, NONE, NONE],
    );
    assert_eq!(coords(&s, false), (true, [14, 14, 2, 2], 0.0, 50.0));
}

/// Behaviour: when two tracts share the lowest grade, the first one found while scanning x then z
/// is kept. Why: the original replaces the minimum only when the new value is strictly lower.
#[test]
fn best_and_worst_tract_keep_the_first_of_a_tie() {
    let s = quality_sim(
        4,
        20,
        [&[(0, 1, 10), (1, 0, 10)], NO_POP, NO_POP],
        [&[(0, 1, 30.0), (1, 0, 30.0)], NONE, NONE],
        [NONE, NONE, NONE],
    );
    assert_eq!(coords(&s, false), (true, [2, 6, 2, 6], 30.0, 30.0));
}

/// Behaviour: the HQ search reads the health grids. Why: the original has a twin of the search
/// that uses the HQ grids.
#[test]
fn best_and_worst_tract_for_hq_use_the_health_grids() {
    let s = quality_sim(
        4,
        10,
        [&[(0, 0, 5), (1, 1, 5)], NO_POP, NO_POP],
        [&[(0, 0, 99.0), (1, 1, 1.0)], NONE, NONE],
        [&[(0, 0, 10.0), (1, 1, 70.0)], NONE, NONE],
    );
    assert_eq!(coords(&s, true), (true, [2, 2, 6, 6], 10.0, 70.0));
    assert_eq!(coords(&s, false), (true, [6, 6, 2, 2], 1.0, 99.0));
}

/// Behaviour: the search decides on the population counter: with a counter of 0 it reports nothing
/// even if the grids have residents. Why: the original tests `GetPopulation() == 0` first.
#[test]
fn best_and_worst_tract_follow_the_population_counter() {
    let s = quality_sim(2, 0, [&[(0, 0, 5)], NO_POP, NO_POP], [&[(0, 0, 10.0)], NONE, NONE], [NONE, NONE, NONE]);
    assert!(!coords(&s, false).0);
}

// ---- life expectancy and workforce ----

/// Behaviour: life expectancy follows the default curve (0..200 maps to 0..200), truncated to a
/// whole number: HQ 120 gives 120 and HQ 120.9 gives 120. Why: the original builds the curve from
/// (0,0),(200,200) and converts the output to an unsigned byte.
#[test]
fn life_expectancy_follows_the_default_curve() {
    let _rm = install_tuning();
    let s = quality_sim(2, 10, [&[(0, 0, 10)], NO_POP, NO_POP], [NONE, NONE, NONE], [&[(0, 0, 120.0)], NONE, NONE]);
    assert_eq!(s.get_cell_life_expectancy(1, 1), 120);
    assert_eq!(s.get_global_le(), 120);
    s.hq_grids[0].borrow().as_ref().unwrap().set_tract_value(0, 0, 120.9);
    assert_eq!(s.get_cell_life_expectancy(1, 1), 120);
}

/// Behaviour: the exemplar's curve replaces the default one: a curve (0,0),(200,100) halves the
/// health quotient. Why: the original loads the curve points from the tunables property after
/// the built-in ones.
#[test]
fn life_expectancy_uses_the_exemplar_curve() {
    let rm = install_tuning();
    rm.set_f32s(PROP_LIFE_EXPECTANCY_CURVE, &[0.0, 0.0, 200.0, 100.0]);
    let s = quality_sim(2, 10, [&[(0, 0, 10)], NO_POP, NO_POP], [NONE, NONE, NONE], [&[(0, 0, 100.0)], NONE, NONE]);
    assert_eq!(s.get_cell_life_expectancy(0, 0), 50);
    assert_eq!(s.get_global_le(), 50);
}

/// Behaviour: with no tunables exemplar, life expectancy and workforce are all 0. Why: the
/// original returns 0 as soon as the exemplar lookup fails.
#[test]
fn life_expectancy_and_workforce_need_the_exemplar() {
    let _rm = install_without_tuning();
    let s = quality_sim(2, 10, [&[(0, 0, 10)], NO_POP, NO_POP], [NONE, NONE, NONE], [&[(0, 0, 100.0)], NONE, NONE]);
    assert_eq!(s.get_cell_life_expectancy(0, 0), 0);
    assert_eq!(s.get_global_le(), 0);
    assert_eq!(s.get_cell_workforce_percent(0, 0), 0.0);
    assert_eq!(s.get_global_workforce_percent(), 0.0);
}

/// Behaviour: an empty city has life expectancy 0 (no health quotient). Why: the global HQ is 0
/// without population and the default curve maps 0 to 0.
#[test]
fn life_expectancy_of_an_empty_city_is_zero() {
    let _rm = install_tuning();
    let s = quality_sim(2, 0, [NO_POP, NO_POP, NO_POP], [NONE, NONE, NONE], [NONE, NONE, NONE]);
    assert_eq!(s.get_global_le(), 0);
    assert_eq!(s.get_cell_life_expectancy(0, 0), 0);
}

/// Behaviour: the exemplar's workforce curve maps the life expectancy to a fraction: a curve
/// (0,0),(100,80) at life expectancy 50 gives 40%, reported as 0.4. Why: the original feeds the
/// life expectancy into the workforce curve and scales the output by 0.01.
#[test]
fn workforce_uses_the_exemplar_curve() {
    let rm = install_tuning();
    rm.set_f32s(PROP_WORKFORCE_CURVE, &[0.0, 0.0, 100.0, 80.0]);
    let s = quality_sim(2, 10, [&[(0, 0, 10)], NO_POP, NO_POP], [NONE, NONE, NONE], [&[(0, 0, 50.0)], NONE, NONE]);
    // The curve's slope is (80 - 0) / (100 - 0) in f32; life expectancy 50 gives (50 - 0) * slope + 0, scaled by 0.01.
    let expected = (50.0f32 * (80.0f32 / 100.0)) * 0.01;
    assert_exact(s.get_cell_workforce_percent(1, 1), expected);
    assert_exact(s.get_global_workforce_percent(), expected);
}

/// Behaviour: the built-in workforce curve reaches 100% at the maximum life expectancy of 200, so a
/// life expectancy of 200 gives a fraction of 1.0 and 100 gives 0.5. Why: the original's built-in
/// curve runs from (0,0) to (200,100): its input is a life expectancy, which tops out at 200, and
/// its output is a percentage.
#[test]
fn built_in_workforce_curve_reaches_full_at_life_expectancy_200() {
    let _rm = install_tuning();
    let s = quality_sim(2, 10, [&[(0, 0, 10)], NO_POP, NO_POP], [NONE, NONE, NONE], [&[(0, 0, 200.0)], NONE, NONE]);
    // At or past the last point the curve returns its last output, 100.
    assert_exact(s.get_cell_workforce_percent(0, 0), 100.0f32 * 0.01);
    assert_exact(s.get_global_workforce_percent(), 100.0f32 * 0.01);
    s.hq_grids[0].borrow().as_ref().unwrap().set_tract_value(0, 0, 100.0);
    // Slope (100 - 0) / (200 - 0) in f32: (100 - 0) * slope + 0, scaled by 0.01.
    assert_exact(s.get_cell_workforce_percent(0, 0), (100.0f32 * (100.0f32 / 200.0)) * 0.01);
}

/// Behaviour: the maximum EQ and HQ of the game are both 200. Why: the original returns the
/// constant 200 for each.
#[test]
fn maximum_quality_is_two_hundred() {
    let s = ResidentialSimulator::new();
    assert_eq!(s.get_max_eq(), 200);
    assert_eq!(s.get_max_hq(), 200);
}
