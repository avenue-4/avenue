//! The COM leaves of the automata managers: one object per class, exposing the interfaces its interface lookup hands out: `AutomataManagerInterface`, `MessageTarget`, `Serializable` and `MessageTarget2Interface`.
//! Each manager's vtable is reproduced in two layers. [`ManagerSlots`] has one `slot_*` method per `AutomataManagerInterface` slot, whose default body is the base manager's behaviour. Each leaf overrides the slots where its own vtable differs. `automata_manager_iface!` makes the `impl AutomataManagerInterface` that forwards every slot to the leaf's `ManagerSlots`.

#![allow(clippy::too_many_arguments)]

#[cfg(test)]
use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::libcxx::{ByAddress, UnorderedSet};
use framework::message2::{MessageRef, TargetRef};

use crate::aircraft::AircraftManager;
use crate::automata::AutomataManager;
use crate::pedestrian::PedestrianManager;
use crate::traffic_automata::TrafficAutomataManager;
use crate::vehicle::VehicleManager;
use crate::watercraft::WatercraftManager;

/// The slots of a manager's AutomataManagerInterface vtable (see the module doc).
pub trait ManagerSlots {
    /// The AutomataManager part.
    fn mgr(&self) -> &AutomataManager;
    /// `this` as AutomataManagerInterface (the `(*this)->slot` calls of the bodies).
    fn this(&self) -> &dyn AutomataManagerInterface;
    /// The message target face (as `MessageTarget2Interface`) that Init and Shutdown register on spMS2.
    fn target(&self) -> TargetRef;
    /// Default body, the base manager's `Init`.
    fn slot_init(&self) -> bool {
        self.mgr().init(self.this(), &self.target())
    }
    /// Default body, the base manager's `Shutdown`.
    fn slot_shutdown(&self) -> bool {
        self.mgr().shutdown(self.this(), &self.target())
    }
    /// Default body, the base manager's `Activate`.
    fn slot_activate(&self, active: bool) -> bool {
        self.mgr().activate(active)
    }
    /// Default body, the base manager's `IsActive`.
    fn slot_is_active(&self) -> bool {
        self.mgr().is_active()
    }
    /// Default body, the base manager's `AddAutomaton`.
    fn slot_add_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        self.mgr().add_automaton(self.this(), automaton)
    }
    /// Default body, the base manager's `RemoveAutomaton`.
    fn slot_remove_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, force: bool) -> bool {
        self.mgr().remove_automaton(self.this(), automaton, force)
    }
    /// Default body, the base manager's `Pause`.
    fn slot_pause(&self) {
        self.mgr().pause();
    }
    /// Default body, the base manager's `Resume`.
    fn slot_resume(&self) {
        self.mgr().resume();
    }
    /// Default body, the base manager's `IsPaused`.
    fn slot_is_paused(&self) -> bool {
        self.mgr().is_paused()
    }
    /// Default body, the base manager's `GetAutomataCount`.
    fn slot_get_automata_count(&self) -> i32 {
        self.mgr().get_automata_count()
    }
    /// Default body, the base manager's `IsDrivingMode`.
    fn slot_is_driving_mode(&self) -> bool {
        self.mgr().is_driving_mode()
    }
    /// Default body, the base manager's `GetMinZoom`.
    fn slot_get_min_zoom(&self) -> i32 {
        self.mgr().get_min_zoom()
    }
    /// Default body, the base manager's `CreateAutomaton`.
    fn slot_create_automaton(
        &self,
        group: u32,
        position: &Vector3,
        flags: u32,
        resource_key: &PersistResourceKey,
        target: Option<&Rc<dyn MessageTarget2Interface>>,
        priority: u8,
        offset: Option<&Vector3>,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.mgr().create_automaton(self.this(), group, position, flags, resource_key, target, priority, offset)
    }
    /// Default body, the base manager's `GetRandomCreationPoint`.
    fn slot_get_random_creation_point(
        &self,
        group: u32,
        center: &Vector3,
        min_radius: f32,
        max_radius: f32,
        out_point: &mut Vector3,
        attempts: u32,
        out_extra: Option<&mut Vector3>,
    ) -> bool {
        // The port's body has no `Vector3*` out (a6): the base never writes it.
        let _ = out_extra;
        self.mgr().get_random_creation_point(self.this(), group, center, min_radius, max_radius, out_point, attempts)
    }
    /// Default body, the base manager's `Dispatch` (new-automaton variant).
    fn slot_dispatch_new(
        &self,
        _a0: u32,
        _a1: &tDispatchLocation,
        _a2: &tDispatchLocation,
        _a3: u32,
        _a4: u8,
        _a5: &PersistResourceKey,
        _a6: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.mgr().dispatch_new()
    }
    /// Default body, the base manager's `Dispatch` (existing-automaton variant).
    fn slot_dispatch_existing(
        &self,
        _a0: Option<&Rc<dyn AutomatonInterface>>,
        _a1: &tDispatchLocation,
        _a2: &tDispatchLocation,
        _a3: u32,
        _a4: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.mgr().dispatch_existing()
    }
    /// Default body, the base manager's `TranslateDispatchLocation` (rectangle variant).
    fn slot_translate_dispatch_location_rect(
        &self,
        location: &tDispatchLocation,
        out_rect: &mut GridRect<i32>,
    ) -> bool {
        self.mgr().translate_dispatch_location_rect(location, out_rect)
    }
    /// Default body, the base manager's `TranslateDispatchLocation` (point variant).
    fn slot_translate_dispatch_location_point(&self, location: &tDispatchLocation, out_point: &mut Vector3) -> bool {
        self.mgr().translate_dispatch_location_point(location, out_point)
    }
    /// Default body, the base manager's `ChaseAutomaton` (automaton variant).
    fn slot_chase_automaton(
        &self,
        automaton: Option<&Rc<dyn AutomatonInterface>>,
        target: Option<&Rc<dyn AutomatonInterface>>,
    ) -> bool {
        self.mgr().chase_automaton(automaton, target)
    }
    /// Default body, the base manager's `ChaseAutomaton` (group variant).
    fn slot_chase_automaton_by_group(
        &self,
        group: u32,
        radius: f32,
        target: Option<&Rc<dyn AutomatonInterface>>,
        force: bool,
    ) -> bool {
        self.mgr().chase_automaton_by_group(self.this(), group, radius, target, force)
    }
    /// Default body, the base manager's `SetMaxCount`.
    fn slot_set_max_count(&self, count: i32) {
        self.mgr().set_max_count(self.this(), count);
    }
    /// Default body, the base manager's `HandleTuningParametersChanged`.
    fn slot_handle_tuning_parameters_changed(&self) -> bool {
        self.mgr().handle_tuning_parameters_changed()
    }
    /// Default body, the base manager's `ChooseRandomExemplar`.
    fn slot_choose_random_exemplar(
        &self,
        group: u32,
        layer: AutomataManager_PopulateLayer,
        min_wealth: i32,
        max_wealth: i32,
    ) -> Option<Rc<AutomataManagerExemplarData>> {
        self.mgr().choose_random_exemplar(group, layer, min_wealth, max_wealth)
    }
    /// Default body, the base manager's `ChooseRandomExemplarByFilter`.
    fn slot_choose_random_exemplar_by_filter(
        &self,
        group: u32,
        filter_a: u32,
        filter_b: u32,
        filter_c: u32,
        filter_d: u32,
    ) -> Option<Rc<AutomataManagerExemplarData>> {
        self.mgr().choose_random_exemplar_by_filter(group, filter_a, filter_b, filter_c, filter_d)
    }
    /// Default body, the base manager's `ChooseExemplarByCrimeType`.
    fn slot_choose_exemplar_by_crime_type(
        &self,
        group: u32,
        crime_type: u32,
        layer: AutomataManager_PopulateLayer,
    ) -> Option<Rc<AutomataManagerExemplarData>> {
        self.mgr().choose_exemplar_by_crime_type(group, crime_type, layer)
    }
    /// Default body, the base manager's `GetExemplarData`.
    fn slot_get_exemplar_data(&self) -> std::cell::RefMut<'_, Vec<Rc<AutomataManagerExemplarData>>> {
        self.mgr().get_exemplar_data()
    }
    /// Default body, the base manager's `GetExemplarDataMap`.
    fn slot_get_exemplar_data_map(&self) -> std::cell::RefMut<'_, BTreeMap<u32, Vec<u32>>> {
        self.mgr().get_exemplar_data_map()
    }
    /// Default body, the base manager's `CanCreateGroup`.
    fn slot_can_create_group(&self, group: u32) -> bool {
        self.mgr().can_create_group(group)
    }
    /// Default body, the base manager's `TrackAutomataGroupInstances`.
    fn slot_track_automata_group_instances(&self, group: u32, track: bool) -> bool {
        self.mgr().track_automata_group_instances(self.this(), group, track)
    }
    /// Default body, the base manager's `GetInstancesOfGroup`.
    fn slot_get_instances_of_group(
        &self,
        group: u32,
        out_instances: &mut UnorderedSet<ByAddress<Rc<dyn AutomatonInterface>>, AutomataManagerAutomatonPtrHash>,
    ) -> bool {
        self.mgr().get_instances_of_group(group, out_instances)
    }
    /// Default body, the base manager's `ReleaseAutomatonSet`.
    fn slot_release_automaton_set(
        &self,
        out_set: &mut UnorderedSet<ByAddress<Rc<dyn AutomatonInterface>>, AutomataManagerAutomatonPtrHash>,
    ) {
        self.mgr().release_automaton_set(out_set);
    }
    /// Default body, the base manager's `SetCameraFollow`.
    fn slot_set_camera_follow(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) {
        self.mgr().set_camera_follow(self.this(), automaton);
    }
    /// Default body, the base manager's `IsCameraFollowUpdating`.
    fn slot_is_camera_follow_updating(&self) -> bool {
        self.mgr().is_camera_follow_updating()
    }
    /// Default body, the base manager's `GetSourceBuildingCount`.
    fn slot_get_source_building_count(&self, group: u32) -> i32 {
        self.mgr().get_source_building_count(group)
    }
    /// Default body, the base manager's `GetSourceBuildingCountForAutomataGroup`.
    fn slot_get_source_building_count_for_automata_group(&self, group: u32) -> i32 {
        self.mgr().get_source_building_count_for_automata_group(group)
    }
    /// Default body, the base manager's `Write`.
    fn slot_write(&self, stream: &dyn OStream) -> bool {
        self.mgr().write(stream)
    }
    /// Default body, the base manager's `Read`.
    fn slot_read(&self, stream: &dyn IStream) -> bool {
        self.mgr().read(self.this(), stream)
    }
    /// Default body, the base manager's `GetCLSID`.
    fn slot_get_gzclsid(&self) -> i32 {
        self.mgr().get_gzclsid().cast_signed()
    }
    /// Default body, the base manager's `StaticInit`.
    fn slot_static_init(&self) -> bool {
        self.mgr().static_init()
    }
    /// The default static-shutdown handler of the automata manager.
    fn slot_static_shutdown(&self) -> bool {
        self.mgr().static_shutdown(self.this())
    }
    /// The default `DoMessage` handler of the automata manager, taking a `Message`.
    fn slot_do_message(&self, msg: &mut Message) -> bool {
        self.mgr().do_message_gz(msg)
    }
    /// The default `DoMessage` handler for message2 references.
    fn slot_do_message_2(&self, msg: Option<&Rc<dyn Message2>>) -> bool {
        self.do_message2_ref(&to_message_ref(msg.expect("cIGZMessage2* null (the original dereferences it)")))
    }
    /// The same slot 46, with the message as the `framework::message2` message (what the message-target-2 face delivers). The default is used unless the leaf overrides it.
    fn do_message2_ref(&self, msg: &MessageRef) -> bool {
        self.mgr().do_message_2(self.this(), msg)
    }
    /// The default check for whether an automaton is onscreen.
    fn slot_is_automaton_onscreen(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        self.mgr().is_automaton_onscreen(automaton)
    }
    /// The default clock multiplier for a populate layer, returned as f32.
    fn slot_get_clock_multiplier(&self, layer: AutomataManager_PopulateLayer) -> f32 {
        self.mgr().get_clock_multiplier(layer)
    }
    /// The default handler that posts a notification message.
    fn slot_post_notification_message(
        &self,
        message_id: u32,
        handler: Option<&Rc<dyn AutomatonInterface>>,
        param_one: u32,
        param_two: u32,
    ) {
        self.mgr().post_notification_message(message_id, handler, param_one, param_two);
    }
    /// The default lookup of an exemplar from a model key.
    fn slot_find_exemplar_from_model_key(
        &self,
        model_key: &PersistResourceKey,
    ) -> Option<Rc<AutomataManagerExemplarData>> {
        self.mgr().find_exemplar_from_model_key(model_key)
    }
    /// The default automata destruction.
    fn slot_destroy_automata(&self) -> bool {
        self.mgr().destroy_automata(self.this())
    }
    /// The default internal automaton creation.
    fn slot_create_automaton_internal(
        &self,
        x: u32,
        y: u32,
        key: &PersistResourceKey,
        exemplar: Option<&AutomataManagerExemplarData>,
        flags: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.mgr().create_automaton_internal(self.this(), x, y, key, exemplar, flags)
    }
    /// The default adjustment of the count for an automaton.
    fn slot_adjust_count_for_automaton(&self, count_kind: u8) -> bool {
        self.mgr().adjust_count_for_automaton(count_kind)
    }
    /// The default handler for view changes.
    fn slot_handle_view_changed(&self) -> bool {
        self.mgr().handle_view_changed(self.this())
    }
    /// The default handler for view zoom changes.
    fn slot_handle_view_zoom_changed(&self, zoom_from: i32, zoom_to: i32) -> bool {
        self.mgr().handle_view_zoom_changed(self.this(), zoom_from, zoom_to)
    }
    /// The default handler for view filter changes.
    fn slot_handle_view_filter_changed(
        &self,
        old_filter: Option<&ViewFilterInformation>,
        new_filter: Option<&ViewFilterInformation>,
    ) -> bool {
        self.mgr().handle_view_filter_changed(old_filter, new_filter)
    }
    /// The default handler for inserting a network occupant.
    fn slot_handle_insert_network_occupant(&self, occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        self.mgr().handle_insert_network_occupant(occupant)
    }
    /// The default handler for removing a network occupant.
    fn slot_handle_remove_network_occupant(&self, occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        self.mgr().handle_remove_network_occupant(occupant)
    }
    /// The default handler for a new building.
    fn slot_handle_new_building(&self, building: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        self.mgr().handle_new_building(building)
    }
    /// The default handler for inserting an occupant.
    fn slot_handle_insert_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.mgr().handle_insert_occupant(self.this(), occupant)
    }
    /// The default handler for removing an occupant.
    fn slot_handle_remove_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.mgr().handle_remove_occupant(self.this(), occupant)
    }
    /// The default post-city-init handler.
    fn slot_handle_post_city_init(&self) {
        self.mgr().handle_post_city_init(self.this());
    }
    /// The default handler for removing a controller.
    fn slot_handle_remove_controller(&self, controller: Option<&Rc<dyn AutomataControllerInterface>>) -> bool {
        self.mgr().handle_remove_controller(controller)
    }
    /// The default handler for render property changes.
    fn slot_handle_render_properties_changed(&self) -> bool {
        self.mgr().handle_render_properties_changed()
    }
    /// The default handler for occupant group changes.
    fn slot_handle_occupant_group_changed(&self, occupant: Option<&Rc<dyn AutomatonInterface>>) {
        self.mgr().handle_occupant_group_changed(occupant);
    }
    /// The default update of zoom and rotation.
    fn slot_update_zoom_and_rotation(&self) -> bool {
        self.mgr().update_zoom_and_rotation(self.this())
    }
    /// The default internal handler for adding an automaton.
    fn slot_add_automaton_internal(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        self.mgr().add_automaton_internal(automaton)
    }
    /// The default internal handler for removing an automaton.
    fn slot_remove_automaton_internal(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        self.mgr().remove_automaton_internal(automaton)
    }
    /// The default animation tick, taking a u32 and an f32.
    fn slot_do_animation_tick(&self, tick_count: u32, elapsed: f32) -> bool {
        self.mgr().do_animation_tick(self.this(), tick_count, elapsed)
    }
    /// The default camera-follow update, taking an f32.
    fn slot_update_camera_follow(&self, elapsed: f32) {
        self.mgr().update_camera_follow(elapsed);
    }
    /// The default seeding of the tracked buildings map.
    fn slot_seed_tracked_buildings_map(&self) {
        self.mgr().seed_tracked_buildings_map();
    }
    /// The default exemplar scan.
    fn slot_scan_exemplars(&self) -> bool {
        self.mgr().scan_exemplars(self.this())
    }
    /// The default initialisation of exemplar data.
    fn slot_init_exemplar_data(
        &self,
        out_exemplar_data: &mut AutomataManagerExemplarData,
        source_exemplar: Option<&Rc<dyn ResExemplarInterface>>,
    ) -> bool {
        self.mgr().init_exemplar_data(out_exemplar_data, source_exemplar)
    }
}

