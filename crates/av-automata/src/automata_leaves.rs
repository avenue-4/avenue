//! One object per class, exposing the faces it hands out from its query-interface:
//! `AutomatonInterface` (IIDs 1 and 0xa9b40f05), `OccupantInterface` (0x26bb767e), `Serializable`
//! (0xe4fda3d4) and `MessageTarget2Interface` (0x452294aa). It also answers the class ids of each class
//! in the chain (traffic automaton 0x8b99ee7c, vehicle 0x896e714a, and the leaf's own CLSID), which
//! serve the port's class traits via the crate's static-cast convention,
//! `framework::qi::<dyn FooClass>(obj, CLSID)`.
//! A leaf is `pub struct FooCom { pub c: Foo, me: Weak<Self> }`, built by `Rc::new_cyclic`.
//! Its vtables are reproduced in layers:
//! - [`AutomatonSlots`]: one `slot_*` per `AutomatonInterface` slot, plus Write/Read/GetCLSID
//!   and `DoMessage`. The defaults are the base automaton's entries; a leaf's `impl AutomatonSlots`
//!   overrides only the slots whose target differs in its own vtable. [`automaton_iface!`] makes
//!   `impl AutomatonInterface` from it.
//! - [`automaton_occupant!`]: the `OccupantInterface` face over the automaton's occupant, with thunks of
//!   Init/Shutdown/GetPosition/SetPosition/GetBoundingBox to the automaton's slots
//!   (identical in every automaton).
//! - [`automaton_com!`]: `Object` (`query_rc`), `Serializable` and `MessageTarget2Interface`.
//! - The class traits (`AutomatonClass` and the derived ones) are the slots that follow `DoMessage`.
//!   For vehicles, [`VehicleSlots`] carries the class slots the vehicle base overrides that a subclass
//!   may override again (defaults = the vehicle base's). [`vehicle_classes!`] writes the
//!   `AutomatonClass` / `TrafficAutomatonClass` / `VehicleClass` impls, taking extra methods
//!   for slots only the subclass overrides (`automaton { .. } traffic { .. } vehicle { .. }`).
//!   The `ISCPropertyHolder` face is not a query-interface answer of these classes. It is reached
//!   through the occupant's `AsPropertyHolder` method, which the occupant face forwards.
//!   AddRef/Release map to the `Rc` count in the port.
//!   The other automata follow the same pattern.

#![allow(clippy::too_many_arguments)]

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::MessageRef;
use framework::string::EngineString;

use crate::aircraft::{Aircraft, AircraftClass, CLSID_AIRCRAFT};
use crate::airplane::{Airplane, AirplaneClass, CLSID_AIRPLANE};
use crate::ambulance::{Ambulance, AmbulanceClass, CLSID_AMBULANCE};
use crate::automata::{AutomataStatePlayerDrive, Automaton, AutomatonClass};
use crate::blimp::{Blimp, BlimpClass};
use crate::bus::{Bus, BusClass, CLSID_BUS};
use crate::carjacked_vehicle::{CLSID_CARJACKED_VEHICLE, CarjackedVehicle, CarjackedVehicleClass};
use crate::emergency_vehicle::{EmergencyVehicle, EmergencyVehicleClass};
use crate::fire_truck::{CLSID_FIRE_TRUCK, FireTruck, FireTruckClass};
use crate::getaway_van::{CLSID_GETAWAY_VAN, GetawayVan, GetawayVanClass};
use crate::helicopter::{CLSID_HELICOPTER, Helicopter, HelicopterClass};
use crate::mass_transit_train::{CLSID_MASS_TRANSIT_TRAIN, MassTransitTrain, MassTransitTrainClass};
use crate::mayor_limo::{CLSID_MAYOR_LIMO, MayorLimo, MayorLimoClass};
use crate::patrol_car::{CLSID_PATROL_CAR, PatrolCar, PatrolCarClass};
use crate::pedestrian::{
    CLSID_PEDESTRIAN, CLSID_PEDESTRIAN_ONE_SHOT, Pedestrian, PedestrianClass, PedestrianOneShot, PedestrianOneShotClass,
};
use crate::riot_police::{CLSID_RIOT_POLICE, RiotPolice, RiotPoliceClass};
use crate::sim_fire_crew::FireCrewTruck;
use crate::sim_fire_crew::{CLSID_SIM_FIRE_CREW, SimFireCrew, SimFireCrewClass};
use crate::tank::{CLSID_TANK, Tank, TankClass};
use crate::traffic_automata::{
    IID_TRAFFIC_AUTOMATON, TrafficAutomataManagerOps, TrafficAutomaton, TrafficAutomatonClass,
};
use crate::trailer_vehicle::{CLSID_TRAILER_VEHICLE, TrailerVehicle, TrailerVehicleClass};
use crate::train::{CLSID_TRAIN, CLSID_TRAIN_CAR, Train, TrainCar, TrainCarClass, TrainClass};
use crate::vehicle::{IID_VEHICLE, Vehicle, VehicleClass};
use crate::watercraft::{CLSID_WATERCRAFT, Watercraft, WatercraftClass};

/// Second IID that answers the `AutomatonInterface` face, besides 1.
pub const IID_AUTOMATON_QI: u32 = 0xa9b4_0f05;
/// The `OccupantInterface` face.
pub const IID_OCCUPANT_QI: u32 = 0x26bb_767e;
/// The `Serializable` face.
pub const IID_IGZ_SERIALIZABLE_QI: u32 = 0xe4fd_a3d4;
/// The `MessageTarget2Interface` face.
pub const IID_IGZ_MESSAGE_TARGET2_QI: u32 = 0x4522_94aa;

// The automaton classes' own interface lookup IIDs (each class answers its CLSID with `this` as
// the class, the C pattern of docs/ARCHITECTURE.md "Type-safe seams"): the faces automaton_com!
// lists.
framework::interface_id!(
    dyn VehicleClass = IID_VEHICLE;
    dyn TrafficAutomatonClass = IID_TRAFFIC_AUTOMATON;
    dyn FireTruckClass = CLSID_FIRE_TRUCK;
    dyn PatrolCarClass = CLSID_PATROL_CAR;
    dyn AmbulanceClass = CLSID_AMBULANCE;
    dyn TrailerVehicleClass = CLSID_TRAILER_VEHICLE;
    dyn GetawayVanClass = CLSID_GETAWAY_VAN;
    dyn BusClass = CLSID_BUS;
    dyn CarjackedVehicleClass = CLSID_CARJACKED_VEHICLE;
    dyn TankClass = CLSID_TANK;
    dyn MayorLimoClass = CLSID_MAYOR_LIMO;
    dyn TrainCarClass = CLSID_TRAIN_CAR;
    dyn TrainClass = CLSID_TRAIN;
    dyn MassTransitTrainClass = CLSID_MASS_TRANSIT_TRAIN;
    dyn PedestrianClass = CLSID_PEDESTRIAN;
    dyn PedestrianOneShotClass = CLSID_PEDESTRIAN_ONE_SHOT;
    dyn SimFireCrewClass = CLSID_SIM_FIRE_CREW;
    dyn RiotPoliceClass = CLSID_RIOT_POLICE;
    dyn AircraftClass = CLSID_AIRCRAFT;
    dyn HelicopterClass = CLSID_HELICOPTER;
    dyn AirplaneClass = CLSID_AIRPLANE;
    dyn WatercraftClass = CLSID_WATERCRAFT;
);

/// The typed views of an automaton: one accessor per class of the automaton family. A leaf answers
/// the classes of its own chain (a bus is a bus, a vehicle and a traffic automaton) with a handle to
/// itself, and None for every other class. [`automaton_com!`] writes the answers from the leaf's
/// class list.
pub trait AutomatonKinds {
    /// This automaton as a road or rail vehicle, or None when it is not one.
    fn as_vehicle(&self) -> Option<Rc<dyn VehicleClass>> {
        None
    }
    /// This automaton as a traffic automaton (a vehicle or a pedestrian), or None when it is not one.
    fn as_traffic_automaton(&self) -> Option<Rc<dyn TrafficAutomatonClass>> {
        None
    }
    /// This automaton as a fire truck, or None when it is not one.
    fn as_fire_truck(&self) -> Option<Rc<dyn FireTruckClass>> {
        None
    }
    /// This automaton as a police patrol car, or None when it is not one.
    fn as_patrol_car(&self) -> Option<Rc<dyn PatrolCarClass>> {
        None
    }
    /// This automaton as an ambulance, or None when it is not one.
    fn as_ambulance(&self) -> Option<Rc<dyn AmbulanceClass>> {
        None
    }
    /// This automaton as a vehicle that pulls trailers, or None when it is not one.
    fn as_trailer_vehicle(&self) -> Option<Rc<dyn TrailerVehicleClass>> {
        None
    }
    /// This automaton as a getaway van, or None when it is not one.
    fn as_getaway_van(&self) -> Option<Rc<dyn GetawayVanClass>> {
        None
    }
    /// This automaton as a bus, or None when it is not one.
    fn as_bus(&self) -> Option<Rc<dyn BusClass>> {
        None
    }
    /// This automaton as a carjacked vehicle, or None when it is not one.
    fn as_carjacked_vehicle(&self) -> Option<Rc<dyn CarjackedVehicleClass>> {
        None
    }
    /// This automaton as a tank, or None when it is not one.
    fn as_tank(&self) -> Option<Rc<dyn TankClass>> {
        None
    }
    /// This automaton as the mayor's limousine, or None when it is not one.
    fn as_mayor_limo(&self) -> Option<Rc<dyn MayorLimoClass>> {
        None
    }
    /// This automaton as a train car (a train is one too), or None when it is not one.
    fn as_train_car(&self) -> Option<Rc<dyn TrainCarClass>> {
        None
    }
    /// This automaton as a train, or None when it is not one.
    fn as_train(&self) -> Option<Rc<dyn TrainClass>> {
        None
    }
    /// This automaton as a mass-transit train, or None when it is not one.
    fn as_mass_transit_train(&self) -> Option<Rc<dyn MassTransitTrainClass>> {
        None
    }
    /// This automaton as a pedestrian, or None when it is not one.
    fn as_pedestrian(&self) -> Option<Rc<dyn PedestrianClass>> {
        None
    }
    /// This automaton as a one-shot pedestrian, or None when it is not one.
    fn as_pedestrian_one_shot(&self) -> Option<Rc<dyn PedestrianOneShotClass>> {
        None
    }
    /// This automaton as a fire crew member, or None when it is not one.
    fn as_sim_fire_crew(&self) -> Option<Rc<dyn SimFireCrewClass>> {
        None
    }
    /// This automaton as a riot police officer, or None when it is not one.
    fn as_riot_police(&self) -> Option<Rc<dyn RiotPoliceClass>> {
        None
    }
    /// This automaton as an aircraft, or None when it is not one.
    fn as_aircraft(&self) -> Option<Rc<dyn AircraftClass>> {
        None
    }
    /// This automaton as a helicopter, or None when it is not one.
    fn as_helicopter(&self) -> Option<Rc<dyn HelicopterClass>> {
        None
    }
    /// This automaton as an airplane, or None when it is not one.
    fn as_airplane(&self) -> Option<Rc<dyn AirplaneClass>> {
        None
    }
    /// This automaton as a watercraft, or None when it is not one.
    fn as_watercraft(&self) -> Option<Rc<dyn WatercraftClass>> {
        None
    }
}

/// The resource key of `new Foo(0, PersistResourceKey())` (all zero).
fn zero_key() -> PersistResourceKey {
    PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }
}

/// Builds the vehicle base through the chain of automaton, traffic automaton and vehicle construction, with the manager null and the key zero.
pub fn new_vehicle_base() -> Vehicle {
    Vehicle::new(TrafficAutomaton::new(Automaton::new(None, zero_key())))
}

