//! The plain-data state of the plumbing simulator: thread-safety, checked loading and the save round trip.
use super::tests_save::{KEY, saved, segment};
use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn plumbing_state_is_send_and_sync() {
    assert_send_sync::<PlumbingState>();
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    sim: Rc<PlumbingSimulator>,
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
        /// The plumbing simulator's class.
        return CLSID_PLUMBING_SIMULATOR
    }
}

fn probe_result(seg: &RamSegment, record: Vec<u8>) -> Result<(), LoadError> {
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { sim: PlumbingSimulator::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    probe.result.borrow_mut().take().expect("the probe was read")
}

/// Offset of the two cell counts: version, then the two grids' object references.
const CELL_COUNTS_AT: usize = 2 + 4 + 4;
/// Offset of the producer count: the cell counts, the 32 x 32 map, the cycle count, the average pollution and the
/// 64-bit upkeep total.
const PRODUCER_COUNT_AT: usize = CELL_COUNTS_AT + 8 + 32 * 32 + 4 + 4 + 8;

fn written() -> (Rc<RamSegment>, Vec<u8>) {
    let seg = saved(&rig());
    let record = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    (seg, record)
}

/// Behaviour: a record of another version is refused with the version it carries.
/// Why: the original returns false before it reads anything else.
#[test]
fn wrong_version_is_a_typed_error() {
    let (seg, _) = written();
    assert_eq!(
        probe_result(&seg, 3u16.to_le_bytes().to_vec()),
        Err(LoadError::UnsupportedVersion { expected: 4, got: 3 })
    );
}

/// Behaviour: cell counts past the vector limit are refused with the dimensions they carry.
/// Why: the original validates them before allocating the map.
#[test]
fn oversized_cell_counts_are_a_typed_error() {
    let (seg, mut record) = written();
    record[CELL_COUNTS_AT..CELL_COUNTS_AT + 4].copy_from_slice(&2000u32.to_le_bytes());
    record[CELL_COUNTS_AT + 4..CELL_COUNTS_AT + 8].copy_from_slice(&2000u32.to_le_bytes());
    assert_eq!(probe_result(&seg, record), Err(LoadError::InvalidDimension { width: 2000, height: 2000 }));
}

/// Behaviour: a producer count above the limit is refused and reported with the count.
/// Why: no city holds that many producers, so the record is broken.
#[test]
fn oversized_producer_count_is_a_typed_error() {
    let (seg, mut record) = written();
    record[PRODUCER_COUNT_AT..PRODUCER_COUNT_AT + 4].copy_from_slice(&5_000_000u32.to_le_bytes());
    assert_eq!(
        probe_result(&seg, record),
        Err(LoadError::CountExceedsLimit { count: 5_000_000, max: MAX_VECTOR_COUNT })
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

/// Behaviour: writing a loaded simulator reproduces the bytes it was loaded from, and every counter lands in the
/// state. Why: the save format must stay identical to the original's whatever the in-memory layout, and a read that
/// is dropped instead of stored would still round-trip the other fields.
#[test]
fn save_load_save_is_byte_identical() {
    let (seg, record) = written();
    let loaded = PlumbingSimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!((loaded.cycle_count(), loaded.average_pollution(), loaded.upkeep_total()), (17, 23, 1 << 40));
    assert_eq!((loaded.num_polluted_water_sources(), loaded.water_demand()), (2, 5000));
    assert_eq!((loaded.num_pipes(), loaded.num_distressed_pipes(), loaded.num_burst_pipes()), (0, 4, 1));
    assert_eq!(
        (loaded.water_production_capacity(), loaded.water_consumed(), loaded.water_imported(), loaded.water_exported()),
        (11, 12, 13, 14)
    );
    assert!(loaded.st.borrow().scanning_iterator.is_some());
    let again = segment();
    assert!(again.write(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2).unwrap(), record);
}

/// Behaviour: the getters and setters of the plain fields share one state, curves and queues included.
/// Why: the fields used to be independent cells and now live in one struct.
#[test]
fn accessors_share_the_single_state() {
    let s = PlumbingSimulator::new();
    s.set_idle_state(4);
    s.set_max_flood_rings(9);
    assert_eq!((s.st.borrow().idle_state, s.st.borrow().max_flood_rings), (4, 9));
    s.st.borrow_mut().queue_98.push_back(QueuePoint { x: 1, z: 2 });
    assert_eq!(s.st.borrow().queue_98.len(), 1);
    assert_eq!(s.idle_state(), 4);
}
