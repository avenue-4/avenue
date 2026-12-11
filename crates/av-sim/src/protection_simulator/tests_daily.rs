//! The daily pass over the tract grids, the adjusted grid writer and the save record.
use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

/// Puts the iterator in list mode over the given tracts (a list of x << 8 | z).
fn list_iterator(h: &Host, cells: &[(i32, i32)]) {
    let mut it = h.base.iter.borrow_mut();
    it.flags = 0;
    it.valid = 1;
    it.counter_30 = 0;
    it.rect.left = 0;
    it.rect.top = 0;
    it.rect.right = 3;
    it.rect.bottom = 3;
    it.cells = cells.iter().map(|&(x, z)| u16::try_from((x << 8) | z).unwrap()).collect();
}

/// Behaviour: each day's cells are scaled into the adjusted grid and handed to the derived class. Why: the original reads the unadjusted value, scales it by the grid multiplier, stores it and calls the per-cell hook.
#[test]
fn daily_pass_scales_cells_and_calls_the_hook() {
    let h = host();
    let (adj, un) = with_grids(&h, &[]);
    un.set_tract_value(0, 0, 100);
    un.set_tract_value(1, 2, 300);
    h.base.put_grid_multiplier(1.0);
    list_iterator(&h, &[(0, 0), (1, 2)]);
    h.base.put_cells_per_day(2);
    h.base.do_daily_simulation(&h, 1);
    assert_eq!(adj.get_tract_value(0, 0), 100);
    assert_eq!(adj.get_tract_value(1, 2), 255);
    assert_eq!(*h.cells.borrow(), vec![(0, 0, 100), (1, 2, 255)]);
}

/// Behaviour: the grid multiplier scales the stored values. Why: the original multiplies the unadjusted value by it before rounding.
#[test]
fn daily_pass_applies_the_multiplier() {
    let h = host();
    let (adj, un) = with_grids(&h, &[]);
    un.set_tract_value(3, 3, 100);
    h.base.put_grid_multiplier(0.5);
    list_iterator(&h, &[(3, 3)]);
    h.base.put_cells_per_day(1);
    h.base.do_daily_simulation(&h, 1);
    assert_eq!(adj.get_tract_value(3, 3), 50);
}

/// Behaviour: only zoned tracts add to the cycle's totals, and covered ones are those with a value. Why: the original counts zoned tracts, sums their values and counts the non-zero ones.
#[test]
fn daily_pass_counts_zoned_and_covered_tracts() {
    let h = host();
    let (_adj, un) = with_grids(&h, &[(0, 0), (1, 2)]);
    un.set_tract_value(0, 0, 100);
    un.set_tract_value(3, 3, 40);
    h.base.put_grid_multiplier(1.0);
    list_iterator(&h, &[(0, 0), (1, 2), (3, 3)]);
    h.base.put_cells_per_day(3);
    h.base.do_daily_simulation(&h, 1);
    assert_eq!(h.base.zoned_cell_count(), 2);
    assert_eq!(h.base.value_sum(), 100);
    assert_eq!(h.base.covered_cell_count(), 1);
    assert_eq!(h.cycles.get(), 0);
}

/// Behaviour: when the last cell of the cycle was processed, the next cell request ends the cycle with the average and covered fraction. Why: the original divides the sum and the covered count by the zoned count, clears the totals and calls the end-of-cycle hook before restarting.
#[test]
fn cycle_end_writes_average_and_fraction_then_restarts() {
    let h = host();
    let (_adj, un) = with_grids(&h, &[(0, 0), (1, 2)]);
    un.set_tract_value(0, 0, 100);
    h.base.put_grid_multiplier(1.0);
    list_iterator(&h, &[(0, 0), (1, 2)]);
    h.base.put_cells_per_day(2);
    h.base.do_daily_simulation(&h, 1);
    h.base.put_cells_per_day(1);
    h.base.do_daily_simulation(&h, 2);
    assert_eq!(h.cycles.get(), 1);
    assert_eq!(h.base.average_value().to_bits(), 50.0f32.to_bits());
    assert_eq!(h.base.covered_fraction().to_bits(), 0.5f32.to_bits());
    assert_eq!(h.base.value_sum(), 0);
    assert_eq!(h.base.covered_cell_count(), 0);
    // The restarted pass hands out one more tract inside the 4 by 4 grid.
    let cells = h.cells.borrow();
    assert_eq!(cells.len(), 3);
    assert!((0..4).contains(&cells[2].0) && (0..4).contains(&cells[2].1));
}

/// Behaviour: a cycle without zoned tracts ends with an average and covered fraction of 0. Why: the original writes 0 instead of dividing by a zero count.
#[test]
fn cycle_end_without_zones_gives_zero() {
    let h = host();
    let _ = with_grids(&h, &[]);
    h.base.put_average_value(9.0);
    h.base.put_covered_fraction(0.9);
    list_iterator(&h, &[(0, 0)]);
    h.base.put_cells_per_day(1);
    h.base.do_daily_simulation(&h, 1);
    h.base.do_daily_simulation(&h, 2);
    assert_eq!(h.cycles.get(), 1);
    assert_eq!(h.base.average_value(), 0.0);
    assert_eq!(h.base.covered_fraction(), 0.0);
}