/// The slots of an automaton's AutomatonInterface vtable (see the module doc). Defaults: Automaton.
pub trait AutomatonSlots: AutomatonClass {
    /// `Init()`.
    fn slot_init(&self) -> bool {
        self.automaton().init(self.as_class())
    }
    /// `Shutdown()`.
    fn slot_shutdown(&self) -> bool {
        self.automaton().shutdown(self.as_class())
    }
    /// `GetPosition(float*)`.
    fn slot_get_position(&self, out_position: &mut [f32; 3]) {
        self.automaton().get_position(out_position);
    }
    /// `SetPosition(float const*)`.
    fn slot_set_position(&self, position: &[f32; 3]) {
        self.automaton().set_position(self.as_class(), position);
    }
    /// `SetVisible(bool)`.
    fn slot_set_visible(&self, visible: bool) {
        self.automaton().set_visible(self.as_class(), visible);
    }
    /// `SetDestination(float const*)`.
    fn slot_set_destination(&self, destination: &[f32; 3]) {
        self.automaton().set_destination(destination);
    }
    /// `GetDestination(float*)`.
    fn slot_get_destination(&self, out_destination: &mut [f32; 3]) {
        self.automaton().get_destination(out_destination);
    }
    /// `GetTransform(Transform&)`.
    fn slot_get_transform(&self, out_transform: &mut Transform) -> bool {
        self.automaton().get_transform(out_transform)
    }
    /// `Remove(bool)`.
    fn slot_remove(&self, immediate: bool) {
        self.automaton().remove(self.as_class(), immediate);
    }
    /// `SetOrientation(float const*)`.
    fn slot_set_orientation(&self, orientation: &[f32; 3]) {
        self.automaton().set_orientation(self.as_class(), orientation);
    }
    /// `GetOrientation(float*)`.
    fn slot_get_orientation(&self, out_orientation: &mut [f32; 3]) -> bool {
        self.automaton().get_orientation(out_orientation)
    }
    /// `MoveTo(float const*, float const*)`.
    fn slot_move_to(&self, start: Option<&[f32; 3]>, end: Option<&[f32; 3]>) -> bool {
        self.automaton().move_to(self.as_class(), start, end)
    }
    /// `GetRadius() const`.
    fn slot_get_radius(&self) -> f32 {
        self.automaton().get_radius()
    }
    /// `GetDisabled() const`.
    fn slot_get_disabled(&self) -> bool {
        Automaton::get_disabled(self.as_class())
    }
    /// `PlayAnim(PersistResourceKey const&)`.
    fn slot_play_anim(&self, anim_key: &PersistResourceKey) -> bool {
        self.automaton().play_anim(self.as_class(), anim_key)
    }
    /// `PlayAnim(unsigned int)`.
    fn slot_play_anim_by_id(&self, anim_id: u32) -> bool {
        self.automaton().play_anim_by_id(self.as_class(), anim_id)
    }
    /// `PlayAnimByName(EngineString const&)`.
    fn slot_play_anim_by_name(&self, anim_name: &EngineString) -> bool {
        Automaton::play_anim_by_name(self.as_class(), anim_name)
    }
    /// `AttachAnim(key, ePlayMode, bool, float)`.
    fn slot_attach_anim(
        &self,
        key: &PersistResourceKey,
        play_mode: AnimInfo_ePlayMode,
        looping: bool,
        blend_time: f32,
    ) -> bool {
        self.automaton().attach_anim(self.as_class(), key, play_mode, looping, blend_time)
    }
    /// `GetCallNumber() const`.
    fn slot_get_call_number(&self) -> u16 {
        self.automaton().get_call_number()
    }
    /// `SetCallNumber(unsigned short)`.
    fn slot_set_call_number(&self, call_number: u16) {
        self.automaton().set_call_number(call_number);
    }
    /// `SetDispatchState(tDispatchState)`.
    fn slot_set_dispatch_state(&self, state: DispatchManagerDispatchState) {
        self.automaton().set_dispatch_state(state);
    }
    /// `GetDispatchState() const`.
    fn slot_get_dispatch_state(&self) -> DispatchManagerDispatchState {
        self.automaton().get_dispatch_state()
    }
    /// `GetDispatchInfoID() const`.
    fn slot_get_dispatch_info_id(&self) -> u32 {
        self.automaton().get_dispatch_info_id()
    }
    /// `SetDispatchInfoID(unsigned int)`.
    fn slot_set_dispatch_info_id(&self, info_id: u32) {
        self.automaton().set_dispatch_info_id(info_id);
    }
    /// `ReturnToSourceOccupant()`.
    fn slot_return_to_source_occupant(&self) {
        self.automaton().return_to_source_occupant();
    }
    /// `SetAutomataFlag(unsigned int, bool)`.
    fn slot_set_automata_flag(&self, index: u32, enabled: bool) {
        self.automaton().set_automata_flag(index, enabled);
    }
    /// `CheckAutomataFlag(unsigned int) const`.
    fn slot_check_automata_flag(&self, automata_flag: u32) -> bool {
        self.automaton().check_automata_flag(automata_flag)
    }
    /// `GetOpacity() const`.
    fn slot_get_opacity(&self) -> f32 {
        self.automaton().get_opacity()
    }
    /// `SetOpacity(float, float)`.
    fn slot_set_opacity(&self, start_opacity: f32, end_opacity: f32) {
        self.automaton().set_opacity(start_opacity, end_opacity);
    }
    /// `GetCurrentSpeed() const`.
    fn slot_get_current_speed(&self) -> f32 {
        self.automaton().get_current_speed()
    }
    /// `GetDefaultSpeed() const`.
    fn slot_get_default_speed(&self) -> f32 {
        self.automaton().get_default_speed()
    }
    /// `SetSpeed(float, float)`.
    fn slot_set_speed(&self, start_speed: f32, end_speed: f32) {
        self.automaton().set_speed(start_speed, end_speed);
    }
    /// `GetMaxSpeed() const`.
    fn slot_get_max_speed(&self) -> f32 {
        self.automaton().get_max_speed()
    }
    /// `GetActualSpeed() const`.
    fn slot_get_actual_speed(&self) -> f32 {
        self.automaton().get_actual_speed()
    }
    /// Adds a callback message target.
    fn slot_add_callback(&self, callback: Option<&Rc<dyn MessageTarget2Interface>>) {
        self.automaton().add_callback(callback);
    }
    /// Removes a callback message target.
    fn slot_remove_callback(&self, callback: Option<&Rc<dyn MessageTarget2Interface>>) {
        self.automaton().remove_callback(callback);
    }
    /// Adds a registered effect.
    fn slot_add_reg_effect(&self, name: &EngineString, effect: &EngineString) {
        self.automaton().add_reg_effect(name, effect);
    }
    /// Finds a registered effect by name.
    fn slot_find_reg_effect(&self, name: &EngineString) -> Option<Rc<dyn VisualEffectInterface>> {
        self.automaton().find_reg_effect(name)
    }
    /// Removes a registered effect by name.
    fn slot_remove_reg_effect(&self, name: &EngineString) {
        self.automaton().remove_reg_effect(name);
    }
    /// Starts named effects using a transition type; returns a bool.
    fn slot_start_named_effects(
        &self,
        name: &EngineString,
        transition_type: VisualEffectTransitionType,
        restart: bool,
    ) -> bool {
        self.automaton().start_named_effects(name, transition_type, restart)
    }
    /// Stops named effects using a transition type; returns a bool.
    fn slot_stop_named_effects(&self, name: &EngineString, transition_type: VisualEffectTransitionType) -> bool {
        self.automaton().stop_named_effects(self.as_class(), name, transition_type)
    }
    /// Toggles named effects using a transition type; returns a bool.
    fn slot_toggle_named_effects(
        &self,
        name: &EngineString,
        transition_type: VisualEffectTransitionType,
        enable: bool,
    ) -> bool {
        self.automaton().toggle_named_effects(self.as_class(), name, transition_type, enable)
    }
    /// Recreates named effects using a transition type; returns a bool.
    fn slot_recreate_named_effects(
        &self,
        name: &EngineString,
        transition_type: VisualEffectTransitionType,
        force: bool,
    ) -> bool {
        self.automaton().recreate_named_effects(self.as_class(), name, transition_type, force)
    }
    /// Returns the leader automaton, if any.
    fn slot_get_leader(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.automaton().get_leader()
    }
    /// Sets the leader automaton, which may be none.
    fn slot_set_leader(&self, leader: Option<&Rc<dyn AutomatonInterface>>) {
        self.automaton().set_leader(leader);
    }
    /// Finds the automaton driving this one, if any.
    fn slot_find_driving_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        Automaton::find_driving_automaton(self.as_class())
    }
    /// Sets the state.
    fn slot_set_state(
        &self,
        state_id: u32,
        controller: Option<&Rc<dyn AutomataControllerInterface>>,
        speed: f32,
        looping: bool,
        duration: u32,
        priority: u32,
        template: Option<&tBehaviorTemplate>,
    ) -> bool {
        Automaton::set_state(self.as_class(), state_id, controller, speed, looping, duration, priority, template)
    }
    /// Pushes a state onto the state stack.
    fn slot_push_state(
        &self,
        state_id: u32,
        controller: Option<&Rc<dyn AutomataControllerInterface>>,
        speed: f32,
        looping: bool,
        duration: u32,
        priority: u32,
        template: Option<&tBehaviorTemplate>,
    ) -> bool {
        Automaton::push_state(self.as_class(), state_id, controller, speed, looping, duration, priority, template)
    }
    /// Pops the current state; returns a bool.
    fn slot_pop_state(&self) -> bool {
        Automaton::pop_state(self.as_class())
    }
    /// Sets the behavior from a template and controller; returns a bool.
    fn slot_set_behavior(
        &self,
        template: Option<&tBehaviorTemplate>,
        controller: Option<&Rc<dyn AutomataControllerInterface>>,
    ) -> bool {
        Automaton::set_behavior(self.as_class(), template, controller)
    }
    /// Pushes a behavior from a template and controller; returns a bool.
    fn slot_push_behavior(
        &self,
        template: Option<&tBehaviorTemplate>,
        controller: Option<&Rc<dyn AutomataControllerInterface>>,
    ) -> bool {
        Automaton::push_behavior(self.as_class(), template, controller)
    }
    /// Returns the current state.
    fn slot_get_state(&self) -> Option<Rc<RefCell<tAutomataState>>> {
        self.automaton().get_state()
    }
    /// Finds a state by its id.
    fn slot_find_state(&self, id: u32) -> Option<Rc<RefCell<tAutomataState>>> {
        self.automaton().find_state(id)
    }
    /// Returns the state preceding the given one.
    fn slot_prev_state(&self, state: Option<&tAutomataState>) -> Option<Rc<RefCell<tAutomataState>>> {
        self.automaton().prev_state(state)
    }
    /// Returns the current behavior id.
    fn slot_get_behavior(&self) -> u32 {
        self.automaton().get_behavior()
    }
    /// Handles a player drive command; returns a bool.
    fn slot_handle_player_drive_command(&self, command: Automaton_ePlayerDriveCommand, is_active: bool) -> bool {
        Automaton::handle_player_drive_command(self.as_class(), command, is_active)
    }
    /// Starts the sound effect with the given id; returns a bool.
    fn slot_start_sfx(&self, id: u32) -> bool {
        self.automaton().start_sfx(self.as_class(), id)
    }
    /// Stops the sound effect with the given id; returns a bool.
    fn slot_stop_sfx(&self, id: u32) -> bool {
        self.automaton().stop_sfx(self.as_class(), id)
    }
    /// Returns the priority.
    fn slot_get_priority(&self) -> u8 {
        self.automaton().get_priority()
    }
    /// Sets the priority.
    fn slot_set_priority(&self, priority: u8) {
        self.automaton().set_priority(priority);
    }
    /// Handles a collision with another automaton at a position; returns a bool.
    fn slot_handle_collision(&self, other: Option<&Rc<dyn AutomatonInterface>>, position: &Vector3) -> bool {
        self.automaton().handle_collision(other, position)
    }
    /// Writes the collision position into the given vector.
    fn slot_get_collide_position(&self, out_position: &mut Vector3) {
        self.automaton().get_collide_position(out_position);
    }
    /// Returns the id of the automata group, or 0 when there is none. The av_iface slot is a u32, so the group's template is reached through the class slot `get_automata_group_template` instead.
    fn slot_get_automata_group(&self) -> u32 {
        self.automaton().get_automata_group().map_or(0, |g| g.group_id.get())
    }
    /// Registers this automaton in the in-game data registry.
    fn slot_register_in_game_data_registry(&self) {
        Automaton::register_in_game_data_registry(self.as_class());
    }
    /// Unregisters this automaton from the in-game data registry.
    fn slot_unregister_in_game_data_registry(&self) {
        Automaton::unregister_in_game_data_registry(self.as_class());
    }
    /// Writes the automaton to the output stream; returns a bool.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        self.automaton().write(self.as_class(), os)
    }
    /// Reads the automaton from the input stream; returns a bool.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        self.automaton().read(self.as_class(), is)
    }
    /// `GetCLSID()` const, pure virtual in Automaton's vtable: every leaf answers it.
    fn slot_get_gzclsid(&self) -> u32;
    /// Handles a message; also serves as slot 3 of the message-target interface.
    fn slot_do_message(&self, msg: &MessageRef) -> bool {
        self.automaton().do_message(self.as_class(), msg)
    }
}

/// `impl AutomatonInterface for $t`: every slot forwards to `<$t as AutomatonSlots>::slot_*`; `AsOccupant` (slots 5/6) gives the leaf as `OccupantInterface`.
macro_rules! automaton_iface {
    ($t:ty) => {
        impl ::av_iface::AutomatonInterface for $t {
            fn as_serializable(&self) -> Option<Rc<dyn ::av_iface::Serializable>> {
                $crate::automata::AutomatonClass::me_serializable(self)
            }
            fn as_occupant_const(&self) -> Option<::std::rc::Rc<dyn ::av_iface::OccupantInterface>> {
                self.me.upgrade().map(|m| m as ::std::rc::Rc<dyn ::av_iface::OccupantInterface>)
            }
            fn as_occupant(&self) -> Option<::std::rc::Rc<dyn ::av_iface::OccupantInterface>> {
                self.me.upgrade().map(|m| m as ::std::rc::Rc<dyn ::av_iface::OccupantInterface>)
            }
            fn init(&self) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_init(self)
            }
            fn shutdown(&self) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_shutdown(self)
            }
            fn get_position(&self, out_position: &mut [f32; 3]) {
                $crate::automata_leaves::AutomatonSlots::slot_get_position(self, out_position)
            }
            fn set_position(&self, position: &[f32; 3]) {
                $crate::automata_leaves::AutomatonSlots::slot_set_position(self, position)
            }
            fn set_visible(&self, visible: bool) {
                $crate::automata_leaves::AutomatonSlots::slot_set_visible(self, visible)
            }
            fn set_destination(&self, destination: &[f32; 3]) {
                $crate::automata_leaves::AutomatonSlots::slot_set_destination(self, destination)
            }
            fn get_destination(&self, out_destination: &mut [f32; 3]) {
                $crate::automata_leaves::AutomatonSlots::slot_get_destination(self, out_destination)
            }
            fn get_transform(&self, out_transform: &mut Transform) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_get_transform(self, out_transform)
            }
            fn remove(&self, immediate: bool) {
                $crate::automata_leaves::AutomatonSlots::slot_remove(self, immediate)
            }
            fn set_orientation(&self, orientation: &[f32; 3]) {
                $crate::automata_leaves::AutomatonSlots::slot_set_orientation(self, orientation)
            }
            fn get_orientation(&self, out_orientation: &mut [f32; 3]) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_get_orientation(self, out_orientation)
            }
            fn move_to(&self, start: Option<&[f32; 3]>, end: Option<&[f32; 3]>) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_move_to(self, start, end)
            }
            fn get_radius(&self) -> f32 {
                $crate::automata_leaves::AutomatonSlots::slot_get_radius(self)
            }
            fn get_disabled(&self) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_get_disabled(self)
            }
            fn play_anim(&self, anim_key: &PersistResourceKey) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_play_anim(self, anim_key)
            }
            fn play_anim_by_id(&self, anim_id: u32) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_play_anim_by_id(self, anim_id)
            }
            fn play_anim_by_name(&self, anim_name: &EngineString) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_play_anim_by_name(self, anim_name)
            }
            fn attach_anim(
                &self,
                key: &PersistResourceKey,
                play_mode: AnimInfo_ePlayMode,
                looping: bool,
                blend_time: f32,
            ) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_attach_anim(self, key, play_mode, looping, blend_time)
            }
            fn get_call_number(&self) -> u16 {
                $crate::automata_leaves::AutomatonSlots::slot_get_call_number(self)
            }
            fn set_call_number(&self, call_number: u16) {
                $crate::automata_leaves::AutomatonSlots::slot_set_call_number(self, call_number)
            }
            fn set_dispatch_state(&self, dispatch_state: DispatchManagerDispatchState) {
                $crate::automata_leaves::AutomatonSlots::slot_set_dispatch_state(self, dispatch_state)
            }
            fn get_dispatch_state(&self) -> DispatchManagerDispatchState {
                $crate::automata_leaves::AutomatonSlots::slot_get_dispatch_state(self)
            }
            fn get_dispatch_info_id(&self) -> u32 {
                $crate::automata_leaves::AutomatonSlots::slot_get_dispatch_info_id(self)
            }
            fn set_dispatch_info_id(&self, info_id: u32) {
                $crate::automata_leaves::AutomatonSlots::slot_set_dispatch_info_id(self, info_id)
            }
            fn return_to_source_occupant(&self) {
                $crate::automata_leaves::AutomatonSlots::slot_return_to_source_occupant(self)
            }
            fn set_automata_flag(&self, index: u32, enabled: bool) {
                $crate::automata_leaves::AutomatonSlots::slot_set_automata_flag(self, index, enabled)
            }
            fn check_automata_flag(&self, index: u32) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_check_automata_flag(self, index)
            }
            fn get_opacity(&self) -> f32 {
                $crate::automata_leaves::AutomatonSlots::slot_get_opacity(self)
            }
            fn set_opacity(&self, start_opacity: f32, end_opacity: f32) {
                $crate::automata_leaves::AutomatonSlots::slot_set_opacity(self, start_opacity, end_opacity)
            }
            fn get_current_speed(&self) -> f32 {
                $crate::automata_leaves::AutomatonSlots::slot_get_current_speed(self)
            }
            fn get_default_speed(&self) -> f32 {
                $crate::automata_leaves::AutomatonSlots::slot_get_default_speed(self)
            }
            fn set_speed(&self, start_speed: f32, end_speed: f32) {
                $crate::automata_leaves::AutomatonSlots::slot_set_speed(self, start_speed, end_speed)
            }
            fn get_max_speed(&self) -> f32 {
                $crate::automata_leaves::AutomatonSlots::slot_get_max_speed(self)
            }
            fn get_actual_speed(&self) -> f32 {
                $crate::automata_leaves::AutomatonSlots::slot_get_actual_speed(self)
            }
            fn add_callback(&self, callback: Option<&Rc<dyn MessageTarget2Interface>>) {
                $crate::automata_leaves::AutomatonSlots::slot_add_callback(self, callback)
            }
            fn remove_callback(&self, callback: Option<&Rc<dyn MessageTarget2Interface>>) {
                $crate::automata_leaves::AutomatonSlots::slot_remove_callback(self, callback)
            }
            fn add_reg_effect(&self, name: &EngineString, effect: &EngineString) {
                $crate::automata_leaves::AutomatonSlots::slot_add_reg_effect(self, name, effect)
            }
            fn find_reg_effect(&self, name: &EngineString) -> Option<Rc<dyn VisualEffectInterface>> {
                $crate::automata_leaves::AutomatonSlots::slot_find_reg_effect(self, name)
            }
            fn remove_reg_effect(&self, name: &EngineString) {
                $crate::automata_leaves::AutomatonSlots::slot_remove_reg_effect(self, name)
            }
            fn start_named_effects(
                &self,
                name: &EngineString,
                transition_type: VisualEffectTransitionType,
                restart: bool,
            ) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_start_named_effects(self, name, transition_type, restart)
            }
            fn stop_named_effects(&self, name: &EngineString, transition_type: VisualEffectTransitionType) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_stop_named_effects(self, name, transition_type)
            }
            fn toggle_named_effects(
                &self,
                name: &EngineString,
                transition_type: VisualEffectTransitionType,
                enable: bool,
            ) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_toggle_named_effects(self, name, transition_type, enable)
            }
            fn recreate_named_effects(
                &self,
                name: &EngineString,
                transition_type: VisualEffectTransitionType,
                force: bool,
            ) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_recreate_named_effects(self, name, transition_type, force)
            }
            fn get_leader(&self) -> Option<Rc<dyn AutomatonInterface>> {
                $crate::automata_leaves::AutomatonSlots::slot_get_leader(self)
            }
            fn set_leader(&self, leader: Option<&Rc<dyn AutomatonInterface>>) {
                $crate::automata_leaves::AutomatonSlots::slot_set_leader(self, leader)
            }
            fn find_driving_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
                $crate::automata_leaves::AutomatonSlots::slot_find_driving_automaton(self)
            }
            fn set_state(
                &self,
                state: u32,
                automata_controller: Option<&Rc<dyn AutomataControllerInterface>>,
                speed: f32,
                reset: bool,
                extra_state: u32,
                extra_param: u32,
                behavior_template: Option<&tBehaviorTemplate>,
            ) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_set_state(
                    self,
                    state,
                    automata_controller,
                    speed,
                    reset,
                    extra_state,
                    extra_param,
                    behavior_template,
                )
            }
            fn push_state(
                &self,
                state: u32,
                automata_controller: Option<&Rc<dyn AutomataControllerInterface>>,
                speed: f32,
                reset: bool,
                extra_state: u32,
                extra_param: u32,
                behavior_template: Option<&tBehaviorTemplate>,
            ) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_push_state(
                    self,
                    state,
                    automata_controller,
                    speed,
                    reset,
                    extra_state,
                    extra_param,
                    behavior_template,
                )
            }
            fn pop_state(&self) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_pop_state(self)
            }
            fn set_behavior(
                &self,
                behavior_template: Option<&tBehaviorTemplate>,
                automata_controller: Option<&Rc<dyn AutomataControllerInterface>>,
            ) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_set_behavior(self, behavior_template, automata_controller)
            }
            fn push_behavior(
                &self,
                behavior_template: Option<&tBehaviorTemplate>,
                automata_controller: Option<&Rc<dyn AutomataControllerInterface>>,
            ) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_push_behavior(
                    self,
                    behavior_template,
                    automata_controller,
                )
            }
            fn get_state(&self) -> Option<Rc<RefCell<tAutomataState>>> {
                $crate::automata_leaves::AutomatonSlots::slot_get_state(self)
            }
            fn find_state(&self, value: u32) -> Option<Rc<RefCell<tAutomataState>>> {
                $crate::automata_leaves::AutomatonSlots::slot_find_state(self, value)
            }
            fn prev_state(&self, automata_state: Option<&tAutomataState>) -> Option<Rc<RefCell<tAutomataState>>> {
                $crate::automata_leaves::AutomatonSlots::slot_prev_state(self, automata_state)
            }
            fn get_behavior(&self) -> u32 {
                $crate::automata_leaves::AutomatonSlots::slot_get_behavior(self)
            }
            fn handle_player_drive_command(&self, command: Automaton_ePlayerDriveCommand, handled: bool) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_handle_player_drive_command(self, command, handled)
            }
            fn start_sfx(&self, id: u32) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_start_sfx(self, id)
            }
            fn stop_sfx(&self, id: u32) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_stop_sfx(self, id)
            }
            fn get_priority(&self) -> u8 {
                $crate::automata_leaves::AutomatonSlots::slot_get_priority(self)
            }
            fn set_priority(&self, priority: u8) {
                $crate::automata_leaves::AutomatonSlots::slot_set_priority(self, priority)
            }
            fn handle_collision(&self, other: Option<&Rc<dyn AutomatonInterface>>, position: &Vector3) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_handle_collision(self, other, position)
            }
            fn get_collide_position(&self, out_position: &mut Vector3) {
                $crate::automata_leaves::AutomatonSlots::slot_get_collide_position(self, out_position)
            }
            fn get_automata_group(&self) -> u32 {
                $crate::automata_leaves::AutomatonSlots::slot_get_automata_group(self)
            }
            fn register_in_game_data_registry(&self) {
                $crate::automata_leaves::AutomatonSlots::slot_register_in_game_data_registry(self)
            }
            fn unregister_in_game_data_registry(&self) {
                $crate::automata_leaves::AutomatonSlots::slot_unregister_in_game_data_registry(self)
            }
        }
    };
}

