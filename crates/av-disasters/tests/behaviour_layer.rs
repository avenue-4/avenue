//! Behaviour tests of DisasterLayer: the disaster switch, the disaster locations the "go to
//! disaster" button walks, and the damage tally of the disaster report. Through the test facade
//! only (docs/CONTRACT-TESTS.md); the inventory is tests/BEHAVIOURS.md.

use av_api::msg::{self, MessageId};
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;

const CLSID_DISASTER_LAYER: u32 = 0x61f6_abf5;
/// The damage-cost property `DoOnOccupantRemoval` reads (`movl $0x8a1c3e72, %esi`).
const PROP_DAMAGE_COST: u32 = 0x8a1c_3e72;
/// Occupant type id reported for a network tile; a building reports a different id (0x278128a0).
const OCCUPANT_NETWORK: u32 = 0xc772_bf98;
const OCCUPANT_FLORA: u32 = 0x7475_8926;

fn layer_world(city: Rc<FakeCity>) -> (World, Rc<dyn DisasterLayerInterface>) {
    let classes: Vec<Class> =
        av_disasters::CLASSES.iter().filter(|c| c.clsid == CLSID_DISASTER_LAYER).copied().collect();
    let w = World::builder().classes(&classes).simulator(FakeSimulator::new().rc()).city(city).bus().build();
    let layer = w.create::<dyn DisasterLayerInterface>(CLSID_DISASTER_LAYER).expect("cISC4DisasterLayer");
    assert!(layer.init());
    (w, layer)
}

/// Behaviour: the disaster switch nests. Each EnableDisasters(false) adds one to a counter and each EnableDisasters(true) takes one, never below 0. Disasters are enabled only at 0, and the call answers the new state. A new layer starts enabled.
/// Why: the driving mode turns disasters off while the player drives and back on after. An extra "on" must not cancel another owner's "off", and an extra "on" at 0 must not leave the counter negative.
#[test]
fn the_disaster_switch_nests_and_floors_at_zero() {
    let counter = original!(
        "cSC4DisasterLayer::EnableDisasters",
        "+0x68 += enable ? -1 : 1, floored at 0; answers DisastersEnabled"
    );
    let enabled = original!("cSC4DisasterLayer::DisastersEnabled", "enabled only while +0x68 == 0");
    let (_w, layer) = layer_world(FakeCity::new().rc());
    assert!(layer.disasters_enabled(), "{enabled}");
    assert!(!layer.enable_disasters(false), "{counter}");
    assert!(!layer.enable_disasters(false), "{counter}");
    assert!(!layer.enable_disasters(true), "two offs need two ons: {counter}");
    assert!(layer.enable_disasters(true), "{counter}");
    assert!(layer.enable_disasters(true), "{counter}");
    assert!(!layer.enable_disasters(false), "the extra on did not go below 0: {counter}");
    assert!(!layer.disasters_enabled(), "{enabled}");
}

/// Behaviour: every registered disaster location is kept in order. `GetDisasterLocationByIndex` answers the instance and cell of an index in range (false for a negative or past-the-end index). `UnregisterDisasterLocations` removes every location of that instance (all of them for null) and answers whether any went.
/// Why: the disaster report's location list and the "next disaster" button read these. A fire that ends must take only its own locations with it.
#[test]
fn disaster_locations_are_kept_per_instance() {
    let register = original!("cSC4DisasterLayer::RegisterDisasterLocation", "push_back {instance, x, z}");
    let by_index = original!(
        "cSC4DisasterLayer::GetDisasterLocationByIndex",
        "index < 0 or >= size answers false; else the instance and x, z"
    );
    let unregister = original!(
        "cSC4DisasterLayer::UnregisterDisasterLocations",
        "every entry of the instance (all for null) erased; true when one was"
    );
    let (_w, layer) = layer_world(FakeCity::new().rc());
    let a: Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(1);
    let b: Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(2);
    layer.register_disaster_location(Some(&a), 3, 4, None, 0, false);
    layer.register_disaster_location(Some(&b), 10, 11, None, 0, false);
    layer.register_disaster_location(Some(&a), 5, 6, None, 0, false);
    assert_eq!(layer.get_disaster_location_count(), 3, "{register}");
    let at = |i: i32| {
        let mut inst = None;
        let (mut x, mut z) = (-1, -1);
        let ok = layer.get_disaster_location_by_index(i, &mut inst, Some(&mut x), Some(&mut z));
        ok.then(|| (inst.map(|i| i.get_id()), x, z))
    };
    assert_eq!(at(0), Some((Some(1), 3, 4)), "{by_index}");
    assert_eq!(at(1), Some((Some(2), 10, 11)), "{by_index}");
    assert_eq!(at(2), Some((Some(1), 5, 6)), "{by_index}");
    assert_eq!(at(3), None, "{by_index}");
    assert_eq!(at(-1), None, "{by_index}");

    assert!(layer.unregister_disaster_locations(Some(&a)), "{unregister}");
    assert_eq!(layer.get_disaster_location_count(), 1, "{unregister}");
    assert_eq!(at(0), Some((Some(2), 10, 11)), "{unregister}");
    assert!(!layer.unregister_disaster_locations(Some(&a)), "nothing left of a: {unregister}");
    assert!(layer.unregister_disaster_locations(None), "{unregister}");
    assert_eq!(layer.get_disaster_location_count(), 0, "{unregister}");
}