/// Behaviour: with no cells per day nothing is processed. Why: the original loop runs as many times as the per-day count.
#[test]
fn zero_cells_per_day_does_nothing() {
    let h = host();
    let _ = with_grids(&h, &[]);
    list_iterator(&h, &[(0, 0)]);
    h.base.do_daily_simulation(&h, 1);
    assert!(h.cells.borrow().is_empty());
    assert_eq!(h.cycles.get(), 0);
}

/// Behaviour: the adjusted grid is rewritten only in the square around the tract, cut at the grid's edge. Why: the original clamps the minimum to 0 and the maximum to the last tract and rewrites that rectangle.
#[test]
fn adjusted_writer_covers_a_clamped_square() {
    let h = host();
    let (adj, un) = with_grids(&h, &[]);
    h.base.put_grid_multiplier(1.0);
    for x in 0..4 {
        for z in 0..4 {
            un.set_tract_value(x, z, 10);
        }
    }
    let src = un.get_grid_data();
    let dst = adj.get_grid_data();
    h.base.calculate_and_write_adjusted_grid_data_by_cell(3, 3, 1, &src, &dst);
    assert_eq!(adj.get_tract_value(2, 2), 10);
    assert_eq!(adj.get_tract_value(3, 3), 10);
    assert_eq!(adj.get_tract_value(1, 1), 0);
    assert_eq!(adj.get_tract_value(0, 3), 0);
}

/// Behaviour: a radius of 0 rewrites one tract. Why: the rectangle is the tract itself.
#[test]
fn adjusted_writer_with_radius_zero_writes_one_tract() {
    let h = host();
    let (adj, un) = with_grids(&h, &[]);
    h.base.put_grid_multiplier(1.0);
    un.set_tract_value(1, 1, 20);
    un.set_tract_value(1, 2, 20);
    let src = un.get_grid_data();
    let dst = adj.get_grid_data();
    h.base.calculate_and_write_adjusted_grid_data_by_cell(1, 1, 0, &src, &dst);
    assert_eq!(adj.get_tract_value(1, 1), 20);
    assert_eq!(adj.get_tract_value(1, 2), 0);
}

/// Behaviour: a square fully outside the grid writes nothing. Why: the original returns when the minimum is above the maximum.
#[test]
fn adjusted_writer_outside_the_grid_writes_nothing() {
    let h = host();
    let (adj, un) = with_grids(&h, &[]);
    h.base.put_grid_multiplier(1.0);
    un.set_tract_value(3, 3, 20);
    let src = un.get_grid_data();
    let dst = adj.get_grid_data();
    h.base.calculate_and_write_adjusted_grid_data_by_cell(9, 9, 1, &src, &dst);
    assert_eq!(adj.get_tract_value(3, 3), 0);
}

/// Wraps the base simulator so a segment can write and read it.
struct Ser(ProtectionSimulator);
impl Object for Ser {}
impl Serializable for Ser {
    fn write(&self, s: &dyn OStream) -> bool {
        self.0.write(s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.0.read(s)
    }
    framework::gzclsid! {
        return 0x1234_5678
    }
}

const KEY: (u32, u32, u32) = (0x1234_5678, 0, 1);

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    seg.register_class(CLSID_SIM_GRID_U8, || SimGrid::<u8>::new() as Rc<dyn Serializable>);
    seg.register_class(CLSID_SIM_GRID_I16, || SimGrid::<i16>::new() as Rc<dyn Serializable>);
    seg
}

fn saved() -> (Rc<RamSegment>, Host) {
    let h = host();
    let (adj, un) = with_grids(&h, &[]);
    adj.set_tract_value(1, 1, 9);
    un.set_tract_value(2, 2, -5);
    h.base.put_zoned_cell_count(7);
    h.base.put_value_sum(900);
    h.base.put_covered_cell_count(5);
    h.base.put_average_value(128.5);
    h.base.put_covered_fraction(0.25);
    h.base.put_flag_e8(true);
    h.base.put_value_ec(4);
    h.base.put_next_free_call_number(20);
    let seg = segment();
    let ser = Ser(ProtectionSimulator::new());
    std::mem::swap(&mut *ser.0.adjusted_grid.borrow_mut(), &mut *h.base.adjusted_grid.borrow_mut());
    std::mem::swap(&mut *ser.0.unadjusted_grid.borrow_mut(), &mut *h.base.unadjusted_grid.borrow_mut());
    ser.0.put_zoned_cell_count(h.base.zoned_cell_count());
    ser.0.put_value_sum(h.base.value_sum());
    ser.0.put_covered_cell_count(h.base.covered_cell_count());
    ser.0.put_average_value(128.5);
    ser.0.put_covered_fraction(0.25);
    ser.0.put_flag_e8(true);
    ser.0.put_value_ec(4);
    ser.0.put_next_free_call_number(20);
    assert!(seg.write(&ser, KEY.0, KEY.1, KEY.2));
    (seg, h)
}

