use super::*;

fn key(i: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: 0x1234, group_id: 0, instance_id: i }
}

#[test]
fn typed_get_resource_over_fn_resource_manager() {
    let list = crate::UnknownList::new();
    let l2 = list.clone();
    let rm: Rc<dyn persist::iface::PersistResourceManagerInterface> =
        FnResourceManager::get_resource_typed(move |k, _iid| {
            (k.instance_id == 1).then(|| l2.clone() as Rc<dyn Object>)
        });
    let got = rm_get::<dyn crate::UnknownListInterface>(&*rm, &key(1)).unwrap();
    assert_eq!(got.size(), 0);
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&list)));
    assert!(rm_get::<dyn crate::UnknownListInterface>(&*rm, &key(2)).is_none(), "no resource");
    // the resource does not answer the IID: GetResource fails (the interface lookup)
    assert!(rm_get::<dyn crate::Serializable>(&*rm, &key(1)).is_none());
    assert!(rm.get_resource_unknown(&key(1), crate::IID_IGZ_UNKNOWN_LIST).is_some());
    assert!(rm.get_resource_unknown(&key(1), crate::IID_IGZ_SERIALIZABLE).is_none());
    // through SL::spRM
    crate::services::ctx().set_rm(Some(rm.clone()));
    assert!(get_resource::<dyn crate::UnknownListInterface>(&key(1)).is_some());
    crate::services::ctx().set_rm(None);
}

#[test]
fn typed_get_resource_over_a_face_closure() {
    let list = crate::UnknownList::new();
    let l2 = list.clone();
    let rm: Rc<dyn persist::iface::PersistResourceManagerInterface> =
        FnResourceManager::get_resource(move |_, iid| l2.clone().by_id(iid));
    assert!(rm_get::<dyn crate::UnknownListInterface>(&*rm, &key(1)).is_some());
    // the trait's default: the closure's face, then IID 1 for the Object
    assert!(rm.get_resource_unknown(&key(1), crate::IID_IGZ_UNKNOWN_LIST).is_some());
    assert!(rm.get_resource_unknown(&key(1), 0xdead).is_none());
}

#[test]
fn typed_system_service() {
    let list = crate::UnknownList::new();
    let l2 = list.clone();
    set_system_service_lookup(Some(Rc::new(move |sid, iid| {
        // a lookup that registers the service's Object face
        (sid == 0x77 && iid == crate::IID_IGZ_UNKNOWN_LIST).then(|| framework::answer!(dyn Object, l2.clone()))
    })));
    assert!(system_service::<dyn crate::UnknownListInterface>(0x77).is_some());
    assert!(system_service::<dyn crate::UnknownListInterface>(0x78).is_none());
    set_system_service_lookup(None);
}

/// Behaviour: `GetSystemService` answers from the context's service first, then from the app's installed lookup; both the typed and untyped readers see the same order.
#[test]
fn system_service_asks_the_context_before_the_installed_lookup() {
    use crate::prelude::*;
    let c = Rc::new(crate::services::Ctx::new());
    let _g = enter(c.clone());
    let ctx_list = crate::UnknownList::new();
    let app_list = crate::UnknownList::new();
    let a2 = app_list.clone();
    set_system_service_lookup(Some(Rc::new(move |sid, iid| {
        ((sid == 0x77 || sid == 0x79) && iid == crate::IID_IGZ_UNKNOWN_LIST)
            .then(|| framework::answer!(dyn crate::UnknownListInterface, a2.clone()))
    })));
    ctx().add_service(0x77, ctx_list.clone());
    let got = system_service::<dyn crate::UnknownListInterface>(0x77).unwrap();
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&ctx_list)), "the context's service first");
    let got = get_system_service::<dyn crate::UnknownListInterface>(0x77, crate::IID_IGZ_UNKNOWN_LIST).unwrap();
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&ctx_list)));
    let got = system_service::<dyn crate::UnknownListInterface>(0x79).unwrap();
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&app_list)), "then the installed lookup");
    set_system_service_lookup(None);
}
