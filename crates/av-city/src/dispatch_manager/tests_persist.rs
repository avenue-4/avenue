//! The saved state of the manager, its initial state, and the corner-to-corner step of the pylons.
use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (0x1234_5678, 0x2, 0x3);

fn dispatch(ty: u32, id: u32, f8: u32) -> DispatchInfo {
    DispatchInfo {
        dispatch_type: DispatchManagerDispatchType(ty),
        id,
        reserved_8: f8,
        state_is_5: id % 2 == 0,
        target_x: 10.5 * f32::from(u16::try_from(id).unwrap()),
        target_height: 3.25,
        target_z: -7.75,
        ..DispatchInfo::default()
    }
}

fn saved(r: &Rig) -> (Rc<RamSegment>, Vec<u8>) {
    let seg = RamSegment::new();
    assert!(seg.write(&*r.mgr, KEY.0, KEY.1, KEY.2));
    let bytes = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    (seg, bytes)
}

fn assert_near(got: [f32; 3], want: [f32; 3]) {
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 1e-3, "got {got:?}, want {want:?}");
    }
}

/// Behaviour: a new manager has no dispatches, no pylons, no sources, ID counter zero, and the "no tool" type 8. Why: the constructor zeroes everything and stores 8 as the tool type.
#[test]
fn new_manager_starts_empty_with_no_tool() {
    let m = DispatchManager::new();
    assert!(m.dispatches.borrow().is_empty());
    assert!(m.available_pylons.borrow().is_empty());
    assert!(m.sources.borrow().is_empty());
    assert!(m.active_pylon.borrow().is_none());
    assert_eq!((m.s_last_id(), m.s_tool_type()), (0, 8));
    assert!(!m.s_initialized());
    assert!(!m.s_loaded());
}

/// Behaviour: shutting down a manager that was never initialized answers true and changes nothing. Why: the original returns 1 at once when the initialized flag is clear.
#[test]
fn shutdown_when_not_initialized_answers_true() {
    let r = Rig::new();
    assert!(r.mgr.shutdown_impl());
    assert!(r.mgr.city.borrow().is_some());
    assert!(r.mgr.ms2.borrow().is_some());
}

/// Behaviour: initializing an already initialized manager answers true and does nothing else. Why: the original returns 1 at once when the initialized flag is set.
#[test]
fn init_when_initialized_answers_true() {
    let r = Rig::new();
    r.mgr.set_s_initialized(true);
    r.mgr.set_s_tool_type(1);
    assert!(r.mgr.init_impl());
    assert_eq!(r.mgr.s_tool_type(), 1);
}

/// Behaviour: the record starts with the version 2 as a 16-bit value, then the dispatch count, and ends with the tool type. Why: the original writes the tag 2, the list size, the entries, the ID counter, the pylons, and finally the tool type.
#[test]
fn write_layout_has_version_count_and_tool() {
    let r = Rig::new();
    r.mgr.dispatches.borrow_mut().push(Rc::new(RefCell::new(dispatch(1, 1, 0))));
    r.mgr.dispatches.borrow_mut().push(Rc::new(RefCell::new(dispatch(2, 2, 0))));
    r.mgr.set_s_tool_type(5);
    let (_seg, bytes) = saved(&r);
    assert_eq!(&bytes[..2], &2u16.to_le_bytes());
    assert_eq!(&bytes[2..6], &2u32.to_le_bytes());
    assert_eq!(&bytes[bytes.len() - 4..], &5u32.to_le_bytes());
}

/// Behaviour: writing succeeds on a fresh manager and the tool type 8 is saved. Why: an empty manager still writes its tag, zero counts and the tool type.
#[test]
fn write_of_an_empty_manager_saves_the_no_tool_type() {
    let r = Rig::new();
    let (_seg, bytes) = saved(&r);
    assert_eq!(&bytes[..6], &[2, 0, 0, 0, 0, 0]);
    assert_eq!(&bytes[bytes.len() - 4..], &8u32.to_le_bytes());
}

/// Behaviour: a save then a load gives back the dispatches in order with type, ID, call number, state flag and target. Why: the original writes and reads those fields of every entry in list order.
#[test]
fn round_trip_restores_the_dispatches() {
    let r = Rig::new();
    for (ty, id, f8) in [(1, 4, 7), (2, 5, 9), (6, 8, 0)] {
        r.mgr.dispatches.borrow_mut().push(Rc::new(RefCell::new(dispatch(ty, id, f8))));
    }
    let (seg, _) = saved(&r);
    let b = DispatchManager::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    let got: Vec<DispatchInfo> = b.dispatches.borrow().iter().map(|n| n.borrow().clone()).collect();
    assert_eq!(got.len(), 3);
    for (g, want) in got.iter().zip([dispatch(1, 4, 7), dispatch(2, 5, 9), dispatch(6, 8, 0)]) {
        assert_eq!(
            (g.dispatch_type.0, g.id, g.reserved_8, g.state_is_5),
            (want.dispatch_type.0, want.id, want.reserved_8, want.state_is_5)
        );
        assert_eq!(g.target_x.to_bits(), want.target_x.to_bits());
        assert_eq!(g.target_height.to_bits(), want.target_height.to_bits());
        assert_eq!(g.target_z.to_bits(), want.target_z.to_bits());
    }
}

