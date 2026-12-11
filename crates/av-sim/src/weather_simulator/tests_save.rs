//! Save and load of the weather simulator: the record layout, the round trip of every saved field, the older versions that carry extra data, and the failure cases.
use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_WEATHER_SIMULATOR, 0, 1);

/// The size of a version 2 record up to and including the next-wind vector, when every grid and list is empty.
const FIXED_PART: usize = 249;

fn write(s: &WeatherSimulator) -> (Rc<RamSegment>, Vec<u8>) {
    let seg = RamSegment::new();
    assert!(seg.write(s, KEY.0, KEY.1, KEY.2), "Write answers true without a stream error");
    let rec = seg.record(KEY.0, KEY.1, KEY.2).expect("the record");
    (seg, rec)
}

fn read_back(rec: Vec<u8>) -> (bool, Rc<WeatherSimulator>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = WeatherSimulator::new();
    let ok = seg.read(&*b, KEY.0, KEY.1, KEY.2);
    (ok, b)
}

fn square(n: usize, f: impl Fn(usize, usize) -> u8) -> Vec<Vec<u8>> {
    (0..n).map(|x| (0..n).map(|z| f(x, z)).collect()).collect()
}

/// A simulator whose saved fields all differ from the constructor's.
fn distinct() -> Rc<WeatherSimulator> {
    let s = WeatherSimulator::new();
    s.set_cell_count_x_value(3);
    s.set_cell_count_z_value(3);
    s.set_cell_width_x_value(16.0);
    s.set_cell_width_z_value(32.0);
    s.set_inv_cell_width_x(0.0625);
    s.set_inv_cell_width_z(0.03125);
    s.set_city_size_x(48.0);
    s.set_city_size_z(96.0);
    s.set_city_cells_per_cell_x(4);
    s.set_city_cells_per_cell_z(2);
    s.set_weeks_per_cycle(5);
    s.set_weeks_per_cycle_2(6);
    s.set_temperature_radius(2);
    s.set_current_season(3);
    s.set_sea_temperature(25.5);
    s.set_temperature_param_8c(0.75);
    s.set_temperature_param_90(0.625);
    s.set_ambient_temperature(13.25);
    s.st.borrow_mut().temperature_map = square(3, |x, z| u8::try_from(x * 3 + z + 1).unwrap() * 20);
    s.st.borrow_mut().sea_moderation_flags = vec![vec![true, false, true], vec![false, false, true], vec![true; 3]];
    s.st.borrow_mut().water_rects =
        vec![IntRect { left: 0, top: 1, right: 2, bottom: 3 }, IntRect { left: -4, top: 5, right: 6, bottom: -7 }];
    {
        let mut it_st = s.st.borrow_mut();
        let it = &mut it_st.temperature_iterator;
        it.modulus = 9;
        it.counter_30 = 4;
        it.current = 7;
        it.rect = IntRect { left: 0, top: 0, right: 2, bottom: 2 };
    }
    s.set_cells_per_week(2);
    s.set_sea_moderation_radius(4);
    s.set_sea_moderation_factor(0.5);
    s.set_altitude_factor(0.0125);
    s.set_wind_factor(0.375);
    *s.moisture_map.borrow_mut() = square(3, |x, z| u8::try_from(200 - x * 30 - z).unwrap());
    s.st.borrow_mut().moisture_variation = square(3, |x, z| u8::try_from(60 + x * 5 + z).unwrap());
    s.set_current_humidity(0.6875);
    s.set_base_humidity(0.4375);
    s.set_humidity_param_170(0.3125);
    s.set_humidity_param_174(0.1875);
    s.set_moisture_slope_factor(99.5);
    s.set_moisture_param_17c(0.0625);
    s.set_curvature_threshold(2.5);
    s.set_value_184(77);
    s.set_season_wind_speed(2.5);
    s.set_season_wind_dir_x(0.5);
    s.set_season_wind_dir_z(-0.25);
    s.set_wind_speed(3.5);
    s.set_wind_dir_x(-1.0);
    s.set_wind_dir_z(0.125);
    s.set_prev_wind_speed(2.25);
    s.set_prev_wind_dir_x(0.75);
    s.set_prev_wind_dir_z(0.0625);
    s.set_next_wind_speed(3.75);
    s.set_next_wind_dir_x(0.875);
    s.set_next_wind_dir_z(7.5);
    s.set_wind_month(7);
    s
}

