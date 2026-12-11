//! The advice activation cycle of the advisor base: the daily activation pass over the advice list, the pass over the
//! active advices that keeps or retires each one, the activation and deactivation bookkeeping and the event pass.
//! Expected values are read from the original's `Advisor::simulate_day`, `simulate_day_events`,
//! `on_advice_activation` and `on_advice_deactivation`.
use super::*;
use av_testkit::World;
use av_testkit::api::FakeAdviceInterface;

/// Message posted when an advice becomes active (`sNotify(1, 0x8a09fa64, advice)`).
const MSG_ACTIVATED: u32 = 0x8a09_fa64;
/// Message sent when an advice is retired (`sNotify(0, 0x8a09fa65, advice)`).
const MSG_DEACTIVATED: u32 = 0x8a09_fa65;
/// Message sent when an active advice flagged for an update refreshes its text (`sNotify(0, 0x8a09fa66, advice)`).
const MSG_UPDATED: u32 = 0x8a09_fa66;
/// Message posted with the advisor and the command ID of an advice that has one (`sNotify(1, 0x8a09fa6c, advisor, id)`).
const MSG_ADVISOR_COMMAND: u32 = 0x8a09_fa6c;

/// A scripted advice: fixed numbers, a flag word, a fixed trigger result and counters of the calls the cycle makes.
struct Adv {
    priority: i32,
    command: i32,
    timeout: i32,
    frequency: i32,
    trigger: Cell<bool>,
    flags: Cell<i32>,
    trigger_calls: Cell<u32>,
    text_updates: Cell<u32>,
    subject: RefCell<Option<Rc<dyn AdviceSubjectInterface>>>,
    subject_sets: Cell<u32>,
}

impl Adv {
    fn new(priority: i32, flags: i32, trigger: bool) -> Rc<Self> {
        Rc::new(Self {
            priority,
            command: 0,
            timeout: 7,
            frequency: 30,
            trigger: Cell::new(trigger),
            flags: Cell::new(flags),
            trigger_calls: Cell::new(0),
            text_updates: Cell::new(0),
            subject: RefCell::new(None),
            subject_sets: Cell::new(0),
        })
    }
}

impl Object for Adv {}

impl FakeAdviceInterface for Adv {
    fn get_priority(&self) -> i32 {
        self.priority
    }
    /// The priority doubles as the guid: every test advice has its own.
    fn get_guid(&self) -> i32 {
        self.priority
    }
    fn get_trigger(&self) -> bool {
        self.trigger_calls.set(self.trigger_calls.get() + 1);
        self.trigger.get()
    }
    fn check_flags(&self, mask: i32) -> bool {
        self.flags.get() & mask != 0
    }
    fn set_flags(&self, mask: i32, on: bool) -> bool {
        let f = self.flags.get();
        self.flags.set(if on { f | mask } else { f & !mask });
        true
    }
    fn get_time_out_in_days(&self) -> i32 {
        self.timeout
    }
    fn get_frequency_in_days(&self) -> i32 {
        self.frequency
    }
    fn get_command_id(&self) -> i32 {
        self.command
    }
    fn update_text(&self) -> bool {
        self.text_updates.set(self.text_updates.get() + 1);
        true
    }
    fn set_event_subject(&self, s: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        self.subject_sets.set(self.subject_sets.get() + 1);
        *self.subject.borrow_mut() = s.cloned();
        true
    }
}

/// An event subject that carries nothing.
struct Subject;
impl Object for Subject {}
impl av_testkit::api::FakeAdviceSubjectInterface for Subject {}

/// An advisor holding `advices` in list order (as a load leaves them), on `day` of month `month`.
fn advisor(advices: &[Rc<Adv>], day: i32, month: i32) -> Rc<AdvisorObject> {
    let o = AdvisorObject::new();
    for x in advices {
        let advice: Rc<dyn AdviceInterface> = x.clone();
        o.base.advices.borrow_mut().push(AdviceInfo {
            advice: Some(advice),
            next_allowed_day: 0,
            expire_day: 0,
            activation_month: 0,
        });
    }
    o.base.put_day(day);
    o.base.put_month_count(month);
    o
}

