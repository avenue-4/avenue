//! The hotspot list, the hotspot and cell queries and the rounding of the flammability simulator.
use super::*;
use ::av_lib::sim_grid::SimGridCity;

/// A square city of 8 by 8 cells, 16 m wide each.
struct City8;
impl SimGridCity for City8 {
    fn cell_count_x(&self) -> i32 {
        8
    }
    fn cell_count_z(&self) -> i32 {
        8
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

/// A simulator with the stock tunables (radius 8, minimum count 1) and the given new hotspots.
fn sim_with(new: &[(i32, i32)]) -> Rc<FlammabilitySimulator> {
    let sim = FlammabilitySimulator::new();
    sim.put_hotspot_radius(8);
    sim.put_hotspot_min_count(1);
    *sim.new_hotspots.borrow_mut() = new.iter().map(|&(x, z)| Hotspot { x, z, count: 1 }).collect();
    sim
}

fn list(sim: &FlammabilitySimulator) -> Vec<Hotspot> {
    sim.hotspots.borrow().clone()
}

fn hs(x: i32, z: i32, count: i32) -> Hotspot {
    Hotspot { x, z, count }
}

/// A simulator whose flammability grid has tracts of two cells.
fn sim_with_grid(tract: i32) -> (Rc<FlammabilitySimulator>, Rc<SimGrid<u8>>) {
    let sim = FlammabilitySimulator::new();
    sim.put_cell_count_x(8);
    sim.put_cell_count_z(8);
    let g = SimGrid::<u8>::new();
    g.set_tract_size_on(tract, &City8);
    *sim.flammability_grid.borrow_mut() = Some(g.clone());
    (sim, g)
}

/// Behaviour: with no new hotspots the list stays empty. Why: the list is rebuilt from the cycle's new hotspots only.
#[test]
fn empty_new_list_gives_empty_hotspot_list() {
    let sim = sim_with(&[]);
    sim.compute_hotspot_list();
    assert!(list(&sim).is_empty());
}

/// Behaviour: a lone hotspot is kept as it is when the minimum count is 1. Why: a node is dropped only when its count is below the minimum.
#[test]
fn single_hotspot_is_kept_with_minimum_one() {
    let sim = sim_with(&[(3, 4)]);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(3, 4, 1)]);
}

/// Behaviour: a lone hotspot is dropped when the minimum count is 2. Why: nodes whose count is below the minimum are removed after merging.
#[test]
fn single_hotspot_is_dropped_with_minimum_two() {
    let sim = sim_with(&[(3, 4)]);
    sim.put_hotspot_min_count(2);
    sim.compute_hotspot_list();
    assert!(list(&sim).is_empty());
}

/// Behaviour: two close hotspots merge into one node with the averaged position and count 2. Why: when the sum of the distances is below the radius, the node takes the count-weighted average with integer division.
#[test]
fn two_close_hotspots_merge_with_integer_average() {
    let sim = sim_with(&[(10, 10), (12, 11)]);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(11, 10, 2)]);
}

/// Behaviour: two far hotspots stay separate, in the order they came. Why: a hotspot that matches no node is appended to the list.
#[test]
fn far_hotspots_stay_separate_in_insertion_order() {
    let sim = sim_with(&[(0, 0), (20, 0)]);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(0, 0, 1), hs(20, 0, 1)]);
}

/// Behaviour: a hotspot exactly one radius away does not merge. Why: the merge test is a strict "distance below the radius".
#[test]
fn distance_equal_to_radius_does_not_merge() {
    let sim = sim_with(&[(0, 0), (8, 0)]);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim).len(), 2);
}

/// Behaviour: a hotspot one cell inside the radius merges. Why: distance 7 is below the radius 8.
#[test]
fn distance_just_below_radius_merges() {
    let sim = sim_with(&[(0, 0), (7, 0)]);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(3, 0, 2)]);
}

/// Behaviour: the distance adds the x and z gaps (not the euclidean distance). Why: the original computes the larger minus the smaller on each axis and adds them.
#[test]
fn distance_is_the_sum_of_both_axis_gaps() {
    let merged = sim_with(&[(0, 0), (4, 3)]);
    merged.compute_hotspot_list();
    assert_eq!(list(&merged).len(), 1);
    let apart = sim_with(&[(0, 0), (4, 4)]);
    apart.compute_hotspot_list();
    assert_eq!(list(&apart).len(), 2);
}

/// Behaviour: the z axis alone also merges and averages. Why: the z average uses the same count-weighted integer division as x.
#[test]
fn merge_averages_the_z_coordinate() {
    let sim = sim_with(&[(0, 0), (0, 7)]);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(0, 3, 2)]);
}

/// Behaviour: a hotspot to the left of the node still measures a positive distance. Why: the original orders each axis pair before subtracting, so the sign does not matter.
#[test]
fn distance_does_not_depend_on_which_side_the_hotspot_is() {
    let sim = sim_with(&[(10, 10), (7, 10)]);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(8, 10, 2)]);
}

