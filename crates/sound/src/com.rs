//! Plumbing shared by the Sound module: the class registries and the
//! system-service registry.
//!
//! The engine is single-threaded (everything runs under the sound system's
//! critical sections), so objects are `Rc`-shared with interior mutability.
//!
//! Classes the module creates from a class id held in data (the sound INI, a
//! sound manager setting) live in the typed registry: one table per interface,
//! filled by [`register`] and read by [`create`], so the caller gets the
//! interface it asked for without a runtime interface query. The untyped
//! registry ([`register_class`] / [`get_class_object`]) remains for the
//! boundary with the framework's class tables and with the application.
//!
//! Re-entrancy rule for implementors: never hold a `RefCell` borrow across a
//! call into another object (or into a service). Objects freely call back
//! into their caller (a track kills itself from `HitMan`, a sound unregisters
//! itself from `SndSys` while `SndSys` walks its lists, …).

use framework::collections::HashMap;
use std::cell::RefCell;
use std::rc::Rc;

use crate::ids;

pub use framework::DynObj;
pub use framework::Object;
pub use framework::object::InterfaceId;
pub use framework::object::RoleLookup;

/// `concrete_face!(HitTrackPlayer = IID_IHITTRACKPLAYER);`: the class's
/// concrete face keyed by the IID of the interface it stands for, for an
/// interface that has a single implementation in the game and no trait of its
/// own. The face is the class itself.
#[macro_export]
macro_rules! concrete_face {
    ($($t:ty = $clsid:expr);+ $(;)?) => {
        $(impl framework::object::InterfaceId for $t {
            const IID: u32 = $clsid;
        }
framework::role_slot!($t);)+
    };
}

/// Data address of an `Rc<dyn Trait>` (vtable dropped), used as object identity
/// for the pointer comparisons the original does between interface pointers of
/// the same object (`if (v29 != AsSnd())`).
pub fn thin<T: ?Sized>(rc: &Rc<T>) -> usize {
    Rc::as_ptr(rc).cast::<u8>() as usize
}

// Typed class registry.

/// The constructor of a class registered for the interface `I`.
pub type Constructor<I> = fn() -> Rc<I>;

/// The typed class tables, one per interface (class id -> constructor).
#[derive(Default)]
pub struct ClassRegistry {
    snd: HashMap<u32, Constructor<dyn crate::interfaces::SndInterface>>,
    sound_creator: HashMap<u32, Constructor<dyn crate::interfaces::SoundCreator>>,
    data_source_creator: HashMap<u32, Constructor<dyn crate::interfaces::SndDataSourceCreator>>,
    resource_factory: HashMap<u32, Constructor<dyn crate::resources::ResourceFactory>>,
    expat_parser: HashMap<u32, Constructor<dyn crate::hitres::xml::ExpatParser>>,
}

/// An interface whose classes can be created by class id: names its table in
/// the [`ClassRegistry`].
pub trait Class: 'static {
    fn map(r: &ClassRegistry) -> &HashMap<u32, Constructor<Self>>;
    fn map_mut(r: &mut ClassRegistry) -> &mut HashMap<u32, Constructor<Self>>;
}

macro_rules! class_slot {
    ($($t:ty => $f:ident),+ $(,)?) => {
        $(impl Class for $t {
            fn map(r: &ClassRegistry) -> &HashMap<u32, Constructor<Self>> {
                &r.$f
            }
            fn map_mut(r: &mut ClassRegistry) -> &mut HashMap<u32, Constructor<Self>> {
                &mut r.$f
            }
        })+
    };
}

class_slot! {
    dyn crate::interfaces::SndInterface => snd,
    dyn crate::interfaces::SoundCreator => sound_creator,
    dyn crate::interfaces::SndDataSourceCreator => data_source_creator,
    dyn crate::resources::ResourceFactory => resource_factory,
    dyn crate::hitres::xml::ExpatParser => expat_parser,
}

/// Registers `constructor` as the class `clsid` of the interface `I`, replacing a previous registration.
pub fn register<I: Class + ?Sized>(clsid: u32, constructor: Constructor<I>) {
    TYPED_CLASSES.with(|c| I::map_mut(&mut c.borrow_mut()).insert(clsid, constructor));
}

/// Removes the class `clsid` of the interface `I` (tests).
pub fn unregister<I: Class + ?Sized>(clsid: u32) {
    TYPED_CLASSES.with(|c| I::map_mut(&mut c.borrow_mut()).remove(&clsid));
}

/// Creates a new instance of the class `clsid` as the interface `I`. Returns `None` when no class with that id is registered for the interface.
pub fn create<I: Class + ?Sized>(clsid: u32) -> Option<Rc<I>> {
    let constructor = TYPED_CLASSES.with(|c| I::map(&c.borrow()).get(&clsid).copied())?;
    Some(constructor())
}

// Untyped class registry (the boundary with the framework's class tables).

/// `Create()` of a class: returns the new object (refcount handled by `Rc`).
pub type ClassFactory = fn() -> Rc<dyn Object>;

thread_local! {
    static TYPED_CLASSES: RefCell<ClassRegistry> = RefCell::new(ClassRegistry::default());
    static CLASSES: RefCell<HashMap<u32, ClassFactory>> = RefCell::new(HashMap::default());
    static SERVICES: RefCell<ServiceRegistry> = RefCell::new(ServiceRegistry::default());
}