/// Puts the advice at `idx` into the active state as the activation pass would have left it.
fn make_active(o: &AdvisorObject, a: &Rc<Adv>, idx: usize, expire_day: i32) {
    AdviceInterface::set_flags(&**a, ADVICE_FLAG_ACTIVE, true);
    o.base.advices.borrow_mut()[idx].expire_day = expire_day;
    let advice: Rc<dyn AdviceInterface> = a.clone();
    o.base.current.borrow_mut().insert(AdviceKey::new(advice), idx.trunc::<i32>());
}

/// How many advices the activation pass looked at: each visited inactive advice that passes the day and month gates
/// gets the current month as its activation month.
fn visited(o: &AdvisorObject, month: i32) -> usize {
    o.base.advices.borrow().iter().filter(|i| i.activation_month == month).count()
}

fn ids(w: &World) -> Vec<(u32, bool)> {
    w.sent().iter().map(|s| (s.id, s.posted)).collect()
}

/// Behaviour: the activation pass looks at `(int)(n * 0.033333335f + 1.0f)` advices a day: 1 for 29 advices, 2 for 30
/// and 59, 3 for 60.
/// Why: the original computes that float step count from the list size, so a list of 30 advices is walked twice as
/// fast as one of 29; the step count decides on which day each advice's trigger is evaluated.
#[test]
fn daily_step_count_follows_the_list_size() {
    let _w = World::builder().bus().build();
    for (n, steps) in [(29usize, 1usize), (30, 2), (59, 2), (60, 3), (1, 1)] {
        let list: Vec<_> = (0..n).map(|i| Adv::new(i.trunc::<i32>(), 0, false)).collect();
        let o = advisor(&list, 5, 1);
        o.base.simulate_day(&*o);
        assert_eq!(visited(&o, 1), steps, "{n} advices");
        assert_eq!(o.base.advice_cursor(), steps.trunc::<i32>(), "{n} advices");
        let calls: u32 = list.iter().map(|a| a.trigger_calls.get()).sum();
        assert_eq!(calls.wrap::<usize>(), steps, "one trigger evaluation per visited advice, {n} advices");
    }
}

/// Behaviour: the cursor goes back to 0 when it reaches the list size, before the step, and keeps counting after it.
/// Why: the original resets the cursor at the top of each step when it is not below the size, then increments it
/// after the step, so the cursor can rest at the size between days.
#[test]
fn the_cursor_wraps_at_the_list_size() {
    let _w = World::builder().bus().build();
    let list: Vec<_> = (0..3).map(|i| Adv::new(i, 0, false)).collect();
    let o = advisor(&list, 5, 1);
    o.base.put_advice_cursor(2);
    o.base.simulate_day(&*o);
    assert_eq!(o.base.advice_cursor(), 3, "the cursor rests at the size after the last advice");
    assert_eq!(o.base.advices.borrow()[2].activation_month, 1);
    o.base.put_month_count(2);
    o.base.simulate_day(&*o);
    assert_eq!(o.base.advice_cursor(), 1, "wrapped to 0, then one step");
    assert_eq!(o.base.advices.borrow()[0].activation_month, 2, "the step after the wrap visits advice 0");
    o.base.put_advice_cursor(7);
    o.base.put_month_count(3);
    o.base.simulate_day(&*o);
    assert_eq!(o.base.advice_cursor(), 1, "a cursor past the size also restarts at 0");
}

