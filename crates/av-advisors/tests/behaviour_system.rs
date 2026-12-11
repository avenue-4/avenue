//! Behaviour tests of the advisor system (AdvisorSystem) through the test facade only
//! (docs/CONTRACT-TESTS.md): the real class created by CLSID, the real bus, fakes by interface
//! for the advisors and the city. Init (Lua scripts, the advisor window) is not run: these are
//! the system's table and stack behaviours. Inventory: tests/BEHAVIOURS.md.

use av_api::msg::{self, MessageId};
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;

use crate::behaviour_support::*;

struct Advisor {
    id: i32,
}
impl Object for Advisor {
    // The notice's sNotify asks the advisor for Object (IID 1); a reader of the notice asks
    // for AdvisorInterface, which every advisor answers.
    framework::interfaces! { Advisor { dyn AdvisorInterface, dyn Object } }
}
impl FakeAdvisorInterface for Advisor {
    fn get_id(&self) -> i32 {
        self.id
    }
}
fn advisor(id: i32) -> Rc<dyn AdvisorInterface> {
    Rc::new(Advisor { id })
}

fn world() -> World {
    World::builder().classes(av_advisors::CLASSES).bus().city(FakeCity::new().rc()).build()
}

fn system(w: &World) -> Rc<dyn AdvisorSystemInterface> {
    w.create::<dyn AdvisorSystemInterface>(CLSID_ADVISOR_SYSTEM).expect("cSC4AdvisorSystem by CLSID")
}

fn same<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

/// Behaviour: `AddAdvisor` files the advisor under its `GetID` and posts `0x8a09fa6a` with the advisor as the message's object; `GetAdvisor` answers it by ID and null for another ID; a second advisor with the same ID replaces the first; AddAdvisor(null) does nothing and answers true.
/// Why: the advisor window lists the advisors from the map and refreshes on the notice.
#[test]
fn advisors_are_filed_by_id_and_announced() {
    let w = world();
    let sys = system(&w);
    let add = original!("cSC4AdvisorSystem::AddAdvisor", "filed by GetID, 0x8a09fa6a posted");
    let get = original!("cSC4AdvisorSystem::GetAdvisor", "by ID, null when absent");
    assert!(sys.add_advisor(None), "{add}: null is accepted");
    assert!(w.sent().iter().all(|s| s.id != MSG_ADVISOR_ADDED), "{add}: no notice for null");
    let a = advisor(3);
    assert!(sys.add_advisor(Some(&a)), "{add}");
    let got = sys.get_advisor(3).expect("advisor 3");
    assert!(same(&got, &a), "{get}");
    assert!(sys.get_advisor(4).is_none() && sys.get_advisor(2).is_none(), "{get}");
    let notices: Vec<_> = w.sent().into_iter().filter(|s| s.id == MSG_ADVISOR_ADDED).collect();
    assert_eq!(notices.len(), 1, "{add}");
    assert!(notices[0].posted, "{add}: a post");
    let obj = notices[0].unknown::<dyn AdvisorInterface>().expect("the advisor travels in the notice");
    assert!(same(&obj, &a), "{add}");
    let b = advisor(3);
    sys.add_advisor(Some(&b));
    assert!(same(&sys.get_advisor(3).unwrap(), &b), "{add}: same ID replaces");
    assert_eq!(sys.get_advisors().len(), 1, "{add}");
}

/// Behaviour: `RemoveAdvisor` of an unknown ID answers false; of a filed one it sends (not posts) `0x8a09fa69` with the advisor, and the advisor is gone.
/// Why: the advisor window drops the advisor's face on the notice, synchronously, before the object can die.
#[test]
fn removing_an_advisor_is_announced_first() {
    let w = world();
    let sys = system(&w);
    let fact = original!("cSC4AdvisorSystem::RemoveAdvisor", "false when absent; 0x8a09fa69 sent, then erased");
    assert!(!sys.remove_advisor(9), "{fact}");
    let a = advisor(9);
    sys.add_advisor(Some(&a));
    w.clear_sent();
    assert!(sys.remove_advisor(9), "{fact}");
    let notices: Vec<_> = w.sent().into_iter().filter(|s| s.id == <msg::AdvisorRemoved as MessageId>::ID).collect();
    assert_eq!(notices.len(), 1, "{fact}");
    assert!(!notices[0].posted, "{fact}: a send");
    assert!(sys.get_advisor(9).is_none(), "{fact}");
}

/// Behaviour: the context advice is a stack: Push adds on top, `GetContextAdvice` answers the top (null when empty), Pop removes the top and answers it (null when empty).
/// Why: the advice window pushes the advice it shows so the text tokens ("#subject#") resolve against it; nested windows pop back to the outer one.
#[test]
fn the_context_advice_is_a_stack() {
    let w = world();
    let sys = system(&w);
    let fact = original!("cSC4AdvisorSystem::PopContextAdvice", "LIFO; null when empty");
    assert!(sys.get_context_advice().is_none() && sys.pop_context_advice().is_none(), "{fact}");
    let a = w.create::<dyn AdviceInterface>(CLSID_ADVICE).expect("an advice");
    let b = w.create::<dyn AdviceInterface>(CLSID_ADVICE).expect("an advice");
    sys.push_context_advice(Some(&a));
    sys.push_context_advice(Some(&b));
    assert!(same(&sys.get_context_advice().unwrap(), &b), "{fact}");
    assert!(same(&sys.pop_context_advice().unwrap(), &b), "{fact}");
    assert!(same(&sys.get_context_advice().unwrap(), &a), "{fact}");
    assert!(same(&sys.pop_context_advice().unwrap(), &a), "{fact}");
    assert!(sys.pop_context_advice().is_none(), "{fact}");
}
