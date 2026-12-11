//! Behaviour tests of the safety advisor (AdvisorSafety, police / fire / health / education
//! events) through the test facade only (docs/CONTRACT-TESTS.md): the real advisor and advice
//! subject created by CLSID, fakes by interface for the advisor system (which records the Lua
//! globals and the events the advice scripts react to), the city and its disaster layer.
//! Inventory: tests/BEHAVIOURS.md.

use av_api::msg::{self, MessageId};
use std::cell::RefCell;
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;

use crate::behaviour_support::*;

/// The fire disaster's manager ID, which the safety advisor matches against.
const DISASTER_FIRE: i32 = 0x621c_da33;
/// The riot's manager ID.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
const DISASTER_RIOT: i32 = 0xca38_0b06_u32 as i32;

/// A disaster instance whose manager has `id`; a fire answers DisasterInstanceFireInterface with
/// its cause.
struct Instance {
    manager: Rc<Manager>,
    cause: i32,
}
struct Manager(i32);
impl Object for Manager {}
impl FakeDisasterManagerInterface for Manager {
    fn get_id(&self) -> i32 {
        self.0
    }
}
impl Object for Instance {
    framework::interfaces! { Instance { dyn DisasterInstance, dyn DisasterInstanceFireInterface, dyn Object } }
}
impl av_api::FakeDisasterInstance for Instance {
    fn get_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        Some(self.manager.clone())
    }
    fn as_fire_instance(&self) -> Option<Rc<dyn DisasterInstanceFireInterface>> {
        Some(Rc::new(Instance { manager: self.manager.clone(), cause: self.cause }))
    }
}
impl FakeDisasterInstanceFireInterface for Instance {
    fn get_cause(&self) -> i32 {
        self.cause
    }
}
fn instance(id: i32, cause: i32) -> Rc<dyn Object> {
    let made = Rc::new(Instance { manager: Rc::new(Manager(id)), cause });
    let typed: Rc<dyn DisasterInstance> = made.clone();
    framework::concrete_slot::publish_role(&typed);
    made
}

/// The disaster layer's cost block.
struct Layer(RefCell<DisasterLayer_DisasterCost>);
impl Object for Layer {}
impl FakeDisasterLayerInterface for Layer {
    fn get_disaster_cost(&self) -> std::cell::Ref<'_, DisasterLayer_DisasterCost> {
        self.0.borrow()
    }
}

fn safety_world() -> (World, Rc<FakeAdvisorSystem>, Rc<dyn AdvisorInterface>) {
    let sys = FakeAdvisorSystem::rc();
    let cost = DisasterLayer_DisasterCost {
        count: 7,
        cost: 12_345,
        police_dispatch_effectiveness: 0.25,
        fire_dispatch_effectiveness: 0.75,
        count_flag1: 0,
        cost_flag1: 0,
        count_flag2: 0,
        cost_flag2: 0,
        count_flag4: 0,
        cost_flag4: 0,
        count_flag20: 0,
        cost_flag20: 0,
        special_buildings: Vec::new(),
    };
    let layer: Rc<dyn DisasterLayerInterface> = Rc::new(Layer(RefCell::new(cost)));
    let w = World::builder()
        .classes(av_advisors::CLASSES)
        .bus()
        .advisor_system(sys.clone())
        .city(FakeCity::new().with_size(1024.0, 1024.0).with_disaster_layer(layer).rc())
        .build();
    let a = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_SAFETY).expect("cSC4AdvisorSafety by CLSID");
    (w, sys, a)
}

fn same<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

/// The object of the last event's subject (None: no subject, or a subject without object).
fn last_event(sys: &FakeAdvisorSystem) -> (i32, Option<Rc<dyn AdviceSubjectInterface>>) {
    sys.events.borrow().last().cloned().expect("an event was pushed")
}

