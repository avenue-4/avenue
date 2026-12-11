//! Dispatch state updates, ending and revoking dispatches, `InitDispatch` and the early exits of `Dispatch`.
use super::tests_support::*;
use super::*;
use av_testkit::FakeOccupant;

const FIRE: u32 = 1;
const POLICE: u32 = 2;
/// The message posted when a dispatch enters state 5.
const STATE_5: u32 = 0xe946_71ec;
/// The message posted when a dispatch leaves state 5.
const STATE_NOT_5: u32 = 0xe946_71ed;
/// The message posted when a dispatch ends.
const ENDED: u32 = 0x8946_71f6;

fn state(n: u32) -> DispatchManagerDispatchState {
    DispatchManagerDispatchState(n)
}

/// Behaviour: entering state 5 sets the dispatch's flag, posts the "state 5" message with the type and ID, and gives the pylon the state. Why: the original stores `state == 5` and posts message 0xe94671ec when the flag changes, then calls `SetDispatchState` on the pylon.
#[test]
fn state_5_sets_the_flag_and_posts_the_message() {
    let r = Rig::new();
    let p = Pylon::new(1);
    let n = r.push(POLICE, 9, 0, Some(&p));
    assert!(r.mgr.update_dispatch_state(&n, state(5)));
    assert!(n.borrow().state_is_5);
    assert_eq!(r.messages(), vec![(STATE_5, u64::from(POLICE), 9)]);
    assert_eq!(p.state.get(), 5);
}

/// Behaviour: repeating state 5 posts nothing more but still updates the pylon. Why: the message goes out only when the stored flag differs from `state == 5`; the pylon call is unconditional.
#[test]
fn repeated_state_5_posts_once() {
    let r = Rig::new();
    let p = Pylon::new(1);
    let n = r.push(FIRE, 1, 0, Some(&p));
    r.mgr.update_dispatch_state(&n, state(5));
    p.state.set(0);
    r.mgr.update_dispatch_state(&n, state(5));
    assert_eq!(r.messages().len(), 1);
    assert_eq!(p.state.get(), 5);
}

/// Behaviour: leaving state 5 clears the flag and posts the other message of the pair. Why: the type is `0xe94671ec | (flag == 0)`, which is 0xe94671ed for a dispatch that is no longer in state 5.
#[test]
fn leaving_state_5_posts_the_second_message() {
    let r = Rig::new();
    let n = r.push(FIRE, 3, 0, None);
    r.mgr.update_dispatch_state(&n, state(5));
    r.mgr.update_dispatch_state(&n, state(2));
    assert!(!n.borrow().state_is_5);
    assert_eq!(r.messages(), vec![(STATE_5, u64::from(FIRE), 3), (STATE_NOT_5, u64::from(FIRE), 3)]);
}

/// Behaviour: a state other than 5 on a dispatch that was not in state 5 posts nothing. Why: the flag stays false, so the comparison finds no change.
#[test]
fn other_states_post_nothing_when_the_flag_is_unchanged() {
    let r = Rig::new();
    let p = Pylon::new(1);
    let n = r.push(FIRE, 3, 0, Some(&p));
    assert!(r.mgr.update_dispatch_state(&n, state(3)));
    assert!(r.messages().is_empty());
    assert_eq!(p.state.get(), 3);
}

/// Behaviour: a dispatch without a pylon still answers true. Why: the original skips the pylon call when the pylon pointer is null and returns 1.
#[test]
fn update_state_without_pylon_answers_true() {
    let r = Rig::new();
    let n = r.push(FIRE, 3, 0, None);
    assert!(r.mgr.update_dispatch_state(&n, state(5)));
}

/// Behaviour: ending a dispatch with no source for its type fails, but the state flag is already cleared and nothing is posted. Why: the original clears the flag first and returns 0 when `GetDispatchSource` is null.
#[test]
fn end_dispatch_without_source_fails() {
    let r = Rig::new();
    let n = r.push(FIRE, 3, 0, None);
    n.borrow_mut().state_is_5 = true;
    assert!(!r.mgr.end_dispatch(&n));
    assert!(!n.borrow().state_is_5);
    assert!(r.messages().is_empty());
}

