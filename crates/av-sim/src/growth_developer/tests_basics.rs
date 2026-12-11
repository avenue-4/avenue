//! Constructor state, the small getters, and the pure helpers of the growth developer.
use super::tests_support::*;
use super::*;

/// Behaviour: a new growth developer starts with desirability values of 80, the supply caps 0, 3, 3 and 6, tract size 64 and monopoly use 1. Why: the original's constructor stores exactly these before any tuning is read.
#[test]
fn new_developer_has_the_constructor_values() {
    let d = GrowthDeveloper::new();
    assert_eq!(d.base_desirability.get(), 80);
    assert_eq!(GrowthDeveloperInterface::get_desirability_threshold(&*d), 80);
    assert_eq!(d.decline_threshold(), 80);
    assert_eq!(GrowthDeveloperInterface::get_power_supply_cap(&*d), 0);
    assert_eq!(GrowthDeveloperInterface::get_water_supply_cap(&*d), 3);
    assert_eq!(GrowthDeveloperInterface::get_fire_coverage_cap(&*d), 3);
    assert_eq!(GrowthDeveloperInterface::get_park_cap(&*d), 6);
    assert_eq!(d.tract_size(), 64);
    assert_eq!(GrowthDeveloperInterface::get_monopoly_use(&*d), 1);
    assert_eq!(d.demand_from_population_enabled(), 1);
    assert_eq!(GrowthDeveloperInterface::get_total_capacity(&*d), 0);
}

/// Behaviour: zones 1 to 3 are residential (1), 4 to 6 commercial (2), 7 to 9 industrial (3), any other zone 0. Why: the original indexes a nine-entry table with `zone - 1` compared as unsigned.
#[test]
fn zone_to_type_table() {
    let t = |z| GrowthDeveloper::convert_zone_to_type(ZoneManager_ZoneType(z));
    let got: Vec<i32> = (0..=11).map(t).collect();
    assert_eq!(got, vec![0, 1, 1, 1, 2, 2, 2, 3, 3, 3, 0, 0]);
    assert_eq!(t(15), 0);
    assert_eq!(t(u32::MAX), 0);
}

fn info(type_: i32, purpose: i32, start_category: u32) -> BuildingDevelopmentSimulator_ConstructionProfile {
    let d = GrowthDeveloper::new();
    d.set_type_(type_);
    d.set_purpose(purpose);
    d.set_wealth(2);
    d.set_density_min(1);
    d.set_density_max(3);
    let mut p =
        BuildingDevelopmentSimulator_ConstructionProfile { zone_category: start_category, ..Default::default() };
    d.get_construction_info(&mut p);
    p
}

/// Behaviour: a residential developer builds in zone category 1 and a commercial one in category 4. Why: the original switches on the developer type.
#[test]
fn construction_info_category_of_residential_and_commercial() {
    assert_eq!(info(1, 1, 99).zone_category, 1);
    assert_eq!(info(2, 3, 99).zone_category, 4);
}

/// Behaviour: industrial purposes 5, 6, 7 and 8 build in categories 7, 8, 8 and 8. Why: the original reads a four-entry table at `purpose - 5`.
#[test]
fn construction_info_category_of_industry_follows_the_purpose() {
    let got: Vec<u32> = (5..=8).map(|p| info(3, p, 99).zone_category).collect();
    assert_eq!(got, vec![7, 8, 8, 8]);
}

/// Behaviour: an industrial developer with a purpose outside 5 to 8 leaves the category untouched. Why: the original skips the store when `purpose - 5` is 4 or more as unsigned.
#[test]
fn construction_info_keeps_the_category_for_other_industrial_purposes() {
    assert_eq!(info(3, 4, 99).zone_category, 99);
    assert_eq!(info(3, 9, 99).zone_category, 99);
}

/// Behaviour: an unknown developer type builds in category 0, and wealth, purpose and density bounds are copied. Why: the original's default case stores 0 and then copies the other fields.
#[test]
fn construction_info_copies_wealth_purpose_and_density() {
    let p = info(0, 3, 99);
    assert_eq!(p.zone_category, 0);
    assert_eq!((p.wealth, p.purpose, p.density_min, p.density_max), (2, 3, 1, 3));
}

/// Behaviour: a negative subjective index gives the thresholds (-4, 20). Why: the original returns these constants before reading either list.
#[test]
fn subjective_thresholds_of_a_negative_index() {
    let d = GrowthDeveloper::new();
    *d.subjective_low_mut() = vec![1];
    *d.subjective_high_mut() = vec![2];
    let (mut lo, mut hi) = (0, 0);
    d.get_subjective_thresholds(-1, &mut lo, &mut hi);
    assert_eq!((lo, hi), (-4, 20));
}

/// Behaviour: each subjective list is looked up on its own, and past its end its default applies. Why: the original bounds-checks the low and high vectors separately.
#[test]
fn subjective_thresholds_fall_back_per_list() {
    let d = GrowthDeveloper::new();
    *d.subjective_low_mut() = vec![-1, -2];
    *d.subjective_high_mut() = vec![7];
    let get = |i| {
        let (mut lo, mut hi) = (0, 0);
        d.get_subjective_thresholds(i, &mut lo, &mut hi);
        (lo, hi)
    };
    assert_eq!(get(0), (-1, 7));
    assert_eq!(get(1), (-2, 20));
    assert_eq!(get(2), (-4, 20));
}

