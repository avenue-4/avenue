use super::*;
use crate::iface::IID_IGZ_PERSIST_RESOURCE;
use crate::iface::PersistResourceInterface;
use framework::object::RoleLookup as _;

/// Setting data only grows the buffer. Its length follows the new data, and passing null or zero length frees it.
#[test]
fn set_data_follows_original() {
    let r = PersistBinaryResource::new();
    assert!(r.set_data(Some(b"abcdef")));
    assert_eq!(r.get_data_length(), 6);
    assert!(r.set_data(Some(b"xy")));
    assert_eq!(r.get_data_length(), 2);
    // The buffer keeps its 6 bytes (capacity only grows).
    assert_eq!(r.get_data().unwrap(), b"xycdef");
    assert!(r.set_data(Some(b"")));
    assert_eq!(r.get_data(), None);
    assert_eq!(r.get_data_length(), 0);
}

/// Creating an instance of any other type returns nothing. The instance supports the `0xca63d8e9` interface and can be cast to it.
#[test]
fn factory_type_and_faces() {
    let f = PersistBinaryResourceFactory;
    assert!(f.create_instance(0x1234, IID_IGZ_PERSIST_BINARY_RESOURCE).is_none());
    let b = f.create_instance(PERSIST_BINARY_RESOURCE_TYPE, IID_IGZ_PERSIST_BINARY_RESOURCE).unwrap();
    assert!(b.role::<dyn PersistBinaryResourceInterface>().is_some());
    let b = f.create_instance(PERSIST_BINARY_RESOURCE_TYPE, IID_IGZ_PERSIST_RESOURCE).unwrap();
    assert!(b.role::<dyn PersistResourceInterface>().is_some());
}

/// Queries for `0xca63d8e9`, `1` and `0x456b8f1d` succeed, in that order. Any other interface ID is rejected.
#[test]
fn query_faces() {
    use framework::object::RoleLookup;
    assert_eq!(PersistBinaryResource::interface_ids(), &[IID_IGZ_PERSIST_BINARY_RESOURCE, 1, IID_IGZ_PERSIST_RESOURCE]);
    let r = PersistBinaryResource::new();
    assert!(r.role::<dyn PersistBinaryResourceInterface>().is_some());
    assert!(r.role::<dyn Object>().is_some());
    assert!(r.role::<dyn PersistResourceInterface>().is_some());
    assert!(r.clone().by_id(0x1234_5678).is_none());
}
