//! Behaviour of `SimGrid<T>`: tract sizing from the city (vanilla 64/128/256, rectangular and giant maps), cell and
//! tract indexing, averages with their exact integer/float conversions, position conversions, bulk fills, reference
//! counting, and the save format (byte layout, round trips per cell type, rejected and truncated records).

use std::rc::Rc;

use av_iface::{Serializable, SimGridInterface};
use av_lib::sim_grid::{IID_SIM_GRID, SimGridCity};
use av_lib::{SimGrid, SimGridValue};
use av_testkit::ram::RamSegment;

/// A city of `x` by `z` cells, each `w` metres wide.
struct City {
    x: i32,
    z: i32,
    w: f32,
}

impl SimGridCity for City {
    fn cell_count_x(&self) -> i32 {
        self.x
    }
    fn cell_count_z(&self) -> i32 {
        self.z
    }
    fn cell_width_x(&self) -> f32 {
        self.w
    }
    fn cell_width_z(&self) -> f32 {
        self.w
    }
}

/// A grid sized for a `cells_x` by `cells_z` city of 16 m cells with tracts of `tract` cells.
fn grid<T: SimGridValue>(cells_x: i32, cells_z: i32, tract: i32) -> Rc<SimGrid<T>> {
    let g = SimGrid::<T>::new();
    g.set_tract_size_on(tract, &City { x: cells_x, z: cells_z, w: 16.0 });
    g
}

/// Size of the serialized header: version u16, flag u8, class and instance u32, four i32 and four f32.
const HEADER_BYTES: usize = 2 + 1 + 4 + 4 + 4 * 4 + 4 * 4;

// --- Tract sizing -----------------------------------------------------------------------------

/// Vanilla city sizes with tracts of 4 cells: shift 2, counts are cells / 4, widths 4 x 16 m with reciprocals.
#[test]
fn vanilla_city_sizes_give_expected_tract_layout() {
    for cells in [64, 128, 256] {
        let g = grid::<u8>(cells, cells, 4);
        assert_eq!(g.get_tract_size(), 4);
        assert_eq!(g.get_tract_shift(), 2);
        assert_eq!((g.get_tract_count_x(), g.get_tract_count_z()), (cells / 4, cells / 4));
        assert_eq!((g.get_tract_width_x(), g.get_tract_width_z()), (64.0, 64.0));
        assert_eq!((g.get_one_over_tract_width_x(), g.get_one_over_tract_width_z()), (1.0 / 64.0, 1.0 / 64.0));
        assert_eq!(g.get_grid_data().len(), (cells / 4) as usize);
        assert!(g.get_grid_data().iter().all(|row| row.len() == (cells / 4) as usize));
    }
}

/// A rectangular giant map (640 x 384 cells) with 8-cell tracts: 80 x 48 tracts, rows indexed by x.
#[test]
fn rectangular_giant_map_layout() {
    let g = grid::<u16>(640, 384, 8);
    assert_eq!(g.get_tract_shift(), 3);
    assert_eq!((g.get_tract_count_x(), g.get_tract_count_z()), (80, 48));
    let rows = g.get_grid_data();
    assert_eq!(rows.len(), 80);
    assert!(rows.iter().all(|r| r.len() == 48));
}

/// The shift is floor(log2(size)): non-power-of-two sizes round down, sizes below 2 give shift 0.
#[test]
fn tract_shift_is_floor_log2_of_the_size() {
    for (size, shift) in [(1, 0), (2, 1), (3, 1), (4, 2), (5, 2), (7, 2), (8, 3), (15, 3), (16, 4), (32, 5), (1024, 10)]
    {
        let g = grid::<u8>(1024, 1024, size);
        assert_eq!(g.get_tract_shift(), shift, "size {size}");
        assert_eq!(g.get_tract_count_x(), 1024 >> shift, "size {size}");
    }
}