/// Behaviour: a save then a load restores the ID counter and the tool type. Why: the original writes the counter after the entries and the tool type last, and reads them back into the same fields.
#[test]
fn round_trip_restores_the_counter_and_the_tool() {
    let r = Rig::new();
    r.mgr.set_s_last_id(41);
    r.mgr.set_s_tool_type(6);
    let (seg, _) = saved(&r);
    let b = DispatchManager::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!((b.s_last_id(), b.s_tool_type()), (41, 6));
    assert!(b.active_pylon.borrow().is_none());
    assert!(b.available_pylons.borrow().is_empty());
}

/// Behaviour: the tracker handle of a dispatch is not saved. Why: it is a handle of the vehicle view of this session; the original does not serialize it and `Init` tracks the loaded dispatches again.
#[test]
fn round_trip_does_not_keep_the_tracker_handle() {
    let r = Rig::new();
    let mut d = dispatch(1, 3, 0);
    d.tracker_handle = 77;
    r.mgr.dispatches.borrow_mut().push(Rc::new(RefCell::new(d)));
    let (seg, _) = saved(&r);
    let b = DispatchManager::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(b.dispatches.borrow()[0].borrow().tracker_handle, 0);
}

/// Behaviour: loading marks the manager as loaded, so `Init` resets the tool and tracks the loaded dispatches. Why: the original sets that flag at the start of `Read`.
#[test]
fn read_marks_the_manager_as_loaded() {
    let r = Rig::new();
    let (seg, _) = saved(&r);
    let b = DispatchManager::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.s_loaded());
}

/// Behaviour: a record with another version is refused and nothing is read, but the manager is still marked as loaded. Why: the original sets the flag first and returns 0 when the 16-bit tag is not 2.
#[test]
fn read_refuses_other_versions() {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, vec![3, 0, 1, 0, 0, 0, 9, 9, 9, 9, 0, 0, 0, 0]);
    let b = DispatchManager::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.dispatches.borrow().is_empty());
    assert_eq!(b.s_last_id(), 0);
    assert!(b.s_loaded());
}

/// Behaviour: writing does not change the manager. Why: the original's Write is const; it only walks the list and the pylon vector.
#[test]
fn write_leaves_the_state_alone() {
    let r = Rig::new();
    r.mgr.dispatches.borrow_mut().push(Rc::new(RefCell::new(dispatch(1, 1, 3))));
    r.mgr.set_s_last_id(1);
    let _ = saved(&r);
    assert_eq!(r.mgr.dispatches.borrow().len(), 1);
    assert_eq!(r.mgr.s_last_id(), 1);
    assert!(!r.mgr.s_loaded());
}

/// Behaviour: the step along a station is the corner-to-corner vector cut into `count + 1` equal parts. Why: the original normalizes the vector and multiplies by its length divided by `count + 1`; for a 48 by 64 m rectangle (80 m diagonal) and three positions the step is 12 by 16 m.
#[test]
fn segment_step_splits_the_diagonal_in_count_plus_one() {
    assert_near(segment_step(0.0, 0.0, 0.0, 48.0, 0.0, 64.0, 3), [12.0, 0.0, 16.0]);
}

/// Behaviour: with no positions the step is the whole vector. Why: the divisor is `count + 1`, which is 1 for zero positions.
#[test]
fn segment_step_with_no_positions_is_the_whole_vector() {
    assert_near(segment_step(0.0, 0.0, 0.0, 48.0, 0.0, 64.0, 0), [48.0, 0.0, 64.0]);
}

/// Behaviour: the step follows the direction of travel, also backwards and with height. Why: the vector is p1 - p0 on all three axes; a 2-3-6 vector has length 7.
#[test]
fn segment_step_follows_direction_and_height() {
    assert_near(segment_step(2.0, 3.0, 6.0, 0.0, 0.0, 0.0, 6), [-2.0 / 7.0, -3.0 / 7.0, -6.0 / 7.0]);
}

/// Behaviour: a vector of length zero gives a zero step for any count. Why: the original does not normalize when the length is not positive, and the zero vector times the step is zero.
#[test]
fn segment_step_of_a_point_is_zero_for_any_count() {
    assert_eq!(segment_step(1.0, 2.0, 3.0, 1.0, 2.0, 3.0, 5), [0.0, 0.0, 0.0]);
}

/// Behaviour: a dispatch count of 0xFFFFFFFF fails the read. Why: the count comes from the file and must not drive billions of iterations.
#[test]
fn huge_dispatch_count_fails_the_read() {
    let seg = RamSegment::new();
    let mut b = 2u16.to_le_bytes().to_vec();
    b.extend(u32::MAX.to_le_bytes());
    seg.set_record(KEY.0, KEY.1, KEY.2, b);
    assert!(!seg.read(&*DispatchManager::new(), KEY.0, KEY.1, KEY.2));
}

/// Behaviour: a pylon count of 0xFFFFFFFF on a stream that ends fails the read. Why: the loop stops at the first stream error instead of running to the count.
#[test]
fn huge_pylon_count_fails_the_read() {
    let seg = RamSegment::new();
    let mut b = 2u16.to_le_bytes().to_vec();
    b.extend(0u32.to_le_bytes()); // no dispatches
    b.extend(0u32.to_le_bytes()); // last id
    b.extend(0u32.to_le_bytes()); // no active pylon (null serializable)
    b.extend(u32::MAX.to_le_bytes());
    seg.set_record(KEY.0, KEY.1, KEY.2, b);
    assert!(!seg.read(&*DispatchManager::new(), KEY.0, KEY.1, KEY.2));
}
