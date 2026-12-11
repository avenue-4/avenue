//! The active pylon, the available pylons, the dispatch tool and returning pylons to their station.
use super::tests_support::*;
use super::*;
use av_testkit::FakeOccupant;

const FIRE: u32 = 1;

/// A station on cells (0, 0) to (2, 3): its corners are (0, 0) and (48, 64), 80 m apart on flat ground.
fn wide_station() -> Rc<FakeOccupant> {
    let st = FakeOccupant::at_cell(0, 0, 0);
    st.cells.set(GridRect { x1: 0, y1: 0, x2: 2, y2: 3 });
    st
}

fn assert_near(got: [f32; 3], want: [f32; 3]) {
    for k in 0..3 {
        assert!((got[k] - want[k]).abs() < 1e-3, "axis {k}: got {got:?}, want {want:?}");
    }
}

/// Behaviour: the pylon made active is shown highlighted (UI state 2). Why: the original takes the new pylon and sets its UI state to 2.
#[test]
fn set_active_pylon_highlights_it() {
    let r = Rig::new();
    let p = Pylon::new(1);
    r.mgr.set_active_pylon_impl(Some(&p.dynp()));
    assert_eq!(p.ui.get(), 2);
    assert!(is_pylon(r.mgr.active_pylon.borrow().as_ref(), &p));
}

/// Behaviour: setting the pylon that is already active does nothing. Why: the original returns at once when the pointer equals the stored active pylon.
#[test]
fn set_active_pylon_same_pylon_is_ignored() {
    let r = Rig::new();
    let p = Pylon::new(1);
    r.mgr.set_active_pylon_impl(Some(&p.dynp()));
    r.mgr.set_active_pylon_impl(Some(&p.dynp()));
    assert_eq!(*p.ui_log.borrow(), vec![2]);
}

/// Behaviour: replacing the active pylon puts the old one back to UI state 1 and highlights the new one. Why: the original calls SetUIState(1) on the old pylon before storing and highlighting the new one.
#[test]
fn set_active_pylon_replaces_the_previous_one() {
    let r = Rig::new();
    let a = Pylon::new(1);
    let b = Pylon::new(2);
    r.mgr.set_active_pylon_impl(Some(&a.dynp()));
    r.mgr.set_active_pylon_impl(Some(&b.dynp()));
    assert_eq!(a.ui.get(), 1);
    assert_eq!(b.ui.get(), 2);
    assert!(is_pylon(r.mgr.active_pylon.borrow().as_ref(), &b));
}

/// Behaviour: clearing the active pylon puts it back to UI state 1 and leaves no active pylon. Why: the old pylon always gets SetUIState(1); with a null replacement nothing is highlighted.
#[test]
fn set_active_pylon_to_none_clears_it() {
    let r = Rig::new();
    let a = Pylon::new(1);
    r.mgr.set_active_pylon_impl(Some(&a.dynp()));
    r.mgr.set_active_pylon_impl(None);
    assert_eq!(a.ui.get(), 1);
    assert!(r.mgr.active_pylon.borrow().is_none());
}

/// Behaviour: clearing the available list shuts every pylon down and empties the list, null entries included. Why: the original walks the list from the back, shuts down each non-null pylon and pops it.
#[test]
fn clear_available_pylon_list_shuts_pylons_down() {
    let r = Rig::new();
    let a = Pylon::new(1);
    let b = Pylon::new(2);
    r.mgr.available_pylons.borrow_mut().extend([Some(a.dynp()), None, Some(b.dynp())]);
    r.mgr.clear_available_pylon_list();
    assert!(r.mgr.available_pylons.borrow().is_empty());
    assert_eq!((a.shutdowns.get(), b.shutdowns.get()), (1, 1));
}

/// Behaviour: the available count adds the set bits of each station's mask among its first `count` positions. Why: each bit is a pylon at home and only `count` positions exist; the original sums `mask >> i & 1` for i below count.
#[test]
fn available_count_counts_set_bits_below_the_count() {
    let st = FakeOccupant::at_cell(0, 1, 1);
    let src = Source::new(&[FIRE]).station(&st, 0b1011, 0, 4).rc();
    let r = Rig::with_source(&src);
    assert_eq!(r.mgr.get_available_pylon_count_impl(FIRE), 3);
}