/// `impl OccupantInterface for $t`: the occupant view shared by every automaton, except Init/Shutdown (slots 3/4), which are non-virtual thunks, GetPosition/SetPosition (slots 7/8) and `GetBoundingBox`, which are overridden.
macro_rules! automaton_occupant {
    ($t:ty) => {
        impl ::av_iface::OccupantInterface for $t {
            fn as_automaton(&self) -> Option<::std::rc::Rc<dyn ::av_iface::AutomatonInterface>> {
                self.me.upgrade().map(|m| m as ::std::rc::Rc<dyn ::av_iface::AutomatonInterface>)
            }
            // Occupant messages carry `this`: the self handle, as `AsOccupant` gives it, rather than the trait default's `&self` query.
            fn self_occupant(&self) -> Option<::std::rc::Rc<dyn ::av_iface::OccupantInterface>> {
                self.me.upgrade().map(|m| m as ::std::rc::Rc<dyn ::av_iface::OccupantInterface>)
            }
            fn init(&self) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_init(self)
            }
            fn shutdown(&self) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_shutdown(self)
            }
            fn is_initialized(&self) -> bool {
                self.automaton().occ.is_initialized()
            }
            fn as_property_holder(&self) -> Option<::std::rc::Rc<dyn ::av_iface::PropertyHolderInterface>> {
                self.automaton().occ.as_property_holder()
            }
            fn get_type(&self) -> u32 {
                self.automaton().occ.get_type()
            }
            fn get_position(&self, out_position: &mut [f32; 3]) {
                $crate::automata_leaves::AutomatonSlots::slot_get_position(self, out_position)
            }
            fn set_position(&self, position: &[f32; 3]) {
                $crate::automata_leaves::AutomatonSlots::slot_set_position(self, position)
            }
            fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
                self.automaton().get_bounding_box(out_min, out_max)
            }
            fn get_bounding_city_cells(&self, out_rect: &mut ::av_iface::GridRect<i32>) {
                self.automaton().occ.get_bounding_city_cells(self, out_rect)
            }
            fn set_removal_flags(&self, removal_flags: i32) {
                self.automaton().occ.set_removal_flags(removal_flags)
            }
            fn unset_removal_flags(&self, removal_flags: i32) {
                self.automaton().occ.unset_removal_flags(removal_flags)
            }
            fn can_remove(&self, remove: i32) -> bool {
                self.automaton().occ.can_remove(remove)
            }
            fn post_occupant_message(&self, msg_type: u32, msg_data: u32) {
                self.automaton().occ.post_occupant_message(self, msg_type, msg_data)
            }
            fn get_highlight(&self) -> i32 {
                self.automaton().occ.get_highlight()
            }
            fn set_highlight(&self, highlight: i32, highlight_flag: bool) {
                self.automaton().occ.set_highlight(self, highlight, highlight_flag)
            }
            fn set_visibility(&self, visible: bool, enabled: bool) {
                self.automaton().occ.set_visibility(self, visible, enabled)
            }
            fn get_placeable_object(&self) -> Option<::std::rc::Rc<dyn ::av_iface::PlaceableObject3DInterface>> {
                self.automaton().occ.get_placeable_object()
            }
            fn get_or_create_placeable_object(
                &self,
            ) -> Option<::std::rc::Rc<dyn ::av_iface::PlaceableObject3DInterface>> {
                self.automaton().occ.get_or_create_placeable_object()
            }
            fn set_placeable_object(
                &self,
                placeable_object: Option<&::std::rc::Rc<dyn ::av_iface::PlaceableObject3DInterface>>,
            ) {
                self.automaton().occ.set_placeable_object(placeable_object)
            }
            fn is_occupant_group(&self, group: u32) -> bool {
                self.automaton().occ.is_occupant_group(self, group)
            }
            fn add_occupant_group(&self, group: u32) {
                self.automaton().occ.add_occupant_group(self, group)
            }
            fn get_occupant_groups(&self, out_groups: &mut ::std::collections::BTreeSet<u32>) -> bool {
                self.automaton().occ.get_occupant_groups(self, out_groups)
            }
            fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool {
                self.automaton().occ.get_occupant_manager_b_box(out_box)
            }
            fn set_occupant_manager_b_box(&self, box_values: &[u8; 4]) {
                self.automaton().occ.set_occupant_manager_b_box(box_values)
            }
            fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool {
                self.automaton().occ.get_lot_tag(out_lot_tag)
            }
            fn set_lot_tag(&self, lot_tag: u32) {
                self.automaton().occ.set_lot_tag(lot_tag)
            }
            fn set_flag(&self, flag_bits: u32) {
                self.automaton().occ.set_flag(self, flag_bits)
            }
            fn set_all_flags(&self, all_flags: u32) {
                self.automaton().occ.set_all_flags(all_flags)
            }
            fn clear_flag(&self, flag_bits: u32) {
                self.automaton().occ.clear_flag(self, flag_bits)
            }
            fn is_flag_set(&self, flag_bits: u32) -> bool {
                self.automaton().occ.is_flag_set(flag_bits)
            }
            fn get_flags(&self) -> u32 {
                self.automaton().occ.get_flags()
            }
            fn creation_serial(&self) -> u64 {
                self.automaton().occ.creation_serial()
            }
        }
    };
}

/// Implements `Object`, the serializable face and the message-target face of an automaton leaf `$t` (field `me: Weak<Self>`). `query_rc` walks the interface lookup chain: each `$iid => $class` entry (the leaf's own class ID first, then the vehicle and traffic-automaton classes) answers via the class trait. Then the base automaton answers the automaton, occupant, serializable and message-target IDs, plus the port-only `IID_SC4_AUTOMATON_CLASS`.
macro_rules! automaton_com {
    ($t:ty, [$($iid:expr => $cls:path as $kind:ident),* $(,)?]) => {
        impl $crate::automata_leaves::AutomatonKinds for $t {
            $(
                fn $kind(&self) -> Option<Rc<dyn $cls>> {
                    self.me.upgrade().map(|me| me as Rc<dyn $cls>)
                }
            )*
        }
        impl Drop for $t {
            fn drop(&mut self) {
                $crate::automata::retire_automaton(self);
            }
        }
        impl ::av_iface::Object for $t {
            // Each `$iid => $cls` is the class's own face (its class ID, via the `gz_interface!` below), then the base automaton's query and the port-only class face. Legacy form (with `me`) remains for now: the class traits' `&self` methods (`me_automaton`, the managers' Init through `&dyn`) and the av-sim/av-networks callers still ask by reference.
            framework::interfaces! { $t {
                $(dyn $cls,)*
                dyn ::av_iface::Object,
                dyn ::av_iface::AutomatonInterface,
                dyn ::av_iface::OccupantInterface,
                dyn ::av_iface::Serializable,
                dyn ::framework::message2::MessageTarget2Interface,
                dyn $crate::automata::AutomatonClass,
            } }
        }
        impl ::av_iface::Serializable for $t {
            fn write(&self, os: &dyn ::av_iface::OStream) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_write(self, os)
            }
            fn read(&self, is: &dyn ::av_iface::IStream) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_read(self, is)
            }
            fn get_gzclsid(&self) -> u32 {
                $crate::automata_leaves::AutomatonSlots::slot_get_gzclsid(self)
            }
        }
        impl ::framework::message2::MessageTarget2Interface for $t {
            fn do_message(&self, msg: &::framework::message2::MessageRef) -> bool {
                $crate::automata_leaves::AutomatonSlots::slot_do_message(self, msg)
            }
        }
    };
}

/// Class slots past 76: the vehicle's overrides of the automaton and traffic-automaton slots, which a subclass may override again. Defaults are the vehicle's entries; [`vehicle_classes!`] sends the class traits' slots here.
pub trait VehicleSlots: VehicleClass {
    /// Animation tick: advances the vehicle's animation for the given tick count and time step.
    fn v_do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        Vehicle::do_animation_tick(self.as_vehicle_class(), ticks, dt)
    }
    /// Returns extra debug text describing the vehicle.
    fn v_get_debug_extra_text(&self) -> EngineString {
        Vehicle::get_debug_extra_text(self.as_vehicle_class())
    }
    /// Per-frame state tick: advances the vehicle's current state by the elapsed time.
    fn v_do_state_tick(&self, dt: f32) -> bool {
        Vehicle::do_state_tick(self.as_vehicle_class(), dt)
    }
    /// Runs when the vehicle enters a state.
    fn v_handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        Vehicle::handle_enter_state(self.as_vehicle_class(), Some(s));
    }
    /// Runs when the automaton exits a state; the state may be absent.
    fn v_handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
        TrafficAutomaton::handle_exit_state(self.as_traffic_class(), s);
    }
    /// Player-drive tick: advances the vehicle under player control by the elapsed time.
    fn v_do_player_drive_tick(&self, dt: f32) -> bool {
        Vehicle::do_player_drive_tick(self.as_vehicle_class(), dt)
    }
    /// Translates player drive commands into the given drive state's inputs over the elapsed time.
    fn v_translate_player_drive_commands(&self, s: &mut AutomataStatePlayerDrive, dt: f32) -> bool {
        Vehicle::translate_player_drive_commands(self.as_vehicle_class(), s, dt)
    }
    /// Collision tick: processes collisions for the elapsed time.
    fn v_do_collide_tick(&self, dt: f32) -> bool {
        Vehicle::do_collide_tick(self.as_vehicle_class(), dt)
    }
    /// Returns the vehicle's speed modifier.
    fn v_get_speed_modifier(&self) -> f32 {
        Vehicle::get_speed_modifier(self.as_vehicle_class())
    }
    /// Finds the automaton colliding with the vehicle within the given radius.
    fn v_get_colliding_automaton(&self, r: f32) -> Option<Rc<dyn AutomatonInterface>> {
        Vehicle::get_colliding_automaton(self.as_vehicle_class(), r)
    }
    /// Path tick: advances the vehicle along its path by the elapsed time.
    fn v_do_path_tick(&self, dt: f32) -> bool {
        Vehicle::do_path_tick(self.as_vehicle_class(), dt)
    }
    /// Starts a trip for the given network occupant and key, with a flag.
    fn v_start_trip(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, b: bool) -> bool {
        Vehicle::start_trip(self.as_vehicle_class(), occ, key, b)
    }
    /// The base implementation sends callback message 6 with argument 0; emergency vehicles override this.
    fn v_handle_dispatched(&self, _p: &Vector3, _occ: Option<Rc<dyn OccupantInterface>>) {
        TrafficAutomatonClass::send_callback_message(self, 6, 0);
    }
    /// Called when the vehicle's network occupant is removed. Emergency vehicles and train cars override it.
    fn v_handle_network_occupant_removed(&self) {
        Vehicle::handle_network_occupant_removed(self.as_vehicle_class());
    }
    /// Handles exit from the network; buses, trains and mass-transit trains override it.
    fn v_handle_exit_network(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        lot: Option<&Rc<dyn LotInterface>>,
        rect: &GridRect<i32>,
    ) -> bool {
        self.traffic().handle_exit_network(self.as_traffic_class(), occ, key, lot, rect)
    }
    /// Sets the vehicle's path from the occupant, key and path points, with a flag.
    fn v_set_path(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        b: bool,
    ) -> bool {
        Vehicle::set_path(self.as_vehicle_class(), occ, key, path, b)
    }
}

/// `AutomatonClass`, `TrafficAutomatonClass` and `VehicleClass` for the vehicle leaf `$t`, whose
/// Vehicle is `self.$path`: the Vehicle overrides (`VehicleSlots` or, when no subclass of
/// this sheet overrides them, the Vehicle body directly) plus the methods in the three blocks
/// (the slots only the subclass overrides).
macro_rules! vehicle_classes {
    ($t:ty, $($f:ident).+; automaton { $($a:item)* } traffic { $($tr:item)* } vehicle { $($v:item)* }) => {
        impl AutomatonClass for $t {
            fn automaton(&self) -> &Automaton {
                &self.$($f).+.base.base
            }
            fn as_class(&self) -> &dyn AutomatonClass {
                self
            }
            fn me_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
                self.me.upgrade().map(|m| m as Rc<dyn AutomatonInterface>)
            }
            fn me_serializable(&self) -> Option<Rc<dyn ::av_iface::Serializable>> {
                self.me.upgrade().map(|m| m as Rc<dyn ::av_iface::Serializable>)
            }
            fn me_message_target(&self) -> Option<::framework::message2::TargetRef> {
                self.me.upgrade().map(|m| m as ::framework::message2::TargetRef)
            }
            fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
                VehicleSlots::v_do_animation_tick(self, ticks, dt)
            }
            fn get_debug_extra_text(&self) -> EngineString {
                VehicleSlots::v_get_debug_extra_text(self)
            }
            fn do_state_tick(&self, dt: f32) -> bool {
                VehicleSlots::v_do_state_tick(self, dt)
            }
            fn handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
                VehicleSlots::v_handle_enter_state(self, s)
            }
            fn handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
                VehicleSlots::v_handle_exit_state(self, s)
            }
            fn do_player_drive_tick(&self, dt: f32) -> bool {
                VehicleSlots::v_do_player_drive_tick(self, dt)
            }
            fn translate_player_drive_commands(&self, s: &mut AutomataStatePlayerDrive, dt: f32) -> bool {
                VehicleSlots::v_translate_player_drive_commands(self, s, dt)
            }
            /// Bumped tick: advances the vehicle after it has been bumped, by the elapsed time.
            fn do_bumped_tick(&self, dt: f32) -> bool {
                Vehicle::do_bumped_tick(self, dt)
            }
            /// Collision tick: processes collisions for the elapsed time.
            fn do_collide_tick(&self, dt: f32) -> bool {
                VehicleSlots::v_do_collide_tick(self, dt)
            }
            /// Returns the vehicle's speed modifier.
            fn get_speed_modifier(&self) -> f32 {
                VehicleSlots::v_get_speed_modifier(self)
            }
            $($a)*
        }
        impl TrafficAutomatonClass for $t {
            fn traffic(&self) -> &TrafficAutomaton {
                &self.$($f).+.base
            }
            fn as_traffic_class(&self) -> &dyn TrafficAutomatonClass {
                self
            }
            /// Returns the traffic automata manager for this vehicle, if any.
            fn get_traffic_automata_manager(&self) -> Option<Rc<dyn TrafficAutomataManagerOps>> {
                Vehicle::get_traffic_automata_manager()
            }
            fn set_path(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, path: Option<&PathInfoPath>, b: bool) -> bool {
                VehicleSlots::v_set_path(self, occ, key, path, b)
            }
            /// Finds the automaton colliding with the vehicle within the given radius.
            fn get_colliding_automaton(&self, r: f32) -> Option<Rc<dyn AutomatonInterface>> {
                VehicleSlots::v_get_colliding_automaton(self, r)
            }
            /// Recalculates the vehicle's leaders.
            fn recalculate_leaders(&self) {
                Vehicle::recalculate_leaders(self)
            }
            /// Path tick: advances the vehicle along its path by the elapsed time.
            fn do_path_tick(&self, dt: f32) -> bool {
                VehicleSlots::v_do_path_tick(self, dt)
            }
            /// Starts a trip for the given network occupant and key, with a flag.
            fn start_trip(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, b: bool) -> bool {
                VehicleSlots::v_start_trip(self, occ, key, b)
            }
            /// Returns the vehicle's current position along its path.
            fn get_path_pos(&self) -> Vector3 {
                self.$($f).+.get_path_pos()
            }
            /// Returns the safe following distance.
            fn get_safe_distance(&self) -> f32 {
                Vehicle::get_safe_distance(self)
            }
            /// `HandleDispatched` ([`VehicleSlots::v_handle_dispatched`]).
            fn handle_dispatched_slot(&self, p: &Vector3, occ: Option<Rc<dyn OccupantInterface>>) {
                VehicleSlots::v_handle_dispatched(self, p, occ)
            }
            /// `HandleNetworkOccupantRemoved` ([`VehicleSlots::v_handle_network_occupant_removed`]).
            fn handle_network_occupant_removed_slot(&self) {
                VehicleSlots::v_handle_network_occupant_removed(self)
            }
            /// `HandleExitNetwork` ([`VehicleSlots::v_handle_exit_network`]).
            fn handle_exit_network(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, lot: Option<&Rc<dyn LotInterface>>, rect: &GridRect<i32>) -> bool {
                VehicleSlots::v_handle_exit_network(self, occ, key, lot, rect)
            }
            $($tr)*
        }
        impl VehicleClass for $t {
            fn vehicle(&self) -> &Vehicle {
                &self.$($f).+
            }
            fn as_vehicle_class(&self) -> &dyn VehicleClass {
                self
            }
            $($v)*
        }
    };
}

