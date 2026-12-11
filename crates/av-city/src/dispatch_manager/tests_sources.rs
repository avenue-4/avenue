//! Dispatch sources, the dispatch list queries and `CanDispatch`.
use super::tests_support::*;
use super::*;

const FIRE: u32 = 1;
const POLICE: u32 = 2;

/// Behaviour: a source is found for the dispatch types it handles. Why: the manager asks every registered source `CanHandleDispatchType` and hands back the first that says yes.
#[test]
fn get_source_returns_the_handler_of_the_type() {
    let fire = Source::new(&[FIRE]).rc();
    let police = Source::new(&[POLICE]).rc();
    let r = Rig::with_source(&fire);
    r.mgr.register_dispatch_source_impl(Some(&police.dyns()));
    let got = r.mgr.get_dispatch_source_impl(POLICE).unwrap();
    assert_eq!(ptr_of(&got), ptr_of(&police));
    let got = r.mgr.get_dispatch_source_impl(FIRE).unwrap();
    assert_eq!(ptr_of(&got), ptr_of(&fire));
}

/// Behaviour: with two sources that handle the same type, the one registered first answers. Why: the original walks its source vector from the front and stops at the first match.
#[test]
fn get_source_prefers_the_first_registered() {
    let a = Source::new(&[FIRE]).rc();
    let b = Source::new(&[FIRE]).rc();
    let r = Rig::with_source(&a);
    r.mgr.register_dispatch_source_impl(Some(&b.dyns()));
    let got = r.mgr.get_dispatch_source_impl(FIRE).unwrap();
    assert_eq!(ptr_of(&got), ptr_of(&a));
}

/// Behaviour: a type no source handles has no source, and neither does a manager with no sources. Why: the lookup returns null when the walk ends without a match.
#[test]
fn get_source_none_when_nobody_handles_the_type() {
    let fire = Source::new(&[FIRE]).rc();
    let r = Rig::new();
    assert!(r.mgr.get_dispatch_source_impl(FIRE).is_none());
    r.mgr.register_dispatch_source_impl(Some(&fire.dyns()));
    assert!(r.mgr.get_dispatch_source_impl(POLICE).is_none());
}

/// Behaviour: unregistering a source removes it, so its type has no source any more. Why: the original erases the matching entry from its source vector.
#[test]
fn unregister_removes_the_source() {
    let fire = Source::new(&[FIRE]).rc();
    let police = Source::new(&[POLICE]).rc();
    let r = Rig::with_source(&fire);
    r.mgr.register_dispatch_source_impl(Some(&police.dyns()));
    r.mgr.unregister_dispatch_source_impl(Some(&fire.dyns()));
    assert!(r.mgr.get_dispatch_source_impl(FIRE).is_none());
    assert!(r.mgr.get_dispatch_source_impl(POLICE).is_some());
    assert_eq!(r.mgr.sources.borrow().len(), 1);
}

/// Behaviour: a source registered twice needs two unregisters. Why: the original removes only the first equal entry and returns.
#[test]
fn unregister_removes_only_the_first_equal_entry() {
    let fire = Source::new(&[FIRE]).rc();
    let r = Rig::with_source(&fire);
    r.mgr.register_dispatch_source_impl(Some(&fire.dyns()));
    r.mgr.unregister_dispatch_source_impl(Some(&fire.dyns()));
    assert_eq!(r.mgr.sources.borrow().len(), 1);
    assert!(r.mgr.get_dispatch_source_impl(FIRE).is_some());
}

/// Behaviour: unregistering a source that was never registered changes nothing, also on an empty list. Why: the original walks to the end without a match and returns.
#[test]
fn unregister_unknown_source_is_a_no_op() {
    let fire = Source::new(&[FIRE]).rc();
    let other = Source::new(&[POLICE]).rc();
    let r = Rig::new();
    r.mgr.unregister_dispatch_source_impl(Some(&other.dyns()));
    r.mgr.register_dispatch_source_impl(Some(&fire.dyns()));
    r.mgr.unregister_dispatch_source_impl(Some(&other.dyns()));
    assert_eq!(r.mgr.sources.borrow().len(), 1);
}

/// Behaviour: registering keeps the registration order, and a null source is kept as an entry. Why: the original pushes whatever pointer it is given, including null, onto the vector.
#[test]
fn register_keeps_order_and_null_entries() {
    let fire = Source::new(&[FIRE]).rc();
    let r = Rig::new();
    r.mgr.register_dispatch_source_impl(None);
    r.mgr.register_dispatch_source_impl(Some(&fire.dyns()));
    let v = r.mgr.sources.borrow();
    assert_eq!(v.len(), 2);
    assert!(v[0].is_none());
    assert!(v[1].is_some());
}

/// Behaviour: the dispatch count is per type. Why: the original counts the list entries whose type equals the argument.
#[test]
fn dispatch_count_counts_by_type() {
    let r = Rig::new();
    r.push(FIRE, 1, 0, None);
    r.push(POLICE, 2, 0, None);
    r.push(FIRE, 3, 0, None);
    assert_eq!(r.mgr.get_dispatch_count_impl(FIRE), 2);
    assert_eq!(r.mgr.get_dispatch_count_impl(POLICE), 1);
    assert_eq!(r.mgr.get_dispatch_count_impl(5), 0);
}

