//! The plain-data state of the tract developer: thread-safety, typed load errors and the save round trip.
use super::*;
use av_testkit::RamSegment;
use framework::Object;

const KEY: (u32, u32, u32) = (1, 2, 3);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
/// behind one cell so it can be moved to worker threads and compared as plain data.
#[test]
fn tract_developer_state_is_send_and_sync() {
    assert_send_sync::<TractDeveloperState>();
}

/// A developer with every saved field set to a distinct value.
fn filled() -> Rc<TractDeveloper> {
    let t = TractDeveloper::new();
    *t.active_styles_mut() = vec![0x2000, 0x2002];
    t.current_style_index.set(1);
    t.set_years_since_style_change(4);
    t.one_style_at_a_time.set(0);
    t.set_years_between_style_changes(7);
    t
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    sim: Rc<TractDeveloper>,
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

fn probe(record: Vec<u8>) -> (Result<(), LoadError>, Rc<TractDeveloper>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { sim: TractDeveloper::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    let r = probe.result.borrow_mut().take().expect("the probe was read");
    (r, probe.sim.clone())
}

fn written() -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

/// Behaviour: a record newer than version 3 is refused with the version it carries.
/// Why: the original returns false before it reads anything else.
#[test]
fn newer_version_is_a_typed_error() {
    assert_eq!(probe(4u16.to_le_bytes().to_vec()).0, Err(LoadError::UnsupportedVersion { expected: 3, got: 4 }));
}

/// Behaviour: a style count above the accepted limit is refused with the count and the limit, and no style is kept.
/// Why: the count comes from the file and must not size an allocation.
#[test]
fn oversized_style_count_is_a_typed_error() {
    let mut rec = 3u16.to_le_bytes().to_vec();
    rec.extend_from_slice(&0i32.to_le_bytes());
    rec.extend_from_slice(&0i32.to_le_bytes());
    rec.push(1);
    rec.extend_from_slice(&(MAX_SAVED_STYLES + 1).to_le_bytes());
    let (r, t) = probe(rec);
    assert_eq!(r, Err(LoadError::CountExceedsLimit { count: MAX_SAVED_STYLES + 1, max: MAX_SAVED_STYLES }));
    assert!(t.active_styles_ref().is_empty());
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

/// Behaviour: every saved scalar is stored back into the state by a load.
/// Why: the typed reader must not drop a field that the plain read stored.
#[test]
fn load_restores_every_saved_field() {
    let (r, t) = probe(written());
    assert_eq!(r, Ok(()));
    assert_eq!(*t.active_styles_ref(), vec![0x2000, 0x2002]);
    assert_eq!(t.current_style_index.get(), 1);
    assert_eq!(t.years_since_style_change(), 4);
    assert_eq!(t.one_style_at_a_time.get(), 0);
    assert_eq!(t.years_between_style_changes(), 7);
}

/// Behaviour: writing a loaded developer reproduces the bytes it was loaded from.
/// Why: the save format must stay identical to the original's whatever the in-memory layout.
#[test]
fn save_load_save_is_byte_identical() {
    let rec = written();
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec.clone());
    let loaded = TractDeveloper::new();
    assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
    let again = RamSegment::new();
    assert!(again.write(&*loaded, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2).unwrap(), rec);
}

/// Behaviour: the getters and setters of the plain fields and the scoped views share one state.
/// Why: the fields used to be independent cells and now live in one struct.
#[test]
fn accessors_share_the_single_state() {
    let t = TractDeveloper::new();
    t.set_tract_capacity(5);
    t.tunable_styles_mut().push(9);
    assert_eq!(t.st.borrow().tract_capacity, 5);
    assert_eq!(t.st.borrow().tunable_styles, vec![9]);
}