/// A Message2 of the av_iface (`framework::message`) as the `framework::message2` message the
/// ported bodies read: the same type and the three data words.
pub fn to_message_ref(m: &Rc<dyn Message2>) -> MessageRef {
    use framework::message2::Message2 as _;
    let r = framework::message2::StandardMessage::with_type(m.get_type());
    r.set_data(1, m.get_data1());
    r.set_data(2, m.get_data2());
    r.set_data(3, m.get_data3());
    r
}

/// `impl AutomataManagerInterface for $t`: every slot to `<$t as ManagerSlots>::slot_*`.
macro_rules! automata_manager_iface {
    ($t:ty) => {
        impl AutomataManagerInterface for $t {
            fn self_manager(&self) -> Option<::std::rc::Rc<dyn AutomataManagerInterface>> {
                self.me.upgrade().map(|m| m as ::std::rc::Rc<dyn AutomataManagerInterface>)
            }
            fn self_message_target(&self) -> Option<::std::rc::Rc<dyn av_win::rz::MessageTarget>> {
                self.me.upgrade().map(|m| m as ::std::rc::Rc<dyn av_win::rz::MessageTarget>)
            }
            fn init(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_init(self)
            }
            fn shutdown(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_shutdown(self)
            }
            fn activate(&self, active: bool) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_activate(self, active)
            }
            fn is_active(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_is_active(self)
            }
            fn add_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_add_automaton(self, automaton)
            }
            fn remove_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, force: bool) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_remove_automaton(self, automaton, force)
            }
            fn pause(&self) {
                $crate::manager_leaves::ManagerSlots::slot_pause(self)
            }
            fn resume(&self) {
                $crate::manager_leaves::ManagerSlots::slot_resume(self)
            }
            fn is_paused(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_is_paused(self)
            }
            fn get_automata_count(&self) -> i32 {
                $crate::manager_leaves::ManagerSlots::slot_get_automata_count(self)
            }
            fn is_driving_mode(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_is_driving_mode(self)
            }
            fn get_min_zoom(&self) -> i32 {
                $crate::manager_leaves::ManagerSlots::slot_get_min_zoom(self)
            }
            fn create_automaton(
                &self,
                creation_id: u32,
                position: &Vector3,
                flags: u32,
                resource_key: &PersistResourceKey,
                target: Option<&Rc<dyn MessageTarget2Interface>>,
                priority: u8,
                offset: Option<&Vector3>,
            ) -> Option<Rc<dyn AutomatonInterface>> {
                $crate::manager_leaves::ManagerSlots::slot_create_automaton(
                    self,
                    creation_id,
                    position,
                    flags,
                    resource_key,
                    target,
                    priority,
                    offset,
                )
            }
            fn get_random_creation_point(
                &self,
                group: u32,
                center: &Vector3,
                min_radius: f32,
                max_radius: f32,
                out_point: &mut Vector3,
                flags: u32,
                out_alt_point: Option<&mut Vector3>,
            ) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_get_random_creation_point(
                    self,
                    group,
                    center,
                    min_radius,
                    max_radius,
                    out_point,
                    flags,
                    out_alt_point,
                )
            }
            fn dispatch_new(
                &self,
                group: u32,
                from_location: &tDispatchLocation,
                to_location: &tDispatchLocation,
                flags: u32,
                priority: u8,
                resource_key: &PersistResourceKey,
                extra_flags: u8,
            ) -> Option<Rc<dyn AutomatonInterface>> {
                $crate::manager_leaves::ManagerSlots::slot_dispatch_new(
                    self,
                    group,
                    from_location,
                    to_location,
                    flags,
                    priority,
                    resource_key,
                    extra_flags,
                )
            }
            fn dispatch_existing(
                &self,
                automaton: Option<&Rc<dyn AutomatonInterface>>,
                from_location: &tDispatchLocation,
                to_location: &tDispatchLocation,
                flags: u32,
                priority: u8,
            ) -> Option<Rc<dyn AutomatonInterface>> {
                $crate::manager_leaves::ManagerSlots::slot_dispatch_existing(
                    self,
                    automaton,
                    from_location,
                    to_location,
                    flags,
                    priority,
                )
            }
            fn translate_dispatch_location_rect(
                &self,
                location: &tDispatchLocation,
                out_rect: &mut GridRect<i32>,
            ) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_translate_dispatch_location_rect(self, location, out_rect)
            }
            fn translate_dispatch_location_point(&self, location: &tDispatchLocation, out_point: &mut Vector3) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_translate_dispatch_location_point(self, location, out_point)
            }
            fn chase_automaton(
                &self,
                automaton: Option<&Rc<dyn AutomatonInterface>>,
                target: Option<&Rc<dyn AutomatonInterface>>,
            ) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_chase_automaton(self, automaton, target)
            }
            fn chase_automaton_by_group(
                &self,
                group: u32,
                radius: f32,
                target: Option<&Rc<dyn AutomatonInterface>>,
                force: bool,
            ) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_chase_automaton_by_group(self, group, radius, target, force)
            }
            fn set_max_count(&self, max_count: i32) {
                $crate::manager_leaves::ManagerSlots::slot_set_max_count(self, max_count)
            }
            fn handle_tuning_parameters_changed(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_handle_tuning_parameters_changed(self)
            }
            fn choose_random_exemplar(
                &self,
                group: u32,
                populate_layer: AutomataManager_PopulateLayer,
                min_wealth: i32,
                max_wealth: i32,
            ) -> Option<Rc<AutomataManagerExemplarData>> {
                $crate::manager_leaves::ManagerSlots::slot_choose_random_exemplar(
                    self,
                    group,
                    populate_layer,
                    min_wealth,
                    max_wealth,
                )
            }
            fn choose_random_exemplar_by_filter(
                &self,
                group: u32,
                filter_a: u32,
                filter_b: u32,
                filter_c: u32,
                filter_d: u32,
            ) -> Option<Rc<AutomataManagerExemplarData>> {
                $crate::manager_leaves::ManagerSlots::slot_choose_random_exemplar_by_filter(
                    self, group, filter_a, filter_b, filter_c, filter_d,
                )
            }
            fn choose_exemplar_by_crime_type(
                &self,
                group: u32,
                crime_type: u32,
                populate_layer: AutomataManager_PopulateLayer,
            ) -> Option<Rc<AutomataManagerExemplarData>> {
                $crate::manager_leaves::ManagerSlots::slot_choose_exemplar_by_crime_type(
                    self,
                    group,
                    crime_type,
                    populate_layer,
                )
            }
            fn get_exemplar_data(&self) -> std::cell::RefMut<'_, Vec<Rc<AutomataManagerExemplarData>>> {
                $crate::manager_leaves::ManagerSlots::slot_get_exemplar_data(self)
            }
            fn get_exemplar_data_map(&self) -> std::cell::RefMut<'_, BTreeMap<u32, Vec<u32>>> {
                $crate::manager_leaves::ManagerSlots::slot_get_exemplar_data_map(self)
            }
            fn can_create_group(&self, create_group: u32) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_can_create_group(self, create_group)
            }
            fn track_automata_group_instances(&self, group: u32, track: bool) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_track_automata_group_instances(self, group, track)
            }
            fn get_instances_of_group(
                &self,
                group: u32,
                out_instances: &mut UnorderedSet<
                    ByAddress<Rc<dyn AutomatonInterface>>,
                    AutomataManagerAutomatonPtrHash,
                >,
            ) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_get_instances_of_group(self, group, out_instances)
            }
            fn release_automaton_set(
                &self,
                out_set: &mut UnorderedSet<ByAddress<Rc<dyn AutomatonInterface>>, AutomataManagerAutomatonPtrHash>,
            ) {
                $crate::manager_leaves::ManagerSlots::slot_release_automaton_set(self, out_set)
            }
            fn set_camera_follow(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) {
                $crate::manager_leaves::ManagerSlots::slot_set_camera_follow(self, automaton)
            }
            fn is_camera_follow_updating(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_is_camera_follow_updating(self)
            }
            fn get_source_building_count(&self, group: u32) -> i32 {
                $crate::manager_leaves::ManagerSlots::slot_get_source_building_count(self, group)
            }
            fn get_source_building_count_for_automata_group(&self, group: u32) -> i32 {
                $crate::manager_leaves::ManagerSlots::slot_get_source_building_count_for_automata_group(self, group)
            }
            fn write(&self, stream: &dyn OStream) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_write(self, stream)
            }
            fn read(&self, stream: &dyn IStream) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_read(self, stream)
            }
            fn get_gzclsid(&self) -> i32 {
                $crate::manager_leaves::ManagerSlots::slot_get_gzclsid(self)
            }
            fn static_init(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_static_init(self)
            }
            fn static_shutdown(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_static_shutdown(self)
            }
            fn do_message(&self, out_message: &mut Message) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_do_message(self, out_message)
            }
            fn do_message_2(&self, message2: Option<&Rc<dyn Message2>>) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_do_message_2(self, message2)
            }
            fn is_automaton_onscreen(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_is_automaton_onscreen(self, automaton)
            }
            fn get_clock_multiplier(&self, populate_layer: AutomataManager_PopulateLayer) -> f32 {
                $crate::manager_leaves::ManagerSlots::slot_get_clock_multiplier(self, populate_layer)
            }
            fn post_notification_message(
                &self,
                message_id: u32,
                handler: Option<&Rc<dyn AutomatonInterface>>,
                param_one: u32,
                param_two: u32,
            ) {
                $crate::manager_leaves::ManagerSlots::slot_post_notification_message(
                    self, message_id, handler, param_one, param_two,
                )
            }
            fn find_exemplar_from_model_key(
                &self,
                key: &PersistResourceKey,
            ) -> Option<Rc<AutomataManagerExemplarData>> {
                $crate::manager_leaves::ManagerSlots::slot_find_exemplar_from_model_key(self, key)
            }
            fn destroy_automata(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_destroy_automata(self)
            }
            fn create_automaton_internal(
                &self,
                group: u32,
                kind: u32,
                key: &PersistResourceKey,
                exemplar_data: Option<&AutomataManagerExemplarData>,
                priority: u8,
            ) -> Option<Rc<dyn AutomatonInterface>> {
                $crate::manager_leaves::ManagerSlots::slot_create_automaton_internal(
                    self,
                    group,
                    kind,
                    key,
                    exemplar_data,
                    priority,
                )
            }
            fn adjust_count_for_automaton(&self, count_kind: u8) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_adjust_count_for_automaton(self, count_kind)
            }
            fn handle_view_changed(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_handle_view_changed(self)
            }
            fn handle_view_zoom_changed(&self, zoom_from: i32, zoom_to: i32) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_handle_view_zoom_changed(self, zoom_from, zoom_to)
            }
            fn handle_view_filter_changed(
                &self,
                old_filter: Option<&ViewFilterInformation>,
                new_filter: Option<&ViewFilterInformation>,
            ) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_handle_view_filter_changed(self, old_filter, new_filter)
            }
            fn handle_insert_network_occupant(
                &self,
                network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
            ) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_handle_insert_network_occupant(self, network_occupant)
            }
            fn handle_remove_network_occupant(
                &self,
                network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
            ) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_handle_remove_network_occupant(self, network_occupant)
            }
            fn handle_new_building(&self, building_occupant: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_handle_new_building(self, building_occupant)
            }
            fn handle_insert_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_handle_insert_occupant(self, occupant)
            }
            fn handle_remove_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_handle_remove_occupant(self, occupant)
            }
            fn handle_post_city_init(&self) {
                $crate::manager_leaves::ManagerSlots::slot_handle_post_city_init(self)
            }
            fn handle_remove_controller(
                &self,
                automata_controller: Option<&Rc<dyn AutomataControllerInterface>>,
            ) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_handle_remove_controller(self, automata_controller)
            }
            fn handle_render_properties_changed(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_handle_render_properties_changed(self)
            }
            fn handle_occupant_group_changed(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) {
                $crate::manager_leaves::ManagerSlots::slot_handle_occupant_group_changed(self, automaton)
            }
            fn update_zoom_and_rotation(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_update_zoom_and_rotation(self)
            }
            fn add_automaton_internal(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_add_automaton_internal(self, automaton)
            }
            fn remove_automaton_internal(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_remove_automaton_internal(self, automaton)
            }
            fn do_animation_tick(&self, tick_count: u32, elapsed: f32) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_do_animation_tick(self, tick_count, elapsed)
            }
            fn update_camera_follow(&self, elapsed: f32) {
                $crate::manager_leaves::ManagerSlots::slot_update_camera_follow(self, elapsed)
            }
            fn seed_tracked_buildings_map(&self) {
                $crate::manager_leaves::ManagerSlots::slot_seed_tracked_buildings_map(self)
            }
            fn scan_exemplars(&self) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_scan_exemplars(self)
            }
            fn init_exemplar_data(
                &self,
                out_exemplar_data: &mut AutomataManagerExemplarData,
                res_exemplar: Option<&Rc<dyn ResExemplarInterface>>,
            ) -> bool {
                $crate::manager_leaves::ManagerSlots::slot_init_exemplar_data(self, out_exemplar_data, res_exemplar)
            }
        }
    };
}