/// Behaviour: an empty manager counts zero dispatches of any type. Why: the loop never runs and the counter starts at zero.
#[test]
fn dispatch_count_is_zero_on_an_empty_manager() {
    let r = Rig::new();
    assert_eq!(r.mgr.get_dispatch_count_impl(FIRE), 0);
}

/// Behaviour: the ID array lists the IDs of the type in list order and skips other types. Why: the original copies `id` of each matching entry while walking the list from the front.
#[test]
fn id_array_lists_ids_of_the_type_in_list_order() {
    let r = Rig::new();
    r.push(FIRE, 7, 0, None);
    r.push(POLICE, 8, 0, None);
    r.push(FIRE, 5, 0, None);
    r.push(FIRE, 9, 0, None);
    let mut out = [0u32; 4];
    let mut max = 4u32;
    r.mgr.get_dispatch_id_array_impl(FIRE, &mut out, &mut max);
    assert_eq!(out, [7, 5, 9, 0]);
}

/// Behaviour: the ID array stops once it has written as many IDs as the caller's maximum, and leaves the maximum as it was. Why: the original compares the written count with `*max` after each write and returns; it never updates `*max`.
#[test]
fn id_array_stops_at_the_maximum() {
    let r = Rig::new();
    for id in 1..=4 {
        r.push(FIRE, id, 0, None);
    }
    let mut out = [0u32; 4];
    let mut max = 2u32;
    r.mgr.get_dispatch_id_array_impl(FIRE, &mut out, &mut max);
    assert_eq!(out, [1, 2, 0, 0]);
    assert_eq!(max, 2);
}

/// Behaviour: a maximum of zero never stops the copy. Why: the original checks `count == *max` only after incrementing, so a zero maximum is never reached and every match is written.
#[test]
fn id_array_with_zero_maximum_writes_every_match() {
    let r = Rig::new();
    for id in 1..=3 {
        r.push(FIRE, id, 0, None);
    }
    let mut out = [0u32; 3];
    let mut max = 0u32;
    r.mgr.get_dispatch_id_array_impl(FIRE, &mut out, &mut max);
    assert_eq!(out, [1, 2, 3]);
}

/// Behaviour: the dispatch info of an ID is a copy of the stored entry, and an unknown ID has none. Why: the original copies the 56-byte entry for the first matching ID and returns false when none matches.
#[test]
fn dispatch_info_finds_by_id() {
    let r = Rig::new();
    let n = r.push(POLICE, 4, 12, None);
    n.borrow_mut().target_x = 33.5;
    r.push(FIRE, 6, 0, None);
    let got = r.mgr.dispatch_info_impl(4).unwrap();
    assert_eq!((got.dispatch_type.0, got.id, got.reserved_8), (POLICE, 4, 12));
    assert!((got.target_x - 33.5).abs() < f32::EPSILON);
    assert!(r.mgr.dispatch_info_impl(5).is_none());
}

/// Behaviour: with no pylon and no automaton the automaton lookup finds nothing, for a pylon that is not in any dispatch too. Why: the original returns the automaton of the first entry whose pylon pointer equals the argument, or null.
#[test]
fn automaton_from_pylon_is_none_without_a_match() {
    let r = Rig::new();
    let p = Pylon::new(1);
    let other = Pylon::new(2);
    r.push(FIRE, 1, 0, Some(&other));
    assert!(r.mgr.get_automaton_from_pylon_impl(Some(&p.dynp())).is_none());
    assert!(r.mgr.get_automaton_from_pylon_impl(Some(&other.dynp())).is_none());
    assert!(r.mgr.get_automaton_from_pylon_impl(None).is_none());
}

/// Behaviour: `CanDispatch` answers what the source answers, whatever the source's "at maximum" flag says. Why: in the original a fire-dispatch click on open land with no pylon picked sends one fire engine (B0636, scenarios/diff/b0537_fire_engines.lua: automata 1/24/0/0 after the click). The dispatch control only calls `Dispatch` when `CanDispatch` is true, so the manager passes the source's answer through.
#[test]
fn can_dispatch_returns_the_source_answer() {
    let mut s = Source::new(&[FIRE]);
    s.can = true;
    s.needs_pylon = false;
    let s = s.rc();
    let r = Rig::with_source(&s);
    assert!(r.mgr.can_dispatch_impl(FIRE, 10.0, 20.0));

    let mut s = Source::new(&[FIRE]);
    s.can = false;
    s.needs_pylon = true;
    let s = s.rc();
    let r = Rig::with_source(&s);
    assert!(!r.mgr.can_dispatch_impl(FIRE, 10.0, 20.0));
}

/// Behaviour: `CanDispatch` for a type with no source is false. Why: the original returns 0 when `GetDispatchSource` is null.
#[test]
fn can_dispatch_without_source_is_false() {
    let r = Rig::new();
    assert!(!r.mgr.can_dispatch_impl(FIRE, 0.0, 0.0));
}
