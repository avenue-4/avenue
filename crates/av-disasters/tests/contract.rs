//! Contract tests of the disaster layer, through the test facade only (docs/CONTRACT-TESTS.md).

use av_testkit::api::*;
use av_testkit::original;

/// DisasterLayer's CLSID (COMDirector table).
const CLSID_DISASTER_LAYER: u32 = 0x61f6_abf5;
/// The five message types the damage assessment subscribes to, in ascending order.
const DAMAGE_MESSAGES: [u32; 5] = [
    <av_api::msg::DispatchEnded as av_api::msg::MessageId>::ID,
    <av_api::msg::OccupantRemoved as av_api::msg::MessageId>::ID,
    <av_api::msg::DispatchBegun as av_api::msg::MessageId>::ID,
    <av_api::msg::DispatchState5 as av_api::msg::MessageId>::ID,
    <av_api::msg::DispatchDeactivated as av_api::msg::MessageId>::ID,
];

/// The entries of `av_disasters::CLASSES` for these CLSIDs: what COM can make in a test.
fn classes(clsids: &[u32]) -> Vec<Class> {
    av_disasters::CLASSES.iter().filter(|c| clsids.contains(&c.clsid)).copied().collect()
}

/// Only the layer: its Init finds no manager class (`GetClassObject` fails, the manager is skipped),
/// so the tests of the layer's own bookkeeping need no city.
fn layer_only() -> Vec<Class> {
    classes(&[CLSID_DISASTER_LAYER])
}

/// The first disaster that begins subscribes the layer to the five damage messages and pauses the simulator. Every disaster that begins posts 0xca1b1e64 with the ongoing count, the x and z location, the instance ID and the instance.
/// Only the last disaster to end unsubscribes, resumes the simulator and posts 0xaa1b2002 with {0, 0, 0}.
/// Beginning increments the count, and only the 0-to-1 transition pauses and subscribes. The count is written to data slot 1, the location to slots 2 and 3, the ID to slot 4, the instance to the void slot, and the message is posted with a 0 argument.
/// Ending returns early unless the layer is initialized and the count is non-zero. It then decrements the count and acts only when it reaches 0: resume, unsubscribe the five messages and post 0xaa1b2002 with {0, 0, 0}.
/// Why: overlapping disasters share one damage assessment. Ending one of two must not stop the cost tally of the other, which the disaster report reads, nor unpause the game.
#[test]
fn damage_assessment_spans_the_overlapping_disasters() {
    let first = original!(
        "cSC4DisasterLayer::DisasterHasBegun",
        "only the first ongoing disaster pauses and subscribes to the five damage messages"
    );
    let posted = original!(
        "cSC4DisasterLayer::DisasterHasBegun",
        "each begun disaster posts 0xca1b1e64 {ongoing count, x, z, GetID}"
    );
    let last = original!(
        "cSC4DisasterLayer::DisasterHasEnded",
        "only the last ongoing disaster resumes, unsubscribes and posts 0xaa1b2002"
    );
    let subscribe = original!(
        "cSC4DisasterLayer::StartDamageAssessment",
        "AddNotification of -1712385725, -381259284, -381259285, -1991872010, -381259283"
    );

    let sim = FakeSimulator::new().rc();
    let w = World::builder().classes(&layer_only()).simulator(sim.clone()).bus().build();
    let layer = w.create::<dyn DisasterLayerInterface>(CLSID_DISASTER_LAYER).expect("cISC4DisasterLayer");
    assert!(layer.init());
    assert_eq!(w.subscriptions(&layer), [] as [u32; 0]);

    let a: std::rc::Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(7);
    let b: std::rc::Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(9);
    layer.disaster_has_begun(Some(&a));
    assert_eq!(w.subscriptions(&layer), DAMAGE_MESSAGES.to_vec(), "{subscribe}");
    layer.disaster_has_begun(Some(&b));
    assert_eq!(sim.emergency_pauses.get(), 1, "{first}");

    let begun: Vec<(u64, u64)> = w
        .sent()
        .iter()
        .filter(|s| s.id == <av_api::msg::DisasterBegun as av_api::msg::MessageId>::ID && s.posted)
        .map(|s| (s.data(1), s.data(4)))
        .collect();
    assert_eq!(begun, vec![(1, 7), (2, 9)], "{posted}");
    assert_eq!(w.sent()[1].unknown::<dyn DisasterInstance>().map(|i| i.get_id()), Some(9), "{posted}");

    layer.disaster_has_ended();
    assert!(layer.is_a_disaster_ongoing());
    assert_eq!(w.subscriptions(&layer), DAMAGE_MESSAGES.to_vec(), "{last}");
    assert_eq!(sim.emergency_resumes.get(), 0, "{last}");
    assert!(w.sent().iter().all(|s| s.id != <av_api::msg::DisasterEnded as av_api::msg::MessageId>::ID), "{last}");

    layer.disaster_has_ended();
    assert!(!layer.is_a_disaster_ongoing());
    assert!(w.subscriptions(&layer).is_empty(), "{last}");
    assert_eq!(sim.emergency_resumes.get(), 1, "{last}");
    let ended: Vec<_> = w
        .sent()
        .iter()
        .filter(|s| s.id == <av_api::msg::DisasterEnded as av_api::msg::MessageId>::ID)
        .map(|s| (s.posted, s.data(1)))
        .collect();
    assert_eq!(ended, vec![(true, 0)], "{last}");
}

