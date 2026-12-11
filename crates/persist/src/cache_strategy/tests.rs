//! The basic cache strategy is consulted by the resource manager's cache path: `GetResource` asks the strategies before creating and serializing a resource, while the private-resource lookup never consults them.

use std::cell::Cell;
use std::ffi::c_void;
use std::rc::Rc;

use super::*;
use crate::binary_resource::PersistBinaryResource;
use crate::iface::FakePersistDBSegment;
use crate::resource_manager::PersistResourceManagerImpl;
use framework::DynObj;
use framework::Object;
use framework::object::RoleLookup as _;

const TYPE: u32 = 0x1234_5678;

fn key(i: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: TYPE, group_id: 7, instance_id: i }
}

fn resource() -> Rc<dyn PersistResourceInterface> {
    PersistBinaryResource::new()
}

/// Serializes the tests that flip the process-wide deterministic switch.
static DET_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn with_mode<R>(deterministic: bool, f: impl FnOnce() -> R) -> R {
    let _g = DET_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let was = framework::clock::deterministic();
    framework::clock::set_deterministic(deterministic);
    let r = f();
    framework::clock::set_deterministic(was);
    r
}

/// A record handed out by [`CountingSegment`].
struct TestRecord {
    key: PersistResourceKey,
}
impl Object for TestRecord {
    framework::interfaces! { TestRecord { dyn PersistDBRecord, dyn Object } }
}
impl PersistDBRecord for TestRecord {
    fn get_key(&self) -> PersistResourceKey {
        self.key
    }
    fn close(&self) -> bool {
        true
    }
}

/// A segment with every key of type [`TYPE`]; `opens` counts `OpenRecord` (the disk reads).
#[derive(Default)]
struct CountingSegment {
    opens: Cell<u32>,
}
impl Object for CountingSegment {
    framework::interfaces! { CountingSegment { dyn PersistDBSegment, dyn Object } }
}
impl FakePersistDBSegment for CountingSegment {
    fn test_for_record(&self, key: &PersistResourceKey) -> u32 {
        u32::from(key.type_id == TYPE)
    }
    fn open_record(&self, key: &PersistResourceKey, _a2: u32) -> Option<Rc<dyn PersistDBRecord>> {
        self.opens.set(self.opens.get() + 1);
        Some(Rc::new(TestRecord { key: *key }))
    }
    fn close_record(&self, _a0: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        1
    }
    fn read_record(&self, _a0: &PersistResourceKey, _a1: *mut c_void, _a2: &mut u32) -> u32 {
        unreachable!()
    }
}

/// A factory of [`PersistBinaryResource`]s; `parses` counts `CreateInstance(record)`.
#[derive(Default)]
struct CountingFactory {
    parses: Cell<u32>,
}
impl Object for CountingFactory {
    framework::interfaces! { CountingFactory { dyn PersistResourceFactory, dyn Object } }
}
impl PersistResourceFactory for CountingFactory {
    fn create_instance(
        &self,
        _type_id: u32,
        iid: u32,
        out: &mut Option<DynObj>,
        _a3: u32,
        _outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        *out = PersistBinaryResource::new().by_id(iid);
        out.is_some()
    }
    fn create_instance_from_record(
        &self,
        _rec: &Rc<dyn PersistDBRecord>,
        iid: u32,
        out: &mut Option<DynObj>,
        _a3: u32,
        _outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        self.parses.set(self.parses.get() + 1);
        *out = PersistBinaryResource::new().by_id(iid);
        out.is_some()
    }
    fn read(&self, _res: &Rc<dyn PersistResourceInterface>, _rec: &Rc<dyn PersistDBRecord>) -> bool {
        unreachable!()
    }
    fn write(&self, _res: &Rc<dyn PersistResourceInterface>, _rec: &Rc<dyn PersistDBRecord>) -> bool {
        unreachable!()
    }
}

struct Setup {
    rm: Rc<PersistResourceManagerImpl>,
    seg: Rc<CountingSegment>,
    factory: Rc<CountingFactory>,
}

fn setup() -> Setup {
    let rm = PersistResourceManagerImpl::new();
    let seg = Rc::new(CountingSegment::default());
    let fac = Rc::new(CountingFactory::default());
    let seg_face: Rc<dyn PersistDBSegment> = seg.clone();
    let fac_face: Rc<dyn PersistResourceFactory> = fac.clone();
    assert!(rm.register_db_segment(&seg_face));
    assert!(rm.register_object_factory(0xabcd, TYPE, Some(&fac_face)));
    Setup { rm, seg, factory: fac }
}