/// Behaviour: ending a dispatch tells the source to revoke it from the station by call number, drops the station, and posts the "ended" message. Why: the original calls `RevokeDispatchFromStation` with the station and the call number, releases the occupant and posts message 0x894671f6 with the type and ID.
#[test]
fn end_dispatch_revokes_from_the_station_and_posts() {
    let st = FakeOccupant::at_cell(0, 1, 1);
    let src = Source::new(&[FIRE]).rc();
    let r = Rig::with_source(&src);
    let n = r.push(FIRE, 6, 14, None);
    n.borrow_mut().occupant = Some(st.occupant());
    assert!(r.mgr.end_dispatch(&n));
    assert_eq!(*src.revoked.borrow(), vec![14]);
    assert!(n.borrow().occupant.is_none());
    assert_eq!(r.messages(), vec![(ENDED, u64::from(FIRE), 6)]);
}

/// Behaviour: when the tool is not of the dispatch's type the pylon is shut down and the dispatch forgets it. Why: the original returns the pylon to its station only if the tool type equals the dispatch type; otherwise it shuts the pylon down.
#[test]
fn end_dispatch_shuts_the_pylon_down_without_the_tool() {
    let src = Source::new(&[FIRE]).rc();
    let r = Rig::with_source(&src);
    let p = Pylon::new(1);
    let n = r.push(FIRE, 6, 1, Some(&p));
    assert!(r.mgr.end_dispatch(&n));
    assert_eq!(p.shutdowns.get(), 1);
    assert!(n.borrow().pylon.is_none());
    assert!(r.mgr.available_pylons.borrow().is_empty());
}

/// Behaviour: when the tool is of the dispatch's type the pylon goes back to its station and is available again. Why: the original calls `ReturnPylonToStation` in that case instead of shutting the pylon down.
#[test]
fn end_dispatch_returns_the_pylon_with_the_tool() {
    let st = FakeOccupant::at_cell(0, 1, 1);
    let src = Source::new(&[FIRE]).station(&st, 1, 5, 1).rc();
    let r = Rig::with_source(&src);
    r.mgr.set_s_tool_type(FIRE);
    let p = Pylon::at_station(5, FIRE, &st);
    let n = r.push(FIRE, 6, 5, Some(&p));
    assert!(r.mgr.end_dispatch(&n));
    assert_eq!(p.shutdowns.get(), 0);
    assert!(is_pylon(r.mgr.available_pylons.borrow()[0].as_ref(), &p));
}

/// Behaviour: ending the dispatch of the active pylon clears the active pylon. Why: the original compares the dispatch's pylon with the active one and calls SetActivePylon(null), which also puts the pylon back to UI state 1.
#[test]
fn end_dispatch_clears_the_active_pylon() {
    let src = Source::new(&[FIRE]).rc();
    let r = Rig::with_source(&src);
    let p = Pylon::new(1);
    r.mgr.set_active_pylon_impl(Some(&p.dynp()));
    let n = r.push(FIRE, 6, 1, Some(&p));
    r.mgr.end_dispatch(&n);
    assert!(r.mgr.active_pylon.borrow().is_none());
    assert_eq!(p.ui.get(), 1);
}

/// Behaviour: revoking an unknown ID fails and changes nothing. Why: the original returns 0 when no list entry has that ID.
#[test]
fn revoke_unknown_id_fails() {
    let src = Source::new(&[FIRE]).rc();
    let r = Rig::with_source(&src);
    r.push(FIRE, 1, 0, None);
    assert!(!r.mgr.revoke_dispatch_by_id_impl(2));
    assert_eq!(r.mgr.dispatches.borrow().len(), 1);
}

/// Behaviour: revoking by ID ends the dispatch and removes it from the list, keeping the others in order. Why: the original ends the entry, unlinks it and returns the result of `EndDispatch`.
#[test]
fn revoke_by_id_removes_the_dispatch() {
    let src = Source::new(&[FIRE]).rc();
    let r = Rig::with_source(&src);
    r.push(FIRE, 1, 0, None);
    r.push(FIRE, 2, 0, None);
    r.push(FIRE, 3, 0, None);
    assert!(r.mgr.revoke_dispatch_by_id_impl(2));
    let ids: Vec<u32> = r.mgr.dispatches.borrow().iter().map(|n| n.borrow().id).collect();
    assert_eq!(ids, vec![1, 3]);
}

/// Behaviour: a dispatch whose type has no source is still removed, and the call answers false. Why: the original unlinks the entry whatever `EndDispatch` returned and passes that result on.
#[test]
fn revoke_by_id_without_source_removes_but_fails() {
    let r = Rig::new();
    r.push(FIRE, 1, 0, None);
    assert!(!r.mgr.revoke_dispatch_by_id_impl(1));
    assert!(r.mgr.dispatches.borrow().is_empty());
}

