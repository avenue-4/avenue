//! Behaviour tests for the construction occupant: the scaffold, crane and dust a lot shows while under construction, and the messages that tell the audio and the model maker about it. Runs through the test facade only (docs/CONTRACT-TESTS.md); the inventory is tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{FakeAnimationTickManager, World};

const CLSID_CONSTRUCTION_OCCUPANT: u32 = 0xa97f_909e;
const SERVICE_ANIMATION_TICK_MANAGER: u32 = 0x86ad_10ec;

/// A prop manager that knows no prop profile, so static class init queries it for the universal and ground-only props.
struct Props;
impl Object for Props {}
impl FakePropManagerInterface for Props {
    fn get_prop_profile_ptr(&self, _id: u32) -> Option<PropOccupant_PropProfile> {
        None
    }
}

/// A texture binding factory without the scaffold textures (Init asks it for 6 x 5 keys).
#[derive(Default)]
struct Textures {
    asked: std::cell::Cell<u32>,
}
impl Object for Textures {}
impl FakeTextureBindingFactoryInterface for Textures {
    fn get_binding_by_key(&self, _key: &PersistResourceKey) -> Option<Rc<TextureBindingRef>> {
        self.asked.set(self.asked.get() + 1);
        None
    }
}

fn world(atm: &Rc<FakeAnimationTickManager>) -> World {
    World::builder()
        .classes(av_lib::CLASSES)
        .prop_manager(Rc::new(Props))
        .texture_binding_factory(Rc::new(Textures::default()))
        .service::<dyn AnimationTickManagerInterface>(SERVICE_ANIMATION_TICK_MANAGER, atm.clone())
        .no_resources()
        .bus()
        .build()
}

fn same<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// The class answers the construction occupant interface, plus the occupant base's interfaces (`Serializable`, `OccupantInterface`, `Object`, and the property holder's two).
#[test]
fn the_construction_occupant_answers_its_faces() {
    let atm = FakeAnimationTickManager::rc();
    let w = world(&atm);
    let c = w
        .create::<dyn ConstructionOccupantInterface>(CLSID_CONSTRUCTION_OCCUPANT)
        .expect("GZCOM_CreatecSC4ConstructionOccupant");
    let o = c.as_occupant().expect("AsOccupant");
    assert!(same(&o.as_construction_occupant().unwrap(), &c));
    assert!(o.role::<dyn PropertyHolderInterface>().is_some());
    assert!(o.role::<dyn ExemplarPropertyHolderInterface>().is_some());
    assert_eq!(o.role::<dyn Serializable>().unwrap().get_gzclsid(), CLSID_CONSTRUCTION_OCCUPANT);
}

/// Init subscribes the occupant to the animation tick (`AddTickableObject` on the animation tick manager).
/// Shutdown of an initialized occupant posts a construction message with `SetUnknown(AsOccupant())` and data `1`/`false`, via `MessagePost(msg, false)` on the shared message sender. It then posts the base class's own message and leaves the tick.
#[test]
fn shutdown_posts_the_construction_shutdown_message() {
    let atm = FakeAnimationTickManager::rc();
    let w = world(&atm);
    let o = w.create::<dyn OccupantInterface>(CLSID_CONSTRUCTION_OCCUPANT).unwrap();
    assert!(o.init());
    assert_eq!(atm.targets.borrow().len(), 1, "Init joins the animation tick");
    w.clear_sent();
    assert!(o.shutdown());
    let sent = w.sent();
    let ids: Vec<(u32, bool)> = sent.iter().map(|s| (s.id, s.posted)).collect();
    assert_eq!(ids, vec![(0xc9e7_b1e8, true), (0x99ef_1141, true)], "SendConstructionMessage is a MessagePost");
    let m = sent[0].take::<msg::ConstructionShutdown>().expect("0xc9e7b1e8");
    assert!(!m.flag);
    assert!(same(m.occupant.as_ref().expect("SetIGZUnknown(AsOccupant())"), &o));
    assert!(atm.targets.borrow().is_empty(), "Shutdown leaves the animation tick");
}