/// Behaviour: the record starts with the version, 2 as a 16-bit value, then the cell counts as two signed 32-bit values. Why: the original writes the version first so a later reader can tell the layout; the counts size every grid that follows.
#[test]
fn record_starts_with_version_and_cell_counts() {
    let a = distinct();
    let (_seg, rec) = write(&a);
    assert_eq!(&rec[0..2], &2u16.to_le_bytes());
    assert_eq!(&rec[2..6], &3i32.to_le_bytes());
    assert_eq!(&rec[6..10], &3i32.to_le_bytes());
    assert_eq!(&rec[10..14], &16.0f32.to_le_bytes(), "then the cell widths");
    assert_eq!(&rec[14..18], &32.0f32.to_le_bytes());
}

/// Behaviour: the scalar block after the cell sizes holds the city cells per weather cell, the two cycle lengths, the temperature radius and the season as signed 32-bit values, then the four temperature floats. Why: this is the order of the original's save routine.
#[test]
fn record_scalar_block_order() {
    let a = distinct();
    let (_seg, rec) = write(&a);
    let i32_at = |o: usize| i32::from_le_bytes(rec[o..o + 4].try_into().unwrap());
    let f32_at = |o: usize| f32::from_le_bytes(rec[o..o + 4].try_into().unwrap());
    assert_eq!([4, 2, 5, 6, 2, 3], [34, 38, 42, 46, 50, 54].map(i32_at));
    assert_eq!([25.5, 0.75, 0.625, 13.25], [58, 62, 66, 70].map(f32_at));
}

/// Behaviour: the temperature map is written as its row count, the length of row 0, then one byte per cell in row order; the sea flags follow the same way with 0 or 1 per cell. Why: the original's grid writers store the counts first, and the flags one byte each.
#[test]
fn record_grids_are_counts_then_bytes() {
    let s = WeatherSimulator::new();
    s.st.borrow_mut().temperature_map = vec![vec![11, 12], vec![13, 14]];
    s.st.borrow_mut().sea_moderation_flags = vec![vec![true, false], vec![false, true]];
    let (_seg, rec) = write(&s);
    assert_eq!(&rec[74..78], &2u32.to_le_bytes());
    assert_eq!(&rec[78..82], &2u32.to_le_bytes());
    assert_eq!(&rec[82..86], &[11, 12, 13, 14]);
    assert_eq!(&rec[86..90], &2u32.to_le_bytes());
    assert_eq!(&rec[90..94], &2u32.to_le_bytes());
    assert_eq!(&rec[94..98], &[1, 0, 0, 1]);
}

/// Behaviour: with empty grids the fixed part of the record ends with the next wind's direction at byte 249, and the record ends with the wind month. Why: the original saves the next wind vector last before the random generator, and the month of the wind last of all.
#[test]
fn record_tail_is_the_wind_month() {
    let empty = WeatherSimulator::new();
    empty.set_next_wind_dir_z(7.5);
    empty.set_wind_month(7);
    let (_seg, rec) = write(&empty);
    assert_eq!(&rec[FIXED_PART - 4..FIXED_PART], &7.5f32.to_le_bytes());
    assert_eq!(&rec[rec.len() - 4..], &7i32.to_le_bytes());
}

/// Behaviour: water rects are saved as a count, then four signed 32-bit values each. Why: the original writes the vector size and then each rect in order.
#[test]
fn record_water_rects_are_count_then_rects() {
    let s = WeatherSimulator::new();
    s.st.borrow_mut().water_rects = vec![IntRect { left: 1, top: 2, right: 3, bottom: 4 }];
    let (_seg, rec) = write(&s);
    // After the two empty grids (up to byte 90) comes the rect count.
    assert_eq!(&rec[90..94], &1u32.to_le_bytes());
    let mut want = Vec::new();
    for v in [1i32, 2, 3, 4] {
        want.extend_from_slice(&v.to_le_bytes());
    }
    assert_eq!(&rec[94..110], &want[..]);
}