/// Behaviour: the new hotspot merges into the first node that is close enough. Why: the original walks the list from the front and stops at the first match.
#[test]
fn merges_into_the_first_matching_node() {
    let sim = sim_with(&[(0, 0), (10, 0), (5, 0)]);
    sim.compute_hotspot_list();
    // (5,0) is 5 from the first node and 5 from the second: the first wins.
    assert_eq!(list(&sim), vec![hs(2, 0, 2), hs(10, 0, 1)]);
}

/// Behaviour: later merges weigh the node by its count. Why: the new position is (old * count + new) / (count + 1).
#[test]
fn later_merges_weigh_by_count() {
    let sim = sim_with(&[(0, 0), (1, 0), (2, 0)]);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(0, 0, 3)]);
}

/// Behaviour: a larger weight pulls the average toward the old position. Why: with count 3 at x 6, a new hotspot at x 9 gives (6 * 3 + 9) / 4 = 6.
#[test]
fn weighted_average_truncates_toward_the_old_position() {
    let sim = sim_with(&[(6, 0), (6, 0), (6, 0), (9, 0)]);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(6, 0, 4)]);
}

/// Behaviour: only clusters of at least the minimum count survive. Why: after merging, every node below the minimum is deleted and the others keep their order.
#[test]
fn minimum_count_keeps_only_the_clusters() {
    let sim = sim_with(&[(0, 0), (1, 0), (2, 0), (30, 30), (50, 0), (51, 0), (52, 0)]);
    sim.put_hotspot_min_count(3);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(0, 0, 3), hs(50, 0, 3)]);
}

/// Behaviour: a radius of 0 never merges, even identical positions. Why: the distance is never below 0.
#[test]
fn radius_zero_never_merges() {
    let sim = sim_with(&[(5, 5), (5, 5)]);
    sim.put_hotspot_radius(0);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(5, 5, 1), hs(5, 5, 1)]);
}

/// Behaviour: a radius of 1 merges identical positions only. Why: the distance 0 is below 1 and any gap of 1 is not.
#[test]
fn radius_one_merges_only_identical_cells() {
    let sim = sim_with(&[(5, 5), (5, 5), (6, 5)]);
    sim.put_hotspot_radius(1);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(5, 5, 2), hs(6, 5, 1)]);
}

/// Behaviour: recomputing does not accumulate nodes of the previous call. Why: the list is cleared at the start of every computation.
#[test]
fn recomputing_clears_the_previous_list() {
    let sim = sim_with(&[(0, 0), (30, 30)]);
    sim.compute_hotspot_list();
    sim.compute_hotspot_list();
    assert_eq!(list(&sim), vec![hs(0, 0, 1), hs(30, 30, 1)]);
}

/// Behaviour: computing the list leaves the cycle's new hotspots alone. Why: the end of the cycle clears them separately, after the list is built.
#[test]
fn compute_does_not_touch_the_new_hotspots() {
    let sim = sim_with(&[(0, 0), (1, 1)]);
    sim.compute_hotspot_list();
    assert_eq!(sim.new_hotspots.borrow().len(), 2);
}

/// Behaviour: a negative radius never merges. Why: no distance is below a negative number.
#[test]
fn negative_radius_never_merges() {
    let sim = sim_with(&[(0, 0), (0, 0)]);
    sim.put_hotspot_radius(-3);
    sim.compute_hotspot_list();
    assert_eq!(list(&sim).len(), 2);
}

/// Behaviour: without hotspots the query answers false and leaves the outputs alone. Why: the original returns 0 before touching them when the list is empty.
#[test]
fn hotspot_query_with_empty_list_is_false() {
    let (sim, _g) = sim_with_grid(2);
    let (mut v, mut x, mut z) = (7u8, 7i32, 7i32);
    assert!(!sim.get_flammability_hotspot(Some(&mut v), Some(&mut x), Some(&mut z)));
    assert_eq!((v, x, z), (7, 7, 7));
}

/// Behaviour: the hotspot with the largest count is reported, with its tract value and the position in cells. Why: the original keeps the node with the highest count and multiplies its tract position by the tract size.
#[test]
fn hotspot_query_picks_the_largest_count() {
    let (sim, g) = sim_with_grid(2);
    g.set_tract_value(1, 1, 11);
    g.set_tract_value(2, 3, 77);
    g.set_tract_value(3, 3, 33);
    *sim.hotspots.borrow_mut() = vec![hs(1, 1, 3), hs(2, 3, 5), hs(3, 3, 4)];
    let (mut v, mut x, mut z) = (0u8, 0i32, 0i32);
    assert!(sim.get_flammability_hotspot(Some(&mut v), Some(&mut x), Some(&mut z)));
    assert_eq!((v, x, z), (77, 4, 6));
}

