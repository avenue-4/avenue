//! Unit tests of the advisor base that need no city services: names, head lists, the event list, the advice lookups, the command trigger scan, the month counter and the save layout.
use super::*;
use av_testkit::RamSegment;
use av_testkit::api::FakeAdviceInterface;
use framework::object::RoleLookup as _;

/// A minimal advice: the numbers the advisor reads, a flag word and a counter of trigger evaluations.
struct Adv {
    guid: i32,
    session: i32,
    command: i32,
    flags: Cell<i32>,
    trigger: bool,
    trigger_calls: Cell<u32>,
}

impl Adv {
    fn new(guid: i32, session: i32) -> Rc<Self> {
        Rc::new(Self { guid, session, command: 0, flags: Cell::new(0), trigger: false, trigger_calls: Cell::new(0) })
    }

    fn with_command(guid: i32, command: i32, flags: i32, trigger: bool) -> Rc<Self> {
        Rc::new(Self { guid, session: 0, command, flags: Cell::new(flags), trigger, trigger_calls: Cell::new(0) })
    }
}

impl Object for Adv {}

impl FakeAdviceInterface for Adv {
    fn get_guid(&self) -> i32 {
        self.guid
    }
    fn get_session_id(&self) -> i32 {
        self.session
    }
    fn get_command_id(&self) -> i32 {
        self.command
    }
    fn get_priority(&self) -> i32 {
        0
    }
    fn get_trigger(&self) -> bool {
        self.trigger_calls.set(self.trigger_calls.get() + 1);
        self.trigger
    }
    fn check_flags(&self, mask: i32) -> bool {
        self.flags.get() & mask != 0
    }
    fn set_flags(&self, mask: i32, on: bool) -> bool {
        let f = self.flags.get();
        self.flags.set(if on { f | mask } else { f & !mask });
        true
    }
}

/// Puts the advices into the advisor's list in order, as a load would.
fn load(a: &Advisor, advices: &[Rc<Adv>]) {
    for x in advices {
        let advice: Rc<dyn AdviceInterface> = x.clone();
        a.advices.borrow_mut().push(AdviceInfo {
            advice: Some(advice),
            next_allowed_day: 0,
            expire_day: 0,
            activation_month: 0,
        });
    }
}

/// Behaviour: a new advisor has empty names, zero counters, no head and the male list selected.
/// Why: the original constructor zeroes the counters and writes head -1 and gender 1.
#[test]
fn new_advisor_starts_empty() {
    let a = Advisor::new();
    assert_eq!((a.month_count(), a.day(), a.get_id(), a.advice_cursor()), (0, 0, 0, 0));
    assert_eq!(a.lua_index(), 0);
    assert!(a.advices.borrow().is_empty());
    assert!(a.get_current_advices().is_empty());
    assert!(a.events.borrow().is_empty());
    assert_eq!(a.get_name().as_str(), "");
    assert_eq!(a.get_personal_name().as_str(), "");
    assert_eq!((a.head_anim(), a.head_is_male()), (None, true));
}

/// Behaviour: the advisor's class ID is the plain advisor's.
/// Why: the original `GetCLSID` returns -355911756, which is 0xeac937b4.
#[test]
fn class_id_is_the_plain_advisor() {
    assert_eq!(Advisor::new().get_gzclsid(), 0xeac9_37b4);
    assert_eq!(CLSID_ADVISOR, 0xeac9_37b4);
}

/// Behaviour: the advice flag bits the base uses.
/// Why: the original activation sets flag 2, clears 8, the once flag is 4, event advices are 0x40 and a forced advice is 0x400.
#[test]
fn advice_flag_values_match_the_original() {
    assert_eq!(ADVICE_FLAG_ACTIVE, 0x2);
    assert_eq!(ADVICE_FLAG_ONCE, 0x4);
    assert_eq!(ADVICE_FLAG_NEW, 0x8);
    assert_eq!(ADVICE_FLAG_EVENT, 0x40);
    assert_eq!(ADVICE_FLAG_FORCED, 0x400);
}

