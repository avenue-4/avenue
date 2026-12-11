//! Construction, `Init`, `Shutdown`, the requester list and the signs switch.
use super::tests_support::*;
use super::*;
use av_testkit::World;

/// Behaviour: a new developer is stopped, shows signs and labels, and has not yet seen a time of day. Why: the original's constructor sets the visibility flag, a 0.4 hour threshold and a last time of -100.
#[test]
fn new_developer_state() {
    let d = developer();
    assert_eq!(d.run_state(), 0);
    assert!(d.are_signs_and_labels_visible());
    assert_eq!(d.time_change_threshold(), 0.4);
    assert_eq!(d.last_time_of_day(), -100.0);
    assert!(d.requesters.borrow().is_empty());
}

/// Behaviour: starting the developer makes it sweep the city in tracts of 8 cells and adds the wealth requester. Why: the original sets the tract rectangle to (0, 0, cells/8 - 1) and registers one wealth requester.
#[test]
fn init_covers_the_city_and_adds_the_wealth_requester() {
    let _w = World::builder().city(City::of(64)).bus().build();
    let d = developer();
    assert!(d.init());
    assert_eq!(d.run_state(), 1);
    let it = d.it();
    assert_eq!((it.byte_0, it.value_4, it.value_8, it.value_c), (0, 0, 0, 1));
    assert_eq!((it.rect.left, it.rect.top, it.rect.right, it.rect.bottom), (0, 0, 7, 7));
    assert_eq!(d.requesters.borrow().len(), 1);
    assert!(d.wealth_requester_added());
}

/// Behaviour: a city smaller than one tract still has a one-tract sweep. Why: the original uses 0 instead of -1 for the far edge when the tract count is 0.
#[test]
fn init_of_a_city_smaller_than_a_tract() {
    let _w = World::builder().city(City::of(4)).bus().build();
    let d = developer();
    d.init();
    let it = d.it();
    assert_eq!((it.rect.right, it.rect.bottom), (0, 0));
}

/// Behaviour: starting twice registers nothing twice. Why: the original returns at once when already initialised.
#[test]
fn init_runs_once() {
    let _w = World::builder().city(City::of(64)).bus().build();
    let d = developer();
    d.init();
    d.init();
    assert_eq!(d.requesters.borrow().len(), 1);
}

/// Behaviour: the developer listens to thirteen notifications while it runs and to none after shutdown. Why: the original adds and removes the same fixed list.
#[test]
fn init_subscribes_and_shutdown_unsubscribes() {
    let w = World::builder().city(City::of(64)).bus().build();
    let d = developer();
    d.init();
    let mut want = NOTIFICATIONS.to_vec();
    want.sort_unstable();
    assert_eq!(w.subscriptions(&d), want);
    d.shutdown();
    assert!(w.subscriptions(&d).is_empty());
}

/// Behaviour: shutting down stops the sweep and forgets the tracked props and requesters. Why: the original clears the timed and night lists and the requester list and resets the run state.
#[test]
fn shutdown_forgets_props_and_requesters() {
    let _w = World::builder().city(City::of(64)).bus().build();
    let d = developer();
    d.init();
    let p = Prop::new();
    d.night_light_props.borrow_mut().push(Some(p.face()));
    d.time_of_day_props.borrow_mut().push(p.face());
    d.sim_date_props.borrow_mut().push(p.face());
    d.effect_trigger_props.borrow_mut().insert(5, vec![p.face()]);
    assert!(d.shutdown());
    assert_eq!(d.run_state(), 0);
    assert!(d.night_light_props.borrow().is_empty());
    assert!(d.time_of_day_props.borrow().is_empty());
    assert!(d.sim_date_props.borrow().is_empty());
    assert_eq!(d.effect_trigger_props.borrow().len(), 0);
    assert!(d.requesters.borrow().is_empty());
    assert!(!d.wealth_requester_added());
}

/// Behaviour: removing a requester removes only its first registration and ignores unknown ones. Why: the original searches the list for the first matching pointer.
#[test]
fn requesters_are_removed_one_at_a_time() {
    let d = developer();
    let a = requester(&Rc::new(Requester::default()));
    let b = requester(&Rc::new(Requester::default()));
    d.add_prop_requester(Some(&a));
    d.add_prop_requester(Some(&a));
    d.remove_prop_requester(Some(&b));
    assert_eq!(d.requesters.borrow().len(), 2);
    d.remove_prop_requester(Some(&a));
    assert_eq!(d.requesters.borrow().len(), 1);
}

/// Behaviour: hiding signs clears the visible flag on every tracked sign, showing sets it again. Why: the original clears or sets occupant flag 2.
#[test]
fn signs_follow_the_visibility_switch() {
    let d = developer();
    let p = Prop::new();
    d.sign_label_props.borrow_mut().push(p.face());
    d.toggle_signs_and_labels();
    assert!(!d.are_signs_and_labels_visible());
    d.toggle_signs_and_labels();
    assert_eq!(*p.flags.borrow(), vec![(false, 2), (true, 2)]);
}

/// Behaviour: asking for the current visibility changes nothing. Why: the original returns when the value is unchanged.
#[test]
fn showing_visible_signs_does_nothing() {
    let d = developer();
    let p = Prop::new();
    d.sign_label_props.borrow_mut().push(p.face());
    d.show_signs_and_labels(true);
    assert!(p.flags.borrow().is_empty());
}

fn sweep(d: &PropDeveloper, steps: usize) -> Vec<(i32, i32)> {
    let mut seen = Vec::new();
    for _ in 0..steps {
        d.do_idle_with(|x, z| seen.push((x, z)));
    }
    seen
}

/// Behaviour: the first idle step only arms the sweep; then each step handles one tract, row by row, and starts over after the last. Why: the original turns state 1 into 2 and walks x before z, restarting at the origin.
#[test]
fn idle_sweeps_the_tracts_and_wraps() {
    let d = developer();
    d.put_run_state(1);
    {
        let mut it = d.it_mut();
        it.rect.left = 0;
        it.rect.top = 0;
        it.rect.right = 1;
        it.rect.bottom = 1;
    }
    assert!(sweep(&d, 1).is_empty());
    assert_eq!(sweep(&d, 6), vec![(0, 0), (1, 0), (0, 1), (1, 1), (0, 0), (1, 0)]);
}

/// Behaviour: a stopped developer sweeps nothing. Why: the original acts only in run states 1 and 2.
#[test]
fn idle_does_nothing_while_stopped() {
    let d = developer();
    assert!(sweep(&d, 3).is_empty());
}