/// Declares the leaf struct with its inner value and a self-reference.
/// `new()` builds it with `Rc::new_cyclic` over the constructor, then sets the default speed and its tween once the self-reference exists.
macro_rules! vehicle_leaf {
    ($(#[$m:meta])* $name:ident, $inner:ty, $ctor:expr) => {
        $(#[$m])*
        pub struct $name {
            pub c: $inner,
            me: Weak<Self>,
        }
        impl $name {
            /// The `new` of the leaf (see the struct doc for the constructor's address).
            pub fn new() -> Rc<Self> {
                let rc = Rc::new_cyclic(|me| Self { c: $ctor, me: me.clone() });
                crate::automata::publish_automaton(&rc);
                Vehicle::construct(&*rc);
                rc
            }
        }
    };
}

/// Each leaf's slot implementation starts from the vehicle's shared slots.
/// `SetDestination` (from the traffic automaton) and `HandleCollision` are overridden for vehicles.
/// `HandlePlayerDriveCommand` is not overridden and uses the automaton default.
macro_rules! vehicle_iface_common {
    () => {
        fn slot_set_destination(&self, destination: &[f32; 3]) {
            self.traffic().set_destination(self, destination)
        }
        fn slot_handle_collision(&self, other: Option<&Rc<dyn AutomatonInterface>>, position: &Vector3) -> bool {
            Vehicle::handle_collision(self, other, position)
        }
    };
}

// ---- Vehicle ----------------------------------------------------------------------------

vehicle_leaf!(
    /// Vehicle COM factory creates a vehicle with no manager and a default (empty) persistence key.
    SC4VehicleCom,
    Vehicle,
    new_vehicle_base()
);

impl SC4VehicleCom {
    /// Builds a vehicle from a manager and key. The key is passed down through the automaton and traffic automaton layers; the manager is not stored.
    /// The vehicle's default setup runs once the instance exists. With a zero key this is [`SC4VehicleCom::new`].
    pub fn with_key(key: PersistResourceKey) -> Rc<Self> {
        let base = Vehicle::new(TrafficAutomaton::new(Automaton::new(None, key)));
        let rc = Rc::new_cyclic(|me| Self { c: base, me: me.clone() });
        crate::automata::publish_automaton(&rc);
        Vehicle::construct(&*rc);
        rc
    }
}
impl AutomatonSlots for SC4VehicleCom {
    vehicle_iface_common!();
    /// Initialises the vehicle, returning whether it succeeded.
    fn slot_init(&self) -> bool {
        Vehicle::init(self)
    }
    /// Shuts the vehicle down, returning whether it succeeded.
    fn slot_shutdown(&self) -> bool {
        Vehicle::shutdown(self)
    }
    /// Writes the vehicle's state to the output stream.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        Vehicle::write(self, os)
    }
    /// Reads the vehicle's state from the input stream.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        Vehicle::read(self, is)
    }
    /// Returns the vehicle's class identifier (CLSID).
    fn slot_get_gzclsid(&self) -> u32 {
        Vehicle::get_gzclsid()
    }
}
impl VehicleSlots for SC4VehicleCom {}
vehicle_classes!(SC4VehicleCom, c;
    automaton {}
    traffic {
        /// Returns the dispatch destination for the traffic automaton.
        fn get_dispatch_destination(&self) -> Vector3 {
            self.traffic().get_dispatch_destination().get()
        }
    }
    vehicle {}
);
automaton_iface!(SC4VehicleCom);
automaton_occupant!(SC4VehicleCom);
automaton_com!(SC4VehicleCom, [IID_VEHICLE => VehicleClass as as_vehicle, IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton]);

// ---- the emergency vehicles ------------------------------------------------------------------

/// Emergency vehicles (fire truck, patrol car, ambulance) share these overrides: Init, `GetCallNumber`, `SetCallNumber`, `GetDispatchState` and `ReturnToSourceOccupant`.
macro_rules! emergency_iface_common {
    () => {
        fn slot_init(&self) -> bool {
            EmergencyVehicle::init(self)
        }
        fn slot_get_call_number(&self) -> u16 {
            self.emergency().get_call_number()
        }
        fn slot_set_call_number(&self, call_number: u16) {
            self.emergency().set_call_number(call_number)
        }
        fn slot_get_dispatch_state(&self) -> DispatchManagerDispatchState {
            self.emergency().get_dispatch_state()
        }
        fn slot_return_to_source_occupant(&self) {
            EmergencyVehicle::return_to_source_occupant(self)
        }
    };
}

/// Emergency-vehicle overrides shared by the fire truck, patrol car and ambulance: `HandleDispatched` and `HandleNetworkOccupantRemoved`.
macro_rules! emergency_vehicle_slots {
    () => {
        /// Emergency vehicles handle dispatch to the given position and occupant.
        fn v_handle_dispatched(&self, p: &Vector3, occ: Option<Rc<dyn OccupantInterface>>) {
            EmergencyVehicle::handle_dispatched(self, p, occ.as_ref())
        }
        /// Emergency vehicles handle the removal of their network occupant.
        fn v_handle_network_occupant_removed(&self) {
            EmergencyVehicle::handle_network_occupant_removed(self)
        }
    };
}

// ---- FireTruck --------------------------------------------------------------------------

vehicle_leaf!(
    /// Fire truck as a COM object: constructed through the factory, which builds the emergency-vehicle base and the COM vtable.
    SC4FireTruckCom,
    FireTruck,
    FireTruck::new(EmergencyVehicle::new(new_vehicle_base()))
);