/// Behaviour: an advice is only considered when it is inactive, not an event advice, its next allowed day is not after
/// today and it was not considered this month yet; a skipped advice keeps its activation month and its trigger is
/// not evaluated.
/// Why: the original tests flag 2, flag 0x40, `next_allowed_day <= day` and `activation_month < month` before
/// storing the month and calling the trigger.
#[test]
fn the_activation_gate() {
    let _w = World::builder().bus().build();
    // (flags, next allowed day, activation month, considered)
    let cases = [
        (0, 5, 0, true),
        (0, 6, 0, false),
        (0, 0, 3, false),
        (0, 0, 2, true),
        (ADVICE_FLAG_ACTIVE, 0, 0, false),
        (ADVICE_FLAG_EVENT, 0, 0, false),
        (ADVICE_FLAG_ONCE, 0, 0, true),
    ];
    for (flags, next, month, considered) in cases {
        let a = Adv::new(0, flags, false);
        let o = advisor(std::slice::from_ref(&a), 5, 3);
        {
            let mut v = o.base.advices.borrow_mut();
            v[0].next_allowed_day = next;
            v[0].activation_month = month;
        }
        o.base.simulate_day(&*o);
        let stored = o.base.advices.borrow()[0].activation_month;
        assert_eq!(stored, if considered { 3 } else { month }, "flags {flags:#x} next {next} month {month}");
        let calls = a.trigger_calls.get();
        assert_eq!(calls, u32::from(considered), "flags {flags:#x} next {next} month {month}");
        assert_eq!(o.base.advice_cursor(), 1, "the cursor moves whether or not the advice is considered");
    }
}

/// Behaviour: a considered advice whose trigger is false stays inactive and is not considered again in the same month.
/// Why: the original stores the month before evaluating the trigger, whatever the trigger returns.
#[test]
fn a_false_trigger_is_not_retried_in_the_same_month() {
    let w = World::builder().bus().build();
    let a = Adv::new(0, 0, false);
    let o = advisor(std::slice::from_ref(&a), 5, 1);
    o.base.simulate_day(&*o);
    o.base.simulate_day(&*o);
    assert_eq!(a.trigger_calls.get(), 1);
    assert!(!AdviceInterface::check_flags(&*a, ADVICE_FLAG_ACTIVE));
    assert!(o.base.get_current_advices().is_empty());
    assert!(w.sent().is_empty());
    o.base.put_month_count(2);
    o.base.simulate_day(&*o);
    assert_eq!(a.trigger_calls.get(), 2, "the next month considers it again");
}

/// Behaviour: a triggered advice becomes active: flag 2 on and flag 8 off, next allowed day 0, expiry on today plus
/// its timeout, entered in the active map under its list index, and the activation message is posted; the same day's
/// second pass keeps it without a second trigger call only because the trigger still holds.
/// Why: `on_advice_activation` zeroes the next allowed day, stores `day + GetTimeOutInDays()`, sets flag 2, clears
/// flag 8 and posts 0x8a09fa64; the activation pass maps the advice to the cursor, which is its index.
#[test]
fn a_triggered_advice_is_activated() {
    let w = World::builder().bus().build();
    let list = [Adv::new(0, 0, false), Adv::new(0, ADVICE_FLAG_NEW, true)];
    let o = advisor(&list, 40, 1);
    o.base.put_advice_cursor(1);
    o.base.advices.borrow_mut()[1].next_allowed_day = 12;
    o.base.simulate_day(&*o);
    let a = &list[1];
    assert!(AdviceInterface::check_flags(&**a, ADVICE_FLAG_ACTIVE));
    assert!(!AdviceInterface::check_flags(&**a, ADVICE_FLAG_NEW));
    let info = &o.base.advices.borrow()[1];
    assert_eq!((info.next_allowed_day, info.expire_day, info.activation_month), (0, 47, 1));
    let current: Vec<i32> = o.base.current.borrow().values().copied().collect();
    assert_eq!(current, [1]);
    assert_eq!(ids(&w), [(MSG_ACTIVATED, true)]);
    // The activation pass evaluated the trigger once and the keep pass once more.
    assert_eq!(a.trigger_calls.get(), 2);
}

/// Behaviour: an advice with a command ID also posts the advisor command message with that ID, after the activation
/// message.
/// Why: `on_advice_activation` posts 0x8a09fa6c with the advisor and `GetCommandID()` when the ID is not 0.
#[test]
fn activation_posts_the_command_id() {
    let w = World::builder().bus().build();
    let a = Rc::new(Adv { command: 0x1234, ..Rc::into_inner(Adv::new(0, 0, true)).unwrap() });
    let o = advisor(std::slice::from_ref(&a), 3, 1);
    o.base.simulate_day(&*o);
    assert_eq!(ids(&w), [(MSG_ACTIVATED, true), (MSG_ADVISOR_COMMAND, true)]);
    assert_eq!(w.sent()[1].data(1), 0x1234);
}