/// The COM faces (Object, serializable, message target and message target 2) of a manager leaf `$t`, which has a field `me: Weak<Self>`.
/// The automata manager part is `ManagerSlots::mgr`.
/// The leaf's own interface answers `$clsid` with `this`. Every other interface is handled by the automata
/// manager's the interface lookup, and each returned interface is given an `AddRef`.
/// `$clsid` is the class itself (`struct $t`, its `framework::object::InterfaceId` IID). Callers that cast the
/// manager to its class read this, e.g. pedestrian.rs `as_traffic_manager`.
/// Port seam: the message-target IID resolves to the message target interface. automata.rs
/// `manager_message_target` requests that face.
macro_rules! automata_manager_com {
    ($t:ty, $clsid:expr) => {
        impl framework::object::InterfaceId for $t {
            const IID: u32 = $clsid;
        }
framework::role_slot!($t);
        impl Object for $t {
            // Init/Shutdown get the manager as `&dyn` and ask its MessageTarget through its
            // self handle (`self_manager`, automata.rs `manager_message_target`).
            framework::interfaces! { $t {
                struct $t,
                dyn Object,
                dyn AutomataManagerInterface,
                dyn Serializable,
                dyn framework::message2::MessageTarget2Interface,
                dyn av_win::rz::MessageTarget,
            } }
            // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
            fn count_op(&self, op: framework::refcount::Op) -> u32 {
                match op {
                    // Forwards AddRef to the automata manager part.
                    framework::refcount::Op::AddRef => ManagerSlots::mgr(self).add_ref(),
                    // Forwards Release to the automata manager part.
                    framework::refcount::Op::Release => ManagerSlots::mgr(self).release(self),
                    framework::refcount::Op::Get => ManagerSlots::mgr(self).rd(|s| s.ref_count).cast_unsigned(),
                }
            }
        }
        impl Serializable for $t {
            fn write(&self, os: &dyn OStream) -> bool {
                ManagerSlots::slot_write(self, os)
            }
            fn read(&self, is: &dyn IStream) -> bool {
                ManagerSlots::slot_read(self, is)
            }
            fn get_gzclsid(&self) -> u32 {
                ManagerSlots::slot_get_gzclsid(self).cast_unsigned()
            }
        }
        impl framework::message2::MessageTarget2Interface for $t {
            fn do_message(&self, msg: &MessageRef) -> bool {
                ManagerSlots::do_message2_ref(self, msg)
            }
        }
        impl av_win::rz::MessageTarget for $t {
            /// The message target face: `do_message` handles a message (`Message`).
            fn do_message(&self, msg: &mut Message) -> bool {
                ManagerSlots::slot_do_message(self, msg)
            }
        }
    };
}