/// A non-power-of-two size keeps the requested size and width but indexes with the rounded-down shift.
#[test]
fn non_power_of_two_tract_size_uses_rounded_shift() {
    let g = grid::<u8>(64, 64, 5);
    assert_eq!((g.get_tract_size(), g.get_tract_shift()), (5, 2));
    assert_eq!(g.get_tract_count_x(), 16);
    assert_eq!(g.get_tract_width_x(), 80.0);
    g.set_tract_value(1, 0, 9);
    assert_eq!(g.get_cell_value(4, 0), 9, "cell 4 falls in tract 1 through the shift of 2");
}

/// Setting the current tract size again changes nothing, not even the cells.
#[test]
fn same_tract_size_is_a_no_op() {
    let g = grid::<i32>(64, 64, 4);
    g.set_tract_value(3, 5, -77);
    g.set_tract_size_on(4, &City { x: 128, z: 128, w: 1.0 });
    assert_eq!(g.get_tract_count_x(), 16, "the new city dimensions were not read");
    assert_eq!(g.get_tract_value(3, 5), -77);
}

/// A new tract size resizes the rows in place: existing tracts keep their [x][z] slot and new tracts start at zero.
#[test]
fn resizing_keeps_existing_slots_and_zero_fills_new_ones() {
    let g = grid::<u8>(64, 64, 4);
    g.set_tract_value(3, 5, 42);
    g.set_tract_value(15, 15, 7);
    g.set_tract_size_on(2, &City { x: 64, z: 64, w: 16.0 });
    assert_eq!((g.get_tract_count_x(), g.get_tract_count_z()), (32, 32));
    assert_eq!(g.get_tract_value(3, 5), 42);
    assert_eq!(g.get_tract_value(15, 15), 7);
    assert_eq!(g.get_tract_value(31, 31), 0);
    assert_eq!(g.get_tract_value(16, 0), 0);
    // Shrinking keeps the tracts that still fit and drops the ones beyond the new counts.
    g.set_tract_value(1, 2, 11);
    g.set_tract_size_on(16, &City { x: 64, z: 64, w: 16.0 });
    assert_eq!(g.get_grid_data().len(), 4);
    assert!(g.get_grid_data().iter().all(|r| r.len() == 4));
    assert_eq!(g.get_tract_value(1, 2), 11);
    assert_eq!(g.get_tract_value(3, 3), 0);
}

// --- Indexing ---------------------------------------------------------------------------------

/// A cell reads the value of the tract that contains it: every cell of a 4x4 tract sees that tract's value.
#[test]
fn cell_value_reads_its_containing_tract() {
    let g = grid::<u8>(64, 64, 4);
    g.set_tract_value(2, 3, 200);
    for x in 8..12 {
        for z in 12..16 {
            assert_eq!(g.get_cell_value(x, z), 200, "cell ({x},{z})");
        }
    }
    assert_eq!(g.get_cell_value(7, 12), 0);
    assert_eq!(g.get_cell_value(8, 16), 0);
}

/// Tract values are independent per [x][z]: x and z are not swapped on rectangular grids.
#[test]
fn tract_values_are_indexed_x_then_z_on_rectangular_grids() {
    let g = grid::<u32>(640, 384, 8);
    g.set_tract_value(79, 0, 1);
    g.set_tract_value(0, 47, 2);
    g.set_tract_value(79, 47, 3);
    assert_eq!(g.get_tract_value(79, 0), 1);
    assert_eq!(g.get_tract_value(0, 47), 2);
    assert_eq!(g.get_cell_value(639, 383), 3);
    assert_eq!(g.get_cell_value(632, 376), 3);
    assert_eq!(g.get_cell_value(631, 383), 0);
}

/// There is no bounds check: a cell past the grid panics instead of reading another tract.
#[test]
#[should_panic(expected = "index out of bounds")]
fn cell_past_the_grid_panics() {
    let g = grid::<u8>(64, 64, 4);
    let _ = g.get_cell_value(64, 0);
}

