use super::*;
use crate::iface::FakePersistDBSegment;

/// The key filter includes exactly the keys of its resource type.
#[test]
fn filter_includes_its_type_only() {
    let f = PersistResourceKeyFilterByType::new(0xca63_e2a3);
    assert!(f.is_key_included(&PersistResourceKey { type_id: 0xca63_e2a3, group_id: 0, instance_id: 0 }));
    assert!(!f.is_key_included(&PersistResourceKey { type_id: 1, group_id: 0, instance_id: 0 }));
}

/// The out-parameter of `get_resource` round trips as a typed face.
#[test]
fn as_resource_roundtrip() {
    let r = crate::binary_resource::PersistBinaryResource::new();
    let rc: Rc<dyn PersistResourceInterface> = r.clone();
    let mut out = None;
    assert!(qi_into(&rc, IID_IGZ_PERSIST_RESOURCE, &mut out));
    assert!(as_resource(out.unwrap()).is_some());
    let mut out = None;
    assert!(!qi_into(&rc, IID_IGZ_PERSIST_RESOURCE_KEY_FILTER, &mut out));
    assert!(out.is_none());
}

/// The cached-resource list is one new list filled by every cache strategy in list order; its size
/// is the sum of what each strategy added, so callers read the count from the list. The by-type
/// form applies a type filter to the same walk. With no segments the available list is empty.
#[test]
fn resource_lists_are_returned_with_every_strategy_s_keys() {
    let cached = |c: &Rc<PersistCacheStrategyBasic>, type_id: u32, instance_id: u32| {
        let key = PersistResourceKey { type_id, group_id: 7, instance_id };
        let r: Rc<dyn PersistResourceInterface> = crate::binary_resource::PersistBinaryResource::new();
        r.set_key(&key);
        assert!(c.cache_resource(&key, &r));
        key
    };
    let m = PersistResourceManagerImpl::new();
    let own = cached(&m.basic, 0x10, 1);
    let extra = PersistCacheStrategyBasic::new();
    let a = cached(&extra, 0x10, 2);
    let b = cached(&extra, 0x20, 3);
    let front: Rc<dyn PersistCacheStrategy> = extra.clone();
    assert!(m.add_cache_strategy(Some(&front)));

    let all = m.get_resource_list(None).expect("the list is always created");
    assert_eq!(all.size(), 3, "the sum across both strategies");
    assert_eq!((all.get_key(0), all.get_key(1), all.get_key(2)), (a, b, own), "added strategy first");

    let typed = m.get_resource_list_for_type(0x10).expect("the list is always created");
    assert_eq!(typed.size(), 2);
    assert_eq!((typed.get_key(0), typed.get_key(1)), (a, own));

    assert_eq!(m.get_available_resource_list(None).expect("the list is always created").size(), 0);
    assert_eq!(m.get_available_resource_list_for_type(0x10).expect("the list is always created").size(), 0);
}

/// The segment change counter is process-wide: the tests that depend on an index staying built, or
/// that advance the counter, take turns.
fn index_turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A segment with an editable key set that counts how often it is asked for a key. One built with a
/// directory or city save path does not offer its keys for indexing.
struct KeySegment {
    path: String,
    open: Cell<bool>,
    dynamic: Cell<bool>,
    keys: RefCell<Vec<PersistResourceKey>>,
    tests: Cell<u32>,
    /// How often the segment was asked to list its keys.
    lists: Cell<u32>,
}

impl KeySegment {
    fn new(path: &str, keys: &[PersistResourceKey]) -> Rc<Self> {
        Rc::new(Self {
            path: path.to_owned(),
            open: Cell::new(true),
            dynamic: Cell::new(false),
            keys: RefCell::new(keys.to_vec()),
            tests: Cell::new(0),
            lists: Cell::new(0),
        })
    }
}

impl Object for KeySegment {
    framework::interfaces! { KeySegment { dyn PersistDBSegment, dyn Object } }
}

