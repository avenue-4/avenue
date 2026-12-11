//! Exercises `HandleNewBuilding`, `AddAutomaton` and `DoAnimationTick` over case tables that walk the building -> occupant -> holder -> property -> variant chain, with the automaton and `this` as inputs.
//! Calls to the automata manager, the vehicle constructor and the traffic animation tick are intercepted and logged.
//! The random generator is seeded with 20261115 for every `HandleNewBuilding` case; the next `RandomDoubleUniform` draw shows how many draws those cases consumed.
use super::*;
use framework::cast::*;

/// `AddAutomaton` builds a new assembled vehicle on each call. It answers the interface id 0x896e714a and the traffic class, and its occupant type is 0xc7cc75f1.
/// The constructor sets one field to 0 and the path position to kUninit3DVector. It otherwise inherits the traffic automaton defaults (path key 0xffff, layer 7).
/// The default speed lies in the tuning range divided by 3600, and the speed tween's desired value is `GetDefaultSpeed`.
#[test]
fn new_vehicle_automaton_is_a_c_vehicle() {
    let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    let a = super::new_vehicle_automaton(&key);
    let b = super::new_vehicle_automaton(&key);
    assert!(!std::ptr::addr_eq(Rc::as_ptr(&a), Rc::as_ptr(&b)));
    assert_eq!(a.as_occupant().expect("cISC4Occupant").get_type(), VEHICLE_OCCUPANT_TYPE);
    let v = framework::object::RoleLookup::role::<dyn VehicleClass>(&a).expect("cSC4Vehicle");
    assert!(framework::object::RoleLookup::role::<dyn crate::traffic_automata::TrafficAutomatonClass>(&a).is_some());
    assert_eq!(v.vehicle().headlight_fade_timer(), 0.0);
    let u = uninit_vector();
    let pp = v.vehicle().path_pos();
    assert_eq!((pp.x, pp.y, pp.z), (u.x, u.y, u.z));
    assert_eq!(v.traffic().rd(|s| s.path_key), 0xffff);
    assert_eq!(v.traffic().populate_layer.get(), 7);
    let (lo, hi) = with_tuning_params(|p| (p.int_params[1].cast_signed(), p.int_params[2].cast_signed()));
    let s = v.automaton().rd(|s| s.default_speed);
    assert!(s >= lo.min(hi).to_f32_lossy() * SPEED_SCALE && s <= lo.max(hi).to_f32_lossy() * SPEED_SCALE);
    assert_eq!(v.automaton().rd(|s| s.speed_tween)[1], v.get_default_speed());
}

/// Behaviour: a vehicle's record holds the vehicle layer (version 2), then its traffic automaton
/// layer (version 2), then the automaton (version 8); read back, the vehicle keeps its position.
/// Why: the game saves every road vehicle through its traffic automaton base. A reader that skips
/// that layer takes the traffic version for the automaton's and the automaton's for the
/// occupant's, so every car of a saved city fails to load and is dropped as offscreen.
#[test]
fn a_vehicle_record_holds_the_traffic_automaton_layer() {
    let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    let a = super::new_vehicle_automaton(&key);
    a.set_position(&[1024.0, 270.5, 2048.0]);
    let seg = av_testkit::RamSegment::new();
    assert!(seg.write(&*a.as_serializable().expect("IGZSerializable"), 1, 2, 3));
    let rec = seg.record(1, 2, 3).expect("the vehicle's record");
    let version_at = |o: usize| u16::from_le_bytes([rec[o], rec[o + 1]]);
    assert_eq!((version_at(0), version_at(2), version_at(4)), (2, 2, 8), "vehicle, traffic automaton, automaton");
    let b = super::new_vehicle_automaton(&key);
    assert!(seg.read(&*b.as_serializable().expect("IGZSerializable"), 1, 2, 3));
    let mut p = [0.0f32; 3];
    b.get_position(&mut p);
    assert_eq!(p, [1024.0, 270.5, 2048.0]);
}
