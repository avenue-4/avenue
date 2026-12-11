use super::*;
use crate::iface::IID_IGZ_PERSIST_RESOURCE;
use framework::object::RoleLookup as _;

/// `CreateInstance` returns no instance for other interface IDs. It supports the persist-resource and string interfaces.
#[test]
fn factory_type_and_faces() {
    let f = StringResourceFactory;
    assert!(f.create_instance(0x1234, IID_IGZ_PERSIST_RESOURCE).is_none());
    let b = f.create_instance(STRING_RESOURCE_TYPE, IID_IGZ_PERSIST_RESOURCE).unwrap();
    assert!(b.role::<dyn PersistResourceInterface>().is_some());
    let b = f.create_instance(STRING_RESOURCE_TYPE, IID_IGZ_STRING).unwrap();
    let s = b.role::<dyn StringInterface>().expect("cIGZString face");
    assert_eq!(s.to_char(), "");
}

/// The StringInterface face of the resource is the resource itself (StringResource is a
/// EngineString): an edit through the face shows in `text()`; the slots edit the text.
#[test]
fn string_face_is_the_resource() {
    let r = StringResource::new();
    let s = framework::object::RoleLookup::role::<dyn StringInterface>(&r).expect("0x089b7dc8");
    s.from_char("abcdef");
    assert_eq!(r.text().as_str(), "abcdef");
    s.erase(1, 2);
    s.append_char("xyz", 2);
    assert_eq!((s.to_char().as_str(), s.strlen()), ("adefxy", 6));
    s.resize(2);
    assert_eq!(r.text().as_str(), "ad");
    let o = framework::string::SharedString::new("AD");
    assert!(s.is_equal(&*o, false) && !s.is_equal(&*o, true));
    s.copy(&*o);
    assert_eq!(r.text().as_str(), "AD");
    assert!(framework::object::RoleLookup::role::<dyn StringInterface>(&StringResource::new()).is_some());
    assert!(r.clone().by_id(0x1234).is_none());
}
