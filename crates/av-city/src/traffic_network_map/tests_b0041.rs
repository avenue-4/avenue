//! The property that marks a traffic light whose picture follows the signal state.

use super::*;
use av_testkit::api::{
    FakeCityInterface, FakeOccupantInterface, FakePropOccupantInterface, FakePropertyHolderInterface,
};
use framework::Object;
use std::cell::Cell;
use std::rc::Weak;

/// The animated-state property of a prop.
const STATE_ANIMATED: u32 = 0x4a70_d491;

/// A property holder that has exactly the animated-state property.
struct Holder;
impl Object for Holder {}
impl FakePropertyHolderInterface for Holder {
    fn has_property(&self, id: u32) -> bool {
        id == STATE_ANIMATED
    }
}

/// A traffic light of group 0x5002, orientation 0, not flipped.
struct Light {
    me: Weak<Light>,
    state: Cell<u32>,
}
impl Object for Light {}
impl FakeOccupantInterface for Light {
    fn is_occupant_group(&self, occupant_group: u32) -> bool {
        occupant_group == 0x5002
    }
    fn is_flag_set(&self, _flag_set: u32) -> bool {
        false
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(Rc::new(Holder))
    }
}
impl FakePropOccupantInterface for Light {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|l| l as Rc<dyn OccupantInterface>)
    }
    fn get_orientation(&self) -> u32 {
        0
    }
    fn set_state(&self, state: u32) {
        self.state.set(state);
    }
}

struct City;
impl Object for City {}
impl FakeCityInterface for City {
    fn get_occupant_manager(&self) -> Option<Rc<dyn OccupantManagerInterface>> {
        None
    }
}

/// Behaviour: a light of group 0x5002 that has property 0x4a70d491 takes the state of the signal
/// edge it faces (a red signal gives state 2).
/// Why: the original's intersection update asks the light for exactly that property; asking for
/// any other id leaves every traffic light frozen.
#[test]
fn a_light_with_the_animated_state_property_follows_its_signal_edge() {
    let light = Rc::new_cyclic(|me| Light { me: me.clone(), state: Cell::new(7) });
    let mut ia = IntersectionArray::default();
    // Orientation 0, not flipped: the light shows the opposite edge, 2.
    ia.info[2] = IntersectionInfo { edge_type: 2, green: 0, ..IntersectionInfo::default() };
    ia.props.push(light.clone() as Rc<dyn PropOccupantInterface>);
    ia.dirty = 1;
    ctx().set_city(Some(Rc::new(City) as Rc<dyn CityInterface>));

    TrafficNetworkMap::new().update_intersection_props(None, &mut ia, false);
    ctx().set_city(None);

    assert_eq!(light.state.get(), 2);
    assert_eq!(ia.dirty, 0);
}
