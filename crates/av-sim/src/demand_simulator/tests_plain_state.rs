//! The plain-data state of the demand simulator: thread-safety, checked loading and the save round trip.
use super::*;
use ::av_lib::demand::CLSID_DEMAND;
use ::av_lib::demand::Demand;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_DEMAND_SIMULATOR, 0, 1);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn demand_state_is_send_and_sync() {
    assert_send_sync::<DemandState>();
}

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    seg.register_class(CLSID_DEMAND, || Demand::gzcom_create() as Rc<dyn Serializable>);
    seg
}

fn filled() -> Rc<DemandSimulator> {
    let a = DemandSimulator::new();
    a.set_economy_modifiers([1.5, -2.25, 4.0, 0.5]);
    for id in [0x1000u32, 0x1001] {
        let d = Demand::gzcom_create();
        d.id.set(id);
        d.supply_value.set(12.5);
        a.demands.borrow_mut().insert(id, d as Rc<dyn DemandInterface>);
    }
    DemandSimulator::zero_census_info(&mut a.st.borrow_mut().census);
    a.st.borrow_mut().census.insert(0x1011, 2927.5);
    a
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    sim: Rc<DemandSimulator>,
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
        /// The demand simulator's class.
        return CLSID_DEMAND_SIMULATOR
    }
}

fn probe_result(seg: &RamSegment, record: Vec<u8>) -> Result<(), LoadError> {
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { sim: DemandSimulator::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    probe.result.borrow_mut().take().expect("the probe was read")
}

fn written() -> (Rc<RamSegment>, Vec<u8>) {
    let seg = segment();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    let record = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    (seg, record)
}

/// Behaviour: a record newer than version 2 is refused with the version it carries, and the save flag stays clear.
/// Why: the original returns false before it reads anything else.
#[test]
fn newer_version_is_a_typed_error() {
    let (seg, _) = written();
    assert_eq!(
        probe_result(&seg, 3u16.to_le_bytes().to_vec()),
        Err(LoadError::UnsupportedVersion { expected: 2, got: 3 })
    );
}

/// Behaviour: a demand count above the limit is refused and reported with the count.
/// Why: the original returns false for it instead of reading that many demands.
#[test]
fn oversized_demand_count_is_a_typed_error() {
    let (seg, mut record) = written();
    // 2 bytes of version, four 4-byte floats, then the demand count.
    record[18..22].copy_from_slice(&0x1_0001u32.to_le_bytes());
    assert_eq!(
        probe_result(&seg, record),
        Err(LoadError::CountExceedsLimit { count: 0x1_0001, max: MAX_SAVED_ENTRIES })
    );
}

/// Behaviour: a record cut short at any byte fails to load and never panics.
/// Why: the original Read returns false when the stream cannot supply what the record announces.
#[test]
fn every_truncated_record_fails_without_panic() {
    let (seg, record) = written();
    for cut in 0..record.len() {
        let r = probe_result(&seg, record[..cut].to_vec());
        assert!(r.is_err(), "a record cut at {cut} of {} bytes must not load", record.len());
    }
    assert_eq!(probe_result(&seg, record), Ok(()));
}

/// Behaviour: writing a loaded simulator reproduces the bytes it was loaded from, and the four floats and the
/// census land in the state. Why: the save format must stay identical to the original's whatever the in-memory
/// layout, and a read that is not stored would still round-trip the other fields.
#[test]
fn save_load_save_is_byte_identical() {
    let (seg, record) = written();
    let loaded = DemandSimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(loaded.economy_modifiers(), [1.5, -2.25, 4.0, 0.5]);
    assert_eq!(loaded.st.borrow().census.get(&0x1011), Some(&2927.5));
    assert_eq!(loaded.loaded_from_save(), 1);
    let again = segment();
    assert!(again.write(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2).unwrap(), record);
}

/// Behaviour: the getters and setters of the plain fields share one state. Why: the fields used to be independent
/// cells and now live in one struct.
#[test]
fn accessors_share_the_single_state() {
    let s = DemandSimulator::new();
    s.set_idle_state(2);
    s.set_history_days(30);
    assert_eq!((s.st.borrow().idle_state, s.st.borrow().history_days), (2, 30));
    s.st.borrow_mut().salary_weights[3] = 7;
    assert_eq!(s.st.borrow().salary_weights[3], 7);
    assert_eq!(s.st.borrow().connection_weights.len(), 13);
}
