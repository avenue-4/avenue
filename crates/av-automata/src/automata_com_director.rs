//! COM director for the automata module: size 0x130 bytes; bases are `COMDllDirector` (first) and `FrameWorkHooks` (at offset 8).
//! The constructor registers 30 classes (`AddCls` type 1) with the base `COMDllDirector`, in the order of the `CLSID_*` constants below. The base's `unordered_map` node order depends on that registration order.
//! Differences:
//! - Each create function returns the `Box<dyn Object>` that the base's class table keeps. [`ComRc`] wraps the port object's `Rc`, which performs the interface lookup.
//! - The 25 automaton and manager leaves keep a `todo!` in their constructor. The members' constructors exist, and the automaton, traffic automaton and vehicle chain is assembled by the caller. No port type yet joins the class's vtables into a COM object (AutomatonInterface/OccupantInterface/Serializable/ISCPropertyHolder/MessageTarget2Interface, or `AutomataManagerInterface` in the managers). See docs/reference/mod-pendencias.md (M-av_automata-02).

use std::rc::Rc;

use framework::Object;
use framework::class_registry::COMDllDirector;

use crate::automata_controller::{AutomataAttractor, AutomataControllerManager, AutomataGenerator};
use crate::automata_scripts::AutomataScriptSystem;
use crate::city_situation_manager::CitySituationManager;

/// Director ID of the automata module: 0xa9791441 (-1451682751 as `i32`).
pub const DIRECTOR_ID: u32 = 0xa979_1441;
/// Size in bytes of the director object (0x130).
pub const SIZEOF_AUTOMATA_COM_DIRECTOR: usize = 0x130;

/// Class ID registered for the automata script system.
pub const CLSID_AUTOMATA_SCRIPT_SYSTEM: u32 = 0x4a1b664e;
/// Class ID registered for the vehicle manager.
pub const CLSID_VEHICLE_MANAGER: u32 = 0xa98f9d3b;
/// Class ID registered for the pedestrian manager.
pub const CLSID_PEDESTRIAN_MANAGER: u32 = 0xc98f9d17;
/// Class ID registered for the aircraft manager.
pub const CLSID_AIRCRAFT_MANAGER: u32 = 0xc98f9d4a;
/// Class ID registered for the watercraft manager.
pub const CLSID_WATERCRAFT_MANAGER: u32 = 0xa98f9d28;
/// Class ID registered for the game vehicle.
pub const CLSID_VEHICLE: u32 = 0x896e714a;
/// Class ID registered for the fire truck.
pub const CLSID_FIRE_TRUCK: u32 = 0xaa222b83;
/// Class ID registered for the patrol car.
pub const CLSID_PATROL_CAR: u32 = 0x4a222b98;
/// Class ID registered for the train car.
pub const CLSID_TRAIN_CAR: u32 = 0x4a416254;
/// Class ID registered for the train.
pub const CLSID_TRAIN: u32 = 0x8a41625a;
/// Class ID registered for the trailer vehicle.
pub const CLSID_TRAILER_VEHICLE: u32 = 0x4a5b69ed;
/// Class ID registered for the getaway van.
pub const CLSID_GETAWAY_VAN: u32 = 0xea863423;
/// Class ID registered for the bus.
pub const CLSID_BUS: u32 = 0xaa9f4a3d;
/// Class ID registered for the carjacked vehicle.
pub const CLSID_CARJACKED_VEHICLE: u32 = 0xcbb32b0a;
/// Class ID registered for the tank.
pub const CLSID_TANK: u32 = 0xebe0dcad;
/// Class ID registered for the mayor's limo.
pub const CLSID_MAYOR_LIMO: u32 = 0x4c0dd224;
/// Class ID registered for the ambulance.
pub const CLSID_AMBULANCE: u32 = 0x6c1acde1;
/// Class ID registered for the mass transit train.
pub const CLSID_MASS_TRANSIT_TRAIN: u32 = 0x4c22ae53;
/// Class ID registered for the pedestrian.
pub const CLSID_PEDESTRIAN: u32 = 0x896e75af;
/// Class ID registered for the one-shot pedestrian.
pub const CLSID_PEDESTRIAN_ONE_SHOT: u32 = 0xaa09dc28;
/// Class ID registered for the sim fire crew.
pub const CLSID_SIM_FIRE_CREW: u32 = 0x4a222e4d;
/// Class ID registered for the riot police.
pub const CLSID_RIOT_POLICE: u32 = 0x8a6e4fa4;
/// Class ID registered for the aircraft.
pub const CLSID_AIRCRAFT: u32 = 0xc96e75dc;
/// Class ID registered for the helicopter.
pub const CLSID_HELICOPTER: u32 = 0x8ba98eda;
/// Class ID registered for the airplane.
pub const CLSID_AIRPLANE: u32 = 0xcbeb4f62;
/// Class ID registered for the watercraft.
pub const CLSID_WATERCRAFT: u32 = 0x096e75f5;
/// Class ID registered for the automata controller manager.
pub const CLSID_AUTOMATA_CONTROLLER_MANAGER: u32 = 0xca14ca03;
/// Class ID registered for the automata attractor.
pub const CLSID_AUTOMATA_ATTRACTOR: u32 = 0x6a1628ba;
/// Class ID registered for the automata generator.
pub const CLSID_AUTOMATA_GENERATOR: u32 = 0x4a1628c5;
/// Class ID registered for the city situation manager.
pub const CLSID_CITY_SITUATION_MANAGER: u32 = 0x0bb14381;