/// Behaviour: a service strike sets its Lua global and pushes its advice event. Police and fire: begin sets `g_police_strike` / `g_fire_strike` to 1 and pushes 0x6a31a2fe / 0x0a31a314 with a new advice subject holding the message's object; end sets 0 and pushes 0x8a31a303 / 0x6a31a319 with no subject. Transit (0x69247dc4 / 0x69247dc5): `g_transit_strike` 1 / 0 and the message type itself as the event, no subject. School (0x077accd0) and health (0x077accd2) carry begin/end in data2: `g_school_strike` / `g_health_strike` = data2 != 0, events 0xea60fabf / 0xaa60faca with a subject when it begins, 0x2a60fac7 / 0x2a60facf without when it ends.
/// Handled message types: 0xa8daf511/12, 0x68f54ce1/2, 0x69247dc4/5, 0x077accd0/2. The subject is built from class IDs 0x6a26d049 / 0x6a26d050, given the message's object, and the event is pushed through the advice system.
/// Why: the strike advice ("the police are on strike!") is triggered by these events and the globals; the subject's object is what the advice window's "go to" button centres on.
#[test]
fn strikes_set_their_global_and_push_their_event() {
    let (_w, sys, a) = safety_world();
    let fact = original!("cSC4AdvisorSafety::DoMessage", "each strike message sets its global and pushes its event");
    let station = FakeOccupant::at_cell(OCCUPANT_BUILDING, 3, 4).occupant() as Rc<dyn Object>;
    // (message, data2, global, value, event, subject with the station)
    let cases: [(u32, u64, &str, f64, u32, bool); 10] = [
        (0xa8da_f511, 0, "g_police_strike", 1.0, 0x6a31_a2fe, true),
        (0xa8da_f512, 0, "g_police_strike", 0.0, 0x8a31_a303, false),
        (0x68f5_4ce1, 0, "g_fire_strike", 1.0, 0x0a31_a314, true),
        (0x68f5_4ce2, 0, "g_fire_strike", 0.0, 0x6a31_a319, false),
        (0x6924_7dc4, 0, "g_transit_strike", 1.0, 0x6924_7dc4, false),
        (0x6924_7dc5, 0, "g_transit_strike", 0.0, 0x6924_7dc5, false),
        (0x077a_ccd0, 1, "g_school_strike", 1.0, 0xea60_fabf, true),
        (0x077a_ccd0, 0, "g_school_strike", 0.0, 0x2a60_fac7, false),
        (0x077a_ccd2, 1, "g_health_strike", 1.0, 0xaa60_faca, true),
        (0x077a_ccd2, 0, "g_health_strike", 0.0, 0x2a60_facf, false),
    ];
    for (id, d2, global, value, event, with_subject) in cases {
        let n = sys.events.borrow().len();
        assert!(deliver(&a, id, Msg::new().data(2, d2).unknown(station.clone())), "{fact}");
        assert_eq!(sys.global(global), Some(value), "{fact}: {id:#x} sets {global}");
        assert_eq!(sys.events.borrow().len(), n + 1, "{fact}: {id:#x} pushes one event");
        let (ev, subject) = last_event(&sys);
        assert_eq!(ev.cast_unsigned(), event, "{fact}: {id:#x} pushes {event:#x}");
        assert_eq!(subject.is_some(), with_subject, "{fact}: {id:#x} subject");
        if let Some(s) = subject {
            let obj = s.get_object_a().expect("the subject holds the message's object");
            assert!(same(&obj, &station), "{fact}: {id:#x}: the subject's object is the message's");
        }
    }
}