/// A negative cell is not clamped to 0: it panics.
#[test]
#[should_panic(expected = "index out of bounds")]
fn negative_cell_panics() {
    let g = grid::<u8>(64, 64, 4);
    let _ = g.get_cell_value(-1, 0);
}

/// Bounds are checked unsigned: negative tracts are outside, the count itself is outside, the last tract is inside.
#[test]
fn tract_bounds_check_is_unsigned() {
    let g = grid::<u8>(640, 384, 8);
    assert!(g.tract_is_in_bounds(0, 0));
    assert!(g.tract_is_in_bounds(79, 47));
    assert!(!g.tract_is_in_bounds(80, 0));
    assert!(!g.tract_is_in_bounds(0, 48));
    assert!(!g.tract_is_in_bounds(-1, 0));
    assert!(!g.tract_is_in_bounds(0, i32::MIN));
}

// --- Positions --------------------------------------------------------------------------------

/// World positions map to tracts by truncation toward zero: small negatives land in tract 0, not -1.
#[test]
fn position_to_tract_truncates_toward_zero() {
    let g = grid::<u8>(256, 256, 4);
    let at = |x: f32, z: f32| {
        let (mut tx, mut tz) = (0, 0);
        g.position_to_tract(x, z, &mut tx, &mut tz);
        (tx, tz)
    };
    assert_eq!(at(0.0, 0.0), (0, 0));
    assert_eq!(at(63.9, 64.0), (0, 1));
    assert_eq!(at(4095.0, 1000.0), (63, 15));
    assert_eq!(at(-10.0, -63.0), (0, 0));
    assert_eq!(at(-70.0, -128.0), (-1, -2));
}

/// Tract corners and centres are the tract index (plus one half) times the tract width.
#[test]
fn tract_corner_and_centre_positions() {
    let g = grid::<u8>(640, 384, 8);
    let (mut x, mut z) = (0.0, 0.0);
    g.tract_corner_to_position(2, 3, &mut x, &mut z);
    assert_eq!((x, z), (256.0, 384.0));
    g.tract_center_to_position(2, 3, &mut x, &mut z);
    assert_eq!((x, z), (320.0, 448.0));
    g.tract_center_to_position(79, 47, &mut x, &mut z);
    assert_eq!((x, z), (10_176.0, 6_080.0));
}

/// A tract centre converted back to a tract gives the same tract, over the whole giant map.
#[test]
fn centre_round_trips_to_its_tract() {
    let g = grid::<u8>(640, 384, 8);
    for tx in 0..80 {
        for tz in 0..48 {
            let (mut x, mut z) = (0.0, 0.0);
            g.tract_center_to_position(tx, tz, &mut x, &mut z);
            let (mut bx, mut bz) = (0, 0);
            g.position_to_tract(x, z, &mut bx, &mut bz);
            assert_eq!((bx, bz), (tx, tz));
        }
    }
}

// --- Averages ---------------------------------------------------------------------------------

/// A rectangle inside one tract returns that tract's value unchanged, even a fractional float.
#[test]
fn average_inside_one_tract_is_the_tract_value() {
    let g = grid::<f32>(64, 64, 4);
    g.set_tract_value(1, 1, 0.75);
    assert_eq!(g.get_average_value_in_cell_rect(4, 4, 4, 4), 0.75);
    assert_eq!(g.get_average_value_in_cell_rect(5, 6, 2, 1), 0.75);
}

/// Across tracts every cell adds its tract's value: two cells of 10 and two of 20 average to 15.
#[test]
fn average_across_tracts_weights_by_cells() {
    let g = grid::<u8>(64, 64, 4);
    g.set_tract_value(0, 0, 10);
    g.set_tract_value(1, 0, 20);
    assert_eq!(g.get_average_value_in_cell_rect(2, 0, 4, 1), 15);
    // Three cells of 10 and one of 20: 12.5 truncates to 12.
    assert_eq!(g.get_average_value_in_cell_rect(1, 0, 4, 1), 12);
}