/// Behaviour: a density without a stored abandonment threshold reads as 0. Why: the original reads a map with `operator[]`, which inserts a zero value.
#[test]
fn abandonment_threshold_of_an_unknown_density_is_zero() {
    let d = GrowthDeveloper::new();
    assert_eq!(d.get_abandonment_threshold(BuildingOccupant_DensityType(2)), 0.0);
    d.abandonment_thresholds_mut().insert(1, 0.5);
    assert_eq!(d.get_abandonment_threshold(BuildingOccupant_DensityType(1)), 0.5);
}

/// Behaviour: starting a map update only works when no update is running. Why: the original writes state 1 only when the state is 0.
#[test]
fn start_map_update_does_not_restart_a_running_update() {
    let d = GrowthDeveloper::new();
    assert!(d.is_map_update_finished());
    d.start_map_update();
    assert_eq!(d.map_update_state(), 1);
    assert!(!d.is_map_update_finished());
    d.set_map_update_state(9);
    d.start_map_update();
    assert_eq!(d.map_update_state(), 9);
}

/// Behaviour: the growth and decline lists are readable only while the update has not reached state 17. Why: state 17 starts rebuilding the lists, so the original answers `state < 17`.
#[test]
fn lists_are_valid_below_state_seventeen() {
    let d = GrowthDeveloper::new();
    for (state, valid) in [(0, true), (16, true), (17, false), (20, false)] {
        d.set_map_update_state(state);
        assert_eq!(d.growth_and_decline_lists_are_valid(), valid, "state {state}");
    }
}

/// Behaviour: the growth order puts a tract first only when its desirability is strictly higher. Why: the original compares the two signed 16-bit desirability values with `>`.
#[test]
fn compare_desirability_is_a_strict_signed_greater() {
    let g = grid::<i16>(1, 3);
    g.set_tract_value(0, 0, 5);
    g.set_tract_value(1, 0, -5);
    g.set_tract_value(2, 0, 5);
    let data = g.get_grid_data();
    let item = |x| GrowthDeveloper_GrowthItem { x, z: 0, flag: 0 };
    assert!(compare_desirability(&data, &item(0), &item(1)));
    assert!(!compare_desirability(&data, &item(1), &item(0)));
    assert!(!compare_desirability(&data, &item(0), &item(2)));
}

/// Behaviour: the random decline order is a consistent order: a tract never precedes itself and two tracts never precede each other. Why: the original derives each key only from the tract position and the pass's seed, so the sort is stable under repetition.
#[test]
fn compare_randomize_is_a_consistent_order() {
    let items: Vec<_> = (0..6).map(|i| GrowthDeveloper_GrowthItem { x: i, z: 5 - i, flag: 0 }).collect();
    for a in &items {
        assert!(!compare_randomize(0x1234, a, a));
        for b in &items {
            assert!(!(compare_randomize(0x1234, a, b) && compare_randomize(0x1234, b, a)));
        }
    }
}

/// Behaviour: on grids of equal tract size each desirability cell gets its own source cell. Why: the original calls the combine function once per cell when the tract shifts match.
#[test]
fn two_grids_of_equal_shift_combine_cell_by_cell() {
    let dst = grid::<i16>(1, 2);
    let src = grid::<u8>(1, 2);
    src.set_tract_value(0, 1, 7);
    src.set_tract_value(1, 0, 9);
    process_two_grids_with_callback(&*dst, &*src, |o, v: u8| *o += i16::from(v));
    assert_eq!(dst.get_tract_value(0, 1), 7);
    assert_eq!(dst.get_tract_value(1, 0), 9);
    assert_eq!(dst.get_tract_value(1, 1), 0);
}

/// Behaviour: a coarse source tract applies its value to every finer desirability tract it covers. Why: the original spreads one source value over the block of `2^d` by `2^d` targets.
#[test]
fn two_grids_spread_a_coarse_source_over_fine_targets() {
    let dst = grid::<i16>(1, 4);
    let src = grid::<u8>(2, 4);
    src.set_tract_value(1, 0, 5);
    process_two_grids_with_callback(&*dst, &*src, |o, v: u8| *o += i16::from(v));
    for x in 0..4 {
        for z in 0..4 {
            let want = if x >= 2 && z < 2 { 5 } else { 0 };
            assert_eq!(dst.get_tract_value(x, z), want, "({x},{z})");
        }
    }
}

/// Behaviour: a finer source is averaged into each coarse tract, rounding down. Why: the original sums the block and shifts the sum right twice by the shift difference (1+2+3+4 = 10 gives 2).
#[test]
fn two_grids_average_a_fine_source_into_a_coarse_target() {
    let dst = grid::<i16>(2, 2);
    let src = grid::<u8>(1, 2);
    for (x, z, v) in [(0, 0, 1u8), (0, 1, 2), (1, 0, 3), (1, 1, 4)] {
        src.set_tract_value(x, z, v);
    }
    process_two_grids_with_callback(&*dst, &*src, |o, v: u8| *o += i16::from(v));
    assert_eq!(dst.get_tract_value(0, 0), 2);
}

/// Behaviour: a curve's contribution is truncated toward zero before it is added. Why: the original converts the curve output to `int` and adds it to the 16-bit cell.
#[test]
fn add_curve_truncates_toward_zero() {
    let mut out = 10i16;
    add_curve_i16(&mut out, 1, &curve(&[(0.0, 0.0), (10.0, -25.0)]));
    assert_eq!(out, 8);
}

/// Behaviour: adding past the 16-bit range wraps around. Why: the original accumulates into a 16-bit cell with no clamp.
#[test]
fn add_curve_wraps_in_sixteen_bits() {
    let mut out = i16::MAX;
    add_curve_u8(&mut out, 0, &curve(&[(0.0, 1.0)]));
    assert_eq!(out, i16::MIN);
}
