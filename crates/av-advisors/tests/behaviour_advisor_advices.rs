//! Behaviour tests of an advisor holding advices, driven through the test facade only (docs/CONTRACT-TESTS.md). The advices of a running city come from the advisor's init (the Lua tables) or from Read; these tests load them through the real Read from a save record in a `RamSegment`, the real advisor base and advice types made by CLSID, and the real bus. Inventory: tests/BEHAVIOURS.md.

use av_api::msg::{self, MessageId};
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{RamSegment, original};

use crate::behaviour_support::*;
use framework::cast::*;

// The message IDs these tests read: the advisor's message handler matches the first three; the others are the ones it sends.

fn world() -> World {
    World::builder().classes(av_advisors::CLASSES).bus().advisor_system(FakeAdvisorSystem::rc()).build()
}

/// One advice as the save writes it: version 4, then the command ID, the GUID, the flags, the advisor, priority, frequency, timeout, mood, the trigger count (0) and the (null) subject.
#[derive(Clone, Copy)]
struct AdviceRecord {
    command: i32,
    guid: i32,
    flags: i32,
}
impl Object for AdviceRecord {}
impl Serializable for AdviceRecord {
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(4);
        for v in [self.command, self.guid, self.flags, 0, 50, 30, 30, 3, 0] {
            s.set_sint32(v);
        }
        s.set_uint32(0);
        true
    }
    fn read(&self, _s: &dyn IStream) -> bool {
        unreachable!("only written")
    }
    framework::gzclsid! {
        return CLSID_ADVICE
    }
}

/// An advisor's record as the save writes it: version 3, a field, the two names, month, day, ID, cursor, then for each advice a group of fields (the advice, a few numeric fields, active, event) and an empty event queue.
struct AdvisorRecord {
    id: i32,
    advices: Vec<(AdviceRecord, bool)>,
}
impl Object for AdvisorRecord {}
impl Serializable for AdvisorRecord {
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        s.set_sint32(0);
        s.set_gz_str(&EngineString::from_str("Advisor"));
        s.set_gz_str(&EngineString::from_str(""));
        for v in [5, 100, self.id, 0] {
            s.set_sint32(v);
        }
        s.set_sint32(self.advices.len().trunc::<i32>());
        let db = s.as_db_segment_o_stream().expect("a segment stream");
        // all alive while written: the segment names an object by its address
        let objs: Vec<Rc<dyn Serializable>> =
            self.advices.iter().map(|(a, _)| Rc::new(*a) as Rc<dyn Serializable>).collect();
        for ((_, active), obj) in self.advices.iter().zip(&objs) {
            db.write_gz_serializable(Some(obj));
            for v in [0, 0, 0] {
                s.set_sint32(v);
            }
            s.set_sint8(i8::from(*active));
            s.set_sint32(0);
        }
        s.set_sint32(0);
        true
    }
    fn read(&self, _s: &dyn IStream) -> bool {
        unreachable!("only written")
    }
    framework::gzclsid! {
        return CLSID_ADVISOR_BASE
    }
}

fn new_advice() -> Rc<dyn Serializable> {
    av_testkit::gzcom_create::<dyn Serializable>(CLSID_ADVICE).expect("cSC4Advice by CLSID")
}

/// An AdvisorBase made by CLSID and loaded with `advices` (record, active) through its Read.
fn loaded(w: &World, id: i32, advices: Vec<(AdviceRecord, bool)>) -> Rc<dyn AdvisorInterface> {
    let seg = RamSegment::new();
    seg.register_class(CLSID_ADVICE, new_advice);
    assert!(seg.write(&AdvisorRecord { id, advices }, 1, 1, 1));
    let a = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_BASE).expect("cSC4AdvisorBase by CLSID");
    let ser = w.role::<dyn Serializable, _>(&a).unwrap();
    assert!(seg.read(&*ser, 1, 1, 1), "cSC4Advisor::Read of the record");
    a
}

fn rec(command: i32, guid: i32, flags: i32) -> AdviceRecord {
    AdviceRecord { command, guid, flags }
}

fn advice_of(s: &Sent) -> i32 {
    s.unknown::<dyn AdviceInterface>().expect("the message carries the advice").get_guid()
}

