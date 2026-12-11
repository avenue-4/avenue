//! The cache of exemplars and cohorts loaded from the plugins: a set of the keys, the list of the
//! exemplars, the list of the cohorts and the map of the retained queries.
//! # Convention for the persist resource manager handle (the crate's only one)
//! `PersistResourceManagerInterface` has no trait in av_iface yet, and the `ctx().try_rm()` slot is
//! `Rc<dyn PersistResourceManagerInterface>`. Across all of av_res (and in whoever uses its classes) that
//! slot holds an [`SpRm`]: `ctx().set_rm(Some(Rc::new(SpRm(rm))))`, with
//! `rm: Rc<dyn PersistResourceManagerSlots>`.
//! Whoever calls the spRM does `sp_rm_slots()` and calls the slot through the trait
//! [`PersistResourceManagerSlots`], whose methods name the slot they call (`GetResource`,
//! `TestForKey`, `FindDBSegment(unsigned)`).
//! A new slot that a view needs goes into that trait, without a default body: every implementer
//! (the test fakes answer `unreachable!` in the slot the test does not use) has to say what it
//! does. The `impl` for `persist::PersistResourceManagerImpl` (the real manager) implements all the
//! slots.
//! Never downcast the slot to another type nor create a local stand-in for the spRM.
//! The message-server service lookup is `ctx().service`, and the list type comes from av_api.
//! Unlike the original game, the loops over the lists and the map iterate a copy of the `Rc`
//! handles rather than the live nodes. This only matters if a fake changes the cache from inside a
//! call, which the game does not do.

