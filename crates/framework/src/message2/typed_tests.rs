use super::*;
use crate::Object;
use crate::object::IID_OBJECT;
use crate::object::RoleLookup;

trait ThingInterface: Object {
    fn n(&self) -> u32;
}
crate::interface_id!(dyn ThingInterface = 0x7777);
struct Thing;
impl Object for Thing {
    crate::interfaces! { Thing { dyn Object, dyn ThingInterface } }
}
impl ThingInterface for Thing {
    fn n(&self) -> u32 {
        42
    }
}
fn thing() -> Rc<dyn ThingInterface> {
    Rc::new(Thing)
}

crate::message!(ThingMoved = 0x1234_5678 { data1: u32, data2: i32, unknown: dyn ThingInterface });
crate::message!(Bare = 0x99);
crate::message!(Named = 0x9a { who @ string: String, n @ data3: u32 });

#[test]
fn message2_standard_faces() {
    let m = StandardMessage::new();
    for iid in [IID_IGZMESSAGE2, IID_OBJECT, IID_IGZMESSAGE2STANDARD] {
        assert!(m.clone().by_id(iid).is_some(), "{iid:x}");
    }
    assert!(m.clone().by_id(0x452294aa).is_none());
    assert_eq!(m.role::<dyn Message2>().unwrap().get_type(), 0);
    assert!(m.role::<dyn Message2StandardInterface>().is_some());
}

#[test]
fn typed_round_trip() {
    let t = thing();
    let m = make::<ThingMoved>(&ThingMoved { data1: 7, data2: -3, unknown: Some(t.clone()) });
    assert_eq!(m.get_type(), 0x1234_5678);
    assert!(m.get_has_data(1) && m.get_has_data(2) && !m.get_has_data(3));
    assert_eq!(m.get_data(2), (-3i32).wrap::<u64>());
    let d = receive::<ThingMoved>(&*m).unwrap();
    assert_eq!((d.data1, d.data2), (7, -3));
    assert!(Rc::ptr_eq(&d.unknown.unwrap(), &t));
    assert!(receive::<Bare>(&*m).is_none(), "another ID");
    assert!(receive::<Bare>(&*make::<Bare>(&Bare {})).is_some());
}

/// The string slot: `SetString` sets the has-string bit (0x40) only when given a string, and `GetString` reads it back.
#[test]
fn typed_string_slot() {
    let m = make::<Named>(&Named { who: Some("mayor".into()), n: 4 });
    assert_eq!(m.get_string().as_deref(), Some("mayor"));
    assert_eq!(m.get_data(3), 4);
    let d = receive::<Named>(&*m).unwrap();
    assert_eq!((d.who.as_deref(), d.n), (Some("mayor"), 4));
    let none = make::<Named>(&Named::default());
    assert_eq!(none.get_string(), None);
    assert_eq!(receive::<Named>(&*none).unwrap().who, None);
}

#[test]
fn unknown_slot_is_typed() {
    let t = thing();
    let m = make::<ThingMoved>(&ThingMoved { unknown: Some(t.clone()), ..Default::default() });
    assert_eq!(m.get_unknown().unwrap().role::<dyn ThingInterface>().unwrap().n(), 42);
    // `SetUnknown`: the bit follows whether one is given.
    let m2 = StandardMessage::with_type(0x1234_5678);
    m2.set_unknown(Some(t.clone() as Rc<dyn Object>));
    assert_eq!(m2.has() & HAS_UNKNOWN, HAS_UNKNOWN);
    let d = receive::<ThingMoved>(&*m2).unwrap();
    assert!(Rc::ptr_eq(&d.unknown.unwrap(), &t));
    m2.set_unknown(None);
    assert!(m2.get_unknown().is_none());
    assert_eq!(m2.has() & HAS_UNKNOWN, 0);
}