/// Behaviour: setting the name keeps the personal name apart and a second set replaces the first.
/// Why: the original copies the given string into its own name string, and the personal name is a separate string.
#[test]
fn names_are_independent_and_replaceable() {
    let a = Advisor::new();
    a.set_name(&EngineString::from_str("Finance"));
    a.set_personal_name(&EngineString::from_str("Ms. Moneybags"));
    assert_eq!(a.get_name().as_str(), "Finance");
    assert_eq!(a.get_personal_name().as_str(), "Ms. Moneybags");
    a.set_name(&EngineString::from_str("Safety"));
    assert_eq!(a.get_name().as_str(), "Safety");
    assert_eq!(a.get_personal_name().as_str(), "Ms. Moneybags");
}

/// Behaviour: the returned name is a copy, so changing it does not change the advisor.
/// Why: the original returns the string by pointer into its own storage, but the port hands out an owned copy; the stored name must stay what was set.
#[test]
fn returned_name_is_a_copy() {
    let a = Advisor::new();
    a.set_name(&EngineString::from_str("Traffic"));
    let mut n = a.get_name();
    n.copy_from(&EngineString::from_str("Other"));
    assert_eq!(a.get_name().as_str(), "Traffic");
}

/// Behaviour: the head counts are per gender: true counts the male list, false the female list.
/// Why: the original returns the size of the list at 0xff8 for true and the one at 0x110 for false.
#[test]
fn head_counts_follow_the_gender() {
    let a = Advisor::new();
    a.heads_male.borrow_mut().extend([1, 2, 3]);
    a.heads_female.borrow_mut().push(9);
    assert_eq!(a.get_head_anim_count(true), 3);
    assert_eq!(a.get_head_anim_count(false), 1);
}

/// Behaviour: choosing a head in range stores both the index and the gender.
/// Why: the original writes the index and the gender flag when the index is below the list size.
#[test]
fn set_head_in_range_stores_index_and_gender() {
    let a = Advisor::new();
    a.heads_male.borrow_mut().extend([4, 5]);
    assert!(a.set_head_anim(true, 1));
    assert_eq!((a.head_anim(), a.head_is_male()), (Some(1), true));
}

/// Behaviour: choosing the index equal to the list size fails and clears the head.
/// Why: the original needs the count to be strictly greater than the index.
#[test]
fn set_head_at_the_count_fails() {
    let a = Advisor::new();
    a.heads_male.borrow_mut().extend([4, 5]);
    assert!(a.set_head_anim(true, 0));
    assert!(!a.set_head_anim(true, 2));
    assert_eq!(a.head_anim(), None);
}

/// Behaviour: a negative index fails and clears the head.
/// Why: the original only looks at the list when the index is not negative, and otherwise writes -1.
#[test]
fn set_head_negative_fails() {
    let a = Advisor::new();
    a.heads_male.borrow_mut().push(4);
    assert!(a.set_head_anim(true, 0));
    assert!(!a.set_head_anim(true, -3));
    assert_eq!(a.head_anim(), None);
}

/// Behaviour: a failed choice leaves the gender flag as it was.
/// Why: the original failure path writes only the index (-1), never the gender.
#[test]
fn failed_set_head_keeps_the_gender() {
    let a = Advisor::new();
    a.heads_female.borrow_mut().push(4);
    assert!(a.set_head_anim(false, 0));
    assert!(!a.set_head_anim(true, 5));
    assert!(!a.head_is_male());
}

/// Behaviour: with no current head the head value is 0 without any lookup in the scripts.
/// Why: the original returns 0 when the current index is negative, before it reads the advisor head table.
#[test]
fn head_value_without_head_is_zero() {
    let a = Advisor::new();
    a.heads_male.borrow_mut().push(4);
    assert_eq!(a.get_head_anim_id(2), 0);
}

/// Behaviour: a current index past the end of its list gives 0.
/// Why: the original compares the index against the list size before it indexes.
#[test]
fn head_value_past_the_list_is_zero() {
    let a = Advisor::new();
    a.heads_female.borrow_mut().push(4);
    a.put_head_anim(Some(1));
    a.put_head_is_male(false);
    assert_eq!(a.get_head_anim_id(2), 0);
}