use av_iface::msg::{self, MessageId, MessageServer2Ext, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use framework::object::RoleLookup;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::DynObj;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Registered under class ID 623812831; the library's COM director creates it.
pub const CLSID_SC_EXEMPLAR_CACHE: u32 = 0x252ea0df;
/// Answers the message-target-2 interface query with the message-target sub-object.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Answers the system-service interface query with the object itself.
pub const IID_IGZ_SYSTEM_SERVICE: u32 = 0x287fb697;
/// The constructor registers the cache as a system service under service ID 0x2533df21, with 999999 as the second argument.
pub const SERVICE_SC_EXEMPLAR_CACHE: u32 = 0x2533df21;
pub const SERVICE_PRIORITY_SC_EXEMPLAR_CACHE: i32 = 999_999;
/// The class factory allocates instances of this size.
pub const SIZEOF_SC_EXEMPLAR_CACHE: usize = 0xa8;

/// Message sent when a segment's exemplars have arrived.
pub const MSG_EXEMPLAR_ADD: u32 = <msg::ExemplarAdd as MessageId>::ID;
/// Message "cohort changed" (-2059595279; also the one that cSCExemplarResourceView sends on save).
pub const MSG_COHORT_CHANGE: u32 = <msg::CohortChanged as MessageId>::ID;
/// Message the cache sends whenever it changes.
pub const MSG_EXEMPLAR_CACHE_CHANGED: u32 = <msg::ExemplarCacheChanged as MessageId>::ID;
/// Resource type of cohorts.
pub const TYPE_COHORT: u32 = 0x05342861;
/// Tipo de recurso do exemplar (1697917002).
pub const TYPE_EXEMPLAR: u32 = 0x6534284a;

/// Os slots de `SL::spRM` (PersistResourceManagerInterface) que o cache usa.
pub trait PersistResourceManagerSlots {
    /// Looks up the resource for the key and returns it already narrowed to the `iid` interface, as that interface's `DynObj`.
    fn get_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<DynObj>;
    /// Finds the segment by ID and reads its key list: `None` if no such segment exists; otherwise the keys in the list's enumeration order (empty if reading the list failed).
    fn db_segment_keys(&self, segment_id: u32) -> Option<Vec<PersistResourceKey>>;
    /// Reports whether the key exists in any segment. Used by the key input view's next-ID lookup and by the resource catalog view.
    fn test_for_key(&self, key: &PersistResourceKey) -> bool;
    /// Returns the keys of the available resources in enumeration order, or `None` if the call failed. The optional filter's `IsKeyIncluded` decides which keys are kept (`None`: no filter).
    fn get_available_resource_list(
        &self,
        filter: Option<&dyn Fn(&PersistResourceKey) -> bool>,
    ) -> Option<Vec<PersistResourceKey>>;
    /// Returns the keys of the given resource type in enumeration order, or `None` if the call failed.
    fn get_available_resource_list_for_type(&self, type_id: u32) -> Option<Vec<PersistResourceKey>>;
    /// Saves the resource under the key into the given segment. `segment` is passed as the caller has it; the lot-configuration save passes its own, which may be null.
    fn save_resource(
        &self,
        resource: &Rc<dyn PersistResourceInterface>,
        key: &PersistResourceKey,
        segment: Option<&Rc<dyn PersistDBSegment>>,
    ) -> bool;
    /// Returns the segment that holds the key, or `None` if no segment has it.
    fn find_db_segment_for_key(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>>;
    /// Like `get_resource`, but bypasses the cache.
    fn get_private_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<DynObj>;
    /// Creates a new resource of the key's type from its factory, returned through the `iid` interface (same convention as `get_resource`). Used when the resource catalog adds a resource.
    fn get_new_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<DynObj>;
    /// Registers the segment at the back of the list; returns whether it succeeded.
    fn register_db_segment_back(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
    /// Unregisters the segment; returns whether it succeeded.
    fn unregister_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
    /// Returns the first segment whose segment ID is `segment_id`, or `None` if none matches. Used when the exemplar resource view saves a resource.
    fn find_db_segment_by_id(&self, segment_id: u32) -> Option<Rc<dyn PersistDBSegment>>;
    /// Saves the key's resource into the segment: fetches the resource as the persist-resource interface. If there is none, returns false; otherwise saves it with `save_resource`, releases it, and returns the result of the save.
    fn save(&self, key: &PersistResourceKey, seg: &Rc<dyn PersistDBSegment>) -> bool {
        let Some(res) = rm_get::<dyn PersistResourceInterface, Self>(self, key) else { return false };
        self.save_resource(&res, key, Some(seg))
    }
    /// Forces a garbage collection pass in the resource manager and returns its result. Used when the model maker unloads unneeded models.
    fn force_garbage_collection(&self) -> bool;
}

/// A persist resource manager seen through the slots the cache uses. Each method is the slot of the same name, called with the extra arguments zero and the outer object null, as the callers pass them.
pub struct PersistRmSlots(pub Rc<dyn PersistResourceManagerInterface>);

impl PersistResourceManagerSlots for PersistRmSlots {
    fn get_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<DynObj> {
        let mut out = None;
        self.0.get_resource(key, iid, &mut out, 0, None).then_some(out?)
    }
    /// Keys are returned in the list's enumeration order, which follows the underlying deque.
    fn db_segment_keys(&self, segment_id: u32) -> Option<Vec<PersistResourceKey>> {
        let seg = self.0.find_db_segment_2(segment_id)?;
        let list = persist::iface::PersistResourceKeyList::new();
        if !seg.get_resource_key_list_2(&*list) {
            return Some(Vec::new());
        }
        Some(list.keys())
    }
    fn test_for_key(&self, key: &PersistResourceKey) -> bool {
        self.0.test_for_key(key)
    }
    /// Takes the optional key filter.
    ///
    /// The manager's filter object must own what it holds, so a borrowed predicate cannot be handed to it.
    /// The predicate is applied here instead, to the manager's unfiltered list: the segments test each key on
    /// its own, so the kept keys and their order are the same either way.
    fn get_available_resource_list(
        &self,
        filter: Option<&dyn Fn(&PersistResourceKey) -> bool>,
    ) -> Option<Vec<PersistResourceKey>> {
        let l = self.0.get_available_resource_list(None)?;
        Some((0..l.size()).map(|i| l.get_key(i)).filter(|k| filter.is_none_or(|f| f(k))).collect())
    }
    fn get_available_resource_list_for_type(&self, type_id: u32) -> Option<Vec<PersistResourceKey>> {
        let l = self.0.get_available_resource_list_for_type(type_id)?;
        Some((0..l.size()).map(|i| l.get_key(i)).collect())
    }
    fn find_db_segment_for_key(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
        self.0.find_db_segment(key)
    }
    fn find_db_segment_by_id(&self, segment_id: u32) -> Option<Rc<dyn PersistDBSegment>> {
        self.0.find_db_segment_2(segment_id)
    }
    /// Same as the manager's own save.
    fn save(&self, key: &PersistResourceKey, seg: &Rc<dyn PersistDBSegment>) -> bool {
        self.0.save(key, seg)
    }
    /// The segment is taken by reference, so a null pointer from the caller faults on first access.
    fn save_resource(
        &self,
        resource: &Rc<dyn PersistResourceInterface>,
        key: &PersistResourceKey,
        segment: Option<&Rc<dyn PersistDBSegment>>,
    ) -> bool {
        let seg = segment.expect("cGZPersistResourceManager::SaveResource: cIGZPersistDBSegment& null");
        self.0.save_resource(Some(resource), key, seg)
    }
    fn get_private_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<DynObj> {
        let mut out = None;
        self.0.get_private_resource(key, iid, &mut out, 0, None).then_some(out?)
    }
    fn get_new_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<DynObj> {
        let mut out = None;
        self.0.get_new_resource(key, iid, &mut out, 0, None).then_some(out?)
    }
    framework::delegate! { to self.0;
        fn register_db_segment_back(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
        fn unregister_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
        fn force_garbage_collection(&self) -> bool;
    }
}

/// A [`PersistResourceManagerSlots`] (the tests' fakes) as the PersistResourceManagerInterface of `SL::spRM`
/// (`ctx().set_rm(Some(Rc::new(SpRm(rm))))`): the slots the trait has go to it; the others are
/// `unreachable!` (only test fakes come in here) with the PersistResourceManagerImpl's address.
pub struct SpRm(pub Rc<dyn PersistResourceManagerSlots>);

/// Test-only IID (not an original one): the question `rm_slots` asks a PersistResourceManagerInterface
/// to learn whether it is a [`SpRm`] around a [`PersistResourceManagerSlots`] fake.
pub const IID_PERSIST_RM_SLOTS: u32 = 0x5c4a_0001;
framework::interface_id!(dyn PersistResourceManagerSlots = IID_PERSIST_RM_SLOTS);

/// Unlike the original game, the real manager has no such interface and never answers
/// `IID_PERSIST_RM_SLOTS`, since its query only knows the framework's IIDs. The `SpRm` stand-in
/// answers it with the wrapped fake, so `rm_slots` reaches the fake without a downcast.
impl Object for SpRm {
    /// Asked for the slots interface, the stand-in hands out the fake it wraps.
    fn sync_role(self: std::rc::Rc<Self>, handle: *const (), want: std::any::TypeId) -> bool {
        if want != std::any::TypeId::of::<dyn PersistResourceManagerSlots>() {
            return false;
        }
        framework::concrete_slot::set_role_at::<dyn PersistResourceManagerSlots>(handle, Some(&self.0));
        true
    }
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        (iid == IID_PERSIST_RM_SLOTS).then_some(self as framework::DynObj)
    }
}

impl PersistResourceManagerInterface for SpRm {
    fn get_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: persist::iface::ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let _ = (flags, outer);
        *out = self.0.get_resource(key, iid);
        out.is_some()
    }
    fn get_private_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: persist::iface::ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let _ = (flags, outer);
        *out = self.0.get_private_resource(key, iid);
        out.is_some()
    }
    fn get_new_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: persist::iface::ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let _ = (flags, outer);
        *out = self.0.get_new_resource(key, iid);
        out.is_some()
    }
    fn get_new_resource_2(
        &self,
        type_id: u32,
        iid: u32,
        out: persist::iface::ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let _ = (type_id, iid, out, flags, outer);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no GetNewResource (+0x030)")
    }
    fn register_resource(&self, key: &PersistResourceKey, res: &Rc<dyn PersistResourceInterface>) -> bool {
        let _ = (key, res);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no RegisterResource (+0x038)")
    }
    fn register_resource_2(&self, res: Option<&Rc<dyn PersistResourceInterface>>) -> bool {
        let _ = (res,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no RegisterResource (+0x040)")
    }
    fn unregister_resource(&self, key: &PersistResourceKey) -> bool {
        let _ = (key,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no UnregisterResource (+0x048)")
    }
    fn has_registered_resource(&self, key: &PersistResourceKey) -> bool {
        let _ = (key,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no HasRegisteredResource (+0x050)")
    }
    fn save(&self, key: &PersistResourceKey, seg: &Rc<dyn PersistDBSegment>) -> bool {
        self.0.save(key, seg)
    }
    fn save_2(&self, keys: &Rc<dyn PersistResourceKeyListInterface>, seg: &Rc<dyn PersistDBSegment>) -> bool {
        let _ = (keys, seg);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no Save (+0x060)")
    }
    fn save_resource(
        &self,
        res: Option<&Rc<dyn PersistResourceInterface>>,
        key: &PersistResourceKey,
        seg: &Rc<dyn PersistDBSegment>,
    ) -> bool {
        let res = res.expect("cGZPersistResourceManager::SaveResource: null resource (the original dereferences it)");
        self.0.save_resource(res, key, Some(seg))
    }
    fn test_for_key(&self, key: &PersistResourceKey) -> bool {
        self.0.test_for_key(key)
    }
    fn get_resource_list(
        &self,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        let _ = (filter,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no GetResourceList (+0x078)")
    }
    fn get_resource_list_for_type(&self, type_id: u32) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        let _ = (type_id,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no GetResourceListForType (+0x080)")
    }
    fn get_available_resource_list(
        &self,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        let _ = (filter,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no GetAvailableResourceList (+0x088)")
    }
    fn get_available_resource_list_for_type(&self, type_id: u32) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        let keys = self.0.get_available_resource_list_for_type(type_id)?;
        let l = persist::iface::PersistResourceKeyList::new();
        for k in &keys {
            l.insert(k);
        }
        Some(l as Rc<dyn PersistResourceKeyListInterface>)
    }
    fn register_object_factory(
        &self,
        clsid: u32,
        type_id: u32,
        factory: Option<&Rc<dyn PersistResourceFactory>>,
    ) -> bool {
        let _ = (clsid, type_id, factory);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no RegisterObjectFactory (+0x098)")
    }
    fn unregister_object_factory(&self, clsid: u32) -> bool {
        let _ = (clsid,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no UnregisterObjectFactory (+0x0a0)")
    }
    fn find_object_factory(&self, res: &dyn PersistResourceInterface) -> Option<Rc<dyn PersistResourceFactory>> {
        let _ = (res,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no FindObjectFactory (+0x0a8)")
    }
    fn find_object_factory_2(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistResourceFactory>> {
        let _ = (key,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no FindObjectFactory (+0x0b0)")
    }
    fn find_object_factory_3(&self, type_id: u32) -> Option<Rc<dyn PersistResourceFactory>> {
        let _ = (type_id,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no FindObjectFactory (+0x0b8)")
    }
    fn get_factory_count(&self) -> u32 {
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no GetFactoryCount (+0x0c0)")
    }
    fn get_factory_by_index(&self, i: u32) -> Option<Rc<dyn PersistResourceFactory>> {
        let _ = (i,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no GetFactoryByIndex (+0x0c8)")
    }
    fn register_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
        let _ = (seg,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no RegisterDBSegment (+0x0d0)")
    }
    fn register_db_segment_front(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
        let _ = (seg,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no RegisterDBSegmentFront (+0x0d8)")
    }
    framework::delegate! { to self.0;
        fn register_db_segment_back(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
        fn unregister_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
    }
    fn test_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
        let _ = (seg,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no TestDBSegment (+0x0f0)")
    }
    fn find_db_segment(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
        self.0.find_db_segment_for_key(key)
    }
    fn find_db_segment_2(&self, segment_id: u32) -> Option<Rc<dyn PersistDBSegment>> {
        self.0.find_db_segment_by_id(segment_id)
    }
    fn get_segment_count(&self) -> u32 {
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no GetSegmentCount (+0x108)")
    }
    fn get_segment_by_index(&self, i: u32) -> Option<Rc<dyn PersistDBSegment>> {
        let _ = (i,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no GetSegmentByIndex (+0x110)")
    }
    fn enumerate_db_segments(&self, out: Option<&mut Vec<Rc<dyn PersistDBSegment>>>, count: &mut u32) -> u32 {
        let _ = (out, count);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no EnumerateDBSegments (+0x118)")
    }
    fn enumerate_db_segments_2(&self, f: &mut dyn FnMut(&Rc<dyn PersistDBSegment>) -> bool) -> u32 {
        let _ = (f,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no EnumerateDBSegments (+0x120)")
    }
    fn open_db_record(&self, key: &PersistResourceKey, out: &mut Option<Rc<dyn PersistDBRecord>>, write: bool) -> bool {
        let _ = (key, out, write);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no OpenDBRecord (+0x128)")
    }
    fn close_db_record(&self, key: &PersistResourceKey, rec: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        let _ = (key, rec);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no CloseDBRecord (+0x130)")
    }
    fn add_cache_strategy(&self, s: Option<&Rc<dyn PersistCacheStrategy>>) -> bool {
        let _ = (s,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no AddCacheStrategy (+0x138)")
    }
    fn remove_cache_strategy(&self, s: Option<&Rc<dyn PersistCacheStrategy>>) -> bool {
        let _ = (s,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no RemoveCacheStrategy (+0x140)")
    }
    fn is_garbage_collection_active(&self) -> bool {
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no IsGarbageCollectionActive (+0x148)")
    }
    fn set_garbage_collection_active(&self, on: bool) -> bool {
        let _ = (on,);
        unreachable!("SpRm (a PersistResourceManagerSlots fake) has no SetGarbageCollectionActive (+0x150)")
    }
    fn force_garbage_collection(&self) -> bool {
        self.0.force_garbage_collection()
    }
}

/// `SL::spRM` through the slots the cache uses. An `SpRm` returns the fake inside; another
/// PersistResourceManagerInterface (the game's) goes wrapped in [`PersistRmSlots`].
pub fn sp_rm_slots() -> Option<Rc<dyn PersistResourceManagerSlots>> {
    let rm = ctx().try_rm()?;
    Some(rm_slots(rm))
}

/// Typed `GetResource`: fetches the resource through `I`'s interface, returning `None` when `GetResource` fails.
pub fn rm_get<I, R>(rm: &R, key: &PersistResourceKey) -> Option<Rc<I>>
where
    I: framework::object::InterfaceId + ?Sized,
    R: PersistResourceManagerSlots + ?Sized,
{
    // the slot answers with the face of IID `I::IID`; `get` checks it
    rm.get_resource(key, I::IID)?.role::<I>()
}

/// Typed lookup of the resource via the resource manager's `GetPrivateResource`.
pub fn rm_get_private<I, R>(rm: &R, key: &PersistResourceKey) -> Option<Rc<I>>
where
    I: framework::object::InterfaceId + ?Sized,
    R: PersistResourceManagerSlots + ?Sized,
{
    rm.get_private_resource(key, I::IID)?.role::<I>()
}

/// Typed lookup of the resource via the resource manager's `GetNewResource`.
pub fn rm_get_new<I, R>(rm: &R, key: &PersistResourceKey) -> Option<Rc<I>>
where
    I: framework::object::InterfaceId + ?Sized,
    R: PersistResourceManagerSlots + ?Sized,
{
    rm.get_new_resource(key, I::IID)?.role::<I>()
}

/// A stored PersistResourceManagerInterface (a copy of `SL::spRM`) through the slots the cache uses.
pub fn rm_slots(rm: Rc<dyn PersistResourceManagerInterface>) -> Rc<dyn PersistResourceManagerSlots> {
    match framework::object::role::<dyn PersistResourceManagerSlots, _>(&rm) {
        Some(slots) => slots,
        None => Rc::new(PersistRmSlots(rm)),
    }
}

/// Returns the framework's message server, fetched through the context's service lookup.
fn message_server2() -> Rc<dyn MessageServer2Interface> {
    ctx().try_ms2_service().expect("cIGZMessageServer2 (the original does not test the pointer)")
}

/// Creates a new, empty unknown list.
fn new_unknown_list() -> Rc<dyn UnknownListInterface> {
    av_iface::UnknownList::new()
}

/// A retained query: the query, and the list of its result (both `AddRef`'d).
#[derive(Clone, Default)]
pub struct RetainedQuery {
    pub query: Option<Rc<dyn ExemplarCacheQueryDef>>,
    pub result: Option<Rc<dyn UnknownListInterface>>,
}

/// Context for the plugin callback: counts of exemplars and cohorts added so far. The caller's zero check reads both counts together.
struct PluginCallbackData<'a> {
    cache: &'a ExemplarCache,
    rm: Rc<dyn PersistResourceManagerSlots>,
    exemplars_added: u32,
    cohorts_added: u32,
}

fn key_tuple(k: &PersistResourceKey) -> (u32, u32, u32) {
    (k.type_id, k.group_id, k.instance_id)
}

fn same<T: ?Sized>(a: &Rc<T>, b: &Rc<T>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

// Callers compare `Option` slots they hold by reference.
#[allow(clippy::ref_option)]
fn same_opt<T: ?Sized>(a: &Option<Rc<T>>, b: &Rc<T>) -> bool {
    a.as_ref().is_some_and(|a| same(a, b))
}

/// cSCExemplarCache (sizeof 0xa8).
pub struct ExemplarCache {
    me: Weak<Self>,
    // The base object and the reference count are not kept (see the Object impl).
    pub service_id: Cell<u32>,
    pub service_priority: i32,
    pub service_running: Cell<bool>,
    /// A list of the exemplars, each held through a reference count.
    exemplars: RefCell<Vec<Rc<dyn ResExemplarInterface>>>,
    /// A set of persist resource keys (only find, insert and erase are used: the order does not
    /// show).
    keys: RefCell<BTreeSet<(u32, u32, u32)>>,
    /// A list of the cohorts, each held through a reference count.
    cohorts: RefCell<Vec<Rc<dyn ResExemplarCohortInterface>>>,
    /// A map of unsigned integers to retained queries.
    retained: RefCell<BTreeMap<u32, RetainedQuery>>,
}

impl ExemplarCache {
    /// Subscribes to the exemplar-add and cohort-change notifications in `init`, in this order. `shutdown` removes them in the same order, and removes the second only if the first succeeded.
    pub const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::ExemplarAdd, msg::CohortChanged];

    /// Creates the cache as a system service (ID 0x2533df21, priority 999999), with empty lists, set and map.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            service_id: Cell::new(SERVICE_SC_EXEMPLAR_CACHE),
            service_priority: SERVICE_PRIORITY_SC_EXEMPLAR_CACHE,
            service_running: Cell::new(false),
            exemplars: RefCell::new(Vec::new()),
            keys: RefCell::new(BTreeSet::new()),
            cohorts: RefCell::new(Vec::new()),
            retained: RefCell::new(BTreeMap::new()),
        })
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cache alive") as TargetRef
    }

    /// Os exemplares, na ordem da lista (`exemplars`).
    pub fn exemplars(&self) -> Vec<Rc<dyn ResExemplarInterface>> {
        self.exemplars.borrow().clone()
    }

    /// Os cohorts, na ordem da lista (`cohorts`).
    pub fn cohorts(&self) -> Vec<Rc<dyn ResExemplarCohortInterface>> {
        self.cohorts.borrow().clone()
    }

    /// O número de chaves do set (`keys`).
    pub fn key_count(&self) -> usize {
        self.keys.borrow().len()
    }

    /// As consultas retidas, na ordem do mapa (`retained`).
    pub fn retained_queries(&self) -> Vec<(u32, RetainedQuery)> {
        self.retained.borrow().iter().map(|(k, v)| (*k, v.clone())).collect()
    }

    /// Releases the map, cohorts, set and exemplars in this order. In Rust this corresponds to `Drop`; this empties them in the same order.
    pub fn destroy(&self) {
        self.retained.borrow_mut().clear();
        self.cohorts.borrow_mut().clear();
        self.keys.borrow_mut().clear();
        self.exemplars.borrow_mut().clear();
    }

    /// Adds the exemplar-add and cohort-change notifications on the message server, without checking the pointer. Always returns true.
    pub fn init(&self) -> bool {
        Self::SUBSCRIPTIONS.add(&*message_server2(), &self.target());
        true
    }

    /// Removes the two notifications (the second only if the first succeeded). The result is that of the last call. Then empties the map, exemplars, cohorts and set, in this order.
    pub fn shutdown(&self) -> bool {
        let ms2 = message_server2();
        let t = self.target();
        let ok = ms2.unsubscribe::<msg::ExemplarAdd>(&t) && ms2.unsubscribe::<msg::CohortChanged>(&t);
        self.retained.borrow_mut().clear();
        self.exemplars.borrow_mut().clear();
        self.cohorts.borrow_mut().clear();
        self.keys.borrow_mut().clear();
        ok
    }

    /// Queries the message for the standard interface. The exemplar-add type calls `process_exemplar_add` with Data1 and whether Data2 is nonzero. The cohort-change type calls `process_cohort_change(Data1, Data2)`. Any other type returns false.
    pub fn do_message_impl(&self, message: &MessageRef) -> bool {
        match_msg!(message {
            msg::ExemplarAdd(m) => self.process_exemplar_add(m.segment_id, m.notify),
            msg::CohortChanged(m) => self.process_cohort_change(m.group, m.instance),
            _ => false,
        })
    }

    /// Every cohort whose parent has the key (`group`, `instance`) is re-parented with `SetParent(parent, true)`. Every exemplar whose cohort has that key gets `SetCohort(cohort, true)`. Always returns true.
    pub fn process_cohort_change(&self, group: u32, instance: u32) -> bool {
        for c in self.cohorts() {
            if let Some(parent) = c.get_parent() {
                let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                if parent.get_key(&mut k) && k.group_id == group && k.instance_id == instance {
                    c.set_parent(Some(&parent), true);
                }
            }
        }
        for e in self.exemplars() {
            if let Some(cohort) = e.get_cohort() {
                let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                if cohort.get_key(&mut k) && k.group_id == group && k.instance_id == instance {
                    e.set_cohort(Some(&cohort), true);
                }
            }
        }
        true
    }

    /// Accepts only exemplar and cohort type keys that the set does not already contain. Fetches the resource through the type's interface and adds it with `add_exemplar` (without notifying) or `add_cohort`, counting the accepted ones.
    fn exemplar_plugin_callback(key: &PersistResourceKey, callback_data: &mut PluginCallbackData) {
        if key.type_id != TYPE_COHORT && key.type_id != TYPE_EXEMPLAR {
            return;
        }
        if callback_data.cache.keys.borrow().contains(&key_tuple(key)) {
            return;
        }
        if key.type_id == TYPE_EXEMPLAR {
            let Some(e) = rm_get::<dyn ResExemplarInterface, _>(&*callback_data.rm, key) else { return };
            if callback_data.cache.add_exemplar_impl(Some(&e), false) {
                callback_data.exemplars_added += 1;
            }
        } else {
            let Some(c) = rm_get::<dyn ResExemplarCohortInterface, _>(&*callback_data.rm, key) else { return };
            if callback_data.cache.add_cohort_impl(Some(&c)) {
                callback_data.cohorts_added += 1;
            }
        }
    }

    /// Runs every key in segment `segment_id` of the resource manager through the plugin callback. A missing segment returns false. Otherwise returns true, and if anything was added and `notify` is set, updates retained queries and sends the message.
    pub fn process_exemplar_add(&self, segment_id: u32, notify: bool) -> bool {
        let rm = sp_rm_slots().expect("SL::spRM");
        let Some(keys) = rm.db_segment_keys(segment_id) else { return false };
        let mut data = PluginCallbackData { cache: self, rm, exemplars_added: 0, cohorts_added: 0 };
        for k in &keys {
            Self::exemplar_plugin_callback(k, &mut data);
        }
        if (data.exemplars_added != 0 || data.cohorts_added != 0) && notify {
            self.update_retained_queries();
            self.send_message();
        }
        true
    }

    /// Builds a standard message with type 0x2537f799 and posts it via `MessagePost` with argument 0.
    fn send_message(&self) {
        message_server2().post(&msg::ExemplarCacheChanged {}, false);
    }

    /// Looks up the exemplar's key. If it is already in the set, returns false. Otherwise inserts the key, appends the exemplar to the list and, if `notify` is set, updates retained queries and sends the message. Returns true.
    fn add_exemplar_impl(&self, e: Option<&Rc<dyn ResExemplarInterface>>, notify: bool) -> bool {
        let e = e.expect("cISCResExemplar*");
        let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        if !e.get_key(&mut k) {
            return false;
        }
        if !self.keys.borrow_mut().insert(key_tuple(&k)) {
            return false;
        }
        self.exemplars.borrow_mut().push(e.clone());
        if notify {
            self.update_retained_queries();
            self.send_message();
        }
        true
    }

    /// Looks up the exemplar's key. A key not in the set returns false. Otherwise removes the key and the first list entry holding this exemplar pointer. If no entry is found, returns false, the key having already been removed. If `notify` is set, updates retained queries and sends the message.
    fn remove_exemplar_impl(&self, e: Option<&Rc<dyn ResExemplarInterface>>, notify: bool) -> bool {
        let e = e.expect("cISCResExemplar*");
        let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        if !e.get_key(&mut k) {
            return false;
        }
        if !self.keys.borrow_mut().remove(&key_tuple(&k)) {
            return false;
        }
        let pos = self.exemplars.borrow().iter().position(|x| same(x, e));
        let Some(pos) = pos else { return false };
        let removed = self.exemplars.borrow_mut().remove(pos);
        drop(removed);
        if notify {
            self.update_retained_queries();
            self.send_message();
        }
        true
    }

    /// Like `add_exemplar`, but inserts into the cohort list and sends no notification.
    fn add_cohort_impl(&self, c: Option<&Rc<dyn ResExemplarCohortInterface>>) -> bool {
        let c = c.expect("cISCResExemplarCohort*");
        let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        if !c.get_key(&mut k) {
            return false;
        }
        if !self.keys.borrow_mut().insert(key_tuple(&k)) {
            return false;
        }
        self.cohorts.borrow_mut().push(c.clone());
        true
    }

    /// Looks up the cohort's key. A key not in the set returns false. Otherwise removes the key. Child cohorts are re-parented to the removed cohort's parent (`SetParent(grandparent, true)`), the last list entry for the cohort is removed, and exemplars in the cohort move to the grandparent (`SetCohort(grandparent, true)`). If `notify` is set, updates retained queries and sends the message. Returns true.
    fn remove_cohort_impl(&self, c: Option<&Rc<dyn ResExemplarCohortInterface>>, notify: bool) -> bool {
        let c = c.expect("cISCResExemplarCohort*");
        let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        if !c.get_key(&mut k) {
            return false;
        }
        if !self.keys.borrow_mut().remove(&key_tuple(&k)) {
            return false;
        }
        let grand = c.get_parent();
        let mut found = None;
        for (i, x) in self.cohorts().iter().enumerate() {
            if same(x, c) {
                found = Some(i);
            } else if same_opt(&x.get_parent(), c) {
                x.set_parent(grand.as_ref(), true);
            }
        }
        // The original does erase(node) even without a node (null pointer); the cohort is in the list whenever the
        // key is in the set.
        if let Some(i) = found {
            let removed = self.cohorts.borrow_mut().remove(i);
            drop(removed);
        }
        for e in self.exemplars() {
            if same_opt(&e.get_cohort(), c) {
                e.set_cohort(grand.as_ref(), true);
            }
        }
        if notify {
            self.update_retained_queries();
            self.send_message();
        }
        true
    }

    /// A non-retained query creates a new list and runs `perform_query_list`. A retained query is registered first; if registration fails, returns false. With auto-update on, the new list copies the retained result and returns true. Otherwise the new list is filled by performing the query. If the query fails, the list is released, `out` is set to None, and false is returned.
    fn perform_query_impl(
        &self,
        q: Option<&Rc<dyn ExemplarCacheQueryDef>>,
        out: &mut Option<Rc<dyn UnknownListInterface>>,
    ) -> bool {
        let Some(q) = q else { return false };
        if q.is_retained() {
            if !self.register_retained_query_impl(Some(q)) {
                return false;
            }
            let auto = q.is_auto_update();
            let list = new_unknown_list();
            if auto {
                *out = Some(list.clone());
                let id = q.get_id();
                let result = self.retained.borrow_mut().entry(id).or_default().result.clone();
                match result {
                    Some(r) => list.copy_from(&*r),
                    None => panic!("CopyFrom(*nullptr): tRetainedQuery without list"),
                };
                return true;
            }
            *out = Some(list);
        } else {
            *out = Some(new_unknown_list());
        }
        let list = out.clone().expect("list");
        if self.perform_query_list(Some(q), &*list) {
            return true;
        }
        *out = None;
        false
    }

    /// Requires a retained query with a nonzero ID that is not yet registered. Stores the query and a new list under that ID. With auto-update the result is that of performing the query; otherwise returns true. The ID is read three times.
    fn register_retained_query_impl(&self, q: Option<&Rc<dyn ExemplarCacheQueryDef>>) -> bool {
        let q = q.expect("cISCExemplarCacheQueryDef*");
        if !q.is_retained() {
            return false;
        }
        if q.get_id() == 0 {
            return false;
        }
        let id = q.get_id();
        if self.retained.borrow().contains_key(&id) {
            return false;
        }
        let list = new_unknown_list();
        let id2 = q.get_id();
        let old = {
            let mut m = self.retained.borrow_mut();
            let e = m.entry(id2).or_default();
            let old_q = if same_opt(&e.query, q) { None } else { e.query.replace(q.clone()) };
            let old_l = if same_opt(&e.result, &list) { None } else { e.result.replace(list.clone()) };
            (old_q, old_l)
        };
        drop(old);
        if q.is_auto_update() {
            return self.perform_query_list(Some(q), &*list);
        }
        true
    }

    /// Removes the entry for the given ID. Returns false if there was none.
    fn unregister_retained_query_impl(&self, id: u32) -> bool {
        let old = self.retained.borrow_mut().remove(&id);
        old.is_some()
    }

    /// ID 0 runs `update_retained_queries` and returns true. Otherwise clears the entry's list and performs the query again. An unregistered ID returns false.
    fn perform_retained_query_impl(&self, id: u32) -> bool {
        if id == 0 {
            self.update_retained_queries();
            return true;
        }
        let e = self.retained.borrow().get(&id).cloned();
        let Some(e) = e else { return false };
        let list = e.result.expect("tRetainedQuery list");
        list.clear();
        self.perform_query_list(e.query.as_ref(), &*list)
    }

    /// The retained query registered under `id`, or `None` when no query has that id.
    fn retained_query(&self, id: u32) -> Option<RetainedQuery> {
        self.retained.borrow().get(&id).cloned()
    }

    /// Walks the registered queries in map order. Each query with auto-update has its list cleared and recomputed via `perform_query_list`.
    pub fn update_retained_queries(&self) {
        for (_, e) in self.retained_queries() {
            let q = e.query.expect("tRetainedQuery query");
            if q.is_auto_update() {
                let list = e.result.expect("tRetainedQuery list");
                list.clear();
                self.perform_query_list(Some(&q), &*list);
            }
        }
    }

    /// Each exemplar in the list, in order, that passes the query's `matches` check is pushed onto the output list. Always returns true.
    pub fn perform_query_list(
        &self,
        q: Option<&Rc<dyn ExemplarCacheQueryDef>>,
        list: &dyn UnknownListInterface,
    ) -> bool {
        let q = q.expect("cISCExemplarCacheQueryDef*");
        for e in self.exemplars() {
            if q.matches(Some(&e)) {
                let u: Rc<dyn Object> = e.clone();
                list.push_back(Some(&u));
            }
        }
        true
    }
}

impl Object for ExemplarCache {
    // Answers the message-target interface (IID 0x452294aa) with the message-target subobject, and the cache interface (IID 0xa52ea0c8) with the cache itself. Other IIDs go to the base system service's query. The system-service interface is not exposed here: the framework holds the cache as its `av_base::Service`. `AddRef` and `Release` use the default reference counting.
    framework::interfaces! { ExemplarCache {
        dyn MessageTarget2Interface,
        dyn ExemplarCacheInterface,
        struct ExemplarCache,
        dyn Object,
    } }
}

/// The system-service interface (ID 0x287fb697) is answered by the base service's query with the class itself, whose `av_base::Service` is the subobject. This is the concrete form of the type-safe seams. The director's `OnStart` asks the framework for this interface to register the cache as a system service.
impl framework::object::InterfaceId for ExemplarCache {
    const IID: u32 = IID_IGZ_SYSTEM_SERVICE;
}
framework::role_slot!(ExemplarCache);

/// Base service fields: ID 0x2533df21 and priority 999999, a running flag, and `init` and `shutdown`. `on_tick` and `on_idle` return true by default.
impl av_base::Service for ExemplarCache {
    fn service_id(&self) -> u32 {
        self.service_id.get()
    }
    fn set_service_id(&self, id: u32) {
        self.service_id.set(id);
    }
    fn service_priority(&self) -> i32 {
        self.service_priority
    }
    fn service_tick_priority(&self) -> i32 {
        self.service_priority
    }
    fn is_service_running(&self) -> bool {
        self.service_running.get()
    }
    fn set_service_running(&self, running: bool) {
        self.service_running.set(running);
    }
    fn init(&self) -> bool {
        ExemplarCache::init(self)
    }
    fn shutdown(&self) -> bool {
        ExemplarCache::shutdown(self)
    }
    fn on_tick(&self, _elapsed: u32) -> bool {
        true
    }
    fn on_idle(&self, _elapsed: u32) -> bool {
        true
    }
}

impl MessageTarget2Interface for ExemplarCache {
    /// Handles messages delivered through the message-target subobject.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl ExemplarCacheInterface for ExemplarCache {
    fn add_exemplar(&self, exemplar: Option<&Rc<dyn ResExemplarInterface>>, notify: bool) -> bool {
        self.add_exemplar_impl(exemplar, notify)
    }
    fn remove_exemplar(&self, exemplar: Option<&Rc<dyn ResExemplarInterface>>, notify: bool) -> bool {
        self.remove_exemplar_impl(exemplar, notify)
    }
    fn add_cohort(&self, cohort: Option<&Rc<dyn ResExemplarCohortInterface>>) -> bool {
        self.add_cohort_impl(cohort)
    }
    fn remove_cohort(&self, cohort: Option<&Rc<dyn ResExemplarCohortInterface>>, notify: bool) -> bool {
        self.remove_cohort_impl(cohort, notify)
    }
    fn perform_query(
        &self,
        query: Option<&Rc<dyn ExemplarCacheQueryDef>>,
        result: &mut Option<Rc<dyn UnknownListInterface>>,
    ) -> bool {
        self.perform_query_impl(query, result)
    }
    fn register_retained_query(&self, query: Option<&Rc<dyn ExemplarCacheQueryDef>>) -> bool {
        self.register_retained_query_impl(query)
    }
    fn unregister_retained_query(&self, query_id: u32) -> bool {
        self.unregister_retained_query_impl(query_id)
    }
    fn perform_retained_query(&self, query_id: u32) -> bool {
        self.perform_retained_query_impl(query_id)
    }
    fn get_retained_query_result(&self, query_id: u32, result: &mut Option<Rc<dyn UnknownListInterface>>) -> bool {
        let Some(entry) = self.retained_query(query_id) else { return false };
        *result = entry.result;
        true
    }
}
