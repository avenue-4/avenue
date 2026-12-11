//! Tests for the persistence resource base embedded in `PathInfo`.
//! Covers the interface lookup for both interfaces, the key accessors, `GetRefCount`, and the copy constructor, which starts a fresh base with a zero key.
use super::*;
use framework::object::RoleLookup;
use persist::iface::{PersistResourceInterface, PersistResourceKey};

fn res(p: &Rc<PathInfo>) -> Rc<dyn PersistResourceInterface> {
    p.role::<dyn PersistResourceInterface>().expect("+0x8 face")
}

#[test]
fn query_interface_faces() {
    let p = PathInfo::new_empty();
    assert!(std::rc::Rc::clone(&p).by_id(IID_PATH_INFO).is_some());
    assert!(std::rc::Rc::clone(&p).by_id(IID_IGZ_PERSIST_RESOURCE).is_some());
    assert!(std::rc::Rc::clone(&p).by_id(1).is_none());
    assert!(p.role::<dyn PathInfoInterface>().is_some());
    assert!(std::rc::Rc::clone(&p).by_id(1).is_none());
    // Both faces are the same object.
    let r = res(&p);
    assert!(std::ptr::eq(Rc::as_ptr(&r).cast::<()>(), Rc::as_ptr(&p).cast::<()>()));
}

#[test]
fn key_accessors_and_ref_count() {
    let p = PathInfo::new_empty();
    let r = res(&p);
    assert_eq!(r.get_key(), PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 });
    let k = PersistResourceKey { type_id: 0x2966_78f7, group_id: 0x6966_8828, instance_id: 0x4b00 };
    assert!(r.set_key(&k));
    assert_eq!((r.get_key(), r.get_type(), r.get_group(), r.get_instance()), (k, 0x2966_78f7, 0x6966_8828, 0x4b00));
    assert!(r.set_type(1) && r.set_group(2) && r.set_instance(3));
    assert_eq!(r.get_key(), PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 });
    // `p` and `r`: two strong references.
    assert_eq!(r.get_ref_count(), 2);
    drop(r);
    assert_eq!(res(&p).get_ref_count(), 2);
}

#[test]
fn copy_starts_a_fresh_resource_base() {
    let p = PathInfo::new_empty();
    res(&p).set_key(&PersistResourceKey { type_id: 7, group_id: 8, instance_id: 9 });
    p.set_use_elevation_flag(true);
    let c = PathInfo::new_copy(&p);
    assert_eq!(res(&c).get_key(), PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 });
    assert!(c.use_elevation());
}