/// Integer averages truncate toward zero, also for negative signed values.
#[test]
fn integer_average_truncates_toward_zero() {
    let g = grid::<i8>(64, 64, 4);
    g.set_tract_value(0, 0, -3);
    g.set_tract_value(1, 0, -4);
    assert_eq!(g.get_average_value_in_cell_rect(0, 0, 8, 1), -3);
    let g = grid::<i16>(64, 64, 4);
    g.set_tract_value(0, 0, 10);
    g.set_tract_value(1, 0, 11);
    assert_eq!(g.get_average_value_in_cell_rect(0, 0, 8, 4), 10);
}

/// Float cells are truncated to integers before they are summed, so a multi-tract float average loses the fractions.
#[test]
fn float_average_truncates_each_cell_before_summing() {
    let g = grid::<f32>(64, 64, 4);
    g.set_tract_value(0, 0, 0.75);
    g.set_tract_value(1, 0, 2.75);
    assert_eq!(g.get_average_value_in_cell_rect(0, 0, 8, 1), 1.0);
    let g = grid::<f64>(64, 64, 4);
    g.set_tract_value(0, 0, -1.5);
    g.set_tract_value(1, 0, 1.5);
    assert_eq!(g.get_average_value_in_cell_rect(0, 0, 8, 1), 0.0);
}

/// u32 averages above i32::MAX convert through 64 bits and come out exact.
#[test]
fn u32_average_above_i32_max_is_exact() {
    let g = grid::<u32>(64, 64, 4);
    g.set_tract_value(0, 0, 4_000_000_000);
    g.set_tract_value(1, 0, 4_000_000_002);
    assert_eq!(g.get_average_value_in_cell_rect(0, 0, 8, 1), 4_000_000_001);
}

/// An empty rectangle spanning a tract edge divides 0 by 0: integers get the x86 "integer indefinite" (i32::MIN), a
/// double gets the negative default NaN.
#[test]
fn empty_rectangle_across_a_tract_edge_is_zero_over_zero() {
    let g = grid::<i32>(64, 64, 4);
    assert_eq!(g.get_average_value_in_cell_rect(4, 4, 0, 0), i32::MIN);
    let g = grid::<f64>(64, 64, 4);
    let avg = g.get_average_value_in_cell_rect(4, 4, 0, 0);
    assert_eq!(avg.to_bits(), 0xfff8_0000_0000_0000);
}

/// An empty rectangle that starts inside a tract takes the single-tract shortcut and returns that tract's value.
#[test]
fn empty_rectangle_inside_a_tract_returns_the_tract() {
    let g = grid::<i32>(64, 64, 4);
    g.set_tract_value(1, 1, 99);
    assert_eq!(g.get_average_value_in_cell_rect(5, 5, 0, 0), 99);
}

/// The tract-rectangle average sums tract values (one per tract) and truncates.
#[test]
fn tract_rectangle_average() {
    let g = grid::<u16>(64, 64, 4);
    for (x, z, v) in [(0, 0, 1), (1, 0, 2), (0, 1, 3), (1, 1, 4)] {
        g.set_tract_value(x, z, v);
    }
    assert_eq!(g.get_average_value_in_tract_rect(0, 0, 2, 2), 2);
    assert_eq!(g.get_average_value_in_tract_rect(1, 0, 1, 2), 3);
    assert_eq!(g.get_average_value_in_tract_rect(1, 1, 1, 1), 4);
}

/// A full-map average on a 1024x1024 giant grid with 1-cell tracts: a 0/2 checkerboard averages to 1.
#[test]
fn giant_full_map_average() {
    let g = grid::<u8>(1024, 1024, 1);
    assert_eq!((g.get_tract_count_x(), g.get_tract_count_z(), g.get_tract_shift()), (1024, 1024, 0));
    for x in 0..1024 {
        for z in 0..1024 {
            g.set_tract_value(x, z, if (x + z) % 2 == 0 { 2 } else { 0 });
        }
    }
    assert_eq!(g.get_average_value_in_cell_rect(0, 0, 1024, 1024), 1);
    assert_eq!(g.get_average_value_in_tract_rect(0, 0, 1024, 1024), 1);
    assert_eq!(g.get_average_value_in_cell_rect(0, 0, 1, 1), 2);
}

