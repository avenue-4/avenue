//! The plain-data records of the occupant manager: `Send + Sync`, a byte-identical save round trip, and typed load errors.
use super::*;
use av_testkit::RamSegment;

fn assert_send_sync<T: Send + Sync>() {}

const KEY: (u32, u32, u32) = (1, 2, 3);

/// Serializable stand-in that runs the manager's checked read and keeps its result.
struct ReadProbe {
    manager: Rc<OccupantManager>,
    result: RefCell<Option<Result<(), LoadError>>>,
}

impl Object for ReadProbe {
    framework::interfaces! { ReadProbe {
        dyn Serializable,
        dyn Object,
    } }
}

impl Serializable for ReadProbe {
    fn write(&self, ostream: &dyn OStream) -> bool {
        Serializable::write(&*self.manager, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        let r = self.manager.read_checked(istream);
        let ok = r.is_ok();
        *self.result.borrow_mut() = Some(r);
        ok
    }
    fn get_gzclsid(&self) -> u32 {
        0
    }
}

fn load(bytes: Vec<u8>) -> (Rc<OccupantManager>, Result<(), LoadError>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, bytes);
    let probe = ReadProbe { manager: OccupantManager::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    let r = probe.result.borrow_mut().take().expect("read ran");
    (probe.manager, r)
}

fn header_bytes(version: u16) -> Vec<u8> {
    let mut b = version.to_le_bytes().to_vec();
    for _ in 0..2 {
        b.extend(1.0f32.to_le_bytes());
    }
    for _ in 0..4 {
        b.extend(1i32.to_le_bytes());
    }
    b
}

/// Behaviour: the grid header, the manager state's header record and the type filter are `Send + Sync`. Why: the header is plain data and the filter keeps its type in an atomic, with no `Cell`.
#[test]
fn plain_records_are_send_and_sync() {
    assert_send_sync::<OccupantGridHeader>();
    assert_send_sync::<OccupantTypeFilter>();
}

/// Behaviour: a manager with a size saves, loads and saves again to identical bytes, with the same header. Why: the save format must stay exactly the original's.
#[test]
fn save_load_save_is_byte_identical() {
    let m = OccupantManager::new();
    assert!(m.set_city_size(4096.0, 2048.0));
    let seg = RamSegment::new();
    assert!(seg.write(&*m, KEY.0, KEY.1, KEY.2));
    let first = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    let (back, r) = load(first.clone());
    assert_eq!(r, Ok(()));
    assert_eq!(back.st.borrow().header, m.st.borrow().header);
    assert_eq!(back.st.borrow().header.om_cell_count, [64, 32]);
    let seg2 = RamSegment::new();
    assert!(seg2.write(&*back, KEY.0, KEY.1, KEY.2));
    assert_eq!(seg2.record(KEY.0, KEY.1, KEY.2).expect("record"), first);
}

/// Behaviour: any stream version other than 1 is `UnsupportedVersion`. Why: the layout is only known for version 1.
#[test]
fn wrong_version_is_an_error() {
    let (_, r) = load(header_bytes(2));
    assert_eq!(r, Err(LoadError::UnsupportedVersion { expected: 1, got: 2 }));
}

/// Behaviour: an oversized row count is `CountExceedsLimit`, a header cut short is `StreamError`; neither panics. Why: the counts come straight from the file.
#[test]
fn oversized_count_and_truncation_are_errors() {
    let mut b = header_bytes(1);
    b.extend(u32::MAX.to_le_bytes());
    let (_, r) = load(b);
    assert_eq!(
        r,
        Err(LoadError::CountExceedsLimit { count: u32::MAX, max: ::av_lib::load_save_help::MAX_VECTOR_COUNT })
    );
    let (_, r) = load(header_bytes(1)[..8].to_vec());
    assert_eq!(r, Err(LoadError::StreamError));
}

/// Behaviour: the type filter admits exactly the type it was last given. Why: the queries re-aim one shared filter per call.
#[test]
fn type_filter_admits_its_current_type() {
    let f = OccupantTypeFilter::new();
    f.occupant_type.store(7, Ordering::Relaxed);
    assert!(f.is_occupant_type_included(7));
    assert!(!f.is_occupant_type_included(8));
}
