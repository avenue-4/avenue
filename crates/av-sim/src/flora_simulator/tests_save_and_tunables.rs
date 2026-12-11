//! Save and load of the flora simulator, and the tunable values it reads from its exemplar.
use super::*;
use ::av_lib::property::PropertyHelp;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_FLORA_SIMULATOR, 0, 1);

fn write(s: &FloraSimulator) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(s, KEY.0, KEY.1, KEY.2), "Write answers true without a stream error");
    seg.record(KEY.0, KEY.1, KEY.2).expect("the record")
}

fn read_back(rec: Vec<u8>) -> (bool, Rc<FloraSimulator>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = FloraSimulator::new();
    let ok = seg.read(&*b, KEY.0, KEY.1, KEY.2);
    (ok, b)
}

/// A simulator whose saved fields all differ from the constructor's.
fn distinct() -> Rc<FloraSimulator> {
    let s = FloraSimulator::new();
    s.set_flora_enabled(0);
    s.set_seeding_enabled(1);
    s.set_seeding_cheat(1);
    s.set_preserve_flora(1);
    s.set_city_size_x(512.0);
    s.set_city_size_z(256.0);
    s.set_cell_count_x(32);
    s.set_cell_count_z(16);
    s.set_sim_day(1234);
    s.set_months_per_pass(8);
    s.set_cells_per_month(20);
    s.set_seeds_per_month(7);
    s.set_byte_74(1);
    {
        let mut st = s.st.borrow_mut();
        let it = &mut st.iterator;
        it.modulus = 512;
        it.counter_30 = 11;
        it.current = 77;
        it.rect = IntRect { left: 0, top: 0, right: 31, bottom: 15 };
    }
    let _ = s.st.borrow_mut().random.random_double_uniform();
    s.set_day_fraction(0.5);
    s.set_burnt_to_remove(2.25);
    s
}

/// Behaviour: a burnt-flora list count above 9,999,999 fails the load. Why: no save holds such a list, so the record is broken.
#[test]
fn refused_burnt_list_count_fails_the_load() {
    let mut rec = write(&distinct());
    // The empty burnt list's count sits before the two trailing floats.
    let at = rec.len() - 12;
    rec[at..at + 4].copy_from_slice(&10_000_000u32.to_le_bytes());
    assert!(!read_back(rec).0);
}

/// Behaviour: the record starts with the version 2 (16-bit), then the four flags one byte each, then the city size and the cell counts. Why: this is the order of the original's save routine, so saves stay compatible.
#[test]
fn record_header_layout() {
    let rec = write(&distinct());
    assert_eq!(&rec[0..2], &2u16.to_le_bytes());
    assert_eq!(&rec[2..6], &[0, 1, 1, 1], "enabled, seeding, seeding cheat, preserve");
    assert_eq!(&rec[6..10], &512.0f32.to_le_bytes());
    assert_eq!(&rec[10..14], &256.0f32.to_le_bytes());
    assert_eq!(&rec[14..18], &32i32.to_le_bytes());
    assert_eq!(&rec[18..22], &16i32.to_le_bytes());
}

/// Behaviour: the sim day, months per pass, cells per month and seeds per month follow as unsigned 32-bit values, then one byte. Why: the original writes the monthly pacing state in this order.
#[test]
fn record_pacing_layout() {
    let rec = write(&distinct());
    let u = |o: usize| u32::from_le_bytes(rec[o..o + 4].try_into().unwrap());
    assert_eq!([1234, 8, 20, 7], [22, 26, 30, 34].map(u));
    assert_eq!(rec[38], 1);
}

/// Behaviour: the record ends with the day fraction and the burnt allowance as two floats. Why: the original writes them after the burnt list.
#[test]
fn record_ends_with_the_daily_accumulators() {
    let rec = write(&distinct());
    let n = rec.len();
    assert_eq!(&rec[n - 8..n - 4], &0.5f32.to_le_bytes());
    assert_eq!(&rec[n - 4..], &2.25f32.to_le_bytes());
}

/// Behaviour: a round trip restores the flags, the sizes and the pacing state. Why: a reloaded city must continue its flora pass where it was.
#[test]
fn round_trip_restores_the_scalars() {
    let a = distinct();
    let (ok, b) = read_back(write(&a));
    assert!(ok);
    assert_eq!((b.flora_enabled(), b.seeding_enabled()), (0, 1));
    assert_eq!((b.seeding_cheat(), b.preserve_flora()), (1, 1));
    assert_eq!((b.city_size_x(), b.city_size_z()), (512.0, 256.0));
    assert_eq!((b.cell_count_x(), b.cell_count_z()), (32, 16));
    assert_eq!((b.sim_day(), b.months_per_pass()), (1234, 8));
    assert_eq!((b.cells_per_month(), b.seeds_per_month(), b.byte_74()), (20, 7, 1));
    assert_eq!((b.day_fraction(), b.burnt_to_remove()), (0.5, 2.25));
}

