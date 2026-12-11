//! `GetSystemService` and `GetClassObject` over the context.

use std::rc::Rc;

use framework::Object;

use crate::tests::Ctx;

pub trait Ping: Object {
    fn ping(&self) -> u32;
}
pub trait Pong: Object {}
const IID_IPING: u32 = 0x5049_4e47;
const IID_IPONG: u32 = 0x504f_4e47;
framework::interface_id!(dyn Ping = IID_IPING; dyn Pong = IID_IPONG);

/// A service whose interface answers Object and `IPing` (not `IPong`).
struct Svc {
    n: u32,
}
impl Svc {
    fn new(n: u32) -> Rc<Svc> {
        Rc::new(Svc { n })
    }
}
impl Object for Svc {
    framework::interfaces! { Svc { dyn Object, dyn Ping } }
}
impl Ping for Svc {
    fn ping(&self) -> u32 {
        self.n
    }
}

/// A fake answering only through a registered face (no interface lookup).
struct FaceOnly(u32);
impl Object for FaceOnly {}
framework::role_slot!(FaceOnly);
/// A type no face is stored as.
struct Unstored;
framework::role_slot!(Unstored);
impl Ping for FaceOnly {
    fn ping(&self) -> u32 {
        self.0
    }
}

/// `GetClassObject`'s boxed object over an `Rc` (the director boxes what the factory makes).
struct SvcBox(Rc<Svc>);
impl Object for SvcBox {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        Rc::clone(&self.0).by_id(iid)
    }
    fn sync_role(self: std::rc::Rc<Self>, handle: *const (), want: std::any::TypeId) -> bool {
        std::rc::Rc::clone(&self.0).sync_role(handle, want)
    }
}
fn create_svc() -> Box<dyn Object> {
    Box::new(SvcBox(Svc::new(7)))
}

/// Looks up the service registered under the given ID and asks it for the requested interface. An unknown ID, or an interface the service does not answer, yields null.
#[test]
fn service_finds_the_id_then_asks_its_query_interface() {
    let c = Rc::new(Ctx::new());
    assert!(c.service::<dyn Ping>(0x10).is_none(), "nothing registered");
    assert!(c.add_service(0x10, Svc::new(3)));
    assert_eq!(c.service::<dyn Ping>(0x10).map(|p| p.ping()), Some(3));
    assert!(c.service::<dyn Pong>(0x10).is_none(), "the service does not answer IPong");
    assert!(c.service::<dyn Ping>(0x11).is_none(), "another ID");
    assert!(c.service_any::<dyn Ping>(0x10, IID_IPING).is_some());
    assert!(c.remove_service(0x10));
    assert!(c.service::<dyn Ping>(0x10).is_none(), "RemoveSystemService");
    assert!(!c.remove_service(0x10), "nothing left under the ID");
}

/// Registering an ID that is already taken is refused, and the existing service keeps answering for it. Once the service is removed, the ID is free to register again.
#[test]
fn add_service_refuses_a_taken_id() {
    let c = Rc::new(Ctx::new());
    assert!(c.add_service(0x10, Svc::new(1)));
    assert!(!c.add_service(0x10, Svc::new(2)), "the ID is taken");
    assert_eq!(c.service::<dyn Ping>(0x10).map(|p| p.ping()), Some(1), "the first one stays");
    c.remove_service(0x10);
    assert!(c.add_service(0x10, Svc::new(2)));
    assert_eq!(c.service::<dyn Ping>(0x10).map(|p| p.ping()), Some(2));
}

/// Behaviour (port plumbing): one (ID, IID) pair holds one face per Rust type; each caller gets
/// the one of its type, a second face of the same type replaces the first, the untyped lookup
/// sees the typed face, and a face held as the object's Object is asked with the interface lookup.
#[test]
fn faces_of_one_pair_are_kept_per_type() {
    let c = Rc::new(Ctx::new());
    c.add_service_face::<dyn Ping>(0x10, Rc::new(FaceOnly(1)));
    c.add_service_face_any::<FaceOnly>(0x10, IID_IPING, Rc::new(FaceOnly(2)));
    assert_eq!(c.service::<dyn Ping>(0x10).map(|p| p.ping()), Some(1));
    assert_eq!(c.service_any::<FaceOnly>(0x10, IID_IPING).map(|p| p.0), Some(2));
    assert_eq!(c.service_any::<dyn Ping>(0x10, IID_IPING).map(|p| p.ping()), Some(1));
    c.add_service_face::<dyn Ping>(0x10, Rc::new(FaceOnly(3)));
    assert_eq!(c.service::<dyn Ping>(0x10).map(|p| p.ping()), Some(3), "same type: replaced");
    assert_eq!(c.service_any::<FaceOnly>(0x10, IID_IPING).map(|p| p.0), Some(2), "the other type stays");
    assert!(c.service_any::<Unstored>(0x10, IID_IPING).is_none(), "no face of that type");

    let unk: Rc<dyn Object> = Svc::new(5);
    c.add_service_face_any::<dyn Object>(0x30, IID_IPING, unk);
    assert_eq!(c.service::<dyn Ping>(0x30).map(|p| p.ping()), Some(5), "InterfaceLookup of the object");
    c.clear_services();
    assert!(c.service::<dyn Ping>(0x10).is_none() && c.service::<dyn Ping>(0x30).is_none());
}

