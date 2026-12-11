//! Record lookup over the registered DBPF segments, object factories by resource type (`RegisterObjectFactory`), and the resource cache behind `GetResource`.
//! The persist crate only reads DBPF segments, so the factory and cache layer the sound code relies on lives here. Resources created through a factory are cached by key, and the same object is returned on the next `GetResource` while it stays cached (a hit list keeps its `Choose()` history between plays this way).
//! Unlike idle-time eviction driven by installed cache strategies, cached resources are never evicted when unreferenced. They stay until [`purge`] is called.

use framework::collections::HashMap;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use persist::{PersistResourceManager, ResourceKey};

use crate::hitman::hit_list::HitList;
use crate::hitman::resource::{HitPropertySetResource, PersistResource};
use crate::hitman::track::HitTrackPlayer;
use crate::property_set::PropertySet;

/// A resource object of the sound module, by its class.
#[derive(Clone)]
pub enum Resource {
    /// A property set with its resource key: plain registers or a track definition.
    PropertySet(Rc<HitPropertySetResource>),
    /// A hit list.
    HitList(Rc<HitList>),
    /// A track player stored as a resource.
    TrackPlayer(Rc<HitTrackPlayer>),
}

impl Resource {
    /// The property set of a property-set resource; `None` for the other classes.
    pub fn property_set(&self) -> Option<Rc<PropertySet>> {
        match self {
            Resource::PropertySet(r) => Some(r.property_set()),
            Resource::HitList(_) | Resource::TrackPlayer(_) => None,
        }
    }

    /// The hit list of a hit-list resource; `None` for the other classes.
    pub fn hit_list(&self) -> Option<Rc<HitList>> {
        match self {
            Resource::HitList(l) => Some(l.clone()),
            Resource::PropertySet(_) | Resource::TrackPlayer(_) => None,
        }
    }

    /// The persist-resource side of the object: its key, Read and Write.
    pub fn persist(&self) -> Rc<dyn PersistResource> {
        match self {
            Resource::PropertySet(r) => r.clone() as Rc<dyn PersistResource>,
            Resource::HitList(l) => l.clone() as Rc<dyn PersistResource>,
            Resource::TrackPlayer(t) => t.clone() as Rc<dyn PersistResource>,
        }
    }

    /// The address of the object, as its identity.
    pub fn addr(&self) -> usize {
        match self {
            Resource::PropertySet(r) => crate::com::thin(r),
            Resource::HitList(l) => crate::com::thin(l),
            Resource::TrackPlayer(t) => crate::com::thin(t),
        }
    }
}

/// A resource factory registered for a resource type
/// (PersistResourceFactory: `CreateInstance` + Read).
pub trait ResourceFactory {
    /// CreateInstance(key): a new, empty resource object for `key`.
    fn create_instance(&self, key: &ResourceKey) -> Option<Resource>;
    /// Read(resource, record): fills `obj` from the record bytes.
    fn read(&self, obj: &Resource, key: &ResourceKey, record_bytes: &[u8]) -> bool;
}
framework::interface_id!(dyn ResourceFactory = crate::hitman::IID_IGZPERSISTRESOURCEFACTORY);

#[derive(Default)]
struct State {
    manager: Option<Rc<RefCell<PersistResourceManager>>>,
    factories: HashMap<u32, Rc<dyn ResourceFactory>>,
    cache: HashMap<ResourceKey, Resource>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Makes `manager` the resource manager service of this thread.
pub fn install(manager: Rc<RefCell<PersistResourceManager>>) {
    STATE.with(|s| s.borrow_mut().manager = Some(manager));
}

/// The installed resource manager.
pub fn manager() -> Option<Rc<RefCell<PersistResourceManager>>> {
    STATE.with(|s| s.borrow().manager.clone())
}

/// Opens a DBPF file and registers it as a segment (creating the manager if
/// none is installed).
pub fn add_dat_file(path: &Path) -> std::io::Result<()> {
    let mgr = if let Some(m) = manager() {
        m
    } else {
        let m = Rc::new(RefCell::new(PersistResourceManager::new()));
        install(m.clone());
        m
    };
    mgr.borrow_mut().load_archive_from_path(path)
}

/// Whether a record with `key` exists in the registered segments.
pub fn exists(key: &ResourceKey) -> bool {
    manager().is_some_and(|m| m.borrow().find_resource(key))
}

/// Reads (and decompresses) the record `key`.
pub fn read_record(key: &ResourceKey) -> Option<Vec<u8>> {
    let m = manager()?;

    m.borrow().get_resource(key).ok()
}

/// RegisterObjectFactory(type, factory).
pub fn register_object_factory(type_id: u32, factory: Rc<dyn ResourceFactory>) {
    STATE.with(|s| s.borrow_mut().factories.insert(type_id, factory));
}

/// The factory registered for `type_id`.
pub fn find_object_factory(type_id: u32) -> Option<Rc<dyn ResourceFactory>> {
    STATE.with(|s| s.borrow().factories.get(&type_id).cloned())
}

/// GetResource(key): the cached object, or a new one made by the factory of
/// `key.type_id`, read from the record and cached.
pub fn get_resource(key: &ResourceKey) -> Option<Resource> {
    let cached = STATE.with(|s| s.borrow().cache.get(key).cloned());
    if cached.is_some() {
        return cached;
    }
    let obj = load(key)?;
    STATE.with(|s| s.borrow_mut().cache.insert(*key, obj.clone()));
    Some(obj)
}

/// [`get_resource`] as a property set: `None` when the resource is of another class (it stays cached all the same).
pub fn get_property_set(key: &ResourceKey) -> Option<Rc<PropertySet>> {
    get_resource(key)?.property_set()
}

/// `GetPrivateResource`: a new, uncached object read from the record.
pub fn get_private_resource(key: &ResourceKey) -> Option<Resource> {
    load(key)
}

/// GetNewResource(key): a new, empty object from the factory of
/// `key.type_id` (nothing is read and nothing is cached).
pub fn get_new_resource(key: &ResourceKey) -> Option<Resource> {
    find_object_factory(key.type_id)?.create_instance(key)
}

/// `register_resource(resource)` puts the object in the cache under its key, so the next `GetResource(key)` returns it. A key that is already registered is left alone and the call still reports success.
pub fn register_resource(key: &ResourceKey, obj: Resource) -> bool {
    STATE.with(|s| {
        s.borrow_mut().cache.entry(*key).or_insert(obj);
    });
    true
}

/// UnregisterResource(key).
pub fn unregister_resource(key: &ResourceKey) -> bool {
    let old = STATE.with(|s| s.borrow_mut().cache.remove(key));
    old.is_some()
}

/// HasRegisteredResource(key).
pub fn has_registered_resource(key: &ResourceKey) -> bool {
    STATE.with(|s| s.borrow().cache.contains_key(key))
}

/// Drops every cached resource.
pub fn purge() {
    let old = STATE.with(|s| std::mem::take(&mut s.borrow_mut().cache));
    drop(old);
}

/// Forgets manager, factories and cache (tests).
pub fn reset() {
    let old = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(old);
}

fn load(key: &ResourceKey) -> Option<Resource> {
    let factory = find_object_factory(key.type_id)?;
    let data = read_record(key)?;
    let obj = factory.create_instance(key)?;
    if factory.read(&obj, key, &data) { Some(obj) } else { None }
}

/// `{type, group, instance}`.
pub fn key(type_id: u32, group_id: u32, instance_id: u32) -> ResourceKey {
    ResourceKey { type_id, group_id, instance_id }
}