impl AutomatonSlots for SC4FireTruckCom {
    vehicle_iface_common!();
    emergency_iface_common!();
    /// Shuts the fire truck down.
    fn slot_shutdown(&self) -> bool {
        FireTruck::shutdown(self)
    }
    /// Sets the dispatch state.
    fn slot_set_dispatch_state(&self, state: DispatchManagerDispatchState) {
        FireTruck::set_dispatch_state(self, state);
    }
    /// Handles a player drive command, with a flag.
    fn slot_handle_player_drive_command(&self, command: Automaton_ePlayerDriveCommand, flag_value: bool) -> bool {
        FireTruck::handle_player_drive_command(self, command, flag_value)
    }
    /// Writes the truck's state to an output stream without modifying it.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        FireTruck::write(self, os)
    }
    /// Reads the truck's state from an input stream.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        FireTruck::read(self, is)
    }
    /// Returns the class ID.
    fn slot_get_gzclsid(&self) -> u32 {
        crate::fire_truck::get_gzclsid()
    }
}
impl VehicleSlots for SC4FireTruckCom {
    emergency_vehicle_slots!();
    /// Per-frame animation tick, taking a tick count and a delta time.
    fn v_do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        EmergencyVehicle::do_animation_tick(self, ticks, dt)
    }
    /// Returns extra debug text, without modifying the vehicle.
    fn v_get_debug_extra_text(&self) -> EngineString {
        EmergencyVehicle::get_debug_extra_text(self)
    }
    /// State tick with a delta time.
    fn v_do_state_tick(&self, dt: f32) -> bool {
        EmergencyVehicle::do_state_tick(self, dt)
    }
    /// Runs when entering a state.
    fn v_handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        EmergencyVehicle::handle_enter_state(self, Some(s));
    }
    /// Runs when exiting a state; the state may be absent.
    fn v_handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
        FireTruck::handle_exit_state(self, s);
    }
    /// Player-drive tick with a delta time.
    fn v_do_player_drive_tick(&self, dt: f32) -> bool {
        EmergencyVehicle::do_player_drive_tick(self, dt)
    }
    /// Translates player drive commands into the drive state, with a delta time.
    fn v_translate_player_drive_commands(&self, s: &mut AutomataStatePlayerDrive, dt: f32) -> bool {
        FireTruck::translate_player_drive_commands(self, s, dt)
    }
}
vehicle_classes!(SC4FireTruckCom, c.emergency.base;
    automaton {
        /// Reports whether this vehicle should collide with another automaton.
        fn should_collide(&self, other: &Rc<dyn AutomatonInterface>) -> bool {
            EmergencyVehicle::should_collide(self, Some(other))
        }
        /// Handles arrival at the route destination.
        fn handle_reached_route_destination(&self) {
            FireTruck::handle_reached_route_destination(self);
        }
        /// Updates attraction.
        fn update_attraction(&self) {
            EmergencyVehicle::update_attraction(self);
        }
    }
    traffic {
        /// Returns the dispatch destination.
        fn get_dispatch_destination(&self) -> Vector3 {
            self.emergency().get_dispatch_destination()
        }
        /// Checks whether the vehicle is close enough to the dispatch destination.
        fn close_enough_to_dispatch_destination(&self) -> bool {
            EmergencyVehicle::close_enough_to_dispatch_destination(self)
        }
        /// Chooses a new destination and returns whether one was found.
        fn choose_new_destination(&self) -> bool {
            crate::fire_truck::choose_new_destination(self)
        }
    }
    vehicle {
        /// Shows or hides motion blur.
        fn show_motion_blur(&self, on: bool) -> bool {
            EmergencyVehicle::show_motion_blur(on)
        }
    }
);
impl EmergencyVehicleClass for SC4FireTruckCom {
    fn emergency(&self) -> &EmergencyVehicle {
        &self.c.emergency
    }
    fn as_emergency_class(&self) -> &dyn EmergencyVehicleClass {
        self
    }
    /// Returns the dispatch type.
    fn get_dispatch_type(&self) -> u32 {
        crate::fire_truck::get_dispatch_type()
    }
    /// Handling-event tick with a delta time.
    fn do_handling_event_tick(&self, dt: f32) -> bool {
        FireTruck::do_handling_event_tick(self, dt)
    }
}
impl FireTruckClass for SC4FireTruckCom {
    fn fire_truck(&self) -> &FireTruck {
        &self.c
    }
    fn as_fire_truck_class(&self) -> &dyn FireTruckClass {
        self
    }
    fn me_fire_truck(&self) -> Option<Rc<dyn FireCrewTruck>> {
        self.me.upgrade().map(|m| m as Rc<dyn FireCrewTruck>)
    }
}
impl FireCrewTruck for SC4FireTruckCom {
    fn self_fire_truck_class(&self) -> Option<Rc<dyn FireTruckClass>> {
        self.me.upgrade().map(|m| m as Rc<dyn FireTruckClass>)
    }
    /// Handles crew finished; defined by this leaf rather than inherited.
    fn handle_crew_finished(&self) {
        FireTruckClass::handle_crew_finished(self);
    }
    /// Returns the network occupant, if any.
    fn get_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.traffic().get_network_occupant()
    }
    /// Returns the dispatch destination.
    fn get_dispatch_destination(&self) -> Vector3 {
        self.emergency().get_dispatch_destination()
    }
}
automaton_iface!(SC4FireTruckCom);
automaton_occupant!(SC4FireTruckCom);
automaton_com!(SC4FireTruckCom, [
    CLSID_FIRE_TRUCK => FireTruckClass as as_fire_truck,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

// ---- PatrolCar --------------------------------------------------------------------------

vehicle_leaf!(
    /// Patrol car as a COM object: constructed through the factory, which builds the emergency-vehicle base and the COM vtable.
    SC4PatrolCarCom,
    PatrolCar,
    PatrolCar::new(EmergencyVehicle::new(new_vehicle_base()))
);

impl AutomatonSlots for SC4PatrolCarCom {
    vehicle_iface_common!();
    emergency_iface_common!();
    /// Shuts the patrol car down.
    fn slot_shutdown(&self) -> bool {
        PatrolCar::shutdown(self)
    }
    /// Sets the dispatch state.
    fn slot_set_dispatch_state(&self, state: DispatchManagerDispatchState) {
        PatrolCar::set_dispatch_state(self, state);
    }
    /// Handles a player drive command, with a flag.
    fn slot_handle_player_drive_command(&self, command: Automaton_ePlayerDriveCommand, with_flag: bool) -> bool {
        EmergencyVehicle::handle_player_drive_command(self, command, with_flag)
    }
    /// Writes the patrol car's state to an output stream without modifying it.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        PatrolCar::write(self, os)
    }
    /// Reads the patrol car's state from an input stream.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        PatrolCar::read(self, is)
    }
    /// Returns the class ID.
    fn slot_get_gzclsid(&self) -> u32 {
        PatrolCar::get_gzclsid()
    }
}
impl VehicleSlots for SC4PatrolCarCom {
    emergency_vehicle_slots!();
    /// Per-frame animation tick, taking a tick count and a delta time.
    fn v_do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        EmergencyVehicle::do_animation_tick(self, ticks, dt)
    }
    /// Returns extra debug text, without modifying the vehicle.
    fn v_get_debug_extra_text(&self) -> EngineString {
        EmergencyVehicle::get_debug_extra_text(self)
    }
    /// State tick with a delta time.
    fn v_do_state_tick(&self, dt: f32) -> bool {
        PatrolCar::do_state_tick(self, dt)
    }
    /// Runs when entering a state.
    fn v_handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        PatrolCar::handle_enter_state(self, Some(s));
    }
    /// Runs when exiting a state; the state may be absent.
    fn v_handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
        PatrolCar::handle_exit_state(self, s);
    }
    /// Player-drive tick with a delta time.
    fn v_do_player_drive_tick(&self, dt: f32) -> bool {
        EmergencyVehicle::do_player_drive_tick(self, dt)
    }
}
vehicle_classes!(SC4PatrolCarCom, c.emergency.base;
    automaton {
        /// Reports whether this vehicle should collide with another automaton.
        fn should_collide(&self, other: &Rc<dyn AutomatonInterface>) -> bool {
            EmergencyVehicle::should_collide(self, Some(other))
        }
        /// Handles the patrol car reaching the end of its route.
        fn handle_reached_route_destination(&self) {
            PatrolCar::handle_reached_route_destination(self);
        }
        /// Updates the emergency vehicle's attraction.
        fn update_attraction(&self) {
            EmergencyVehicle::update_attraction(self);
        }
    }
    traffic {
        /// Returns the emergency vehicle's dispatch destination.
        fn get_dispatch_destination(&self) -> Vector3 {
            self.emergency().get_dispatch_destination()
        }
        /// Reports whether the patrol car is close enough to its dispatch destination.
        fn close_enough_to_dispatch_destination(&self) -> bool {
            PatrolCar::close_enough_to_dispatch_destination(self)
        }
    }
    vehicle {
        /// Turns the emergency vehicle's motion blur on or off.
        fn show_motion_blur(&self, on: bool) -> bool {
            EmergencyVehicle::show_motion_blur(on)
        }
    }
);
impl EmergencyVehicleClass for SC4PatrolCarCom {
    fn emergency(&self) -> &EmergencyVehicle {
        &self.c.emergency
    }
    fn as_emergency_class(&self) -> &dyn EmergencyVehicleClass {
        self
    }
    /// Returns the patrol car's dispatch type.
    fn get_dispatch_type(&self) -> u32 {
        PatrolCar::get_dispatch_type()
    }
    /// Runs one tick of the patrol car's handling-event logic for the elapsed time `dt`.
    fn do_handling_event_tick(&self, dt: f32) -> bool {
        PatrolCar::do_handling_event_tick(self, dt)
    }
}
impl PatrolCarClass for SC4PatrolCarCom {
    fn patrol_car(&self) -> &PatrolCar {
        &self.c
    }
    fn as_patrol_car_class(&self) -> &dyn PatrolCarClass {
        self
    }
    fn me_patrol_car(&self) -> Option<Rc<dyn crate::riot_police::RiotPoliceCar>> {
        self.me.upgrade().map(|m| m as Rc<dyn crate::riot_police::RiotPoliceCar>)
    }
}
impl FireCrewTruck for SC4PatrolCarCom {
    /// Overrides the default crew-finished handler for this leaf. The default looks up the fire truck's class ID and fails, so this leaf needs its own version.
    fn handle_crew_finished(&self) {
        PatrolCarClass::handle_crew_finished(self);
    }
    /// Returns the network occupant of the traffic automaton, if any.
    fn get_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.traffic().get_network_occupant()
    }
    /// Returns the emergency vehicle's dispatch destination.
    fn get_dispatch_destination(&self) -> Vector3 {
        self.emergency().get_dispatch_destination()
    }
}
automaton_iface!(SC4PatrolCarCom);
automaton_occupant!(SC4PatrolCarCom);
automaton_com!(SC4PatrolCarCom, [
    CLSID_PATROL_CAR => PatrolCarClass as as_patrol_car,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

// ---- Ambulance --------------------------------------------------------------------------

vehicle_leaf!(
    /// Ambulance COM object, built on the emergency-vehicle base.
    SC4AmbulanceCom,
    Ambulance,
    Ambulance::new(EmergencyVehicle::new(new_vehicle_base()))
);

impl AutomatonSlots for SC4AmbulanceCom {
    vehicle_iface_common!();
    emergency_iface_common!();
    /// Shuts the emergency vehicle down.
    fn slot_shutdown(&self) -> bool {
        EmergencyVehicle::shutdown(self)
    }
    /// Sets the emergency vehicle's dispatch state.
    fn slot_set_dispatch_state(&self, state: DispatchManagerDispatchState) {
        EmergencyVehicle::set_dispatch_state(self, state);
    }
    /// Handles a player drive command for the emergency vehicle. Returns whether the command was handled.
    fn slot_handle_player_drive_command(&self, command: Automaton_ePlayerDriveCommand, was_handled: bool) -> bool {
        EmergencyVehicle::handle_player_drive_command(self, command, was_handled)
    }
    /// Writes the ambulance's state to the output stream.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        Ambulance::write(self, os)
    }
    /// Reads the ambulance's state from the input stream.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        Ambulance::read(self, is)
    }
    /// Returns the ambulance's class ID for the game's object system.
    fn slot_get_gzclsid(&self) -> u32 {
        Ambulance::get_gzclsid()
    }
}
impl VehicleSlots for SC4AmbulanceCom {
    emergency_vehicle_slots!();
    /// Runs one animation tick for the emergency vehicle, given a tick count and elapsed time `dt`.
    fn v_do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        EmergencyVehicle::do_animation_tick(self, ticks, dt)
    }
    /// Returns extra debug text for the emergency vehicle.
    fn v_get_debug_extra_text(&self) -> EngineString {
        EmergencyVehicle::get_debug_extra_text(self)
    }
    /// Runs one state tick for the emergency vehicle for the elapsed time `dt`.
    fn v_do_state_tick(&self, dt: f32) -> bool {
        EmergencyVehicle::do_state_tick(self, dt)
    }
    /// Handles the emergency vehicle entering a state.
    fn v_handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        EmergencyVehicle::handle_enter_state(self, Some(s));
    }
    /// Handles the emergency vehicle leaving a state. The previous state may be absent.
    fn v_handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
        EmergencyVehicle::handle_exit_state(self, s);
    }
    /// Runs one tick of player-driven movement for the emergency vehicle for the elapsed time `dt`.
    fn v_do_player_drive_tick(&self, dt: f32) -> bool {
        EmergencyVehicle::do_player_drive_tick(self, dt)
    }
}
vehicle_classes!(SC4AmbulanceCom, c.emergency.base;
    automaton {
        /// Decides whether the emergency vehicle should collide with another automaton.
        fn should_collide(&self, other: &Rc<dyn AutomatonInterface>) -> bool {
            EmergencyVehicle::should_collide(self, Some(other))
        }
        /// Handles the emergency vehicle reaching the end of its route.
        fn handle_reached_route_destination(&self) {
            EmergencyVehicle::handle_reached_route_destination(self);
        }
        /// Updates the emergency vehicle's attraction.
        fn update_attraction(&self) {
            EmergencyVehicle::update_attraction(self);
        }
    }
    traffic {
        /// Returns the emergency vehicle's dispatch destination.
        fn get_dispatch_destination(&self) -> Vector3 {
            self.emergency().get_dispatch_destination()
        }
        /// Reports whether the emergency vehicle is close enough to its dispatch destination.
        fn close_enough_to_dispatch_destination(&self) -> bool {
            EmergencyVehicle::close_enough_to_dispatch_destination(self)
        }
    }
    vehicle {
        /// Turns the emergency vehicle's motion blur on or off.
        fn show_motion_blur(&self, on: bool) -> bool {
            EmergencyVehicle::show_motion_blur(on)
        }
    }
);
impl EmergencyVehicleClass for SC4AmbulanceCom {
    fn emergency(&self) -> &EmergencyVehicle {
        &self.c.emergency
    }
    fn as_emergency_class(&self) -> &dyn EmergencyVehicleClass {
        self
    }
    /// Returns the ambulance's dispatch type.
    fn get_dispatch_type(&self) -> u32 {
        Ambulance::get_dispatch_type()
    }
}
impl AmbulanceClass for SC4AmbulanceCom {
    fn ambulance(&self) -> &Ambulance {
        &self.c
    }
}
automaton_iface!(SC4AmbulanceCom);
automaton_occupant!(SC4AmbulanceCom);
automaton_com!(SC4AmbulanceCom, [
    CLSID_AMBULANCE => AmbulanceClass as as_ambulance,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

/// Returns the dispatch destination stored in the member.
macro_rules! traffic_dispatch_destination {
    () => {
        fn get_dispatch_destination(&self) -> Vector3 {
            self.traffic().get_dispatch_destination().get()
        }
    };
}

/// One leaf over a direct Vehicle subclass: `$cls` is the class (with `write`/`read`/
/// `get_gzclsid`), the `init`/`shutdown` blocks are the slot 3/4 bodies (the doc cites them).
macro_rules! vehicle_sub_iface {
    ($cls:ident; $($extra:item)*) => {
        vehicle_iface_common!();
        #[doc = concat!("", stringify!($cls), "::Write(cIGZOStream&) const.")]
        fn slot_write(&self, os: &dyn OStream) -> bool {
            $cls::write(self, os)
        }
        #[doc = concat!("", stringify!($cls), "::Read(cIGZIStream&).")]
        fn slot_read(&self, is: &dyn IStream) -> bool {
            $cls::read(self, is)
        }
        #[doc = concat!("", stringify!($cls), "::GetGZCLSID() const.")]
        fn slot_get_gzclsid(&self) -> u32 {
            $cls::get_gzclsid()
        }
        $($extra)*
    };
}

// ---- TrailerVehicle ---------------------------------------------------------------------

vehicle_leaf!(
    /// Trailer vehicle COM object. Its interface answers the trailer's own class ID first, then the base vehicle's.
    SC4TrailerVehicleCom,
    TrailerVehicle,
    TrailerVehicle::new(new_vehicle_base())
);

impl AutomatonSlots for SC4TrailerVehicleCom {
    vehicle_sub_iface!(TrailerVehicle;
        /// Initialises the trailer vehicle. Returns whether initialisation succeeded.
        fn slot_init(&self) -> bool {
            TrailerVehicle::init(self)
        }
        /// Shuts the trailer vehicle down.
        fn slot_shutdown(&self) -> bool {
            TrailerVehicle::shutdown(self)
        }
        /// Writes the trailer's collision position into the output vector.
        fn slot_get_collide_position(&self, out_position: &mut Vector3) {
            TrailerVehicle::get_collide_position(self, out_position);
        }
    );
}
impl VehicleSlots for SC4TrailerVehicleCom {
    /// Runs one animation tick for the trailer vehicle, given a tick count and elapsed time `dt`.
    fn v_do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        TrailerVehicle::do_animation_tick(self, ticks, dt)
    }
    /// Sets the trailer vehicle's path.
    fn v_set_path(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        b: bool,
    ) -> bool {
        TrailerVehicle::set_path(self, occ, key, path, b)
    }
}
vehicle_classes!(SC4TrailerVehicleCom, c.vehicle;
    automaton {
        /// Decides whether the trailer vehicle should collide with another automaton.
        fn should_collide(&self, other: &Rc<dyn AutomatonInterface>) -> bool {
            TrailerVehicle::should_collide(self, Some(other))
        }
        /// Sets the trailer's occupant group template. Passing `None` clears it.
        fn set_automata_group_virtual(&self, g: Option<&Rc<OccupantGroupTemplate>>) {
            TrailerVehicle::set_automata_group(self, g);
        }
    }
    traffic {
        traffic_dispatch_destination!();
    }
    vehicle {
        /// Turns the headlights on or off, optionally fading them.
        fn show_headlights(&self, on: bool, fade: bool) {
            TrailerVehicle::show_headlights(self, on, fade);
        }
    }
);
impl TrailerVehicleClass for SC4TrailerVehicleCom {
    fn trailer(&self) -> &TrailerVehicle {
        &self.c
    }
    fn as_trailer_class(&self) -> &dyn TrailerVehicleClass {
        self
    }
    /// Returns the city's vehicle manager as the traffic automata manager.
    fn get_traffic_automata_manager_iface(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        ctx().try_city()?.get_vehicle_manager()
    }
}
automaton_iface!(SC4TrailerVehicleCom);
automaton_occupant!(SC4TrailerVehicleCom);
automaton_com!(SC4TrailerVehicleCom, [
    CLSID_TRAILER_VEHICLE => TrailerVehicleClass as as_trailer_vehicle,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

// ---- GetawayVan -------------------------------------------------------------------------

vehicle_leaf!(
    /// The getaway van exposed as a COM object.
    SC4GetawayVanCom,
    GetawayVan,
    GetawayVan::new(new_vehicle_base())
);

impl AutomatonSlots for SC4GetawayVanCom {
    vehicle_sub_iface!(GetawayVan;
        /// Initialises the vehicle.
        fn slot_init(&self) -> bool {
            Vehicle::init(self)
        }
        /// Shuts the vehicle down.
        fn slot_shutdown(&self) -> bool {
            Vehicle::shutdown(self)
        }
    );
}
impl VehicleSlots for SC4GetawayVanCom {}
vehicle_classes!(SC4GetawayVanCom, c.vehicle;
    automaton {
        /// Post-initialisation step for the getaway van.
        fn post_init(&self) -> bool {
            GetawayVan::post_init(self)
        }
    }
    traffic {
        traffic_dispatch_destination!();
    }
    vehicle {}
);
impl GetawayVanClass for SC4GetawayVanCom {
    fn getaway(&self) -> &GetawayVan {
        &self.c
    }
    fn as_getaway_class(&self) -> &dyn GetawayVanClass {
        self
    }
}
automaton_iface!(SC4GetawayVanCom);
automaton_occupant!(SC4GetawayVanCom);
automaton_com!(SC4GetawayVanCom, [
    CLSID_GETAWAY_VAN => GetawayVanClass as as_getaway_van,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

// ---- Bus --------------------------------------------------------------------------------

vehicle_leaf!(
    /// The bus exposed as a COM object.
    SC4BusCom,
    Bus,
    Bus::new(new_vehicle_base())
);

impl AutomatonSlots for SC4BusCom {
    vehicle_sub_iface!(Bus;
        /// Initialises the bus.
        fn slot_init(&self) -> bool {
            Bus::init(self)
        }
        /// Shuts the bus down.
        fn slot_shutdown(&self) -> bool {
            Bus::shutdown(self)
        }
    );
}
impl VehicleSlots for SC4BusCom {
    /// Handles a bus exiting the network.
    fn v_handle_exit_network(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        lot: Option<&Rc<dyn LotInterface>>,
        rect: &GridRect<i32>,
    ) -> bool {
        Bus::handle_exit_network(self, occ, key, lot, rect)
    }
}
vehicle_classes!(SC4BusCom, c.vehicle;
    automaton {}
    traffic {
        traffic_dispatch_destination!();
        /// Per-tick handling of a bus stopping at a station.
        fn do_stop_at_station_tick(&self, dt: f32) -> bool {
            Bus::do_stop_at_station_tick(self, dt)
        }
    }
    vehicle {}
);
impl BusClass for SC4BusCom {
    fn bus(&self) -> &Bus {
        &self.c
    }
    fn as_bus_class(&self) -> &dyn BusClass {
        self
    }
}
automaton_iface!(SC4BusCom);
automaton_occupant!(SC4BusCom);
automaton_com!(SC4BusCom, [
    CLSID_BUS => BusClass as as_bus,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

// ---- CarjackedVehicle -------------------------------------------------------------------

vehicle_leaf!(
    /// The carjacked vehicle exposed as a COM object.
    SC4CarjackedVehicleCom,
    CarjackedVehicle,
    CarjackedVehicle::new(new_vehicle_base())
);

impl AutomatonSlots for SC4CarjackedVehicleCom {
    vehicle_sub_iface!(CarjackedVehicle;
        /// Initialises the carjacked vehicle.
        fn slot_init(&self) -> bool {
            Vehicle::init(self)
        }
        /// Shuts the carjacked vehicle down.
        fn slot_shutdown(&self) -> bool {
            Vehicle::shutdown(self)
        }
    );
}
impl VehicleSlots for SC4CarjackedVehicleCom {}
vehicle_classes!(SC4CarjackedVehicleCom, c.vehicle;
    automaton {
        /// Post-initialisation step for the carjacked vehicle.
        fn post_init(&self) -> bool {
            CarjackedVehicle::post_init(self)
        }
    }
    traffic {
        traffic_dispatch_destination!();
    }
    vehicle {}
);
impl CarjackedVehicleClass for SC4CarjackedVehicleCom {
    fn carjacked(&self) -> &CarjackedVehicle {
        &self.c
    }
    fn as_carjacked_class(&self) -> &dyn CarjackedVehicleClass {
        self
    }
}
automaton_iface!(SC4CarjackedVehicleCom);
automaton_occupant!(SC4CarjackedVehicleCom);
automaton_com!(SC4CarjackedVehicleCom, [
    CLSID_CARJACKED_VEHICLE => CarjackedVehicleClass as as_carjacked_vehicle,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

// ---- Tank -------------------------------------------------------------------------------

vehicle_leaf!(
    /// The tank exposed as a COM object.
    SC4TankCom,
    Tank,
    Tank::new(new_vehicle_base())
);

impl AutomatonSlots for SC4TankCom {
    vehicle_sub_iface!(Tank;
        /// Initialises the tank.
        fn slot_init(&self) -> bool {
            Tank::init(self)
        }
        /// Shuts the tank down.
        fn slot_shutdown(&self) -> bool {
            Tank::shutdown(self)
        }
    );
}
impl VehicleSlots for SC4TankCom {
    /// Per-tick animation update for the tank, given the tick count and elapsed time.
    fn v_do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        Tank::do_animation_tick(self, ticks, dt)
    }
    /// Returns extra debug text for the tank.
    fn v_get_debug_extra_text(&self) -> EngineString {
        Tank::get_debug_extra_text(self)
    }
    /// Handles the tank entering a state.
    fn v_handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        Tank::handle_enter_state(self, Some(s));
    }
    /// Per-tick player-drive handling for the tank, given elapsed time.
    fn v_do_player_drive_tick(&self, dt: f32) -> bool {
        Tank::do_player_drive_tick(self, dt)
    }
    /// Translates player drive commands into the tank's `TankDriveState`, located by fixed field offset.
    fn v_translate_player_drive_commands(&self, s: &mut AutomataStatePlayerDrive, dt: f32) -> bool {
        Tank::translate_player_drive_commands(self, s, dt)
    }
}
vehicle_classes!(SC4TankCom, c.base;
    automaton {
        /// Initialises the tank's ghost model.
        fn init_ghost_model(&self) {
            Tank::init_ghost_model(self);
        }
        /// Shuts down the tank's ghost model.
        fn shutdown_ghost_model(&self) {
            Tank::shutdown_ghost_model(self);
        }
        /// Updates the tank's ghost model.
        fn update_ghost_model(&self) {
            Tank::update_ghost_model(self);
        }
    }
    traffic {
        traffic_dispatch_destination!();
    }
    vehicle {
        /// No-op: showing headlights does nothing for the tank.
        fn show_headlights(&self, on: bool, fade: bool) {
            Tank::show_headlights(on, fade);
        }
    }
);
impl TankClass for SC4TankCom {
    fn tank(&self) -> &Tank {
        &self.c
    }
    fn as_tank_class(&self) -> &dyn TankClass {
        self
    }
}
automaton_iface!(SC4TankCom);
automaton_occupant!(SC4TankCom);
automaton_com!(SC4TankCom, [
    CLSID_TANK => TankClass as as_tank,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

// ---- MayorLimo --------------------------------------------------------------------------

vehicle_leaf!(
    /// The mayor's limo exposed as a COM object.
    SC4MayorLimoCom,
    MayorLimo,
    MayorLimo::new(new_vehicle_base())
);

impl AutomatonSlots for SC4MayorLimoCom {
    vehicle_sub_iface!(MayorLimo;
        /// Initialises the mayor's limo.
        fn slot_init(&self) -> bool {
            MayorLimo::init(self)
        }
        /// Shuts the mayor's limo down.
        fn slot_shutdown(&self) -> bool {
            MayorLimo::shutdown(self)
        }
        /// Handles a player drive command for the mayor's limo, with a boolean flag.
        fn slot_handle_player_drive_command(&self, command: Automaton_ePlayerDriveCommand, is_active: bool) -> bool {
            MayorLimo::handle_player_drive_command(self, command, is_active)
        }
    );
}
impl VehicleSlots for SC4MayorLimoCom {
    /// Handles the mayor's limo exiting a state.
    fn v_handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
        MayorLimo::handle_exit_state(self, s);
    }
    /// Translates player drive commands for the mayor's limo into its drive state, given elapsed time.
    fn v_translate_player_drive_commands(&self, s: &mut AutomataStatePlayerDrive, dt: f32) -> bool {
        MayorLimo::translate_player_drive_commands(self, s, dt)
    }
}
vehicle_classes!(SC4MayorLimoCom, c.vehicle;
    automaton {}
    traffic {
        traffic_dispatch_destination!();
    }
    vehicle {}
);
impl MayorLimoClass for SC4MayorLimoCom {
    fn limo(&self) -> &MayorLimo {
        &self.c
    }
    fn as_limo_class(&self) -> &dyn MayorLimoClass {
        self
    }
}
automaton_iface!(SC4MayorLimoCom);
automaton_occupant!(SC4MayorLimoCom);
automaton_com!(SC4MayorLimoCom, [
    CLSID_MAYOR_LIMO => MayorLimoClass as as_mayor_limo,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

// ============================================================================================
// J1b-AUTO-b2: trains, pedestrians, aircraft and watercraft
// ============================================================================================

/// Base for pedestrians and similar automata: no manager attached and key zero.
pub fn new_traffic_base() -> TrafficAutomaton {
    TrafficAutomaton::new(Automaton::new(None, zero_key()))
}

/// The Automaton of `new Aircraft()` / `new Watercraft()`: manager NULL, key zero.
pub fn new_automaton_base() -> Automaton {
    Automaton::new(None, zero_key())
}

// ---- TrainCar ---------------------------------------------------------------------------

vehicle_leaf!(
    /// The train car exposed as a COM object, constructed with no ID and a default persist key.
    /// Its query-interface answers its class ID (`0x4a416254`) first, then the vehicle's.
    SC4TrainCarCom,
    TrainCar,
    TrainCar::new(new_vehicle_base())
);

impl AutomatonSlots for SC4TrainCarCom {
    fn slot_set_destination(&self, destination: &[f32; 3]) {
        self.traffic().set_destination(self, destination);
    }
    /// Initialises the train car.
    fn slot_init(&self) -> bool {
        TrainCar::init(self)
    }
    /// Finds the automaton driving this train car.
    fn slot_find_driving_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        TrainCar::find_driving_automaton(self)
    }
    /// Handles a collision with another automaton at the given vector.
    fn slot_handle_collision(&self, other: Option<&Rc<dyn AutomatonInterface>>, position: &Vector3) -> bool {
        TrainCar::handle_collision(self, other, position)
    }
    /// Writes the train car state to a stream.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        TrainCar::write(self, os)
    }
    /// Reads the train car state from a stream.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        TrainCar::read(self, is)
    }
    /// Returns the train car's class ID.
    fn slot_get_gzclsid(&self) -> u32 {
        TrainCar::get_gzclsid()
    }
}
impl VehicleSlots for SC4TrainCarCom {
    fn v_handle_network_occupant_removed(&self) {
        TrainCar::handle_network_occupant_removed(self);
    }
    fn v_handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        TrainCar::handle_enter_state(self, Some(s));
    }
    /// Returns `false`.
    fn v_do_player_drive_tick(&self, dt: f32) -> bool {
        TrainCar::do_player_drive_tick(dt)
    }
    fn v_do_collide_tick(&self, dt: f32) -> bool {
        TrainCar::do_collide_tick(self, dt)
    }
    fn v_get_colliding_automaton(&self, r: f32) -> Option<Rc<dyn AutomatonInterface>> {
        TrainCar::get_colliding_automaton(self, r)
    }
    fn v_do_path_tick(&self, dt: f32) -> bool {
        TrainCar::do_path_tick(dt)
    }
    fn v_set_path(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        b: bool,
    ) -> bool {
        TrainCar::set_path(self, occ, key, path, b)
    }
}
vehicle_classes!(SC4TrainCarCom, c.vehicle;
    automaton {}
    traffic {
        traffic_dispatch_destination!();
        /// Returns `true`.
        fn is_train(&self) -> bool {
            TrainCar::is_train()
        }
        /// Returns `true`.
        fn check_intersection_density(&self) -> bool {
            TrainCar::check_intersection_density()
        }
    }
    vehicle {}
);
impl TrainCarClass for SC4TrainCarCom {
    fn train_car(&self) -> &TrainCar {
        &self.c
    }
    fn as_train_car_class(&self) -> &dyn TrainCarClass {
        self
    }
}
automaton_iface!(SC4TrainCarCom);
automaton_occupant!(SC4TrainCarCom);
automaton_com!(SC4TrainCarCom, [
    CLSID_TRAIN_CAR => TrainCarClass as as_train_car,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

impl SC4TrainCarCom {
    /// Creates the car with a zero id and a default persist key: members are initialised first, then the shared construction step runs (finishing the vehicle base and setting the default speed) once the instance exists.
    pub fn new_car() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self { c: TrainCar::new(new_vehicle_base()), me: me.clone() });
        crate::automata::publish_automaton(&rc);
        TrainCar::construct(&*rc);
        rc
    }
}

// ---- Train ------------------------------------------------------------------------------

/// A train leaf (a train or its subclass): the car members are built first, then the shared construction step runs. The car's constructor is the first thing the train constructor calls.
macro_rules! train_leaf {
    ($(#[$m:meta])* $name:ident, $inner:ty, $ctor:expr) => {
        $(#[$m])*
        pub struct $name {
            pub c: $inner,
            me: Weak<Self>,
        }
        impl $name {
            /// The `new` of the leaf (see the struct doc for the constructor's address).
            pub fn new() -> Rc<Self> {
                let rc = Rc::new_cyclic(|me| Self { c: $ctor, me: me.clone() });
                crate::automata::publish_automaton(&rc);
                TrainCar::construct(&*rc);
                rc
            }
        }
    };
}

/// The interface slots that every train type shares with the leaves above, overriding the car's implementations.
macro_rules! train_iface_common {
    () => {
        fn slot_set_destination(&self, destination: &[f32; 3]) {
            self.traffic().set_destination(self, destination)
        }
        fn slot_find_driving_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
            Train::find_driving_automaton(self)
        }
        fn slot_handle_collision(&self, other: Option<&Rc<dyn AutomatonInterface>>, position: &Vector3) -> bool {
            Train::handle_collision(self, other, position)
        }
    };
}

/// `AutomatonClass` overrides and the `VehicleSlots` of the Train vtable, shared with the
/// MassTransitTrain one (which overrides no other slot of these).
macro_rules! train_vehicle_slots {
    ($t:ty $(; $($x:item)*)?) => {
        impl VehicleSlots for $t {
            fn v_handle_network_occupant_removed(&self) {
                TrainCar::handle_network_occupant_removed(self)
            }
            $($($x)*)?
            fn v_do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
                Train::do_animation_tick(self, ticks, dt)
            }
            fn v_handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
                Train::handle_enter_state(self, Some(s));
            }
            fn v_handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
                Train::handle_exit_state(self, s);
            }
            fn v_do_player_drive_tick(&self, dt: f32) -> bool {
                Train::do_player_drive_tick(self, dt)
            }
            fn v_do_collide_tick(&self, dt: f32) -> bool {
                TrainCar::do_collide_tick(self, dt)
            }
            /// The command block is taken out of the state for the call and moved back afterwards, since it does not overlap with the rest of the state (`PlayerDriveMembers`).
            fn v_translate_player_drive_commands(&self, s: &mut AutomataStatePlayerDrive, dt: f32) -> bool {
                let mut cmds = std::mem::take(&mut s.cmds);
                cmds.press_times = s.command_press_times;
                let r = Train::translate_player_drive_commands(self, &mut cmds, s, dt);
                s.cmds = cmds;
                r
            }
            fn v_get_colliding_automaton(&self, r: f32) -> Option<Rc<dyn AutomatonInterface>> {
                TrainCar::get_colliding_automaton(self, r)
            }
            fn v_get_speed_modifier(&self) -> f32 {
                Train::get_speed_modifier(self)
            }
            fn v_do_path_tick(&self, dt: f32) -> bool {
                Train::do_path_tick(self, dt)
            }
            fn v_start_trip(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, b: bool) -> bool {
                Train::start_trip(self, occ, key, b)
            }
            fn v_set_path(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, path: Option<&PathInfoPath>, b: bool) -> bool {
                Train::set_path(self, occ, key, path, b)
            }
        }
    };
}

/// The class traits of a Train-based leaf whose Train is `self.$path` (the vehicle is
/// `self.$path.car.vehicle`), with the slots the trains share (`SnapToPath`, `ChooseNewDestination`,
/// `GetDesiredLookaheadCount`, `IsTrain`, `CheckIntersectionDensity`) and `$extra` traffic items.
macro_rules! train_classes {
    ($t:ty, $($f:ident).+; traffic { $($tr:item)* }) => {
        vehicle_classes!($t, $($f).+.car.vehicle;
            automaton {}
            traffic {
                traffic_dispatch_destination!();
                /// Returns `true`.
                fn is_train(&self) -> bool {
                    TrainCar::is_train()
                }
                /// Returns `true`.
                fn check_intersection_density(&self) -> bool {
                    TrainCar::check_intersection_density()
                }
                fn snap_to_path_bool(&self) -> bool {
                    Train::snap_to_path(self)
                }
                /// Returns `6`, the desired lookahead count.
                fn get_desired_lookahead_count(&self) -> u32 {
                    Train::get_desired_lookahead_count()
                }
                /// Sets the desired number of cars. The mass-transit train type keeps this behaviour, and the spawning routine calls it on the trains it creates.
                fn set_desired_num_cars_slot(&self, n: u8) {
                    Train::set_desired_num_cars(self, n)
                }
                $($tr)*
            }
            vehicle {}
        );
    };
}

train_leaf!(
    /// As a COM object, the train answers interface queries for its own interface IDs first, then for the vehicle base's IDs.
    SC4TrainCom,
    Train,
    Train::new(TrainCar::new(new_vehicle_base()))
);

impl AutomatonSlots for SC4TrainCom {
    train_iface_common!();
    fn slot_init(&self) -> bool {
        Train::init(self)
    }
    fn slot_shutdown(&self) -> bool {
        Train::shutdown(self)
    }
    fn slot_write(&self, os: &dyn OStream) -> bool {
        Train::write(self, os)
    }
    fn slot_read(&self, is: &dyn IStream) -> bool {
        Train::read(self, is)
    }
    fn slot_get_gzclsid(&self) -> u32 {
        CLSID_TRAIN
    }
}
train_vehicle_slots!(SC4TrainCom;
    fn v_handle_exit_network(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, lot: Option<&Rc<dyn LotInterface>>, rect: &GridRect<i32>) -> bool {
        Train::handle_exit_network(self, occ, key, lot, rect)
    }
);
train_classes!(SC4TrainCom, c;
    traffic {
        fn choose_new_destination(&self) -> bool {
            Train::choose_new_destination(self)
        }
    }
);
impl TrainCarClass for SC4TrainCom {
    fn train_car(&self) -> &TrainCar {
        &self.c.car
    }
    fn as_train_car_class(&self) -> &dyn TrainCarClass {
        self
    }
    /// Returns `true`.
    fn is_engine(&self) -> bool {
        Train::is_engine()
    }
}
impl TrainClass for SC4TrainCom {
    fn train(&self) -> &Train {
        &self.c
    }
    fn as_train_class(&self) -> &dyn TrainClass {
        self
    }
}
automaton_iface!(SC4TrainCom);
automaton_occupant!(SC4TrainCom);
automaton_com!(SC4TrainCom, [
    CLSID_TRAIN => TrainClass as as_train,
    CLSID_TRAIN_CAR => TrainCarClass as as_train_car,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

// ---- MassTransitTrain -------------------------------------------------------------------

train_leaf!(
    /// Mass-transit train as a COM object: a train with no members of its own.
    SC4MassTransitTrainCom,
    MassTransitTrain,
    MassTransitTrain::new(Train::new(TrainCar::new(new_vehicle_base())))
);

impl AutomatonSlots for SC4MassTransitTrainCom {
    train_iface_common!();
    /// `Init`.
    fn slot_init(&self) -> bool {
        MassTransitTrain::init(self)
    }
    /// `Shutdown`.
    fn slot_shutdown(&self) -> bool {
        MassTransitTrain::shutdown(self)
    }
    /// Writes the train to an output stream without modifying it.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        MassTransitTrain::write(self, os)
    }
    /// Reads the train from an input stream.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        MassTransitTrain::read(self, is)
    }
    /// Returns the class ID.
    fn slot_get_gzclsid(&self) -> u32 {
        MassTransitTrain::get_gzclsid()
    }
}
train_vehicle_slots!(SC4MassTransitTrainCom;
    /// Handles the train exiting the network, given the occupant, key, lot and rect.
    fn v_handle_exit_network(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, lot: Option<&Rc<dyn LotInterface>>, rect: &GridRect<i32>) -> bool {
        MassTransitTrain::handle_exit_network(self, occ, key, lot, rect)
    }
);
train_classes!(SC4MassTransitTrainCom, c.train;
    traffic {
        /// Per-tick handling while stopped at a station, with time step `dt`.
        fn do_stop_at_station_tick(&self, dt: f32) -> bool {
            MassTransitTrain::do_stop_at_station_tick(self, dt)
        }
        /// Chooses a new destination.
        fn choose_new_destination(&self) -> bool {
            MassTransitTrain::choose_new_destination(self)
        }
    }
);
impl TrainCarClass for SC4MassTransitTrainCom {
    fn train_car(&self) -> &TrainCar {
        &self.c.train.car
    }
    fn as_train_car_class(&self) -> &dyn TrainCarClass {
        self
    }
    /// Trains report themselves as engines, so this always returns true.
    fn is_engine(&self) -> bool {
        Train::is_engine()
    }
}
impl TrainClass for SC4MassTransitTrainCom {
    fn train(&self) -> &Train {
        &self.c.train
    }
    fn as_train_class(&self) -> &dyn TrainClass {
        self
    }
}
impl MassTransitTrainClass for SC4MassTransitTrainCom {
    fn mass_transit_train(&self) -> &MassTransitTrain {
        &self.c
    }
    fn as_mass_transit_train_class(&self) -> &dyn MassTransitTrainClass {
        self
    }
}
automaton_iface!(SC4MassTransitTrainCom);
automaton_occupant!(SC4MassTransitTrainCom);
automaton_com!(SC4MassTransitTrainCom, [
    CLSID_MASS_TRANSIT_TRAIN => MassTransitTrainClass as as_mass_transit_train,
    CLSID_TRAIN => TrainClass as as_train,
    CLSID_TRAIN_CAR => TrainCarClass as as_train_car,
    IID_VEHICLE => VehicleClass as as_vehicle,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

// ---- pedestrians ----------------------------------------------------------------------------

/// Implements `AutomatonClass`, `TrafficAutomatonClass` and `PedestrianClass` for a leaf whose pedestrian is `self.$f`.
/// Re-declares the pedestrian overrides that subclasses keep: `update_animation`, `do_state_tick`, the state enter and exit handlers, `update_orientation`, `slow_down_for_stop_light`, `choose_new_destination` and `get_traffic_automata_manager`. `get_debug_extra_text` comes from the traffic automaton.
/// The `automaton { .. }` block takes the slots the subclass overrides again (`do_animation_tick`, `set_zoom_and_rotation`, ...).
macro_rules! pedestrian_classes {
    ($t:ty, $($f:ident).+; automaton { $($a:item)* }) => {
        impl AutomatonClass for $t {
            fn automaton(&self) -> &Automaton {
                &self.$($f).+.base.base
            }
            fn as_class(&self) -> &dyn AutomatonClass {
                self
            }
            fn me_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
                self.me.upgrade().map(|m| m as Rc<dyn AutomatonInterface>)
            }
            fn me_serializable(&self) -> Option<Rc<dyn ::av_iface::Serializable>> {
                self.me.upgrade().map(|m| m as Rc<dyn ::av_iface::Serializable>)
            }
            fn me_message_target(&self) -> Option<::framework::message2::TargetRef> {
                self.me.upgrade().map(|m| m as ::framework::message2::TargetRef)
            }
            /// Returns the automaton's extra debug text.
            fn get_debug_extra_text(&self) -> EngineString {
                TrafficAutomaton::get_debug_extra_text(self.as_traffic_class())
            }
            /// Per-frame animation update with time step `dt`.
            fn update_animation(&self, dt: f32) -> bool {
                Pedestrian::update_animation(PedestrianClass::as_pedestrian_class(self), dt)
            }
            /// Per-tick state logic with time step `dt`.
            fn do_state_tick(&self, dt: f32) -> bool {
                Pedestrian::do_state_tick(PedestrianClass::as_pedestrian_class(self), dt)
            }
            /// Runs when entering a state.
            fn handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
                Pedestrian::handle_enter_state(PedestrianClass::as_pedestrian_class(self), Some(s));
            }
            /// Runs when exiting a state; the state may be absent.
            fn handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
                Pedestrian::handle_exit_state(PedestrianClass::as_pedestrian_class(self), s);
            }
            $($a)*
        }
        impl TrafficAutomatonClass for $t {
            fn traffic(&self) -> &TrafficAutomaton {
                &self.$($f).+.base
            }
            fn as_traffic_class(&self) -> &dyn TrafficAutomatonClass {
                self
            }
            /// Returns the traffic automata manager, if any.
            fn get_traffic_automata_manager(&self) -> Option<Rc<dyn TrafficAutomataManagerOps>> {
                Pedestrian::get_traffic_automata_manager()
            }
            /// Returns the dispatch destination (const).
            fn get_dispatch_destination(&self) -> Vector3 {
                self.traffic().get_dispatch_destination().get()
            }
            /// Updates orientation from `p`, writing the result to `out`.
            fn update_orientation(&self, p: &Vector3, out: &mut Vector3) {
                self.$($f).+.update_orientation(p, out)
            }
            /// No-op; pedestrians do not slow down for stop lights.
            fn slow_down_for_stop_light(&self) {
                self.$($f).+.slow_down_for_stop_light()
            }
            /// Chooses a new destination.
            fn choose_new_destination(&self) -> bool {
                Pedestrian::choose_new_destination(PedestrianClass::as_pedestrian_class(self))
            }
            /// Handles removal from the network. All pedestrian variants keep this handler.
            fn handle_network_occupant_removed_slot(&self) {
                PedestrianClass::handle_network_occupant_removed(self)
            }
        }
        impl PedestrianClass for $t {
            fn pedestrian(&self) -> &Pedestrian {
                &self.$($f).+
            }
            fn as_pedestrian_class(&self) -> &dyn PedestrianClass {
                self
            }
            fn me_pedestrian(&self) -> Option<Rc<dyn PedestrianClass>> {
                self.me.upgrade().map(|m| m as Rc<dyn PedestrianClass>)
            }
        }
    };
}

/// Interface slots that pedestrian subclasses keep: `SetDestination` (from the traffic automaton), `MoveTo` and `GetRadius`.
macro_rules! pedestrian_iface_common {
    ($($f:ident).+) => {
        fn slot_set_destination(&self, destination: &[f32; 3]) {
            self.traffic().set_destination(self, destination)
        }
        fn slot_move_to(&self, a0: Option<&[f32; 3]>, to: Option<&[f32; 3]>) -> bool {
            Pedestrian::move_to(self, a0, to)
        }
        fn slot_get_radius(&self) -> f32 {
            self.$($f).+.get_radius()
        }
    };
}

/// A pedestrian leaf: `pub struct $name { $($field)*, me }` with `$ctor` as the body of the
/// members' construction.
macro_rules! pedestrian_leaf {
    ($(#[$m:meta])* $name:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        $(#[$m])*
        pub struct $name {
            $(pub $field: $ty,)*
            me: Weak<Self>,
        }
    };
}

pedestrian_leaf!(
    /// Pedestrian as a COM object. Its interface answers its own class ID first, then the traffic automaton's.
    SC4PedestrianCom { c: Pedestrian }
);
impl SC4PedestrianCom {
    /// Constructs with a zero first argument and a default persistence key.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self { c: Pedestrian::new(new_traffic_base()), me: me.clone() });
        crate::automata::publish_automaton(&rc);
        rc
    }
}
impl AutomatonSlots for SC4PedestrianCom {
    pedestrian_iface_common!(c);
    /// `Init`.
    fn slot_init(&self) -> bool {
        Pedestrian::init(self)
    }
    /// `Shutdown`.
    fn slot_shutdown(&self) -> bool {
        Pedestrian::shutdown(self)
    }
    /// Writes the pedestrian to an output stream (const).
    fn slot_write(&self, os: &dyn OStream) -> bool {
        Pedestrian::write(self, os)
    }
    /// Reads the pedestrian from an input stream.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        Pedestrian::read(self, is)
    }
    /// Returns the class ID.
    fn slot_get_gzclsid(&self) -> u32 {
        self.c.get_gz_clsid()
    }
}
pedestrian_classes!(SC4PedestrianCom, c;
    automaton {
        /// Animation tick with a tick count and time step `dt`.
        fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
            Pedestrian::do_animation_tick(self, ticks, dt)
        }
    }
);
automaton_iface!(SC4PedestrianCom);
automaton_occupant!(SC4PedestrianCom);
automaton_com!(SC4PedestrianCom, [
    CLSID_PEDESTRIAN => PedestrianClass as as_pedestrian,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

pedestrian_leaf!(
    /// One-shot pedestrian as a COM object. Its interface answers the pedestrian class ID and its own, then the traffic automaton's.
    SC4PedestrianOneShotCom { c: PedestrianOneShot }
);
impl SC4PedestrianOneShotCom {
    /// Constructs with a zero first argument and a default persistence key.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            c: PedestrianOneShot::new(Pedestrian::new(new_traffic_base())),
            me: me.clone(),
        });
        crate::automata::publish_automaton(&rc);
        rc
    }
}
impl AutomatonSlots for SC4PedestrianOneShotCom {
    pedestrian_iface_common!(c.base);
    /// `Init`.
    fn slot_init(&self) -> bool {
        PedestrianOneShot::init(self)
    }
    /// Shutdown, inherited from the pedestrian base.
    fn slot_shutdown(&self) -> bool {
        Pedestrian::shutdown(self)
    }
    /// Writes the object to an output stream, inherited from the pedestrian base (const).
    fn slot_write(&self, os: &dyn OStream) -> bool {
        Pedestrian::write(self, os)
    }
    /// Reads the object from an input stream, inherited from the pedestrian base.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        Pedestrian::read(self, is)
    }
    /// Returns the one-shot's class ID.
    fn slot_get_gzclsid(&self) -> u32 {
        self.c.get_gz_clsid()
    }
}
pedestrian_classes!(SC4PedestrianOneShotCom, c.base;
    automaton {
        /// One-shot animation tick with a tick count and time step `dt`.
        fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
            PedestrianOneShot::do_animation_tick(self, ticks, dt)
        }
    }
);
impl PedestrianOneShotClass for SC4PedestrianOneShotCom {
    fn one_shot(&self) -> &PedestrianOneShot {
        &self.c
    }
    fn as_one_shot_class(&self) -> &dyn PedestrianOneShotClass {
        self
    }
    fn me_one_shot(&self) -> Option<Rc<dyn PedestrianOneShotClass>> {
        self.me.upgrade().map(|m| m as Rc<dyn PedestrianOneShotClass>)
    }
}
automaton_iface!(SC4PedestrianOneShotCom);
automaton_occupant!(SC4PedestrianOneShotCom);
automaton_com!(SC4PedestrianOneShotCom, [
    CLSID_PEDESTRIAN_ONE_SHOT => PedestrianOneShotClass as as_pedestrian_one_shot,
    CLSID_PEDESTRIAN => PedestrianClass as as_pedestrian,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

pedestrian_leaf!(
    /// Fire crew as a COM object, built from a fire truck. Its interface lookup is the pedestrian's. The crew's own class ID answers the class trait, following the crate's static-cast convention (`fire_truck::crew_from_automaton`).
    SC4SimFireCrewCom { ped: Pedestrian, c: SimFireCrew }
);
impl SC4SimFireCrewCom {
    /// `new SimFireCrew()` of the director: no truck (the director's argument is unused).
    pub fn new() -> Rc<Self> {
        Self::with_truck(None)
    }
    /// Builds the fire crew: the pedestrian base is initialised first, then the crew's members, with the truck reference count incremented.
    pub fn with_truck(truck: Option<Rc<dyn FireCrewTruck>>) -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            ped: Pedestrian::new(new_traffic_base()),
            c: SimFireCrew::new(truck),
            me: me.clone(),
        });
        crate::automata::publish_automaton(&rc);
        rc
    }
}
impl AutomatonSlots for SC4SimFireCrewCom {
    pedestrian_iface_common!(ped);
    /// Initialisation.
    fn slot_init(&self) -> bool {
        SimFireCrew::init(self)
    }
    /// Shutdown.
    fn slot_shutdown(&self) -> bool {
        SimFireCrew::shutdown(self)
    }
    /// Sets visibility from a boolean.
    fn slot_set_visible(&self, visible: bool) {
        SimFireCrew::set_visible(self, visible);
    }
    /// Serialises the object to an output stream without modifying it.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        SimFireCrew::write(self, os)
    }
    /// Reads the object from an input stream.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        SimFireCrew::read(self, is)
    }
    /// Returns the class identifier.
    fn slot_get_gzclsid(&self) -> u32 {
        self.c.get_gzclsid()
    }
    /// Handles an incoming message.
    fn slot_do_message(&self, msg: &MessageRef) -> bool {
        SimFireCrew::do_message(self, msg)
    }
}
pedestrian_classes!(SC4SimFireCrewCom, ped;
    automaton {
        /// Advances the animation by a tick count and a time step.
        fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
            SimFireCrew::do_animation_tick(self, ticks, dt)
        }
        /// Sets zoom and rotation.
        fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) {
            SimFireCrew::set_zoom_and_rotation(self, zoom, rotation);
        }
    }
);
impl SimFireCrewClass for SC4SimFireCrewCom {
    fn fire_crew(&self) -> &SimFireCrew {
        &self.c
    }
    fn message_target(&self) -> framework::message2::TargetRef {
        self.me.upgrade().expect("cSC4SimFireCrew alive") as framework::message2::TargetRef
    }
}
automaton_iface!(SC4SimFireCrewCom);
automaton_occupant!(SC4SimFireCrewCom);
automaton_com!(SC4SimFireCrewCom, [
    CLSID_SIM_FIRE_CREW => SimFireCrewClass as as_sim_fire_crew,
    CLSID_PEDESTRIAN => PedestrianClass as as_pedestrian,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

pedestrian_leaf!(
    /// Exposes the riot police as a COM object. The interface lookup is inherited from the pedestrian base, and the riot-police class identifier answers the class trait (static-cast convention).
    SC4RiotPoliceCom { ped: Pedestrian, c: RiotPolice }
);
impl SC4RiotPoliceCom {
    /// `new RiotPolice()` of the director: no car.
    pub fn new() -> Rc<Self> {
        Self::with_car(None)
    }
    /// Constructs the riot police: the pedestrian base is initialised first, then the members.
    pub fn with_car(car: Option<Rc<dyn crate::riot_police::RiotPoliceCar>>) -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            ped: Pedestrian::new(new_traffic_base()),
            c: RiotPolice::new(car),
            me: me.clone(),
        });
        crate::automata::publish_automaton(&rc);
        rc
    }
}
impl AutomatonSlots for SC4RiotPoliceCom {
    pedestrian_iface_common!(ped);
    /// Initialisation.
    fn slot_init(&self) -> bool {
        RiotPolice::init(self)
    }
    /// Shutdown.
    fn slot_shutdown(&self) -> bool {
        RiotPolice::shutdown(self)
    }
    /// Serialises the object to an output stream without modifying it.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        RiotPolice::write(self, os)
    }
    /// Reads the object from an input stream.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        RiotPolice::read(self, is)
    }
    /// Returns the class identifier.
    fn slot_get_gzclsid(&self) -> u32 {
        self.c.get_gzclsid()
    }
}
pedestrian_classes!(SC4RiotPoliceCom, ped;
    automaton {
        /// Advances the animation by a tick count and a time step.
        fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
            RiotPolice::do_animation_tick(self, ticks, dt)
        }
        /// Sets zoom and rotation.
        fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) {
            RiotPolice::set_zoom_and_rotation(self, zoom, rotation);
        }
    }
);
impl RiotPoliceClass for SC4RiotPoliceCom {
    fn riot_police(&self) -> &RiotPolice {
        &self.c
    }
}
automaton_iface!(SC4RiotPoliceCom);
automaton_occupant!(SC4RiotPoliceCom);
automaton_com!(SC4RiotPoliceCom, [
    CLSID_RIOT_POLICE => RiotPoliceClass as as_riot_police,
    CLSID_PEDESTRIAN => PedestrianClass as as_pedestrian,
    IID_TRAFFIC_AUTOMATON => TrafficAutomatonClass as as_traffic_automaton,
]);

