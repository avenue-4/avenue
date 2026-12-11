//! The plain-data state of the residential simulator: thread-safety, typed load errors and the save round trip.
use super::*;
use av_testkit::RamSegment;
use framework::Object;

const KEY: (u32, u32, u32) = (CLSID_RESIDENTIAL_SIMULATOR, 0, 1);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn residential_state_is_send_and_sync() {
    assert_send_sync::<ResidentialState>();
}

/// A simulator with distinct values in the saved scalars.
fn filled() -> Rc<ResidentialSimulator> {
    let s = ResidentialSimulator::new();
    s.set_population(54_321);
    s.set_new_population(77);
    s.set_daily_state(7);
    s.set_proximity_tract_size(2);
    s.set_population_tract_size(8);
    s.set_quality_tract_size(16);
    s.set_age_sum(0x0123_4567_89ab);
    s.set_global_auto_budget_for_schools(true);
    s.set_global_auto_budget_for_hospitals(false);
    s
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    sim: Rc<ResidentialSimulator>,
    result: RefCell<Option<Result<(), LoadError>>>,
}
impl Object for Probe {}
impl Serializable for Probe {
    fn write(&self, _s: &dyn OStream) -> bool {
        false
    }
    fn read(&self, s: &dyn IStream) -> bool {
        let r = self.sim.read_checked(s);
        let ok = r.is_ok();
        *self.result.borrow_mut() = Some(r);
        ok
    }
    framework::gzclsid! {
        /// The probe's class.
        return 0x1234_5678
    }
}

fn probe(record: Vec<u8>) -> (Result<(), LoadError>, Rc<ResidentialSimulator>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { sim: ResidentialSimulator::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    let r = probe.result.borrow_mut().take().expect("the probe was read");
    (r, probe.sim.clone())
}

fn written_by(s: &ResidentialSimulator) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(s, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

/// Behaviour: a grade-map count above the limit is refused with the count and the limit, and no map is kept.
/// Why: the count comes from the file and must not size an allocation.
#[test]
fn oversized_grade_map_count_is_a_typed_error() {
    let plain = written_by(&ResidentialSimulator::new());
    let grown = ResidentialSimulator::new();
    grown.grids_a8.borrow_mut().push(None);
    let grown = written_by(&grown);
    let at = plain.iter().zip(&grown).position(|(a, b)| a != b).expect("the count differs");
    let mut rec = plain[..at].to_vec();
    rec.extend_from_slice(&(MAX_VECTOR_COUNT + 1).to_le_bytes());
    let (r, s) = probe(rec);
    assert_eq!(r, Err(LoadError::CountExceedsLimit { count: MAX_VECTOR_COUNT + 1, max: MAX_VECTOR_COUNT }));
    assert!(s.grids_a8.borrow().len() < 100);
}

/// Behaviour: a record cut short at any byte fails to load and never panics.
/// Why: the original Read returns false when the stream cannot supply what the record announces.
#[test]
fn every_truncated_record_fails_without_panic() {
    let rec = written_by(&filled());
    for cut in 0..rec.len() {
        assert!(probe(rec[..cut].to_vec()).0.is_err(), "a record cut at {cut} of {} bytes must not load", rec.len());
    }
    assert_eq!(probe(rec).0, Ok(()));
}

/// Behaviour: every saved scalar is stored back into the state by a load.
/// Why: the typed reader must not drop a field that the plain read stored.
#[test]
fn load_restores_every_saved_field() {
    let (r, s) = probe(written_by(&filled()));
    assert_eq!(r, Ok(()));
    assert_eq!(s.population(), 54_321);
    assert_eq!(s.new_population(), 77);
    assert_eq!(s.daily_state(), 7);
    assert_eq!(s.proximity_tract_size(), 2);
    assert_eq!(s.population_tract_size(), 8);
    assert_eq!(s.quality_tract_size(), 16);
    assert_eq!(s.age_sum(), 0x0123_4567_89ab);
    assert!(s.global_auto_budget_for_schools());
    assert!(!s.global_auto_budget_for_hospitals());
    assert_eq!(s.state_initialized(), 1);
}

/// Behaviour: writing a loaded simulator reproduces the bytes it was loaded from.
/// Why: the save format must stay identical to the original's whatever the in-memory layout.
#[test]
fn save_load_save_is_byte_identical() {
    let rec = written_by(&filled());
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec.clone());
    let loaded = ResidentialSimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(written_by(&loaded), rec);
}

/// Behaviour: the getters and setters of the plain fields and the scoped views share one state.
/// Why: the fields used to be independent cells and now live in one struct.
#[test]
fn accessors_share_the_single_state() {
    let s = ResidentialSimulator::new();
    s.set_age_sum(9);
    s.ids_528_mut().push(3);
    assert_eq!(s.st.borrow().age_sum, 9);
    assert_eq!(s.st.borrow().ids_528, vec![3]);
}