impl FakePersistDBSegment for KeySegment {
    fn is_open(&self) -> bool {
        self.open.get()
    }
    fn for_each_static_key(&self, f: &mut dyn FnMut(PersistResourceKey)) -> bool {
        if !self.open.get() || self.dynamic.get() || self.path.ends_with('/') || self.path.contains("City - ") {
            return false;
        }
        self.keys.borrow().iter().for_each(|k| f(*k));
        true
    }
    fn get_resource_key_list(
        &self,
        out_list: Option<&Rc<dyn PersistResourceKeyListInterface>>,
        key_filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> u32 {
        self.lists.set(self.lists.get() + 1);
        if !self.open.get() {
            return 0;
        }
        let mut n = 0;
        for k in self.keys.borrow().iter().filter(|k| key_filter.is_none_or(|f| f.is_key_included(k))) {
            if let Some(l) = out_list {
                l.insert(k);
            }
            n += 1;
        }
        n
    }
    fn test_for_record(&self, key: &PersistResourceKey) -> u32 {
        self.tests.set(self.tests.get() + 1);
        u32::from(self.open.get() && self.keys.borrow().contains(key))
    }
}

fn key(instance_id: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: 1, group_id: 2, instance_id }
}

fn face(s: &Rc<KeySegment>) -> Rc<dyn PersistDBSegment> {
    s.clone()
}

/// A manager with 100 static packed files (key `i` own, key 1000 shared by all, key `2000 + i % 7`
/// shared by some), plus a directory, a city save and a second directory spread among them.
fn crowded() -> (Rc<PersistResourceManagerImpl>, Vec<Rc<KeySegment>>) {
    let m = PersistResourceManagerImpl::new();
    let mut all = Vec::new();
    for i in 0..100u32 {
        let ext = ["dat", "SC4Lot", "sc4desc", "SC4Model"][i as usize % 4];
        let s = KeySegment::new(&format!("/plugins/p{i}.{ext}"), &[key(i), key(1000), key(2000 + i % 7)]);
        all.push(s);
    }
    all.insert(10, KeySegment::new("/plugins/", &[key(3000), key(50)]));
    all.insert(60, KeySegment::new("/regions/City - A.sc4", &[key(3001), key(2000)]));
    all.push(KeySegment::new("/user/plugins/", &[key(3002)]));
    for s in &all {
        assert!(m.register_db_segment_back(&face(s)));
    }
    (m, all)
}

/// Asserts that every probe key resolves to the same segment as walking the list.
fn assert_matches_linear_walk(m: &PersistResourceManagerImpl, step: &str) {
    let list: Vec<_> = (0..m.get_segment_count()).filter_map(|i| m.get_segment_by_index(i)).collect();
    let probes = (0..110).chain(1000..1002).chain(2000..2008).chain(3000..3010);
    for k in probes.map(key) {
        let expected = list.iter().find(|s| s.test_for_record(&k) != 0);
        let got = m.find_db_segment(&k);
        assert!(same_opt(got.as_ref(), expected), "{step}: wrong segment for instance {}", k.instance_id);
        assert_eq!(m.test_for_key(&k), expected.is_some(), "{step}: instance {}", k.instance_id);
    }
}

/// Lookups through the index answer like the list walk through overrides, records added to or
/// removed from the writable segments, segments registered, moved and removed, and a closed file.
#[test]
fn indexed_lookup_matches_the_list_walk_through_every_change() {
    let _turn = index_turn();
    let (m, all) = crowded();
    assert_matches_linear_walk(&m, "initial");
    assert!(m.lookup.borrow().index.is_some(), "the index is in use");

    for dynamic in [10, 60, 102] {
        all[dynamic].keys.borrow_mut().extend([key(3003 + dynamic.trunc::<u32>() % 5), key(5), key(80)]);
        assert_matches_linear_walk(&m, "record written into a writable segment");
    }
    all[60].keys.borrow_mut().retain(|k| *k != key(5));
    assert_matches_linear_walk(&m, "record deleted from a writable segment");

    let patch = KeySegment::new("/plugins/zz.dat", &[key(7), key(3009), key(1000)]);
    assert!(m.register_db_segment_front(&face(&patch)));
    assert_matches_linear_walk(&m, "override registered at the front");
    assert!(m.register_db_segment_back(&face(&patch)));
    assert_matches_linear_walk(&m, "override moved to the back");
    assert!(m.unregister_db_segment(&face(&all[30])));
    assert_matches_linear_walk(&m, "middle segment removed");
    assert!(m.unregister_db_segment(&face(&all[60])));
    assert_matches_linear_walk(&m, "city save removed");

    all[0].open.set(false);
    note_segment_mutation();
    assert_matches_linear_walk(&m, "static file closed while registered");
}

