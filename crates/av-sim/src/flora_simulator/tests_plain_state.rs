//! The plain-data state of the flora simulator: thread-safety, checked loading and the save round trip.
use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_FLORA_SIMULATOR, 0, 1);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn flora_state_is_send_and_sync() {
    assert_send_sync::<FloraState>();
}

fn filled() -> Rc<FloraSimulator> {
    let s = FloraSimulator::new();
    s.set_flora_enabled(0);
    s.set_seeding_cheat(1);
    s.set_city_size_x(512.0);
    s.set_cell_count_x(32);
    s.set_sim_day(99);
    s.set_cells_per_month(20);
    s.set_byte_74(1);
    s.st.borrow_mut().iterator.modulus = 512;
    s.st.borrow_mut().iterator.cells = vec![0x0102, 0x0304];
    let _ = s.st.borrow_mut().random.random_double_uniform();
    s.set_day_fraction(0.25);
    s.set_burnt_to_remove(1.5);
    s
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    sim: Rc<FloraSimulator>,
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
        /// The flora simulator's class.
        return CLSID_FLORA_SIMULATOR
    }
}

fn probe_result(record: Vec<u8>) -> Result<(), LoadError> {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { sim: FloraSimulator::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    probe.result.borrow_mut().take().expect("the probe was read")
}

fn written(s: &FloraSimulator) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(s, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

/// Behaviour: a record of another version is refused with the version it carries.
/// Why: the original returns false before it reads anything else.
#[test]
fn wrong_version_is_a_typed_error() {
    assert_eq!(probe_result(3u16.to_le_bytes().to_vec()), Err(LoadError::UnsupportedVersion { expected: 2, got: 3 }));
}

/// Behaviour: a burnt-flora count above the limit is refused without panic.
/// Why: the original fails the load instead of reading that many occupants.
#[test]
fn oversized_burnt_count_fails_the_load() {
    let mut rec = written(&filled());
    let at = rec.len() - 12;
    rec[at..at + 4].copy_from_slice(&10_000_000u32.to_le_bytes());
    assert_eq!(probe_result(rec), Err(LoadError::StreamError));
}

/// Behaviour: a record cut short at any byte fails to load and never panics.
/// Why: the original Read returns false when the stream cannot supply what the record announces.
#[test]
fn every_truncated_record_fails_without_panic() {
    let rec = written(&filled());
    for cut in 0..rec.len() {
        assert!(
            probe_result(rec[..cut].to_vec()).is_err(),
            "a record cut at {cut} of {} bytes must not load",
            rec.len()
        );
    }
    assert_eq!(probe_result(rec), Ok(()));
}

/// Behaviour: writing a loaded simulator reproduces the bytes it was loaded from.
/// Why: the save format must stay identical to the original's whatever the in-memory layout.
#[test]
fn save_load_save_is_byte_identical() {
    let rec = written(&filled());
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec.clone());
    let loaded = FloraSimulator::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(written(&loaded), rec);
}

/// Behaviour: every scalar of the record lands in the state. Why: a read that is dropped instead of stored would
/// still round-trip the bytes of the other fields while silently losing this one.
#[test]
fn every_read_scalar_is_stored() {
    let a = filled();
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, written(&a));
    let b = FloraSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    let (x, y) = (a.st.borrow(), b.st.borrow());
    assert_eq!(
        (x.flora_enabled, x.seeding_enabled, x.seeding_cheat, x.preserve_flora),
        (y.flora_enabled, y.seeding_enabled, y.seeding_cheat, y.preserve_flora)
    );
    assert_eq!(
        (x.city_size_x, x.city_size_z, x.cell_count_x, x.cell_count_z),
        (y.city_size_x, y.city_size_z, y.cell_count_x, y.cell_count_z)
    );
    assert_eq!(
        (x.sim_day, x.months_per_pass, x.cells_per_month, x.seeds_per_month, x.byte_74),
        (y.sim_day, y.months_per_pass, y.cells_per_month, y.seeds_per_month, y.byte_74)
    );
    assert_eq!((x.day_fraction, x.burnt_to_remove), (y.day_fraction, y.burnt_to_remove));
    assert_eq!(x.iterator, y.iterator);
}

/// Behaviour: the getters and setters of the plain fields share one state. Why: the fields used to be independent
/// cells and now live in one struct.
#[test]
fn accessors_share_the_single_state() {
    let s = FloraSimulator::new();
    s.set_sim_day(5);
    s.set_city_size_z(3.5);
    assert_eq!((s.st.borrow().sim_day, s.st.borrow().city_size_z), (5, 3.5));
    s.st.borrow_mut().days_per_day = 2.0;
    assert_eq!(s.days_per_day(), 2.0);
}