/// Behaviour: a round trip restores the cell iterator and the random generator. Why: the monthly pass resumes the same cell order, and the seeds drawn after loading continue the same sequence.
#[test]
fn round_trip_restores_the_iterator_and_random_state() {
    let a = distinct();
    let (_ok, b) = read_back(write(&a));
    assert_eq!(b.st.borrow().iterator, a.st.borrow().iterator);
    assert_eq!(b.st.borrow().random.raw_state(), a.st.borrow().random.raw_state());
}

/// Behaviour: write, read, write again gives the same record. Why: nothing may change in a round trip, or saves would drift on every load.
#[test]
fn write_read_write_is_stable() {
    let a = distinct();
    let rec = write(&a);
    let (_ok, b) = read_back(rec.clone());
    assert_eq!(write(&b), rec);
}

/// Behaviour: any non-zero flag byte is read as true, and the flags are stored as 0 or 1. Why: the original reads booleans from bytes and stores them as booleans.
#[test]
fn flag_bytes_are_normalised() {
    let mut rec = write(&distinct());
    rec[2..6].copy_from_slice(&[0, 5, 0, 255]);
    let (ok, b) = read_back(rec);
    assert!(ok);
    assert_eq!([b.flora_enabled(), b.seeding_enabled(), b.seeding_cheat(), b.preserve_flora()], [0, 1, 0, 1]);
}

/// Behaviour: only version 2 is accepted; versions 1 and 3 fail, and nothing is read. Why: the original returns false unless the version is exactly 2.
#[test]
fn other_versions_are_refused() {
    for version in [0u16, 1, 3] {
        let mut rec = write(&distinct());
        rec[0..2].copy_from_slice(&version.to_le_bytes());
        let (ok, b) = read_back(rec);
        assert!(!ok, "version {version}");
        assert_eq!(b.sim_day(), 0, "no field was read");
    }
}

/// Behaviour: a record cut short fails the read. Why: the original returns the opposite of the stream's error flag, which a read past the end sets.
#[test]
fn truncated_record_fails() {
    let mut rec = write(&distinct());
    rec.truncate(rec.len() - 3);
    let (ok, _b) = read_back(rec);
    assert!(!ok);
}

/// Behaviour: an iterator cell count the record cannot supply fails the read there, and the burnt list after it is not touched. Why: the original reads one cell per counted element, so such a count is a broken record.
#[test]
fn iterator_count_past_the_record_stops_the_read() {
    // The iterator starts at byte 39: three bytes, five 32-bit values, then the count.
    let mut rec = write(&distinct())[..39].to_vec();
    rec.extend_from_slice(&[0; 23]);
    rec.extend_from_slice(&100_000u32.to_le_bytes());
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = FloraSimulator::new();
    b.burnt.borrow_mut().push(None);
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(b.burnt.borrow().len(), 1);
}

/// Behaviour: an iterator with a list of cells is saved with its count and its 16-bit entries. Why: the original writes the list size, then each entry.
#[test]
fn iterator_cell_list_is_saved() {
    let a = FloraSimulator::new();
    a.st.borrow_mut().iterator.cells = vec![0x0102, 0x0304];
    let rec = write(&a);
    let (ok, b) = read_back(rec.clone());
    assert!(ok);
    assert_eq!(b.st.borrow().iterator.cells, vec![0x0102, 0x0304]);
    assert_eq!(rec.len(), write(&FloraSimulator::new()).len() + 4);
}

struct TuningOnly(Rc<dyn ResExemplarInterface>, PersistResourceKey);
impl ::av_res::exemplar_cache::PersistResourceManagerSlots for TuningOnly {
    fn get_resource(&self, k: &PersistResourceKey, _iid: u32) -> Option<framework::DynObj> {
        (*k == self.1).then(|| framework::answer!(dyn ResExemplarInterface, self.0.clone()))
    }
    fn db_segment_keys(&self, _s: u32) -> Option<Vec<PersistResourceKey>> {
        None
    }
    fn find_db_segment_by_id(&self, _: u32) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!()
    }
    fn find_db_segment_for_key(&self, _: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!()
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!()
    }
    fn get_available_resource_list(
        &self,
        _: Option<&dyn for<'a> Fn(&'a PersistResourceKey) -> bool>,
    ) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_available_resource_list_for_type(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_new_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn get_private_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn register_db_segment_back(&self, _: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!()
    }
    fn save_resource(
        &self,
        _: &Rc<dyn PersistResourceInterface>,
        _: &PersistResourceKey,
        _: Option<&Rc<dyn PersistDBSegment>>,
    ) -> bool {
        unreachable!()
    }
    fn test_for_key(&self, _: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn unregister_db_segment(&self, _: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!()
    }
}

/// Runs `read_simulator_tunable_values` on a simulator of `cells` by `cells` weather cells and a city of `size` metres, with an exemplar that holds the given properties under `key`.
fn tuned(
    key: PersistResourceKey,
    cells: i32,
    size: f32,
    set: impl Fn(&dyn PropertyHolderInterface),
) -> Rc<FloraSimulator> {
    let ex: Rc<dyn ResExemplarInterface> = ::av_lib::sc_res_exemplar::ResExemplar::new();
    set(&*ex.as_isc_property_holder().expect("the exemplar's property holder"));
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(TuningOnly(ex, key))))));
    let s = FloraSimulator::new();
    s.set_cell_count_x(cells);
    s.set_cell_count_z(cells);
    s.set_city_size_x(size);
    s.set_city_size_z(size);
    s.read_simulator_tunable_values();
    ctx().set_rm(None);
    s
}

