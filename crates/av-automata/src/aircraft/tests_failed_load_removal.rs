//! Demolishing an airport whose aircraft failed to load erases the entry instead of panicking.
use super::*;
use av_testkit::occupants::FakeOccupant;

#[test]
fn removing_an_occupant_without_an_automaton_erases_its_entry() {
    let m = AircraftManager::new(Rc::new(AutomataManager::new()));
    let occ = FakeOccupant::at_cell(0, 0, 0).occupant();
    m.occupants.borrow_mut().insert(occupant_key(Some(&occ)), (Some(occ.clone()), None));
    m.handle_occupant_removed(&occ);
    assert!(m.occupants.borrow().is_empty());
}
