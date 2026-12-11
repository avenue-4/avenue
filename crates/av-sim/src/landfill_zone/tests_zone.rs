//! Tests of the landfill zone's own bookkeeping: heaps created for a region, capacity sums,
//! cell counting, the dezoned flag, heap invalidation and the reference count.
use super::tests_support::{region, zone_with_heaps};
use super::*;

/// Behaviour: a new empty zone has nothing and its cell count needs computing.
/// Why: the constructor zeroes every field and sets the "cell count dirty" flag to 1.
#[test]
fn new_zone_is_empty_with_dirty_cell_count() {
    let z = LandfillZone::new();
    assert!(z.cell_count_dirty);
    assert!(!z.initialized);
    assert!(!z.connected);
    assert!(z.heaps.is_empty());
    assert_eq!(z.heap_count, 0);
    assert!(z.region.is_none());
}

/// Behaviour: a zone made from a region has one valid empty heap per (x, z) step of the rectangle.
/// Why: the constructor sizes the heap grid as x2 - x1 by y2 - y1 and creates the heaps with z in the outer loop.
#[test]
fn new_with_region_creates_valid_heaps_row_by_row() {
    let z = LandfillZone::new_with_region(&region(10, 20, 13, 22, &[]));
    assert_eq!((z.heaps_x, z.heaps_z, z.heap_count), (3, 2, 6));
    assert_eq!(z.heaps.len(), 6);
    let coords: Vec<(u32, u32)> = z.heaps.iter().map(|h| (h.x, h.z)).collect();
    assert_eq!(coords, vec![(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)]);
    assert!(z.heaps.iter().all(|h| h.valid && !h.full && h.garbage == 0 && h.capacity == 0));
    assert!(z.cell_count_dirty);
}

/// Behaviour: heap coordinates start at zero whatever the region's origin.
/// Why: the original numbers the heaps from the loop counters, not from the city coordinates.
#[test]
fn heap_coordinates_do_not_depend_on_the_region_origin() {
    let z = LandfillZone::new_with_region(&region(-4, -6, -2, -3, &[]));
    assert_eq!((z.heaps_x, z.heaps_z), (2, 3));
    assert_eq!(z.heaps[0].x, 0);
    assert_eq!(z.heaps[0].z, 0);
    assert_eq!((z.heaps[5].x, z.heaps[5].z), (1, 2));
}

/// Behaviour: a region with no extent creates no heaps.
/// Why: the original stops when the heap count is not positive.
#[test]
fn degenerate_region_creates_no_heaps() {
    let z = LandfillZone::new_with_region(&CellRegion::<i32>::default());
    assert_eq!(z.heap_count, 0);
    assert!(z.heaps.is_empty());
    let z = LandfillZone::new_with_region(&region(2, 0, 2, 4, &[]));
    assert_eq!(z.heap_count, 0);
    assert!(z.heaps.is_empty());
}

/// Behaviour: a copy of the region is kept, not shared.
/// Why: the original copies the rectangle and the cell map into a newly allocated region.
#[test]
fn zone_keeps_its_own_copy_of_the_region() {
    let mut r = region(0, 0, 2, 2, &[(1, 1)]);
    let z = LandfillZone::new_with_region(&r);
    r.rows[1][0] = 0;
    assert!(z.region.as_ref().unwrap().is_cell_set(1, 1));
}

/// Behaviour: the number of valid heaps counts the heaps still flagged valid.
/// Why: the original sums the valid byte of every heap.
#[test]
fn valid_heap_count_follows_the_flags() {
    let mut z = LandfillZone::new_with_region(&region(0, 0, 3, 3, &[]));
    assert_eq!(z.get_num_valid_heaps(), 9);
    z.heaps[2].valid = false;
    z.heaps[7].valid = false;
    assert_eq!(z.get_num_valid_heaps(), 7);
    assert_eq!(LandfillZone::new().get_num_valid_heaps(), 0);
}

