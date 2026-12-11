//! Per-instance property sets that the game writes and Hit tracks read.
//! Each instance is a persist resource holding a Hit property set. Adding an instance asks the resource manager for a new one and registers it. The property accessors look the set up and then read or write it.
//! Only the global property calls post an event to the sound system: a Set event and a Remove event, with the cache as the argument and the property id as Data1.

use crate::hitres::any::AnyValue;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use persist::ResourceKey;

use crate::com::{self, Object};
use crate::ids;
use crate::property_set::PropertySet;
use crate::resources;
use crate::thread_state::THREAD_STATE;

/// Group of the property cache instances (low/high halves of the 64-bit
/// constant -6038953000398036155 the code stores as type+group).
pub const PROPERTY_CACHE_GROUP: u32 = 0xAC31_543D;
/// Event posted by `SetGlobalProperty` (Data1 = property id).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const EVENT_GLOBAL_PROPERTY_SET: u32 = -1440535304i32 as u32;
/// Event posted by `RemoveGlobalProperty` (Data1 = property id).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const EVENT_GLOBAL_PROPERTY_REMOVED: u32 = -903664385i32 as u32;

/// IID of PersistResourceInterface asked by `AddInstance`.
pub const IID_IGZPERSISTRESOURCE: u32 = 1164676893;

thread_local! {
    /// PostPropertyCacheMessage's function statics `spSS` / `bTriedAndFailed`.
    static SPSS: std::cell::RefCell<Option<Rc<crate::gzsound::sys::SndSys>>> = const { std::cell::RefCell::new(None) };
}

/// Forgets `PostPropertyCacheMessage`'s statics (tests, a new engine).
pub fn reset_message_statics() {
    SPSS.with(|c| *c.borrow_mut() = None);
    THREAD_STATE.with(|tls| tls.tried_and_failed.set(false));
}

pub struct SndPropertyCache {
    /// f18: instance id → its resource (keeps it alive).
    instances: RefCell<BTreeMap<u32, resources::Resource>>,
}

fn key(instance: u32) -> ResourceKey {
    resources::key(ids::TYPE_HITPROPERTYSET, PROPERTY_CACHE_GROUP, instance)
}

impl SndPropertyCache {
    /// Creates a new property cache, returned behind an `Rc`.
    pub fn new() -> Rc<Self> {
        Rc::new(SndPropertyCache { instances: RefCell::new(BTreeMap::new()) })
    }

    /// AddInstance(id): GetNewResource(key) + `RegisterResource`, then
    /// remembered in the instance map.
    pub fn add_instance(&self, id: u32) -> bool {
        let k = key(id);
        let Some(obj) = resources::get_new_resource(&k) else {
            return false;
        };
        if !resources::register_resource(&k, obj.clone()) {
            return false;
        }
        self.instances.borrow_mut().insert(id, obj);
        true
    }

    /// RemoveInstance(id): forgets it, returns UnregisterResource(key).
    pub fn remove_instance(&self, id: u32) -> bool {
        let old = self.instances.borrow_mut().remove(&id);
        drop(old);
        resources::unregister_resource(&key(id))
    }

    /// HasInstance(id) → HasRegisteredResource(key).
    pub fn has_instance(&self, id: u32) -> bool {
        resources::has_registered_resource(&key(id))
    }

    fn set_of(&self, instance: u32) -> Option<Rc<PropertySet>> {
        resources::get_property_set(&key(instance))
    }

    /// SetInstanceProperty(instance, prop, any): raw bytes of the Any.
    pub fn set_instance_property_raw(&self, instance: u32, prop: u32, bytes: &[u8]) -> bool {
        match self.set_of(instance) {
            Some(s) => s.set_raw(prop, bytes),
            None => false,
        }
    }

    /// GetInstanceProperty(instance, prop, any).
    pub fn get_instance_property_raw(&self, instance: u32, prop: u32) -> Option<Vec<u8>> {
        self.set_of(instance)?.value_raw(prop)
    }

    /// `GetInstanceProperty` read as `AnyUint32`.
    pub fn get_instance_property_u32(&self, instance: u32, prop: u32) -> Option<u32> {
        self.set_of(instance)?.value_u32(prop)
    }

