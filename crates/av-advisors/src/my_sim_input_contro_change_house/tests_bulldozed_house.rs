//! Hovering a house that has no lot any more (it was just bulldozed) is refused instead of panicking.
use super::*;
use av_testkit::api::{
    FakeBuildingOccupantInterface, FakeLotManager, FakeMySimAgentSimulatorInterface, FakeMySimInterface,
    FakeOccupantInterface, FakeView3DWinInterface,
};

struct House;
impl Object for House {}
impl FakeBuildingOccupantInterface for House {
    fn get_completion_percent(&self) -> Percentage {
        Percentage(1.0)
    }
    fn get_building_profile(&self) -> Rc<BuildingOccupant_BuildingProfile> {
        Rc::new(BuildingOccupant_BuildingProfile { purpose: 1, ..Default::default() })
    }
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        Rc::new(Picked) as Rc<dyn OccupantInterface>
    }
}

struct Picked;
impl Object for Picked {}
impl FakeOccupantInterface for Picked {
    fn get_type(&self) -> u32 {
        OCCUPANT_TYPE_BUILDING
    }
    fn as_building_occupant(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        Some(Rc::new(House))
    }
}

struct View;
impl Object for View {}
impl FakeView3DWinInterface for View {
    fn pick_occupant(&self, _x: i32, _y: i32) -> Option<Rc<dyn OccupantInterface>> {
        Some(Rc::new(Picked))
    }
}

struct Agent;
impl Object for Agent {}
impl FakeMySimAgentSimulatorInterface for Agent {
    fn my_sim_lives_here(&self, _b: Option<&Rc<dyn BuildingOccupantInterface>>) -> Option<Rc<dyn MySimInterface>> {
        None
    }
}

struct Sim;
impl Object for Sim {}
impl FakeMySimInterface for Sim {
    fn test_for_residence(&self, _b: Option<&Rc<dyn BuildingOccupantInterface>>, _a: bool, _c: bool) -> bool {
        true
    }
}

struct NoLots;
impl Object for NoLots {}
impl FakeLotManager for NoLots {
    fn get_occupant_lot(&self, _o: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<dyn LotInterface>> {
        None
    }
}

#[test]
fn a_bulldozed_house_is_refused_without_panicking() {
    ctx().set_lot_manager(Some(Rc::new(NoLots) as Rc<dyn LotManager>));
    let c = MySimInputControlChangeHouse::new();
    *c.agent_sim.borrow_mut() = Some(Rc::new(Agent));
    *c.my_sim.borrow_mut() = Some(Rc::new(Sim));
    let mut occ = None;
    let mut name = EngineString::default();
    assert!(!try_change_house(&c.parts(), &View, 0, 0, &mut occ, &mut name));
    ctx().set_lot_manager(None);
}