/// Behaviour: a write followed by a read gives back every saved scalar. Why: a reloaded city must continue with the same climate parameters.
#[test]
fn round_trip_restores_the_scalars() {
    let a = distinct();
    let (_seg, rec) = write(&a);
    let (ok, b) = read_back(rec);
    assert!(ok);
    assert_eq!((b.cell_count_x_value(), b.cell_count_z_value()), (3, 3));
    assert_eq!((b.cell_width_x_value(), b.cell_width_z_value()), (16.0, 32.0));
    assert_eq!((b.inv_cell_width_x(), b.inv_cell_width_z()), (0.0625, 0.03125));
    assert_eq!((b.city_size_x(), b.city_size_z()), (48.0, 96.0));
    assert_eq!((b.city_cells_per_cell_x(), b.city_cells_per_cell_z()), (4, 2));
    assert_eq!((b.weeks_per_cycle(), b.weeks_per_cycle_2()), (5, 6));
    assert_eq!((b.temperature_radius(), b.current_season()), (2, 3));
    assert_eq!((b.sea_temperature(), b.temperature_param_8c()), (25.5, 0.75));
    assert_eq!((b.temperature_param_90(), b.ambient_temperature()), (0.625, 13.25));
    assert_eq!((b.cells_per_week(), b.sea_moderation_radius()), (2, 4));
    assert_eq!((b.sea_moderation_factor(), b.altitude_factor(), b.wind_factor()), (0.5, 0.0125, 0.375));
    assert_eq!((b.current_humidity(), b.base_humidity()), (0.6875, 0.4375));
    assert_eq!((b.humidity_param_170(), b.humidity_param_174()), (0.3125, 0.1875));
    assert_eq!((b.moisture_slope_factor(), b.moisture_param_17c()), (99.5, 0.0625));
    assert_eq!((b.curvature_threshold(), b.value_184()), (2.5, 77));
    assert_eq!(b.wind_month(), 7);
}

/// Behaviour: a round trip restores the temperature map, the sea flags, the moisture map, the moisture variation and the water rects. Why: they are the climate state a save must keep, so the first weekly step after loading continues from them.
#[test]
fn round_trip_restores_the_grids_and_rects() {
    let a = distinct();
    let (_seg, rec) = write(&a);
    let (ok, b) = read_back(rec);
    assert!(ok);
    assert_eq!(b.st.borrow().temperature_map, a.st.borrow().temperature_map);
    assert_eq!(b.st.borrow().sea_moderation_flags, a.st.borrow().sea_moderation_flags);
    assert_eq!(*b.moisture_map.borrow(), *a.moisture_map.borrow());
    assert_eq!(b.st.borrow().moisture_variation, a.st.borrow().moisture_variation);
    let rects: Vec<_> = b.st.borrow().water_rects.iter().map(|r| (r.left, r.top, r.right, r.bottom)).collect();
    assert_eq!(rects, vec![(0, 1, 2, 3), (-4, 5, 6, -7)]);
}

/// Behaviour: a round trip restores the four wind states (season, current, previous and next), each as a speed and a direction. Why: the wind interpolates between the previous and the next month's wind, so both must survive a save.
#[test]
fn round_trip_restores_the_winds() {
    let a = distinct();
    let (_seg, rec) = write(&a);
    let (_ok, b) = read_back(rec);
    let w = |s: &WeatherSimulator| {
        [
            (s.season_wind_speed(), s.season_wind_dir_x(), s.season_wind_dir_z()),
            (s.wind_speed(), s.wind_dir_x(), s.wind_dir_z()),
            (s.prev_wind_speed(), s.prev_wind_dir_x(), s.prev_wind_dir_z()),
            (s.next_wind_speed(), s.next_wind_dir_x(), s.next_wind_dir_z()),
        ]
    };
    assert_eq!(w(&b), w(&a));
}

/// Behaviour: a round trip restores the random iterator and the random generator. Why: the weekly step resumes the same cell order, and the generator must give the same sequence after a reload.
#[test]
fn round_trip_restores_the_iterator_and_the_random_state() {
    let a = distinct();
    let _ = a.st.borrow_mut().random.random_double_range_uniform(2.0, 4.0);
    let (_seg, rec) = write(&a);
    let (_ok, b) = read_back(rec);
    assert_eq!(b.st.borrow().temperature_iterator, a.st.borrow().temperature_iterator);
    assert_eq!(b.st.borrow().random.raw_state(), a.st.borrow().random.raw_state());
}

/// Behaviour: write, read, write again gives the same record. Why: nothing the save carries may change in a round trip, or saves would drift on every load.
#[test]
fn write_read_write_is_stable() {
    let a = distinct();
    let (_seg, rec) = write(&a);
    let (_ok, b) = read_back(rec.clone());
    let (_seg2, rec2) = write(&b);
    assert_eq!(rec2, rec);
}