/// The aircraft manager as a COM object.
pub struct AircraftManagerCom {
    pub m: AircraftManager,
    me: Weak<Self>,
}

/// The leaf is `AircraftManager`, the class the COM object begins with.
impl std::ops::Deref for AircraftManagerCom {
    type Target = AircraftManager;
    fn deref(&self) -> &AircraftManager {
        &self.m
    }
}

thread_local! {
    /// The aircraft managers this crate created, kept typed next to the interface the city publishes.
    static AIRCRAFT_MANAGERS: av_iface::concrete_slot::ConcreteSlot<AircraftManagerCom> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
    /// The watercraft managers this crate created, kept typed next to the interface the city publishes.
    static WATERCRAFT_MANAGERS: av_iface::concrete_slot::ConcreteSlot<WatercraftManagerCom> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

/// The aircraft manager behind an automata-manager interface, or None when the manager is not an
/// aircraft manager this crate created.
pub(crate) fn aircraft_manager_behind(m: &Rc<dyn AutomataManagerInterface>) -> Option<Rc<AircraftManagerCom>> {
    AIRCRAFT_MANAGERS.with(|s| s.get(m))
}

/// The watercraft manager behind an automata-manager interface, or None when the manager is not a
/// watercraft manager this crate created.
pub(crate) fn watercraft_manager_behind(m: &Rc<dyn AutomataManagerInterface>) -> Option<Rc<WatercraftManagerCom>> {
    WATERCRAFT_MANAGERS.with(|s| s.get(m))
}

impl AircraftManagerCom {
    /// Constructs the aircraft manager on top of the automata manager base construction.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self { m: AircraftManager::new(Rc::new(AutomataManager::new())), me: me.clone() });
        AIRCRAFT_MANAGERS.with(|s| s.publish(&rc));
        rc
    }
}