/// Behaviour: revoking all dispatches empties the list, one "ended" message per dispatch in list order, and answers true whatever the type argument. Why: the original keeps revoking the first entry's ID while the list is not empty.
#[test]
fn revoke_all_ends_every_dispatch_in_order() {
    let src = Source::new(&[FIRE, POLICE]).rc();
    let r = Rig::with_source(&src);
    r.push(FIRE, 4, 0, None);
    r.push(POLICE, 2, 0, None);
    r.push(FIRE, 9, 0, None);
    assert!(r.mgr.revoke_all_dispatches_impl());
    assert!(r.mgr.dispatches.borrow().is_empty());
    let ids: Vec<u64> = r.messages().iter().map(|m| m.2).collect();
    assert_eq!(ids, vec![4, 2, 9]);
}

/// Behaviour: revoking all on an empty manager answers true. Why: the loop never runs and the original returns 1.
#[test]
fn revoke_all_on_an_empty_manager_answers_true() {
    let r = Rig::new();
    assert!(r.mgr.revoke_all_dispatches_impl());
    assert!(r.messages().is_empty());
}

/// Behaviour: initializing a dispatch for a type with no source fails. Why: the original returns 0 when `GetDispatchSource` is null.
#[test]
fn init_dispatch_without_source_fails() {
    let r = Rig::new();
    let info = RefCell::new(DispatchInfo { dispatch_type: DispatchManagerDispatchType(FIRE), ..Default::default() });
    assert!(!r.mgr.init_dispatch(&info));
}

/// Behaviour: with no active pylon and no station near the target, initializing fails, after asking the source for the station nearest the target. Why: the original asks `DispatchFromNearestStation(x, z)` and returns 0 when it answers null.
#[test]
fn init_dispatch_without_nearest_station_fails() {
    let src = Source::new(&[FIRE]).rc();
    let r = Rig::with_source(&src);
    let info = RefCell::new(DispatchInfo {
        dispatch_type: DispatchManagerDispatchType(FIRE),
        target_x: 30.0,
        target_z: 50.0,
        ..Default::default()
    });
    assert!(!r.mgr.init_dispatch(&info));
    assert_eq!(*src.asked.borrow(), vec![(30.0, 50.0)]);
}

/// Behaviour: with the dispatch tool of the same type, the available pylon whose call number is the station's is taken out of the list and used: placed at the target and given the dispatch type. Why: the original scans the available pylons for the call number the station handed out, erases it from the list and stores it in the dispatch.
#[test]
fn init_dispatch_takes_the_matching_available_pylon() {
    let st = FakeOccupant::at_cell(0, 1, 1);
    let mut s = Source::new(&[FIRE]).station(&st, 0b11, 20, 2);
    s.nearest = Some(0);
    let src = s.rc();
    let r = Rig::with_source(&src);
    r.mgr.set_s_tool_type(FIRE);
    let other = Pylon::new(21);
    let mine = Pylon::new(20);
    r.mgr.available_pylons.borrow_mut().extend([Some(other.dynp()), Some(mine.dynp())]);
    let info = RefCell::new(DispatchInfo {
        dispatch_type: DispatchManagerDispatchType(FIRE),
        target_x: 30.0,
        target_height: 4.5,
        target_z: 50.0,
        ..Default::default()
    });
    assert!(r.mgr.init_dispatch(&info));
    assert!(is_pylon(info.borrow().pylon.as_ref(), &mine));
    assert_eq!(info.borrow().reserved_8, 20);
    assert_eq!(mine.position(), [30.0, 4.5, 50.0]);
    assert_eq!(mine.ty.get(), FIRE);
    let left = r.mgr.available_pylons.borrow();
    assert_eq!(left.len(), 1);
    assert!(is_pylon(left[0].as_ref(), &other));
}

