//! The plain-data state of the neighbors simulator: thread-safety, checked loading and the save round trip.
use super::tests_connections::{KEY, segment};
use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn neighbors_state_is_send_and_sync() {
    assert_send_sync::<NeighborsState>();
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    sim: Rc<NeighborsSimulator>,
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
        /// The neighbors simulator's class.
        return CLSID_NEIGHBORS_SIMULATOR
    }
}

fn probe_result(seg: &RamSegment, record: Vec<u8>) -> Result<(), LoadError> {
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { sim: NeighborsSimulator::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    probe.result.borrow_mut().take().expect("the probe was read")
}

fn written() -> (World, Rc<RamSegment>, Vec<u8>) {
    let w = World::new();
    w.connect(1, (-1, 10), (3, 4));
    w.connect(4, (10, -1), (4, 3));
    let seg = segment();
    assert!(seg.write(&*w.sim, KEY.0, KEY.1, KEY.2));
    let record = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    (w, seg, record)
}

/// Behaviour: a record of another version is refused with the version it carries.
/// Why: the original returns false before it reads anything else.
#[test]
fn wrong_version_is_a_typed_error() {
    let (_w, seg, mut record) = written();
    record[..2].copy_from_slice(&1u16.to_le_bytes());
    assert_eq!(probe_result(&seg, record), Err(LoadError::UnsupportedVersion { expected: 2, got: 1 }));
}

/// Behaviour: a connection count above the limit is refused and reported with the count.
/// Why: no city has that many connections, so the record is broken.
#[test]
fn oversized_connection_count_is_a_typed_error() {
    let (_w, seg, mut record) = written();
    record[2..6].copy_from_slice(&5_000_000u32.to_le_bytes());
    assert_eq!(
        probe_result(&seg, record),
        Err(LoadError::CountExceedsLimit { count: 5_000_000, max: MAX_VECTOR_COUNT })
    );
}

/// Behaviour: a record cut short at any byte fails to load and never panics.
/// Why: the original Read returns false when the stream cannot supply what the record announces.
#[test]
fn every_truncated_record_fails_without_panic() {
    let (_w, seg, record) = written();
    for cut in 0..record.len() {
        let r = probe_result(&seg, record[..cut].to_vec());
        assert!(r.is_err(), "a record cut at {cut} of {} bytes must not load", record.len());
    }
    assert_eq!(probe_result(&seg, record), Ok(()));
}

/// Behaviour: writing a loaded simulator reproduces the bytes it was loaded from.
/// Why: the save format must stay identical to the original's whatever the in-memory layout.
#[test]
fn save_load_save_is_byte_identical() {
    let (_w, seg, record) = written();
    let loaded = NeighborsSimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(loaded.connections.borrow().len(), 2);
    let again = segment();
    assert!(again.write(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2).unwrap(), record);
}

/// Behaviour: the getters and setters of the plain fields share one state, the curve and the deal iterators
/// included. Why: the fields used to be independent cells and now live in one struct.
#[test]
fn accessors_share_the_single_state() {
    let s = NeighborsSimulator::new();
    assert_eq!(s.local_deals_dirty(), 1, "a new simulator starts with its local deals dirty");
    s.set_enabled(1);
    s.set_import_export_dirty(1);
    assert_eq!((s.st.borrow().enabled, s.st.borrow().import_export_dirty), (1, 1));
    s.st.borrow_mut().deal_iters.push(3);
    assert_eq!(s.st.borrow().deal_iters, vec![3]);
}