// ---- Aircraft ---------------------------------------------------------------------------

/// `pub struct $name { $($field)*, me }` for the leaves over a direct Automaton.
macro_rules! plain_leaf {
    ($(#[$m:meta])* $name:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        $(#[$m])*
        pub struct $name {
            $(pub $field: $ty,)*
            me: Weak<Self>,
        }
    };
}

plain_leaf!(
    /// Exposes the aircraft as a COM object. interface answers the aircraft's own class identifier first, then the automaton base's.
    SC4AircraftCom { c: Aircraft }
);
impl SC4AircraftCom {
    /// Constructs an aircraft: the automaton base is built first with a zero argument and a key, then the aircraft's own members.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self { c: Aircraft::new(new_automaton_base()), me: me.clone() });
        crate::automata::publish_automaton(&rc);
        rc
    }
}
impl AutomatonSlots for SC4AircraftCom {
    /// Initialisation.
    fn slot_init(&self) -> bool {
        self.c.init(self)
    }
    /// Shutdown.
    fn slot_shutdown(&self) -> bool {
        self.c.shutdown(self)
    }
    /// Serialises the object to an output stream without modifying it.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        self.c.write(self, os)
    }
    /// Reads the object from an input stream.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        self.c.read(self, is)
    }
    /// Returns the class identifier.
    fn slot_get_gzclsid(&self) -> u32 {
        self.c.get_gzclsid()
    }
}
impl AutomatonClass for SC4AircraftCom {
    fn automaton(&self) -> &Automaton {
        &self.c.automaton
    }
    fn as_class(&self) -> &dyn AutomatonClass {
        self
    }
    fn me_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn AutomatonInterface>)
    }
    fn me_serializable(&self) -> Option<Rc<dyn ::av_iface::Serializable>> {
        self.me.upgrade().map(|m| m as Rc<dyn ::av_iface::Serializable>)
    }
    fn me_message_target(&self) -> Option<::framework::message2::TargetRef> {
        self.me.upgrade().map(|m| m as ::framework::message2::TargetRef)
    }
    /// Advances the animation by a tick count and a time step.
    fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        self.c.do_animation_tick(self, ticks, dt)
    }
    /// Handles entering an automaton state.
    fn handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        self.c.handle_enter_state(self, s);
    }
    /// Handles exiting an automaton state; the state may be absent.
    fn handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
        self.c.handle_exit_state(self, s);
    }
    /// Performs the per-tick update for player-driven movement, given the elapsed time.
    fn do_player_drive_tick(&self, dt: f32) -> bool {
        self.c.do_player_drive_tick(self, dt)
    }
}
impl AircraftClass for SC4AircraftCom {
    fn aircraft(&self) -> &Aircraft {
        &self.c
    }
    fn me_aircraft(&self) -> Option<Rc<dyn AircraftClass>> {
        self.me.upgrade().map(|m| m as Rc<dyn AircraftClass>)
    }
}
automaton_iface!(SC4AircraftCom);
automaton_occupant!(SC4AircraftCom);
automaton_com!(SC4AircraftCom, [
    CLSID_AIRCRAFT => AircraftClass as as_aircraft,
]);