/// Behaviour: on equal counts the first node wins. Why: the original replaces the best only when the count is strictly greater.
#[test]
fn hotspot_query_first_wins_ties() {
    let (sim, g) = sim_with_grid(2);
    g.set_tract_value(1, 0, 10);
    g.set_tract_value(2, 0, 20);
    *sim.hotspots.borrow_mut() = vec![hs(1, 0, 5), hs(2, 0, 5)];
    let mut v = 0u8;
    assert!(sim.get_flammability_hotspot(Some(&mut v), None, None));
    assert_eq!(v, 10);
}

/// Behaviour: when the best hotspot's tract is not flammable the query is false. Why: a zero tract value returns 0 even if other nodes are flammable.
#[test]
fn hotspot_query_with_zero_tract_value_is_false() {
    let (sim, g) = sim_with_grid(2);
    g.set_tract_value(1, 0, 99);
    *sim.hotspots.borrow_mut() = vec![hs(1, 0, 2), hs(2, 0, 9)];
    let mut v = 5u8;
    assert!(!sim.get_flammability_hotspot(Some(&mut v), None, None));
    assert_eq!(v, 5);
}

/// Behaviour: the outputs are optional. Why: the original tests each output pointer before writing.
#[test]
fn hotspot_query_accepts_missing_outputs() {
    let (sim, g) = sim_with_grid(2);
    g.set_tract_value(0, 0, 4);
    *sim.hotspots.borrow_mut() = vec![hs(0, 0, 1)];
    assert!(sim.get_flammability_hotspot(None, None, None));
}

/// Behaviour: only the requested position outputs are written, scaled by the tract size. Why: x and z are the tract position times the tract size.
#[test]
fn hotspot_query_scales_position_by_tract_size() {
    let (sim, g) = sim_with_grid(1);
    g.set_tract_value(3, 5, 8);
    *sim.hotspots.borrow_mut() = vec![hs(3, 5, 1)];
    let (mut x, mut z) = (0i32, 0i32);
    assert!(sim.get_flammability_hotspot(None, Some(&mut x), Some(&mut z)));
    assert_eq!((x, z), (3, 5));
}

/// Behaviour: a cell with a non-zero flammability is flammable. Why: the check reads the grid cell and compares with 0.
#[test]
fn cell_with_flammability_is_flammable() {
    let (sim, g) = sim_with_grid(1);
    g.set_tract_value(3, 4, 10);
    assert!(sim.is_cell_flammable(3, 4));
}

/// Behaviour: a cell without flammability is not flammable. Why: the grid value is 0.
#[test]
fn cell_without_flammability_is_not_flammable() {
    let (sim, _g) = sim_with_grid(1);
    assert!(!sim.is_cell_flammable(3, 4));
}

/// Behaviour: cells outside the city are never flammable. Why: the original tests for a negative coordinate or one at the city size before reading the grid.
#[test]
fn cells_outside_the_city_are_not_flammable() {
    let (sim, g) = sim_with_grid(1);
    g.set_tract_value(7, 7, 10);
    assert!(sim.is_cell_flammable(7, 7));
    assert!(!sim.is_cell_flammable(8, 7));
    assert!(!sim.is_cell_flammable(7, 8));
    assert!(!sim.is_cell_flammable(-1, 0));
    assert!(!sim.is_cell_flammable(0, -1));
}

/// Behaviour: the average is reported as a non-negative integer. Why: it is a byte zero-extended to an int, so 200 stays 200.
#[test]
fn average_is_zero_extended() {
    let sim = FlammabilitySimulator::new();
    assert_eq!(sim.get_average_flammability(), 0);
    sim.put_average_flammability(200);
    assert_eq!(sim.get_average_flammability(), 200);
}

/// Behaviour: the grid accessor hands out the simulator's own grid. Why: the original returns the grid pointer it keeps.
#[test]
fn grid_accessor_returns_the_same_grid() {
    let (sim, g) = sim_with_grid(1);
    let got = sim.get_flammability_grid().expect("a grid");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&g)));
    let none = FlammabilitySimulator::new();
    assert!(none.get_flammability_grid().is_none());
}

/// Behaviour: a raw value is scaled by the multiplier and rounded. Why: the original adds the rounding constant and reads the low bits.
#[test]
fn scaled_raw_scales_and_caps() {
    assert_eq!(scaled_raw(100, 1.0), 100);
    assert_eq!(scaled_raw(100, 1.2), 120);
    assert_eq!(scaled_raw(200, 1.5), 255);
    assert_eq!(scaled_raw(255, 1.0), 255);
    assert_eq!(scaled_raw(0, 3.0), 0);
}

/// Behaviour: halves round to the even neighbour. Why: the add-the-magic-constant trick uses the processor's round to nearest even.
#[test]
fn scaled_raw_rounds_halves_to_even() {
    assert_eq!(scaled_raw(5, 0.5), 2);
    assert_eq!(scaled_raw(7, 0.5), 4);
}

/// Behaviour: a negative multiplier gives 0. Why: the value is floored at 0 before the byte is stored.
#[test]
fn scaled_raw_floors_at_zero() {
    assert_eq!(scaled_raw(50, -1.0), 0);
}
