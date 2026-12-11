//! Resource lifecycle through the manager: read from a segment, serve from the cache, create new
//! resources, register/unregister, save back (create or reopen the record), segment precedence,
//! factory registry, cache strategies and garbage collection, and how each failure is reported.

use super::*;
use crate::binary_resource::PersistBinaryResource;
use crate::iface::FakePersistDBSegment;

/// The binary resource type: the probe factory creates binary resources for it.
const T: u32 = 0xca63_e2a3;
const CLSID: u32 = 0x1234_5678;

fn key(instance_id: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: T, group_id: 7, instance_id }
}

/// A factory that creates binary resources and counts every call; reads and writes can be made to fail.
#[derive(Default)]
struct ProbeFactory {
    creates: Cell<u32>,
    reads: Cell<u32>,
    writes: Cell<u32>,
    fail_read: Cell<bool>,
    fail_write: Cell<bool>,
}

impl Object for ProbeFactory {
    framework::interfaces! { ProbeFactory { dyn PersistResourceFactory, dyn Object } }
}

fn new_binary(iid: u32, out: &mut Option<DynObj>) -> bool {
    *out = PersistBinaryResource::new().by_id(iid);
    out.is_some()
}

impl PersistResourceFactory for ProbeFactory {
    fn create_instance(
        &self,
        _type_id: u32,
        iid: u32,
        out: &mut Option<DynObj>,
        _flags: u32,
        _outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        self.creates.set(self.creates.get() + 1);
        new_binary(iid, out)
    }
    fn create_instance_from_record(
        &self,
        _rec: &Rc<dyn PersistDBRecord>,
        iid: u32,
        out: &mut Option<DynObj>,
        _flags: u32,
        _outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        self.reads.set(self.reads.get() + 1);
        !self.fail_read.get() && new_binary(iid, out)
    }
    fn read(&self, _res: &Rc<dyn PersistResourceInterface>, _rec: &Rc<dyn PersistDBRecord>) -> bool {
        true
    }
    fn write(&self, _res: &Rc<dyn PersistResourceInterface>, _rec: &Rc<dyn PersistDBRecord>) -> bool {
        self.writes.set(self.writes.get() + 1);
        !self.fail_write.get()
    }
}

/// A record handle that counts how often it is closed directly.
struct ProbeRecord {
    key: PersistResourceKey,
    closes: Cell<u32>,
}

impl Object for ProbeRecord {
    framework::interfaces! { ProbeRecord { dyn PersistDBRecord, dyn Object } }
}

impl PersistDBRecord for ProbeRecord {
    fn get_key(&self) -> PersistResourceKey {
        self.key
    }
    fn close(&self) -> bool {
        self.closes.set(self.closes.get() + 1);
        true
    }
}

/// A segment holding a key set; it logs opens (with their mode), creates, closes and aborts, and can
/// refuse to open, create or close.
#[derive(Default)]
struct ProbeSegment {
    id: u32,
    keys: RefCell<Vec<PersistResourceKey>>,
    refuse_open: Cell<bool>,
    refuse_create: Cell<bool>,
    refuse_close: Cell<bool>,
    opens: RefCell<Vec<(PersistResourceKey, u32)>>,
    creates: RefCell<Vec<PersistResourceKey>>,
    records: RefCell<Vec<Rc<ProbeRecord>>>,
    closes: Cell<u32>,
    aborts: Cell<u32>,
}

impl ProbeSegment {
    fn new(id: u32, keys: &[PersistResourceKey]) -> Rc<Self> {
        Rc::new(Self { id, keys: RefCell::new(keys.to_vec()), ..Self::default() })
    }

    fn record(&self, key: &PersistResourceKey) -> Rc<dyn PersistDBRecord> {
        let r = Rc::new(ProbeRecord { key: *key, closes: Cell::new(0) });
        self.records.borrow_mut().push(r.clone());
        r
    }
}

impl Object for ProbeSegment {
    framework::interfaces! { ProbeSegment { dyn PersistDBSegment, dyn Object } }
}

