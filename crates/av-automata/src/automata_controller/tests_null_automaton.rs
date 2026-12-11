//! Removing a null automaton is a no-op. The queue-removal lookup matches nothing for null and returns early. `HandleRemoveAutomaton` then scans its list the same way, where a null entry would match. Expecting a non-null automaton here panicked during play (Rush Hour tutorial, zoom), so null must be tolerated.
use super::*;
use av_iface::prelude::ctx;

/// A city that only knows its automata controller manager.
struct City(Rc<dyn AutomataControllerManagerInterface>);
impl Object for City {}
impl FakeCityInterface for City {
    fn get_automata_controller_manager(&self) -> Option<Rc<dyn AutomataControllerManagerInterface>> {
        Some(self.0.clone())
    }
}

/// An automaton that is only ever compared by identity.
struct Auto;
impl Object for Auto {}
impl FakeAutomatonInterface for Auto {
    fn set_leader(&self, _leader: Option<&Rc<dyn AutomatonInterface>>) {}
}

/// An occupant that is only ever compared by identity.
struct Occ;
impl Object for Occ {}
impl FakeOccupantInterface for Occ {}

#[test]
fn a_null_automaton_matches_nothing() {
    let a_rc: Rc<dyn AutomatonInterface> = Rc::new(Auto);
    let mgr = AutomataControllerManager::new();
    let city = Rc::new(City(mgr.clone() as Rc<dyn AutomataControllerManagerInterface>));
    ctx().set_city(Some(city as Rc<dyn CityInterface>));
    let ctl = AutomataController::default();
    let occ_rc: Rc<dyn OccupantInterface> = Rc::new(Occ);
    *ctl.occupant.borrow_mut() = Some(occ_rc.clone());
    // The occupant has a queue with `a` in it, and `a` is a field of the controller.
    mgr.qinfo.borrow_mut().insert(
        occupant_key(Some(&occ_rc)),
        OccupantQInfo { occupant: Some(occ_rc.clone()), info: ControllerQInfo::default() },
    );
    mgr.get_controller_q_info(Some(&occ_rc), false).expect("inserted").add_to_queue(&a_rc);
    ctl.automata.borrow_mut().push(Some(a_rc.clone()));
    ctl.put_count(1);
    assert!(!ctl.handle_exit_state(None, 4));
    assert!(ctl.handle_remove_automaton(None));
    assert_eq!(mgr.get_controller_q_info(Some(&occ_rc), false).expect("kept").queue.len(), 1, "the queue keeps `a`");
    assert_eq!((ctl.automata.borrow().len(), ctl.rd(|s| s.count)), (1, 1), "+0x70 keeps `a`");
    // The real automaton still goes out of both.
    assert!(ctl.handle_remove_automaton(Some(&a_rc)));
    assert_eq!(mgr.get_controller_q_info(Some(&occ_rc), false).expect("kept").queue.len(), 0);
    assert_eq!((ctl.automata.borrow().len(), ctl.rd(|s| s.count)), (0, 0));
    ctx().set_city(None);
}

/// The null comes from the callback message, which carries the sender's address in data 1 and no object, so the manager's void 1 was always null. While a delivery runs, that address resolves to the sender. Any other address, or any time after the delivery, resolves to nothing.
#[test]
fn the_callback_address_resolves_to_its_sender() {
    let a: Rc<dyn AutomatonInterface> = Rc::new(Auto);
    let b: Rc<dyn AutomatonInterface> = Rc::new(Auto);
    assert!(crate::automata::callback_sender(0x1000).is_none());
    {
        let _g = crate::automata::CallbackSender::enter(0x1000, Some(a.clone()));
        assert!(Rc::ptr_eq(&crate::automata::callback_sender(0x1000).expect("a"), &a));
        {
            let _h = crate::automata::CallbackSender::enter(0x2000, Some(b.clone()));
            assert!(Rc::ptr_eq(&crate::automata::callback_sender(0x2000).expect("b"), &b));
            assert!(Rc::ptr_eq(&crate::automata::callback_sender(0x1000).expect("a, outer"), &a));
        }
        assert!(crate::automata::callback_sender(0x2000).is_none());
        assert!(crate::automata::callback_sender(0x3000).is_none());
    }
    assert!(crate::automata::callback_sender(0x1000).is_none());
}
