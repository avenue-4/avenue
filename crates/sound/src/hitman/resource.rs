//! The resource factory and its resource wrappers:
//! The property-set resource and track resource types: a property set keyed by u32 that is also a persist resource, plus the persist-resource side of the generic resource wrapper.
//! The serializers (binary, XML, legacy "TKDT" text) live in the `hitres` module and are reached through [`crate::property_set::codec`].
//! Without them installed, Read and Write fail. This is a known gap until both modules are compiled together.
//! The property-set interface handle is the resource object itself. Here holders keep the `Rc<PropertySet>` that the wrapper owns. A thread-local registry maps that set back to its wrapper, so that the persist-resource side of a track definition (its resource key) can still be found from the set. This matters when a track definition is set and when tracks are killed during enumeration.

use framework::collections::HashMap;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use persist::ResourceKey;

use crate::com::{self, DynObj, Object};
use crate::ids;
use crate::property_set::{self, PropertySet};
use crate::resources::{self, Resource, ResourceFactory};

use super::any;
use super::hit_list::HitList;
use super::regs;
use super::track::HitTrackPlayer;

/// PersistResourceInterface (the sub-object at f30 / +48 / f208 of the wrappers).
pub trait PersistResource {
    /// `GetKey`.
    fn get_key(&self) -> ResourceKey;
    /// `SetKey`.
    fn set_key(&self, key: ResourceKey) -> bool;
    fn get_type(&self) -> u32 {
        self.get_key().type_id
    }
    fn get_group(&self) -> u32 {
        self.get_key().group_id
    }
    fn get_instance(&self) -> u32 {
        self.get_key().instance_id
    }
    fn set_type(&self, v: u32) -> bool {
        let mut k = self.get_key();
        k.type_id = v;
        self.set_key(k)
    }
    fn set_group(&self, v: u32) -> bool {
        let mut k = self.get_key();
        k.group_id = v;
        self.set_key(k)
    }
    fn set_instance(&self, v: u32) -> bool {
        let mut k = self.get_key();
        k.instance_id = v;
        self.set_key(k)
    }
    /// `GetRefCount`: the `Rc` is the count (docs/ARCHITECTURE.md "COM in the
    /// port"); no caller in the port reads it, so it answers 1 like
    /// `Object::ref_count`.
    fn get_ref_count(&self) -> u32 {
        1
    }
    /// Read(IStream&, …) with the whole record.
    fn read(&self, record_bytes: &[u8]) -> bool;
    /// Write(OStream&, …): the record bytes, `None` when it fails.
    fn write(&self) -> Option<Vec<u8>>;
    /// `DebugInstanceTag` / `DebugClassTag` / `DebugTypeTag`: all return 0.
    fn debug_instance_tag(&self) -> Option<String> {
        None
    }
    fn debug_class_tag(&self) -> Option<String> {
        None
    }
    fn debug_type_tag(&self) -> Option<String> {
        None
    }
}
framework::interface_id!(dyn PersistResource = super::IID_IGZPERSISTRESOURCE);

/// The PersistResourceInterface face of a resource class (what it answers for
/// the interface ids 999540199 / 1164676893).
pub fn persist_resource_face<T: PersistResource + Object>(rc: Rc<T>) -> DynObj {
    let face: Rc<dyn PersistResource> = rc.clone();
    framework::concrete_slot::publish_role(&face);
    rc as DynObj
}

thread_local! {
    /// PropertySet address → the wrapper that owns it.
    static OWNERS: RefCell<HashMap<usize, Weak<HitPropertySetResource>>> = RefCell::new(HashMap::default());
}

fn set_addr(set: &Rc<PropertySet>) -> usize {
    Rc::as_ptr(set) as usize
}

/// The resource wrapper owning `set`, if any.
pub fn owner_of(set: &Rc<PropertySet>) -> Option<Rc<HitPropertySetResource>> {
    OWNERS.with(|o| o.borrow().get(&set_addr(set)).and_then(std::rc::Weak::upgrade)).filter(|r| Rc::ptr_eq(&r.set, set))
}

/// The persist-resource side of a property set: the wrapper that owns it. `None` for a plain set that belongs to no resource.
pub fn persist_resource_of_set(set: &Rc<PropertySet>) -> Option<Rc<dyn PersistResource>> {
    owner_of(set).map(|r| r as Rc<dyn PersistResource>)
}

/// cHitPropertySetResource (track = false) / cHitPropertySetTrackResource
/// (track = true).
pub struct HitPropertySetResource {
    set: Rc<PropertySet>,
    /// f38 / f3c / f40: type, group, instance.
    key: Cell<ResourceKey>,
    track: bool,
}

impl HitPropertySetResource {
    /// `new cHitPropertySetResource` with its key (`cHitMan::Init` and the
    /// factory).
    pub fn new_plain(key: ResourceKey) -> Rc<Self> {
        Self::build(key, false, Rc::new(PropertySet::new()))
    }

    /// cHitPropertySetTrackResource(const PersistResourceKey&): `SetKey`.
    pub fn new_track(key: ResourceKey) -> Rc<Self> {
        Self::build(key, true, Rc::new(PropertySet::new()))
    }