/// Behaviour: pushed events are kept in arrival order and the push always succeeds.
/// Why: the original appends each pair to the back of its list.
#[test]
fn events_keep_arrival_order() {
    let a = Advisor::new();
    assert!(a.push_event(7, None));
    assert!(a.push_event(3, None));
    assert!(a.push_event(7, None));
    let ids: Vec<i32> = a.events.borrow().iter().map(|e| e.0).collect();
    assert_eq!(ids, [7, 3, 7]);
}

/// Behaviour: no advice means no command can trigger.
/// Why: the original returns false at once when the advice vector is empty.
#[test]
fn empty_advisor_triggers_no_command() {
    assert!(!Advisor::new().command_would_trigger(5));
}

/// Behaviour: a command triggers when an advice has that command ID and its trigger holds.
/// Why: the original returns true for the first advice that is not an event advice, has the command and whose trigger is true.
#[test]
fn matching_command_with_true_trigger_triggers() {
    let a = Advisor::new();
    load(&a, &[Adv::with_command(1, 5, 0, true)]);
    assert!(a.command_would_trigger(5));
}

/// Behaviour: another command ID does not trigger.
/// Why: the original compares the advice's command ID with the one asked.
#[test]
fn other_command_does_not_trigger() {
    let a = Advisor::new();
    load(&a, &[Adv::with_command(1, 5, 0, true)]);
    assert!(!a.command_would_trigger(6));
}

/// Behaviour: a matching command whose trigger is false does not trigger.
/// Why: the original needs the advice's trigger to answer true as well.
#[test]
fn false_trigger_does_not_trigger() {
    let a = Advisor::new();
    load(&a, &[Adv::with_command(1, 5, 0, false)]);
    assert!(!a.command_would_trigger(5));
}

/// Behaviour: event advices (flag 0x40) are skipped even when command and trigger match.
/// Why: the original checks that flag 64 is not set before it looks at the command.
#[test]
fn event_advice_is_skipped() {
    let a = Advisor::new();
    let ev = Adv::with_command(1, 5, ADVICE_FLAG_EVENT, true);
    load(&a, std::slice::from_ref(&ev));
    assert!(!a.command_would_trigger(5));
    assert_eq!(ev.trigger_calls.get(), 0);
}

/// Behaviour: the scan runs from the last advice to the first and stops at the first hit.
/// Why: the original walks the vector backwards, so a trigger earlier in the list is never evaluated once a later one answered true.
#[test]
fn command_scan_runs_last_to_first() {
    let a = Advisor::new();
    let first = Adv::with_command(1, 5, 0, true);
    let last = Adv::with_command(2, 5, 0, true);
    load(&a, &[first.clone(), last.clone()]);
    assert!(a.command_would_trigger(5));
    assert_eq!(last.trigger_calls.get(), 1);
    assert_eq!(first.trigger_calls.get(), 0);
}

/// Behaviour: the scan goes on to earlier advices when a later one does not trigger.
/// Why: the original loop continues down to index 0 before answering false.
#[test]
fn command_scan_continues_past_a_false_trigger() {
    let a = Advisor::new();
    let first = Adv::with_command(1, 5, 0, true);
    let last = Adv::with_command(2, 5, 0, false);
    load(&a, &[first.clone(), last.clone()]);
    assert!(a.command_would_trigger(5));
    assert_eq!(last.trigger_calls.get(), 1);
    assert_eq!(first.trigger_calls.get(), 1);
}

/// Behaviour: an advice is found by GUID, and an unknown GUID gives nothing.
/// Why: the original returns the first advice in the list whose GUID equals the asked one, else null.
#[test]
fn advice_by_guid() {
    let a = Advisor::new();
    let one = Adv::new(10, 1);
    let two = Adv::new(20, 2);
    load(&a, &[one.clone(), two.clone()]);
    let got = a.get_advice_by_guid(20).expect("found");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&two)));
    assert!(a.get_advice_by_guid(99).is_none());
}

/// Behaviour: with two advices of the same GUID the first in the list wins.
/// Why: the original walks from the front and returns at the first match.
#[test]
fn advice_by_guid_returns_the_first_duplicate() {
    let a = Advisor::new();
    let one = Adv::new(10, 1);
    let two = Adv::new(10, 2);
    load(&a, &[one.clone(), two]);
    let got = a.get_advice_by_guid(10).expect("found");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&one)));
}

