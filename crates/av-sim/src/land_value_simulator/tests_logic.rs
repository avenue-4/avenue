//! Tests of the land value computations: the tract iterator, the land and zone scans, the desirability sum, the altitude effect and the walk over two grids of different tract sizes.
use super::*;

fn curve_of(points: &[(f32, f32)]) -> ResponseCurve {
    let pts: Vec<GridPoint<f32>> = points.iter().map(|&(x, y)| GridPoint { x, y }).collect();
    let mut c = ResponseCurve::new();
    c.set_response_curve_data(&pts);
    c
}

// ---- the tract iterator ----

/// Behaviour: a new iterator covers everything and starts before the first tract. Why: the inline constructor sets state 0, position (0, 0), step 1 and the rectangle to the full integer range.
#[test]
fn iterator_starts_unbounded_and_new() {
    let it = TractIterator::new();
    assert_eq!((it.state, it.x, it.z, it.step), (0, 0, 0, 1));
    assert_eq!((it.rect.x1, it.rect.y1, it.rect.x2, it.rect.y2), (i32::MIN, i32::MIN, i32::MAX, i32::MAX));
}

/// Behaviour: the extent of a grid of n by m tracts is the rectangle (0, 0) to (n-1, m-1); a side without tracts gets 0. Why: Init sets the corner to count-1 and replaces it by 0 when the count is not positive.
#[test]
fn iterator_extent_is_count_minus_one() {
    let mut it = TractIterator::new();
    it.set_extent(3, 2);
    assert_eq!((it.rect.x1, it.rect.y1, it.rect.x2, it.rect.y2), (0, 0, 2, 1));
    it.set_extent(0, -5);
    assert_eq!((it.rect.x2, it.rect.y2), (0, 0));
}

/// Behaviour: the first step stays on (0, 0), then the walk goes along x and wraps to the next row. Why: state 0 becomes 1 without moving; after that x advances by the step, and past the right edge x returns to the left edge and z advances.
#[test]
fn iterator_walks_rows_in_order() {
    let mut it = TractIterator::new();
    it.set_extent(3, 2);
    it.reset();
    let mut seen = Vec::new();
    while let Some(p) = it.step() {
        seen.push(p);
    }
    assert_eq!(seen, vec![(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)]);
}

/// Behaviour: with a step of 2 the walk visits every second tract in both directions. Why: x and z advance by the step, and the end test is on the position, not on the count.
#[test]
fn iterator_honours_its_step() {
    let mut it = TractIterator::new();
    it.rect = GridRect { x1: 0, y1: 0, x2: 4, y2: 2 };
    it.step = 2;
    it.reset();
    let mut seen = Vec::new();
    while let Some(p) = it.step() {
        seen.push(p);
    }
    assert_eq!(seen, vec![(0, 0), (2, 0), (4, 0), (0, 2), (2, 2), (4, 2)]);
}

/// Behaviour: once finished, the iterator stays finished until it is reset. Why: state 2 is the end and the step returns nothing from it.
#[test]
fn iterator_stays_finished() {
    let mut it = TractIterator::new();
    it.set_extent(1, 1);
    it.reset();
    assert_eq!(it.step(), Some((0, 0)));
    assert_eq!(it.step(), None);
    assert_eq!(it.state, 2);
    assert_eq!(it.step(), None);
    it.reset();
    assert_eq!(it.step(), Some((0, 0)));
}

/// Behaviour: restarting an iterator whose rectangle does not hold (0, 0) ends it at once. Why: the inline restart marks state 2 when any edge excludes the origin.
#[test]
fn iterator_reset_ends_when_origin_is_outside() {
    for rect in [
        GridRect { x1: 1, y1: 0, x2: 5, y2: 5 },
        GridRect { x1: 0, y1: 1, x2: 5, y2: 5 },
        GridRect { x1: -5, y1: -5, x2: -1, y2: 5 },
        GridRect { x1: -5, y1: -5, x2: 5, y2: -1 },
    ] {
        let mut it = TractIterator::new();
        it.rect = rect;
        it.reset();
        assert_eq!(it.state, 2);
        assert_eq!(it.step(), None);
    }
}