/// Behaviour: a jailbreak (0x2a614891) sets `g_jailbreak` to 1 and pushes 0xca616650 with the message's object as subject; its end (0x2a614892) sets 0 and pushes 0x6a61665a. Without an object in the message nothing happens.
/// Both cases return before touching the global when the message has no object.
/// Why: the jailbreak advice points at the jail; an event without a jail would be a dead link.
#[test]
fn a_jailbreak_needs_its_jail() {
    let (_w, sys, a) = safety_world();
    let fact = original!("cSC4AdvisorSafety::DoMessage", "jailbreak events carry the jail; none without it");
    deliver(&a, 0x2a61_4891, Msg::new());
    assert!(sys.global("g_jailbreak").is_none() && sys.events.borrow().is_empty(), "{fact}: no object, nothing");
    let jail = FakeOccupant::at_cell(OCCUPANT_BUILDING, 9, 9).occupant() as Rc<dyn Object>;
    deliver(&a, 0x2a61_4891, Msg::new().unknown(jail.clone()));
    assert_eq!(sys.global("g_jailbreak"), Some(1.0), "{fact}");
    let (ev, s) = last_event(&sys);
    assert_eq!(ev.cast_unsigned(), 0xca61_6650, "{fact}");
    assert!(same(&s.unwrap().get_object_a().unwrap(), &jail), "{fact}");
    deliver(&a, 0x2a61_4892, Msg::new().unknown(jail));
    assert_eq!(sys.global("g_jailbreak"), Some(0.0), "{fact}");
    assert_eq!(last_event(&sys).0.cast_unsigned(), 0x6a61_665a, "{fact}");
}

/// Behaviour: a fire disaster begins (disaster-begun message 0xca1b1e64, with the instance and its location in data2/data3): `g_disasters_in_progress` 1, `g_disasters_fire_started` 1, `fire_ended` 0, the three cause globals cleared and the one for the fire's cause set (2 arson, 5 flammability, 4 effects), `riot_started/ended` 0. It pushes the event 0xca1b1e64 ^ 0x621cda33 with a subject at the fire's location, then, since the disaster is not marked handled, the general disaster event 0xca3c0412 without subject.
/// The cause is read from the disaster object; the subject's location is set from data2/data3.
/// Why: the fire advice ("a fire has broken out", "arson!") is chosen by these globals; the subject's location is where the advice's camera button jumps.
#[test]
fn a_fire_disaster_begins() {
    let (_w, sys, a) = safety_world();
    let fact =
        original!("cSC4AdvisorSafety::DoMessage", "a fire's DisasterBegun sets the fire globals and pushes its events");
    let combine = original!("gCombineGUIDs", "the event ID is the XOR of the two IDs");
    deliver(
        &a,
        <msg::DisasterBegun as MessageId>::ID,
        Msg::new().data(2, 16).data(3, 32).unknown(instance(DISASTER_FIRE, 2)),
    );
    for (g, v) in [
        ("g_disasters_in_progress", 1.0),
        ("g_disasters_fire_started", 1.0),
        ("g_disasters_fire_ended", 0.0),
        ("g_disasters_fire_cause_arson", 1.0),
        ("g_disasters_fire_cause_effects", 0.0),
        ("g_disasters_fire_cause_flammability", 0.0),
        ("g_disasters_riot_started", 0.0),
        ("g_disasters_riot_ended", 0.0),
    ] {
        assert_eq!(sys.global(g), Some(v), "{fact}: {g}");
    }
    let ev = sys.events.borrow().clone();
    assert_eq!(ev.len(), 2, "{fact}");
    assert_eq!(ev[0].0.cast_unsigned(), 0xca1b_1e64 ^ 0x621c_da33, "{fact}; {combine}");
    let s = ev[0].1.as_ref().expect("the fire event has a subject");
    assert!(s.has_location(), "{fact}");
    assert_eq!((s.get_location_x(), s.get_location_z()), (16.0, 32.0), "{fact}: data2/data3 are the location");
    assert_eq!(ev[1].0.cast_unsigned(), 0xca3c_0412, "{fact}: the general event follows");
    assert!(ev[1].1.is_none(), "{fact}");
}

