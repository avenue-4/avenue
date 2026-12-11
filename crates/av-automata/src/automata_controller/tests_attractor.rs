//! Entering a state adds the automaton to the attractor's list and bumps the count only when the template's capacity is non-zero; an automaton is listed at most once. Exiting removes the first matching entry. State 0 keeps the base-class calls, which apply only to state 4, out of the city.
use super::*;

/// An automaton that is only ever compared by identity.
struct Auto;
impl Object for Auto {}
impl FakeAutomatonInterface for Auto {}

#[test]
fn enter_exit_track_the_automaton() {
    let at = AutomataAttractor::new();
    assert_eq!(at.base.rd(|s| s.flags), 2, "ctor: +0x68 = 0x2_0000_0000 (SC4AutomataController.cpp:4235)");
    let mut t = ControllerTemplate::new_attractor();
    t.capacity = 0;
    let rc: Rc<tControllerTemplate> = Rc::new(t);
    *at.base.template.borrow_mut() = Some(rc);
    let a: Rc<dyn AutomatonInterface> = Rc::new(Auto);
    let b: Rc<dyn AutomatonInterface> = Rc::new(Auto);
    assert!(!at.handle_enter_state(Some(&a), 0));
    assert_eq!((at.base.automata.borrow().len(), at.base.rd(|s| s.count)), (0, 0));
    let mut t = ControllerTemplate::new_attractor();
    t.capacity = 3;
    *at.base.template.borrow_mut() = Some(Rc::new(t) as Rc<tControllerTemplate>);
    at.handle_enter_state(Some(&a), 0);
    at.handle_enter_state(Some(&a), 0);
    at.handle_enter_state(Some(&b), 0);
    assert_eq!((at.base.automata.borrow().len(), at.base.rd(|s| s.count)), (2, 2));
    assert!(!at.handle_exit_state(Some(&a), 0));
    assert_eq!((at.base.automata.borrow().len(), at.base.rd(|s| s.count)), (1, 1));
    at.handle_exit_state(Some(&a), 0);
    assert_eq!((at.base.automata.borrow().len(), at.base.rd(|s| s.count)), (1, 1));
    at.handle_exit_state(Some(&b), 0);
    assert_eq!((at.base.automata.borrow().len(), at.base.rd(|s| s.count)), (0, 0));
}