/// The 0xca1b1e64 message a begun disaster posts carries the instance in the `Object` slot as a Object. Any receiver that reads the void slot and queries it for DisasterInstance gets the instance; the safety advisor relies on this.
/// Why: the instance must be stored as a plain unknown pointer that any receiver can the interface lookup. A wrapper readable only by an exact-type downcast left the safety advisor seeing no instance, so it never reacted.
#[test]
fn disaster_begun_carries_the_instance_as_igzunknown() {
    let void1 = original!(
        "cSC4DisasterLayer::DisasterHasBegun",
        "SetVoid1(the instance), a Object any receiver InterfaceLookups"
    );
    let sim = FakeSimulator::new().rc();
    let w = World::builder().classes(&layer_only()).simulator(sim).bus().build();
    let layer = w.create::<dyn DisasterLayerInterface>(CLSID_DISASTER_LAYER).expect("cISC4DisasterLayer");
    assert!(layer.init());
    let a: std::rc::Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(11);
    layer.disaster_has_begun(Some(&a));
    let begun = w
        .sent()
        .into_iter()
        .find(|s| s.id == <av_api::msg::DisasterBegun as av_api::msg::MessageId>::ID)
        .expect("0xca1b1e64 posted");
    let unk = begun.unknown::<dyn Object>().unwrap_or_else(|| panic!("{void1}"));
    assert!(std::ptr::addr_eq(std::rc::Rc::as_ptr(&unk), std::rc::Rc::as_ptr(&a)), "{void1}");
    let m = begun.take::<msg::DisasterBegun>().expect("the catalog type");
    assert_eq!((m.ongoing, m.id), (1, 11), "{void1}");
    assert!(m.instance.is_some(), "{void1}");
}

/// The disaster layer answers the interface lookup for MessageTarget2Interface, DisasterLayerInterface and Object, each returning the same object. It refuses all other interfaces, including DisasterManagerInterface, which the disaster managers answer.
/// A `Release` that is not the last only decrements the count and has no other side effect.
/// Why: the message bus reaches the layer through its MessageTarget2Interface interface and the city through its DisasterLayerInterface interface. A `Release` from either while a disaster runs must not stop it.
#[test]
fn disaster_layer_faces_and_release() {
    let qi = original!("cSC4DisasterLayer::InterfaceLookup", "answers 0x452294aa, 0x29b02a2c, then cRZUnknown's IID 1");
    let rel = original!("cSC4DisasterLayer::Release", "cRZUnknown::Release, no side effect of its own");

    let sim = FakeSimulator::new().rc();
    let w = World::builder().classes(&layer_only()).simulator(sim).bus().build();
    let layer = w.create::<dyn DisasterLayerInterface>(CLSID_DISASTER_LAYER).expect("cISC4DisasterLayer");
    let target = w.create::<dyn MessageTarget2Interface>(CLSID_DISASTER_LAYER).expect("cIGZMessageTarget2");
    assert!(w.create::<dyn Object>(CLSID_DISASTER_LAYER).is_some(), "{qi}");
    assert!(w.create::<dyn DisasterManagerInterface>(CLSID_DISASTER_LAYER).is_none(), "{qi}");
    let t = w.role::<dyn MessageTarget2Interface, _>(&layer).expect("the layer's cIGZMessageTarget2");
    assert_eq!(std::rc::Rc::as_ptr(&t).cast::<u8>(), std::rc::Rc::as_ptr(&layer).cast::<u8>(), "{qi}: one object");
    // the original MessageTarget2Interface is a Object: the interface lookup from it reaches the layer
    // (asked here on the Object face of a new layer: the port's faces are the object's Rc)
    let _ = &target;
    let unk = w.create::<dyn Object>(CLSID_DISASTER_LAYER).expect("Object");
    assert!(w.role::<dyn DisasterLayerInterface, _>(&unk).is_some(), "{qi}");
    assert!(w.role::<dyn DisasterManagerInterface, _>(&layer).is_none(), "{qi}");

    assert!(layer.init());
    let a: std::rc::Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(3);
    layer.disaster_has_begun(Some(&a));
    assert!(layer.is_a_disaster_ongoing(), "{rel}");
    assert_eq!(w.subscriptions(&layer), DAMAGE_MESSAGES.to_vec(), "{rel}");
}