fn kinds(w: &World) -> Vec<(u32, bool)> {
    w.sent().iter().map(|m| (m.id, m.posted)).collect()
}

/// Behaviour: Read restores the advices; one saved active is current again (`GetCurrentAdvices`) and the advisor's `GetAdviceByGUID` finds every one. Each advice is read back as a serialized object and appended to the advice list; an advice saved with `active != 0` is also placed in the current map.
/// Why: the advisor window shows the current advices of a loaded city at once.
#[test]
fn read_restores_the_advices_and_the_current_ones() {
    let w = world();
    let read = original!("cSC4Advisor::Read", "advices pushed back; the active ones into +0xc0");
    let a = loaded(&w, 9, vec![(rec(0, 11, 2), true), (rec(0, 12, 0), false)]);
    let cur: Vec<i32> = a.get_current_advices().keys().map(|k| k.0.get_guid()).collect();
    assert_eq!(cur, vec![11], "{read}");
    assert!(a.get_advice_by_guid(12).is_some() && a.get_advice_by_guid(13).is_none(), "{read}");
}

/// Behaviour: the refresh message sends `AdvisorAdvicesChanged` with the advisor, then, for every current advice, clears and sets its active flag and sends `AdviceActivated` with the advice. The suppress message first sets or clears flag 512 on every advice (data1), then does the same refresh.
/// Why: the advisor window and the news ticker rebuild their lists from these messages.
#[test]
fn refresh_renotifies_the_current_advices() {
    let w = world();
    let fact = original!("cSC4Advisor::DoMessage", "0x8a917759: 0x8a09fa67, then 0x8a09fa64 per current advice");
    let sup = original!("cSC4Advisor::DoMessage", "0xea917750: SetFlags(0x200, data1 != 0) on every advice");
    let a = loaded(&w, 9, vec![(rec(0, 11, 2), true), (rec(0, 12, 0), false)]);
    w.clear_sent();
    deliver(&a, <msg::AdvisorRefresh as MessageId>::ID, Msg::new());
    let s = w.sent();
    assert_eq!(
        kinds(&w),
        vec![(<msg::AdvisorAdvicesChanged as MessageId>::ID, false), (<msg::AdviceActivated as MessageId>::ID, false)],
        "{fact}"
    );
    assert_eq!(s[0].unknown::<dyn AdvisorInterface>().map(|x| x.get_id()), Some(9), "{fact}: the advisor");
    assert_eq!(advice_of(&s[1]), 11, "{fact}: the current advice");
    w.clear_sent();
    deliver(&a, <msg::AdvisorGuids as MessageId>::ID, Msg::new().data(1, 1));
    assert!(
        a.get_advice_by_guid(11).unwrap().check_flags(0x200) && a.get_advice_by_guid(12).unwrap().check_flags(0x200),
        "{sup}"
    );
    assert_eq!(w.sent().len(), 2, "{sup}: then the refresh");
    deliver(&a, <msg::AdvisorGuids as MessageId>::ID, Msg::new().data(1, 0));
    assert!(!a.get_advice_by_guid(12).unwrap().check_flags(0x200), "{sup}: data1 0 clears it");
}

