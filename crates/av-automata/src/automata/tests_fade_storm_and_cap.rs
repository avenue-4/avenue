//! The zoom-in fade storm (60-98 ms frames at zoom 4) and the live-play vehicle cap.
//! - The animation tick walks its automata in a `Vec`, finding the current automaton from a cursor ([`find_from_hint`]) instead of searching from the front on every step, which would be quadratic in the automata count.
//! - Re-leading the automata led by a removed one reads the list in place ([`crate::traffic_automata::traffic_ops_led_by`]).
//! - The live-play cap ([`crate::no_fade::vehicle_cap`]) is applied at runtime. The stored maximum keeps its unmodified value, which is what the save writes.
use super::*;
use std::time::Instant;

/// The walk of `do_animation_tick` over `list`: the next element taken before the body (from the
/// cursor), the body removing the current element when `remove` says so. The visit order.
fn walk_with_cursor(list: &RefCell<Vec<Rc<u32>>>, remove: impl Fn(u32) -> bool) -> Vec<u32> {
    let mut seen = Vec::new();
    let mut next = list.borrow().first().cloned();
    let mut hint = 0usize;
    while let Some(a) = next {
        next = {
            let l = list.borrow();
            let i = find_from_hint(&l, &a, hint);
            if let Some(i) = i {
                hint = i + 1;
            }
            i.and_then(|i| l.get(i + 1).cloned())
        };
        seen.push(*a);
        if remove(*a) {
            let mut l = list.borrow_mut();
            let i = l.iter().position(|x| Rc::ptr_eq(x, &a)).expect("in the list");
            l.remove(i);
        }
    }
    seen
}

/// The walk as the port did it before: the current automaton searched from the front.
fn walk_with_search(list: &RefCell<Vec<Rc<u32>>>, remove: impl Fn(u32) -> bool) -> Vec<u32> {
    let mut seen = Vec::new();
    let mut next = list.borrow().first().cloned();
    while let Some(a) = next {
        next = {
            let l = list.borrow();
            let i = l.iter().position(|x| Rc::ptr_eq(x, &a));
            i.and_then(|i| l.get(i + 1).cloned())
        };
        seen.push(*a);
        if remove(*a) {
            let mut l = list.borrow_mut();
            let i = l.iter().position(|x| Rc::ptr_eq(x, &a)).expect("in the list");
            l.remove(i);
        }
    }
    seen
}

fn list_of(n: u32) -> RefCell<Vec<Rc<u32>>> {
    RefCell::new((0..n).map(Rc::new).collect())
}

/// Behaviour: with automata removed along the way (every third one, as a burst of fades ending), the cursor walk visits every automaton once, in list order, and leaves the same list as a search from the front. Why: the next entry is taken before the body runs, so removing the current automaton (`RemoveAutomaton`) never skips one.
#[test]
fn cursor_walk_visits_the_same_automata_as_the_search() {
    let rm = |v: u32| v % 3 == 1;
    let (a, b) = (list_of(200), list_of(200));
    let seen_a = walk_with_cursor(&a, rm);
    let seen_b = walk_with_search(&b, rm);
    assert_eq!(seen_a, (0..200).collect::<Vec<_>>());
    assert_eq!(seen_a, seen_b);
    let left = |l: &RefCell<Vec<Rc<u32>>>| l.borrow().iter().map(|x| **x).collect::<Vec<_>>();
    assert_eq!(left(&a), left(&b));
    assert_eq!(left(&a).len(), 200 - 67);
}

/// Behaviour: [`find_from_hint`] answers the index of the first match from the front whatever the
/// hint (in range, one past, past the end, wrong). Why: the walk must pick the same node as the
/// search it replaces.
#[test]
fn find_from_hint_matches_position() {
    let l: Vec<Rc<u32>> = (0..10).map(Rc::new).collect();
    for (i, a) in l.iter().enumerate() {
        for hint in [0, i, i + 1, i.saturating_sub(1), 9, 10, 50] {
            assert_eq!(find_from_hint(&l, a, hint), Some(i), "item {i} hint {hint}");
        }
    }
    let stranger = Rc::new(3u32);
    assert_eq!(find_from_hint(&l, &stranger, 3), None, "compared by address, not by value");
}