fn int(h: &dyn PropertyHolderInterface, id: u32, v: i32) {
    PropertyHelp::set_property_value_sint32(h, id, v);
}

fn float(h: &dyn PropertyHolderInterface, id: u32, v: f32) {
    PropertyHelp::set_property_value_float32(h, id, v);
}

/// Behaviour: the days-per-day tunable is stored as its reciprocal, so a value of 4 gives a quarter of a day per day. Why: the original treats the property as the number of real days a flora day takes, and keeps 1 / value.
#[test]
fn tunable_days_per_day_is_a_reciprocal() {
    let s = tuned(FLORA_TUNABLES_KEY, 1, 1.0, |h| float(h, 0xc9db_dd00, 4.0));
    assert_eq!(s.days_per_day(), 0.25);
}

/// Behaviour: the removals per day, months per pass and seeds per month are read as they are. Why: the original stores each one directly in its field.
#[test]
fn tunable_plain_values() {
    let s = tuned(FLORA_TUNABLES_KEY, 64, 1024.0, |h| {
        float(h, 0xc9db_dd01, 6.5);
        int(h, 0x8761_abd0, 8);
        int(h, 0x0854_89c7, 10);
    });
    assert_eq!(s.removals_per_day(), 6.5);
    assert_eq!(s.months_per_pass(), 8);
}

/// Behaviour: the elevation tunable is stored as 16 divided by it. Why: the original maps the tunable's number of metres per elevation index to the scale that turns metres into indices over the 16 rows.
#[test]
fn tunable_elevation_scale_is_sixteen_over_the_value() {
    let s = tuned(FLORA_TUNABLES_KEY, 1, 1.0, |h| float(h, 0xc9db_dd02, 32.0));
    assert_eq!(s.elevation_scale(), 0.5);
}

/// Behaviour: the cells per month come from the cell counts and the months per pass: 64 x 64 cells over 8 months, divided by four, is 128. Why: the original derives it after reading the tunables.
#[test]
fn derived_cells_per_month() {
    let s = tuned(FLORA_TUNABLES_KEY, 64, 1024.0, |h| int(h, 0x8761_abd0, 8));
    assert_eq!(s.cells_per_month(), 128);
}

/// Behaviour: the seeds per month are the tunable scaled by the city area: 10 seeds for a 512 m city gives 2. Why: the original multiplies the tunable by each city size and shifts the product down 20 bits, so a city of a million square metres gets the tunable number.
#[test]
fn derived_seeds_per_month() {
    let s = tuned(FLORA_TUNABLES_KEY, 64, 512.0, |h| int(h, 0x0854_89c7, 10));
    assert_eq!(s.seeds_per_month(), 2);
    let s = tuned(FLORA_TUNABLES_KEY, 64, 1024.0, |h| int(h, 0x0854_89c7, 10));
    assert_eq!(s.seeds_per_month(), 10);
}

/// Behaviour: when the exemplar has none of the properties, the derived counts are still recomputed from the constructor's months per pass and seeds: a 1 by 1 city gives 0 and 0. Why: the original runs the derivation whenever the exemplar is found.
#[test]
fn derived_counts_are_recomputed_without_properties() {
    let s = tuned(FLORA_TUNABLES_KEY, 1, 1.0, |_| {});
    assert_eq!(s.cells_per_month(), 0);
    assert_eq!(s.seeds_per_month(), 0);
    assert_eq!((s.days_per_day(), s.removals_per_day(), s.months_per_pass()), (1.0, 4.0, 6));
}

/// Behaviour: when the exemplar is not found, nothing changes, not even the derived counts. Why: the original returns before it reads or derives anything.
#[test]
fn missing_exemplar_changes_nothing() {
    let other = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    let s = tuned(other, 64, 1024.0, |h| int(h, 0x8761_abd0, 8));
    assert_eq!((s.cells_per_month(), s.seeds_per_month(), s.months_per_pass()), (1, 5, 6));
}