/// The underlying `COMDllDirector` that this director builds on.
/// The director has no members of its own.
pub struct AutomataCOMDirector {
    pub base: COMDllDirector,
}

impl AutomataCOMDirector {
    /// Builds the base director and registers the 30 classes, one per `CLSID_*` constant, in the order those constants are listed.
    /// The base-director accessor call made between the two steps has its result discarded. It only creates the static COM director, so it has no equivalent here.
    pub fn new() -> Self {
        let mut base = COMDllDirector::new();
        base.add_class_rc(CLSID_AUTOMATA_SCRIPT_SYSTEM, AutomataCOMDirector::create_automata_script_system);
        base.add_class_rc(CLSID_VEHICLE_MANAGER, AutomataCOMDirector::create_vehicle_manager);
        base.add_class_rc(CLSID_PEDESTRIAN_MANAGER, AutomataCOMDirector::create_pedestrian_manager);
        base.add_class_rc(CLSID_AIRCRAFT_MANAGER, AutomataCOMDirector::create_aircraft_manager);
        base.add_class_rc(CLSID_WATERCRAFT_MANAGER, AutomataCOMDirector::create_watercraft_manager);
        base.add_class_rc(CLSID_VEHICLE, AutomataCOMDirector::create_vehicle);
        base.add_class_rc(CLSID_FIRE_TRUCK, AutomataCOMDirector::create_fire_truck);
        base.add_class_rc(CLSID_PATROL_CAR, AutomataCOMDirector::create_patrol_car);
        base.add_class_rc(CLSID_TRAIN_CAR, AutomataCOMDirector::create_train_car);
        base.add_class_rc(CLSID_TRAIN, AutomataCOMDirector::create_train);
        base.add_class_rc(CLSID_TRAILER_VEHICLE, AutomataCOMDirector::create_trailer_vehicle);
        base.add_class_rc(CLSID_GETAWAY_VAN, AutomataCOMDirector::create_getaway_van);
        base.add_class_rc(CLSID_BUS, AutomataCOMDirector::create_bus);
        base.add_class_rc(CLSID_CARJACKED_VEHICLE, AutomataCOMDirector::create_carjacked_vehicle);
        base.add_class_rc(CLSID_TANK, AutomataCOMDirector::create_tank);
        base.add_class_rc(CLSID_MAYOR_LIMO, AutomataCOMDirector::create_mayor_limo);
        base.add_class_rc(CLSID_AMBULANCE, AutomataCOMDirector::create_ambulance);
        base.add_class_rc(CLSID_MASS_TRANSIT_TRAIN, AutomataCOMDirector::create_mass_transit_train);
        base.add_class_rc(CLSID_PEDESTRIAN, AutomataCOMDirector::create_pedestrian);
        base.add_class_rc(CLSID_PEDESTRIAN_ONE_SHOT, AutomataCOMDirector::create_pedestrian_one_shot);
        base.add_class_rc(CLSID_SIM_FIRE_CREW, AutomataCOMDirector::create_sim_fire_crew);
        base.add_class_rc(CLSID_RIOT_POLICE, AutomataCOMDirector::create_riot_police);
        base.add_class_rc(CLSID_AIRCRAFT, AutomataCOMDirector::create_aircraft);
        base.add_class_rc(CLSID_HELICOPTER, AutomataCOMDirector::create_helicopter);
        base.add_class_rc(CLSID_AIRPLANE, AutomataCOMDirector::create_airplane);
        base.add_class_rc(CLSID_WATERCRAFT, AutomataCOMDirector::create_watercraft);
        base.add_class_rc(CLSID_AUTOMATA_CONTROLLER_MANAGER, AutomataCOMDirector::create_automata_controller_manager);
        base.add_class_rc(CLSID_AUTOMATA_ATTRACTOR, AutomataCOMDirector::create_automata_attractor);
        base.add_class_rc(CLSID_AUTOMATA_GENERATOR, AutomataCOMDirector::create_automata_generator);
        base.add_class_rc(CLSID_CITY_SITUATION_MANAGER, AutomataCOMDirector::create_city_situation_manager);
        AutomataCOMDirector { base }
    }

