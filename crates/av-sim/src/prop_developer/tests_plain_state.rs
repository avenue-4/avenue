//! The plain-data state of the prop developer: thread-safety, typed load errors and the save round trip.
use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;
use framework::Object;

const KEY: (u32, u32, u32) = (CLSID_PROP_DEVELOPER, 0, 1);

fn assert_send_sync<T: Send + Sync>() {}

/// Behaviour: the developer's state holds no `Cell`, `RefCell` or COM pointer.
/// Why: the shell keeps all of it behind one cell so it can be moved to worker threads.
#[test]
fn prop_developer_state_is_send_and_sync() {
    assert_send_sync::<PropDeveloperState>();
}

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    seg.register_class(CLSID_WEALTH_REQUESTER, || WealthRequester::new() as Rc<dyn Serializable>);
    seg
}

/// A developer with distinct values in every saved scalar and one requester.
fn filled() -> Rc<PropDeveloper> {
    let d = developer();
    d.put_run_state(2);
    {
        let mut it = d.it_mut();
        it.byte_0 = 1;
        it.value_4 = 3;
        it.value_8 = 5;
        it.rect.right = 7;
    }
    d.put_batch_start_index(4);
    d.put_batch_mode(1);
    d.put_batch_size(6);
    d.put_tick_accumulator(99);
    d.put_is_night(true);
    d.put_signs_labels_visible(false);
    d.put_wealth_requester_added(true);
    d.add_prop_requester(Some(&new_wealth_requester()));
    d
}

fn written(seg: &RamSegment, d: &PropDeveloper) -> Vec<u8> {
    assert!(seg.write(d, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

/// Reads a record through `read_checked` and keeps the typed result for the test to inspect.
struct Probe {
    dev: Rc<PropDeveloper>,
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

fn probe_in(seg: &RamSegment, record: Vec<u8>) -> (Result<(), LoadError>, Rc<PropDeveloper>) {
    seg.set_record(KEY.0, KEY.1, KEY.2, record);
    let probe = Probe { dev: developer(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    let r = probe.result.borrow_mut().take().expect("the probe was read");
    (r, probe.dev.clone())
}

fn probe(record: Vec<u8>) -> (Result<(), LoadError>, Rc<PropDeveloper>) {
    probe_in(&segment(), record)
}

/// Behaviour: a record of a version below 4 is refused with the version it carries.
/// Why: the original returns false for anything older than version 4.
#[test]
fn old_versions_are_a_typed_error() {
    assert_eq!(probe(3u16.to_le_bytes().to_vec()).0, Err(LoadError::UnsupportedVersion { expected: 5, got: 3 }));
}

/// Behaviour: a requester count above the accepted limit is refused with the count and the limit, and nothing is allocated.
/// Why: the count comes from the file and must not size an allocation.
#[test]
fn oversized_requester_count_is_a_typed_error() {
    let seg = segment();
    let mut rec = written(&seg, &filled());
    // version u16 + run state i8 + 29-byte iterator + wealth flag u8, then the requester count.
    let at = 2 + 1 + 29 + 1;
    rec[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    let (r, dev) = probe(rec);
    assert_eq!(r, Err(LoadError::CountExceedsLimit { count: u32::MAX, max: MAX_SAVED_REQUESTERS }));
    assert!(dev.requesters.borrow().is_empty());
}

/// Behaviour: a record cut short anywhere is an error, never a panic.
/// Why: a damaged save must fail the load cleanly.
#[test]
fn truncated_record_is_an_error_at_every_length() {
    let seg = segment();
    let full = written(&seg, &filled());
    for len in 0..full.len() {
        let (r, _) = probe(full[..len].to_vec());
        assert!(r.is_err(), "cut at {len} of {} loaded", full.len());
    }
}

/// Behaviour: save, load, save gives the same bytes, and every accessor of the loaded developer matches the original.
/// Why: the save format is the original's and the state must come back whole.
#[test]
fn save_load_save_is_byte_identical_with_accessor_parity() {
    let a = filled();
    // The requester objects live in the segment, so the same segment writes and reads.
    let seg = segment();
    let bytes = written(&seg, &a);
    let (r, b) = probe_in(&seg, bytes.clone());
    assert_eq!(r, Ok(()));
    // A fresh segment so object ids are assigned from 1 again, exactly as in the first save.
    let seg2 = segment();
    assert_eq!(written(&seg2, &b), bytes);
    assert_eq!(b.run_state(), a.run_state());
    assert_eq!(b.it(), a.it());
    assert_eq!(b.batch_start_index(), a.batch_start_index());
    assert_eq!(b.batch_mode(), a.batch_mode());
    assert_eq!(b.batch_size(), a.batch_size());
    assert_eq!(b.tick_accumulator(), a.tick_accumulator());
    assert_eq!(b.is_night(), a.is_night());
    assert_eq!(b.signs_labels_visible(), a.signs_labels_visible());
    assert_eq!(b.wealth_requester_added(), a.wealth_requester_added());
    assert_eq!(b.requesters.borrow().len(), a.requesters.borrow().len());
}