/// Behaviour: a fire of cause 1, 3 or 4 (4 also sets `g_disasters_fire_cause_effects`) marks the disaster handled: its event is 0xcc3298dc ^ 0x621cda33 instead of the "begun" one, and no general event 0xca3c0412 follows. Until the disasters end, a disaster location update (0xea1f0dcd) pushes nothing; after `DisasterEnded` (0xaa1b2002) it pushes 0x4a31cf15.
/// Why: a fire the player started (cause 1/3, the disaster menu) or a fire from an effect gets the "you did this" advice, not the alarm; repeating location alarms would spam the ticker.
#[test]
fn a_handled_fire_silences_the_alarm_until_disasters_end() {
    let (_w, sys, a) = safety_world();
    let fact = original!("cSC4AdvisorSafety::DoMessage", "+0x14b (handled) chooses 0xcc3298dc and silences the alarms");
    deliver(&a, <msg::DisasterBegun as MessageId>::ID, Msg::new().unknown(instance(DISASTER_FIRE, 4)));
    assert_eq!(sys.global("g_disasters_fire_cause_effects"), Some(1.0), "{fact}: cause 4 is effects");
    assert_eq!(
        sys.event_ids().iter().map(|e| (*e).cast_unsigned()).collect::<Vec<_>>(),
        vec![0xcc32_98dc ^ 0x621c_da33],
        "{fact}"
    );
    deliver(&a, 0xea1f_0dcd, Msg::new().data(1, 10).data(2, 20));
    assert_eq!(sys.events.borrow().len(), 1, "{fact}: the location alarm is silent while handled");
    deliver(&a, <msg::DisasterEnded as MessageId>::ID, Msg::new());
    sys.events.borrow_mut().clear();
    deliver(&a, 0xea1f_0dcd, Msg::new().data(1, 10).data(2, 20));
    let (ev, s) = last_event(&sys);
    assert_eq!(ev.cast_unsigned(), 0x4a31_cf15, "{fact}: DisasterEnded clears +0x14b");
    let s = s.unwrap();
    assert_eq!((s.get_location_x(), s.get_location_z()), (10.0, 20.0), "{fact}: data1/data2 are the location");
}

/// Behaviour: a riot begins: `g_disasters_riot_started` 1, the riot's "begun" event 0xca1b1e64 ^ 0xca380b06 and the general 0xca3c0412; when the disasters end `g_disasters_riot_ended` 1 and `riot_started` 0.
/// A riot sets the riot flag, which the disasters-ended message reads.
/// Why: the riot advice and its "riot is over" follow-up depend on these two globals.
#[test]
fn a_riot_begins_and_ends() {
    let (_w, sys, a) = safety_world();
    let fact = original!("cSC4AdvisorSafety::DoMessage", "riot: started on DisasterBegun, ended on DisasterEnded");
    deliver(&a, <msg::DisasterBegun as MessageId>::ID, Msg::new().unknown(instance(DISASTER_RIOT, 0)));
    assert_eq!(sys.global("g_disasters_riot_started"), Some(1.0), "{fact}");
    assert_eq!(sys.global("g_disasters_fire_started"), Some(0.0), "{fact}");
    assert_eq!(
        sys.event_ids().iter().map(|e| (*e).cast_unsigned()).collect::<Vec<_>>(),
        vec![0xca1b_1e64 ^ 0xca38_0b06, 0xca3c_0412],
        "{fact}"
    );
    deliver(&a, <msg::DisasterEnded as MessageId>::ID, Msg::new());
    assert_eq!(sys.global("g_disasters_riot_ended"), Some(1.0), "{fact}");
    assert_eq!(sys.global("g_disasters_riot_started"), Some(0.0), "{fact}");
    assert_eq!(
        sys.global("g_disasters_fire_ended"),
        Some(0.0),
        "{fact}: no fire, fire_ended stays as DisasterBegun left it"
    );
}