/// The manager slots that the aircraft manager overrides relative to the automata manager.
impl ManagerSlots for AircraftManagerCom {
    fn mgr(&self) -> &AutomataManager {
        &self.m.automata
    }
    fn this(&self) -> &dyn AutomataManagerInterface {
        self
    }
    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4AircraftManager") as TargetRef
    }
    /// The aircraft manager's Init.
    fn slot_init(&self) -> bool {
        self.m.init(self, &self.target())
    }
    /// The aircraft manager's Shutdown.
    fn slot_shutdown(&self) -> bool {
        self.m.shutdown(self, &self.target())
    }
    /// The aircraft manager's `AddAutomaton` handler, taking an automaton reference.
    fn slot_add_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        self.m.add_automaton(self, automaton)
    }
    fn slot_dispatch_new(
        &self,
        automaton_id: u32,
        from_location: &tDispatchLocation,
        to_location: &tDispatchLocation,
        flags: u32,
        priority: u8,
        resource_key: &PersistResourceKey,
        extra_flags: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.m.dispatch_new(self, automaton_id, from_location, to_location, flags, priority, resource_key, extra_flags)
    }
    fn slot_dispatch_existing(
        &self,
        automaton: Option<&Rc<dyn AutomatonInterface>>,
        from_location: &tDispatchLocation,
        to_location: &tDispatchLocation,
        flags: u32,
        priority: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.m.dispatch_existing(self, automaton, from_location, to_location, flags, priority)
    }
    fn slot_handle_tuning_parameters_changed(&self) -> bool {
        self.m.handle_tuning_parameters_changed(self)
    }
    fn slot_write(&self, stream: &dyn OStream) -> bool {
        self.m.write(stream)
    }
    fn slot_read(&self, stream: &dyn IStream) -> bool {
        self.m.read(self, stream)
    }
    fn slot_get_gzclsid(&self) -> i32 {
        self.m.get_gzclsid().cast_signed()
    }
    fn slot_do_message(&self, message: &mut Message) -> bool {
        self.m.do_message(message)
    }
    fn do_message2_ref(&self, msg: &MessageRef) -> bool {
        self.m.do_message_2(self, msg)
    }
}

automata_manager_iface!(AircraftManagerCom);
automata_manager_com!(AircraftManagerCom, crate::aircraft::CLSID_AIRCRAFT_MANAGER);

/// Watercraft manager, as a COM object created with `new`.
pub struct WatercraftManagerCom {
    pub m: WatercraftManager,
    me: Weak<Self>,
}