// --- Conversions ------------------------------------------------------------------------------

/// The per-type average conversions: 32-bit truncation for the small integers (wrapping into the type), 64-bit for
/// u32, the 2^63 split for u64, and float narrowing for f32.
#[test]
fn from_avg_conversions() {
    assert_eq!(u8::from_avg(255.9), 255);
    assert_eq!(u8::from_avg(256.0), 0);
    assert_eq!(i8::from_avg(-1.9), -1);
    assert_eq!(i16::from_avg(-32_768.5), -32_768);
    assert_eq!(u32::from_avg(4_294_967_295.0), u32::MAX);
    assert_eq!(i32::from_avg(-2.5), -2);
    assert_eq!(u64::from_avg(1.8e19), 18_000_000_000_000_000_000);
    assert_eq!(u64::from_avg(42.9), 42);
    assert_eq!(i64::from_avg(-9.99), -9);
    assert_eq!(f32::from_avg(0.1), 0.1f64 as f32);
    assert_eq!(f64::from_avg(0.1), 0.1);
}

/// The summing conversions: integers widen with their sign, u64 keeps its bits, floats truncate toward zero.
#[test]
fn to_sum_conversions() {
    assert_eq!(200u8.to_sum(), 200);
    assert_eq!((-5i8).to_sum(), -5);
    assert_eq!(u32::MAX.to_sum(), 4_294_967_295);
    assert_eq!(u64::MAX.to_sum(), -1);
    assert_eq!(2.9f32.to_sum(), 2);
    assert_eq!((-2.9f32).to_sum(), -2);
    assert_eq!((-0.5f64).to_sum(), 0);
}

/// Each instantiation carries its own class ID, starting at 0x49b9e602 for u8.
#[test]
fn class_ids_per_cell_type() {
    assert_eq!(SimGrid::<u8>::new().get_gzclsid(), 0x49b9_e602);
    assert_eq!(SimGrid::<i8>::new().get_gzclsid(), 0x49b9_e603);
    assert_eq!(SimGrid::<u16>::new().get_gzclsid(), 0x49b9_e604);
    assert_eq!(SimGrid::<i16>::new().get_gzclsid(), 0x49b9_e605);
    assert_eq!(SimGrid::<u32>::new().get_gzclsid(), 0x49b9_e606);
    assert_eq!(SimGrid::<i32>::new().get_gzclsid(), 0x49b9_e607);
    assert_eq!(SimGrid::<u64>::new().get_gzclsid(), 0x49b9_e608);
    assert_eq!(SimGrid::<i64>::new().get_gzclsid(), 0x49b9_e609);
    assert_eq!(SimGrid::<f32>::new().get_gzclsid(), 0x49b9_e60a);
    assert_eq!(SimGrid::<f64>::new().get_gzclsid(), 0x49b9_e60b);
    assert_eq!(IID_SIM_GRID, 0xc9bd_939a);
}

// --- Bulk operations and lifetime -------------------------------------------------------------

/// `set_tract_values` writes every tract of the grid.
#[test]
fn set_tract_values_fills_the_whole_grid() {
    let g = grid::<i64>(640, 384, 16);
    g.set_tract_values(-123);
    assert!(g.get_grid_data().iter().flatten().all(|c| c.get() == -123));
    assert_eq!(g.get_average_value_in_tract_rect(0, 0, 40, 24), -123);
}