/// Behaviour: mask bits at or above `count` are not counted. Why: the original loop stops after `count` positions, so higher bits are ignored.
#[test]
fn available_count_ignores_bits_above_the_count() {
    let st = FakeOccupant::at_cell(0, 1, 1);
    let src = Source::new(&[FIRE]).station(&st, 0b1111, 0, 2).rc();
    let r = Rig::with_source(&src);
    assert_eq!(r.mgr.get_available_pylon_count_impl(FIRE), 2);
}

/// Behaviour: a station with one position counts only bit 0. Why: the loop body runs once before the `count <= next` test ends it.
#[test]
fn available_count_single_position() {
    let a = FakeOccupant::at_cell(0, 1, 1);
    let b = FakeOccupant::at_cell(0, 2, 2);
    let src = Source::new(&[FIRE]).station(&a, 0b11, 0, 1).station(&b, 0b10, 0, 1).rc();
    let r = Rig::with_source(&src);
    assert_eq!(r.mgr.get_available_pylon_count_impl(FIRE), 1);
}

/// Behaviour: a station with no positions adds nothing. Why: the original skips a station whose count is zero.
#[test]
fn available_count_skips_stations_without_positions() {
    let st = FakeOccupant::at_cell(0, 1, 1);
    let src = Source::new(&[FIRE]).station(&st, 0xFF, 0, 0).rc();
    let r = Rig::with_source(&src);
    assert_eq!(r.mgr.get_available_pylon_count_impl(FIRE), 0);
}

/// Behaviour: the counts of all stations are added, and a station the source cannot report on is skipped. Why: the original adds up the stations it can query and ignores the others.
#[test]
fn available_count_sums_stations_and_skips_unknown_ones() {
    let a = FakeOccupant::at_cell(0, 1, 1);
    let b = FakeOccupant::at_cell(0, 2, 2);
    let c = FakeOccupant::at_cell(0, 3, 3);
    let mut src = Source::new(&[FIRE]).station(&a, 0b101, 0, 3).station(&b, 0b1, 4, 1).station(&c, 0b111, 0, 3);
    src.stations[2].known = false;
    let src = src.rc();
    let r = Rig::with_source(&src);
    assert_eq!(r.mgr.get_available_pylon_count_impl(FIRE), 3);
}

/// Behaviour: with no source for the type there are no available pylons. Why: the original returns 0 when the source lookup is null.
#[test]
fn available_count_without_source_is_zero() {
    let r = Rig::new();
    assert_eq!(r.mgr.get_available_pylon_count_impl(FIRE), 0);
}

/// Behaviour: when the station list cannot be read the count is zero and the city's list release is skipped. Why: the original returns 0 straight after the failed `GetStations`.
#[test]
fn available_count_with_unreadable_station_list_is_zero() {
    let mut s = Source::new(&[FIRE]);
    s.stations_ok = false;
    let s = s.rc();
    let r = Rig::with_source(&s);
    assert_eq!(r.mgr.get_available_pylon_count_impl(FIRE), 0);
    assert_eq!(r.city.om.released.get(), 0);
}

/// Behaviour: after counting, the station list is handed back to the occupant manager. Why: the original ends with `ReleaseOccupantList` on the list it got.
#[test]
fn available_count_releases_the_station_list() {
    let st = FakeOccupant::at_cell(0, 1, 1);
    let src = Source::new(&[FIRE]).station(&st, 1, 0, 1).rc();
    let r = Rig::with_source(&src);
    r.mgr.get_available_pylon_count_impl(FIRE);
    assert_eq!(r.city.om.released.get(), 1);
}

/// Behaviour: starting the tool for a type with no source fails and leaves the tool unset. Why: the original returns 0 before storing the type when the source is null.
#[test]
fn begin_tool_without_source_fails() {
    let r = Rig::new();
    assert!(!r.mgr.begin_dispatch_tool_impl(FIRE));
    assert_eq!(r.mgr.s_tool_type(), 8);
}

