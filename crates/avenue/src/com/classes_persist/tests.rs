use super::*;
use framework::object::RoleLookup as _;
use persist::iface::PersistResourceFactory;

use ::av_networks::fakes::FakePersistDBSerialRecord;

fn cursor() -> Rc<dyn CursorInterface> {
    av_lib::sl_cursor::Cursor::new_default()
}

#[test]
fn cursor_resource_set_get_and_qi() {
    let r = CursorResource::with_cursor(None);
    assert!(r.cursor().is_none());
    assert!(r.cursor_as(IID_IGZ_CURSOR).is_none());
    assert!(r.clone().by_id(IID_IGZ_CURSOR).is_none(), "no cursor: not a cIGZCursor");
    let c = cursor();
    assert!(r.set_cursor(Some(&c)));
    assert!(r.cursor().is_some());
    assert!(r.cursor_as(IID_IGZ_CURSOR).unwrap().role::<dyn CursorInterface>().is_some());
    // The cursor's interface answers first.
    assert!(r.clone().by_id(IID_IGZ_CURSOR).is_some());
    assert!(r.role::<dyn CursorInterface>().is_some());
    assert!(r.role::<dyn CursorResourceInterface>().is_some());
    assert!(r.clone().by_id(IID_IGZ_PERSIST_RESOURCE).is_some());
    assert!(!r.load_from_serial_record(None));
    assert!(r.set_cursor(None));
    assert!(r.cursor().is_none());
}

#[test]
fn cursor_resource_key_base() {
    let r = CursorResource::with_cursor(None);
    r.set_type(CURSOR_RESOURCE_TYPE);
    r.set_group(2);
    r.set_instance(3);
    assert_eq!(r.get_key(), PersistResourceKey { type_id: CURSOR_RESOURCE_TYPE, group_id: 2, instance_id: 3 });
    assert_eq!(r.get_ref_count(), 1);
}

#[test]
fn cursor_factory_create_and_serial() {
    let f = PersistFactory::new(CursorResourceFactory);
    let mut out = None;
    assert!(!PersistResourceFactory::create_instance(&*f, 0x1234, IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert!(out.is_none());
    // B0048: the expected type id is `0x686aa4b0`; the previous value `0x686af7b0` must be refused.
    assert!(!PersistResourceFactory::create_instance(&*f, 0x686a_f7b0, IID_IGZ_CURSOR_RESOURCE, &mut out, 0, None));
    assert!(PersistResourceFactory::create_instance(&*f, 0x686a_a4b0, IID_IGZ_CURSOR_RESOURCE, &mut out, 0, None));
    assert!(out.unwrap().role::<dyn CursorResourceInterface>().is_some());
    // SerialRead: wrong type false; right type -> LoadFromSerialRecord (0).
    let rec = FakePersistDBSerialRecord::new("rec");
    let r = CursorResource::with_cursor(None);
    assert!(!f.child.serial_read(
        &(r.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(rec.clone() as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    r.set_type(CURSOR_RESOURCE_TYPE);
    assert!(!f.child.serial_read(
        &(r.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(rec.clone() as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    assert!(!f.child.serial_write(
        &(r.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(rec.clone() as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    // The record is never read: LoadFromSerialRecord is a stub.
    assert_eq!(::av_networks::fakes::log_take(), "");
    let mut c = None;
    assert!(!f.child.load_from_serial_record(&mut c, None));
    assert!(c.is_none());
    // The factory's own IID.
    assert!(f.clone().by_id(IID_IGZ_CURSOR_RESOURCE_FACTORY).is_some());
    assert!(f.clone().by_id(IID_IGZ_CURSOR_RESOURCE_FACTORY).is_some());
}

#[test]
fn director_factories_make_the_classes() {
    let c: Rc<dyn framework::Object> = create_rz_cursor().into();
    assert!(c.clone().by_id(IID_IGZ_CURSOR).is_some());
    let f: Rc<dyn framework::Object> = create_rz_cursor_resource_factory().into();
    assert!(f.clone().by_id(persist::iface::IID_IGZ_PERSIST_RESOURCE_FACTORY).is_some());
    assert!(f.clone().by_id(IID_IGZ_CURSOR_RESOURCE_FACTORY).is_some());
}