/// `assign_grid_data` deep-copies the rows: later writes to either grid do not show in the other.
#[test]
fn assign_grid_data_is_a_deep_copy() {
    let a = grid::<u8>(64, 64, 4);
    a.set_tract_value(1, 2, 5);
    let b = grid::<u8>(64, 64, 4);
    b.assign_grid_data(&*a);
    assert_eq!(b.get_tract_value(1, 2), 5);
    a.set_tract_value(1, 2, 6);
    b.set_tract_value(0, 0, 9);
    assert_eq!((a.get_tract_value(1, 2), b.get_tract_value(1, 2)), (6, 5));
    assert_eq!(a.get_tract_value(0, 0), 0);
}

/// Init and shutdown drive the initialized flag; the instance ID is stored as given.
#[test]
fn init_shutdown_and_instance_id() {
    let g = SimGrid::<u8>::new();
    assert!(!g.is_initialized());
    assert!(g.init());
    assert!(g.is_initialized());
    assert!(g.shutdown());
    assert!(!g.is_initialized());
    g.set_instance_id(0xdead_beef);
    assert_eq!(g.get_instance_id(), 0xdead_beef);
}

/// The last release (count below 2) shuts the grid down and reports 0; earlier releases only count down.
#[test]
fn last_release_shuts_the_grid_down() {
    let g = SimGrid::<u8>::new();
    g.init();
    assert_eq!(framework::refcount::add_ref(&*g), 1);
    assert_eq!(framework::refcount::add_ref(&*g), 2);
    assert_eq!(framework::refcount::release(&*g), 1);
    assert!(g.is_initialized());
    assert_eq!(framework::refcount::release(&*g), 0);
    assert!(!g.is_initialized());
}

// --- Save format ------------------------------------------------------------------------------

/// The header layout is version 1, the flag byte, class and instance IDs, size, shift, counts and the four widths,
/// little-endian, followed by the cells row by row (x-major).
#[test]
fn write_layout_is_byte_exact() {
    let g = grid::<u16>(8, 4, 4);
    g.init();
    g.set_instance_id(0x0102_0304);
    g.set_tract_value(0, 0, 0x1111);
    g.set_tract_value(1, 0, 0x2222);
    let seg = RamSegment::new();
    assert!(seg.write(&*g, 1, 2, 3));
    let b = seg.record(1, 2, 3).unwrap();
    let mut want = 1u16.to_le_bytes().to_vec();
    want.push(1);
    want.extend(0x49b9_e604u32.to_le_bytes());
    want.extend(0x0102_0304u32.to_le_bytes());
    for v in [4i32, 2, 2, 1] {
        want.extend(v.to_le_bytes());
    }
    for v in [64.0f32, 64.0, 1.0 / 64.0, 1.0 / 64.0] {
        want.extend(v.to_le_bytes());
    }
    want.extend(0x1111u16.to_le_bytes());
    want.extend(0x2222u16.to_le_bytes());
    assert_eq!(b, want);
    assert_eq!(b.len(), HEADER_BYTES + 2 * 2);
}

/// Every cell value, row by row.
fn cells_of<T: SimGridValue>(g: &SimGrid<T>) -> Vec<Vec<T>> {
    g.get_grid_data().iter().map(|row| row.iter().map(std::cell::Cell::get).collect()).collect()
}

/// Writes `g`, reads it into a fresh grid, and checks every header field and cell came back.
fn round_trip<T: SimGridValue>(g: &Rc<SimGrid<T>>) -> Rc<SimGrid<T>> {
    let seg = RamSegment::new();
    assert!(seg.write(&**g, 7, 8, 9));
    let cells = (g.get_tract_count_x() * g.get_tract_count_z()) as usize;
    assert_eq!(seg.record(7, 8, 9).unwrap().len(), HEADER_BYTES + cells * size_of::<T>());
    let back = SimGrid::<T>::new();
    assert!(seg.read(&*back, 7, 8, 9));
    assert_eq!(back.is_initialized(), g.is_initialized());
    assert_eq!(back.get_instance_id(), g.get_instance_id());
    assert_eq!(back.get_tract_size(), g.get_tract_size());
    assert_eq!(back.get_tract_shift(), g.get_tract_shift());
    assert_eq!(back.get_tract_count_x(), g.get_tract_count_x());
    assert_eq!(back.get_tract_count_z(), g.get_tract_count_z());
    assert_eq!(back.get_tract_width_x().to_bits(), g.get_tract_width_x().to_bits());
    assert_eq!(back.get_one_over_tract_width_z().to_bits(), g.get_one_over_tract_width_z().to_bits());
    assert_eq!(cells_of(g), cells_of(&back));
    back
}