// ---- Helicopter -------------------------------------------------------------------------

plain_leaf!(
    /// Exposes the helicopter as a COM object. The interface lookup is inherited from the aircraft base and answers the aircraft's class identifier; the helicopter's own class identifier answers the class trait (static-cast convention).
    SC4HelicopterCom { ac: Aircraft, c: Helicopter }
);
impl SC4HelicopterCom {
    /// Constructs a helicopter: the aircraft base is built first, then the helicopter's members and its own base fields.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| {
            let ac = Aircraft::new(new_automaton_base());
            let c = Helicopter::new(&ac.automaton);
            Self { ac, c, me: me.clone() }
        });
        crate::automata::publish_automaton(&rc);
        rc
    }
}
impl AutomatonSlots for SC4HelicopterCom {
    /// Initialisation.
    fn slot_init(&self) -> bool {
        self.c.init(self)
    }
    /// Shutdown.
    fn slot_shutdown(&self) -> bool {
        self.c.shutdown(self)
    }
    /// Sets orientation from three floats.
    fn slot_set_orientation(&self, orientation: &[f32; 3]) {
        self.c.set_orientation(self, orientation);
    }
    /// Returns the call number.
    fn slot_get_call_number(&self) -> u16 {
        self.c.get_call_number()
    }
    /// Sets the call number.
    fn slot_set_call_number(&self, number: u16) {
        self.c.set_call_number(number);
    }
    /// Sets the dispatch state.
    fn slot_set_dispatch_state(&self, state: DispatchManagerDispatchState) {
        self.c.set_dispatch_state(self, state.0);
    }
    /// Returns the dispatch state.
    fn slot_get_dispatch_state(&self) -> DispatchManagerDispatchState {
        self.c.get_dispatch_state()
    }
    /// Serialises the object to an output stream without modifying it.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        self.c.write(self, os)
    }
    fn slot_read(&self, is: &dyn IStream) -> bool {
        self.c.read(self, is)
    }
    fn slot_get_gzclsid(&self) -> u32 {
        self.c.get_gzclsid()
    }
}
impl AutomatonClass for SC4HelicopterCom {
    fn automaton(&self) -> &Automaton {
        &self.ac.automaton
    }
    fn as_class(&self) -> &dyn AutomatonClass {
        self
    }
    fn me_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn AutomatonInterface>)
    }
    fn me_serializable(&self) -> Option<Rc<dyn ::av_iface::Serializable>> {
        self.me.upgrade().map(|m| m as Rc<dyn ::av_iface::Serializable>)
    }
    fn me_message_target(&self) -> Option<::framework::message2::TargetRef> {
        self.me.upgrade().map(|m| m as ::framework::message2::TargetRef)
    }
    framework::delegate! { to self.c, hooks self;
        fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool;
        fn load_models(&self) -> bool;
        fn update_effects(&self) -> bool;
        fn handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>);
    }
    fn handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
        self.c.handle_exit_state(self, s);
    }
    fn do_player_drive_tick(&self, dt: f32) -> bool {
        self.c.do_player_drive_tick(self, dt)
    }
    /// Translates player drive commands into the drive state, looked up by offset (`HeliPlayerDrive`).
    fn translate_player_drive_commands(&self, s: &mut AutomataStatePlayerDrive, dt: f32) -> bool {
        self.c.translate_player_drive_commands(self, s, dt)
    }
}
impl AircraftClass for SC4HelicopterCom {
    fn aircraft(&self) -> &Aircraft {
        &self.ac
    }
    fn me_aircraft(&self) -> Option<Rc<dyn AircraftClass>> {
        self.me.upgrade().map(|m| m as Rc<dyn AircraftClass>)
    }
    fn place_self(&self) -> bool {
        self.c.place_self(self)
    }
}
impl HelicopterClass for SC4HelicopterCom {
    fn helicopter(&self) -> &Helicopter {
        &self.c
    }
    fn as_heli_class(&self) -> &dyn HelicopterClass {
        self
    }
}
automaton_iface!(SC4HelicopterCom);
automaton_occupant!(SC4HelicopterCom);
automaton_com!(SC4HelicopterCom, [
    CLSID_HELICOPTER => HelicopterClass as as_helicopter,
    CLSID_AIRCRAFT => AircraftClass as as_aircraft,
]);

