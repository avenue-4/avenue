//! Resource manager service (priority 1000000): finds resources across the registered DB segments, creates them through the object factories and keeps them in the cache strategies.
//! Fields: a lock over the factory maps; a multimap from CLSID to factory; a multimap from resource type to CLSID; a lock over the segments with a deque of segments; a lock over the cache with a list of cache strategies.
//! The locks are not kept: the COM objects are `Rc` (one thread), so there is nothing to guard. Loops over the segment deque and the strategy list walk a snapshot of the `Rc`s, so a segment or strategy that calls back into the manager does not hit a `RefCell` borrow. A recursive lock over the live container would visit the same items in the same order. The segment snapshot is shared and rebuilt only after the list changes.
//! Key lookups answer "the first segment in list order that holds the key". In live play with many segments they go through a lazy key index ([`SegmentIndex`]) that gives the same answer as walking the list: it holds the keys of the segments that offer them ([`PersistDBSegment::for_each_static_key`]) and is rebuilt after the list or the segment change counter moves.
//! Each multimap key keeps its values in insertion order. A new value goes after the last equal one, so `find` returns the first registered factory and `values[0]` is that one.
//! Storing, cloning and dropping the segments, factories and strategies is the `Rc` clone and drop.
//! Two `Cell<u32>` fields: a lock slot, and a 64-bit word whose low half is the next instance `GetNewResource(type)` hands out (starts at 0xffff) and whose high half is the group (always 0, never written).
//! The constructor's basic cache strategy is also kept typed as `basic`, for live-play retention that exists only in this build. When the segment list changes (`RegisterDBSegmentFront`/`Back`, `UnregisterDBSegment`), resources that only that retention kept and that nothing else references are dropped ([`PersistCacheStrategyBasic::release_retained`]). Nothing happens in deterministic mode.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use framework::libcxx::UnorderedMap;

use crate::cache_strategy::PersistCacheStrategyBasic;
use crate::iface::*;
use framework::DynObj;
use framework::cast::*;

/// CLSID (PersistResourceManagerImpl's class, `avenue::res` stand-in comment: 0x656b8f27).
pub const CLSID_GZ_PERSIST_RESOURCE_MANAGER: u32 = 0x656b8f27;
/// Registered as a system service with priority 1000000.
pub const SERVICE_PRIORITY_GZ_PERSIST_RESOURCE_MANAGER: i32 = 1_000_000;

fn same<T: ?Sized>(a: &Rc<T>, b: &Rc<T>) -> bool {
    std::ptr::eq(Rc::as_ptr(a).cast::<()>(), Rc::as_ptr(b).cast::<()>())
}

fn address(seg: &Rc<dyn PersistDBSegment>) -> *const () {
    Rc::as_ptr(seg).cast::<()>()
}

fn same_opt<T: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// The `PersistResourceInterface*` an `IID_IGZ_PERSIST_RESOURCE` out-parameter holds.
// Used as a function path in `Option::and_then`, which hands over the owned object.
#[allow(clippy::needless_pass_by_value, reason = "used as a fn value by and_then, which passes the owned value")]
fn as_resource(f: DynObj) -> Option<Rc<dyn PersistResourceInterface>> {
    framework::object::RoleLookup::role::<dyn PersistResourceInterface>(&f)
}

/// `res->the interface lookup (iid, out)`: writes `out` only on success, like Unknown.
fn qi_into(res: &Rc<dyn PersistResourceInterface>, iid: u32, out: ResourceOut) -> bool {
    match res.clone().by_id(iid) {
        Some(b) => {
            *out = Some(b);
            true
        }
        None => false,
    }
}

/// COM fallback: if `COM()` is unavailable, there is no lookup. Otherwise the factory is requested with GetClassObject(clsid, `IID_PersistResourceFactory`).
/// The `Rc` handle comes from the object's interface lookup; the extra reference that is released there is the `Rc` drop.
fn gzcom_factory(clsid: u32) -> Option<Rc<dyn PersistResourceFactory>> {
    let fw = av_base::Framework::current()?;
    let obj = fw.com_ref().get_class_object_rc(clsid, IID_IGZ_PERSIST_RESOURCE_FACTORY)?;
    framework::object::role::<dyn PersistResourceFactory, _>(&obj)
}

/// Key filter matching one resource type, held in the filter. `GetAvailableResourceListForType` builds one on the heap.
pub struct PersistResourceKeyFilterByType {
    type_id: u32,
}

impl PersistResourceKeyFilterByType {
    pub fn new(type_id: u32) -> Rc<Self> {
        Rc::new(Self { type_id })
    }
}

