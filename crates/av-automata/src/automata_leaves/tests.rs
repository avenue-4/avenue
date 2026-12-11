use super::*;
use crate::automata_com_director as d;

/// Each leaf the director creates answers interface queries for its full ancestry chain: the base automaton, the traffic automaton, the vehicle, and the leaf's own type.
/// `GetCLSID` returns the CLSID the director registers that leaf under (the constants in `automata_com_director.rs`).
#[test]
fn street_leaves_answer_the_original_qi_and_clsid() {
    type LeafFactory = fn() -> Rc<dyn Object>;
    let cases: [(u32, LeafFactory); 10] = [
        (d::CLSID_VEHICLE, d::AutomataCOMDirector::create_vehicle),
        (d::CLSID_FIRE_TRUCK, d::AutomataCOMDirector::create_fire_truck),
        (d::CLSID_PATROL_CAR, d::AutomataCOMDirector::create_patrol_car),
        (d::CLSID_TRAILER_VEHICLE, d::AutomataCOMDirector::create_trailer_vehicle),
        (d::CLSID_GETAWAY_VAN, d::AutomataCOMDirector::create_getaway_van),
        (d::CLSID_BUS, d::AutomataCOMDirector::create_bus),
        (d::CLSID_CARJACKED_VEHICLE, d::AutomataCOMDirector::create_carjacked_vehicle),
        (d::CLSID_TANK, d::AutomataCOMDirector::create_tank),
        (d::CLSID_MAYOR_LIMO, d::AutomataCOMDirector::create_mayor_limo),
        (d::CLSID_AMBULANCE, d::AutomataCOMDirector::create_ambulance),
    ];
    for (clsid, create) in cases {
        let obj = create();
        // IID 1 is Object (the typed face is Object); AutomatonInterface has its own IID.
        assert!(std::rc::Rc::clone(&obj).by_id(1).is_some(), "{clsid:#x} Object");
        assert!(
            framework::object::RoleLookup::role::<dyn AutomatonInterface>(&obj).is_some(),
            "{clsid:#x} cISC4Automaton"
        );
        let occ = framework::object::RoleLookup::role::<dyn OccupantInterface>(&obj).expect("cISC4Occupant");
        // the typed accessors: an automaton, and no other kind of occupant
        assert!(occ.as_automaton().is_some(), "{clsid:#x} as_automaton");
        assert!(occ.as_network_occupant().is_none() && occ.as_building_occupant().is_none());
        let ser = framework::object::RoleLookup::role::<dyn Serializable>(&obj).expect("serializable");
        assert_eq!(ser.get_gzclsid(), clsid, "GetGZCLSID of {clsid:#x}");
        assert!(std::rc::Rc::clone(&obj).by_id(IID_IGZ_MESSAGE_TARGET2_QI).is_some());
        assert!(framework::object::RoleLookup::role::<dyn VehicleClass>(&obj).is_some());
        assert!(framework::object::RoleLookup::role::<dyn TrafficAutomatonClass>(&obj).is_some());
        assert!(std::rc::Rc::clone(&obj).by_id(clsid).is_some(), "own CLSID {clsid:#x}");
        assert!(std::rc::Rc::clone(&obj).by_id(0x1234_5678).is_none());
        // The vehicle constructor sets the occupant type to `0xc7cc75f1`.
        let occ = framework::object::RoleLookup::role::<dyn OccupantInterface>(&obj).unwrap();
        assert_eq!(occ.get_type(), 0xc7cc_75f1);
    }
}
/// The b2 leaves (trains, pedestrians, aircraft, watercraft) answer interface queries for the base automaton chain and their own class.
/// `GetCLSID` returns the CLSID the director registers each of them under.
#[test]
fn b2_leaves_answer_the_original_qi_and_clsid() {
    type Create = fn() -> Rc<dyn Object>;
    let cases: [(u32, Create, u32); 11] = [
        (d::CLSID_TRAIN_CAR, d::AutomataCOMDirector::create_train_car, 0xc7cc_75f1),
        (d::CLSID_TRAIN, d::AutomataCOMDirector::create_train, 0xc7cc_75f1),
        (d::CLSID_MASS_TRANSIT_TRAIN, d::AutomataCOMDirector::create_mass_transit_train, 0xc7cc_75f1),
        (d::CLSID_PEDESTRIAN, d::AutomataCOMDirector::create_pedestrian, 0x496e_5783),
        (d::CLSID_PEDESTRIAN_ONE_SHOT, d::AutomataCOMDirector::create_pedestrian_one_shot, 0x496e_5783),
        (d::CLSID_SIM_FIRE_CREW, d::AutomataCOMDirector::create_sim_fire_crew, 0x496e_5783),
        (d::CLSID_RIOT_POLICE, d::AutomataCOMDirector::create_riot_police, 0x496e_5783),
        (d::CLSID_AIRCRAFT, d::AutomataCOMDirector::create_aircraft, 0x480e_6151),
        (d::CLSID_HELICOPTER, d::AutomataCOMDirector::create_helicopter, 0x480e_6151),
        (d::CLSID_AIRPLANE, d::AutomataCOMDirector::create_airplane, 0x480e_6151),
        (d::CLSID_WATERCRAFT, d::AutomataCOMDirector::create_watercraft, 0x897f_7ec2),
    ];
    for (clsid, create, occ_type) in cases {
        let obj = create();
        // IID 1 is Object (the typed face is Object); AutomatonInterface has its own IID.
        assert!(std::rc::Rc::clone(&obj).by_id(1).is_some(), "{clsid:#x} Object");
        assert!(
            framework::object::RoleLookup::role::<dyn AutomatonInterface>(&obj).is_some(),
            "{clsid:#x} cISC4Automaton"
        );
        assert!(std::rc::Rc::clone(&obj).by_id(IID_IGZ_MESSAGE_TARGET2_QI).is_some());
        let ser = framework::object::RoleLookup::role::<dyn Serializable>(&obj).expect("serializable");
        assert_eq!(ser.get_gzclsid(), clsid, "GetGZCLSID of {clsid:#x}");
        assert!(std::rc::Rc::clone(&obj).by_id(clsid).is_some(), "own CLSID {clsid:#x}");
        assert!(std::rc::Rc::clone(&obj).by_id(0x1234_5678).is_none());
        let occ = framework::object::RoleLookup::role::<dyn OccupantInterface>(&obj).unwrap();
        assert_eq!(occ.get_type(), occ_type, "occupant type of {clsid:#x}");
    }
}