/// The leaf is `WatercraftManager`, the class the COM object begins with.
impl std::ops::Deref for WatercraftManagerCom {
    type Target = WatercraftManager;
    fn deref(&self) -> &WatercraftManager {
        &self.m
    }
}

impl WatercraftManagerCom {
    /// Builds on the base automata manager's constructor.
    pub fn new() -> Rc<Self> {
        let rc =
            Rc::new_cyclic(|me| Self { m: WatercraftManager::new(Rc::new(AutomataManager::new())), me: me.clone() });
        WATERCRAFT_MANAGERS.with(|s| s.publish(&rc));
        rc
    }
}

/// The slots of WatercraftManager's vtable that are not AutomataManager's.
impl ManagerSlots for WatercraftManagerCom {
    fn mgr(&self) -> &AutomataManager {
        &self.m.automata
    }
    fn this(&self) -> &dyn AutomataManagerInterface {
        self
    }
    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4WatercraftManager") as TargetRef
    }
    fn slot_init(&self) -> bool {
        self.m.init(self, &self.target())
    }
    fn slot_shutdown(&self) -> bool {
        self.m.shutdown(self, &self.target())
    }
    fn slot_add_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        self.m.add_automaton(self, automaton)
    }
    fn slot_remove_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, destroy: bool) -> bool {
        self.m.remove_automaton(self, automaton, destroy)
    }
    fn slot_create_automaton(
        &self,
        creation_id: u32,
        position: &Vector3,
        flags: u32,
        resource_key: &PersistResourceKey,
        target: Option<&Rc<dyn MessageTarget2Interface>>,
        priority: u8,
        offset: Option<&Vector3>,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.m.create_automaton(self, creation_id, position, flags, resource_key, target, priority, offset)
    }
    fn slot_get_random_creation_point(
        &self,
        creation_id: u32,
        center: &Vector3,
        min_radius: f32,
        max_radius: f32,
        out_point: &mut Vector3,
        flags: u32,
        out_alt_point: Option<&mut Vector3>,
    ) -> bool {
        self.m.get_random_creation_point(creation_id, center, min_radius, max_radius, out_point, flags, out_alt_point)
    }
    fn slot_handle_tuning_parameters_changed(&self) -> bool {
        self.m.handle_tuning_parameters_changed(self)
    }
    fn slot_write(&self, stream: &dyn OStream) -> bool {
        self.m.write(stream)
    }
    fn slot_read(&self, stream: &dyn IStream) -> bool {
        self.m.read(self, stream)
    }
    fn slot_get_gzclsid(&self) -> i32 {
        self.m.get_gzclsid().cast_signed()
    }
    fn do_message2_ref(&self, msg: &MessageRef) -> bool {
        self.m.do_message_2(self, msg)
    }
    fn slot_do_animation_tick(&self, tick_id: u32, elapsed: f32) -> bool {
        self.m.do_animation_tick(self, tick_id, elapsed)
    }
}

automata_manager_iface!(WatercraftManagerCom);
automata_manager_com!(WatercraftManagerCom, crate::watercraft::CLSID_WATERCRAFT_MANAGER);

// ---------------------------------------------------------------------------------------------
// J1b-AUTO-a: the AutomataManager part of the traffic managers, and the vehicle and
// pedestrian managers as COM objects.
// ---------------------------------------------------------------------------------------------

/// The AutomataManager part of a TrafficAutomataManager, as the
/// `traffic_automata::AutomataManagerBase` its bodies read. The base class's methods that make
/// `(*this)->slot` calls need the most derived object: it is bound after construction ([`bind`],
/// the vtable the derived constructor installs).
///
/// [`bind`]: AutomataBase::bind
pub struct AutomataBase {
    /// The fields of `AutomataManager`.
    pub m: Rc<AutomataManager>,
    /// Shared static tuning parameters, read by every automaton manager.
    tuning: Rc<RefCell<crate::automata::AutomataTuningParams>>,
    this: RefCell<Option<Weak<dyn AutomataManagerInterface>>>,
    target: RefCell<Option<Weak<dyn framework::message2::MessageTarget2Interface>>>,
}

impl AutomataBase {
    pub fn new(m: Rc<AutomataManager>) -> Rc<Self> {
        Rc::new(Self {
            m,
            tuning: crate::automata::tuning_params_handle(),
            this: RefCell::new(None),
            target: RefCell::new(None),
        })
    }

    /// The most derived object: `this` and `target` (the message target 2 face).
    pub fn bind(
        &self,
        this: Weak<dyn AutomataManagerInterface>,
        target: Weak<dyn framework::message2::MessageTarget2Interface>,
    ) {
        *self.this.borrow_mut() = Some(this);
        *self.target.borrow_mut() = Some(target);
    }

    fn this(&self) -> Rc<dyn AutomataManagerInterface> {
        self.this.borrow().as_ref().and_then(Weak::upgrade).expect("cSC4AutomataManager: this (AutomataBase::bind)")
    }

    fn target(&self) -> TargetRef {
        self.target
            .borrow()
            .as_ref()
            .and_then(Weak::upgrade)
            .expect("cSC4AutomataManager: this+0x18 (AutomataBase::bind)")
    }
}

