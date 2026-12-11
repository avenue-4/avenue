//! The plain-data state of the zone developer: thread-safety, typed load errors and the save round trip.
use super::*;
use av_testkit::ram::RamSegment;
use framework::Object;

const KEY: (u32, u32, u32) = (0x498f_9b01, 0, 1);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the developer's state holds no `Cell`, `RefCell` or COM pointer.
/// Why: the shell keeps all of it behind one cell so it can be moved to worker threads.
#[test]
fn zone_developer_state_is_send_and_sync() {
    assert_send_sync::<ZoneDeveloperState>();
}

/// A developer with an empty lot grid of the given size.
fn with_grid(nx: usize, nz: usize) -> Rc<ZoneDeveloper> {
    let zd = ZoneDeveloper::new();
    *zd.lot_map.borrow_mut() = vec![vec![None; nz]; nx];
    zd
}

fn written(zd: &ZoneDeveloper) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(zd, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    dev: Rc<ZoneDeveloper>,
    result: RefCell<Option<Result<(), LoadError>>>,
}
impl Object for Probe {}
impl Serializable for Probe {
    fn write(&self, _s: &dyn OStream) -> bool {
        false
    }
    fn read(&self, s: &dyn IStream) -> bool {
        let r = self.dev.read_checked(s);
        let ok = r.is_ok();
        *self.result.borrow_mut() = Some(r);
        ok
    }
    framework::gzclsid! {
        /// The probe's class.
        return 0x1234_5678
    }
}

fn probe(record: Vec<u8>) -> (Result<(), LoadError>, Rc<ZoneDeveloper>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { dev: ZoneDeveloper::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    let r = probe.result.borrow_mut().take().expect("the probe was read");
    (r, probe.dev.clone())
}

fn header(version: u16, nx: u32, nz: u32) -> Vec<u8> {
    let mut b = version.to_le_bytes().to_vec();
    b.extend_from_slice(&nx.to_le_bytes());
    b.extend_from_slice(&nz.to_le_bytes());
    b
}

/// Behaviour: a record of any version other than 1 is refused with the version it carries.
/// Why: the original proceeds only for version 1.
#[test]
fn other_versions_are_a_typed_error() {
    assert_eq!(probe(header(2, 0, 0)).0, Err(LoadError::UnsupportedVersion { expected: 1, got: 2 }));
}

/// Behaviour: a grid side above the accepted limit is refused with the count and the limit, and no grid is allocated.
/// Why: the sizes come from the file and must not size an allocation.
#[test]
fn oversized_grid_is_a_typed_error() {
    let (r, dev) = probe(header(1, u32::MAX, 2));
    assert_eq!(r, Err(LoadError::CountExceedsLimit { count: u32::MAX, max: MAX_SAVED_LOT_GRID }));
    assert!(dev.lot_map.borrow().is_empty());
    assert_eq!(
        probe(header(1, 2, u32::MAX)).0,
        Err(LoadError::CountExceedsLimit { count: u32::MAX, max: MAX_SAVED_LOT_GRID })
    );
}

/// Behaviour: a record cut short anywhere is an error, never a panic.
/// Why: a damaged save must fail the load cleanly.
#[test]
fn truncated_record_is_an_error_at_every_length() {
    let full = written(&with_grid(2, 3));
    for len in 0..full.len() {
        let (r, _) = probe(full[..len].to_vec());
        assert!(r.is_err(), "cut at {len} of {} loaded", full.len());
    }
}

/// Behaviour: save, load, save gives the same bytes, and the loaded developer has the saved grid and the loaded flag.
/// Why: the save format is the original's and the state must come back whole.
#[test]
fn save_load_save_is_byte_identical_with_accessor_parity() {
    let a = with_grid(2, 3);
    let bytes = written(&a);
    assert_eq!(bytes, [header(1, 2, 3), vec![0u8; 6 * 4]].concat(), "six null cells follow the header");
    let (r, b) = probe(bytes.clone());
    assert_eq!(r, Ok(()));
    assert_eq!(written(&b), bytes);
    assert_eq!(b.lot_map.borrow().len(), 2);
    assert_eq!(b.lot_map.borrow()[0].len(), 3);
    assert_eq!(b.loaded_from_save(), 1);
    assert_eq!(a.loaded_from_save(), 0);
}