/// Behaviour: 1500 automata with 500 of them leaving the list during the walk take well under
/// 5 ms. Why: the zoom-in fade storm; the search from the front made each step O(n).
#[test]
fn cursor_walk_scales_linearly() {
    let l = list_of(1500);
    let t = Instant::now();
    let seen = walk_with_cursor(&l, |v| v % 3 == 0);
    let el = t.elapsed();
    assert_eq!(seen.len(), 1500);
    assert_eq!(l.borrow().len(), 1000);
    assert!(el.as_millis() < 5, "walk of 1500 with 500 removals took {el:?}");
}

fn vehicle() -> Rc<dyn AutomatonInterface> {
    crate::automata_leaves::SC4VehicleCom::with_key(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 })
}

fn set_leader(t: &Rc<dyn AutomatonInterface>, l: Option<&Rc<dyn AutomatonInterface>>) {
    let c =
        framework::object::RoleLookup::role::<dyn crate::traffic_automata::TrafficAutomatonClass>(t).expect("traffic");
    *c.traffic().base.leader.borrow_mut() = l.cloned();
}

/// Behaviour: the automata re-led are exactly those whose leader is the removed automaton (by address), in list order, and the scan of 1500 cars stays fast. Why: each automaton's leader is compared with the pointer, and the list is read in place instead of cloned and wrapping every car on every removal.
#[test]
fn led_by_takes_exactly_the_followers_in_order() {
    let list: Vec<Rc<dyn AutomatonInterface>> = (0..1500).map(|_| vehicle()).collect();
    let gone = list[700].clone();
    let other = list[10].clone();
    let followers = [3usize, 701, 702, 1499];
    for &i in &followers {
        set_leader(&list[i], Some(&gone));
    }
    set_leader(&list[11], Some(&other));
    let led = crate::traffic_automata::traffic_ops_led_by(&list, &gone);
    let got: Vec<*const ()> = led.iter().map(|t| Rc::as_ptr(&t.as_automaton()).cast::<()>()).collect();
    let want: Vec<*const ()> = followers.iter().map(|&i| Rc::as_ptr(&list[i]).cast::<()>()).collect();
    assert_eq!(got, want);
    assert!(crate::traffic_automata::traffic_ops_led_by(&list, &list[500]).is_empty());

    let t = Instant::now();
    for a in list.iter().take(500) {
        let _ = crate::traffic_automata::traffic_ops_led_by(&list, a);
    }
    let el = t.elapsed();
    // 500 removals over 1500 cars: the old clone-and-wrap took about 750,000 allocations here.
    assert!(el.as_millis() < 500, "500 leader scans of 1500 cars took {el:?}");
    for a in &list {
        set_leader(a, None);
    }
}

/// Behaviour: the vehicle manager keeps the stored maximum (saved with `SetSint32`) and the derived field `(int)(n * 1.25)`; the live-play cap is only the runtime compare. Outside live play the runtime cap is the unmodified stored value. Why: saves must stay byte-for-byte unchanged whatever the live-play cap is (`crate::no_fade`).
#[test]
fn vehicle_cap_is_runtime_only() {
    let vm = crate::vehicle::VehicleManager::create();
    let mgr = vm.automata.clone();
    assert!(mgr.rd(|s| s.no_fade_cap));
    AutomataManagerInterface::set_max_count(&*vm, 150);
    assert_eq!(mgr.rd(|s| s.max_count), 150, "+0x4c keeps the original's maximum");
    assert_eq!(mgr.rd(|s| s.max_count_limit), 187, "+0x50 = (int)(150 * 1.25)");
    {
        let _on = crate::no_fade::force(true);
        assert_eq!(mgr.effective_max_count(), 150, "live play keeps the original maximum");
        assert_eq!(mgr.effective_max_count_limit(), 187);
        assert_eq!(mgr.rd(|s| s.max_count), 150, "the saved value does not move");
    }
    let _off = crate::no_fade::force(false);
    assert_eq!(mgr.effective_max_count(), 150);
    assert_eq!(mgr.effective_max_count_limit(), 187);

    let plain = AutomataManager::new();
    plain.put_max_count(150);
    plain.put_max_count_limit(187);
    let _on = crate::no_fade::force(true);
    assert_eq!(plain.effective_max_count(), 150, "only the vehicle manager is scaled");
    assert_eq!(plain.effective_max_count_limit(), 187);
}