// ---- land and zone scans ----

/// Behaviour: a tract with a negative size has no land and the scan does not look at any vertex. Why: the original returns false before testing anything when the size is below zero.
#[test]
fn land_scan_with_negative_size_checks_nothing() {
    let mut calls = 0;
    assert!(!tract_has_land_with(0, -1, 0, 0, |_, _| {
        calls += 1;
        true
    }));
    assert_eq!(calls, 0);
}

/// Behaviour: the land scan of a tract includes the far edge: a tract of size 2 looks at 3 by 3 vertices. Why: the loops run while the vertex is not past `origin + size`, so both ends are tested.
#[test]
fn land_scan_includes_the_far_vertices() {
    assert!(tract_has_land_with(0, 2, 0, 0, |x, z| (x, z) == (2, 2)));
    assert!(!tract_has_land_with(0, 2, 0, 0, |x, z| (x, z) == (3, 2)));
}

/// Behaviour: a tract of size 0 still tests its one vertex. Why: the negative-size guard is strict, and the loop body runs once for the origin.
#[test]
fn land_scan_of_size_zero_tests_one_vertex() {
    let mut seen = Vec::new();
    assert!(!tract_has_land_with(0, 0, 3, 4, |x, z| {
        seen.push((x, z));
        false
    }));
    assert_eq!(seen, vec![(3, 4)]);
}

/// Behaviour: vertices are visited with x in the outer loop and z in the inner one, and the scan stops at the first land vertex. Why: the original nests the loops that way and returns on the first hit.
#[test]
fn land_scan_order_and_early_exit() {
    let mut seen = Vec::new();
    assert!(!tract_has_land_with(0, 1, 0, 0, |x, z| {
        seen.push((x, z));
        false
    }));
    assert_eq!(seen, vec![(0, 0), (0, 1), (1, 0), (1, 1)]);
    let mut seen = Vec::new();
    assert!(tract_has_land_with(0, 1, 0, 0, |x, z| {
        seen.push((x, z));
        (x, z) == (0, 1)
    }));
    assert_eq!(seen, vec![(0, 0), (0, 1)]);
}

/// Behaviour: the tract index is scaled by the tract shift to find its first vertex. Why: the origin of tract (x, z) is `(x << shift, z << shift)`.
#[test]
fn land_scan_starts_at_the_shifted_origin() {
    let mut seen = Vec::new();
    tract_has_land_with(3, 1, 2, 1, |x, z| {
        seen.push((x, z));
        false
    });
    assert_eq!(seen, vec![(16, 8), (16, 9), (17, 8), (17, 9)]);
}

/// Behaviour: a tract of size 0 or less is never zoned and no cell is read. Why: the zone scan returns false at once when the size is not positive.
#[test]
fn zone_scan_with_no_size_checks_nothing() {
    let mut calls = 0;
    for size in [0, -3] {
        assert!(!tract_is_zoned_with(0, size, 0, 0, |_, _| {
            calls += 1;
            1
        }));
    }
    assert_eq!(calls, 0);
}

/// Behaviour: the zone scan covers the cells of the tract only, `size` by `size`, far edge excluded. Why: unlike the land scan, the loops stop before `origin + size`.
#[test]
fn zone_scan_excludes_the_far_edge() {
    assert!(tract_is_zoned_with(0, 2, 0, 0, |x, z| i32::from((x, z) == (1, 1))));
    assert!(!tract_is_zoned_with(0, 2, 0, 0, |x, z| i32::from((x, z) == (2, 0) || (x, z) == (0, 2))));
}

/// Behaviour: any non-zero zone type zones the tract, and the cells are read x-outer, z-inner. Why: the original tests each cell's zone type against 0 in that loop order.
#[test]
fn zone_scan_order_and_early_exit() {
    let mut seen = Vec::new();
    assert!(tract_is_zoned_with(1, 2, 1, 1, |x, z| {
        seen.push((x, z));
        if (x, z) == (2, 3) { 7 } else { 0 }
    }));
    assert_eq!(seen, vec![(2, 2), (2, 3)]);
}