/// Behaviour: an active advice past its expiry day is retired without evaluating its trigger: flags 0x40a cleared
/// (others kept), next allowed day = today + frequency, expiry 0, the event subject cleared, out of the active map,
/// and the deactivation message is sent at once.
/// Why: the keep pass retires an expired advice (`expire_day <= day`) without flag 0x8000 before the trigger test,
/// and `on_advice_deactivation` does exactly that bookkeeping and sends 0x8a09fa65.
#[test]
fn an_expired_advice_is_retired() {
    let w = World::builder().bus().build();
    let a = Adv::new(0, ADVICE_FLAG_FORCED | ADVICE_FLAG_NEW | 0x1000, true);
    let o = advisor(std::slice::from_ref(&a), 20, 1);
    o.base.advices.borrow_mut()[0].activation_month = 1;
    make_active(&o, &a, 0, 20);
    o.base.simulate_day(&*o);
    assert_eq!(a.trigger_calls.get(), 0);
    assert_eq!(a.flags.get(), 0x1000);
    let info = &o.base.advices.borrow()[0];
    assert_eq!((info.next_allowed_day, info.expire_day), (50, 0));
    assert!(o.base.current.borrow().is_empty());
    assert_eq!(a.subject_sets.get(), 1);
    assert_eq!(ids(&w), [(MSG_DEACTIVATED, false)]);
}

/// Behaviour: a retired advice flagged once never comes back: its next allowed day is `i32::MAX`.
/// Why: `on_advice_deactivation` stores 2147483647 instead of `day + frequency` when flag 4 is set.
#[test]
fn a_once_advice_is_retired_for_good() {
    let _w = World::builder().bus().build();
    let a = Adv::new(0, ADVICE_FLAG_ONCE, false);
    let o = advisor(std::slice::from_ref(&a), 20, 1);
    o.base.advices.borrow_mut()[0].activation_month = 1;
    make_active(&o, &a, 0, 99);
    o.base.simulate_day(&*o);
    assert_eq!(o.base.advices.borrow()[0].next_allowed_day, i32::MAX);
    assert!(AdviceInterface::check_flags(&*a, ADVICE_FLAG_ONCE), "flag 4 is not among the cleared 0x40a");
}

/// Behaviour: an expired advice flagged 0x8000 is not retired by its age; it stays while its trigger holds and is
/// retired when the trigger fails.
/// Why: with flag 0x8000 the original skips the expiry retirement and falls through to the trigger test.
#[test]
fn a_no_expire_advice_outlives_its_expiry() {
    let w = World::builder().bus().build();
    let a = Adv::new(0, 0x8000, true);
    let o = advisor(std::slice::from_ref(&a), 20, 1);
    o.base.advices.borrow_mut()[0].activation_month = 1;
    make_active(&o, &a, 0, 3);
    o.base.simulate_day(&*o);
    assert_eq!(a.trigger_calls.get(), 1);
    assert_eq!(o.base.current.borrow().len(), 1);
    assert!(w.sent().is_empty());
    a.trigger.set(false);
    o.base.simulate_day(&*o);
    assert!(o.base.current.borrow().is_empty());
    assert_eq!(ids(&w), [(MSG_DEACTIVATED, false)]);
}

/// Behaviour: a sticky advice (0x100) stays active with a false trigger, and its trigger is not even evaluated.
/// Why: the original keeps an advice when it is not flagged 8 and is flagged 0x100 or triggered, testing 0x100 first.
#[test]
fn a_sticky_advice_stays_without_its_trigger() {
    let w = World::builder().bus().build();
    let a = Adv::new(0, ADVICE_FLAG_STICKY, false);
    let o = advisor(std::slice::from_ref(&a), 20, 1);
    o.base.advices.borrow_mut()[0].activation_month = 1;
    make_active(&o, &a, 0, 99);
    o.base.simulate_day(&*o);
    assert_eq!(a.trigger_calls.get(), 0);
    assert_eq!(o.base.current.borrow().len(), 1);
    assert!(w.sent().is_empty());
}

