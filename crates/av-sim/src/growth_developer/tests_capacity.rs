//! Population capacity bookkeeping: `UpdatePopulationCount` and `UpdateMaxCapacity`.
use super::tests_support::*;
use super::*;
use av_testkit::World;

fn capacity_world() -> World {
    World::builder().building_development_sim(Bds::new(1)).build()
}

fn lot(capacity: i32) -> Lot {
    Lot { capacity, size: (2, 2), rect: (0, 0, 1, 1), location: (0, 0) }
}

fn fine() -> Rc<GrowthDeveloper> {
    let d = developer(1, 4);
    d.set_purpose(1);
    d
}

fn cap(d: &GrowthDeveloper, x: i32, z: i32) -> u16 {
    d.capacity_map.borrow().clone().unwrap().get_tract_value(x, z)
}

/// Behaviour: a new building's capacity is split evenly over the lot's cells and the remainder lands on the lot's location. Why: the original adds `capacity / area` to every cell and `capacity % area` to the location tract.
#[test]
fn capacity_spreads_over_the_lot_cells() {
    let _w = capacity_world();
    let d = fine();
    d.update_population_count(&lot(10), 1, true);
    assert_eq!([cap(&d, 0, 0), cap(&d, 1, 0), cap(&d, 0, 1), cap(&d, 1, 1)], [4, 2, 2, 2]);
    assert_eq!(cap(&d, 2, 0), 0);
    assert_eq!(d.total_capacity(), 10);
}

/// Behaviour: the remainder goes to the lot's location cell, not to the first cell of its rectangle. Why: the original asks the lot for its location after spreading the quotient.
#[test]
fn capacity_remainder_goes_to_the_lot_location() {
    let _w = capacity_world();
    let d = fine();
    let l = Lot { location: (1, 1), ..lot(7) };
    d.update_population_count(&l, 1, true);
    assert_eq!([cap(&d, 0, 0), cap(&d, 1, 1)], [1, 4]);
}

/// Behaviour: on a coarse grid the whole lot accumulates in the one tract. Why: the original shifts each cell coordinate by the capacity map's tract shift.
#[test]
fn capacity_accumulates_in_a_coarse_tract() {
    let _w = capacity_world();
    let d = developer(4, 4);
    d.set_purpose(1);
    d.update_population_count(&lot(10), 1, true);
    assert_eq!(cap(&d, 0, 0), 10);
}

/// Behaviour: demolishing a building takes its capacity back out of the cells and the total. Why: the original negates the capacity when removing and runs the same distribution (division truncates toward zero).
#[test]
fn removing_a_building_reverses_its_capacity() {
    let _w = capacity_world();
    let d = fine();
    d.update_population_count(&lot(10), 1, true);
    d.update_population_count(&lot(10), 1, false);
    assert_eq!([cap(&d, 0, 0), cap(&d, 1, 0), cap(&d, 1, 1)], [0, 0, 0]);
    assert_eq!(d.total_capacity(), 0);
}

/// Behaviour: a cell never goes below zero, yet the city total still drops by the whole capacity. Why: the original clamps each negative cell to 0 and adds the signed capacity to the total unconditionally.
#[test]
fn removal_clamps_cells_at_zero_but_not_the_total() {
    let _w = capacity_world();
    let d = fine();
    d.update_population_count(&lot(10), 1, false);
    assert_eq!([cap(&d, 0, 0), cap(&d, 1, 1)], [0, 0]);
    assert_eq!(d.total_capacity(), -10);
}

/// Behaviour: a building of another purpose does not count for this developer. Why: the original returns before touching the maps when the profile's purpose differs.
#[test]
fn other_purposes_are_ignored() {
    let _w = capacity_world();
    let d = fine();
    d.set_purpose(2);
    d.update_population_count(&lot(10), 1, true);
    assert_eq!((cap(&d, 0, 0), d.total_capacity()), (0, 0));
}

/// Behaviour: only the low 16 bits of the lot's capacity count. Why: the original stores the lot's capacity answer in an unsigned short.
#[test]
fn lot_capacity_is_a_sixteen_bit_value() {
    let _w = capacity_world();
    let d = fine();
    d.update_population_count(&lot(65536 + 8), 1, true);
    assert_eq!(d.total_capacity(), 8);
    assert_eq!(cap(&d, 0, 0), 2);
}

