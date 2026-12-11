//! Covers the cheat-type test, parsing of the ghost-models argument (command line, length check, then comparison with "off"), unknown ids, and the road-path-off and dispatch-indicator cheats while their globals (renderer, road path view, dispatch manager) are null. The message text is a proper string built from a C string literal, and the ghost-models flag is a global.
use super::*;

/// The vehicle and pedestrian managers answer the interface lookup by CLSID: the CLSID identifies the concrete class, and the four interface IDs of the base are its faces.
#[test]
fn vehicle_and_pedestrian_leaves_answer_their_iids() {
    let vm = VehicleManager::create();
    assert!(framework::object::RoleLookup::role::<VehicleManager>(&vm).is_some());
    let m = framework::object::RoleLookup::role::<dyn AutomataManagerInterface>(&vm).expect("cISC4AutomataManager");
    assert_eq!(m.get_gzclsid(), 0xa98f_9d3bu32.cast_signed());
    assert!(framework::object::RoleLookup::role::<dyn Serializable>(&vm).is_some());
    assert!(framework::object::RoleLookup::role::<dyn framework::message2::MessageTarget2Interface>(&vm).is_some());
    let pm = PedestrianManager::create();
    assert!(framework::object::RoleLookup::role::<PedestrianManager>(&pm).is_some());
    assert_eq!(Serializable::get_gzclsid(&*pm), 0xc98f_9d17);
    assert!(framework::object::RoleLookup::role::<dyn AutomataManagerInterface>(&pm).is_some());
}
/// What `SL::spCity->GetVehicleManager()` returns is a vehicle manager (or a pedestrian manager for pedestrians). The `static_cast` to `TrafficAutomataManager` yields its base part and never panics. The helicopter accident-location lookup reads through this unchecked cast.
/// Why: downcasting the interface directly to `TrafficAutomataManager` fails, because that type is a member here. This crashed lots and city scenarios once helicopters loaded (B0287).
#[test]
fn b0287_vehicle_manager_static_casts_to_its_traffic_part() {
    let vm = VehicleManager::create();
    let m: Rc<dyn AutomataManagerInterface> = vm.clone();
    let any: &dyn Any = &*m;
    assert!(any.downcast_ref::<TrafficAutomataManager>().is_none());
    assert!(std::ptr::eq(&raw const *crate::traffic_automata::traffic_part(&m), &raw const vm.traffic));
    assert!(crate::traffic_automata::traffic_part(&m).effects.borrow().most_recent_accident_location().is_none());
    let pm = PedestrianManager::create();
    let m: Rc<dyn AutomataManagerInterface> = pm.clone();
    assert!(std::ptr::eq(&raw const *crate::traffic_automata::traffic_part(&m), &raw const pm.traffic));
}

/// What `SL::spCity->GetAircraftManager()` returns (created by CLSID and kept as its `AutomataManagerInterface` face) is used directly as the `AircraftManager`: the runway list and the filter come from that object.
/// The airplane physics tick passes the looked-up interface unchanged as the receiver of the runway-list call, using a `static_cast` with no check.
/// Why: requesting the aircraft manager as an `Rc` via `query_rc` by CLSID fails, because the COM leaf boxes its interface for that IID. Every physics tick then panicked in lots scenarios with an airport (B0290).
#[test]
fn b0290_aircraft_manager_static_casts_to_the_concrete_manager() {
    let fact = av_testkit::original!(
        "cSC4Airplane::UpdatePhysics",
        "GetAircraftManager's result is the cSC4AircraftManager GetRunwayList runs on"
    );
    let leaf = crate::automata_com_director::AutomataCOMDirector::create_aircraft_manager();
    let m = framework::object::RoleLookup::role::<dyn AutomataManagerInterface>(&leaf).expect("cISC4AutomataManager");
    let am = crate::airplane::aircraft_manager_of(&m).unwrap_or_else(|| panic!("{fact}"));
    am.runways.borrow_mut().push(crate::aircraft::RunwayMarker { pos: Vector3 { x: 1.0, y: 2.0, z: 3.0 }, index: 1 });
    let mut out = Vec::new();
    am.get_runway_list_with(|_| Some(1), &Vector3 { x: 0.0, y: 0.0, z: 0.0 }, &mut out);
    assert_eq!(out.len(), 2, "{fact}");
    assert_eq!((out[0].x, out[0].y, out[0].z), (1.0, 2.0, 3.0), "{fact}");
    // The same object, not a copy: a second cast sees the marker.
    assert_eq!(
        crate::airplane::aircraft_manager_of(&m).unwrap_or_else(|| panic!("{fact}")).runways.borrow().len(),
        1,
        "{fact}"
    );
}

/// What `SL::spCity->GetWatercraftManager()` returns (created by CLSID and kept as its `AutomataManagerInterface` face) is used directly as the `WatercraftManager`. The result is only null-checked, then passed unchanged as the receiver of the dock-permission request, via an unchecked C-style cast.
/// Why: querying the watercraft CLSID returned the leaf's boxed interface, which panicked as in B0290 as soon as a ferry asked to dock. The aircraft manager behind the same interface is not a watercraft manager.
#[test]
fn b0290_watercraft_manager_static_casts_to_the_concrete_manager() {
    let fact = av_testkit::original!(
        "cSC4Watercraft::Ferry_DockRequests",
        "GetWatercraftManager's result is the cSC4WatercraftManager RequestPermissionToDock runs on"
    );
    let leaf = crate::automata_com_director::AutomataCOMDirector::create_watercraft_manager();
    let m = framework::object::RoleLookup::role::<dyn AutomataManagerInterface>(&leaf).expect("cISC4AutomataManager");
    let a = crate::watercraft::watercraft_manager_of(&m).unwrap_or_else(|| panic!("{fact}"));
    let b = crate::watercraft::watercraft_manager_of(&m).unwrap_or_else(|| panic!("{fact}"));
    assert!(Rc::ptr_eq(&a, &b), "{fact}");
    assert!(a.ferry_terminals.borrow().is_empty() && a.source_boats.borrow().is_empty(), "{fact}");
    let air = crate::automata_com_director::AutomataCOMDirector::create_aircraft_manager();
    let air = framework::object::RoleLookup::role::<dyn AutomataManagerInterface>(&air).expect("cISC4AutomataManager");
    assert!(crate::watercraft::watercraft_manager_of(&air).is_none());
    assert!(crate::airplane::aircraft_manager_of(&m).is_none());
}