/// Behaviour: an active advice flagged 8 is retired even when sticky and triggered, without a trigger evaluation.
/// Why: the original's keep test starts with "not flagged 8".
#[test]
fn a_new_flagged_active_advice_is_dropped() {
    let w = World::builder().bus().build();
    let a = Adv::new(0, ADVICE_FLAG_NEW | ADVICE_FLAG_STICKY, true);
    let o = advisor(std::slice::from_ref(&a), 20, 1);
    o.base.advices.borrow_mut()[0].activation_month = 1;
    make_active(&o, &a, 0, 99);
    o.base.simulate_day(&*o);
    assert_eq!(a.trigger_calls.get(), 0);
    assert!(o.base.current.borrow().is_empty());
    assert_eq!(a.flags.get(), ADVICE_FLAG_STICKY);
    assert_eq!(ids(&w), [(MSG_DEACTIVATED, false)]);
}

/// Behaviour: a kept advice flagged 0x10 refreshes its text and sends the update message every day it is kept; the
/// flag stays set.
/// Why: the original calls the advice's text update and sends 0x8a09fa66 when flag 0x10 is set, and does not clear
/// the flag in the daily step.
#[test]
fn a_kept_advice_flagged_for_update_refreshes_its_text() {
    let w = World::builder().bus().build();
    let a = Adv::new(0, ADVICE_FLAG_UPDATE, true);
    let o = advisor(std::slice::from_ref(&a), 20, 1);
    o.base.advices.borrow_mut()[0].activation_month = 1;
    make_active(&o, &a, 0, 99);
    o.base.simulate_day(&*o);
    o.base.simulate_day(&*o);
    assert_eq!(a.text_updates.get(), 2);
    assert!(AdviceInterface::check_flags(&*a, ADVICE_FLAG_UPDATE));
    assert_eq!(ids(&w), [(MSG_UPDATED, false), (MSG_UPDATED, false)]);
}

/// Behaviour: the keep pass walks the active map in key order (priority, then address) and retires several advices in
/// one day; an advice activated earlier the same day is checked by the keep pass too.
/// Why: the original iterates the whole map after the activation steps, taking the successor before a possible erase.
#[test]
fn the_keep_pass_visits_every_active_advice() {
    let w = World::builder().bus().build();
    let list = [Adv::new(2, 0, false), Adv::new(1, 0, false), Adv::new(3, ADVICE_FLAG_STICKY, false)];
    let o = advisor(&list, 20, 1);
    for (i, a) in list.iter().enumerate() {
        o.base.advices.borrow_mut()[i].activation_month = 1;
        make_active(&o, a, i, 99);
    }
    o.base.simulate_day(&*o);
    assert_eq!(list[0].trigger_calls.get(), 1);
    assert_eq!(list[1].trigger_calls.get(), 1);
    let left: Vec<i32> = o.base.current.borrow().values().copied().collect();
    assert_eq!(left, [2]);
    assert_eq!(ids(&w), [(MSG_DEACTIVATED, false), (MSG_DEACTIVATED, false)]);
}

