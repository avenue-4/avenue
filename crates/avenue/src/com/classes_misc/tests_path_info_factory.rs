//! Factory for path-info objects, built on the persist-resource factory base. It provides the factory interface that object registration requires, and `CreateInstance` returns whichever interface the caller requests.
//! `CreateInstance` from a record creates a new path-info object and runs `SerialRead` on it. This is the path-info object that a network occupant's path-info lookup receives from the resource manager.
use super::*;
use av_automata::path_info::{CLSID_PATH_INFO, PathInfo, PathInfoFactory};
use av_iface::{IID_PATH_INFO, PathInfoInterface, PathInfoPathType};
use persist::iface::{IID_IGZ_PERSIST_RESOURCE, IID_IGZ_PERSIST_RESOURCE_FACTORY, PersistResourceKey};
use std::any::Any;

const KEY: PersistResourceKey = PersistResourceKey { type_id: 0x2966_78f7, group_id: 0x6966_8828, instance_id: 0x4b00 };
/// One car path (type 1) from edge 0 to edge 2 and one pedestrian path (type 2), version 1.2.
const TEXT: &str = "SC4PATHS\n1.2\n2\n0\n0\n1\n0\n0\n2\n0\n2\n0,0,0\n0,0,16\n2\n1\n0\n2\n0\n2\n1,0,0\n1,0,16\n";

fn record(text: &str) -> Rc<dyn PersistDBRecord> {
    crate::db_segment::ReadRecord::detached(KEY, text.as_bytes().to_vec(), false)
}

#[test]
fn factory_face_and_create_instance() {
    let f = PersistFactory::new(PathInfoFactory);
    // FACE: the base answers its own IID, so the resource manager can register it.
    assert!(f.clone().by_id(IID_IGZ_PERSIST_RESOURCE_FACTORY).is_some());
    let mut out = None;
    assert!(PersistResourceFactory::create_instance(&*f, CLSID_PATH_INFO, IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    let res = out.take().and_then(|b| b.role::<dyn PersistResourceInterface>()).expect("cIGZPersistResource face");
    assert_eq!(res.get_key(), PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 });
    assert!(PersistResourceFactory::create_instance(&*f, CLSID_PATH_INFO, IID_PATH_INFO, &mut out, 0, None));
    assert!(out.take().and_then(|b| b.role::<dyn PathInfoInterface>()).is_some());
    // Another type or another IID: false and `out` untouched.
    assert!(!PersistResourceFactory::create_instance(&*f, 0x1234_5678, IID_PATH_INFO, &mut out, 0, None));
    assert!(!PersistResourceFactory::create_instance(&*f, CLSID_PATH_INFO, 0x1234_5678, &mut out, 0, None));
    assert!(out.is_none());
}

#[test]
fn create_instance_from_record_reads_the_paths() {
    let f = PersistFactory::new(PathInfoFactory);
    let mut out = None;
    assert!(f.create_instance_from_record(&record(TEXT), IID_PATH_INFO, &mut out, 0, None));
    let pi = out.take().and_then(|b| b.role::<dyn PathInfoInterface>()).expect("cISC4PathInfo");
    // SetKey(record key) before SerialRead: the resource face carries the record's key.
    let res: Rc<dyn PersistResourceInterface> =
        framework::object::RoleLookup::role::<dyn PersistResourceInterface>(&pi).expect("+0x8");
    assert_eq!(res.get_key(), KEY);
    let car = pi.get_path(PathInfoPathType(1), 0, 2, 0, None).expect("the car path 0 -> 2");
    assert_eq!(car.points.len(), 2);
    assert_eq!(car.length, 16.0);
    assert!(pi.get_path(PathInfoPathType(2), 0, 2, 1, None).is_some());
    assert!(pi.get_path(PathInfoPathType(1), 1, 3, 0, None).is_none());
    // The concrete object is a PathInfo.
    let any: &dyn Any = &*res;
    assert!(any.downcast_ref::<PathInfo>().is_some());
}

#[test]
fn create_instance_from_a_bad_record_fails() {
    let f = PersistFactory::new(PathInfoFactory);
    let mut out = None;
    assert!(!f.create_instance_from_record(&record("SC4PATHX\n1.2\n0\n0\n0\n"), IID_PATH_INFO, &mut out, 0, None));
    assert!(out.is_none());
    // SerialRead of a resource that is no PathInfo: false.
    let other = av_scene3d::res_com::ResModelRes::create(0x5ad0_e817, IID_IGZ_PERSIST_RESOURCE).expect("model");
    let rec = record(TEXT);
    let serial = rec.role::<dyn PersistDBSerialRecord>().expect("serial");
    assert!(!ResourceFactoryChild::serial_read(
        &PathInfoFactory,
        &(other.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(serial.clone() as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
}
