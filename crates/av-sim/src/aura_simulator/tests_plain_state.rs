//! The plain-data state of the aura simulator: thread-safety, checked loading and the save round trip.

use super::tests_support::*;
use super::*;
use ::av_lib::sim_grid::SimGrid;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_AURA_SIMULATOR, 0, 1);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn aura_state_is_send_and_sync() {
    assert_send_sync::<AuraState>();
}

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    let i8s = Serializable::get_gzclsid(&*SimGrid::<i8>::new());
    let i16s = Serializable::get_gzclsid(&*SimGrid::<i16>::new());
    seg.register_class(i8s, || SimGrid::<i8>::new() as Rc<dyn Serializable>);
    seg.register_class(i16s, || SimGrid::<i16>::new() as Rc<dyn Serializable>);
    seg
}

fn filled() -> Rc<AuraSimulator> {
    let s = AuraSimulator::new();
    for (slot, v) in [(&s.aura_grid, 1i8), (&s.grid_68, 2), (&s.transient_aura_grid, 3), (&s.grid_78, 4)] {
        *slot.borrow_mut() = Some(grid::<i8>(4, 8, v));
    }
    for (slot, v) in [(&s.park_map, 500i16), (&s.grid_80, 600), (&s.landmark_map, 700)] {
        *slot.borrow_mut() = Some(grid::<i16>(4, 8, v));
    }
    s.grid_map.borrow_mut().insert(42, Some(grid::<i16>(4, 8, -42)));
    s.set_value_d0(11);
    s.set_mayor_rating(-12);
    s.st.borrow_mut().max_rating_point = GridPoint { x: 6, y: 2 };
    s.set_max_rating(90);
    s.st.borrow_mut().min_rating_point = GridPoint { x: 2, y: 6 };
    s.set_min_rating(-90);
    s.st.borrow_mut().hotspot_list.push_back(Hotspot { x: 1, z: 2, value: 30 });
    s
}

/// Reads a record through `read_state_checked` and keeps the typed result for the test to inspect.
struct Probe {
    sim: Rc<AuraSimulator>,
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
    framework::gzclsid! {
        /// The aura simulator's class.
        return CLSID_AURA_SIMULATOR
    }
}

fn probe_result(seg: &RamSegment, record: Vec<u8>) -> Result<(), LoadError> {
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { sim: AuraSimulator::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    probe.result.borrow_mut().take().expect("the probe was read")
}

fn written() -> (Rc<RamSegment>, Vec<u8>) {
    let seg = segment();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    let record = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    (seg, record)
}

/// Behaviour: a record older than version 8 is refused with the version it carries.
/// Why: the original returns false before it reads anything else.
#[test]
fn old_version_is_a_typed_error() {
    let (seg, _) = written();
    assert_eq!(
        probe_result(&seg, 7u16.to_le_bytes().to_vec()),
        Err(LoadError::UnsupportedVersion { expected: 8, got: 7 })
    );
}

/// Behaviour: a keyed-grid count above the limit is refused and reported with the count.
/// Why: the original returns false for it instead of reading that many grids.
#[test]
fn oversized_grid_count_is_a_typed_error() {
    let (seg, mut record) = written();
    // 2 bytes of version, then seven 4-byte object ids, then the keyed grid count.
    record[30..34].copy_from_slice(&5000u32.to_le_bytes());
    assert_eq!(probe_result(&seg, record), Err(LoadError::CountExceedsLimit { count: 5000, max: MAX_SAVED_GRIDS }));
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

/// Behaviour: writing a loaded simulator reproduces the bytes it was loaded from.
/// Why: the save format must stay identical to the original's whatever the in-memory layout.
#[test]
fn save_load_save_is_byte_identical() {
    let (seg, record) = written();
    let loaded = AuraSimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    let again = segment();
    assert!(again.write(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2).unwrap(), record);
}

/// Behaviour: the getters and setters of the plain fields share one state, so a write through one handle is
/// seen by every later read. Why: the fields used to be independent cells and now live in one struct.
#[test]
fn accessors_share_the_single_state() {
    let s = AuraSimulator::new();
    s.set_idle_state(5);
    s.set_mayor_rating(-3);
    assert_eq!((s.st.borrow().idle_state, s.st.borrow().mayor_rating), (5, -3));
    s.st.borrow_mut().tax_rates[2] = 0.5;
    assert_eq!(s.st.borrow().tax_rates[2], 0.5);
    assert_eq!(s.st.borrow().tax_rates[0], -1.0);
}
