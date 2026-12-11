//! The prop developer's save record.
use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_PROP_DEVELOPER, 0, 1);

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    seg.register_class(CLSID_WEALTH_REQUESTER, || WealthRequester::new() as Rc<dyn Serializable>);
    seg
}

fn saved() -> Rc<PropDeveloper> {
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

fn record(seg: &RamSegment, d: &PropDeveloper) -> Vec<u8> {
    assert!(seg.write(d, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

/// Behaviour: the record opens with version 5, the run state and the sweep position. Why: the original writes a `u16` 5, a signed byte and then the iterator.
#[test]
fn record_starts_with_version_and_run_state() {
    let rec = record(&segment(), &saved());
    assert_eq!(&rec[..4], &[5, 0, 2, 1]);
    assert_eq!(&rec[4..8], &3i32.to_le_bytes());
    assert_eq!(&rec[8..12], &5i32.to_le_bytes());
}

/// Behaviour: loading restores the sweep, the light pass, the night and sign switches and the requesters. Why: the original reads the fields in the order written.
#[test]
fn round_trip_restores_the_state() {
    let seg = segment();
    record(&seg, &saved());
    let b = developer();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(b.run_state(), 2);
    let it = b.it();
    assert_eq!((it.byte_0, it.value_4, it.value_8, it.rect.right), (1, 3, 5, 7));
    assert_eq!((b.batch_start_index(), b.batch_mode(), b.batch_size(), b.tick_accumulator()), (4, 1, 6, 99));
    assert!(b.is_night() && b.wealth_requester_added() && !b.signs_labels_visible());
    assert_eq!(b.requesters.borrow().len(), 1);
}

/// Behaviour: a version 4 save has no sign data, so signs stay as they were. Why: the original reads the sign switch and list only from version 5.
#[test]
fn version_four_has_no_sign_part() {
    let seg = segment();
    let mut rec = record(&seg, &developer());
    rec[0] = 4;
    rec.truncate(rec.len() - 5);
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = developer();
    b.put_signs_labels_visible(false);
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(!b.signs_labels_visible());
}

/// Behaviour: saves older than version 4 are refused. Why: the original returns false below version 4.
#[test]
fn old_versions_are_refused() {
    let seg = segment();
    seg.set_record(KEY.0, KEY.1, KEY.2, vec![3, 0, 2]);
    let b = developer();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(b.run_state(), 0);
}

/// Behaviour: a requester count far beyond anything the game writes is refused before anything is allocated. Why: the count is read from the file, so a corrupt save must not abort the process on memory.
#[test]
fn corrupt_requester_count_is_rejected() {
    let seg = segment();
    let one = record(&seg, &saved());
    let none = {
        let d = saved();
        d.requesters.borrow_mut().clear();
        record(&seg, &d)
    };
    // The first differing byte is the requester count (1 vs 0).
    let at = one.iter().zip(&none).position(|(a, b)| a != b).expect("count differs");
    for bad in [u32::MAX, MAX_SAVED_REQUESTERS + 1] {
        let mut rec = none.clone();
        rec[at..at + 4].copy_from_slice(&bad.to_le_bytes());
        seg.set_record(KEY.0, KEY.1, KEY.2, rec);
        assert!(!seg.read(&*developer(), KEY.0, KEY.1, KEY.2));
    }
}

/// Behaviour: a count that fits the cap but outruns the record fails cleanly without growing the list to the claimed size. Why: lists grow only as records are really read.
#[test]
fn count_larger_than_the_record_fails_cleanly() {
    let seg = segment();
    let one = record(&seg, &saved());
    let none = {
        let d = saved();
        d.requesters.borrow_mut().clear();
        record(&seg, &d)
    };
    let at = one.iter().zip(&none).position(|(a, b)| a != b).expect("count differs");
    let mut rec = none;
    rec[at..at + 4].copy_from_slice(&MAX_SAVED_REQUESTERS.to_le_bytes());
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = developer();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.requesters.borrow().len() < 1000);
}