/// Behaviour: with no matching available pylon the dispatch gets no pylon, yet initializing succeeds and the new pylon built on the way is not kept. Why: the original builds and initializes a pylon, gives it the station, then stores a null pylon in the dispatch and returns 1.
#[test]
fn init_dispatch_without_matching_pylon_keeps_none() {
    let st = FakeOccupant::at_cell(0, 1, 1);
    let mut s = Source::new(&[FIRE]).station(&st, 1, 20, 1);
    s.nearest = Some(0);
    let src = s.rc();
    let r = Rig::with_source(&src);
    // After the rig, which clears any factory left by an earlier test.
    let created = install_factory();
    r.mgr.set_s_tool_type(FIRE);
    r.mgr.available_pylons.borrow_mut().push(Some(Pylon::new(99).dynp()));
    let info = RefCell::new(DispatchInfo { dispatch_type: DispatchManagerDispatchType(FIRE), ..Default::default() });
    assert!(r.mgr.init_dispatch(&info));
    assert!(info.borrow().pylon.is_none());
    assert!(info.borrow().occupant.is_some());
    assert_eq!(created.borrow().len(), 1);
    assert_eq!(r.mgr.available_pylons.borrow().len(), 1);
}

/// Behaviour: with an active pylon the dispatch leaves from the pylon's own station and call number, and the pylon is no longer available. Why: the original takes the pylon's source occupant and call number, dispatches from that station, and erases the pylon from the available list.
#[test]
fn init_dispatch_with_active_pylon_uses_its_station() {
    let st = FakeOccupant::at_cell(0, 1, 1);
    let src = Source::new(&[FIRE]).station(&st, 1, 20, 1).rc();
    let r = Rig::with_source(&src);
    let p = Pylon::at_station(33, FIRE, &st);
    r.mgr.available_pylons.borrow_mut().push(Some(p.dynp()));
    r.mgr.set_active_pylon_impl(Some(&p.dynp()));
    let info = RefCell::new(DispatchInfo {
        dispatch_type: DispatchManagerDispatchType(FIRE),
        target_x: 12.0,
        target_height: 2.0,
        target_z: 40.0,
        ..Default::default()
    });
    assert!(r.mgr.init_dispatch(&info));
    assert_eq!(info.borrow().reserved_8, 33);
    assert_eq!(*src.dispatched_from.borrow(), vec![33]);
    assert!(is_pylon(info.borrow().pylon.as_ref(), &p));
    assert!(info.borrow().occupant.as_ref().is_some_and(|o| ptr_of(o) == ptr_of(&st)));
    assert!(r.mgr.available_pylons.borrow().is_empty());
    assert_eq!(p.position(), [12.0, 2.0, 40.0]);
    assert_eq!(p.ty.get(), FIRE);
}

/// Behaviour: `Dispatch` for a type with no source gives 0 and creates nothing. Why: the original returns 0 when `GetDispatchSource` is null.
#[test]
fn dispatch_without_source_answers_zero() {
    let r = Rig::new();
    assert_eq!(r.mgr.dispatch_impl(FIRE, 1.0, 2.0), 0);
    assert_eq!(r.mgr.s_last_id(), 0);
}

/// Behaviour: `Dispatch` answers 0 when the source says the dispatch is not possible. Why: the original returns 0 when `CanDispatch` on the source is false.
#[test]
fn dispatch_answers_zero_when_the_source_refuses() {
    let mut s = Source::new(&[FIRE]);
    s.can = false;
    let s = s.rc();
    let r = Rig::with_source(&s);
    assert_eq!(r.mgr.dispatch_impl(FIRE, 1.0, 2.0), 0);
    assert_eq!(r.mgr.s_last_id(), 0);
}

/// Behaviour: when the source needs a pylon and none is active, `Dispatch` answers 0 without taking an ID. Why: the original returns 0 when there is no active pylon and the source's "needs pylon" flag is set.
#[test]
fn dispatch_answers_zero_when_a_pylon_is_needed() {
    let mut s = Source::new(&[FIRE]);
    s.needs_pylon = true;
    let s = s.rc();
    let r = Rig::with_source(&s);
    assert_eq!(r.mgr.dispatch_impl(FIRE, 1.0, 2.0), 0);
    assert_eq!(r.mgr.s_last_id(), 0);
}

/// Behaviour: when no station can take the dispatch, `Dispatch` answers 0, adds nothing to the list, and the ID counter has still advanced. Why: the original increments the counter when it builds the entry and does not roll it back when `InitDispatch` fails.
#[test]
fn dispatch_without_station_answers_zero_and_burns_an_id() {
    let src = Source::new(&[FIRE]).rc();
    let r = Rig::with_source(&src);
    assert_eq!(r.mgr.dispatch_impl(FIRE, 1.0, 2.0), 0);
    assert!(r.mgr.dispatches.borrow().is_empty());
    assert_eq!(r.mgr.s_last_id(), 1);
}