/// Behaviour: the most recent location of an instance (of any instance, for null) is re-resolved before it is answered. An entry without an occupant takes the instance's current `GetLocation` when that succeeds and keeps its registered cell when it fails. An instance with no location answers false.
/// Why: a moving disaster (the UFO, a riot) registers once and the camera must follow it. The disaster-begun event (0xca1b1e64) carries this location.
#[test]
fn most_recent_location_follows_the_instance() {
    let recent = original!(
        "cSC4DisasterLayer::GetMostRecentDisasterLocation",
        "the last entry of the instance (any for null); false without one"
    );
    let resolve = original!(
        "cSC4DisasterLayer::ResolveDisasterLocation",
        "no occupant: the instance's GetLocation, when true, replaces x/z"
    );
    let (_w, layer) = layer_world(FakeCity::new().rc());
    let moving = FakeDisasterInstance::with_id(1);
    let still = FakeDisasterInstance::with_id(2);
    let (m, s): (Rc<dyn DisasterInstance>, Rc<dyn DisasterInstance>) = (moving.clone(), still.clone());
    let other: Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(3);
    layer.register_disaster_location(Some(&m), 1, 1, None, 0, false);
    layer.register_disaster_location(Some(&s), 7, 8, None, 0, false);
    moving.location.set(Some((20, 30)));
    let get = |i: Option<&Rc<dyn DisasterInstance>>| {
        let (mut x, mut z) = (-1, -1);
        layer.get_most_recent_disaster_location(i, Some(&mut x), Some(&mut z)).then_some((x, z))
    };
    assert_eq!(get(Some(&m)), Some((20, 30)), "{resolve}");
    assert_eq!(get(Some(&s)), Some((7, 8)), "GetLocation false keeps the cell: {resolve}");
    assert_eq!(get(None), Some((7, 8)), "{recent}");
    assert_eq!(get(Some(&other)), None, "{recent}");
    // the resolved cell is stored back in the entry
    let mut inst = None;
    let (mut x, mut z) = (0, 0);
    assert!(layer.get_disaster_location_by_index(0, &mut inst, Some(&mut x), Some(&mut z)));
    assert_eq!((x, z), (20, 30), "{resolve}");
}

/// Behaviour: "go to the next disaster" starts at the most recent location and walks back one per press, wrapping from the oldest to the newest. It centres the view on the cell's centre position. With no location it does nothing and answers false.
/// Why: the disaster button in the city's top bar cycles the camera through the ongoing disasters, newest first.
#[test]
fn go_to_next_disaster_walks_back_from_the_newest() {
    let cursor = original!(
        "cSC4DisasterLayer::GetNextDisasterLocation",
        "starts at the newest entry, then one back per call, wrapping to the newest"
    );
    let go = original!(
        "cSC4DisasterLayer::GoToNextDisaster",
        "false without location; else CellCenterToPosition of its cell"
    );
    struct Flat;
    impl Object for Flat {}
    impl FakeTerrainMapInterface for Flat {
        fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
            0.0
        }
    }
    impl FakeTerrainInterface for Flat {}
    struct NoCamera;
    impl Object for NoCamera {}
    impl FakeRender3DInterface for NoCamera {
        fn get_camera_control(&self) -> Option<Rc<CameraControlImpl>> {
            None
        }
    }
    let city = FakeCity::new().with_size(1024.0, 1024.0).rc();
    let classes: Vec<Class> =
        av_disasters::CLASSES.iter().filter(|c| c.clsid == CLSID_DISASTER_LAYER).copied().collect();
    let w = World::builder()
        .classes(&classes)
        .city(city.clone())
        .terrain(Rc::new(Flat))
        .renderer(Rc::new(NoCamera))
        .bus()
        .build();
    let layer = w.create::<dyn DisasterLayerInterface>(CLSID_DISASTER_LAYER).expect("cISC4DisasterLayer");
    assert!(layer.init());
    assert!(!layer.go_to_next_disaster(), "{go}");
    let a: Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(1);
    for (x, z) in [(1, 1), (2, 2), (3, 3)] {
        layer.register_disaster_location(Some(&a), x, z, None, 0, false);
    }
    for _ in 0..4 {
        assert!(layer.go_to_next_disaster(), "{go}");
    }
    assert_eq!(*city.centered_cells.borrow(), vec![(3, 3), (2, 2), (1, 1), (3, 3)], "{cursor}");
}