// ---- desirability ----

/// Behaviour: a developer adds its weight times the desirability to the cell. Why: the cell becomes `(int)(value * weight + cell)`.
#[test]
fn desirability_adds_weighted_value() {
    let mut cell = 100u8;
    add_desirability(&mut cell, 10, &DesirabilityData { weight: 2.0, curve: None });
    assert_eq!(cell, 120);
}

/// Behaviour: the sum is cut toward zero, not rounded. Why: the conversion to int truncates: 100 + 5 * 0.5 = 102.5 gives 102.
#[test]
fn desirability_truncates() {
    let mut cell = 100u8;
    add_desirability(&mut cell, 5, &DesirabilityData { weight: 0.5, curve: None });
    assert_eq!(cell, 102);
}

/// Behaviour: a cell never goes above 255. Why: the original stores 255 whenever the sum is 255 or more.
#[test]
fn desirability_caps_at_255() {
    let mut cell = 200u8;
    add_desirability(&mut cell, 100, &DesirabilityData { weight: 3.0, curve: None });
    assert_eq!(cell, 255);
    let mut cell = 200u8;
    add_desirability(&mut cell, 55, &DesirabilityData { weight: 1.0, curve: None });
    assert_eq!(cell, 255);
    let mut cell = 200u8;
    add_desirability(&mut cell, 54, &DesirabilityData { weight: 1.0, curve: None });
    assert_eq!(cell, 254);
}

/// Behaviour: a cell never goes below 1, even when the sum is zero or negative. Why: the original replaces a result that is not above 0 by 1, so land that is built on keeps a non-zero value.
#[test]
fn desirability_floors_at_one() {
    let mut cell = 10u8;
    add_desirability(&mut cell, -20, &DesirabilityData { weight: 1.0, curve: None });
    assert_eq!(cell, 1);
    let mut cell = 0u8;
    add_desirability(&mut cell, 0, &DesirabilityData { weight: 1.0, curve: None });
    assert_eq!(cell, 1);
}

/// Behaviour: a negative weight lowers the value. Why: the weight is a plain float factor; a developer that is a nuisance subtracts.
#[test]
fn desirability_with_negative_weight_subtracts() {
    let mut cell = 50u8;
    add_desirability(&mut cell, 20, &DesirabilityData { weight: -1.0, curve: None });
    assert_eq!(cell, 30);
}

/// Behaviour: when there is a curve, the desirability goes through it before it is weighted. Why: the original passes the value through the desirability response curve whenever one is loaded.
#[test]
fn desirability_goes_through_the_curve() {
    let curve = curve_of(&[(0.0, 0.0), (64.0, 32.0)]);
    let mut cell = 10u8;
    add_desirability(&mut cell, 16, &DesirabilityData { weight: 1.0, curve: Some(&curve) });
    assert_eq!(cell, 18, "curve(16) = 8");
    let mut cell = 10u8;
    add_desirability(&mut cell, 16, &DesirabilityData { weight: 2.0, curve: Some(&curve) });
    assert_eq!(cell, 26);
}

// ---- the altitude effect ----

fn with_altitudes(min: f32, max: f32, mode: f32, avg: f32) -> Rc<LandValueSimulator> {
    let s = LandValueSimulator::new();
    s.put_min_altitude(min);
    s.put_max_altitude(max);
    s.put_mode_altitude(mode);
    s.put_average_altitude(avg);
    s
}