/// Behaviour: the trigger message with an advice's GUID force-fires that advice when it is neither active nor disabled: flags 0x400 | 0x200 and active, current, and `AdviceActivated` posted with it (an advice with a command ID, read from its Lua table at init, would post `AdvisorCommand` next; not reachable here). A disabled advice (0x80) is not fired. With the advisor's own ID it fires every inactive, enabled advice (flag 0x400 only) and posts the suppress message with data1 1.
/// Why: the debug console's advice trigger fires advices this way.
#[test]
fn the_trigger_message_force_fires_an_advice() {
    let w = world();
    let fact =
        original!("cSC4Advisor::DoMessage", "0x4a91dd6e: force by GUID (0x600) or all of the advisor's ID (0x400)");
    let act = original!("cSC4Advisor::on_advice_activation", "SetFlags(2, 1), SetFlags(8, 0), post 0x8a09fa64");
    let a = loaded(&w, 9, vec![(rec(0, 11, 8), false), (rec(0, 12, 0x80), false), (rec(0, 13, 0), false)]);
    w.clear_sent();
    deliver(&a, <msg::AdvisorTrigger as MessageId>::ID, Msg::new().data(1, 11));
    assert_eq!(kinds(&w), vec![(<msg::AdviceActivated as MessageId>::ID, true)], "{act}");
    assert_eq!(advice_of(&w.sent()[0]), 11, "{act}");
    assert!(!a.get_advice_by_guid(11).unwrap().check_flags(8), "{act}: flag 8 cleared");
    assert!(a.get_advice_by_guid(11).unwrap().check_flags(0x602), "{fact}: 0x400 | 0x200 and active");
    assert_eq!(a.get_current_advices().len(), 1, "{fact}");
    w.clear_sent();
    deliver(&a, <msg::AdvisorTrigger as MessageId>::ID, Msg::new().data(1, 12));
    assert!(w.sent().is_empty(), "{fact}: a disabled advice (0x80) is not fired");
    deliver(&a, <msg::AdvisorTrigger as MessageId>::ID, Msg::new().data(1, 9));
    assert_eq!(
        kinds(&w),
        vec![(<msg::AdviceActivated as MessageId>::ID, true), (<msg::AdvisorGuids as MessageId>::ID, true)],
        "{fact}: the advisor's ID fires the inactive, enabled one, then posts 0xea917750"
    );
    assert_eq!(advice_of(&w.sent()[0]), 13, "{fact}");
    assert_eq!(w.sent()[1].data(1), 1, "{fact}");
    let all = a.get_advice_by_guid(13).unwrap();
    assert!(all.check_flags(0x402) && !all.check_flags(0x200), "{fact}: flag 0x400 only");
}

/// Behaviour: `RetireAdvice` of an active advice takes it out of the current ones, clears flags 0x40a, and sends `AdviceDeactivated` with it; an inactive or null advice is false.
/// Why: the advisor window's dismiss button retires the advice; the popups close on the message.
#[test]
fn retiring_an_active_advice_deactivates_it() {
    let w = world();
    let fact = original!("cSC4Advisor::RetireAdvice", "active only; out of +0xc0, on_advice_deactivation");
    let deact = original!("cSC4Advisor::on_advice_deactivation", "SetFlags(0x40a, 0), send 0x8a09fa65");
    let a = loaded(&w, 9, vec![(rec(0, 11, 0x402), true), (rec(0, 12, 0), false)]);
    let adv = a.get_advice_by_guid(11).unwrap();
    assert!(!a.retire_advice(None), "{fact}");
    assert!(!a.retire_advice(a.get_advice_by_guid(12).as_ref()), "{fact}: an inactive advice");
    w.clear_sent();
    assert!(a.retire_advice(Some(&adv)), "{fact}");
    assert!(a.get_current_advices().is_empty(), "{fact}");
    assert!(!adv.check_flags(0x2) && !adv.check_flags(0x400), "{deact}");
    assert_eq!(kinds(&w), vec![(<msg::AdviceDeactivated as MessageId>::ID, false)], "{deact}");
    assert_eq!(advice_of(&w.sent()[0]), 11, "{deact}");
}

/// The interfaces an advisor-crate class could answer, each asked by type; the IIDs answered,
/// in this order.
fn answered<T: Object + ?Sized>(obj: &Rc<T>) -> Vec<u32> {
    let mut v = Vec::new();
    macro_rules! ask {
        ($($i:path),* $(,)?) => {$(
            if obj.role::<dyn $i>().is_some() {
                v.push(<dyn $i as framework::object::InterfaceId>::IID);
            }
        )*};
    }
    ask!(
        MessageTarget2Interface,
        Serializable,
        AdvisorInterface,
        AdvisorSystemInterface,
        TutorialSystemInterface,
        AdviceInterface,
        CitySituationAdviceInterface,
        AdviceSubjectInterface,
        Object
    );
    v
}