    /// Returns the director ID, 0xa9791441 (-1451682751).
    pub fn get_director_id(&self) -> i32 {
        DIRECTOR_ID.cast_signed()
    }

    /// Creates a new automata script system object.
    pub fn create_automata_script_system() -> Rc<dyn Object> {
        AutomataScriptSystem::new()
    }

    /// Creates a new vehicle manager object as the COM unknown to hand out.
    /// The constructor is built on the base automata manager and the traffic automata manager. What is missing is the base, the automata manager part as `traffic_automata::AutomataManagerBase` (no `AutomataManager` implementation yet), and a COM leaf implementing `Object` and `AutomataManagerInterface` to hand out.
    pub fn create_vehicle_manager() -> Rc<dyn Object> {
        crate::vehicle::VehicleManager::create()
    }

    /// Creates a new pedestrian manager object. The members' constructor is implemented, but the COM leaf (one object exposing the class's interfaces) is not yet.
    pub fn create_pedestrian_manager() -> Rc<dyn Object> {
        crate::pedestrian::PedestrianManager::create()
    }

    /// Creates a new aircraft manager object. Its constructor and COM leaf live in `manager_leaves::AircraftManagerCom`.
    pub fn create_aircraft_manager() -> Rc<dyn Object> {
        crate::manager_leaves::AircraftManagerCom::new()
    }

    /// Creates a new watercraft manager object. Its constructor and COM leaf live in `manager_leaves::WatercraftManagerCom`.
    pub fn create_watercraft_manager() -> Rc<dyn Object> {
        crate::manager_leaves::WatercraftManagerCom::new()
    }

    /// Creates a vehicle with id 0 and a default persistence resource key. It is built over the traffic automaton base and handed out through the vehicle COM leaf.
    pub fn create_vehicle() -> Rc<dyn Object> {
        crate::automata_leaves::SC4VehicleCom::new()
    }

    /// Creates a fire truck and hands it out through the fire truck COM leaf.
    pub fn create_fire_truck() -> Rc<dyn Object> {
        crate::automata_leaves::SC4FireTruckCom::new()
    }

    /// Creates a patrol car and hands it out through the patrol car COM leaf.
    pub fn create_patrol_car() -> Rc<dyn Object> {
        crate::automata_leaves::SC4PatrolCarCom::new()
    }

    /// Creates a train car with id 0 and a default persistence resource key, built over the vehicle and traffic automaton bases. No COM leaf exists yet for train cars, so there is nothing to hand out.
    pub fn create_train_car() -> Rc<dyn Object> {
        crate::automata_leaves::SC4TrainCarCom::new_car()
    }

    /// Creates a train and hands it out through the train COM leaf.
    pub fn create_train() -> Rc<dyn Object> {
        crate::automata_leaves::SC4TrainCom::new()
    }

    /// Creates a trailer vehicle and hands it out through the trailer vehicle COM leaf.
    pub fn create_trailer_vehicle() -> Rc<dyn Object> {
        crate::automata_leaves::SC4TrailerVehicleCom::new()
    }