fn get(rm: &PersistResourceManagerImpl, k: &PersistResourceKey) -> Rc<dyn PersistResourceInterface> {
    let mut out = None;
    assert!(rm.get_resource(k, IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    out.and_then(|f| f.role::<dyn PersistResourceInterface>()).unwrap()
}

fn get_private(rm: &PersistResourceManagerImpl, k: &PersistResourceKey) -> Rc<dyn PersistResourceInterface> {
    let mut out = None;
    assert!(rm.get_private_resource(k, IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    out.and_then(|f| f.role::<dyn PersistResourceInterface>()).unwrap()
}

fn same(a: &Rc<dyn PersistResourceInterface>, b: &Rc<dyn PersistResourceInterface>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

/// The constructor registers one basic cache strategy, so a second get of a key returns the cached object without reopening the record or parsing it again.
#[test]
fn get_resource_hits_the_ctor_cache() {
    let s = setup();
    let a = get(&s.rm, &key(1));
    let b = get(&s.rm, &key(1));
    assert!(same(&a, &b));
    assert_eq!((s.seg.opens.get(), s.factory.parses.get()), (1, 1));
    assert!(s.rm.has_registered_resource(&key(1)));
    // Caching a resource sets its key.
    assert_eq!(a.get_key(), key(1));
}

/// A private-resource get always reads from the segment and never enters the cache.
#[test]
fn private_resource_is_independent() {
    let s = setup();
    let shared = get(&s.rm, &key(2));
    let p1 = get_private(&s.rm, &key(2));
    let p2 = get_private(&s.rm, &key(2));
    assert!(!same(&shared, &p1) && !same(&p1, &p2));
    assert_eq!((s.seg.opens.get(), s.factory.parses.get()), (3, 3));
    assert!(same(&get(&s.rm, &key(2)), &shared));
    assert_eq!(s.rm.basic_cache().len(), 1);
}

/// Unregistering a resource uncaches it, so the next get reads and parses it again.
#[test]
fn unregister_resource_drops_the_entry() {
    let s = setup();
    let a = get(&s.rm, &key(3));
    assert!(s.rm.unregister_resource(&key(3)));
    assert!(!s.rm.unregister_resource(&key(3)));
    let b = get(&s.rm, &key(3));
    assert!(!same(&a, &b));
    assert_eq!(s.seg.opens.get(), 2);
}

/// Deterministic mode garbage-collects: every resource held only by the cache is released, and referenced resources stay. The forced collection reports true when a pass collected something.
#[test]
fn deterministic_gc_is_the_originals() {
    with_mode(true, || {
        let s = setup();
        let held = get(&s.rm, &key(10));
        drop(get(&s.rm, &key(11)));
        drop(get(&s.rm, &key(12)));
        assert_eq!(s.rm.basic_cache().len(), 3);
        assert!(s.rm.force_garbage_collection());
        assert_eq!(s.rm.basic_cache().len(), 1);
        assert!(s.rm.has_registered_resource(&key(10)));
        assert!(!s.rm.force_garbage_collection());
        assert!(same(&get(&s.rm, &key(10)), &held));
    });
}

/// Live play keeps the N most recently used unreferenced resources through a GC (LRU), so a
/// re-request is a hit; the older ones are released.
#[test]
fn live_gc_keeps_the_most_recent_unreferenced() {
    with_mode(false, || {
        let s = setup();
        s.rm.basic_cache().set_live_retained_entries(2);
        for i in 20..25 {
            drop(get(&s.rm, &key(i)));
        }
        // Touch 20 so it is among the newest.
        drop(get(&s.rm, &key(20)));
        assert!(s.rm.force_garbage_collection());
        assert_eq!(s.rm.basic_cache().len(), 2);
        assert!(s.rm.has_registered_resource(&key(20)) && s.rm.has_registered_resource(&key(24)));
        let opens = s.seg.opens.get();
        drop(get(&s.rm, &key(24)));
        assert_eq!(s.seg.opens.get(), opens);
        // Nothing left over the limit: no further collection.
        assert!(!s.rm.force_garbage_collection());
    });
}

/// Live retention never outlives a segment-list change: what only it kept is released.
#[test]
fn segment_change_releases_the_live_retention() {
    with_mode(false, || {
        let s = setup();
        let held = get(&s.rm, &key(30));
        drop(get(&s.rm, &key(31)));
        assert!(!s.rm.force_garbage_collection());
        assert_eq!(s.rm.basic_cache().len(), 2);
        let other: Rc<dyn PersistDBSegment> = Rc::new(CountingSegment::default());
        assert!(s.rm.register_db_segment(&other));
        assert_eq!(s.rm.basic_cache().len(), 1);
        assert!(same(&get(&s.rm, &key(30)), &held));
    });
}

/// While the cache is empty, as it is during boot, registering segments never scans it; once a
/// resource is cached, a registration scans and releases what only the live retention kept.
#[test]
fn registration_skips_the_cache_scan_while_the_cache_is_empty() {
    with_mode(false, || {
        let s = setup();
        let cache = s.rm.basic_cache().clone();
        let scans = cache.scans();
        for _ in 0..200 {
            let seg: Rc<dyn PersistDBSegment> = Rc::new(CountingSegment::default());
            assert!(s.rm.register_db_segment_back(&seg));
        }
        assert_eq!(cache.scans(), scans, "an empty cache is not scanned");

        drop(get(&s.rm, &key(40)));
        assert_eq!(cache.len(), 1);
        let seg: Rc<dyn PersistDBSegment> = Rc::new(CountingSegment::default());
        assert!(s.rm.register_db_segment(&seg));
        assert_eq!(cache.scans(), scans + 1, "a non-empty cache is scanned");
        assert_eq!(cache.len(), 0, "and what only the retention kept is released");
    });
}

/// Flushing the cache releases everything, referenced or not. Shutdown flushes the cache too.
#[test]
fn flush_and_shutdown_empty_the_map() {
    let c = PersistCacheStrategyBasic::new();
    let r = resource();
    assert!(c.cache_resource(&key(1), &r));
    assert!(c.cache_resource(&key(2), &resource()));
    c.flush_cache();
    assert!(c.is_empty());
    assert_eq!(Rc::strong_count(&r), 1);
    assert!(c.cache_resource(&key(1), &r));
    assert!(!c.shutdown());
    assert!(c.is_empty());
}

/// Caching keeps the first resource stored for a key. Whether a resource is cacheable is decided by the key filter. The cached-resource list is ordered by instance, group, then type.
#[test]
fn cache_resource_filter_and_list_order() {
    let c = PersistCacheStrategyBasic::new();
    let first = resource();
    assert!(c.cache_resource(&key(5), &first));
    assert!(!c.cache_resource(&key(5), &resource()));
    let mut out = None;
    assert!(c.get_resource(&key(5), &mut out));
    assert!(same(&out.unwrap(), &first));
    let k2 = PersistResourceKey { type_id: 1, group_id: 9, instance_id: 3 };
    assert!(c.cache_resource(&k2, &resource()));
    let list: Rc<dyn PersistResourceKeyListInterface> = PersistResourceKeyList::new();
    assert_eq!(c.get_cached_resource_list(&list, None), 2);
    assert_eq!((list.get_key(0), list.get_key(1)), (k2, key(5)));
    let list: Rc<dyn PersistResourceKeyListInterface> = PersistResourceKeyList::new();
    assert_eq!(c.get_cached_resource_list_for_type(&list, TYPE), 1);

    assert!(c.can_cache_resource(&k2));
    let f: Rc<dyn PersistResourceKeyFilter> = crate::resource_manager::PersistResourceKeyFilterByType::new(TYPE);
    c.set_key_filter(Some(&f));
    assert!(!c.can_cache_resource(&k2));
    assert!(c.can_cache_resource(&key(9)));
}

/// On idle, nothing happens while garbage collection is inactive, which is the initial state. When it is active, the call made after the counter reaches 128 runs a collection.
#[test]
fn on_idle_collects_every_129_calls_when_active() {
    with_mode(true, || {
        let c = PersistCacheStrategyBasic::new();
        assert!(c.cache_resource(&key(1), &resource()));
        for _ in 0..200 {
            assert!(c.on_idle(0));
        }
        assert_eq!(c.len(), 1);
        assert!(!c.set_garbage_collection_active(true));
        assert!(c.is_garbage_collection_active());
        for _ in 0..128 {
            c.on_idle(0);
        }
        assert_eq!(c.len(), 1);
        c.on_idle(0);
        assert!(c.is_empty());
    });
}

/// Interface queries return 0x6bb923e4 first, then 1.
#[test]
fn faces() {
    assert_eq!(PersistCacheStrategyBasic::interface_ids(), &[IID_IGZ_PERSIST_CACHE_STRATEGY, 1]);
    let c = PersistCacheStrategyBasic::new();
    assert!(c.role::<dyn PersistCacheStrategy>().is_some());
}