/// Behaviour: the record starts with the format version 3. Why: the original writes the version as a 16-bit value first.
#[test]
fn record_starts_with_version_three() {
    let (seg, _h) = saved();
    let bytes = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    assert_eq!(&bytes[..2], &[3, 0]);
}

/// Behaviour: the counters, averages, flag and call numbers survive a save and load. Why: the original writes them in this order after the grids and the station list.
#[test]
fn round_trip_keeps_the_counters() {
    let (seg, _h) = saved();
    let loaded = Ser(ProtectionSimulator::new());
    assert!(seg.read(&loaded, KEY.0, KEY.1, KEY.2));
    let b = &loaded.0;
    assert_eq!((b.zoned_cell_count(), b.value_sum(), b.covered_cell_count()), (7, 900, 5));
    assert_eq!(b.average_value(), 128.5);
    assert_eq!(b.covered_fraction(), 0.25);
    assert!(b.flag_e8());
    assert_eq!((b.value_ec(), b.next_free_call_number()), (4, 20));
    assert_eq!(b.grid_u8().get_tract_value(1, 1), 9);
    assert_eq!(b.grid_i16().get_tract_value(2, 2), -5);
}

/// Behaviour: a record of a newer version than 3 is refused and nothing is loaded. Why: the original returns false when the version is above 3.
#[test]
fn newer_versions_are_refused() {
    let (seg, _h) = saved();
    let mut bytes = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    bytes[0] = 4;
    seg.set_record(KEY.0, KEY.1, 2, bytes);
    let loaded = Ser(ProtectionSimulator::new());
    loaded.0.put_value_sum(11);
    assert!(!seg.read(&loaded, KEY.0, KEY.1, 2));
    assert_eq!(loaded.0.value_sum(), 11);
}

/// Behaviour: a version 2 record stores the covered fraction as a percentage, which is scaled by 0.01 on load. Why: before version 3 the original kept a percentage and converts it with a multiplication.
#[test]
fn version_two_percentage_is_scaled_on_load() {
    let (seg, _h) = saved();
    let mut bytes = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    bytes[0] = 2;
    seg.set_record(KEY.0, KEY.1, 2, bytes);
    let loaded = Ser(ProtectionSimulator::new());
    assert!(seg.read(&loaded, KEY.0, KEY.1, 2));
    assert_eq!(loaded.0.covered_fraction().to_bits(), (0.25f32 * 0.01f32).to_bits());
}

/// Behaviour: an iterator cell count the record cannot supply fails the load there, and the counters after it are not touched. Why: the original reads one cell per counted element, so such a count is a broken record.
#[test]
fn iterator_count_past_the_record_stops_the_load() {
    let mut bytes = 3u16.to_le_bytes().to_vec();
    bytes.extend_from_slice(&[0; 4]); // department budget: null object
    bytes.extend_from_slice(&[0; 23]); // iterator: three bytes and five 32-bit values
    bytes.extend_from_slice(&100_000u32.to_le_bytes()); // cell count
    let seg = segment();
    seg.set_record(KEY.0, KEY.1, KEY.2, bytes);
    let loaded = Ser(ProtectionSimulator::new());
    loaded.0.put_value_sum(11);
    assert!(!seg.read(&loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(loaded.0.value_sum(), 11);
}

/// Behaviour: a station list count above 9,999,999 fails the load, and the counters after it are not touched. Why: no save holds such a list, so the record is broken.
#[test]
fn refused_station_count_stops_the_load() {
    let (seg, _h) = saved();
    let mut bytes = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    // The empty station list's count is followed by 29 bytes of counters, averages, flag and call numbers.
    let at = bytes.len() - 33;
    bytes[at..at + 4].copy_from_slice(&10_000_000u32.to_le_bytes());
    seg.set_record(KEY.0, KEY.1, KEY.2, bytes);
    let loaded = Ser(ProtectionSimulator::new());
    loaded.0.put_value_sum(11);
    assert!(!seg.read(&loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(loaded.0.value_sum(), 11);
}

/// Behaviour: a second save of a loaded simulator is byte for byte the first. Why: save files must not change from one load to the next.
#[test]
fn save_after_load_is_identical() {
    let (seg, _h) = saved();
    let loaded = Ser(ProtectionSimulator::new());
    assert!(seg.read(&loaded, KEY.0, KEY.1, KEY.2));
    // A save writes into a new segment, which numbers its grids from 1 again.
    let again = segment();
    assert!(again.write(&loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(seg.record(KEY.0, KEY.1, KEY.2), again.record(KEY.0, KEY.1, KEY.2));
}