/// Behaviour: capacity per heap is 0 when no heap is valid, without asking the pollution simulator.
/// Why: the original returns 0 for any heap count that is not positive before doing anything else.
#[test]
fn heap_capacity_is_zero_without_valid_heaps() {
    let mut z = LandfillZone::new_with_region(&region(0, 0, 3, 3, &[]));
    assert_eq!(z.calculate_garbage_heap_capacity(0), 0);
    assert_eq!(z.calculate_garbage_heap_capacity(-3), 0);
}

/// Behaviour: the capacity report gives free, used and total sums over all heaps.
/// Why: the original adds capacity - garbage to free, garbage to used and capacity to total for every heap.
#[test]
fn capacity_report_sums_all_heaps() {
    let r = region(0, 0, 3, 2, &[]);
    let z = zone_with_heaps(&r, &[(100, 30), (200, 0), (50, 50), (10, 5)]);
    let (mut free, mut used, mut total) = (-1, -1, -1);
    z.get_capacity(&mut free, &mut used, &mut total);
    assert_eq!((free, used, total), (70 + 200 + 5, 85, 360));
}

/// Behaviour: a zone with no heaps reports zero everywhere.
/// Why: the original zeroes the three outputs first and returns when the heap list is empty.
#[test]
fn capacity_report_of_empty_zone_is_zero() {
    let z = LandfillZone::new();
    let (mut free, mut used, mut total) = (9, 9, 9);
    z.get_capacity(&mut free, &mut used, &mut total);
    assert_eq!((free, used, total), (0, 0, 0));
}

/// Behaviour: the available capacity is the free space summed over the heaps.
/// Why: the original adds capacity - garbage for each heap and returns 0 for an empty list.
#[test]
fn available_capacity_is_total_minus_used() {
    let r = region(0, 0, 3, 2, &[]);
    let z = zone_with_heaps(&r, &[(100, 30), (200, 0), (50, 50), (10, 5)]);
    assert_eq!(z.get_available_capacity(), 275);
    assert_eq!(LandfillZone::new().get_available_capacity(), 0);
}

/// Behaviour: an over-full heap makes the available capacity shrink.
/// Why: the sum is plain signed arithmetic, so garbage above capacity subtracts.
#[test]
fn available_capacity_counts_overfull_heaps_negatively() {
    let r = region(0, 0, 2, 1, &[]);
    let z = zone_with_heaps(&r, &[(10, 40)]);
    assert_eq!(z.get_available_capacity(), -30);
}

/// Behaviour: the cell count is the number of set cells in the region, both ends of the rectangle included.
/// Why: the original loops x1..=x2 and y1..=y2 and counts the set bits.
#[test]
fn cell_count_counts_set_cells_inclusively() {
    let r = region(5, 5, 8, 7, &[(5, 5), (8, 7), (6, 6), (7, 5)]);
    let mut z = LandfillZone::new_with_region(&r);
    assert_eq!(z.get_cell_count(), 4);
    assert!(!z.cell_count_dirty);
}

/// Behaviour: the cell count is remembered until it is marked dirty.
/// Why: the original returns the cached number while its dirty flag is 0.
#[test]
fn cell_count_is_cached_until_dirty() {
    let r = region(0, 0, 3, 3, &[(1, 1), (2, 2)]);
    let mut z = LandfillZone::new_with_region(&r);
    assert_eq!(z.get_cell_count(), 2);
    z.region.as_mut().unwrap().rows[0][0] |= 1;
    assert_eq!(z.get_cell_count(), 2);
    z.cell_count_dirty = true;
    assert_eq!(z.get_cell_count(), 3);
}

/// Behaviour: an empty set of cells counts zero, and a reversed rectangle counts zero and clears the dirty flag.
/// Why: the original skips the loops when x1 is above x2 and still clears the flag.
#[test]
fn cell_count_of_empty_and_reversed_regions_is_zero() {
    let mut z = LandfillZone::new_with_region(&region(0, 0, 3, 3, &[]));
    assert_eq!(z.get_cell_count(), 0);
    let mut r = region(0, 0, 3, 3, &[(1, 1)]);
    r.bounds.x1 = 5;
    let mut z2 = LandfillZone::new_with_region(&r);
    assert_eq!(z2.get_cell_count(), 0);
    assert!(!z2.cell_count_dirty);
}