/// After the service is removed, looking up its ID returns null, both for the service itself and for every interface registered under that ID.
#[test]
fn the_framework_removal_reaches_the_linked_context() {
    std::thread::spawn(|| {
        use framework::system_service::SystemService;
        let c = Rc::new(Ctx::new());
        let _e = super::tests::enter_ctx(c.clone());
        let fw = crate::Framework::new();
        super::tests::link_framework(&fw);
        let svc: av_base::ServiceRef = Rc::new(std::cell::RefCell::new(SystemService::new(0x10, 5)));
        assert!(fw.add_system_service(svc.clone()));
        c.add_service_face::<dyn Ping>(0x10, Rc::new(FaceOnly(4)));
        c.add_service_face::<dyn Ping>(0x20, Rc::new(FaceOnly(6)));
        assert_eq!(c.service::<dyn Ping>(0x10).map(|p| p.ping()), Some(4));
        assert!(fw.remove_system_service(&svc));
        assert!(c.service::<dyn Ping>(0x10).is_none(), "the removed ID");
        assert_eq!(c.service::<dyn Ping>(0x20).map(|p| p.ping()), Some(6), "another ID stays");
    })
    .join()
    .unwrap();
}

/// Behaviour (port plumbing): a face registered for (ID, IID) answers before the service's
/// The interface lookup, and goes with `RemoveSystemService` of its ID.
#[test]
fn a_registered_face_answers_before_the_query_interface() {
    let c = Rc::new(Ctx::new());
    c.add_service(0x10, Svc::new(3));
    c.add_service_face::<dyn Ping>(0x10, Rc::new(FaceOnly(9)));
    assert_eq!(c.service::<dyn Ping>(0x10).map(|p| p.ping()), Some(9));
    assert_eq!(c.service_any::<dyn Ping>(0x10, IID_IPING).map(|p| p.ping()), Some(9));
    c.add_service_face::<dyn Ping>(0x20, Rc::new(FaceOnly(4)));
    assert_eq!(c.service::<dyn Ping>(0x20).map(|p| p.ping()), Some(4), "a face alone is enough");
    c.remove_service(0x20);
    assert!(c.service::<dyn Ping>(0x20).is_none());
}

/// Asking the COM root for a class object creates the class registered under the CLSID and asks it for the requested IID. Returns null when there is no framework, when the CLSID is unknown, or when the created object does not answer the IID; in that last case the created object is released.
#[test]
fn create_is_get_class_object_on_the_framework_com() {
    std::thread::spawn(|| {
        let c = Rc::new(Ctx::new());
        assert!(c.create::<dyn Ping>(0x77).is_none(), "no framework: GZCOM is null");
        let fw = crate::Framework::new();
        fw.com().register_class(0x77, create_svc);
        assert_eq!(c.create::<dyn Ping>(0x77).map(|p| p.ping()), Some(7));
        assert!(c.create::<dyn Pong>(0x77).is_none(), "the object does not answer IPong");
        assert!(c.create::<dyn Ping>(0x78).is_none(), "unknown CLSID");
        drop(fw);
    })
    .join()
    .unwrap();
}

/// A face that logs its IID when its last reference goes.
struct DropLog(u32, Rc<std::cell::RefCell<Vec<u32>>>);
impl Drop for DropLog {
    fn drop(&mut self) {
        self.1.borrow_mut().push(self.0);
    }
}

/// Behaviour (port plumbing, B0312): `RemoveSystemService` and the teardown drop the faces of a
/// service in (service ID, IID) order, the same in every process. A face's destructor may post
/// messages or look services up, so with a `HashMap` (std's per-process `RandomState`) the order
/// reached behaviour; the original's ID map is a sorted map by ID.
#[test]
fn faces_drop_in_key_order_on_remove_and_clear() {
    let c = Rc::new(Ctx::new());
    let log = Rc::new(std::cell::RefCell::new(Vec::new()));
    for iid in [0x90u32, 0x10, 0x50, 0x30, 0x70, 0x20, 0x80, 0x40, 0x60] {
        c.add_service_face_any::<DropLog>(0x77, iid, Rc::new(DropLog(iid, log.clone())));
        c.add_service_face_any::<DropLog>(0x66, iid + 1, Rc::new(DropLog(iid + 1, log.clone())));
    }
    assert!(c.remove_service(0x77));
    assert_eq!(*log.borrow(), [0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90]);
    log.borrow_mut().clear();
    c.clear_services();
    assert_eq!(*log.borrow(), [0x11, 0x21, 0x31, 0x41, 0x51, 0x61, 0x71, 0x81, 0x91]);
}