/// Behaviour: the middle of the effect is the lower of the mode and the average altitude, and the bands are measured from it. Why: `SetupAltitudeEffect` takes `min(mode, average)` and the distances to the minimum and the maximum.
#[test]
fn altitude_effect_middle_is_the_lower_of_mode_and_average() {
    let s = with_altitudes(0.0, 80.0, 30.0, 40.0);
    s.setup_altitude_effect_with(|| panic!("the max height is only needed above 100"));
    assert_eq!(s.altitude_mid(), 30.0);
    assert_eq!(s.altitude_low_range(), 30.0);
    assert_eq!(s.altitude_high_range(), 50.0);
    assert_eq!(s.altitude_high_input(), 100);
    let s = with_altitudes(0.0, 80.0, 50.0, 20.0);
    s.setup_altitude_effect_with(|| panic!("not needed"));
    assert_eq!(s.altitude_mid(), 20.0);
}

/// Behaviour: a band narrower than 1 is widened to 1. Why: the original uses `max(1.0, band)` so the later division is safe.
#[test]
fn altitude_effect_bands_are_at_least_one() {
    let s = with_altitudes(10.0, 10.0, 10.0, 10.0);
    s.setup_altitude_effect_with(|| panic!("not needed"));
    assert_eq!(s.altitude_low_range(), 1.0);
    assert_eq!(s.altitude_high_range(), 1.0);
}

/// Behaviour: an upper band of exactly 100 keeps the input at 100. Why: the stretching only happens when the band is above 100.
#[test]
fn altitude_effect_band_of_one_hundred_is_not_stretched() {
    let s = with_altitudes(0.0, 200.0, 100.0, 100.0);
    s.setup_altitude_effect_with(|| panic!("not needed"));
    assert_eq!(s.altitude_high_range(), 100.0);
    assert_eq!(s.altitude_high_input(), 100);
}

/// Behaviour: a taller upper band raises the curve input above 100 in proportion to how much of the allowed height it uses. Why: the input is `(int)((band - 100) / (maxHeight - 100) * 100 + 100)`: with a band of 200 and a height of 1000 that is 111.
#[test]
fn altitude_effect_stretches_a_tall_band() {
    let s = with_altitudes(0.0, 300.0, 100.0, 120.0);
    s.setup_altitude_effect_with(|| 1000.0);
    assert_eq!(s.altitude_high_range(), 200.0);
    assert_eq!(s.altitude_high_input(), 111);
}

/// Behaviour: the stretched input never goes above 150. Why: the original stores 150 when the computed value is 151 or more, and keeps 150 itself.
#[test]
fn altitude_effect_input_is_capped_at_150() {
    let s = with_altitudes(0.0, 1100.0, 100.0, 100.0);
    s.setup_altitude_effect_with(|| 400.0);
    assert_eq!(s.altitude_high_input(), 150, "(1000-100)/(400-100)*100+100 = 400");
    let s = with_altitudes(0.0, 300.0, 100.0, 100.0);
    s.setup_altitude_effect_with(|| 300.0);
    assert_eq!(s.altitude_high_input(), 150, "(200-100)/(300-100)*100+100 = 150");
}

fn sim_with_effect(curve: &[(f32, f32)], high_input: i32) -> Rc<LandValueSimulator> {
    let s = LandValueSimulator::new();
    s.put_min_altitude(10.0);
    s.put_altitude_mid(60.0);
    s.put_altitude_low_range(50.0);
    s.put_altitude_high_range(200.0);
    s.put_altitude_high_input(high_input);
    *s.altitude_curve.borrow_mut() = Some(curve_of(curve));
    s
}

/// Behaviour: altitudes below the lowest land give no effect, and no curve is needed to say so. Why: the original returns 0 when the minimum is above the altitude, before it reads the curve.
#[test]
fn altitude_below_the_minimum_has_no_effect() {
    let s = LandValueSimulator::new();
    s.put_min_altitude(10.0);
    assert_eq!(s.lookup_altitude_effect(9.5), 0);
}

/// Behaviour: below the middle the effect rises from 0 to 50, linearly. Why: the position is `(altitude - min) * 50 / lowBand`, passed through the curve.
#[test]
fn altitude_effect_below_the_middle_scales_to_fifty() {
    let s = sim_with_effect(&[(0.0, 0.0), (256.0, 256.0)], 100);
    assert_eq!(s.lookup_altitude_effect(10.0), 0);
    assert_eq!(s.lookup_altitude_effect(35.0), 25);
    assert_eq!(s.lookup_altitude_effect(59.0), 49 * 50 / 50);
}