// ---- Blimp ------------------------------------------------------------------------------

plain_leaf!(
    /// The blimp has no CLSID of its own. The interface lookup is inherited from the aircraft base, which answers CLSID `0xc96e75dc`, then the automaton base's.
    SC4BlimpCom { c: Blimp }
);
impl SC4BlimpCom {
    /// Builds the aircraft base over the automaton base (key 0), then initialises the blimp-specific fields.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self { c: Blimp::new(Aircraft::new(new_automaton_base())), me: me.clone() });
        crate::automata::publish_automaton(&rc);
        rc
    }
}
impl AutomatonSlots for SC4BlimpCom {
    fn slot_init(&self) -> bool {
        self.c.init(self)
    }
    fn slot_shutdown(&self) -> bool {
        self.c.aircraft.shutdown(self)
    }
    fn slot_write(&self, os: &dyn OStream) -> bool {
        self.c.aircraft.write(self, os)
    }
    fn slot_read(&self, is: &dyn IStream) -> bool {
        self.c.aircraft.read(self, is)
    }
    fn slot_get_gzclsid(&self) -> u32 {
        self.c.aircraft.get_gzclsid()
    }
}
impl AutomatonClass for SC4BlimpCom {
    fn automaton(&self) -> &Automaton {
        &self.c.aircraft.automaton
    }
    fn as_class(&self) -> &dyn AutomatonClass {
        self
    }
    fn me_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn AutomatonInterface>)
    }
    fn me_serializable(&self) -> Option<Rc<dyn Serializable>> {
        self.me.upgrade().map(|m| m as Rc<dyn Serializable>)
    }
    fn me_message_target(&self) -> Option<::framework::message2::TargetRef> {
        self.me.upgrade().map(|m| m as ::framework::message2::TargetRef)
    }
    fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        self.c.do_animation_tick(ticks, dt)
    }
    fn handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        self.c.aircraft.handle_enter_state(self, s);
    }
    fn handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
        self.c.aircraft.handle_exit_state(self, s);
    }
    fn do_player_drive_tick(&self, dt: f32) -> bool {
        self.c.aircraft.do_player_drive_tick(self, dt)
    }
}
impl AircraftClass for SC4BlimpCom {
    fn aircraft(&self) -> &Aircraft {
        &self.c.aircraft
    }
    fn me_aircraft(&self) -> Option<Rc<dyn AircraftClass>> {
        self.me.upgrade().map(|m| m as Rc<dyn AircraftClass>)
    }
}
impl BlimpClass for SC4BlimpCom {
    fn blimp(&self) -> &Blimp {
        &self.c
    }
}
automaton_iface!(SC4BlimpCom);
automaton_occupant!(SC4BlimpCom);
automaton_com!(SC4BlimpCom, [
    CLSID_AIRCRAFT => AircraftClass as as_aircraft,
]);

// ---- Airplane ---------------------------------------------------------------------------

plain_leaf!(
    /// The interface lookup is inherited from the aircraft base (CLSID `0xc96e75dc`). The airplane's own CLSID `0xcbeb4f62` answers the class trait, using the static-cast convention.
    SC4AirplaneCom { ac: Aircraft, c: Airplane }
);
impl SC4AirplaneCom {
    /// Builds the aircraft base first, then the airplane's own members.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| {
            let ac = Aircraft::new(new_automaton_base());
            let c = Airplane::new(&ac.automaton);
            Self { ac, c, me: me.clone() }
        });
        crate::automata::publish_automaton(&rc);
        rc
    }
}
impl AutomatonSlots for SC4AirplaneCom {
    fn slot_init(&self) -> bool {
        self.c.init(self)
    }
    fn slot_shutdown(&self) -> bool {
        self.c.shutdown(self)
    }
    fn slot_set_orientation(&self, orientation: &[f32; 3]) {
        self.c.set_orientation(self, orientation);
    }
    fn slot_get_call_number(&self) -> u16 {
        self.c.get_call_number()
    }
    fn slot_set_call_number(&self, number: u16) {
        self.c.set_call_number(number);
    }
    fn slot_set_dispatch_state(&self, state: DispatchManagerDispatchState) {
        self.c.set_dispatch_state(self as &dyn AirplaneClass, state.0);
    }
    fn slot_get_dispatch_state(&self) -> DispatchManagerDispatchState {
        DispatchManagerDispatchState(self.c.get_dispatch_state())
    }
    fn slot_handle_player_drive_command(&self, command: Automaton_ePlayerDriveCommand, was_handled: bool) -> bool {
        self.c.handle_player_drive_command(self as &dyn AirplaneClass, command.0, was_handled)
    }
    fn slot_write(&self, os: &dyn OStream) -> bool {
        self.c.write(self, os)
    }
    fn slot_read(&self, is: &dyn IStream) -> bool {
        self.c.read(self, is)
    }
    fn slot_get_gzclsid(&self) -> u32 {
        self.c.get_gzclsid()
    }
    /// Returns true; the message is ignored.
    fn slot_do_message(&self, _msg: &MessageRef) -> bool {
        self.c.do_message()
    }
}
impl AutomatonClass for SC4AirplaneCom {
    fn automaton(&self) -> &Automaton {
        &self.ac.automaton
    }
    fn as_class(&self) -> &dyn AutomatonClass {
        self
    }
    fn me_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn AutomatonInterface>)
    }
    fn me_serializable(&self) -> Option<Rc<dyn ::av_iface::Serializable>> {
        self.me.upgrade().map(|m| m as Rc<dyn ::av_iface::Serializable>)
    }
    fn me_message_target(&self) -> Option<::framework::message2::TargetRef> {
        self.me.upgrade().map(|m| m as ::framework::message2::TargetRef)
    }
    fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        self.c.do_animation_tick(self as &dyn AirplaneClass, ticks, dt)
    }
    fn update_effects(&self) -> bool {
        self.c.update_effects(self as &dyn AirplaneClass)
    }
    fn handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        self.c.handle_enter_state(self as &dyn AirplaneClass, s);
    }
    fn handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
        self.c.handle_exit_state(self as &dyn AirplaneClass, s);
    }
    fn do_player_drive_tick(&self, dt: f32) -> bool {
        self.c.do_player_drive_tick(self as &dyn AirplaneClass, dt)
    }
    /// Translates player-drive commands for the state located by offset (`HeliPlayerDrive`).
    fn translate_player_drive_commands(&self, s: &mut AutomataStatePlayerDrive, dt: f32) -> bool {
        self.c.translate_player_drive_commands(self as &dyn AirplaneClass, s, dt)
    }
}
impl AircraftClass for SC4AirplaneCom {
    fn aircraft(&self) -> &Aircraft {
        &self.ac
    }
    fn me_aircraft(&self) -> Option<Rc<dyn AircraftClass>> {
        self.me.upgrade().map(|m| m as Rc<dyn AircraftClass>)
    }
}
impl AirplaneClass for SC4AirplaneCom {
    fn airplane(&self) -> &Airplane {
        &self.c
    }
}
automaton_iface!(SC4AirplaneCom);
automaton_occupant!(SC4AirplaneCom);
automaton_com!(SC4AirplaneCom, [
    CLSID_AIRPLANE => AirplaneClass as as_airplane,
    CLSID_AIRCRAFT => AircraftClass as as_aircraft,
]);

// ---- Watercraft -------------------------------------------------------------------------

plain_leaf!(
    /// Watercraft exposed as a COM object. Its interface answers the watercraft's own CLSID 0x096e75f5 first, then the automaton's interface.
    SC4WatercraftCom { c: Watercraft }
);
impl SC4WatercraftCom {
    /// Creates a new watercraft and returns it as a reference-counted handle.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self { c: Watercraft::new(), me: me.clone() });
        crate::automata::publish_automaton(&rc);
        rc
    }
}
impl AutomatonSlots for SC4WatercraftCom {
    /// Initialises the watercraft.
    fn slot_init(&self) -> bool {
        Watercraft::init(self)
    }
    /// Shuts the watercraft down.
    fn slot_shutdown(&self) -> bool {
        Watercraft::shutdown(self)
    }
    /// Move-to operation taking two optional 3-float vectors.
    fn slot_move_to(&self, start: Option<&[f32; 3]>, end: Option<&[f32; 3]>) -> bool {
        Watercraft::move_to(self, start, end)
    }
    /// Writes the watercraft's state to an output stream.
    fn slot_write(&self, os: &dyn OStream) -> bool {
        Watercraft::write(self, os)
    }
    /// Reads the watercraft's state from an input stream.
    fn slot_read(&self, is: &dyn IStream) -> bool {
        Watercraft::read(self, is)
    }
    /// Returns the watercraft's class identifier.
    fn slot_get_gzclsid(&self) -> u32 {
        self.c.get_gzclsid()
    }
    /// Handles an incoming message.
    fn slot_do_message(&self, msg: &MessageRef) -> bool {
        Watercraft::do_message(self, msg)
    }
}
impl AutomatonClass for SC4WatercraftCom {
    fn automaton(&self) -> &Automaton {
        &self.c.base
    }
    fn as_class(&self) -> &dyn AutomatonClass {
        self
    }
    fn me_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn AutomatonInterface>)
    }
    fn me_serializable(&self) -> Option<Rc<dyn ::av_iface::Serializable>> {
        self.me.upgrade().map(|m| m as Rc<dyn ::av_iface::Serializable>)
    }
    fn me_message_target(&self) -> Option<::framework::message2::TargetRef> {
        self.me.upgrade().map(|m| m as ::framework::message2::TargetRef)
    }
    /// Advances animation by a tick count and elapsed time.
    fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        Watercraft::do_animation_tick(self, ticks, dt)
    }
    /// Returns extra text for debug display.
    fn get_debug_extra_text(&self) -> EngineString {
        EngineString::from_str(&self.c.get_debug_extra_text())
    }
    /// Advances the current state by the elapsed time `dt`.
    fn do_state_tick(&self, dt: f32) -> bool {
        Watercraft::do_state_tick(self, dt)
    }
    /// Runs when the watercraft enters a state.
    fn handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        Watercraft::handle_enter_state(self, s);
    }
    /// Runs when the watercraft exits a state; the state may be absent.
    fn handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
        Watercraft::handle_exit_state(self, s);
    }
    /// Advances player-drive control by the elapsed time `dt`.
    fn do_player_drive_tick(&self, dt: f32) -> bool {
        Watercraft::do_player_drive_tick(self, dt)
    }
    /// Translates player-drive commands for the state located by offset (`HeliPlayerDrive`).
    fn translate_player_drive_commands(&self, s: &mut AutomataStatePlayerDrive, dt: f32) -> bool {
        Watercraft::translate_player_drive_commands(self, s, dt)
    }
}
impl WatercraftClass for SC4WatercraftCom {
    fn watercraft(&self) -> &Watercraft {
        &self.c
    }
    fn me_watercraft(&self) -> Option<Rc<dyn WatercraftClass>> {
        self.me.upgrade().map(|m| m as Rc<dyn WatercraftClass>)
    }
    fn message_target(&self) -> framework::message2::TargetRef {
        self.me.upgrade().expect("cSC4Watercraft alive") as framework::message2::TargetRef
    }
}
automaton_iface!(SC4WatercraftCom);
automaton_occupant!(SC4WatercraftCom);
automaton_com!(SC4WatercraftCom, [
    CLSID_WATERCRAFT => WatercraftClass as as_watercraft,
]);

#[cfg(test)]
mod tests;

#[cfg(test)]
mod state_tests {
    use super::*;
    use crate::helicopter::HelicopterState;
    use crate::pedestrian::{PedestrianManagerState, PedestrianOneShotState, PedestrianState};
    use crate::train::{TrainCarState, TrainState};
    use crate::vehicle::VehicleState;

    // The leaf classes hold no plain-data cells of their own; the bases they build keep theirs in
    // `Send + Sync` state structs.
    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<VehicleState>();
        ok::<TrainCarState>();
        ok::<TrainState>();
        ok::<HelicopterState>();
        ok::<PedestrianState>();
        ok::<PedestrianOneShotState>();
        ok::<PedestrianManagerState>();
    };

    #[test]
    fn leaf_vehicle_base_starts_with_default_state() {
        let v = new_vehicle_base();
        assert_eq!(*v.st.borrow(), VehicleState::default());
    }

    #[test]
    fn leaf_vehicle_base_accessors_round_trip_without_borrow_panics() {
        let v = new_vehicle_base();
        v.put_trailer_distance(2.0);
        v.put_trailer_distance(v.trailer_distance() * 2.0);
        assert_eq!(v.trailer_distance(), 4.0);
    }

    #[test]
    fn leaf_helicopter_fields_start_with_default_state() {
        let h = Helicopter::fields();
        assert_eq!(*h.st.borrow(), HelicopterState::default());
    }
}