/// Behaviour: while a disaster runs, every occupant removed from the city adds its damage cost (property 0x8a1c3e72) to the disaster's total. A network tile without the property costs kDamageCostPerNetworkTile (10). Nothing is tallied in a city that is not established, nor once the disaster is over, because the layer is no longer subscribed.
/// The layer subscribes to event 0x99ef1143 only for the duration of a disaster.
/// Why: the disaster report's "damage" figure is this sum. Counting outside a disaster would charge ordinary demolitions to the next one.
#[test]
fn removed_occupants_add_their_damage_cost_during_a_disaster() {
    let tally = original!(
        "cSC4DisasterLayer::DoOnOccupantRemoval",
        "established city: += the occupant's 0x8a1c3e72, a network tile without it += 10"
    );
    let window = original!(
        "cSC4DisasterLayer::StartDamageAssessment",
        "0x99ef1143 is subscribed only while a disaster is ongoing"
    );
    let city = FakeCity::new().established().rc();
    let (w, layer) = layer_world(city.clone());
    let removed = |o: &Rc<FakeOccupant>| {
        let u: Rc<dyn Object> = o.occupant();
        w.send(<msg::OccupantRemoved as MessageId>::ID, Msg::new().unknown(u));
    };
    let tree = FakeOccupant::at_cell(OCCUPANT_FLORA, 1, 1).with(PROP_DAMAGE_COST, FakeValue::Sint64(250));
    let road = FakeOccupant::at_cell(OCCUPANT_NETWORK, 2, 1);
    let priced_road = FakeOccupant::at_cell(OCCUPANT_NETWORK, 3, 1).with(PROP_DAMAGE_COST, FakeValue::Sint64(4));

    removed(&tree);
    assert_eq!(layer.get_disaster_cost().cost, 0, "{window}");

    let d: Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(7);
    layer.disaster_has_begun(Some(&d));
    removed(&tree);
    removed(&road);
    removed(&priced_road);
    assert_eq!(layer.get_disaster_cost().cost, 250 + 10 + 4, "{tally}");

    city.established.set(false);
    removed(&tree);
    assert_eq!(layer.get_disaster_cost().cost, 264, "not established: {tally}");

    city.established.set(true);
    layer.disaster_has_ended();
    removed(&tree);
    assert_eq!(layer.get_disaster_cost().cost, 264, "{window}");
}

/// Behaviour: the first disaster to begin pauses the city, starts damage assessment and disables saving. The last to end re-enables saving first.
/// Why: a city cannot be saved in the middle of a disaster (the save button greys out). Two overlapping disasters must not re-enable saving when the first ends.
#[test]
fn saving_is_off_while_any_disaster_runs() {
    let off = original!("cSC4DisasterLayer::DisasterHasBegun", "the first ongoing disaster calls DisableSave");
    let on = original!("cSC4DisasterLayer::DisasterHasEnded", "the last one to end calls EnableSave");
    let city = FakeCity::new().rc();
    let (_w, layer) = layer_world(city.clone());
    let a: Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(1);
    let b: Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(2);
    layer.disaster_has_begun(Some(&a));
    layer.disaster_has_begun(Some(&b));
    assert_eq!(city.save_disabled.get(), 1, "{off}");
    layer.disaster_has_ended();
    assert_eq!(city.save_enabled.get(), 0, "{on}");
    layer.disaster_has_ended();
    assert_eq!(city.save_enabled.get(), 1, "{on}");
}