/// Behaviour: starting the tool when the station list cannot be read still answers true, with the tool set and no pylons. Why: the original stores the type, clears the list, and returns 1 when `GetStations` fails.
#[test]
fn begin_tool_with_unreadable_stations_answers_true() {
    let mut s = Source::new(&[FIRE]);
    s.stations_ok = false;
    let s = s.rc();
    let r = Rig::with_source(&s);
    assert!(r.mgr.begin_dispatch_tool_impl(FIRE));
    assert_eq!(r.mgr.s_tool_type(), FIRE);
    assert!(r.mgr.available_pylons.borrow().is_empty());
}

/// Behaviour: switching the tool to another type shuts down the pylons of the previous one. Why: the original clears the available list, shutting each pylon down, before building the new ones.
#[test]
fn begin_tool_for_another_type_clears_the_old_pylons() {
    let old = Pylon::new(1);
    let st = FakeOccupant::at_cell(0, 1, 1);
    let src = Source::new(&[FIRE, 2]).station(&st, 0, 0, 1).rc();
    let r = Rig::with_source(&src);
    r.mgr.begin_dispatch_tool_impl(FIRE);
    r.mgr.available_pylons.borrow_mut().push(Some(old.dynp()));
    assert!(r.mgr.begin_dispatch_tool_impl(2));
    assert_eq!(old.shutdowns.get(), 1);
    assert!(r.mgr.available_pylons.borrow().is_empty());
    assert_eq!(r.mgr.s_tool_type(), 2);
}

/// Behaviour: ending the tool of another type fails and keeps the pylons. Why: the original returns 0 when the type differs from the stored tool type.
#[test]
fn end_tool_with_other_type_fails() {
    let p = Pylon::new(1);
    let r = Rig::new();
    r.mgr.set_s_tool_type(FIRE);
    r.mgr.available_pylons.borrow_mut().push(Some(p.dynp()));
    assert!(!r.mgr.end_dispatch_tool_impl(2));
    assert_eq!(r.mgr.s_tool_type(), FIRE);
    assert_eq!(p.shutdowns.get(), 0);
}

/// Behaviour: ending the tool shuts the available pylons down and resets the tool to none (8). Why: the original clears the available list and stores 8.
#[test]
fn end_tool_clears_pylons_and_resets_the_tool() {
    let p = Pylon::new(1);
    let r = Rig::new();
    r.mgr.set_s_tool_type(FIRE);
    r.mgr.available_pylons.borrow_mut().push(Some(p.dynp()));
    assert!(r.mgr.end_dispatch_tool_impl(FIRE));
    assert_eq!(r.mgr.s_tool_type(), 8);
    assert_eq!(p.shutdowns.get(), 1);
    assert!(r.mgr.available_pylons.borrow().is_empty());
}

/// Behaviour: a pylon returning to its station is moved to the step of its call number, set to dispatch state 0 and UI state 1, and made available. Why: the original puts it at step `(call - first) + 1` of the station segment cut into `count + 1` steps.
#[test]
fn return_pylon_moves_it_to_its_step() {
    let st = wide_station();
    let src = Source::new(&[FIRE]).station(&st, 0b111, 10, 3).rc();
    let r = Rig::with_source(&src);
    let p = Pylon::at_station(11, FIRE, &st);
    p.state.set(3);
    p.ui.set(2);
    r.mgr.return_pylon_to_station(Some(&src.dyns()), Some(&p.dynp()));
    assert_near(p.position(), [24.0, 0.0, 32.0]);
    assert_eq!((p.state.get(), p.ui.get()), (0, 1));
    assert_eq!(r.mgr.available_pylons.borrow().len(), 1);
    assert!(is_pylon(r.mgr.available_pylons.borrow()[0].as_ref(), &p));
}

/// Behaviour: returning a pylon that is already available does not list it twice. Why: the original appends the pylon only when it is not found in the list.
#[test]
fn return_pylon_twice_lists_it_once() {
    let st = wide_station();
    let src = Source::new(&[FIRE]).station(&st, 0b111, 10, 3).rc();
    let r = Rig::with_source(&src);
    let p = Pylon::at_station(10, FIRE, &st);
    r.mgr.return_pylon_to_station(Some(&src.dyns()), Some(&p.dynp()));
    r.mgr.return_pylon_to_station(Some(&src.dyns()), Some(&p.dynp()));
    assert_eq!(r.mgr.available_pylons.borrow().len(), 1);
}

