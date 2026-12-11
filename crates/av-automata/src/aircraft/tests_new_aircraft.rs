//! Covers the helicopter and blimp COM objects created when an aircraft automaton is added, and what their interface lookup returns.
use super::*;
use crate::blimp::{BLIMP_MODEL_RESOURCE_INSTANCE, BlimpClass};
use crate::helicopter::HelicopterClass;

#[test]
fn helicopter_is_a_helicopter_and_an_aircraft() {
    let h = new_helicopter();
    assert!(framework::object::RoleLookup::role::<dyn HelicopterClass>(&h).is_some());
    let ac = framework::object::RoleLookup::role::<dyn AircraftClass>(&h).expect("cSC4Aircraft");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&ac), Rc::as_ptr(&h)));
    // IID `1` is the base unknown interface, and `0xa9b40f05` is the automaton interface, which interface lookup must answer for.
    assert!(framework::object::RoleLookup::role::<dyn Object>(&h).is_some());
    assert!(framework::object::RoleLookup::role::<dyn AutomatonInterface>(&h).is_some());
}

#[test]
fn blimp_is_an_aircraft_with_the_blimp_fields() {
    let b = new_blimp();
    assert!(framework::object::RoleLookup::role::<dyn HelicopterClass>(&b).is_none(), "no helicopter face");
    let ac = framework::object::RoleLookup::role::<dyn AircraftClass>(&b).expect("cSC4Aircraft");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&ac), Rc::as_ptr(&b)));
    let leaf = crate::automata_leaves::SC4BlimpCom::new();
    assert_eq!(leaf.blimp().unused_const_310.get().to_bits(), 0x3bb6_0b61);
    assert_eq!(leaf.blimp().byte_320.get(), 0);
    assert_eq!(leaf.get_model_resource_instance(), BLIMP_MODEL_RESOURCE_INSTANCE);
    // is the blimp's (true, nothing else), slot 74 the aircraft's.
    assert!(crate::automata::AutomatonClass::do_animation_tick(&*leaf, 1, 33.0));
    assert_eq!(av_iface::Serializable::get_gzclsid(&*leaf), leaf.blimp().aircraft.get_gzclsid());
}