/// Behaviour: from the middle up the position starts at 50 and rises toward the input. Why: the position is `(altitude - mid) * (input - 50) / highBand + 50`: the middle itself is 50, and 100 above it is 75 with input 100 and a band of 200.
#[test]
fn altitude_effect_above_the_middle_starts_at_fifty() {
    let s = sim_with_effect(&[(0.0, 0.0), (256.0, 256.0)], 100);
    assert_eq!(s.lookup_altitude_effect(60.0), 50);
    assert_eq!(s.lookup_altitude_effect(160.0), 75);
    let s = sim_with_effect(&[(0.0, 0.0), (256.0, 256.0)], 150);
    assert_eq!(s.lookup_altitude_effect(160.0), 100);
}

/// Behaviour: the position is cut to a whole number before the curve, and only the low byte of the answer is kept. Why: the original converts to int twice and returns an `unsigned char`: a curve answer of 300 comes back as 44.
#[test]
fn altitude_effect_keeps_the_low_byte() {
    let s = sim_with_effect(&[(0.0, 300.0), (1000.0, 300.0)], 100);
    assert_eq!(s.lookup_altitude_effect(60.0), 0x12c & 0xff);
    let s = sim_with_effect(&[(0.0, 0.0), (256.0, 256.0)], 100);
    assert_eq!(s.lookup_altitude_effect(35.9), 25, "the fractional position is dropped");
}

// ---- two grids ----

fn cells<T: Copy>(rows: &[&[T]]) -> Vec<Vec<Cell<T>>> {
    rows.iter().map(|r| r.iter().map(|&v| Cell::new(v)).collect()).collect()
}

/// Behaviour: with the same tract size the callback sees each cell of A with the matching value of B. Why: the walk is one to one over A's tract counts.
#[test]
fn two_grids_of_equal_shift_pair_cell_by_cell() {
    let a = cells(&[&[10u8, 20], &[30, 40]]);
    let b = cells(&[&[1i16, 2], &[3, 4]]);
    process_two_grids_raw(2, 2, 2, &a, 2, 2, 2, &b, &mut |c, v| *c += u8::try_from(v).unwrap());
    let got: Vec<u8> = a.iter().flatten().map(Cell::get).collect();
    assert_eq!(got, vec![11, 22, 33, 44]);
}

/// Behaviour: when A has smaller tracts than B, every A tract inside a B tract receives that B value. Why: each B tract covers a block of `2^(shiftB - shiftA)` A tracts per side.
#[test]
fn finer_a_gets_each_b_value_over_its_block() {
    let a = cells(&[&[0u8; 4], &[0; 4], &[0; 4], &[0; 4]]);
    let b = cells(&[&[1i16, 2], &[3, 4]]);
    process_two_grids_raw(0, 4, 4, &a, 1, 2, 2, &b, &mut |c, v| *c = u8::try_from(v).unwrap());
    let rows: Vec<Vec<u8>> = a.iter().map(|r| r.iter().map(Cell::get).collect()).collect();
    assert_eq!(rows, vec![vec![1, 1, 2, 2], vec![1, 1, 2, 2], vec![3, 3, 4, 4], vec![3, 3, 4, 4]]);
}

/// Behaviour: when A has bigger tracts than B, the callback gets the average of the B tracts it covers. Why: the block of B values is summed and divided by the number of tracts (a shift by the difference twice).
#[test]
fn coarser_a_gets_the_average_of_its_block() {
    let a = cells(&[&[0u8]]);
    let b = cells(&[&[4i16, 8], &[12, 16]]);
    let mut seen = Vec::new();
    process_two_grids_raw(1, 1, 1, &a, 0, 2, 2, &b, &mut |_, v| seen.push(v));
    assert_eq!(seen, vec![10]);
}