/// Behaviour: when the disasters end (0xaa1b2002) the safety advisor reports the damage from the disaster layer's cost block: `g_disasters_in_progress` 0, `g_disasters_damage_building_count` (the count, unsigned), `g_disasters_damage_cost`, the police and fire dispatch effectiveness times 100, then (after a fire) `g_disasters_fire_ended` 1 / `fire_started` 0, and pushes 0xaa31a2f7 without subject.
/// The building count is read as unsigned and the cost as a 64-bit value.
/// Why: the "disaster report" advice quotes these numbers to the player.
#[test]
fn disasters_end_with_the_damage_report() {
    let (_w, sys, a) = safety_world();
    let fact =
        original!("cSC4AdvisorSafety::DoMessage", "DisasterEnded reads the cost block into the g_disasters_* globals");
    deliver(&a, <msg::DisasterBegun as MessageId>::ID, Msg::new().unknown(instance(DISASTER_FIRE, 5)));
    assert_eq!(sys.global("g_disasters_fire_cause_flammability"), Some(1.0), "{fact}: cause 5 is flammability");
    sys.events.borrow_mut().clear();
    deliver(&a, <msg::DisasterEnded as MessageId>::ID, Msg::new());
    for (g, v) in [
        ("g_disasters_in_progress", 0.0),
        ("g_disasters_damage_building_count", 7.0),
        ("g_disasters_damage_cost", 12_345.0),
        ("g_disasters_police_dispatch_effectiveness", 25.0),
        ("g_disasters_fire_dispatch_effectiveness", 75.0),
        ("g_disasters_fire_ended", 1.0),
        ("g_disasters_fire_started", 0.0),
    ] {
        assert_eq!(sys.global(g), Some(v), "{fact}: {g}");
    }
    assert_eq!(sys.event_ids().iter().map(|e| (*e).cast_unsigned()).collect::<Vec<_>>(), vec![0xaa31_a2f7], "{fact}");
}

/// Behaviour: the crime/fire coverage report (0xca8dcdb4) pushes 0xca3fcef4 when data1 is 1 and data2 at least 3, 0xca3fcefa when data1 is 0 and data2 at least 3, and nothing otherwise or without an object in the message.
/// data2 is compared as unsigned against 3.
/// Why: a threshold of 3 keeps one or two bad reports from triggering the advice.
#[test]
fn coverage_reports_need_three_strikes() {
    let (_w, sys, a) = safety_world();
    let fact = original!("cSC4AdvisorSafety::DoMessage", "0xca8dcdb4: data2 >= 3 picks the event by data1");
    let obj = || FakeOccupant::at_cell(OCCUPANT_BUILDING, 1, 1).occupant() as Rc<dyn Object>;
    for (d1, d2, unk, want) in [
        (1u64, 3u64, true, Some(0xca3f_cef4u32)),
        (0, 3, true, Some(0xca3f_cefa)),
        (1, 2, true, None),
        (0, 2, true, None),
        (2, 9, true, None),
        (1, 5, false, None),
    ] {
        sys.events.borrow_mut().clear();
        let mut m = Msg::new().data(1, d1).data(2, d2);
        if unk {
            m = m.unknown(obj());
        }
        deliver(&a, 0xca8d_cdb4, m);
        assert_eq!(
            sys.event_ids().first().map(|e| (*e).cast_unsigned()),
            want,
            "{fact}: data1 {d1}, data2 {d2}, object {unk}"
        );
    }
}

/// Behaviour: like the finance advisor, building changes coalesce into one self-update; the self-update re-reads the occupant variables only when a building changed (the pending bit).
/// The first change posts the self-update and sets the pending bit; the update re-reads occupant variables if the bit is set, then clears it.
/// Why: the police/fire station counts the safety advice reads come from that walk.
#[test]
fn safety_building_changes_coalesce() {
    let (w, _sys, a) = safety_world();
    let fact = original!("cSC4AdvisorSafety::DoMessage", "one self-update per burst of building changes");
    let b = || Msg::new().unknown(FakeOccupant::at_cell(OCCUPANT_BUILDING, 2, 2).occupant());
    deliver(&a, MSG_OCCUPANT_INSERTED, b());
    deliver(&a, MSG_OCCUPANT_INSERTED, b());
    let posts = w.sent().iter().filter(|s| s.id == MSG_ADVISOR_SELF_UPDATE).count();
    assert_eq!(posts, 1, "{fact}");
}