/// Behaviour: the second tunable word (the 15) is not part of the save, so a loaded simulator keeps its constructor value. Why: the original writes only the 64 next to it, so the other cannot come back from a save.
#[test]
fn unsaved_fields_keep_their_constructor_values() {
    let a = distinct();
    a.set_value_188(99);
    a.set_initialized(true);
    let (_seg, rec) = write(&a);
    let (_ok, b) = read_back(rec);
    assert_eq!(b.value_188(), 15);
    assert!(!b.initialized());
}

/// Behaviour: reading marks the grids as coming from a save, so the later initialisation keeps them instead of sizing new ones. Why: the original sets that flag at the very start of its read routine.
#[test]
fn read_marks_the_grids_as_from_save() {
    let a = distinct();
    let (_seg, rec) = write(&a);
    let (ok, b) = read_back(rec);
    assert!(ok);
    assert_eq!(b.grids_from_save(), 1);
}

/// Behaviour: a record with a version above 2 is refused, and nothing else is read; the from-save flag is already set. Why: the original returns false right after reading the version, but only after setting the flag.
#[test]
fn newer_version_is_refused() {
    let a = distinct();
    let (_seg, mut rec) = write(&a);
    rec[0..2].copy_from_slice(&3u16.to_le_bytes());
    let (ok, b) = read_back(rec);
    assert!(!ok);
    assert_eq!(b.cell_count_x_value(), 0, "no field was read");
    assert_eq!(b.grids_from_save(), 1);
}

/// Behaviour: a record cut short fails the read. Why: the original returns the opposite of the stream's error flag, which a read past the end sets.
#[test]
fn truncated_record_fails() {
    let a = distinct();
    let (_seg, mut rec) = write(&a);
    rec.truncate(rec.len() - 6);
    let (ok, _b) = read_back(rec);
    assert!(!ok);
}

/// Behaviour: an iterator cell count the record cannot supply fails the read there, and the fields after the iterator are not touched. Why: the original reads one cell per counted element, so such a count is a broken record.
#[test]
fn iterator_count_past_the_record_stops_the_read() {
    let (_seg, rec) = write(&WeatherSimulator::new());
    // With empty grids and no water rects the iterator starts at byte 94: three bytes, five 32-bit values, then the count.
    let mut rec = rec[..94].to_vec();
    rec.extend_from_slice(&[0; 23]);
    rec.extend_from_slice(&100_000u32.to_le_bytes());
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = WeatherSimulator::new();
    *b.moisture_map.borrow_mut() = vec![vec![1]];
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(*b.moisture_map.borrow(), vec![vec![1]]);
}

/// Builds the same record as `rec` in the older layout: the fixed part, then a count and that many wind entries (four floats each), then two empty byte grids, then the rest.
fn older_layout(rec: &[u8], version: u16, entries: u32) -> Vec<u8> {
    let mut v = rec[..FIXED_PART].to_vec();
    v[0..2].copy_from_slice(&version.to_le_bytes());
    v.extend_from_slice(&entries.to_le_bytes());
    for i in 0..entries * 4 {
        v.extend_from_slice(&(f32::from(u16::try_from(i).unwrap()) + 100.0).to_le_bytes());
    }
    v.extend_from_slice(&[0; 16]);
    v.extend_from_slice(&rec[FIXED_PART..]);
    v
}

fn empty_with_tail() -> Rc<WeatherSimulator> {
    let a = WeatherSimulator::new();
    a.set_next_wind_dir_z(7.5);
    a.set_wind_month(7);
    let _ = a.st.borrow_mut().random.random_double_range_uniform(2.0, 4.0);
    a
}

/// Behaviour: a version 1 record carries a list of wind entries and two byte grids that the reader reads and discards, and the generator and wind month after them still load. Why: the original reads and drops them for versions below 2 so older saves keep working.
#[test]
fn version_one_extra_data_is_skipped() {
    let a = empty_with_tail();
    let (_seg, rec) = write(&a);
    let (ok, b) = read_back(older_layout(&rec, 1, 2));
    assert!(ok);
    assert_eq!(b.next_wind_dir_z(), 7.5);
    assert_eq!(b.wind_month(), 7);
    assert_eq!(b.st.borrow().random.raw_state(), a.st.borrow().random.raw_state());
}