/// Behaviour: an advice is found by session ID, and an unknown one gives nothing.
/// Why: the original runs the same walk as the GUID lookup but compares the session ID.
#[test]
fn advice_by_session_id() {
    let a = Advisor::new();
    let one = Adv::new(10, 1);
    let two = Adv::new(20, 2);
    load(&a, &[one, two.clone()]);
    let got = a.get_advice_by_session_id(2).expect("found");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&two)));
    assert!(a.get_advice_by_session_id(10).is_none());
}

/// Behaviour: lookups in an empty advisor give nothing.
/// Why: the original loop does not run when the vector is empty and returns null.
#[test]
fn lookups_in_an_empty_advisor_find_nothing() {
    let a = Advisor::new();
    assert!(a.get_advice_by_guid(0).is_none());
    assert!(a.get_advice_by_session_id(0).is_none());
}

/// Behaviour: retiring nothing, or an advice that is not active, is refused.
/// Why: the original returns false for a null advice and for an advice whose active flag (2) is clear.
#[test]
fn retire_refuses_null_and_inactive() {
    let a = Advisor::new();
    assert!(!a.retire_advice(None));
    let idle: Rc<dyn AdviceInterface> = Adv::new(1, 1);
    assert!(!a.retire_advice(Some(&idle)));
}

/// Behaviour: the monthly step counts the month and succeeds.
/// Why: the original increments its month counter before it calls the monthly simulation.
#[test]
fn month_step_counts_months() {
    let o = AdvisorObject::new();
    assert!(o.base.simulate(&*o, 1));
    assert!(o.base.simulate(&*o, 1));
    assert_eq!(o.base.month_count(), 2);
}

/// Behaviour: an unknown simulation kind does nothing and still reports success.
/// Why: the original returns true for any kind other than 0 and 1 without touching the counters.
#[test]
fn unknown_simulation_kind_is_ignored() {
    let o = AdvisorObject::new();
    assert!(o.base.simulate(&*o, 2));
    assert!(o.base.simulate(&*o, -1));
    assert_eq!(o.base.month_count(), 0);
    assert_eq!(o.base.day(), 0);
}

/// Behaviour: the daily step of an advisor with no advices changes nothing.
/// Why: the original returns before the cursor moves when the advice list is empty.
#[test]
fn daily_step_without_advices_is_inert() {
    let o = AdvisorObject::new();
    o.base.put_advice_cursor(3);
    o.base.simulate_day(&*o);
    assert_eq!(o.base.advice_cursor(), 3);
    assert!(o.base.get_current_advices().is_empty());
}

fn save_of(o: &Rc<AdvisorObject>) -> Vec<u8> {
    let seg = RamSegment::new();
    let s = o.role::<dyn Serializable>().expect("serializable");
    assert!(seg.write(&*s, 1, 1, 1));
    seg.record(1, 1, 1).expect("record")
}