const TARGET2: u32 = 0x4522_94aa;
const SERIALIZABLE: u32 = 0xe4fd_a3d4;
const ADVISOR: u32 = 0xca09_f544;
const ADVICE: u32 = 0x8a09_f5f5;
const SUBJECT: u32 = 0x6a26_d050;
const ADVISOR_SYSTEM: u32 = 0x4a0d_d617;
const TUTORIAL_SYSTEM: u32 = 0xaa38_36f6;
/// CLSID of the tutorial system.
const CLSID_TUTORIAL_SYSTEM: u32 = 0xaa38_36fb;
/// CLSID of the neighbour-deal advice.
const CLSID_ADVICE_NEIGHBOR_DEAL: u32 = 0x6a38_48db;
const UNKNOWN: u32 = 0x0000_0001;

/// Behaviour: every advisor class answers MessageTarget2Interface, Serializable, AdvisorInterface and Object (no derived advisor has its own, but city planning's extra IID is its CLSID); an advice answers Serializable, AdviceInterface and Object, a subject Serializable, AdviceSubjectInterface and Object; the advisor system Serializable, MessageTarget2Interface, AdvisorSystemInterface and Object; the tutorial system the same with TutorialSystemInterface.
/// Why: the advisor system files advisors through AdvisorInterface, the bus reaches them as MessageTarget2Interface, the save asks for Serializable.
#[test]
fn the_advisor_classes_answer_the_original_faces() {
    let w = world();
    let qi = original!("cSC4Advisor::InterfaceLookup", "0x452294aa, 0xe4fda3d4, 0xca09f544, then IID 1");
    let aqi = original!("cSC4Advice::InterfaceLookup", "0xe4fda3d4, 0x8a09f5f5, then IID 1");
    let sqi = original!("cSC4AdviceSubject::InterfaceLookup", "0xe4fda3d4, 0x6a26d050, then IID 1");
    let ndqi = original!("cSC4AdviceNeghborDeal::InterfaceLookup", "0xea3848ba, then cSC4Advice's");
    let tqi =
        original!("cSC4TutorialSystem::InterfaceLookup", "0xaa3836f6, 0xe4fda3d4, 0xe98b2f57, 0x452294aa, then IID 1");
    let sysqi =
        original!("cSC4AdvisorSystem::InterfaceLookup", "0xe4fda3d4, 0xe98b2f57, 0x452294aa, 0x4a0dd617, then IID 1");
    for clsid in [
        CLSID_ADVISOR_BASE,
        CLSID_ADVISOR_FINANCE,
        CLSID_ADVISOR_SAFETY,
        CLSID_ADVISOR_TRAFFIC,
        CLSID_ADVISOR_UTILITY,
        CLSID_ADVISOR_CITY_PLANNING,
        CLSID_ADVISOR_HQ,
        CLSID_ADVISOR_CITY_SITUATIONS,
    ] {
        let a = w.create::<dyn Object>(clsid).unwrap_or_else(|| panic!("CLSID {clsid:#x}"));
        assert_eq!(answered(&a), vec![TARGET2, SERIALIZABLE, ADVISOR, UNKNOWN], "{qi}: CLSID {clsid:#x}");
    }
    for clsid in [CLSID_ADVICE, CLSID_REWARD_ADVICE] {
        let a = w.create::<dyn Object>(clsid).unwrap();
        assert_eq!(answered(&a), vec![SERIALIZABLE, ADVICE, UNKNOWN], "{aqi}: CLSID {clsid:#x}");
    }
    let s = w.create::<dyn Object>(CLSID_ADVICE_SUBJECT).unwrap();
    assert_eq!(answered(&s), vec![SERIALIZABLE, SUBJECT, UNKNOWN], "{sqi}");
    let nd = w.create::<dyn Object>(CLSID_ADVICE_NEIGHBOR_DEAL).unwrap();
    assert_eq!(answered(&nd), vec![SERIALIZABLE, ADVICE, UNKNOWN], "{ndqi}: then cSC4Advice's");
    let sys = w.create::<dyn Object>(CLSID_ADVISOR_SYSTEM).unwrap();
    assert_eq!(answered(&sys), vec![TARGET2, SERIALIZABLE, ADVISOR_SYSTEM, UNKNOWN], "{sysqi}");
    let tut = w.create::<dyn Object>(CLSID_TUTORIAL_SYSTEM).unwrap();
    assert_eq!(answered(&tut), vec![TARGET2, SERIALIZABLE, TUTORIAL_SYSTEM, UNKNOWN], "{tqi}");
}