impl Object for PersistResourceKeyFilterByType {
    // Answers the base unknown interface and the key filter interface.
    framework::interfaces! { PersistResourceKeyFilterByType {
        dyn framework::Object,
        dyn crate::iface::PersistResourceKeyFilter,
    } }
    // AddRef/Release: the `Rc` (the original's count has no last-release action and no reader).
}

impl PersistResourceKeyFilter for PersistResourceKeyFilterByType {
    /// Includes a key when its type equals the filter's stored type.
    fn is_key_included(&self, key: &PersistResourceKey) -> bool {
        key.type_id == self.type_id
    }
}

/// The segment list as shared by every walk until the list changes.
type SegmentSnapshot = Rc<[Rc<dyn PersistDBSegment>]>;

/// Below this many segments a lookup walks the list; an index would not pay off.
const INDEX_MIN_SEGMENTS: usize = 64;
/// Lookups that walk the list after a change before the index is built, so that a run of
/// registrations with a few lookups in between does not rebuild it over and over.
const INDEX_AFTER_LOOKUPS: u32 = 16;

fn holds(seg: &Rc<dyn PersistDBSegment>, key: &PersistResourceKey) -> bool {
    seg.test_for_record(key).trunc::<u8>() != 0
}

/// Key lookup index over one segment snapshot.
struct SegmentIndex {
    /// The segment change counter when the keys were listed.
    stamp: u64,
    /// Key to the position of the first static segment that holds it.
    first_static: HashMap<PersistResourceKey, u32>,
    /// Positions of the segments that must be asked on every lookup, in list order.
    dynamic: Vec<u32>,
    /// Per resource type, the keys the static segments list, as one run of keys before each dynamic
    /// segment and a last run after the final one (`dynamic.len() + 1` runs), so a listing for the
    /// type is the runs with the dynamic segments' own keys between them. Valid while `stamp` is.
    type_runs: RefCell<HashMap<u32, Rc<Vec<Vec<PersistResourceKey>>>>>,
}

impl SegmentIndex {
    fn build(segments: &[Rc<dyn PersistDBSegment>]) -> Self {
        // Read before listing, so a change made while listing leaves the index stale.
        let stamp = segment_mutation_stamp();
        let mut first_static = HashMap::new();
        let mut dynamic = Vec::new();
        for (position, seg) in segments.iter().enumerate() {
            let position = position.trunc::<u32>();
            let listed = seg.for_each_static_key(&mut |key| {
                first_static.entry(key).or_insert(position);
            });
            if !listed {
                dynamic.push(position);
            }
        }
        Self { stamp, first_static, dynamic, type_runs: RefCell::default() }
    }

    /// The keys of `type_id` that the static segments list, split at the dynamic segments (see
    /// `type_runs`), listed once per type and kept. `None` when a segment changed while listing,
    /// so nothing stale is kept.
    fn runs_for_type(
        &self,
        segments: &[Rc<dyn PersistDBSegment>],
        type_id: u32,
    ) -> Option<Rc<Vec<Vec<PersistResourceKey>>>> {
        if let Some(runs) = self.type_runs.borrow().get(&type_id) {
            return Some(runs.clone());
        }
        let filter: Rc<dyn PersistResourceKeyFilter> = PersistResourceKeyFilterByType::new(type_id);
        let mut runs = Vec::with_capacity(self.dynamic.len() + 1);
        let mut run = PersistResourceKeyList::new();
        let mut next_dynamic = self.dynamic.iter().copied().peekable();
        for (position, seg) in segments.iter().enumerate() {
            if next_dynamic.next_if_eq(&position.trunc::<u32>()).is_some() {
                runs.push(run.keys());
                run = PersistResourceKeyList::new();
                continue;
            }
            let out: Rc<dyn PersistResourceKeyListInterface> = run.clone();
            seg.get_resource_key_list(Some(&out), Some(&filter));
        }
        runs.push(run.keys());
        if self.stamp != segment_mutation_stamp() {
            return None;
        }
        let runs = Rc::new(runs);
        self.type_runs.borrow_mut().insert(type_id, runs.clone());
        Some(runs)
    }

    /// The first segment holding `key`. `Err` when a static segment no longer holds a key it
    /// listed, so the index cannot be trusted.
    fn find(
        &self,
        segments: &[Rc<dyn PersistDBSegment>],
        key: &PersistResourceKey,
    ) -> Result<Option<Rc<dyn PersistDBSegment>>, ()> {
        let found = self.first_static.get(key).copied();
        let ahead = self.dynamic.iter().take_while(|&&d| found.is_none_or(|s| d < s));
        if let Some(seg) = ahead.map(|&d| &segments[d as usize]).find(|s| holds(s, key)) {
            return Ok(Some(seg.clone()));
        }
        match found {
            Some(position) => {
                let seg = &segments[position as usize];
                if holds(seg, key) { Ok(Some(seg.clone())) } else { Err(()) }
            }
            None => Ok(None),
        }
    }
}

