use super::*;
use framework::object::IID_OBJECT;
use framework::object::RoleLookup;

#[test]
fn types_from_the_constructors() {
    let c = CanvasMessage::new();
    assert_eq!(c.get_type(), 437281546);
    assert_eq!(c.event_type(), -1);
    c.initialize(5);
    assert_eq!(c.event_type(), 5);
    let m = MouseMessage::new();
    m.initialize(3, (10, 20), 0x8, -120);
    assert_eq!(m.get_type(), 0xFA0C6390);
    assert_eq!((m.event_type(), m.position(), m.key_flags(), m.wheel_delta()), (3, (10, 20), 8, -120));
    let k = KeyMessage::new();
    assert_eq!(k.get_type(), 2047887184);
    k.initialize(4, 65, 2, 3);
    assert_eq!((k.event_type(), k.key(), k.key_flags(), k.repeat_count()), (4, 65, 2, 3));
}

/// Faces are matched in the order the interface lookup compares them; another message's IID is refused.
#[test]
fn faces_answer_their_iids_only() {
    let msg2 = <dyn Message2 as framework::object::InterfaceId>::IID;
    assert_eq!(CanvasMessage::interface_ids(), &[msg2, IID_OBJECT, IID_IGZCANVASMESSAGE]);
    assert_eq!(MouseMessage::interface_ids(), &[msg2, IID_OBJECT, IID_IGZMOUSEMESSAGE]);
    assert_eq!(KeyMessage::interface_ids(), &[msg2, IID_OBJECT, IID_IGZKEYMESSAGE]);

    let c = CanvasMessage::new();
    assert!(c.role::<dyn CanvasMessageInterface>().is_some());
    assert!(c.role::<dyn MouseMessageInterface>().is_none());
    assert!(c.role::<dyn KeyMessageInterface>().is_none());
    assert!(c.role::<dyn Object>().is_some());

    let m = MouseMessage::new();
    m.initialize(13, (1, 2), 0, 0);
    let face = m.role::<dyn MouseMessageInterface>().expect("mouse face");
    assert_eq!(face.position(), (1, 2));
    assert!(Rc::ptr_eq(&(face as Rc<dyn MouseMessageInterface>), &(m.clone() as Rc<dyn MouseMessageInterface>)));
    assert!(m.role::<dyn KeyMessageInterface>().is_none());
    assert!(m.role::<dyn CanvasMessageInterface>().is_none());
    assert_eq!(m.role::<dyn Message2>().unwrap().get_type(), MSG_TYPE_MOUSE);

    let k = KeyMessage::new();
    assert_eq!(k.role::<dyn KeyMessageInterface>().unwrap().get_type(), MSG_TYPE_KEY);
    assert!(k.role::<dyn MouseMessageInterface>().is_none());
}

/// The queried face is the same object: Initialize through it is seen
/// by the owner.
#[test]
fn face_writes_reach_the_object() {
    let k = KeyMessage::new();
    k.role::<dyn KeyMessageInterface>().unwrap().initialize(1, 0x41, 0x10, 2);
    assert_eq!((k.event_type(), k.key(), k.key_flags(), k.repeat_count()), (1, 0x41, 0x10, 2));
}
