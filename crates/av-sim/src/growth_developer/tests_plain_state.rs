//! The plain-data state of the growth developer: thread-safety, typed load errors and the save round trip.
use super::tests_support::*;
use super::*;
use ::av_lib::sim_grid::SimGrid;
use av_testkit::RamSegment;
use framework::Object;

const KEY: (u32, u32, u32) = (CLSID_GROWTH_DEVELOPER, 0, 1);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn growth_developer_state_is_send_and_sync() {
    assert_send_sync::<GrowthDeveloperState>();
}

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    seg.register_class(0x49b9_e602, || SimGrid::<u8>::new() as Rc<dyn Serializable>);
    seg.register_class(0x49b9_e605, || SimGrid::<i16>::new() as Rc<dyn Serializable>);
    seg.register_class(0x49b9_e604, || SimGrid::<u16>::new() as Rc<dyn Serializable>);
    seg
}

fn filled() -> Rc<GrowthDeveloper> {
    let d = developer(1, 2);
    d.set_last_population_demand(-17);
    d.set_total_capacity(1234);
    d.zoned_cell_count_map.borrow().as_ref().unwrap().set_tract_value(1, 0, 3);
    d.desirability_map.borrow().as_ref().unwrap().set_tract_value(0, 1, -9);
    d.population_map.borrow().as_ref().unwrap().set_tract_value(1, 1, 55);
    d.capacity_map.borrow().as_ref().unwrap().set_tract_value(0, 0, 400);
    d.max_capacity_map.borrow().as_ref().unwrap().set_tract_value(1, 0, 800);
    d
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    sim: Rc<GrowthDeveloper>,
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

/// Reads `record` through `seg`, which must be the segment that holds the grid bodies the record refers to.
fn probe_in(seg: &Rc<RamSegment>, record: Vec<u8>) -> (Result<(), LoadError>, Rc<GrowthDeveloper>) {
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { sim: GrowthDeveloper::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    let r = probe.result.borrow_mut().take().expect("the probe was read");
    (r, probe.sim.clone())
}

/// Reads a record that carries no grid, so a fresh segment is enough.
fn probe(record: Vec<u8>) -> (Result<(), LoadError>, Rc<GrowthDeveloper>) {
    probe_in(&segment(), record)
}

/// A segment holding a saved developer: the main record and the bodies of the grids it refers to.
fn written() -> (Rc<RamSegment>, Vec<u8>) {
    let seg = segment();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    (seg, rec)
}

/// Behaviour: a record of any version other than 1 is refused with the version it carries.
/// Why: the original proceeds only for version 1.
#[test]
fn other_versions_are_a_typed_error() {
    for v in [0u16, 2, 9] {
        assert_eq!(
            probe(v.to_le_bytes().to_vec()).0,
            Err(LoadError::UnsupportedVersion { expected: 1, got: u32::from(v) })
        );
    }
}

/// Behaviour: a record cut short at any byte fails to load and never panics.
/// Why: the original Read returns false when the stream cannot supply what the record announces.
#[test]
fn every_truncated_record_fails_without_panic() {
    let (seg, rec) = written();
    for cut in 0..rec.len() {
        assert!(
            probe_in(&seg, rec[..cut].to_vec()).0.is_err(),
            "a record cut at {cut} of {} bytes must not load",
            rec.len()
        );
    }
    assert_eq!(probe_in(&seg, rec).0, Ok(()));
}

/// Behaviour: the demand and the capacity are stored back into the state by a load.
/// Why: the typed reader must not drop a field that the plain read stored.
#[test]
fn load_restores_the_scalars() {
    let (seg, rec) = written();
    let (r, d) = probe_in(&seg, rec);
    assert_eq!(r, Ok(()));
    assert_eq!((d.last_population_demand(), d.total_capacity()), (-17, 1234));
    assert_eq!(d.capacity_map.borrow().as_ref().unwrap().get_tract_value(0, 0), 400);
}

/// Behaviour: writing a loaded developer reproduces the bytes it was loaded from.
/// Why: the save format must stay identical to the original's whatever the in-memory layout.
#[test]
fn save_load_save_is_byte_identical() {
    let (seg, rec) = written();
    let loaded = GrowthDeveloper::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    let again = segment();
    assert!(again.write(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2).unwrap(), rec);
}

/// Behaviour: the getters and setters of the plain fields and the scoped views share one state.
/// Why: the fields used to be independent cells and now live in one struct.
#[test]
fn accessors_share_the_single_state() {
    let d = GrowthDeveloper::new();
    d.set_total_capacity(5);
    d.subjective_low_mut().push(3);
    assert_eq!(d.st.borrow().total_capacity, 5);
    assert_eq!(d.st.borrow().subjective_low, vec![3]);
}