/// What lookups derive from the segment list. Everything here is dropped when the list changes.
#[derive(Default)]
struct LookupCache {
    snapshot: Option<SegmentSnapshot>,
    index: Option<Rc<SegmentIndex>>,
    /// Lookups that walked the list since the last change.
    walks: u32,
    /// Counts list changes, so an index built across a change is not kept.
    generation: u64,
}

/// PersistResourceManagerImpl.
pub struct PersistResourceManagerImpl {
    /// Maps a CLSID to its factories (multimap).
    factories: RefCell<UnorderedMap<u32, Vec<Rc<dyn PersistResourceFactory>>>>,
    /// Maps a resource type to its CLSIDs (multimap).
    type_clsids: RefCell<UnorderedMap<u32, Vec<u32>>>,
    /// The database segments, front first.
    segments: RefCell<VecDeque<Rc<dyn PersistDBSegment>>>,
    /// The addresses of the entries of `segments`, so registering does not search the list.
    registered: RefCell<HashSet<*const ()>>,
    /// Shared snapshot and key index of `segments`.
    lookup: RefCell<LookupCache>,
    /// Front first. `AddCacheStrategy` pushes to the front; a null entry is kept.
    cache_strategies: RefCell<Vec<Option<Rc<dyn PersistCacheStrategy>>>>,
    /// Low half: the next new-resource instance (post-incremented).
    new_instance: Cell<u32>,
    /// High half of `new_instance`: the new-resource group.
    new_group: Cell<u32>,
    /// The constructor puts the basic cache strategy here (typed; see the module notes).
    basic: Rc<PersistCacheStrategyBasic>,
}

impl PersistResourceManagerImpl {
    /// Creates the manager with empty maps and an empty deque. The cache list starts with one basic cache strategy.
    pub fn new() -> Rc<Self> {
        let basic = PersistCacheStrategyBasic::new();
        let strategy: Rc<dyn PersistCacheStrategy> = basic.clone();
        Rc::new(Self {
            factories: RefCell::new(UnorderedMap::new()),
            type_clsids: RefCell::new(UnorderedMap::new()),
            segments: RefCell::new(VecDeque::new()),
            registered: RefCell::default(),
            lookup: RefCell::default(),
            cache_strategies: RefCell::new(vec![Some(strategy)]),
            // Starts the next-instance counter at 0xffff.
            new_instance: Cell::new(0xffff),
            new_group: Cell::new(0),
            basic,
        })
    }

    /// The PersistCacheStrategyBasic the ctor installed.
    pub fn basic_cache(&self) -> &Rc<PersistCacheStrategyBasic> {
        &self.basic
    }

    /// Returns the CLSID registered first for a resource type. This is the first half of the factory lookup that `find_object_factory` needs.
    pub fn factory_clsid_for_type(&self, type_id: u32) -> Option<u32> {
        self.type_clsids.borrow().get(&type_id).and_then(|v| v.first().copied())
    }

    fn segments_snapshot(&self) -> SegmentSnapshot {
        if let Some(s) = &self.lookup.borrow().snapshot {
            return s.clone();
        }
        let s: SegmentSnapshot = self.segments.borrow().iter().cloned().collect();
        self.lookup.borrow_mut().snapshot = Some(s.clone());
        s
    }

    /// Forgets everything derived from the segment list. The old values are dropped after the
    /// borrow ends: they may hold the last reference to a segment.
    fn segments_changed(&self) {
        let old = {
            let mut cache = self.lookup.borrow_mut();
            cache.generation += 1;
            cache.walks = 0;
            (cache.snapshot.take(), cache.index.take())
        };
        drop(old);
    }

    /// The index for `segments`, built once enough lookups have walked the current list.
    fn segment_index(&self, segments: &[Rc<dyn PersistDBSegment>]) -> Option<Rc<SegmentIndex>> {
        if segments.len() < INDEX_MIN_SEGMENTS {
            return None;
        }
        let generation = {
            let mut cache = self.lookup.borrow_mut();
            if let Some(index) = &cache.index {
                if index.stamp == segment_mutation_stamp() {
                    return Some(index.clone());
                }
                cache.index = None;
                cache.walks = 0;
            }
            if cache.walks < INDEX_AFTER_LOOKUPS {
                cache.walks += 1;
                return None;
            }
            cache.generation
        };
        // No borrow is held here: listing keys calls into the segments.
        let index = Rc::new(SegmentIndex::build(segments));
        let mut cache = self.lookup.borrow_mut();
        if cache.generation != generation {
            return None;
        }
        cache.index = Some(index.clone());
        Some(index)
    }