/// Behaviour: version 0 has the same older layout as version 1. Why: the original tests only that the version is below 2.
#[test]
fn version_zero_extra_data_is_skipped() {
    let a = empty_with_tail();
    let (_seg, rec) = write(&a);
    let (ok, b) = read_back(older_layout(&rec, 0, 0));
    assert!(ok);
    assert_eq!(b.wind_month(), 7);
}

/// The record of a fresh simulator, whose grids and rect list are empty.
fn empty_record() -> Vec<u8> {
    write(&WeatherSimulator::new()).1
}

/// Behaviour: a grid row count above 999,999 fails the read. Why: no city has such a grid, so the record is broken.
#[test]
fn refused_grid_count_fails_the_read() {
    let mut rec = empty_record();
    rec[74..78].copy_from_slice(&1_000_000u32.to_le_bytes());
    assert!(!read_back(rec).0);
}

/// Behaviour: a byte grid the record cannot supply keeps only the cells read, without sizing rows from the counts. Why: the original writes one byte per counted cell, so such counts are a broken record.
#[test]
fn byte_grid_past_the_record_grows_only_as_read() {
    let mut rec = empty_record()[..74].to_vec();
    rec.extend_from_slice(&3u32.to_le_bytes());
    rec.extend_from_slice(&100_000u32.to_le_bytes());
    rec.extend_from_slice(&[5, 6]);
    let (ok, b) = read_back(rec);
    assert!(!ok);
    assert_eq!(b.st.borrow().temperature_map, vec![vec![5, 6]]);
}

/// Behaviour: a flag grid the record cannot supply keeps only the cells read. Why: as for the byte grids.
#[test]
fn flag_grid_past_the_record_grows_only_as_read() {
    let mut rec = empty_record()[..82].to_vec();
    rec.extend_from_slice(&3u32.to_le_bytes());
    rec.extend_from_slice(&100_000u32.to_le_bytes());
    rec.extend_from_slice(&[1, 0]);
    let (ok, b) = read_back(rec);
    assert!(!ok);
    assert_eq!(b.st.borrow().sea_moderation_flags, vec![vec![true, false]]);
}

/// Behaviour: a water rect count the record cannot supply keeps only the rects read, without sizing the vector from the count. Why: the original writes four values per counted rect, so such a count is a broken record.
#[test]
fn water_rect_count_past_the_record_grows_only_as_read() {
    let mut rec = empty_record()[..90].to_vec();
    rec.extend_from_slice(&100_000u32.to_le_bytes());
    rec.extend_from_slice(&[0; 16]);
    let (ok, b) = read_back(rec);
    assert!(!ok);
    assert_eq!(b.st.borrow().water_rects.len(), 1);
}

/// Behaviour: a wind entry count above 999,999 in an older record is refused even when the record is long enough to supply it. Why: no save holds that many entries, so the record is broken.
#[test]
fn refused_wind_entry_count_fails_the_read() {
    let a = empty_with_tail();
    let (_seg, rec) = write(&a);
    let mut old = older_layout(&rec, 1, 0);
    let count_at = FIXED_PART;
    old[count_at..count_at + 4].copy_from_slice(&1_000_000u32.to_le_bytes());
    // A million zeroed entries of four floats.
    old.splice(count_at + 4..count_at + 4, std::iter::repeat_n(0u8, 16_000_000));
    let (ok, b) = read_back(old);
    assert!(!ok);
    assert_eq!(b.wind_month(), WeatherSimulator::new().wind_month());
}

/// Behaviour: the class id is 0x2990c1bc. Why: the save system picks the loader by this id.
#[test]
fn class_id_is_the_originals() {
    let s = WeatherSimulator::new();
    assert_eq!(Serializable::get_gzclsid(&*s), 0x2990_c1bc);
}

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell, so the state can move between threads and be compared as plain data.
#[test]
fn weather_state_is_send_and_sync() {
    assert_send_sync::<WeatherState>();
}

/// Reads a record through `read_state_checked` and keeps the typed result.
struct Probe {
    sim: Rc<WeatherSimulator>,
    result: RefCell<Option<Result<(), LoadError>>>,
}
impl Object for Probe {}
impl Serializable for Probe {
    fn write(&self, _s: &dyn OStream) -> bool {
        false
    }
    fn read(&self, s: &dyn IStream) -> bool {
        let r = self.sim.read_state_checked(s);
        let ok = r.is_ok();
        *self.result.borrow_mut() = Some(r);
        ok
    }
    fn get_gzclsid(&self) -> u32 {
        KEY.0
    }
}