    /// HasInstanceProperty(instance, prop).
    pub fn has_instance_property(&self, instance: u32, prop: u32) -> bool {
        self.set_of(instance).is_some_and(|s| s.has_value(prop))
    }

    /// RemoveInstanceProperty(instance, prop).
    pub fn remove_instance_property(&self, instance: u32, prop: u32) -> bool {
        self.set_of(instance).is_some_and(|s| s.clear_value(prop))
    }

    /// SetGlobalProperty(prop, any): instance -869264146, then posts
    /// `EVENT_GLOBAL_PROPERTY_SET`.
    pub fn set_global_property_raw(self: &Rc<Self>, prop: u32, bytes: &[u8]) -> bool {
        let r = self.set_instance_property_raw(ids::INSTANCE_PROPERTYCACHE_GLOBAL, prop, bytes);
        self.post_property_cache_message(EVENT_GLOBAL_PROPERTY_SET, prop, 0, 0, 0);
        r
    }

    /// GetGlobalProperty(prop, any).
    pub fn get_global_property_raw(&self, prop: u32) -> Option<Vec<u8>> {
        self.get_instance_property_raw(ids::INSTANCE_PROPERTYCACHE_GLOBAL, prop)
    }

    /// `GetGlobalProperty` read as `AnyUint32`.
    pub fn get_global_property_u32(&self, prop: u32) -> Option<u32> {
        self.get_instance_property_u32(ids::INSTANCE_PROPERTYCACHE_GLOBAL, prop)
    }

    /// HasGlobalProperty(prop).
    pub fn has_global_property(&self, prop: u32) -> bool {
        self.has_instance_property(ids::INSTANCE_PROPERTYCACHE_GLOBAL, prop)
    }

    /// RemoveGlobalProperty(prop): then posts `EVENT_GLOBAL_PROPERTY_REMOVED`;
    /// always returns true.
    pub fn remove_global_property(self: &Rc<Self>, prop: u32) -> bool {
        self.remove_instance_property(ids::INSTANCE_PROPERTYCACHE_GLOBAL, prop);
        self.post_property_cache_message(EVENT_GLOBAL_PROPERTY_REMOVED, prop, 0, 0, 0);
        true
    }

    /// Sets a u32 property on an instance by wrapping the value in an `AnyUint32`, and returns whatever the generic setter returns.
    pub fn set_instance_property_u32(&self, instance: u32, prop: u32, value: u32) -> bool {
        self.set_instance_property_raw(instance, prop, &AnyValue::Uint32(value).image())
    }

    /// Sets a global u32 property by wrapping the value in `AnyUint32`, and returns the generic setter's result.
    pub fn set_global_property_u32(self: &Rc<Self>, prop: u32, value: u32) -> bool {
        self.set_global_property_raw(prop, &AnyValue::Uint32(value).image())
    }

    /// PostPropertyCacheMessage(event, a3..a6): SndSys->PostEvent(event,
    /// this, a3, a4, a5, a6). The sound system is looked up once and kept in
    /// a function static; if it is missing the first time, `bTriedAndFailed`
    /// latches and nothing is ever posted afterwards.
    pub fn post_property_cache_message(self: &Rc<Self>, event: u32, property: u32, arg1: u32, arg2: u32, arg3: u32) {
        let sys = SPSS.with(|c| {
            if let Some(s) = c.borrow().as_ref() {
                return Some(s.clone());
            }
            if THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.tried_and_failed)) {
                return None;
            }
            if let Some(s) = com::snd_sys() {
                *c.borrow_mut() = Some(s.clone());
                Some(s)
            } else {
                THREAD_STATE.with(|tls| tls.tried_and_failed.set(true));
                None
            }
        });
        let Some(sys) = sys else { return };
        let me: Option<Rc<dyn Object>> = Some(Rc::clone(self) as Rc<dyn Object>);
        sys.post_event_unknown(event, me, property, arg1, arg2, arg3);
    }
}

crate::concrete_face!(SndPropertyCache = ids::IID_IGZSNDPROPERTYCACHE);

impl Object for SndPropertyCache {
    framework::interfaces! { SndPropertyCache {
        dyn Object,
        id ids::IID_IGZSNDPROPERTYCACHE => |s| s.clone() as framework::DynObj,
    } }
}