impl FakePersistDBSegment for ProbeSegment {
    fn is_open(&self) -> bool {
        true
    }
    fn get_segment_id(&self) -> u32 {
        self.id
    }
    fn for_each_static_key(&self, _f: &mut dyn FnMut(PersistResourceKey)) -> bool {
        false
    }
    fn test_for_record(&self, key: &PersistResourceKey) -> u32 {
        u32::from(self.keys.borrow().contains(key))
    }
    fn open_record(&self, key: &PersistResourceKey, mode: u32) -> Option<Rc<dyn PersistDBRecord>> {
        self.opens.borrow_mut().push((*key, mode));
        if self.refuse_open.get() || !self.keys.borrow().contains(key) {
            return None;
        }
        Some(self.record(key))
    }
    fn create_new_record(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>> {
        self.creates.borrow_mut().push(*key);
        if self.refuse_create.get() {
            return None;
        }
        self.keys.borrow_mut().push(*key);
        Some(self.record(key))
    }
    fn close_record(&self, rec: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        self.closes.set(self.closes.get() + 1);
        u32::from(rec.is_some())
    }
    fn close_record_2(&self, rec: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        if self.refuse_close.get() {
            return false;
        }
        self.closes.set(self.closes.get() + 1);
        *rec = None;
        true
    }
    fn abort_record_2(&self, rec: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        self.aborts.set(self.aborts.get() + 1);
        *rec = None;
        true
    }
}

fn seg(s: &Rc<ProbeSegment>) -> Rc<dyn PersistDBSegment> {
    s.clone()
}

fn resource(out: Option<DynObj>) -> Rc<dyn PersistResourceInterface> {
    out.and_then(as_resource).expect("a resource was handed out")
}

/// A manager with the probe factory registered for `T` and one segment holding `keys`.
fn setup(keys: &[PersistResourceKey]) -> (Rc<PersistResourceManagerImpl>, Rc<ProbeFactory>, Rc<ProbeSegment>) {
    let m = PersistResourceManagerImpl::new();
    let f = Rc::new(ProbeFactory::default());
    let fac: Rc<dyn PersistResourceFactory> = f.clone();
    assert!(m.register_object_factory(CLSID, T, Some(&fac)));
    let s = ProbeSegment::new(1, keys);
    assert!(m.register_db_segment(&seg(&s)));
    (m, f, s)
}

/// The first request reads the record (opened read-only, then closed) and caches the resource; the
/// second is served from the cache without touching the segment or the factory.
#[test]
fn get_resource_reads_once_then_serves_the_cache() {
    let (m, f, s) = setup(&[key(1)]);
    let mut out = None;
    assert!(m.get_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    let first = resource(out);
    assert_eq!(first.get_key(), key(1), "the reader sets the key");
    assert_eq!((f.reads.get(), s.opens.borrow().clone(), s.closes.get(), s.aborts.get()), (1, vec![(key(1), 1)], 1, 0));
    assert!(m.has_registered_resource(&key(1)));

    let mut out = None;
    assert!(m.get_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert!(same(&resource(out), &first), "the cached object itself");
    assert_eq!((f.reads.get(), s.opens.borrow().len()), (1, 1));
}

/// With no factory for the type, or no segment holding the key, nothing is read or cached.
#[test]
fn get_resource_without_factory_or_record_fails() {
    let (m, f, s) = setup(&[key(1)]);
    let mut out = None;
    assert!(!m.get_resource(&key(2), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert!(out.is_none());
    let other_type = PersistResourceKey { type_id: 0x55, group_id: 7, instance_id: 1 };
    s.keys.borrow_mut().push(other_type);
    assert!(!m.get_resource(&other_type, IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert!(out.is_none());
    assert_eq!((f.reads.get(), s.opens.borrow().len()), (0, 0));
    assert!(!m.has_registered_resource(&key(2)) && !m.has_registered_resource(&other_type));
}

/// A record the factory cannot read is aborted (not closed) and nothing is cached.
#[test]
fn failed_read_aborts_the_record() {
    let (m, f, s) = setup(&[key(1)]);
    f.fail_read.set(true);
    let mut out = None;
    assert!(!m.get_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert!(out.is_none());
    assert_eq!((s.closes.get(), s.aborts.get()), (0, 1));
    assert!(!m.has_registered_resource(&key(1)));
}

/// A segment that lists the key but cannot open its record fails the read without an abort.
#[test]
fn record_that_will_not_open_fails_without_abort() {
    let (m, f, s) = setup(&[key(1)]);
    s.refuse_open.set(true);
    let mut out = None;
    assert!(!m.get_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert_eq!((f.reads.get(), s.closes.get(), s.aborts.get()), (0, 0, 0));
}

/// A resource read for an interface it does not answer is still cached (the cache is filled before
/// the interface query); the caller gets nothing.
#[test]
fn unanswered_interface_still_caches_the_read() {
    let (m, f, _s) = setup(&[key(1)]);
    let mut out = None;
    assert!(!m.get_resource(&key(1), 0xDEAD_BEEF, &mut out, 0, None));
    assert!(out.is_none());
    assert!(m.has_registered_resource(&key(1)));
    assert!(m.get_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert_eq!(f.reads.get(), 1);
}

/// Private reads go to the segment every time and never touch the cache.
#[test]
fn private_resource_bypasses_the_cache() {
    let (m, f, _s) = setup(&[key(1)]);
    let (mut a, mut b) = (None, None);
    assert!(m.get_private_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut a, 0, None));
    assert!(m.get_private_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut b, 0, None));
    assert!(!same(&resource(a), &resource(b)));
    assert_eq!(f.reads.get(), 2);
    assert!(!m.has_registered_resource(&key(1)));
}

/// A new resource gets its key and is cached; one created for an interface it does not answer is
/// neither handed out nor cached.
#[test]
fn new_resources_are_keyed_and_cached() {
    let (m, f, _s) = setup(&[]);
    let mut out = None;
    assert!(m.get_new_resource(&key(5), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert_eq!(resource(out).get_key(), key(5));
    assert!(m.has_registered_resource(&key(5)));

    let mut out = None;
    assert!(!m.get_new_resource(&key(6), 0xDEAD_BEEF, &mut out, 0, None));
    assert!(out.is_none());
    assert!(!m.has_registered_resource(&key(6)));
    assert_eq!(f.creates.get(), 2);
}

/// New resources by type take instance numbers from 0xffff upward in group 0; a request that fails
/// (no factory for its type) still uses up its number.
#[test]
fn new_resources_by_type_number_from_ffff() {
    let (m, _f, _s) = setup(&[]);
    let mut got = Vec::new();
    for _ in 0..3 {
        let mut out = None;
        assert!(m.get_new_resource_2(T, IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
        got.push(resource(out).get_key());
    }
    let ids: Vec<_> = got.iter().map(|k| (k.type_id, k.group_id, k.instance_id)).collect();
    assert_eq!(ids, [(T, 0, 0xffff), (T, 0, 0x1_0000), (T, 0, 0x1_0001)]);
    let mut out = None;
    assert!(!m.get_new_resource_2(0x55, IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert!(m.get_new_resource_2(T, IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert_eq!(resource(out).get_instance(), 0x1_0003);
}

/// Registering puts a resource in the cache under its key (twice is still true); reads are then
/// served from it; unregistering removes it once.
#[test]
fn register_and_unregister_resource() {
    let (m, f, _s) = setup(&[key(1)]);
    let r: Rc<dyn PersistResourceInterface> = PersistBinaryResource::new();
    assert!(m.register_resource(&key(1), &r));
    assert_eq!(r.get_key(), key(1));
    assert!(m.register_resource(&key(1), &r), "already registered");
    assert!(!m.register_resource_2(None));
    let mut out = None;
    assert!(m.get_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert!(same(&resource(out), &r));
    assert_eq!(f.reads.get(), 0);
    assert!(m.unregister_resource(&key(1)));
    assert!(!m.unregister_resource(&key(1)));
    assert!(!m.has_registered_resource(&key(1)));
}

/// Saving a resource whose key the segment lacks creates the record; saving again reopens it for
/// writing. Each save writes through the factory and closes the record.
#[test]
fn save_creates_then_reopens_for_write() {
    let (m, f, s) = setup(&[]);
    let r: Rc<dyn PersistResourceInterface> = PersistBinaryResource::new();
    assert!(m.register_resource(&key(1), &r));
    assert!(m.save(&key(1), &seg(&s)));
    assert_eq!(s.creates.borrow().clone(), [key(1)]);
    assert!(s.opens.borrow().is_empty());
    assert!(m.save(&key(1), &seg(&s)));
    assert_eq!(s.opens.borrow().clone(), [(key(1), 3)]);
    assert_eq!((f.writes.get(), s.closes.get(), s.aborts.get()), (2, 2, 0));
}

/// Save failures: a failed write or a refused close aborts the record but the save still reports
/// true; a resource type with no factory aborts too; a refused create reports false; an unknown
/// key reports false before any record is touched.
#[test]
fn save_failures() {
    let (m, f, s) = setup(&[]);
    let r: Rc<dyn PersistResourceInterface> = PersistBinaryResource::new();
    assert!(m.register_resource(&key(1), &r));

    f.fail_write.set(true);
    assert!(m.save(&key(1), &seg(&s)));
    assert_eq!((s.closes.get(), s.aborts.get()), (0, 1));
    f.fail_write.set(false);

    s.refuse_close.set(true);
    assert!(m.save(&key(1), &seg(&s)));
    assert_eq!((s.closes.get(), s.aborts.get()), (0, 2));
    s.refuse_close.set(false);

    let stray: Rc<dyn PersistResourceInterface> = PersistBinaryResource::new();
    stray.set_key(&PersistResourceKey { type_id: 0x55, group_id: 0, instance_id: 0 });
    assert!(m.save_resource(Some(&stray), &stray.get_key(), &seg(&s)));
    assert_eq!(s.aborts.get(), 3);

    let fresh = ProbeSegment::new(9, &[]);
    fresh.refuse_create.set(true);
    let writes = f.writes.get();
    assert!(!m.save(&key(1), &seg(&fresh)));
    assert_eq!((f.writes.get(), fresh.aborts.get()), (writes, 0));

    assert!(!m.save(&key(42), &seg(&s)));
    assert!(!s.creates.borrow().contains(&key(42)));
}

/// Saving a key list saves every key without stopping at a failure; the result is true only if all
/// succeeded (an empty list included).
#[test]
fn save_list_does_not_short_circuit() {
    let (m, f, s) = setup(&[]);
    for i in [1, 3] {
        let r: Rc<dyn PersistResourceInterface> = PersistBinaryResource::new();
        assert!(m.register_resource(&key(i), &r));
    }
    let list = PersistResourceKeyList::new();
    for i in [1, 2, 3] {
        list.insert(&key(i));
    }
    let list: Rc<dyn PersistResourceKeyListInterface> = list;
    assert!(!m.save_2(&list, &seg(&s)));
    assert_eq!(f.writes.get(), 2, "key 3 is saved after key 2 failed");
    let empty: Rc<dyn PersistResourceKeyListInterface> = PersistResourceKeyList::new();
    assert!(m.save_2(&empty, &seg(&s)));
}

/// Lookups answer the first segment in list order: front registration goes first, back
/// registration last, re-registering moves a segment, unregistering removes it once.
#[test]
fn segment_precedence() {
    let m = PersistResourceManagerImpl::new();
    let a = ProbeSegment::new(1, &[key(1)]);
    let b = ProbeSegment::new(2, &[key(1), key(2)]);
    assert!(m.register_db_segment(&seg(&a)));
    assert!(m.register_db_segment(&seg(&b)));
    let id = |k| m.find_db_segment(&key(k)).map(|s| s.get_segment_id());
    assert_eq!(id(1), Some(2), "front registration wins");
    assert!(m.register_db_segment_back(&seg(&b)));
    assert_eq!(m.get_segment_count(), 2, "re-registering moves, never duplicates");
    assert_eq!((id(1), id(2)), (Some(1), Some(2)));
    assert!(m.test_db_segment(&seg(&a)));
    assert!(m.unregister_db_segment(&seg(&a)));
    assert!(!m.unregister_db_segment(&seg(&a)));
    assert!(!m.test_db_segment(&seg(&a)));
    assert_eq!(id(1), Some(2));
    assert!(m.test_for_key(&key(2)));
    assert!(!m.test_for_key(&key(3)));
}

/// A read goes to the first segment holding the key, even when a later one holds it too.
#[test]
fn reads_come_from_the_first_holding_segment() {
    let (m, _f, back) = setup(&[key(1)]);
    let front = ProbeSegment::new(2, &[key(1)]);
    assert!(m.register_db_segment_front(&seg(&front)));
    let mut out = None;
    assert!(m.get_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert_eq!((front.opens.borrow().len(), back.opens.borrow().len()), (1, 0));
}

/// Segment enumeration: by id, by index, the counted copy (a zero count only reports the size)
/// and the callback walk that stops when told.
#[test]
fn segment_enumeration() {
    let m = PersistResourceManagerImpl::new();
    let (a, b, c) = (ProbeSegment::new(10, &[]), ProbeSegment::new(20, &[]), ProbeSegment::new(30, &[]));
    m.register_db_segment(&seg(&a));
    m.register_db_segment(&seg(&b));
    m.register_db_segment_back(&seg(&c));
    let ids: Vec<_> = (0..4).map(|i| m.get_segment_by_index(i).map(|s| s.get_segment_id())).collect();
    assert_eq!(ids, [Some(20), Some(10), Some(30), None]);
    assert_eq!(m.find_db_segment_2(30).map(|s| s.get_segment_id()), Some(30));
    assert!(m.find_db_segment_2(99).is_none());

    let mut n = 5;
    assert_eq!(m.enumerate_db_segments(None, &mut n), 3);
    let mut v = Vec::new();
    let mut n = 0;
    assert_eq!(m.enumerate_db_segments(Some(&mut v), &mut n), 3);
    assert!(v.is_empty());
    let mut n = 2;
    assert_eq!(m.enumerate_db_segments(Some(&mut v), &mut n), 3);
    assert_eq!((n, v.iter().map(|s| s.get_segment_id()).collect::<Vec<_>>()), (2, vec![20, 10]));
    let mut n = 10;
    m.enumerate_db_segments(Some(&mut v), &mut n);
    assert_eq!((n, v.len()), (3, 3));

    let mut seen = Vec::new();
    m.enumerate_db_segments_2(&mut |s| {
        seen.push(s.get_segment_id());
        seen.len() < 2
    });
    assert_eq!(seen, [20, 10]);
}

/// Direct record access: read mode 1, write mode 3, closing through the manager closes the record
/// and clears the handle; a key no segment holds opens nothing.
#[test]
fn open_and_close_db_records() {
    let (m, _f, s) = setup(&[key(1)]);
    let (mut r, mut w) = (None, None);
    assert!(m.open_db_record(&key(1), &mut r, false));
    assert!(m.open_db_record(&key(1), &mut w, true));
    assert_eq!(s.opens.borrow().clone(), [(key(1), 1), (key(1), 3)]);
    assert!(m.close_db_record(&key(1), &mut r));
    assert!(r.is_none());
    assert_eq!(s.records.borrow()[0].closes.get(), 1);
    let mut none = None;
    assert!(!m.open_db_record(&key(9), &mut none, false));
    assert!(none.is_none());
    s.refuse_open.set(true);
    assert!(!m.open_db_record(&key(1), &mut none, false));
}

/// Factories: lookups answer the first registered for a type; counting and indexing cover every
/// registration; unregistering a CLSID removes all of its factories once.
#[test]
fn factory_registry() {
    let m = PersistResourceManagerImpl::new();
    let f1: Rc<dyn PersistResourceFactory> = Rc::new(ProbeFactory::default());
    let f2: Rc<dyn PersistResourceFactory> = Rc::new(ProbeFactory::default());
    assert!(m.register_object_factory(CLSID, T, Some(&f1)));
    assert!(m.register_object_factory(CLSID, T, Some(&f2)));
    assert_eq!(m.get_factory_count(), 2);
    assert_eq!(m.factory_clsid_for_type(T), Some(CLSID));
    assert!(same(&m.find_object_factory_3(T).unwrap(), &f1));
    assert!(same(&m.find_object_factory_2(&key(1)).unwrap(), &f1));
    assert!(same(&m.get_factory_by_index(1).unwrap(), &f2));
    assert!(m.get_factory_by_index(2).is_none());
    assert!(m.find_object_factory_3(0x55).is_none());
    assert!(m.unregister_object_factory(CLSID));
    assert!(!m.unregister_object_factory(CLSID));
    assert_eq!(m.get_factory_count(), 0);
    assert!(m.find_object_factory_3(T).is_none());
}

/// Garbage collection drops cached resources nobody else holds and keeps the ones a caller still
/// holds; an evicted resource is read again on the next request.
#[test]
fn garbage_collection_evicts_only_unheld_resources() {
    let (m, f, _s) = setup(&[key(1), key(2)]);
    m.basic_cache().set_live_retained_entries(0);
    let mut out = None;
    assert!(m.get_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    let held = resource(out);
    let mut dropped = None;
    assert!(m.get_resource(&key(2), IID_IGZ_PERSIST_RESOURCE, &mut dropped, 0, None));
    drop(dropped);
    assert!(m.force_garbage_collection());
    assert!(m.has_registered_resource(&key(1)), "still held by the caller");
    assert!(!m.has_registered_resource(&key(2)));
    assert!(!m.force_garbage_collection(), "nothing left to collect");
    drop(held);
    assert!(m.force_garbage_collection());
    assert!(!m.has_registered_resource(&key(1)));
    let mut out = None;
    assert!(m.get_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert_eq!(f.reads.get(), 3);

    assert!(!m.set_garbage_collection_active(true));
    assert!(m.is_garbage_collection_active());
    m.set_garbage_collection_active(false);
    assert!(!m.is_garbage_collection_active());
}

/// Cache strategy list: a strategy is added once and removed once. With every strategy removed,
/// nothing can be registered and each request reads the segment again.
#[test]
fn cache_strategy_list_and_running_without_a_cache() {
    let (m, f, _s) = setup(&[key(1)]);
    let extra: Rc<dyn PersistCacheStrategy> = PersistCacheStrategyBasic::new();
    assert!(m.add_cache_strategy(Some(&extra)));
    assert!(!m.add_cache_strategy(Some(&extra)));
    assert!(m.remove_cache_strategy(Some(&extra)));
    assert!(!m.remove_cache_strategy(Some(&extra)));

    let basic: Rc<dyn PersistCacheStrategy> = m.basic_cache().clone();
    assert!(m.remove_cache_strategy(Some(&basic)));
    for _ in 0..2 {
        let mut out = None;
        assert!(m.get_resource(&key(1), IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    }
    assert_eq!(f.reads.get(), 2);
    let r: Rc<dyn PersistResourceInterface> = PersistBinaryResource::new();
    assert!(!m.register_resource(&key(1), &r));
    assert!(!m.has_registered_resource(&key(1)));
    assert!(!m.unregister_resource(&key(1)));
    assert!(!m.force_garbage_collection());
    assert!(!m.is_garbage_collection_active());
}