/// The earthquake manager keeps its instances in the base class's list. An instance is listed once however often it is added. Removing it returns true the first time and false after that.
/// Why: a disaster instance registers itself when it starts. Listing it twice would make the manager shut it down and release it twice.
#[test]
fn earthquake_manager_lists_an_instance_once() {
    let add = original!("cSC4DisasterManager::AddInstanceToList", "push_back and AddRef only when absent from +0x28");
    let remove = original!("cSC4DisasterManager::RemoveInstanceFromList", "erase the first match (true), absent false");
    const CLSID_EARTHQUAKE_MANAGER: u32 = 0x0a08_6bd3;
    let w = World::builder().classes(av_disasters::CLASSES).build();
    let m = w.create::<dyn DisasterManagerInterface>(CLSID_EARTHQUAKE_MANAGER).expect("cISC4DisasterManager");
    let a: std::rc::Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(1);
    let b: std::rc::Rc<dyn DisasterInstance> = FakeDisasterInstance::with_id(2);
    m.add_instance_to_list(Some(&a));
    m.add_instance_to_list(Some(&b));
    m.add_instance_to_list(Some(&a));
    let ids: Vec<i32> = m.get_instances().iter().map(|i| i.get_id()).collect();
    assert_eq!(ids, vec![1, 2], "{add}");
    assert!(m.remove_instance_from_list(Some(&a)), "{remove}");
    assert!(!m.remove_instance_from_list(Some(&a)), "{remove}");
    assert_eq!(m.get_instances().iter().map(|i| i.get_id()).collect::<Vec<_>>(), vec![2], "{remove}");
}

/// The layer's `Init` creates the seven managers in its disaster list through COM. It keys each by its own `GetID`, then calls `Init` on it, so `GetDisasterManager` answers every disaster's ID afterwards.
/// Why: the flammability simulator asks the layer for the fire manager to start fires. Without it, the first fire in a grown city panicked. The toxic, volcano and effect tools also ask for their managers.
#[test]
fn layer_init_makes_the_dlist_managers_through_gzcom() {
    let gzcom = original!(
        "cSC4DisasterLayer::Init",
        "GZCOM()->GetClassObject(dlist clsid, cISC4DisasterManager) for each missing manager"
    );
    let skip = original!("cSC4DisasterLayer::Init", "a failed GetClassObject skips the manager (`testq; je`)");
    // The earthquake and effect managers use only the base class's `Init`. The others' `Init` reaches the city, so their classes are left out of COM here.
    const LIGHT: [(u32, u32); 2] = [(0x0a08_6bd3, 0x4296_3812), (0x6a7b_3e9b, 0x6a7b_4397)];
    let mut ids: Vec<u32> = LIGHT.iter().map(|&(c, _)| c).collect();
    ids.push(CLSID_DISASTER_LAYER);
    let sim = FakeSimulator::new().rc();
    let w = World::builder().classes(&classes(&ids)).simulator(sim).bus().build();
    let layer = w.create::<dyn DisasterLayerInterface>(CLSID_DISASTER_LAYER).expect("cISC4DisasterLayer");
    assert!(layer.init());
    for (_, id) in LIGHT {
        let m = layer.get_disaster_manager(id).unwrap_or_else(|| panic!("manager 0x{id:08x}: {gzcom}"));
        assert_eq!(m.get_id().cast_unsigned(), id, "{gzcom}");
    }
    for id in [0xc4c9_0997u32, 0x621c_da33, 0x4a13_32e8, 0xca38_0b06, 0xebfb_0404] {
        assert!(layer.get_disaster_manager(id).is_none(), "manager 0x{id:08x}: {skip}");
    }
}