    /// The available keys of one type from the segment index, in the order walking every segment
    /// gives: what the static segments list is kept per type until the segment list or a segment
    /// changes; the dynamic segments are asked every time. `None` while there is no usable index.
    fn indexed_resource_list_for_type(&self, type_id: u32) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        let segments = self.segments_snapshot();
        let index = self.segment_index(&segments)?;
        let runs = index.runs_for_type(&segments, type_id)?;
        let filter: Rc<dyn PersistResourceKeyFilter> = PersistResourceKeyFilterByType::new(type_id);
        let list: Rc<dyn PersistResourceKeyListInterface> = PersistResourceKeyList::new();
        for (i, run) in runs.iter().enumerate() {
            run.iter().for_each(|k| {
                list.insert(k);
            });
            if let Some(&position) = index.dynamic.get(i) {
                segments[position as usize].get_resource_key_list(Some(&list), Some(&filter));
            }
        }
        Some(list)
    }

    /// Adds a resource to the cache: the first strategy in list order whose `CanCacheResource` accepts the key gets the resource through `CacheResource`, and the walk stops. Returns false if no strategy accepts it.
    pub fn add_resource_to_cache(&self, key: &PersistResourceKey, res: &Rc<dyn PersistResourceInterface>) -> bool {
        let list: Vec<_> = self.cache_strategies.borrow().clone();
        for s in &list {
            let s = s.as_ref().expect("null cIGZPersistCacheStrategy in the list (the original calls through it)");
            if s.can_cache_resource(key) {
                s.cache_resource(key, res);
                return true;
            }
        }
        false
    }

    /// Creates a new resource: finds the factory for the key, then calls its `CreateInstance` with the key's type, the requested interface id, the output and the extra arguments.
    pub fn create_new_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let Some(fac) = self.find_object_factory_2(key) else {
            return false;
        };
        fac.create_instance(key.type_id, iid, out, flags, outer)
    }

    /// Reads a resource from storage: uses the type's factory and the first segment that holds the key, then calls `ReadRecord`. Returns false when either is missing.
    pub fn create_and_serialize(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let Some(fac) = self.find_object_factory_2(key) else {
            return false;
        };
        let Some(seg) = self.find_db_segment(key) else {
            return false;
        };
        self.read_record(key, &*fac, &*seg, iid, out, flags, outer)
    }

    /// Reads one resource record: opens the record for the key in read mode, has the factory create the resource from the record, sets the key on it, queries the requested interface into the output, then closes the record.
    /// If opening fails with a record, or creation fails, the record is aborted and the result is false. If opening fails without a record, the result is false straight away.
    #[allow(clippy::too_many_arguments)]
    pub fn read_record(
        &self,
        key: &PersistResourceKey,
        fac: &dyn PersistResourceFactory,
        seg: &dyn PersistDBSegment,
        iid: u32,
        out: ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let mut rec: Option<Rc<dyn PersistDBRecord>> = seg.open_record(key, 1);
        if rec.is_some() {
            let r = rec.clone().expect("OpenRecord true sets the record");
            let mut obj = None;
            if fac.create_instance_from_record(&r, IID_IGZ_PERSIST_RESOURCE, &mut obj, flags, outer) {
                let res = obj.and_then(as_resource).expect("CreateInstance true sets a cIGZPersistResource");
                res.set_key(key);
                let ok = qi_into(&res, iid, out);
                seg.close_record(Some(&r));
                return ok;
            }
        } else if rec.is_none() {
            return false;
        }
        seg.abort_record_2(&mut rec);
        false
    }
}

impl Object for PersistResourceManagerImpl {
    // Answers the resource manager interface first, then the system service ID, then the base object.
    // The system service interface takes `&mut self`, so it is not handed out as an `Rc`: its ID
    // answers with the object itself.
    framework::interfaces! { PersistResourceManagerImpl {
        dyn crate::iface::PersistResourceManagerInterface,
        id framework::message_queue2::IID_IGZSYSTEMSERVICE => |o| Some(Rc::clone(o) as framework::DynObj),
        dyn framework::Object,
    } }
    // AddRef/Release: the `Rc` (the original's count has no last-release action and no reader).
}