/// Round trips of each cell width on vanilla maps with distinct values in every tract.
#[test]
fn round_trip_every_cell_width_on_vanilla_maps() {
    let g = grid::<u8>(64, 64, 4);
    g.init();
    for x in 0..16 {
        for z in 0..16 {
            g.set_tract_value(x, z, (x * 16 + z) as u8);
        }
    }
    round_trip(&g);
    let g = grid::<i16>(128, 128, 4);
    for x in 0..32 {
        g.set_tract_value(x, 31 - x, -(x as i16) * 1000);
    }
    round_trip(&g);
    let g = grid::<u64>(256, 256, 8);
    g.set_tract_value(31, 0, u64::MAX);
    g.set_tract_value(0, 31, 1 << 63);
    round_trip(&g);
    let g = grid::<f64>(256, 256, 16);
    g.set_tract_value(3, 4, -0.0);
    g.set_tract_value(5, 6, f64::MIN_POSITIVE);
    let back = round_trip(&g);
    assert_eq!(back.get_tract_value(3, 4).to_bits(), (-0.0f64).to_bits());
}

/// Round trips on the giant rectangular map and at the largest accepted size (1024 x 1024 tracts).
#[test]
fn round_trip_giant_maps() {
    let g = grid::<f32>(640, 384, 8);
    g.set_instance_id(77);
    for x in 0..80 {
        for z in 0..48 {
            g.set_tract_value(x, z, x as f32 + z as f32 / 64.0);
        }
    }
    let back = round_trip(&g);
    assert_eq!(back.get_cell_value(639, 383), 79.0 + 47.0 / 64.0);

    let g = grid::<u8>(1024, 1024, 1);
    g.set_tract_value(1023, 1023, 0xab);
    g.set_tract_value(0, 1023, 0xcd);
    let back = round_trip(&g);
    assert_eq!((back.get_tract_value(1023, 1023), back.get_tract_value(0, 1023)), (0xab, 0xcd));
}

/// Reading over an existing grid replaces its dimensions and cells with the record's.
#[test]
fn read_replaces_an_existing_grid() {
    let src = grid::<i32>(64, 64, 8);
    src.set_tract_values(5);
    let seg = RamSegment::new();
    seg.write(&*src, 1, 1, 1);
    let dst = grid::<i32>(640, 384, 4);
    dst.set_tract_values(-1);
    assert!(seg.read(&*dst, 1, 1, 1));
    assert_eq!((dst.get_tract_count_x(), dst.get_tract_count_z()), (8, 8));
    assert_eq!(dst.get_grid_data().len(), 8);
    assert!(dst.get_grid_data().iter().flatten().all(|c| c.get() == 5));
}

/// A record whose version is not 1 is refused before anything is read into the grid.
#[test]
fn wrong_version_is_rejected_and_leaves_the_grid() {
    let g = grid::<u8>(64, 64, 4);
    g.set_tract_value(2, 2, 9);
    let seg = RamSegment::new();
    seg.write(&*g, 1, 2, 3);
    let mut bytes = seg.record(1, 2, 3).unwrap();
    for version in [0u16, 2, 0xffff] {
        bytes[..2].copy_from_slice(&version.to_le_bytes());
        seg.set_record(1, 2, 3, bytes.clone());
        let dst = grid::<u8>(128, 128, 4);
        dst.set_tract_value(0, 0, 1);
        assert!(!seg.read(&*dst, 1, 2, 3), "version {version}");
        assert_eq!(dst.get_tract_count_x(), 32);
        assert_eq!(dst.get_tract_value(0, 0), 1);
    }
}

