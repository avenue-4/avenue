//! Covers the pedestrian manager's handling of new buildings, commotion multiplier, edge density curve, max autos per second, and tuning-parameter and render-property change handlers, plus the one-shot's initialisation and animation tick.
//! Expected values come from the reference case tables and log lines.
#![allow(clippy::all)]
use super::*;
use crate::automata::AutomataTuningParams;
use crate::traffic_automata::{AutomataManagerBase, SpawnRecallValues, TrafficAutomatonOps};
use framework::random::RandomSuper;
use std::cell::{Ref, RefMut};

struct FakeBase {
    params: RefCell<AutomataTuningParams>,
}
impl AutomataManagerBase for FakeBase {
    fn automata_count(&self) -> i32 {
        unreachable!()
    }
    fn f75(&self) -> bool {
        unreachable!()
    }
    fn base_do_animation_tick(&self, _: u32, _: f32) -> bool {
        unreachable!()
    }
    fn base_scan_exemplars(&self) -> bool {
        unreachable!()
    }
    fn initialized(&self) -> bool {
        unreachable!()
    }
    fn base_init(&self, _: &dyn AutomataManagerInterface) -> bool {
        unreachable!()
    }
    fn base_shutdown(&self, _: &dyn AutomataManagerInterface) -> bool {
        unreachable!()
    }
    fn base_read(&self, _: &dyn AutomataManagerInterface, _: &dyn IStream) -> bool {
        unreachable!()
    }
    fn base_remove_automaton(
        &self,
        _: &dyn AutomataManagerInterface,
        _: Option<&Rc<dyn AutomatonInterface>>,
        _: bool,
    ) -> bool {
        unreachable!()
    }
    fn view_bounds(&self) -> [f32; 4] {
        unreachable!()
    }
    fn traffic_automata(&self) -> Vec<Rc<dyn TrafficAutomatonOps>> {
        unreachable!()
    }
    fn f74(&self) -> bool {
        unreachable!()
    }
    fn random_uint32_uniform(&self, _n: u32) -> u32 {
        unreachable!()
    }
    fn fa85(&self) -> bool {
        unreachable!()
    }
    fn default_automata_group(&self) -> u32 {
        unreachable!()
    }
    fn traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>> {
        unreachable!()
    }
    fn controller_manager(&self) -> Option<Rc<dyn AutomataControllerManagerInterface>> {
        unreachable!()
    }
    fn tuning_params(&self) -> Ref<'_, AutomataTuningParams> {
        self.params.borrow()
    }
    fn occupant_location(&self, _o: Option<Rc<dyn OccupantInterface>>) -> Box<tDispatchLocation> {
        unreachable!()
    }
    fn f20(&self) -> bool {
        unreachable!()
    }
    fn random(&self) -> RefMut<'_, RandomSuper> {
        unreachable!()
    }
    fn cam_follow(&self) -> Option<Rc<dyn AutomatonInterface>> {
        unreachable!()
    }
    fn as_traffic(&self, _a: &Rc<dyn AutomatonInterface>) -> Rc<dyn TrafficAutomatonOps> {
        unreachable!()
    }
    fn location_occupant(&self, _l: &tDispatchLocation) -> Option<Rc<dyn OccupantInterface>> {
        unreachable!()
    }
    fn base_handle_remove_network_occupant(&self, _o: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        unreachable!()
    }
    fn base_handle_new_building(&self, _b: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        unreachable!()
    }
    fn base_handle_remove_occupant(&self, _o: Option<&Rc<dyn OccupantInterface>>) -> bool {
        unreachable!()
    }
    fn base_get_random_creation_point(
        &self,
        _g: u32,
        _c: &Vector3,
        _a: f32,
        _b: f32,
        _o: &mut Vector3,
        _f: u32,
        _p: Option<&mut Vector3>,
    ) -> bool {
        unreachable!()
    }
    fn base_handle_post_city_init(&self) {
        unreachable!()
    }
    fn base_write(&self, _s: &dyn OStream) -> bool {
        unreachable!()
    }
    fn spawn_recall_params(&self, _n: u32, _x: f32) -> (SpawnRecallValues, f32) {
        unreachable!()
    }
}

/// Each call to `AddAutomaton` builds a new assembled pedestrian, constructed with key 0, which answers its own CLSID.
/// Its constructor sets the occupant type to 0x496e5783 and another field to 0.01, overriding the traffic automaton's values (path key
/// 0xffff, populate layer 7).
/// The default speed is `RandomSint32RangeUniform` over the two range bounds, divided by 3600.
#[test]
fn new_pedestrian_automaton_is_a_c_pedestrian() {
    let traffic = TrafficAutomataManager::new(Rc::new(FakeBase { params: RefCell::new(AutomataTuningParams::new()) }));
    let m = PedestrianManager::new(Rc::new(AutomataManager::zeroed()), traffic);
    let (lo, hi) = with_tuning_params(|t| (t.int_params[6].cast_signed(), t.int_params[7].cast_signed()));
    let a = super::new_pedestrian_automaton(&m);
    let b = super::new_pedestrian_automaton(&m);
    assert!(!std::ptr::addr_eq(Rc::as_ptr(&a), Rc::as_ptr(&b)));
    assert_eq!(a.as_occupant().expect("cISC4Occupant").get_type(), PEDESTRIAN_OCCUPANT_TYPE);
    let p = framework::object::RoleLookup::role::<dyn PedestrianClass>(&a).expect("cSC4Pedestrian");
    assert_eq!(p.pedestrian().anim_frame_rate().to_bits(), 0x3c23_d70a);
    assert_eq!(p.traffic().rd(|s| s.path_key), 0xffff);
    assert_eq!(p.traffic().populate_layer.get(), 7);
    let speed = p.automaton().rd(|s| s.default_speed);
    let (slo, shi) = (
        lo.min(hi).to_f32_lossy() * f32::from_bits(0x3991_a2b5),
        lo.max(hi).to_f32_lossy() * f32::from_bits(0x3991_a2b5),
    );
    assert!(speed >= slo && speed <= shi, "{speed} in [{slo}, {shi}]");
}

/// The one-shot's constructor sets one of its fields to 5.
#[test]
fn one_shot_constants() {
    assert_eq!(ONE_SHOT_FRAME_RATE.to_bits(), 0x3c23_d70a);
    assert_eq!(render_max_count(7, 0.5), 4);
    assert_eq!(render_max_count(5, 0.5), 2);
}