impl crate::traffic_automata::AutomataManagerBase for AutomataBase {
    fn view_bounds(&self) -> [f32; 4] {
        self.m.rd(|s| s.visible_area)
    }
    /// Each automaton in `automata`, cast to a traffic automaton.
    fn traffic_automata(&self) -> Vec<Rc<dyn crate::traffic_automata::TrafficAutomatonOps>> {
        let list: Vec<Rc<dyn AutomatonInterface>> = self.m.automata.borrow().clone();
        list.iter().map(|a| self.as_traffic(a)).collect()
    }
    /// `automata` read in place (no clone of the list): only the automata led by `a` get a face.
    fn traffic_automata_led_by(
        &self,
        a: &Rc<dyn AutomatonInterface>,
    ) -> Vec<Rc<dyn crate::traffic_automata::TrafficAutomatonOps>> {
        crate::traffic_automata::traffic_ops_led_by(&self.m.automata.borrow(), a)
    }
    fn f74(&self) -> bool {
        self.m.rd(|s| s.active)
    }
    fn random_uint32_uniform(&self, n: u32) -> u32 {
        self.m.random.borrow_mut().random_uint32_uniform(n)
    }
    fn fa85(&self) -> bool {
        self.m.rd(|s| s.emergency_paused) != 0
    }
    fn default_automata_group(&self) -> u32 {
        self.m.rd(|s| s.default_group)
    }
    fn traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>> {
        self.m.traffic_network.borrow().clone()
    }
    fn controller_manager(&self) -> Option<Rc<dyn AutomataControllerManagerInterface>> {
        self.m.controller_manager.borrow().clone()
    }
    /// Borrows the shared tuning parameters read by every manager.
    fn tuning_params(&self) -> std::cell::Ref<'_, crate::automata::AutomataTuningParams> {
        self.tuning.borrow()
    }
    /// `tDispatchLocation{0, occupant}`
    fn occupant_location(&self, occupant: Option<Rc<dyn OccupantInterface>>) -> Box<tDispatchLocation> {
        Box::new(crate::automata::DispatchLocation { kind: 0, occupant, words: [0; 4] })
    }
    fn f20(&self) -> bool {
        self.m.rd(|s| s.read_flag) != 0
    }
    fn random(&self) -> std::cell::RefMut<'_, framework::random::RandomSuper> {
        self.m.random.borrow_mut()
    }
    fn cam_follow(&self) -> Option<Rc<dyn AutomatonInterface>> {
        crate::automata::cam_follow()
    }
    /// Views the automaton through its traffic-automaton interface, obtained by interface query.
    fn as_traffic(&self, a: &Rc<dyn AutomatonInterface>) -> Rc<dyn crate::traffic_automata::TrafficAutomatonOps> {
        crate::traffic_automata::traffic_ops(a)
            .expect("cISC4Automaton of a traffic manager is a cSC4TrafficAutomaton (the original casts unchecked)")
    }
    /// The `occupant` when `kind` is 0.
    fn location_occupant(&self, loc: &tDispatchLocation) -> Option<Rc<dyn OccupantInterface>> {
        let l = loc;
        if l.kind == 0 { l.occupant.clone() } else { None }
    }
    fn base_handle_remove_network_occupant(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        self.m.handle_remove_network_occupant(occ)
    }
    fn base_handle_new_building(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        self.m.handle_new_building(b)
    }
    fn base_handle_remove_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.m.handle_remove_occupant(&*self.this(), occ)
    }
    /// The base implementation never writes `a7`.
    fn base_get_random_creation_point(
        &self,
        group: u32,
        center: &Vector3,
        min_r: f32,
        max_r: f32,
        out: &mut Vector3,
        flags: u32,
        _a7: Option<&mut Vector3>,
    ) -> bool {
        self.m.get_random_creation_point(&*self.this(), group, center, min_r, max_r, out, flags)
    }
    fn base_handle_post_city_init(&self) {
        self.m.handle_post_city_init(&*self.this());
    }
    fn base_write(&self, s: &dyn OStream) -> bool {
        self.m.write(s)
    }
    /// Looks up the tuning entry for the given network in the shared tuning table; a network with no entry gets a default entry. Reads its four float parameters and evaluates its curve's output value.
    fn spawn_recall_params(&self, network: u32, curve_input: f32) -> (crate::traffic_automata::SpawnRecallValues, f32) {
        crate::automata::with_tuning_params(|tp| {
            if tp.spawn_recall_params.get(&network).is_none() {
                tp.spawn_recall_params.insert(network, crate::automata::SpawnRecallParams::new());
            }
            let p = tp.spawn_recall_params.get_mut(&network).expect("sTuningParams+0x230");
            let v = crate::traffic_automata::SpawnRecallValues {
                spawn_chance: p.spawn_recall_floats[0],
                spawn_ratio_limit: p.spawn_recall_floats[1],
                recall_chance: p.spawn_recall_floats[2],
                recall_ratio_margin: p.spawn_recall_floats[3],
            };
            (v, p.curve.get_output_value(curve_input))
        })
    }
    fn automata_count(&self) -> i32 {
        self.m.rd(|s| s.max_count)
    }
    fn f75(&self) -> bool {
        self.m.rd(|s| s.paused)
    }
    fn base_do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        self.m.do_animation_tick(&*self.this(), ticks, dt)
    }
    fn base_scan_exemplars(&self) -> bool {
        self.m.scan_exemplars(&*self.this())
    }
    fn initialized(&self) -> bool {
        self.m.rd(|s| s.initialized)
    }
    fn base_init(&self, this: &dyn AutomataManagerInterface) -> bool {
        self.m.init(this, &self.target())
    }
    fn base_shutdown(&self, this: &dyn AutomataManagerInterface) -> bool {
        self.m.shutdown(this, &self.target())
    }
    fn base_read(&self, this: &dyn AutomataManagerInterface, s: &dyn IStream) -> bool {
        self.m.read(this, s)
    }
    fn base_remove_automaton(
        &self,
        this: &dyn AutomataManagerInterface,
        a: Option<&Rc<dyn AutomatonInterface>>,
        immediate: bool,
    ) -> bool {
        self.m.remove_automaton(this, a, immediate)
    }
}

/// The base parts of the automata manager and traffic automata manager chain, assembled the way their derived constructors expect.
fn traffic_parts() -> (Rc<AutomataManager>, Rc<AutomataBase>, TrafficAutomataManager) {
    let automata = Rc::new(AutomataManager::new());
    let base = AutomataBase::new(automata.clone());
    let traffic = TrafficAutomataManager::new(base.clone());
    (automata, base, traffic)
}

impl VehicleManager {
    /// Creates a new vehicle manager: builds its parts, runs its constructor, and binds the base to the object.
    pub fn create() -> Rc<Self> {
        let (automata, base, traffic) = traffic_parts();
        let vm = VehicleManager::new(automata, traffic);
        base.bind(
            Rc::downgrade(&vm) as Weak<dyn AutomataManagerInterface>,
            Rc::downgrade(&vm) as Weak<dyn framework::message2::MessageTarget2Interface>,
        );
        vm
    }
}

/// Vtable slots that differ from the base automata manager's.
impl ManagerSlots for VehicleManager {
    fn mgr(&self) -> &AutomataManager {
        &self.automata
    }
    fn this(&self) -> &dyn AutomataManagerInterface {
        self
    }
    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4VehicleManager") as TargetRef
    }
    /// Initialises the vehicle manager.
    fn slot_init(&self) -> bool {
        self.init(self, &self.target())
    }
    /// Shuts the vehicle manager down.
    fn slot_shutdown(&self) -> bool {
        self.shutdown(self, &self.target())
    }
    /// Adds an automaton to the vehicle manager.
    fn slot_add_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        crate::vehicle::vehicle_manager_add_automaton(&self.automata, self, automaton)
    }
    /// Removes an automaton via the traffic manager's implementation.
    fn slot_remove_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, destroy: bool) -> bool {
        self.traffic.remove_automaton(self, automaton, destroy)
    }
    /// Picks a random creation point via the traffic manager's implementation.
    fn slot_get_random_creation_point(
        &self,
        creation_id: u32,
        center: &Vector3,
        min_radius: f32,
        max_radius: f32,
        out_point: &mut Vector3,
        flags: u32,
        out_alt_point: Option<&mut Vector3>,
    ) -> bool {
        self.traffic.get_random_creation_point(
            creation_id,
            center,
            min_radius,
            max_radius,
            out_point,
            flags,
            out_alt_point,
        )
    }
    /// Dispatch entry that takes an unsigned integer, via the traffic manager's implementation.
    fn slot_dispatch_new(
        &self,
        creation_id: u32,
        from_location: &tDispatchLocation,
        to_location: &tDispatchLocation,
        flags: u32,
        priority: u8,
        resource_key: &PersistResourceKey,
        extra_flags: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.traffic.dispatch(creation_id, from_location, to_location, flags, priority, resource_key, extra_flags)
    }
    /// Dispatch entry that takes an existing automaton, via the traffic manager's implementation.
    fn slot_dispatch_existing(
        &self,
        automaton: Option<&Rc<dyn AutomatonInterface>>,
        from_location: &tDispatchLocation,
        to_location: &tDispatchLocation,
        flags: u32,
        priority: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.traffic.dispatch_existing(automaton, from_location, to_location, flags, priority)
    }
    /// Reacts to changes in tuning parameters.
    fn slot_handle_tuning_parameters_changed(&self) -> bool {
        self.handle_tuning_parameters_changed(ManagerSlots::this(self))
    }
    /// Writes state to an output stream, via the traffic manager's implementation.
    fn slot_write(&self, stream: &dyn OStream) -> bool {
        self.traffic.write(stream)
    }
    /// Reads state from an input stream, via the traffic manager's implementation.
    fn slot_read(&self, stream: &dyn IStream) -> bool {
        self.traffic.read(self, stream)
    }
    /// Returns the vehicle manager's class ID.
    fn slot_get_gzclsid(&self) -> i32 {
        crate::vehicle::vehicle_manager_get_gz_clsid().cast_signed()
    }
    /// Handles a message in the vehicle manager.
    fn slot_do_message(&self, message: &mut Message) -> bool {
        self.do_message(message)
    }
    /// Handles a message reference in the vehicle manager.
    fn do_message2_ref(&self, msg: &MessageRef) -> bool {
        self.do_message_2(self, msg)
    }
    /// Reports whether an automaton is on screen, via the traffic manager's implementation.
    fn slot_is_automaton_onscreen(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        self.traffic.is_automaton_onscreen(automaton)
    }
    /// Removes a network occupant, via the traffic manager's implementation.
    fn slot_handle_remove_network_occupant(&self, occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        self.traffic.handle_remove_network_occupant(occupant)
    }
    /// Handles a newly built building occupant in the vehicle manager.
    fn slot_handle_new_building(&self, occupant: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        crate::vehicle::vehicle_manager_handle_new_building(&self.automata, &self.traffic, occupant)
    }
    /// Handles removal of an occupant, via the traffic manager's implementation.
    fn slot_handle_remove_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.traffic.handle_remove_occupant(occupant)
    }
    /// Post-city-initialisation handling, delegated to the traffic manager's implementation.
    fn slot_handle_post_city_init(&self) {
        self.traffic.handle_post_city_init();
    }
    /// Reacts to changes in render properties.
    fn slot_handle_render_properties_changed(&self) -> bool {
        self.handle_render_properties_changed(ManagerSlots::this(self))
    }
    /// Advances animation for the given tick and float amount.
    fn slot_do_animation_tick(&self, tick_count: u32, delta: f32) -> bool {
        crate::vehicle::vehicle_manager_do_animation_tick(&self.traffic, self, self, tick_count, delta)
    }
    /// Scans exemplars, via the traffic manager's implementation.
    fn slot_scan_exemplars(&self) -> bool {
        self.traffic.scan_exemplars()
    }
}