fn max_capacity_world(zones: &[((i32, i32), i32)], per_zone: f32) -> World {
    let bds = Rc::new(Bds { purpose: 1, cap_per_zone: per_zone, multiplier: 1.0, tract: Rc::new(Tracts::default()) });
    World::builder().building_development_sim(bds).zone_manager(Rc::new(Zones(zones.iter().copied().collect()))).build()
}

/// A residential developer wired to the services of the current test world.
fn max_developer(tract: i32) -> Rc<GrowthDeveloper> {
    let d = developer(tract, 4);
    d.set_type_(1);
    *d.zone_manager.borrow_mut() = Some(ctx().zone_manager());
    *d.building_development_sim.borrow_mut() = Some(ctx().building_development_sim());
    d
}

fn max_cap(d: &GrowthDeveloper, x: i32, z: i32) -> u16 {
    d.max_capacity_map.borrow().clone().unwrap().get_tract_value(x, z)
}

fn zoned(d: &GrowthDeveloper, x: i32, z: i32) -> u8 {
    d.zoned_cell_count_map.borrow().clone().unwrap().get_tract_value(x, z)
}

/// Behaviour: a residential tract counts its cells zoned for residences and sums their maximum capacity. Why: the original counts the cells whose zone fits category 1 (zones 1 to 3) and sums `GetMaxCapacity` of those only.
#[test]
fn max_capacity_counts_only_fitting_zones() {
    let _w = max_capacity_world(&[((0, 0), 1), ((1, 0), 2), ((0, 1), 3), ((1, 1), 4)], 10.0);
    let d = max_developer(2);
    d.update_max_capacity(&GridRect { x1: 0, y1: 0, x2: 1, y2: 1 });
    assert_eq!(zoned(&d, 0, 0), 3);
    assert_eq!(max_cap(&d, 0, 0), 60);
}

/// Behaviour: the tract's maximum capacity rounds to the nearest whole number, ties to even. Why: the original adds 12582912.0 to the float sum and stores the low 16 bits of the result.
#[test]
fn max_capacity_rounds_ties_to_even() {
    let w = max_capacity_world(&[((0, 0), 1), ((1, 0), 1)], 2.5);
    let d = max_developer(1);
    d.update_max_capacity(&GridRect { x1: 0, y1: 0, x2: 0, y2: 0 });
    assert_eq!(max_cap(&d, 0, 0), 2);
    drop(w);
    let _second = max_capacity_world(&[((0, 0), 1)], 3.5);
    let d = max_developer(1);
    d.update_max_capacity(&GridRect { x1: 0, y1: 0, x2: 0, y2: 0 });
    assert_eq!(max_cap(&d, 0, 0), 4);
}

/// Behaviour: a rectangle running past the city edge is cut at the last tract. Why: the original replaces an end tract beyond the count with `count - 1`.
#[test]
fn max_capacity_rect_is_clamped_to_the_map_edge() {
    let _w = max_capacity_world(&[((3, 3), 1)], 10.0);
    let d = max_developer(1);
    d.update_max_capacity(&GridRect { x1: 2, y1: 2, x2: 1000, y2: 1000 });
    assert_eq!((zoned(&d, 3, 3), max_cap(&d, 3, 3)), (1, 10));
}

/// Behaviour: a tract that lost all its zoning drops back to zero. Why: the original stores the count and the sum for every tract of the rectangle, even when both are zero.
#[test]
fn max_capacity_of_an_unzoned_tract_is_cleared() {
    let _w = max_capacity_world(&[], 10.0);
    let d = max_developer(2);
    d.zoned_cell_count_map.borrow().as_ref().unwrap().set_tract_value(1, 1, 4);
    d.max_capacity_map.borrow().as_ref().unwrap().set_tract_value(1, 1, 99);
    d.update_max_capacity(&GridRect { x1: 2, y1: 2, x2: 3, y2: 3 });
    assert_eq!((zoned(&d, 1, 1), max_cap(&d, 1, 1)), (0, 0));
}