/// Behaviour: a pushed event activates the inactive advices mapped to its ID: each gets the current month and the
/// event subject, and a triggered one enters the active map under its index and is activated; the event is consumed.
/// Why: `simulate_day_events` walks the event multimap's range for the front event's ID, stores the month, sets the
/// subject, evaluates the trigger and activates, then pops the event.
#[test]
fn an_event_activates_its_inactive_advices() {
    let w = World::builder().bus().build();
    let list = [Adv::new(0, ADVICE_FLAG_EVENT, true), Adv::new(1, ADVICE_FLAG_EVENT, false)];
    let o = advisor(&list, 10, 4);
    multimap_insert(&mut o.base.event_map.borrow_mut(), 77, 0);
    multimap_insert(&mut o.base.event_map.borrow_mut(), 77, 1);
    multimap_insert(&mut o.base.event_map.borrow_mut(), 78, 1);
    let subject: Rc<dyn AdviceSubjectInterface> = Rc::new(Subject);
    o.base.push_event(77, Some(&subject));
    o.base.simulate_day_events(&*o);
    assert!(o.base.events.borrow().is_empty());
    for a in &list {
        assert!(a.subject.borrow().as_ref().is_some_and(|s| Rc::ptr_eq(s, &subject)));
        assert_eq!(a.trigger_calls.get(), 1);
    }
    assert_eq!(o.base.advices.borrow()[0].activation_month, 4);
    assert_eq!(o.base.advices.borrow()[1].activation_month, 4);
    assert!(AdviceInterface::check_flags(&*list[0], ADVICE_FLAG_ACTIVE));
    assert!(!AdviceInterface::check_flags(&*list[1], ADVICE_FLAG_ACTIVE));
    let current: Vec<i32> = o.base.current.borrow().values().copied().collect();
    assert_eq!(current, [0]);
    assert_eq!(o.base.advices.borrow()[0].expire_day, 17);
    assert_eq!(ids(&w), [(MSG_ACTIVATED, true)]);
}

/// Behaviour: an event for an already active advice flags it for an update, and only a triggered one takes the new
/// subject.
/// Why: the active branch of `simulate_day_events` sets flag 0x10, then sets the subject only when the trigger holds.
#[test]
fn an_event_flags_its_active_advices_for_update() {
    let w = World::builder().bus().build();
    let list = [Adv::new(0, ADVICE_FLAG_EVENT, true), Adv::new(1, ADVICE_FLAG_EVENT, false)];
    let o = advisor(&list, 10, 4);
    for (i, a) in list.iter().enumerate() {
        make_active(&o, a, i, 99);
        multimap_insert(&mut o.base.event_map.borrow_mut(), 5, i.trunc::<i32>());
    }
    let subject: Rc<dyn AdviceSubjectInterface> = Rc::new(Subject);
    o.base.push_event(5, Some(&subject));
    o.base.simulate_day_events(&*o);
    for a in &list {
        assert!(AdviceInterface::check_flags(&**a, ADVICE_FLAG_UPDATE));
        assert_eq!(a.trigger_calls.get(), 1);
    }
    assert_eq!(list[0].subject_sets.get(), 1);
    assert_eq!(list[1].subject_sets.get(), 0);
    assert_eq!(o.base.advices.borrow()[0].activation_month, 0, "an active advice keeps its month");
    assert!(w.sent().is_empty());
}

/// Behaviour: the event pass handles only the events present when it starts, front first, and an event ID without
/// advices is just consumed.
/// Why: the original reads the list size once and pops one front event per iteration.
#[test]
fn the_event_pass_consumes_the_events_in_order() {
    let _w = World::builder().bus().build();
    let list = [Adv::new(0, ADVICE_FLAG_EVENT, false)];
    let o = advisor(&list, 10, 4);
    multimap_insert(&mut o.base.event_map.borrow_mut(), 2, 0);
    o.base.push_event(9, None);
    o.base.push_event(2, None);
    o.base.simulate_day_events(&*o);
    assert!(o.base.events.borrow().is_empty());
    assert_eq!(list[0].trigger_calls.get(), 1);
}

/// Behaviour: the daily step runs the event pass after the activation and keep passes, even when nothing activates.
/// Why: the original's `simulate_day` ends with a call to `simulate_day_events`.
#[test]
fn the_daily_step_ends_with_the_event_pass() {
    let _w = World::builder().bus().build();
    let list = [Adv::new(0, ADVICE_FLAG_EVENT, true)];
    let o = advisor(&list, 10, 4);
    multimap_insert(&mut o.base.event_map.borrow_mut(), 3, 0);
    o.base.push_event(3, None);
    o.base.simulate_day(&*o);
    assert!(o.base.events.borrow().is_empty());
    assert!(AdviceInterface::check_flags(&*list[0], ADVICE_FLAG_ACTIVE));
}