impl PersistResourceManagerInterface for PersistResourceManagerImpl {
    /// Asks the cache strategies in list order, clearing the output before each. The first hit is queried to the requested interface.
    /// With no hit, or no strategy, the resource is created and read with `CreateAndSerialize`, added to the cache, and queried to the requested interface. Returns false if `CreateAndSerialize` fails.
    fn get_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let list: Vec<_> = self.cache_strategies.borrow().clone();
        for s in &list {
            let s = s.as_ref().expect("null cIGZPersistCacheStrategy in the list (the original calls through it)");
            // The original releases and clears the out before each strategy.
            let mut l56: Option<Rc<dyn PersistResourceInterface>> = None;
            if s.get_resource(key, &mut l56) {
                let res = l56.expect("cache GetResource true sets the resource");
                return qi_into(&res, iid, out);
            }
        }
        let mut obj = None;
        if !self.create_and_serialize(key, IID_IGZ_PERSIST_RESOURCE, &mut obj, flags, outer) {
            return false;
        }
        let res = obj.and_then(as_resource).expect("CreateAndSerialize true sets a cIGZPersistResource");
        self.add_resource_to_cache(key, &res);
        qi_into(&res, iid, out)
    }
    /// Creates and reads the resource with `CreateAndSerialize`, passing the extra arguments through, then queries the requested interface. Never uses the cache.
    fn get_private_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let mut obj = None;
        if !self.create_and_serialize(key, IID_IGZ_PERSIST_RESOURCE, &mut obj, flags, outer) {
            return false;
        }
        let res = obj.and_then(as_resource).expect("CreateAndSerialize true sets a cIGZPersistResource");
        qi_into(&res, iid, out)
    }
    /// Creates a new resource, sets its key, then queries the requested interface. The resource is added to the cache only if that query succeeds.
    fn get_new_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let mut obj = None;
        if !self.create_new_resource(key, IID_IGZ_PERSIST_RESOURCE, &mut obj, flags, outer) {
            return false;
        }
        let res = obj.and_then(as_resource).expect("CreateNewResource true sets a cIGZPersistResource");
        res.set_key(key);
        if !qi_into(&res, iid, out) {
            return false;
        }
        self.add_resource_to_cache(key, &res);
        true
    }
    /// Creates a new resource from a type: the key is the type, the group field and the next instance number, which is post-incremented. Both are read under the counter lock.
    /// The rest matches the key overload: create, set the key, query the interface, and add to the cache on success.
    fn get_new_resource_2(
        &self,
        type_id: u32,
        iid: u32,
        out: ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let group_id = self.new_group.get();
        let instance_id = self.new_instance.get();
        self.new_instance.set(instance_id.wrapping_add(1));
        let key = PersistResourceKey { type_id, group_id, instance_id };
        self.get_new_resource(&key, iid, out, flags, outer)
    }
    /// Sets the resource's key, then registers the resource directly.
    fn register_resource(&self, key: &PersistResourceKey, res: &Rc<dyn PersistResourceInterface>) -> bool {
        res.set_key(key);
        self.register_resource_2(Some(res))
    }
    /// Returns false for a null resource. Under the cache lock, the key is taken from the resource. A resource that is already registered returns true; otherwise the result is that of adding it to the cache.
    fn register_resource_2(&self, res: Option<&Rc<dyn PersistResourceInterface>>) -> bool {
        let Some(res) = res else { return false };
        let key = res.get_key();
        if self.has_registered_resource(&key) {
            return true;
        }
        self.add_resource_to_cache(&key, res)
    }
    /// Walks the strategies in list order. The first one that has the resource cached gets it uncached. The walk stops at the first uncache that returns true, and that result is returned.
    fn unregister_resource(&self, key: &PersistResourceKey) -> bool {
        let list: Vec<_> = self.cache_strategies.borrow().clone();
        let mut done = false;
        for s in &list {
            let s = s.as_ref().expect("null cIGZPersistCacheStrategy in the list (the original calls through it)");
            if s.has_cached_resource(key) {
                done = s.uncache_resource(key);
            }
            if done {
                break;
            }
        }
        done
    }
    /// Returns true if any strategy has the key cached, checking in list order and stopping at the first.
    fn has_registered_resource(&self, key: &PersistResourceKey) -> bool {
        let list: Vec<_> = self.cache_strategies.borrow().clone();
        for s in &list {
            let s = s.as_ref().expect("null cIGZPersistCacheStrategy in the list (the original calls through it)");
            if s.has_cached_resource(key) {
                return true;
            }
        }
        false
    }
    /// Saves a resource for a key into a segment: gets the resource through `GetResource`; returns false if that fails, otherwise calls `SaveResource` and releases the reference.
    fn save(&self, key: &PersistResourceKey, seg: &Rc<dyn PersistDBSegment>) -> bool {
        let mut obj = None;
        if !self.get_resource(key, IID_IGZ_PERSIST_RESOURCE, &mut obj, 0, None) {
            return false;
        }
        let res = obj.and_then(as_resource).expect("GetResource true sets a cIGZPersistResource");
        self.save_resource(Some(&res), key, seg)
    }
    /// Saves every key in the list to the segment, with no short circuit. Returns true only if every save succeeded, which includes the case of an empty list.
    fn save_2(&self, keys: &Rc<dyn PersistResourceKeyListInterface>, seg: &Rc<dyn PersistDBSegment>) -> bool {
        let n = keys.size();
        let mut all = true;
        let mut i = 0u32;
        while i != n {
            let key = keys.get_key(i);
            let ok = self.save(&key, seg);
            all = ok && all;
            i = i.wrapping_add(1);
        }
        all
    }
    /// Writes a resource into a segment. If the segment has no record for the resource's key, a new record is created for the given key; otherwise the existing record is opened in write mode. A failed create or open returns false.
    /// Otherwise the result is true whatever follows. The resource's factory writes it into the record. A successful write is followed by closing the record, which clears it on success. A record still open at the end is aborted.
    fn save_resource(
        &self,
        res: Option<&Rc<dyn PersistResourceInterface>>,
        key: &PersistResourceKey,
        seg: &Rc<dyn PersistDBSegment>,
    ) -> bool {
        // The original calls through the pointer without a null check.
        let res = res.expect("SaveResource(null): the original dereferences it");
        let mut rec: Option<Rc<dyn PersistDBRecord>> = if seg.test_for_record(&res.get_key()).trunc::<u8>() == 0 {
            seg.create_new_record(key)
        } else {
            seg.open_record(&res.get_key(), 3)
        };
        let opened = rec.is_some();
        let mut ok = false;
        if opened {
            ok = true;
            if let Some(fac) = self.find_object_factory(&**res) {
                let r = rec.clone().expect("the original passes the record it got (null would crash in Write)");
                let written = fac.write(res, &r);
                drop(r);
                if written && seg.close_record_2(&mut rec) {
                    rec = None;
                }
            }
        }
        if rec.is_some() {
            seg.abort_record_2(&mut rec);
        }
        ok
    }
    /// Returns true if any segment has a record for the key, checking segments in deque order and stopping at the first.
    fn test_for_key(&self, key: &PersistResourceKey) -> bool {
        self.find_db_segment(key).is_some()
    }
    /// Under the cache lock, creates a new key list filled by every cache strategy's cached-resource list in list order.
    /// Each strategy appends exactly the keys it counts, so the sum of the counts is the list's size.
    fn get_resource_list(
        &self,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        let list: Rc<dyn PersistResourceKeyListInterface> = PersistResourceKeyList::new();
        let strategies: Vec<_> = self.cache_strategies.borrow().clone();
        for s in &strategies {
            let s = s.as_ref().expect("null cIGZPersistCacheStrategy in the list (the original calls through it)");
            s.get_cached_resource_list(&list, filter);
        }
        Some(list)
    }
    /// Builds the resource list with a new type filter for the given type, then releases the filter.
    fn get_resource_list_for_type(&self, type_id: u32) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        let f: Rc<dyn PersistResourceKeyFilter> = PersistResourceKeyFilterByType::new(type_id);
        self.get_resource_list(Some(&f))
    }
    /// Creates a new key list filled by every segment's key list in deque order.
    /// Each segment appends exactly the keys it counts, so the sum of the counts is the list's size.
    fn get_available_resource_list(
        &self,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        let list: Rc<dyn PersistResourceKeyListInterface> = PersistResourceKeyList::new();
        for s in self.segments_snapshot().iter() {
            s.get_resource_key_list(Some(&list), filter);
        }
        Some(list)
    }
    /// Builds the available resource list with a new type filter for the given type.
    fn get_available_resource_list_for_type(&self, type_id: u32) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        if !framework::clock::deterministic()
            && let Some(list) = self.indexed_resource_list_for_type(type_id)
        {
            return Some(list);
        }
        let f: Rc<dyn PersistResourceKeyFilter> = PersistResourceKeyFilterByType::new(type_id);
        self.get_available_resource_list(Some(&f))
    }
    /// Registers a factory: inserts the CLSID-to-factory and type-to-CLSID entries, then returns true.
    /// A null factory is requested from COM. If COM is unavailable, returns false. Otherwise the factory is requested for the CLSID; that result is ignored, and the call returns false if the factory is still null.
    /// The given factory is kept by cloning its `Rc`.
    fn register_object_factory(
        &self,
        clsid: u32,
        type_id: u32,
        factory: Option<&Rc<dyn PersistResourceFactory>>,
    ) -> bool {
        let f = match factory {
            Some(f) => f.clone(),
            None => match gzcom_factory(clsid) {
                Some(f) => f,
                None => return false,
            },
        };
        self.factories.borrow_mut().get_or_insert_with(clsid, Vec::new).push(f);
        self.type_clsids.borrow_mut().get_or_insert_with(type_id, Vec::new).push(clsid);
        true
    }
    /// Removes every factory registered under the CLSID, first registered first, until none remain. Returns true if there was at least one. The type-to-CLSID entries are left in place.
    fn unregister_object_factory(&self, clsid: u32) -> bool {
        let removed = self.factories.borrow_mut().remove(&clsid);
        match removed {
            Some(v) => {
                // Vec drops front to back: the Releases in the original's find order.
                drop(v);
                true
            }
            None => false,
        }
    }
    /// Finds the factory for a resource by its type.
    fn find_object_factory(&self, res: &dyn PersistResourceInterface) -> Option<Rc<dyn PersistResourceFactory>> {
        self.find_object_factory_3(res.get_type())
    }
    /// Finds the factory for a key by its type.
    fn find_object_factory_2(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistResourceFactory>> {
        self.find_object_factory_3(key.type_id)
    }
    /// Finds the factory for a type: the first CLSID registered for the type, then the factory registered under that CLSID.
    fn find_object_factory_3(&self, type_id: u32) -> Option<Rc<dyn PersistResourceFactory>> {
        let clsid = self.type_clsids.borrow().get(&type_id).and_then(|v| v.first().copied())?;
        self.factories.borrow().get(&clsid).and_then(|v| v.first().cloned())
    }
    /// Returns the number of factories in the factory map.
    fn get_factory_count(&self) -> u32 {
        self.factories.borrow().values().map(|v| v.len().trunc::<u32>()).sum()
    }
    /// Under the factory map's lock, returns the i-th node in the map's node list (libc++ iteration order: equal CLSIDs are adjacent, first registered first), without taking a reference. Returns None when i is at or past the size.
    /// Node order matches the expected ordering as long as no CLSID is registered twice. With duplicates, bucket rehash points may differ, since only one bucket entry is kept per CLSID.
    fn get_factory_by_index(&self, i: u32) -> Option<Rc<dyn PersistResourceFactory>> {
        if self.get_factory_count() <= i {
            return None;
        }
        self.factories.borrow().values().flat_map(|v| v.iter()).nth(i as usize).cloned()
    }
    /// Delegates to the front-registration path, so the most recently registered segment is answered first.
    fn register_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
        self.register_db_segment_front(seg)
    }
    /// Takes a reference to the segment and removes any existing entry for it first, so re-registering moves it. Then pushes it to the front and returns true.
    fn register_db_segment_front(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
        let held = seg.clone();
        self.unregister_db_segment(seg);
        self.registered.borrow_mut().insert(address(seg));
        self.segments.borrow_mut().push_front(held);
        self.segments_changed();
        self.basic.release_retained();
        true
    }
    /// Same as the front variant, but pushes the segment to the back.
    fn register_db_segment_back(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
        let held = seg.clone();
        self.unregister_db_segment(seg);
        self.registered.borrow_mut().insert(address(seg));
        self.segments.borrow_mut().push_back(held);
        self.segments_changed();
        self.basic.release_retained();
        true
    }
    /// Removes the first entry that is this segment (pointer identity), releasing it, and returns true. Returns false if the segment is not in the list.
    fn unregister_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
        if !self.registered.borrow_mut().remove(&address(seg)) {
            return false;
        }
        let pos = self.segments.borrow().iter().position(|s| same(s, seg));
        match pos {
            Some(i) => {
                let removed = framework::libcxx::deque_erase(&mut self.segments.borrow_mut(), i);
                self.segments_changed();
                drop(removed);
                self.basic.release_retained();
                true
            }
            None => false,
        }
    }
    /// Returns whether the segment is in the list.
    fn test_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
        self.registered.borrow().contains(&address(seg))
    }
    /// The first segment (in list order) whose record test accepts the key.
    fn find_db_segment(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
        let segments = self.segments_snapshot();
        if !framework::clock::deterministic()
            && let Some(index) = self.segment_index(&segments)
        {
            match index.find(&segments, key) {
                Ok(found) => return found,
                Err(()) => self.segments_changed(),
            }
        }
        segments.iter().find(|s| holds(s, key)).cloned()
    }
    /// The first segment whose ID matches.
    fn find_db_segment_2(&self, segment_id: u32) -> Option<Rc<dyn PersistDBSegment>> {
        self.segments_snapshot().iter().find(|s| s.get_segment_id() == segment_id).cloned()
    }
    /// Returns the number of segments.
    fn get_segment_count(&self) -> u32 {
        self.segments.borrow().len().trunc::<u32>()
    }
    /// Returns the segment at index i without taking a reference, or None if i is past the end.
    fn get_segment_by_index(&self, i: u32) -> Option<Rc<dyn PersistDBSegment>> {
        self.segments.borrow().get(i as usize).cloned()
    }
    /// Returns the number of segments. If an output vector is given and *count is nonzero, *count is set to 0, and the first min(*count, size) segments are copied to out in list order, each with a new reference. No lock is taken.
    /// The vector stands in for an array: an index past its length is pushed, and one inside it is overwritten.
    fn enumerate_db_segments(&self, out: Option<&mut Vec<Rc<dyn PersistDBSegment>>>, count: &mut u32) -> u32 {
        let segs = self.segments_snapshot();
        let size = segs.len().trunc::<u32>();
        let Some(out) = out else { return size };
        if *count == 0 {
            return size;
        }
        let n = (*count).min(size);
        *count = 0;
        while *count < n {
            let i = *count as usize;
            let s = segs[i].clone();
            if i < out.len() {
                out[i] = s;
            } else {
                out.push(s);
            }
            *count += 1;
        }
        size
    }
    /// Calls the callback on each segment in list order, stopping at the first false. No lock is taken.
    /// Always returns 0.
    fn enumerate_db_segments_2(&self, f: &mut dyn FnMut(&Rc<dyn PersistDBSegment>) -> bool) -> u32 {
        for s in self.segments_snapshot().iter() {
            if !f(s) {
                break;
            }
        }
        0
    }
    /// Finds the segment for the key directly and returns false if none is found. Otherwise opens the record through that segment with mode write * 2 + 1, truncated to its low byte, then releases the segment.
    fn open_db_record(&self, key: &PersistResourceKey, out: &mut Option<Rc<dyn PersistDBRecord>>, write: bool) -> bool {
        let Some(seg) = self.find_db_segment(key) else {
            return false;
        };
        *out = seg.open_record(key, (u32::from(write) << 1) + 1);
        out.is_some()
    }
    /// Calls the record's Close and then releases the record, returning Close's result. The record is taken out of *rec, so *rec is left as None.
    fn close_db_record(&self, _key: &PersistResourceKey, rec: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        let r = rec.take().expect("CloseDBRecord(null record): the original calls through it");
        let ok = r.close();
        drop(r);
        ok
    }
    /// Returns false if the strategy is already in the list. Otherwise pushes it to the front (a None is pushed too) and returns true.
    fn add_cache_strategy(&self, s: Option<&Rc<dyn PersistCacheStrategy>>) -> bool {
        let mut list = self.cache_strategies.borrow_mut();
        if list.iter().any(|x| same_opt(x.as_ref(), s)) {
            return false;
        }
        list.insert(0, s.cloned());
        true
    }
    /// Removes the first matching entry and returns true.
    fn remove_cache_strategy(&self, s: Option<&Rc<dyn PersistCacheStrategy>>) -> bool {
        let mut list = self.cache_strategies.borrow_mut();
        match list.iter().position(|x| same_opt(x.as_ref(), s)) {
            Some(i) => {
                let removed = list.remove(i);
                drop(list);
                drop(removed);
                true
            }
            None => false,
        }
    }
    /// Under the strategies lock, returns true if any strategy reports garbage collection as active. Every strategy is queried in list order, with no short-circuit.
    fn is_garbage_collection_active(&self) -> bool {
        let list: Vec<_> = self.cache_strategies.borrow().clone();
        let mut any = false;
        for s in &list {
            let s = s.as_ref().expect("null cIGZPersistCacheStrategy in the list (the original calls through it)");
            any |= s.is_garbage_collection_active();
        }
        any
    }
    /// Under the strategies lock, sets garbage collection active or inactive on every strategy in list order. Always returns false.
    fn set_garbage_collection_active(&self, on: bool) -> bool {
        let list: Vec<_> = self.cache_strategies.borrow().clone();
        for s in &list {
            let s = s.as_ref().expect("null cIGZPersistCacheStrategy in the list (the original calls through it)");
            s.set_garbage_collection_active(on);
        }
        false
    }
    /// Under the lock, calls force-garbage-collection on every cache strategy in list order and ORs the results. Every strategy is called, with no short-circuit.
    fn force_garbage_collection(&self) -> bool {
        let list: Vec<_> = self.cache_strategies.borrow().clone();
        let mut any = false;
        for s in &list {
            let s = s.as_ref().expect("null cIGZPersistCacheStrategy in the list (the original calls through it)");
            any |= s.force_garbage_collection();
        }
        any
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_lifecycle;