/// An empty record (no version at all) reads as version 0 and is refused.
#[test]
fn empty_record_is_rejected() {
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, Vec::new());
    let g = grid::<u8>(64, 64, 4);
    assert!(!seg.read(&*g, 1, 2, 3));
    assert_eq!(g.get_tract_count_x(), 16);
}

/// A record cut inside the cell data does not panic. As in the original, the stream error is not checked, so the read
/// reports success: the cells present are loaded and the missing ones keep their zero fill.
#[test]
fn truncated_cell_data_loads_what_is_present_without_panicking() {
    let g = grid::<u16>(16, 16, 4);
    for x in 0..4 {
        for z in 0..4 {
            g.set_tract_value(x, z, 100 + (x * 4 + z) as u16);
        }
    }
    let seg = RamSegment::new();
    seg.write(&*g, 1, 2, 3);
    let mut bytes = seg.record(1, 2, 3).unwrap();
    // Keep the header and the first five cells (row 0 and the first cell of row 1).
    bytes.truncate(HEADER_BYTES + 5 * 2);
    seg.set_record(1, 2, 3, bytes);
    let back = SimGrid::<u16>::new();
    assert!(seg.read(&*back, 1, 2, 3));
    assert_eq!((back.get_tract_count_x(), back.get_tract_count_z()), (4, 4));
    assert_eq!(back.get_tract_value(0, 3), 103);
    assert_eq!(back.get_tract_value(1, 0), 104);
    assert_eq!(back.get_tract_value(1, 1), 0);
    assert_eq!(back.get_tract_value(3, 3), 0);
}

/// A record cut inside the header leaves the unread counts and shift at zero; the read accepts an empty grid rather
/// than panicking or allocating from garbage.
#[test]
fn truncated_header_reads_as_an_empty_grid() {
    let g = grid::<u8>(64, 64, 4);
    let seg = RamSegment::new();
    seg.write(&*g, 1, 2, 3);
    let mut bytes = seg.record(1, 2, 3).unwrap();
    bytes.truncate(2 + 1 + 4 + 4 + 4);
    seg.set_record(1, 2, 3, bytes);
    let back = grid::<u8>(128, 128, 4);
    assert!(seg.read(&*back, 1, 2, 3));
    assert_eq!((back.get_tract_size(), back.get_tract_count_x(), back.get_tract_count_z()), (4, 0, 0));
    assert!(back.get_grid_data().is_empty());
}

/// Corrupt counts or shifts in an otherwise complete record are refused and leave the grid as it was.
#[test]
fn corrupt_dimensions_are_rejected_without_side_effects() {
    let g = grid::<u8>(64, 64, 4);
    let seg = RamSegment::new();
    seg.write(&*g, 1, 2, 3);
    let good = seg.record(1, 2, 3).unwrap();
    // Offsets of shift, count x and count z inside the header.
    let (shift_at, cx_at, cz_at) = (2 + 1 + 4 + 4 + 4, 2 + 1 + 4 + 4 + 8, 2 + 1 + 4 + 4 + 12);
    for (at, value) in [(shift_at, -1i32), (shift_at, 11), (cx_at, -5), (cx_at, 1025), (cz_at, i32::MAX)] {
        let mut b = good.clone();
        b[at..at + 4].copy_from_slice(&value.to_le_bytes());
        seg.set_record(1, 2, 3, b);
        let dst = grid::<u8>(32, 32, 4);
        dst.set_tract_value(7, 7, 3);
        assert!(!seg.read(&*dst, 1, 2, 3), "field at {at} = {value}");
        assert_eq!((dst.get_tract_count_x(), dst.get_tract_count_z(), dst.get_tract_shift()), (8, 8, 2));
        assert_eq!(dst.get_tract_value(7, 7), 3);
    }
}