automata_manager_iface!(VehicleManager);
automata_manager_com!(VehicleManager, crate::automata_com_director::CLSID_VEHICLE_MANAGER);

impl PedestrianManager {
    /// Creates a new pedestrian manager: builds its parts, runs its constructor, and binds the base to the object.
    pub fn create() -> Rc<Self> {
        let (automata, base, traffic) = traffic_parts();
        let pm = PedestrianManager::new(automata, traffic);
        base.bind(
            Rc::downgrade(&pm) as Weak<dyn AutomataManagerInterface>,
            Rc::downgrade(&pm) as Weak<dyn framework::message2::MessageTarget2Interface>,
        );
        pm
    }
}

/// Vtable slots that differ from the base automata manager's.
impl ManagerSlots for PedestrianManager {
    fn mgr(&self) -> &AutomataManager {
        &self.automata
    }
    fn this(&self) -> &dyn AutomataManagerInterface {
        self
    }
    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4PedestrianManager") as TargetRef
    }
    /// Initialises the pedestrian manager.
    fn slot_init(&self) -> bool {
        self.init(self, &self.target())
    }
    /// Shuts the pedestrian manager down.
    fn slot_shutdown(&self) -> bool {
        self.shutdown(self, &self.target())
    }
    /// Adds an automaton to the pedestrian manager.
    fn slot_add_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        self.add_automaton(self, automaton)
    }
    /// Removes an automaton via the traffic manager's implementation.
    fn slot_remove_automaton(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, force: bool) -> bool {
        self.traffic.remove_automaton(self, automaton, force)
    }
    /// Picks a random creation point via the traffic manager's implementation.
    fn slot_get_random_creation_point(
        &self,
        count: u32,
        origin: &Vector3,
        min_radius: f32,
        max_radius: f32,
        out_point: &mut Vector3,
        attempts: u32,
        out_alt_point: Option<&mut Vector3>,
    ) -> bool {
        self.traffic.get_random_creation_point(
            count,
            origin,
            min_radius,
            max_radius,
            out_point,
            attempts,
            out_alt_point,
        )
    }
    /// Dispatch entry that takes an unsigned integer, via the traffic manager's implementation.
    fn slot_dispatch_new(
        &self,
        kind: u32,
        origin: &tDispatchLocation,
        destination: &tDispatchLocation,
        count: u32,
        flags: u8,
        resource_key: &PersistResourceKey,
        priority: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.traffic.dispatch(kind, origin, destination, count, flags, resource_key, priority)
    }
    /// Dispatch entry that takes an existing automaton, via the traffic manager's implementation.
    fn slot_dispatch_existing(
        &self,
        automaton: Option<&Rc<dyn AutomatonInterface>>,
        origin: &tDispatchLocation,
        destination: &tDispatchLocation,
        count: u32,
        flags: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.traffic.dispatch_existing(automaton, origin, destination, count, flags)
    }
    /// Reacts to changes in tuning parameters in the pedestrian manager.
    fn slot_handle_tuning_parameters_changed(&self) -> bool {
        self.handle_tuning_parameters_changed(ManagerSlots::this(self))
    }
    /// Writes state to an output stream, via the traffic manager's implementation.
    fn slot_write(&self, stream: &dyn OStream) -> bool {
        self.traffic.write(stream)
    }
    /// Reads state from an input stream, via the traffic manager's implementation.
    fn slot_read(&self, stream: &dyn IStream) -> bool {
        self.traffic.read(self, stream)
    }
    /// Returns the pedestrian manager's class ID.
    fn slot_get_gzclsid(&self) -> i32 {
        self.get_gz_clsid().cast_signed()
    }
    /// Handles a message reference in the pedestrian manager.
    fn do_message2_ref(&self, msg: &MessageRef) -> bool {
        self.do_message(self, msg)
    }
    /// Reports whether an automaton is on screen, via the traffic manager's implementation.
    fn slot_is_automaton_onscreen(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        self.traffic.is_automaton_onscreen(automaton)
    }
    /// Removes a network occupant, via the traffic manager's implementation.
    fn slot_handle_remove_network_occupant(&self, occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        self.traffic.handle_remove_network_occupant(occupant)
    }
    /// Handles notification of a new building occupant, for the pedestrian manager.
    fn slot_handle_new_building(&self, occupant: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        self.handle_new_building(occupant)
    }
    /// Handles removal of an occupant, for the traffic automata manager.
    fn slot_handle_remove_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.traffic.handle_remove_occupant(occupant)
    }
    /// Runs once city initialisation has completed, for the traffic automata manager.
    fn slot_handle_post_city_init(&self) {
        self.traffic.handle_post_city_init();
    }
    /// Handles a change to render properties, for the pedestrian manager.
    fn slot_handle_render_properties_changed(&self) -> bool {
        self.handle_render_properties_changed(ManagerSlots::this(self))
    }
    /// Performs one animation tick for the traffic automata manager.
    fn slot_do_animation_tick(&self, tick_count: u32, delta: f32) -> bool {
        self.traffic.do_animation_tick(self, tick_count, delta)
    }
    /// Scans the exemplars for the traffic automata manager.
    fn slot_scan_exemplars(&self) -> bool {
        self.traffic.scan_exemplars()
    }
}

automata_manager_iface!(PedestrianManager);
automata_manager_com!(PedestrianManager, crate::pedestrian::CLSID_PEDESTRIAN_MANAGER);

#[cfg(test)]
mod tests_do_message_and_leaves;