/// Behaviour: a disaster that is neither the fire nor the riot (a volcano, a UFO...) begins: it is pushed as handled at once, event 0xcc3298dc ^ id with the location subject, and the handled flag set (no general 0xca3c0412, the location alarm 0xea1f0dcd silent); a second one, with the handled flag already set, pushes the same handled event.
/// Whether a disaster is the fire or the riot is decided by comparing its manager ID; the handled flag decides the branch.
/// Why: only the fire and the riot have their own "disaster begun" advice; any other disaster gets the generic handled one, and the location alarms would repeat it.
#[test]
fn any_other_disaster_is_pushed_as_handled() {
    let (_w, sys, a) = safety_world();
    let fact = original!("cSC4AdvisorSafety::DoMessage", "not fire, not riot: 0xcc3298dc ^ id and +0x14b");
    const VOLCANO: i32 = 0x1234_5678;
    deliver(&a, <msg::DisasterBegun as MessageId>::ID, Msg::new().unknown(instance(VOLCANO, 0)).data(2, 3).data(3, 5));
    let ids: Vec<u32> = sys.event_ids().iter().map(|e| (*e).cast_unsigned()).collect();
    assert_eq!(ids, vec![0xcc32_98dc ^ VOLCANO as u32], "{fact}: no general event");
    let (_, s) = last_event(&sys);
    let s = s.expect("the location subject");
    assert_eq!((s.get_location_x(), s.get_location_z()), (3.0, 5.0), "{fact}: data2/data3 are the location");
    deliver(&a, 0xea1f_0dcd, Msg::new().data(1, 1).data(2, 1));
    assert_eq!(sys.events.borrow().len(), 1, "{fact}: +0x14b silences the location alarm");
    deliver(&a, <msg::DisasterBegun as MessageId>::ID, Msg::new().unknown(instance(VOLCANO, 0)));
    assert_eq!(
        sys.event_ids().last().map(|e| (*e).cast_unsigned()),
        Some(0xcc32_98dc ^ VOLCANO as u32),
        "{fact}: again handled"
    );
}

/// Behaviour: the zoo escape (0xaa667ce2) pushes 0x2a667fc3 and the lost power plant (0xaa552f77) its own type, each with a subject holding the message's object; the zoo escape without object pushes nothing.
/// The zoo escape checks for an object first; the power plant uses the same subject construction as the strikes.
/// Why: the zoo and power plant advice centre the camera on the subject's object.
#[test]
fn zoo_escapes_and_lost_plants_push_their_object() {
    let (_w, sys, a) = safety_world();
    let fact =
        original!("cSC4AdvisorSafety::DoMessage", "0xaa667ce2 -> 0x2a667fc3, 0xaa552f77 -> itself, with the object");
    let zoo = FakeOccupant::at_cell(OCCUPANT_BUILDING, 1, 2).occupant() as Rc<dyn Object>;
    deliver(&a, 0xaa66_7ce2, Msg::new());
    assert!(sys.events.borrow().is_empty(), "{fact}: no object, nothing");
    deliver(&a, 0xaa66_7ce2, Msg::new().unknown(zoo.clone()));
    let (ev, s) = last_event(&sys);
    assert_eq!(ev.cast_unsigned(), 0x2a66_7fc3, "{fact}");
    assert!(same(&s.unwrap().get_object_a().expect("the subject holds the zoo"), &zoo), "{fact}");
    deliver(&a, 0xaa55_2f77, Msg::new().unknown(zoo.clone()));
    let (ev, s) = last_event(&sys);
    assert_eq!(ev.cast_unsigned(), 0xaa55_2f77, "{fact}");
    assert!(same(&s.unwrap().get_object_a().expect("the subject holds the plant"), &zoo), "{fact}");
}