    fn build(key: ResourceKey, track: bool, set: Rc<PropertySet>) -> Rc<Self> {
        let r = Rc::new(HitPropertySetResource { set, key: Cell::new(key), track });
        OWNERS.with(|o| o.borrow_mut().insert(set_addr(&r.set), Rc::downgrade(&r)));
        r
    }

    /// The PropertySetT<u32> part.
    pub fn property_set(&self) -> Rc<PropertySet> {
        self.set.clone()
    }

    pub fn is_track_resource(&self) -> bool {
        self.track
    }

    /// `CreatePrivateCopy`: a new wrapper of the same class and key
    /// holding a copy of the values.
    pub fn create_private_copy(&self) -> Rc<Self> {
        Self::build(self.key.get(), self.track, Rc::new((*self.set).clone()))
    }
}

impl Drop for HitPropertySetResource {
    fn drop(&mut self) {
        let addr = Rc::as_ptr(&self.set) as usize;
        let _ = OWNERS.try_with(|o| {
            let mut o = o.borrow_mut();
            if o.get(&addr).is_some_and(|w| w.strong_count() == 0) {
                o.remove(&addr);
            }
        });
    }
}

impl PersistResource for HitPropertySetResource {
    fn get_key(&self) -> ResourceKey {
        self.key.get()
    }
    fn set_key(&self, key: ResourceKey) -> bool {
        self.key.set(key);
        true
    }
    /// `cHitPropertySetTrackResource::Read` / `cHitPropertySetResource::Read`
    /// (the `hitres` serializers).
    fn read(&self, record_bytes: &[u8]) -> bool {
        let Some(c) = property_set::codec() else { return false };
        let key = self.key.get();
        if self.track {
            (c.read_track)(&self.set, &key, record_bytes)
        } else {
            (c.read_plain)(&self.set, &key, record_bytes)
        }
    }
    fn write(&self) -> Option<Vec<u8>> {
        let c = property_set::codec()?;
        let key = self.key.get();
        if self.track { (c.write_track)(&self.set, &key) } else { (c.write_plain)(&self.set, &key) }
    }
}

/// cHitResourceFactory (CLSID 1536446520 = 0x5b945038).
pub struct HitResourceFactory {}

impl HitResourceFactory {
    /// `CreatecHitResourceFactory`.
    pub fn new() -> Rc<Self> {
        Rc::new(HitResourceFactory {})
    }

    /// `CreateInstance(type)` dispatches on the requested type. Objects are created with group/instance 0, and the resource manager calls `SetKey` afterwards. Here the key is set at creation instead.
    pub fn create_resource(&self, key: &ResourceKey) -> Option<Resource> {
        match key.type_id {
            // -335617211, -335617207: cHitPropertySetResource.
            0xEBFE_E345 | 0xEBFE_E349 => Some(Resource::PropertySet(HitPropertySetResource::new_plain(*key))),
            // 2065354701: cHitResource<cHitList>.
            ids::TYPE_HITLIST => Some(Resource::HitList(HitList::new_resource(*key))),
            // 193823258, 194951294: cHitPropertySetTrackResource with
            // -11757634 = AnyUint32(0xAB903A1B) (the track defaults) and
            // -14885014 = AnyString("Track").
            ids::TYPE_TRACKDEF | ids::TYPE_TRACKDEF_2 => {
                let r = HitPropertySetResource::new_track(*key);
                any::set_u32(&r.set, regs::PARENT.cast_unsigned(), ids::INSTANCE_HIT_TRACK_DEFAULTS);
                any::set_string(&r.set, regs::KIND.cast_unsigned(), "Track");
                Some(Resource::PropertySet(r))
            }
            // -1546807601: cHitResource<cHitTrackPlayer>.
            ids::TYPE_HITTRACKPLAYER => Some(Resource::TrackPlayer(HitTrackPlayer::new_resource(*key))),
            _ => None,
        }
    }

    /// `cHitResourceFactory::Write(resource`, record): the resource's Write.
    pub fn write_resource(&self, obj: &Resource) -> Option<Vec<u8>> {
        obj.persist().write()
    }

    /// The factory's own Read(PersistResourceInterface&, record) returns 0.
    pub fn read_unused(&self) -> bool {
        false
    }
}

impl Object for HitResourceFactory {
    framework::interfaces! { HitResourceFactory {
        dyn ResourceFactory,
        dyn Object,
    } }
}

impl ResourceFactory for HitResourceFactory {
    fn create_instance(&self, key: &ResourceKey) -> Option<Resource> {
        self.create_resource(key)
    }

    /// CreateInstance(record): SetKey(record key) on the resource, then its
    /// Read(stream).
    fn read(&self, obj: &Resource, key: &ResourceKey, record_bytes: &[u8]) -> bool {
        let r = obj.persist();
        r.set_key(*key);
        r.read(record_bytes)
    }
}

/// RegisterObjectFactory(1536446520, type, NULL): the resource manager
/// creates the factory from its class id.
pub fn register_hit_resource_factory(clsid: u32, type_id: u32) -> bool {
    let Some(f) = com::create::<dyn ResourceFactory>(clsid) else {
        return false;
    };
    resources::register_object_factory(type_id, f);
    true
}