/// Behaviour: the maintenance cost of a region with a reversed rectangle is 0.
/// Why: the original adds up tile costs only for the cells of a non-empty rectangle.
#[test]
fn maintenance_cost_of_reversed_region_is_zero() {
    let mut r = region(0, 0, 3, 3, &[(1, 1)]);
    r.bounds.x1 = 5;
    let z = LandfillZone::new_with_region(&r);
    assert_eq!(z.get_maintenance_cost(), 0);
}

/// Behaviour: a zone with a set cell is not completely dezoned.
/// Why: the original returns false at the first set cell and clears its cached flag.
#[test]
fn zone_with_a_set_cell_is_not_dezoned() {
    let mut z = LandfillZone::new_with_region(&region(0, 0, 3, 3, &[(2, 3)]));
    assert!(!z.is_completely_dezoned());
    assert_eq!(z.completely_dezoned, 0);
}

/// Behaviour: a zone with no set cell is completely dezoned.
/// Why: the original scans every cell, finds none and returns true, leaving its cached flag at 1.
#[test]
fn zone_without_cells_is_dezoned() {
    let mut z = LandfillZone::new_with_region(&region(0, 0, 3, 3, &[]));
    assert!(z.is_completely_dezoned());
    assert_eq!(z.completely_dezoned, 1);
}

/// Behaviour: once reported dezoned, the answer stays true even if a cell is set later.
/// Why: the original returns early whenever its cached flag is set and only a set cell found in a scan clears it.
#[test]
fn dezoned_answer_is_cached() {
    let mut z = LandfillZone::new_with_region(&region(0, 0, 3, 3, &[]));
    assert!(z.is_completely_dezoned());
    z.region.as_mut().unwrap().rows[1][0] |= 1;
    assert!(z.is_completely_dezoned());
}

/// Behaviour: after a "not dezoned" answer the next call scans again and notices the cells are gone.
/// Why: a false answer leaves the cached flag at 0, so the following call rescans.
#[test]
fn not_dezoned_answer_is_rescanned() {
    let mut z = LandfillZone::new_with_region(&region(0, 0, 3, 3, &[(1, 1)]));
    assert!(!z.is_completely_dezoned());
    z.region.as_mut().unwrap().rows[1][0] = 0;
    assert!(z.is_completely_dezoned());
}

/// Behaviour: a reversed rectangle counts as dezoned.
/// Why: the original returns true right after setting its flag when x1 is above x2.
#[test]
fn reversed_region_is_dezoned() {
    let mut r = region(0, 0, 3, 3, &[(1, 1)]);
    r.bounds.x1 = 9;
    let mut z = LandfillZone::new_with_region(&r);
    assert!(z.is_completely_dezoned());
}

fn valid_flags(z: &LandfillZone) -> Vec<bool> {
    z.heaps.iter().map(|h| h.valid).collect()
}

/// Behaviour: invalidating an inner cell clears the heap at the cell and its three lower-left neighbours.
/// Why: the original clears (x, z), (x, z-1), (x-1, z) and (x-1, z-1) relative to the region origin.
#[test]
fn invalidate_inner_cell_clears_four_heaps() {
    let mut z = LandfillZone::new_with_region(&region(10, 20, 14, 24, &[]));
    assert_eq!((z.heaps_x, z.heaps_z), (4, 4));
    z.invalidate_surrounding_heaps(12, 22);
    let cleared: Vec<usize> = (0..16).filter(|&i| !z.heaps[i].valid).collect();
    assert_eq!(cleared, vec![5, 6, 9, 10]);
}

/// Behaviour: invalidating the origin cell clears only its own heap.
/// Why: the neighbours with index -1 are skipped by the original's guards.
#[test]
fn invalidate_origin_clears_one_heap() {
    let mut z = LandfillZone::new_with_region(&region(10, 20, 14, 24, &[]));
    z.invalidate_surrounding_heaps(10, 20);
    let cleared: Vec<usize> = (0..16).filter(|&i| !z.heaps[i].valid).collect();
    assert_eq!(cleared, vec![0]);
}