/// Behaviour: a pylon with no source occupant is shut down instead of returned, and is not listed. Why: the original shuts the pylon down and returns when `GetSourceOccupant` is null.
#[test]
fn return_pylon_without_source_occupant_shuts_it_down() {
    let st = wide_station();
    let src = Source::new(&[FIRE]).station(&st, 0b111, 10, 3).rc();
    let r = Rig::with_source(&src);
    let p = Pylon::new(10);
    r.mgr.return_pylon_to_station(Some(&src.dyns()), Some(&p.dynp()));
    assert_eq!(p.shutdowns.get(), 1);
    assert!(r.mgr.available_pylons.borrow().is_empty());
}

/// Behaviour: returning with a missing source or a missing pylon does nothing. Why: the original returns at once when either argument is null.
#[test]
fn return_pylon_with_a_missing_argument_is_a_no_op() {
    let st = wide_station();
    let src = Source::new(&[FIRE]).station(&st, 0b111, 10, 3).rc();
    let r = Rig::with_source(&src);
    let p = Pylon::at_station(10, FIRE, &st);
    r.mgr.return_pylon_to_station(None, Some(&p.dynp()));
    r.mgr.return_pylon_to_station(Some(&src.dyns()), None);
    assert!(r.mgr.available_pylons.borrow().is_empty());
    assert_eq!(p.shutdowns.get(), 0);
}

/// Behaviour: if the source cannot report the station's positions the pylon is still listed but not moved. Why: the original only moves the pylon inside the branch where `GetDispatchesAtStation` succeeds, and appends it afterwards in any case.
#[test]
fn return_pylon_with_unknown_station_lists_it_unmoved() {
    let st = wide_station();
    let mut s = Source::new(&[FIRE]).station(&st, 0b111, 10, 3);
    s.stations[0].known = false;
    let src = s.rc();
    let r = Rig::with_source(&src);
    let p = Pylon::at_station(11, FIRE, &st);
    p.state.set(3);
    r.mgr.return_pylon_to_station(Some(&src.dyns()), Some(&p.dynp()));
    assert_eq!(p.position(), [8.0, 0.0, 8.0]);
    assert_eq!(p.state.get(), 3);
    assert_eq!(r.mgr.available_pylons.borrow().len(), 1);
}

/// Behaviour: revoking by a pylon that has no dispatch answers false but still returns the pylon to its station. Why: the original always calls `ReturnPylonToStation` for the pylon's dispatch type after the lookup.
#[test]
fn revoke_by_pylon_without_dispatch_still_returns_the_pylon() {
    let st = wide_station();
    let src = Source::new(&[FIRE]).station(&st, 0b111, 10, 3).rc();
    let r = Rig::with_source(&src);
    let p = Pylon::at_station(11, FIRE, &st);
    assert!(!r.mgr.revoke_dispatch_by_pylon_impl(Some(&p.dynp())));
    assert_eq!(r.mgr.available_pylons.borrow().len(), 1);
    assert_near(p.position(), [24.0, 0.0, 32.0]);
}

/// Behaviour: revoking by pylon ends the dispatch of that pylon, removes it from the list and leaves the pylon available once. Why: the original revokes the dispatch by its ID, then returns the pylon to the station, which does not list it twice.
#[test]
fn revoke_by_pylon_ends_its_dispatch() {
    let st = wide_station();
    let src = Source::new(&[FIRE]).station(&st, 0b111, 10, 3).rc();
    let r = Rig::with_source(&src);
    r.mgr.set_s_tool_type(FIRE);
    let p = Pylon::at_station(11, FIRE, &st);
    r.push(FIRE, 4, 11, Some(&p));
    assert!(r.mgr.revoke_dispatch_by_pylon_impl(Some(&p.dynp())));
    assert_eq!(r.mgr.get_dispatch_count_impl(FIRE), 0);
    assert_eq!(r.mgr.available_pylons.borrow().len(), 1);
    assert_eq!(*src.revoked.borrow(), vec![11]);
}
