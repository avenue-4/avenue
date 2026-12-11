//! Behaviour tests of the prop occupant kinds: terrain decal, visual effect, burnt building and automata controller.
//! Covers their COM faces and the state message the model maker redraws them from.
//! Goes through the test facade only (docs/CONTRACT-TESTS.md); the inventory is tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_testkit::World;
use av_testkit::api::*;

const CLSID_PROP: u32 = 0x2977_aa47;
const CLSID_TERRAIN_DECAL: u32 = 0x2977_aa48;
const CLSID_VISUAL_EFFECT: u32 = 0x2977_aa49;
const CLSID_BURNT_BUILDING: u32 = 0xc9ef_b016;
const CLSID_AUTOMATA_CONTROLLER: u32 = 0x2a40_17a0;
/// The prop class's own IID is answered by the interface query.
const IID_PROP_CLASS: u32 = 0xe979_3a65;

fn world() -> World {
    World::builder().classes(av_lib::CLASSES).bus().build()
}

fn same<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// Every prop class answers, after its own IID, the interface query with: MessageTarget2Interface (`0x452294aa`), PropOccupantInterface (`0x2977aa47`), the class IID `0xe9793a65`, then the occupant base's interfaces (`Serializable`, OccupantInterface, Object, the holder's two).
/// Its type is `0xa823821e` and `GetCLSID` returns its class.
#[test]
fn every_prop_class_answers_the_prop_faces() {
    let w = world();
    for clsid in [CLSID_PROP, CLSID_TERRAIN_DECAL, CLSID_VISUAL_EFFECT, CLSID_BURNT_BUILDING, CLSID_AUTOMATA_CONTROLLER]
    {
        let o = w.create::<dyn OccupantInterface>(clsid).unwrap_or_else(|| panic!("{clsid:#x}"));
        let p = o.as_prop_occupant().expect("cISC4PropOccupant");
        assert!(same(&p, &o), "{clsid:#x}: one object");
        assert!(o.role::<dyn MessageTarget2Interface>().is_some());
        assert!(
            framework::object::role_by_id::<dyn PropOccupantInterface, _>(&o, IID_PROP_CLASS).is_some(),
            "{clsid:#x}: 0xe9793a65"
        );
        assert!(o.role::<dyn PropertyHolderInterface>().is_some());
        assert_eq!(o.get_type(), 0xa823_821e);
        assert_eq!(o.role::<dyn Serializable>().unwrap().get_gzclsid(), clsid);
    }
    let w2 = world();
    assert!(w2.create::<dyn PropOccupantTerrainDecalInterface>(CLSID_TERRAIN_DECAL).is_some());
    assert!(w2.create::<dyn PropOccupantVisualEffectInterface>(CLSID_VISUAL_EFFECT).is_some());
    assert!(w2.create::<dyn PropOccupantAutomataControllerInterface>(CLSID_AUTOMATA_CONTROLLER).is_some());
}

/// `SetState` on an initialized prop to a new state posts message `0xe9c86ddb` with `SetVoid1(this)`, `SetUnknown(this: the PropOccupantInterface)` and the state in data 2.
/// Setting the same state again, or on a prop that is not initialized, posts nothing.
#[test]
fn set_state_posts_the_prop_with_its_new_state() {
    let w = world();
    let o = w.create::<dyn OccupantInterface>(CLSID_PROP).unwrap();
    let p = o.as_prop_occupant().unwrap();
    p.set_state(2);
    assert!(w.sent().is_empty(), "not initialized");
    o.init();
    w.clear_sent();
    p.set_state(3);
    p.set_state(3);
    let sent = w.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].posted);
    let m = sent[0].take::<msg::PropStateChanged>().expect("0xe9c86ddb");
    assert_eq!(m.state, 3);
    assert!(same(m.prop.as_ref().expect("SetIGZUnknown(this) as cISC4PropOccupant"), &p));
    assert_eq!(p.get_state(), 3);
}