/// Behaviour: a cell left of the region clears nothing.
/// Why: the original returns at once when the cell's x offset is negative.
#[test]
fn invalidate_left_of_region_does_nothing() {
    let mut z = LandfillZone::new_with_region(&region(10, 20, 14, 24, &[]));
    z.invalidate_surrounding_heaps(9, 22);
    assert!(valid_flags(&z).iter().all(|&v| v));
}

/// Behaviour: a cell above the region (negative z offset) clears nothing.
/// Why: with a negative z offset every guard of the original fails, whatever the x offset.
#[test]
fn invalidate_before_first_row_does_nothing() {
    let mut z = LandfillZone::new_with_region(&region(10, 20, 14, 24, &[]));
    z.invalidate_surrounding_heaps(12, 19);
    assert!(valid_flags(&z).iter().all(|&v| v));
}

/// Behaviour: a cell just past the last column still clears the heaps of the last column.
/// Why: the original's guards for the x-1 heaps use "width >= x offset", so the column to the left of an out-of-range cell is cleared.
#[test]
fn invalidate_just_past_the_last_column_clears_the_last_column() {
    let mut z = LandfillZone::new_with_region(&region(10, 20, 14, 24, &[]));
    z.invalidate_surrounding_heaps(14, 22);
    let cleared: Vec<usize> = (0..16).filter(|&i| !z.heaps[i].valid).collect();
    assert_eq!(cleared, vec![7, 11]);
}

/// Behaviour: a cell far outside the region on the right clears nothing.
/// Why: every guard compares the x offset against the heap width, so offsets beyond it fail all of them.
#[test]
fn invalidate_far_right_does_nothing() {
    let mut z = LandfillZone::new_with_region(&region(10, 20, 14, 24, &[]));
    z.invalidate_surrounding_heaps(30, 22);
    assert!(valid_flags(&z).iter().all(|&v| v));
}

/// Behaviour: adding a reference raises the count and returns it.
/// Why: `AddRef` of the original is a pre-increment.
#[test]
fn add_ref_counts_up() {
    let mut z = LandfillZone::new();
    assert_eq!(z.add_ref(), 1);
    assert_eq!(z.add_ref(), 2);
}

/// Behaviour: the zone answers its own interface and the base interface, and takes a reference for each.
/// Why: the original accepts exactly those two interface ids and adds a reference when it does.
#[test]
fn query_interface_accepts_two_ids() {
    let mut z = LandfillZone::new();
    assert!(z.query_interface(1));
    assert!(z.query_interface(IID_LANDFILL_ZONE));
    assert_eq!(z.ref_count, 2);
    assert!(!z.query_interface(0x1234_5678));
    assert_eq!(z.ref_count, 2);
}

/// Behaviour: messages sent to the zone are accepted and ignored.
/// Why: the original's message handler always returns true.
#[test]
fn do_message_returns_true() {
    assert!(LandfillZone::new().do_message());
}

/// Behaviour: the zone exposes its region's rectangle through the interface other crates use.
/// Why: the lot and zone code asks the zone which cells it covers; a zone without a region has none.
#[test]
fn zone_cell_reports_region_bounds() {
    let z = ZoneCell::new(LandfillZone::new_with_region(&region(1, 2, 5, 6, &[])));
    let b = av_iface::LandfillZoneInterface::region_bounds(&z).unwrap();
    assert_eq!((b.x1, b.y1, b.x2, b.y2), (1, 2, 5, 6));
    let empty = ZoneCell::new(LandfillZone::new());
    assert!(av_iface::LandfillZoneInterface::region_bounds(&empty).is_none());
}

/// Behaviour: the unconnected-marker and heap list are dropped on destroy.
/// Why: the original's destructor releases the zot prop and frees the heap list.
#[test]
fn destroy_frees_heaps() {
    let mut z = LandfillZone::new_with_region(&region(0, 0, 3, 3, &[]));
    z.destroy();
    assert!(z.heaps.is_empty());
    assert!(z.zot.is_none());
}
