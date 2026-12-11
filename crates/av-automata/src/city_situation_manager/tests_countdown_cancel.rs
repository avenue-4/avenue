//! Cancelling a mission while its countdown pauses the city resumes the managers and clears the countdown.
use super::*;
use av_testkit::api::FakeAutomataManagerInterface;
use std::cell::Cell;

#[derive(Default)]
struct Mgr {
    resumes: Cell<u32>,
}
impl Object for Mgr {}
impl FakeAutomataManagerInterface for Mgr {
    fn resume(&self) {
        self.resumes.set(self.resumes.get() + 1);
    }
}

fn with_manager() -> (Rc<CitySituationManager>, Rc<Mgr>) {
    let t = CitySituationManager::new();
    let m = Rc::new(Mgr::default());
    t.automata_managers.borrow_mut().push(Some(m.clone() as Rc<dyn AutomataManagerInterface>));
    (t, m)
}

#[test]
fn ending_during_the_countdown_resumes_the_managers_once() {
    let (t, m) = with_manager();
    t.put_countdown_ms(2500.0);
    t.end_situation();
    assert_eq!(m.resumes.get(), 1);
    assert_eq!(t.rd(|s| s.countdown_ms), 0.0);
}

/// A countdown that has not started yet paused nothing, so nothing is resumed.
#[test]
fn ending_before_the_countdown_starts_only_forgets_it() {
    let (t, m) = with_manager();
    t.put_countdown_pending(1);
    t.end_situation();
    assert_eq!(m.resumes.get(), 0);
    assert_eq!(t.rd(|s| s.countdown_pending), 0);
}