    /// Creates a getaway van and hands it out through the getaway van COM leaf.
    pub fn create_getaway_van() -> Rc<dyn Object> {
        crate::automata_leaves::SC4GetawayVanCom::new()
    }

    /// Creates a bus and hands it out through the bus COM leaf.
    pub fn create_bus() -> Rc<dyn Object> {
        crate::automata_leaves::SC4BusCom::new()
    }

    /// Creates a carjacked vehicle and hands it out through the carjacked vehicle COM leaf.
    pub fn create_carjacked_vehicle() -> Rc<dyn Object> {
        crate::automata_leaves::SC4CarjackedVehicleCom::new()
    }

    /// Creates a tank and hands it out through the tank COM leaf.
    pub fn create_tank() -> Rc<dyn Object> {
        crate::automata_leaves::SC4TankCom::new()
    }

    /// Creates a mayor's limo and hands it out through the mayor limo COM leaf.
    pub fn create_mayor_limo() -> Rc<dyn Object> {
        crate::automata_leaves::SC4MayorLimoCom::new()
    }

    /// Creates an ambulance and hands it out through the ambulance COM leaf.
    pub fn create_ambulance() -> Rc<dyn Object> {
        crate::automata_leaves::SC4AmbulanceCom::new()
    }

    /// Creates a mass transit train and hands it out through the mass transit train COM leaf.
    pub fn create_mass_transit_train() -> Rc<dyn Object> {
        crate::automata_leaves::SC4MassTransitTrainCom::new()
    }

    /// Creates a pedestrian and hands it out through the pedestrian COM leaf.
    pub fn create_pedestrian() -> Rc<dyn Object> {
        crate::automata_leaves::SC4PedestrianCom::new()
    }

    /// Creates a one-shot pedestrian and hands it out through the one-shot pedestrian COM leaf.
    pub fn create_pedestrian_one_shot() -> Rc<dyn Object> {
        crate::automata_leaves::SC4PedestrianOneShotCom::new()
    }

    /// Creates a sim fire crew and hands it out through the sim fire crew COM leaf.
    pub fn create_sim_fire_crew() -> Rc<dyn Object> {
        crate::automata_leaves::SC4SimFireCrewCom::new()
    }

    /// Creates a riot police unit and hands it out through the riot police COM leaf.
    pub fn create_riot_police() -> Rc<dyn Object> {
        crate::automata_leaves::SC4RiotPoliceCom::new()
    }

    /// Creates an aircraft and hands it out through the aircraft COM leaf.
    pub fn create_aircraft() -> Rc<dyn Object> {
        crate::automata_leaves::SC4AircraftCom::new()
    }

    /// Creates a helicopter and hands it out through the helicopter COM leaf.
    pub fn create_helicopter() -> Rc<dyn Object> {
        crate::automata_leaves::SC4HelicopterCom::new()
    }

    /// Creates an airplane and hands it out through the airplane COM leaf.
    pub fn create_airplane() -> Rc<dyn Object> {
        crate::automata_leaves::SC4AirplaneCom::new()
    }

    /// Creates a watercraft and hands it out through the watercraft COM leaf.
    pub fn create_watercraft() -> Rc<dyn Object> {
        crate::automata_leaves::SC4WatercraftCom::new()
    }

    /// Creates a new automata controller manager.
    pub fn create_automata_controller_manager() -> Rc<dyn Object> {
        AutomataControllerManager::new()
    }

    /// Creates a new automata attractor and returns it as is, with reference count 0. The caller's query takes the first reference.
    pub fn create_automata_attractor() -> Rc<dyn Object> {
        AutomataAttractor::new()
    }

    /// Creates a new automata generator and returns it as is.
    pub fn create_automata_generator() -> Rc<dyn Object> {
        AutomataGenerator::new()
    }

    /// Creates a new city situation manager.
    pub fn create_city_situation_manager() -> Rc<dyn Object> {
        CitySituationManager::new()
    }
}

impl Default for AutomataCOMDirector {
    fn default() -> Self {
        Self::new()
    }
}

/// Empty body. Cleanup is handled entirely by the base class's drop.
impl Drop for AutomataCOMDirector {
    fn drop(&mut self) {}
}
