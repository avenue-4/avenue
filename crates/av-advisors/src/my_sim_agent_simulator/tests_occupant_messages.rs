//! Occupant notifications and the sims: forwarded to every sim slot while one of the sims lives in the city,
//! and dropped before their occupant is read while none does.
use super::*;
use av_testkit::api::{FakeBuildingOccupantInterface, FakeMySimInterface, FakeOccupantInterface};
use framework::message2::make;
use std::cell::Cell;

#[derive(Default)]
struct Sim {
    active: Cell<bool>,
    calls: RefCell<Vec<&'static str>>,
}
impl Object for Sim {}
impl FakeMySimInterface for Sim {
    fn is_active(&self) -> bool {
        self.active.get()
    }
    fn do_building_added(&self, _b: Option<&Rc<dyn BuildingOccupantInterface>>) {
        self.calls.borrow_mut().push("added");
    }
    fn do_building_changed(&self, _b: Option<&Rc<dyn BuildingOccupantInterface>>) {
        self.calls.borrow_mut().push("changed");
    }
    fn do_building_removed(&self, _b: Option<&Rc<dyn BuildingOccupantInterface>>, _disaster: u32) {
        self.calls.borrow_mut().push("removed");
    }
    fn do_fire_added(&self, _x: f32, _z: f32) {
        self.calls.borrow_mut().push("fire");
    }
}

struct House;
impl Object for House {}
impl FakeBuildingOccupantInterface for House {}

/// An occupant that counts how often it is read.
#[derive(Default)]
struct Occ {
    reads: Cell<u32>,
}
impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn as_building_occupant(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.reads.set(self.reads.get() + 1);
        Some(Rc::new(House))
    }
    fn get_position(&self, position: &mut [f32; 3]) {
        self.reads.set(self.reads.get() + 1);
        *position = [1.0, 0.0, 2.0];
    }
}

/// A simulator with five plain sims in the forwarded slots.
fn simulator() -> (Rc<MySimAgentSimulator>, Vec<Rc<Sim>>) {
    let s = MySimAgentSimulator::new();
    let sims: Vec<_> = (0..5).map(|_| Rc::new(Sim::default())).collect();
    for (i, sim) in sims.iter().enumerate() {
        s.set_sim(i, Some(sim.clone() as Rc<dyn MySimInterface>));
    }
    (s, sims)
}

/// The three occupant notifications for a building, a fire and a building again, in that order.
fn notifications(occ: &Rc<Occ>) -> [MessageRef; 3] {
    let o = || Some(occ.clone() as Rc<dyn OccupantInterface>);
    [
        make::<msg::OccupantInserted>(&msg::OccupantInserted {
            occupant_ptr: 0,
            occupant: o(),
            flag4: false,
            occupant_type: OCCUPANT_TYPE_BUILDING,
            data: 0,
        }),
        make::<msg::OccupantInserted>(&msg::OccupantInserted {
            occupant_ptr: 0,
            occupant: o(),
            flag4: false,
            occupant_type: OCCUPANT_TYPE_FIRE,
            data: 0,
        }),
        make::<msg::OccupantRemoved>(&msg::OccupantRemoved {
            occupant_ptr: 0,
            occupant: o(),
            flag4: false,
            occupant_type: OCCUPANT_TYPE_BUILDING,
            data: 0,
        }),
    ]
}

/// Behaviour: while one sim lives in the city, the occupant notifications reach every forwarded slot, the
/// sims that have not moved in included: an inserted building as added and changed, a fire, a removed building.
/// Why: the original forwards to slots 0 to 4 without asking whether each sim is active; each sim ignores them
/// on its own when it is not.
#[test]
fn with_an_active_sim_every_slot_hears_the_notifications() {
    let (s, sims) = simulator();
    sims[3].active.set(true);
    let occ = Rc::new(Occ::default());
    for m in notifications(&occ) {
        assert!(s.do_message_impl(&m));
    }
    for sim in &sims {
        assert_eq!(*sim.calls.borrow(), ["added", "changed", "fire", "removed"]);
    }
}

/// Behaviour: with no sim living in the city, the occupant notifications are dropped before the occupant is
/// read, and no sim hears them. Why: a sim that has not moved in returns at once from every occupant handler,
/// and the simulator's own steps on that path only read the occupant, so nothing observable is lost, while
/// every occupant event of the city stops costing a decode here.
#[test]
fn with_no_active_sim_the_notifications_are_dropped_unread() {
    let (s, sims) = simulator();
    let occ = Rc::new(Occ::default());
    for m in notifications(&occ) {
        assert!(s.do_message_impl(&m));
    }
    assert_eq!(occ.reads.get(), 0);
    for sim in &sims {
        assert!(sim.calls.borrow().is_empty());
    }
}