/// A train spawned on a train group receives its desired car count through the automaton's slot 202 (`SetDesiredNumCars`), which stores the count on the train.
/// The traffic automata manager calls slot 202 on a newly spawned automaton when `IsTrainGroup` is true, and the train and mass-transit-train leaves both answer it. The Rust train leaves previously did not, so the first train a city spawned panicked ("slot 202 `SetDesiredNumCars` on a non-train", Spandau m01).
#[test]
fn trains_answer_set_desired_num_cars_through_the_traffic_face() {
    use crate::traffic_automata::{TrafficAutomatonOps, TrafficFace};
    use crate::train::TrainClass;
    type Create = fn() -> Rc<dyn Object>;
    let cases: [(&str, Create); 2] = [
        ("cSC4Train", d::AutomataCOMDirector::create_train),
        ("cSC4MassTransitTrain", d::AutomataCOMDirector::create_mass_transit_train),
    ];
    for (name, create) in cases {
        let obj = create();
        let t = framework::object::RoleLookup::role::<dyn TrafficAutomatonClass>(&obj).expect(name);
        TrafficFace(t).set_desired_num_cars(3);
        let train = framework::object::RoleLookup::role::<dyn TrainClass>(&obj).expect(name);
        assert_eq!(train.train().desired_num_cars(), 3, "{name}: +0x430 after SetDesiredNumCars(3)");
    }
}

/// Regression (integ-11): posting an occupant message sets the message's unknown-interface pointer to the occupant itself, which is read back through `self_occupant`.
/// A previous step removed the trait default's `&self` query, so the automaton leaves answered None. Every `OccupantInserted` subscriber that reads the occupant (the effects manager's, which `expect`s it) then panicked once a vehicle was inserted.
/// Each street leaf gives its own `Rc`.
#[test]
fn street_leaves_post_occupant_messages_with_themselves() {
    let creates: [fn() -> Rc<dyn Object>; 4] = [
        d::AutomataCOMDirector::create_vehicle,
        d::AutomataCOMDirector::create_fire_truck,
        d::AutomataCOMDirector::create_bus,
        d::AutomataCOMDirector::create_ambulance,
    ];
    for create in creates {
        let occ = framework::object::RoleLookup::role::<dyn OccupantInterface>(&create()).expect("cISC4Occupant");
        let me = occ.self_occupant().expect("the occupant's self handle");
        assert!(Rc::ptr_eq(&me, &occ));
    }
}