/// Once built, a lookup asks only the writable segments ahead of the winner and the winner itself.
#[test]
fn indexed_lookup_does_not_walk_the_static_files() {
    let _turn = index_turn();
    let (m, all) = crowded();
    for _ in 0..=INDEX_AFTER_LOOKUPS {
        m.find_db_segment(&key(99));
    }
    let asked = || all.iter().map(|s| s.tests.get()).sum::<u32>();
    let before = asked();
    assert!(m.find_db_segment(&key(99)).is_some());
    assert_eq!(asked() - before, 3, "two writable segments ahead and the winner");
    let before = asked();
    assert!(m.find_db_segment(&key(9999)).is_none());
    assert_eq!(asked() - before, 3, "a miss asks the three writable segments");
}

/// The compression directory record is not in a file's key list and is still found.
#[test]
fn unlisted_directory_record_is_still_found() {
    let _turn = index_turn();
    let (m, all) = crowded();
    let dir = PersistResourceKey { type_id: 0xe86b_1eef, group_id: 0, instance_id: 0 };
    all[40].keys.borrow_mut().push(dir);
    for _ in 0..=INDEX_AFTER_LOOKUPS {
        m.find_db_segment(&key(1));
    }
    assert!(same_opt(m.find_db_segment(&dir).as_ref(), Some(&face(&all[40]))));
}

/// The cached snapshot and index keep no removed segment alive.
#[test]
fn removed_segment_is_released() {
    let _turn = index_turn();
    let (m, mut all) = crowded();
    for _ in 0..=INDEX_AFTER_LOOKUPS {
        m.find_db_segment(&key(1));
    }
    let gone = all.remove(20);
    let weak = Rc::downgrade(&gone);
    assert!(m.unregister_db_segment(&face(&gone)));
    drop(gone);
    assert!(weak.upgrade().is_none());
}

/// A file that is closed, given other records and opened again while it stays registered is listed
/// anew: both the keys it gained (misses before) and the keys it lost resolve like the list walk.
#[test]
fn segment_mutation_invalidates_the_index() {
    let _turn = index_turn();
    let (m, all) = crowded();
    for _ in 0..=INDEX_AFTER_LOOKUPS {
        m.find_db_segment(&key(1));
    }
    assert!(m.find_db_segment(&key(3007)).is_none());

    *all[40].keys.borrow_mut() = vec![key(3007), key(1000)];
    note_segment_mutation();
    assert!(same_opt(m.find_db_segment(&key(3007)).as_ref(), Some(&face(&all[40]))), "gained key");
    assert_matches_linear_walk(&m, "static file reopened with other records");
    assert!(m.lookup.borrow().index.is_some(), "the index is built again");
}

/// Indexing is decided by the segment, never by its file name: a content file that does not offer
/// its keys is asked every time, so records it gains without any signal are found.
#[test]
fn segment_without_static_keys_is_asked_every_time() {
    let _turn = index_turn();
    let (m, _all) = crowded();
    let writable = KeySegment::new("/plugins/writable.dat", &[]);
    writable.dynamic.set(true);
    assert!(m.register_db_segment_front(&face(&writable)));
    for _ in 0..=INDEX_AFTER_LOOKUPS {
        m.find_db_segment(&key(1));
    }
    writable.keys.borrow_mut().push(key(1));
    assert!(same_opt(m.find_db_segment(&key(1)).as_ref(), Some(&face(&writable))));
}

/// The deterministic kernel always walks the list.
#[test]
fn deterministic_lookup_builds_no_index() {
    let _turn = index_turn();
    let _mode = framework::clock::deterministic_on_this_thread(true);
    let (m, _all) = crowded();
    for _ in 0..=INDEX_AFTER_LOOKUPS {
        m.find_db_segment(&key(1));
    }
    assert!(m.lookup.borrow().index.is_none());
}