/// Registers `factory` as the constructor for the class `clsid`.
pub fn register_class(clsid: u32, factory: ClassFactory) {
    CLASSES.with(|c| c.borrow_mut().insert(clsid, factory));
}

/// Removes a class (tests).
pub fn unregister_class(clsid: u32) {
    CLASSES.with(|c| c.borrow_mut().remove(&clsid));
}

/// Creates a new instance of class `clsid` and queries it for the interface `iid`. Returns `None` when the class is unknown or does not implement the interface; the new object is then released.
/// This is the boundary form, taking the IID as data. Code inside the sound module constructs the class directly or uses [`create`].
pub fn get_class_object(clsid: u32, iid: u32) -> Option<DynObj> {
    let factory = CLASSES.with(|c| c.borrow().get(&clsid).copied())?;
    factory().by_id(iid)
}

/// Whether `clsid` is registered.
pub fn has_class(clsid: u32) -> bool {
    CLASSES.with(|c| c.borrow().contains_key(&clsid))
}

// System services registry.

/// The values the sound module registers as system services, one typed map
/// per kind (id -> value). The original keeps one SystemServiceInterface per id;
/// the port also keeps the file system's two directory strings under
/// `SERVICE_FILESYSTEM` (`DDir` / `ADir`).
#[derive(Default)]
pub struct ServiceRegistry {
    snd_sys: HashMap<u32, Rc<crate::gzsound::sys::SndSys>>,
    snd_mgr: HashMap<u32, Rc<crate::gzsound::mgr::SndMgrImpl>>,
    snd_sys_mac: HashMap<u32, Rc<crate::mac::sys_mac::SndSysMac>>,
    hitman: HashMap<u32, Rc<crate::hitman::hitman::HitMan>>,
    hit_debug: HashMap<u32, Rc<crate::hitman::debug::HitDebugInfo>>,
    radio: HashMap<u32, Rc<crate::radio::radio::Radio>>,
    ms2: HashMap<u32, Rc<dyn framework::message2::MessageServer2Interface>>,
    data_dir: HashMap<u32, String>,
    app_dir: HashMap<u32, crate::rzutil::AppDirectory>,
}

/// A type that can be registered as a system service: names its map in the
/// [`ServiceRegistry`].
pub trait Service: Clone + 'static {
    fn map(r: &ServiceRegistry) -> &HashMap<u32, Self>;
    fn map_mut(r: &mut ServiceRegistry) -> &mut HashMap<u32, Self>;
}

macro_rules! service_slot {
    ($($t:ty => $f:ident),+ $(,)?) => {
        $(impl Service for $t {
            fn map(r: &ServiceRegistry) -> &HashMap<u32, Self> {
                &r.$f
            }
            fn map_mut(r: &mut ServiceRegistry) -> &mut HashMap<u32, Self> {
                &mut r.$f
            }
        })+
    };
}

service_slot! {
    Rc<crate::gzsound::sys::SndSys> => snd_sys,
    Rc<crate::gzsound::mgr::SndMgrImpl> => snd_mgr,
    Rc<crate::mac::sys_mac::SndSysMac> => snd_sys_mac,
    Rc<crate::hitman::hitman::HitMan> => hitman,
    Rc<crate::hitman::debug::HitDebugInfo> => hit_debug,
    Rc<crate::radio::radio::Radio> => radio,
    Rc<dyn framework::message2::MessageServer2Interface> => ms2,
    String => data_dir,
    crate::rzutil::AppDirectory => app_dir,
}

/// Registers `value` as the system service `id`; there is one value per (id, kind).
/// Refuses an id that is already registered and returns `false`.
pub fn add_service<T: Service>(id: u32, value: T) -> bool {
    SERVICES.with(|s| {
        let mut r = s.borrow_mut();
        let m = T::map_mut(&mut r);
        if m.contains_key(&id) {
            return false;
        }
        m.insert(id, value);
        true
    })
}

/// GetSystemService(id, …) as `T`.
pub fn get_service<T: Service>(id: u32) -> Option<T> {
    // try_with: None while the thread's registry is being destroyed (a
    // service's destructor looking up another service).
    SERVICES.try_with(|s| s.try_borrow().ok().and_then(|r| T::map(&r).get(&id).cloned())).ok().flatten()
}

/// `RemoveSystemService`.
pub fn remove_service<T: Service>(id: u32) {
    let old = SERVICES.with(|s| T::map_mut(&mut s.borrow_mut()).remove(&id));
    drop(old);
}

/// Drops every registered class and service of this thread (tests).
pub fn reset_thread_registries() {
    CLASSES.with(|c| c.borrow_mut().clear());
    TYPED_CLASSES.with(|c| *c.borrow_mut() = ClassRegistry::default());
    let old = SERVICES.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(old);
}

/// `SS()`: the sound system service.
pub fn snd_sys() -> Option<Rc<crate::gzsound::sys::SndSys>> {
    get_service(ids::SERVICE_GZSNDSYS)
}

/// `SM()`: the sound manager service.
pub fn snd_mgr() -> Option<Rc<crate::gzsound::mgr::SndMgrImpl>> {
    get_service(ids::SERVICE_GZSNDMGR)
}
