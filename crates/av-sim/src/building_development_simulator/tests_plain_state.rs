//! The plain-data state of the building development simulator: thread-safety, typed load errors and the save
//! round trip.
use super::*;
use av_testkit::RamSegment;
use framework::Object;

const KEY: (u32, u32, u32) = (CLSID_BUILDING_DEVELOPMENT_SIMULATOR, 0, 1);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn building_development_state_is_send_and_sync() {
    assert_send_sync::<BuildingDevState>();
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    sim: Rc<BuildingDevelopmentSimulator>,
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

fn probe(record: Vec<u8>) -> (Result<(), LoadError>, Rc<BuildingDevelopmentSimulator>) {
    GROWTH_MARKS.with(|m| m.borrow_mut().clear());
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { sim: BuildingDevelopmentSimulator::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    let r = probe.result.borrow_mut().take().expect("the probe was read");
    (r, probe.sim.clone())
}

/// A record that holds the version, a null building map and a null demand, then `words` as little-endian u32s.
fn record(version: u16, words: &[u32]) -> Vec<u8> {
    let mut rec = version.to_le_bytes().to_vec();
    for w in [0, 0].iter().chain(words) {
        rec.extend_from_slice(&w.to_le_bytes());
    }
    rec
}

/// A simulator with a status entry and the three cheat flags set, written through the segment.
fn written() -> Vec<u8> {
    let a = BuildingDevelopmentSimulator::new();
    a.map_a0_mut().insert(BuildingDevelopmentSimulator_DeveloperType(3), 1);
    a.set_cheat_ignore_plumbing_flag(1);
    a.set_cheat_ignore_power_flag(0);
    a.set_cheat_ignore_caps_flag(1);
    GROWTH_MARKS.with(|m| m.borrow_mut().clear());
    let seg = RamSegment::new();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

/// Behaviour: a record of any version other than 4 is refused with the version it carries, and the simulator is
/// not marked as loaded. Why: the original returns false before it reads anything else.
#[test]
fn other_versions_are_a_typed_error() {
    let (r, b) = probe(record(5, &[]));
    assert_eq!(r, Err(LoadError::UnsupportedVersion { expected: 4, got: 5 }));
    assert_eq!(b.loaded_from_save(), 0);
}

/// Behaviour: a list count above the limit is refused with the count and the limit, and nothing is added.
/// Why: the count comes from the file and must not drive an unbounded loop.
#[test]
fn oversized_list_count_is_a_typed_error() {
    let (r, b) = probe(record(4, &[MAX_VECTOR_COUNT + 1]));
    assert_eq!(r, Err(LoadError::CountExceedsLimit { count: MAX_VECTOR_COUNT + 1, max: MAX_VECTOR_COUNT }));
    assert!(b.developers.borrow().is_empty());
}

/// Behaviour: a record cut short at any byte fails to load and never panics.
/// Why: the original Read returns false when the stream cannot supply what the record announces.
#[test]
fn every_truncated_record_fails_without_panic() {
    let rec = written();
    for cut in 0..rec.len() {
        assert!(probe(rec[..cut].to_vec()).0.is_err(), "a record cut at {cut} of {} bytes must not load", rec.len());
    }
    assert_eq!(probe(rec).0, Ok(()));
}

/// Behaviour: every saved entry and flag is stored back into the state by a load.
/// Why: the typed reader must not drop a field that the plain read stored.
#[test]
fn load_restores_every_saved_field() {
    let (r, b) = probe(written());
    assert_eq!(r, Ok(()));
    assert_eq!(b.loaded_from_save(), 1);
    assert_eq!(b.map_a0_ref().get(&BuildingDevelopmentSimulator_DeveloperType(3)), Some(&1));
    assert_eq!((b.cheat_ignore_plumbing_flag(), b.cheat_ignore_power_flag(), b.cheat_ignore_caps_flag()), (1, 0, 1));
}

/// Behaviour: writing a loaded simulator reproduces the bytes it was loaded from.
/// Why: the save format must stay identical to the original's whatever the in-memory layout.
#[test]
fn save_load_save_is_byte_identical() {
    let rec = written();
    let (r, b) = probe(rec.clone());
    assert_eq!(r, Ok(()));
    let again = RamSegment::new();
    assert!(again.write(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2).unwrap(), rec);
}

/// Behaviour: the getters and setters of the plain fields and the scoped views share one state.
/// Why: the fields used to be independent cells and now live in one struct.
#[test]
fn accessors_share_the_single_state() {
    let b = BuildingDevelopmentSimulator::new();
    b.set_demand_factor(1.5);
    b.stage_multipliers_mut().push(2.0);
    assert_eq!(b.st.borrow().demand_factor, 1.5);
    assert_eq!(b.st.borrow().stage_multipliers, vec![2.0]);
}