fn le32(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// Behaviour: the save starts with version 3 and the Lua index, then the two names.
/// Why: the original writes the 16-bit version 3, the signed 32-bit Lua index and the two strings in that order, each
/// string as its 32-bit byte count then its bytes.
#[test]
fn save_starts_with_version_index_and_names() {
    let o = AdvisorObject::new();
    o.base.put_lua_index(12);
    o.base.set_name(&EngineString::from_str("Ab"));
    o.base.set_personal_name(&EngineString::from_str("Cde"));
    let b = save_of(&o);
    assert_eq!(u16::from_le_bytes([b[0], b[1]]), 3);
    assert_eq!(le32(&b, 2), 12);
    assert_eq!(le32(&b, 6), 2);
    assert_eq!(&b[10..12], b"Ab");
    assert_eq!(le32(&b, 12), 3);
    assert_eq!(&b[16..19], b"Cde");
}

/// Behaviour: after the names the save holds month count, day, advisor ID and cursor, then the advice count and the event count.
/// Why: the original writes those four counters in that order, then the number of advices and the number of events.
#[test]
fn save_counters_follow_the_names() {
    let o = AdvisorObject::new();
    o.base.put_month_count(11);
    o.base.put_day(22);
    o.base.put_id(33);
    o.base.put_advice_cursor(44);
    let b = save_of(&o);
    // 2 (version) + 4 (index) + 4 + 4 (two empty strings: their byte counts) = 14
    assert_eq!([le32(&b, 14), le32(&b, 18), le32(&b, 22), le32(&b, 26)], [11, 22, 33, 44]);
    assert_eq!((le32(&b, 30), le32(&b, 34)), (0, 0));
    assert_eq!(b.len(), 38);
}

/// Behaviour: pushed events with no subject are saved as a count and one id and empty subject each.
/// Why: the original writes the event count, then for each event its id and its subject object.
#[test]
fn save_counts_the_events() {
    let o = AdvisorObject::new();
    o.base.push_event(5, None);
    o.base.push_event(6, None);
    let b = save_of(&o);
    assert_eq!(le32(&b, 34), 2);
    assert_eq!(le32(&b, 38), 5);
}

/// Behaviour: a save loads back into a fresh advisor with the same names and counters.
/// Why: the original reads exactly the fields it writes, in the same order.
#[test]
fn save_round_trips_the_scalars() {
    let o = AdvisorObject::new();
    o.base.put_lua_index(4);
    o.base.set_name(&EngineString::from_str("Traffic"));
    o.base.set_personal_name(&EngineString::from_str("Tom"));
    o.base.put_month_count(7);
    o.base.put_day(300);
    o.base.put_id(2);
    o.base.put_advice_cursor(9);
    let seg = RamSegment::new();
    let s = o.role::<dyn Serializable>().expect("serializable");
    assert!(seg.write(&*s, 1, 1, 1));
    let p = AdvisorObject::new();
    let t = p.role::<dyn Serializable>().expect("serializable");
    assert!(seg.read(&*t, 1, 1, 1));
    assert_eq!(p.base.lua_index(), 4);
    assert_eq!(p.base.get_name().as_str(), "Traffic");
    assert_eq!(p.base.get_personal_name().as_str(), "Tom");
    assert_eq!((p.base.month_count(), p.base.day(), p.base.get_id(), p.base.advice_cursor()), (7, 300, 2, 9));
    // Saving the loaded advisor into a new segment gives the same bytes.
    assert_eq!(save_of(&p), save_of(&o));
}

/// Behaviour: a save with another version number is refused and nothing is loaded.
/// Why: the original returns false at once unless the version is exactly 3.
#[test]
fn load_refuses_other_versions() {
    let o = AdvisorObject::new();
    o.base.put_id(5);
    let seg = RamSegment::new();
    let s = o.role::<dyn Serializable>().expect("serializable");
    assert!(seg.write(&*s, 1, 1, 1));
    let mut bad = seg.record(1, 1, 1).expect("record");
    bad[0] = 2;
    seg.set_record(1, 1, 2, bad);
    let p = AdvisorObject::new();
    let t = p.role::<dyn Serializable>().expect("serializable");
    assert!(!seg.read(&*t, 1, 1, 2));
    assert_eq!(p.base.get_id(), 0);
}

/// Behaviour: events with equal keys keep their insertion order and the list stays sorted by key.
/// Why: the original multimap inserts at the upper bound of the key.
#[test]
fn multimap_insert_keeps_keys_sorted_and_ties_in_order() {
    let mut m = Vec::new();
    multimap_insert(&mut m, 5, 0);
    multimap_insert(&mut m, 1, 1);
    multimap_insert(&mut m, 5, 2);
    multimap_insert(&mut m, 9, 3);
    multimap_insert(&mut m, 5, 4);
    assert_eq!(m, [(1, 1), (5, 0), (5, 2), (5, 4), (9, 3)]);
}

/// Behaviour: negative keys sort before positive ones.
/// Why: the original multimap orders the signed event ids with the standard less-than.
#[test]
fn multimap_insert_orders_negative_keys_first() {
    let mut m = Vec::new();
    multimap_insert(&mut m, 2, 0);
    multimap_insert(&mut m, -2, 1);
    assert_eq!(m, [(-2, 1), (2, 0)]);
}