fn probe(record: Vec<u8>) -> Result<(), LoadError> {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let p = Probe { sim: WeatherSimulator::new(), result: RefCell::new(None) };
    seg.read(&p, KEY.0, KEY.1, KEY.2);
    p.result.borrow_mut().take().expect("the probe was read")
}

/// Behaviour: a record newer than version 2 is refused with the version it carries.
/// Why: the original returns false when the version is greater than 2.
#[test]
fn newer_version_is_a_typed_error() {
    assert_eq!(probe(3u16.to_le_bytes().to_vec()), Err(LoadError::UnsupportedVersion { expected: 2, got: 3 }));
}

/// Behaviour: a record cut short at any byte fails to load and never panics.
/// Why: the original Read returns false when the stream cannot supply what the record announces.
#[test]
fn every_truncated_record_fails_without_panic() {
    let (_, rec) = write(&distinct());
    for cut in 0..rec.len() {
        let r = probe(rec[..cut].to_vec());
        assert!(r.is_err(), "a record cut at {cut} of {} bytes must not load", rec.len());
    }
    assert_eq!(probe(rec), Ok(()));
}

/// Behaviour: loading what was written restores the state, and writing it again gives the same bytes.
/// Why: the save format must stay identical to the original's whatever the in-memory layout.
#[test]
fn state_round_trip_is_byte_identical() {
    let a = distinct();
    let (_, rec) = write(&a);
    let (ok, b) = read_back(rec.clone());
    assert!(ok);
    assert_eq!(b.st.borrow().temperature_map, a.st.borrow().temperature_map);
    assert_eq!(b.wind_month(), a.wind_month());
    assert_eq!(write(&b).1, rec);
}

/// Behaviour: non-square giant-city grids (e.g. 4x3 and 3x5, like 1024x768) round-trip cleanly and can run sea
/// moderation after reload without out-of-bounds panics.
/// Why: `write_vec_vec_u8` / `write_vec_vec_bool` previously iterated `0..rows` instead of `0..cols`, desynchronizing
/// the save stream on every rectangular giant city and leaving `sea_moderation_flags` empty on reload.
#[test]
fn rectangular_grid_round_trip_for_large_city() {
    for (nx, nz) in [(4usize, 3usize), (3usize, 5usize)] {
        let a = distinct();
        a.set_cell_count_x_value(nx as i32);
        a.set_cell_count_z_value(nz as i32);
        a.set_city_size_x((nx * 16) as f32);
        a.set_city_size_z((nz * 16) as f32);
        a.st.borrow_mut().temperature_map =
            (0..nx).map(|x| (0..nz).map(|z| (x * 10 + z + 1) as u8).collect()).collect();
        a.st.borrow_mut().sea_moderation_flags = (0..nx).map(|x| (0..nz).map(|z| (x + z) % 2 == 0).collect()).collect();
        *a.moisture_map.borrow_mut() = (0..nx).map(|x| (0..nz).map(|z| (100 + x * 5 + z) as u8).collect()).collect();
        a.st.borrow_mut().moisture_variation =
            (0..nx).map(|x| (0..nz).map(|z| (20 + x + z * 3) as u8).collect()).collect();
        {
            let mut st = a.st.borrow_mut();
            st.temperature_iterator.rect = IntRect { left: 0, top: 0, right: nx as i32 - 1, bottom: nz as i32 - 1 };
            st.temperature_iterator.modulus = (nx * nz) as i32;
            st.temperature_iterator.current = 0;
        }
        let (_, rec) = write(&a);
        let (ok, b) = read_back(rec.clone());
        assert!(ok, "rectangular {nx}x{nz} weather record must reload cleanly");
        assert_eq!(b.st.borrow().temperature_map, a.st.borrow().temperature_map);
        assert_eq!(b.st.borrow().sea_moderation_flags, a.st.borrow().sea_moderation_flags);
        assert_eq!(*b.moisture_map.borrow(), *a.moisture_map.borrow());
        assert_eq!(b.st.borrow().moisture_variation, a.st.borrow().moisture_variation);
        assert_eq!(write(&b).1, rec);
        b.calculate_sea_temperature_moderation(&[IntRect { left: 0, top: 0, right: 1, bottom: 1 }]);
        assert!(b.st.borrow().sea_moderation_flags[0][0]);
    }
}