/// Registering a segment again moves it and never lists it twice.
#[test]
fn registration_keeps_one_entry_per_segment() {
    let (m, all) = crowded();
    let count = m.get_segment_count();
    assert!(m.register_db_segment_front(&face(&all[50])));
    assert!(m.register_db_segment_back(&face(&all[50])));
    assert_eq!(m.get_segment_count(), count);
    assert!(m.test_db_segment(&face(&all[50])));
    assert!(m.unregister_db_segment(&face(&all[50])));
    assert!(!m.test_db_segment(&face(&all[50])));
    assert!(!m.unregister_db_segment(&face(&all[50])));
}

fn typed_key(type_id: u32, instance_id: u32) -> PersistResourceKey {
    PersistResourceKey { type_id, group_id: 2, instance_id }
}

/// The keys of `type_id` as walking every segment in list order lists them.
fn linear_type_list(m: &PersistResourceManagerImpl, type_id: u32) -> Vec<PersistResourceKey> {
    let filter: Rc<dyn PersistResourceKeyFilter> = PersistResourceKeyFilterByType::new(type_id);
    let list = PersistResourceKeyList::new();
    let out: Rc<dyn PersistResourceKeyListInterface> = list.clone();
    for i in 0..m.get_segment_count() {
        m.get_segment_by_index(i).unwrap().get_resource_key_list(Some(&out), Some(&filter));
    }
    list.keys()
}

fn indexed_type_list(m: &PersistResourceManagerImpl, type_id: u32) -> Vec<PersistResourceKey> {
    let list = m.get_available_resource_list_for_type(type_id).unwrap();
    (0..list.size()).map(|i| list.get_key(i)).collect()
}

/// Listing the keys of a type through the index gives exactly what walking every segment gives
/// (order and duplicates included), through every kind of change, and a repeat listing asks only the
/// writable segments again.
#[test]
fn type_key_list_matches_the_linear_scan_through_every_change() {
    let _turn = index_turn();
    let _live = framework::clock::deterministic_on_this_thread(false);
    let (m, all) = crowded();
    for (i, s) in all.iter().enumerate() {
        s.keys.borrow_mut().push(typed_key(9, i.trunc::<u32>() % 5));
    }
    let check = |step: &str| {
        for t in [1, 9, 77] {
            assert_eq!(indexed_type_list(&m, t), linear_type_list(&m, t), "{step}: type {t}");
        }
    };
    for _ in 0..=INDEX_AFTER_LOOKUPS {
        indexed_type_list(&m, 1);
    }
    assert!(m.lookup.borrow().index.is_some(), "the index is in use");
    check("initial");
    assert!(!indexed_type_list(&m, 9).is_empty());

    let listed = || all.iter().map(|s| s.lists.get()).sum::<u32>();
    let before = listed();
    indexed_type_list(&m, 9);
    assert_eq!(listed() - before, 3, "only the three writable segments are asked again");

    all[10].keys.borrow_mut().extend([typed_key(9, 40), key(41)]);
    check("record written into a writable segment");
    let patch = KeySegment::new("/plugins/zz.dat", &[key(7), typed_key(9, 3)]);
    assert!(m.register_db_segment_front(&face(&patch)));
    check("segment registered at the front");
    assert!(m.register_db_segment_back(&face(&patch)));
    check("segment moved to the back");
    assert!(m.unregister_db_segment(&face(&all[30])));
    check("segment removed");
    all[0].open.set(false);
    note_segment_mutation();
    check("static file closed");
    all[1].keys.borrow_mut().push(typed_key(9, 99));
    note_segment_mutation();
    check("static file changed and the change announced");
}

/// Deterministic mode never uses the index: the listing is the walk.
#[test]
fn type_key_list_in_deterministic_mode_walks_the_segments() {
    let _turn = index_turn();
    let _det = framework::clock::deterministic_on_this_thread(true);
    let (m, all) = crowded();
    for _ in 0..=INDEX_AFTER_LOOKUPS + 2 {
        indexed_type_list(&m, 1);
    }
    let before: u32 = all.iter().map(|s| s.lists.get()).sum();
    assert_eq!(indexed_type_list(&m, 1), linear_type_list(&m, 1));
    assert!(all.iter().map(|s| s.lists.get()).sum::<u32>() - before >= all.len().trunc::<u32>());
}
