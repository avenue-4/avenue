//! Behaviour tests of one piece of advice (Advice) and of its subject (AdviceSubject)
//! through the test facade only (docs/CONTRACT-TESTS.md): the real classes created by CLSID,
//! their save records in a `RamSegment`. Inventory: tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{RamSegment, original};

use crate::behaviour_support::*;

/// Interface ID the advisor's init requests the advice class with.
const IID_ADVICE_ORIGINAL: u32 = 0x8a09_f5f5;

fn world() -> World {
    World::builder()
        .classes(av_advisors::CLASSES)
        .bus()
        .advisor_system(FakeAdvisorSystem::rc())
        .city(FakeCity::new().with_size(1024.0, 1024.0).rc())
        .build()
}

fn advice(w: &World) -> Rc<dyn AdviceInterface> {
    w.create::<dyn AdviceInterface>(CLSID_ADVICE).expect("cSC4Advice by CLSID, asked for cISC4Advice")
}

fn subject(w: &World) -> Rc<dyn AdviceSubjectInterface> {
    w.create::<dyn AdviceSubjectInterface>(CLSID_ADVICE_SUBJECT).expect("cSC4AdviceSubject by CLSID")
}

fn le_u16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn le_i32(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// Advice objects are created by the class factory under the advice interface ID 0x8a09f5f5, which the advisor's init requests for every advice in the Lua tables. The interface's typed query accepts this ID.
/// Why: every advice is made this way; an interface that asks for another ID gets no advice at all.
#[test]
fn an_advice_answers_the_iid_the_advisor_asks() {
    let w = world();
    let fact = original!("cSC4Advisor::Init", "the advice's IID is 0x8a09f5f5");
    let qi = original!("cSC4Advice::InterfaceLookup", "cSC4Advice answers 0x8a09f5f5");
    assert_eq!(IID_ADVICE, IID_ADVICE_ORIGINAL, "{fact}");
    assert!(w.create::<dyn AdviceInterface>(CLSID_ADVICE).is_some(), "{qi}");
}

/// A new advice starts with flags 16 (text to refresh), advisor 0, priority 50, frequency 30 days, timeout 30 days, mood 3, GUID 0, and a session ID one above the previous advice's. The placeholder "<UNDEFINED> title" only names a text key (it has no "text@" in it, so instance 0), so the title reads empty until the key's text is looked up. The title is stored as a key, never as the text itself.
/// Why: advice tables that omit a field get these values (Init overwrites only what Lua gives); the session ID is how the advice window finds an advice again.
#[test]
fn a_new_advice_has_the_constructor_defaults() {
    let w = world();
    let fact = original!("cSC4Advice::cSC4Advice", "the constructor's defaults");
    let a = advice(&w);
    assert!(a.check_flags(16) && !a.check_flags(2), "{fact}: flags 16");
    assert_eq!(a.get_advisor_id(), 0, "{fact}");
    assert_eq!(a.get_priority(), 50, "{fact}");
    assert_eq!(a.get_frequency_in_days(), 30, "{fact}");
    assert_eq!(a.get_time_out_in_days(), 30, "{fact}");
    assert_eq!(a.get_mood(), 3, "{fact}");
    assert_eq!(a.get_guid(), 0, "{fact}");
    let key = original!("cADVString::init", "the placeholder is a key, not a text");
    assert_eq!(a.get_text_title().as_str(), "", "{key}");
    let b = advice(&w);
    assert_eq!(b.get_session_id(), a.get_session_id() + 1, "{fact}: session IDs count up");
}

/// CheckFlags(mask) is true only when every bit of the mask is set; `IsCurrent` is CheckFlags(2). SetFlags(mask, true/false) sets or clears the bits. Clearing the "current" bit 2 marks the text for refresh (16), and a mask with bit 9 (0x200) also marks it.
/// Why: the advisor's day loop skips advices by these bits (2 current, 64 disabled, 8 sticky...); the refresh bit makes the next display re-run the text tokens.
#[test]
fn advice_flags_set_clear_and_mark_the_text() {
    let w = world();
    let check = original!("cSC4Advice::CheckFlags", "all bits of the mask");
    let set = original!("cSC4Advice::SetFlags", "set/clear; clearing 2 or a 0x200 mask sets 16");
    let a = advice(&w);
    a.set_flags(16, false);
    assert!(!a.check_flags(16), "{set}");
    a.set_flags(4 | 8, true);
    assert!(a.check_flags(4) && a.check_flags(8) && a.check_flags(12), "{check}");
    assert!(!a.check_flags(4 | 32), "{check}: one missing bit fails the mask");
    a.set_flags(4, false);
    assert!(!a.check_flags(4) && a.check_flags(8), "{set}");
    assert!(!a.check_flags(16), "{set}: clearing 4 leaves 16");
    a.set_flags(2, false);
    assert!(a.check_flags(16), "{set}: clearing the current bit marks the text");
    a.set_flags(16, false);
    a.set_flags(0x200, true);
    assert!(a.check_flags(16 | 0x200), "{set}: bit 9 marks the text");
}

/// `SetEventSubject` marks the text for refresh (flag 16) before it swaps in the new subject, and `GetEventSubject` returns the stored subject.
/// Why: the advice text names the subject (a building, a disaster); a new subject must re-run the tokens.
#[test]
fn an_event_subject_marks_the_text() {
    let w = world();
    let fact = original!("cSC4Advice::SetEventSubject", "SetFlags(16, 1) and the subject stored");
    let a = advice(&w);
    a.set_flags(16, false);
    let s = subject(&w);
    a.set_event_subject(Some(&s));
    assert!(a.check_flags(16), "{fact}");
    let got = a.get_event_subject().expect("the subject");
    assert_eq!(Rc::as_ptr(&got).cast::<()>(), Rc::as_ptr(&s).cast::<()>(), "{fact}");
}

/// An advice saves version 4, then nine sint32 values (an unnamed field, GUID, flags, advisor ID, priority, frequency, timeout, mood, and the count of effect triggers), then the triggers and the event subject. Reading it back restores those fields (not the session ID, which stays the reader's own) and marks the text for refresh.
/// Why: a saved city keeps its pending advices across load; a misordered field would load the priority as the frequency.
#[test]
fn an_advice_saves_and_loads_its_fields() {
    let w = world();
    let write = original!("cSC4Advice::Write", "version 4 then nine sint32 in this order");
    let read = original!("cSC4Advice::Read", "the same order; SetFlags(16, 1)");
    let a = advice(&w);
    a.set_advisor_id(7);
    a.set_flags(16, false);
    a.set_flags(4, true);
    let seg = RamSegment::new();
    let ser = w.role::<dyn Serializable, _>(&a).expect("cIGZSerializable");
    assert!(seg.write(&*ser, 1, 2, 3), "{write}");
    let b = seg.record(1, 2, 3).unwrap();
    assert_eq!(le_u16(&b, 0), 4, "{write}: version");
    let fields: Vec<i32> = (0..9).map(|i| le_i32(&b, 2 + 4 * i)).collect();
    assert_eq!(
        fields,
        vec![0, 0, 4, 7, 50, 30, 30, 3, 0],
        "{write}: +0xd8, GUID, flags, advisor, priority, frequency, timeout, mood, count"
    );
    assert_eq!(b.len(), 2 + 36 + 4, "{write}: then the (null) subject");

    let c = advice(&w);
    let session = c.get_session_id();
    c.set_flags(16, false);
    let cser = w.role::<dyn Serializable, _>(&c).unwrap();
    assert!(seg.read(&*cser, 1, 2, 3), "{read}");
    assert_eq!(c.get_advisor_id(), 7, "{read}");
    assert!(c.check_flags(4 | 16), "{read}: flags restored, then 16 set");
    assert_eq!(c.get_session_id(), session, "{read}: the session ID is not saved");
}

/// An advice subject's location is clamped into the city's cell counts: below 0 becomes 0, above `CellCountX` / `CellCountZ` becomes the count. `HasLocation` is true after `SetLocation`, and the getters answer 0 without one.
/// Why: the advice's camera button jumps to the subject; the clamp keeps it on the map (in cells: a meter location from a sender is clamped to the cell count).
#[test]
fn a_subject_location_is_clamped_to_the_city_cells() {
    let w = world();
    let fact = original!("cSC4AdviceSubject::validate_location", "clamped to [0, CellCount]");
    let get = original!("cSC4AdviceSubject::GetLocationX", "0 without a location");
    let s = subject(&w);
    assert!(!s.has_location(), "{get}");
    assert_eq!((s.get_location_x(), s.get_location_z()), (0.0, 0.0), "{get}");
    s.set_location(-5.0, 100.0);
    assert!(s.has_location(), "{fact}");
    assert_eq!((s.get_location_x(), s.get_location_z()), (0.0, 64.0), "{fact}: a 1024 m city has 64 cells");
    s.set_location(12.5, 63.5);
    assert_eq!((s.get_location_x(), s.get_location_z()), (12.5, 63.5), "{fact}");
}

/// Clone copies the location (when there is one), the object, data1 and data2 into a new subject.
/// Why: the advisor clones the subject of each event it turns into an advice.
#[test]
fn a_subject_clones_its_fields() {
    let w = world();
    let fact = original!("cSC4AdviceSubject::Clone", "location, object, data1, data2 copied");
    let s = subject(&w);
    s.set_location(3.0, 4.0);
    s.set_data1(11);
    s.set_data2(22);
    let obj = FakeOccupant::at_cell(OCCUPANT_BUILDING, 1, 1).occupant() as Rc<dyn Object>;
    s.set_object(Some(&obj));
    let c = AdviceSubjectInterface::clone(&*s).expect("the clone");
    assert!(c.has_location(), "{fact}");
    assert_eq!((c.get_location_x(), c.get_location_z(), c.get_data1(), c.get_data2()), (3.0, 4.0, 11, 22), "{fact}");
    assert_eq!(Rc::as_ptr(&c.get_object_a().unwrap()).cast::<()>(), Rc::as_ptr(&obj).cast::<()>(), "{fact}");
    let bare = subject(&w);
    let out = AdviceSubjectInterface::clone(&*bare);
    assert!(!out.unwrap().has_location(), "{fact}: no location, none set");
}

/// A subject saves version 4, has-location as sint8, x and z only when it has one, data1 and data2, then the object. Read refuses another version.
/// Why: the subject is saved inside every pending advice and every queued event.
#[test]
fn a_subject_saves_its_location_only_when_set() {
    let w = world();
    let write = original!("cSC4AdviceSubject::Write", "version 4, has-location, x z when set, data1, data2, object");
    let read = original!("cSC4AdviceSubject::Read", "another version is refused");
    let seg = RamSegment::new();
    let s = subject(&w);
    s.set_data1(5);
    s.set_data2(6);
    let ser = |x: &Rc<dyn AdviceSubjectInterface>| w.role::<dyn Serializable, _>(x).unwrap();
    seg.write(&*ser(&s), 1, 1, 1);
    let b = seg.record(1, 1, 1).unwrap();
    assert_eq!((le_u16(&b, 0), b[2], le_i32(&b, 3), le_i32(&b, 7)), (4, 0, 5, 6), "{write}: no location, no floats");
    s.set_location(2.0, 8.0);
    seg.write(&*ser(&s), 1, 1, 2);
    let b = seg.record(1, 1, 2).unwrap();
    let f = |at: usize| f32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    assert_eq!((b[2], f(3), f(7), le_i32(&b, 11), le_i32(&b, 15)), (1, 2.0, 8.0, 5, 6), "{write}");

    let t = subject(&w);
    assert!(seg.read(&*ser(&t), 1, 1, 2), "{read}");
    assert_eq!((t.get_location_x(), t.get_location_z(), t.get_data1(), t.get_data2()), (2.0, 8.0, 5, 6), "{read}");
    let mut bad = b.clone();
    bad[0] = 3;
    seg.set_record(1, 1, 3, bad);
    assert!(!seg.read(&*ser(&subject(&w)), 1, 1, 3), "{read}");
}
