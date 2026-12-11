//! Cache strategy that the resource manager's constructor installs in its strategy list.
//! Holds a map from key to resource, a garbage-collection-active flag, an idle counter, an optional key filter and a reference count.
//! `get_resource` asks it first, so a key read once is answered from memory until a garbage collection drops it.
//! Locks are not kept: resources are `Rc`s on a single thread, and `Rc` clone and drop stand in for add-ref and release.
//! Resources released by a walk are dropped after the map borrow ends, so a resource whose drop calls back into the cache does not hit a `RefCell` borrow conflict. Drop order is map order.
//! `garbage_collect` treats a resource as unreferenced when only the cache holds its `Rc`, since several resources here report a constant ref count.
//! In live play only (not deterministic mode, for performance), garbage collection keeps the [`LIVE_RETAINED_ENTRIES`] most recently used unreferenced resources, so zooming and panning back find parsed models and textures. Referenced entries, `uncache_resource`, `flush_cache` and `shutdown` behave as usual.
//! [`PersistCacheStrategyBasic::release_retained`], called by the manager when its segment list changes, drops what only that retention kept, so a new data source never sees a resource read from an old one. Deterministic mode uses the plain full collection.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::iface::*;

/// Live play: unreferenced resources `GarbageCollect` keeps (most recently used first). A parsed
/// 3D model or FSH texture is ~50-250 KB, so this is a few hundred MB at most.
pub const LIVE_RETAINED_ENTRIES: usize = 2048;

/// Runs garbage collection on the call after the idle counter reaches 128.
const ON_IDLE_GC_PERIOD: i32 = 128;
/// Forced collection runs at most 8 passes.
const FORCE_GC_PASSES: u32 = 8;

/// Keys are ordered by instance, then group, then type, as unsigned values.
fn key_order(k: &PersistResourceKey) -> (u32, u32, u32) {
    (k.instance_id, k.group_id, k.type_id)
}

/// One cached map value: the resource and, in Avenue only, when it was last asked for.
struct Entry {
    res: Rc<dyn PersistResourceInterface>,
    last_use: Cell<u64>,
}

/// PersistCacheStrategyBasic.
pub struct PersistCacheStrategyBasic {
    /// The cached resources, keyed by `ResourceKeyOrder`.
    map: RefCell<BTreeMap<(u32, u32, u32), Entry>>,
    /// The `OnIdle` counter.
    idle_count: Cell<i32>,
    /// Garbage collection active (`OnIdle` collects only when set).
    gc_active: Cell<bool>,
    /// The key filter.
    key_filter: RefCell<Option<Rc<dyn PersistResourceKeyFilter>>>,
    /// Avenue only: the use clock of [`Entry::last_use`].
    use_clock: Cell<u64>,
    /// Avenue only: the live-play retention ([`LIVE_RETAINED_ENTRIES`]).
    live_retained: Cell<usize>,
    /// Tests only: how many collections scanned the map.
    #[cfg(test)]
    scans: Cell<u32>,
}

impl PersistCacheStrategyBasic {
    /// Creates an empty cache with the idle counter at zero, garbage collection inactive, and no key filter.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            map: RefCell::new(BTreeMap::new()),
            idle_count: Cell::new(0),
            gc_active: Cell::new(false),
            key_filter: RefCell::new(None),
            use_clock: Cell::new(0),
            live_retained: Cell::new(LIVE_RETAINED_ENTRIES),
            #[cfg(test)]
            scans: Cell::new(0),
        })
    }

    /// How many times a collection scanned the cache.
    #[cfg(test)]
    pub(crate) fn scans(&self) -> u32 {
        self.scans.get()
    }

    /// The live-play retention of `GarbageCollect` (port-only; 0 is the original's GC).
    pub fn set_live_retained_entries(&self, n: usize) {
        self.live_retained.set(n);
    }

    /// The number of cached resources (the size of `map`).
    pub fn len(&self) -> usize {
        self.map.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.borrow().is_empty()
    }

    fn touch(&self, e: &Entry) {
        let t = self.use_clock.get().wrapping_add(1);
        self.use_clock.set(t);
        e.last_use.set(t);
    }

    /// How many unreferenced resources a GC keeps: none in deterministic mode (the original).
    fn retained_now(&self) -> usize {
        if framework::clock::deterministic() { 0 } else { self.live_retained.get() }
    }

    /// Releases and erases every resource that only the cache holds, in map order; returns true if any was released.
    /// In live play it keeps the `retain` most recently used of them.
    fn garbage_collect_keeping(&self, retain: usize) -> bool {
        #[cfg(test)]
        self.scans.set(self.scans.get() + 1);
        let released: Vec<Rc<dyn PersistResourceInterface>> = {
            let mut map = self.map.borrow_mut();
            let mut idle: Vec<((u32, u32, u32), u64)> = map
                .iter()
                .filter(|(_, e)| Rc::strong_count(&e.res) <= 1)
                .map(|(k, e)| (*k, e.last_use.get()))
                .collect();
            if idle.len() <= retain {
                return false;
            }
            if retain > 0 {
                // Newest first; the tail past `retain` goes.
                idle.select_nth_unstable_by(retain, |a, b| b.1.cmp(&a.1));
                idle.drain(..retain);
            }
            idle.sort_unstable_by_key(|(k, _)| *k);
            idle.iter().filter_map(|(k, _)| map.remove(k)).map(|e| e.res).collect()
        };
        let any = !released.is_empty();
        drop(released);
        any
    }

    /// Avenue only: drops the unreferenced resources that only the live retention kept (the GC with
    /// nothing retained). A no-op in deterministic mode, where the GC retains nothing.
    pub fn release_retained(&self) -> bool {
        if framework::clock::deterministic() {
            return false;
        }
        // Registering thousands of segments while booting finds nothing cached: no scan then.
        if self.map.borrow().is_empty() {
            return false;
        }
        self.garbage_collect_keeping(0)
    }

    pub fn garbage_collect(&self) -> bool {
        self.garbage_collect_keeping(self.retained_now())
    }

    fn take_all(&self) -> Vec<Rc<dyn PersistResourceInterface>> {
        std::mem::take(&mut *self.map.borrow_mut()).into_values().map(|e| e.res).collect()
    }
}

impl framework::Object for PersistCacheStrategyBasic {
    // Exposes the cache strategy interface and the base unknown interface.
    framework::interfaces! { PersistCacheStrategyBasic {
        dyn crate::iface::PersistCacheStrategy,
        dyn framework::Object,
    } }
}

impl PersistCacheStrategy for PersistCacheStrategyBasic {
    /// Nothing to initialise.
    fn init(&self) -> bool {
        true
    }
    /// Flushes the cache and empties the map.
    /// Returns false, since no lock is still held.
    fn shutdown(&self) -> bool {
        self.flush_cache();
        false
    }
    /// Sets the key filter. Setting the filter already in place does nothing; otherwise the new filter is retained and the old one released.
    fn set_key_filter(&self, filter: Option<&Rc<dyn PersistResourceKeyFilter>>) {
        let old = std::mem::replace(&mut *self.key_filter.borrow_mut(), filter.cloned());
        drop(old);
    }
    /// Returns the key filter without taking a new reference.
    fn get_key_filter(&self) -> Option<Rc<dyn PersistResourceKeyFilter>> {
        self.key_filter.borrow().clone()
    }
    /// Returns the cached resource for the key with a new reference, or returns false and leaves `out` untouched on a miss.
    fn get_resource(&self, key: &PersistResourceKey, out: &mut Option<Rc<dyn PersistResourceInterface>>) -> bool {
        let map = self.map.borrow();
        let Some(e) = map.get(&key_order(key)) else { return false };
        self.touch(e);
        *out = Some(e.res.clone());
        true
    }
    /// Caches a resource under the key. A key already present is refused and the existing entry is kept.
    /// Otherwise the resource is retained, its key is set to the given key, and it is inserted; returns true.
    fn cache_resource(&self, key: &PersistResourceKey, res: &Rc<dyn PersistResourceInterface>) -> bool {
        if self.map.borrow().contains_key(&key_order(key)) {
            return false;
        }
        let held = res.clone();
        held.set_key(key);
        let e = Entry { res: held, last_use: Cell::new(0) };
        self.touch(&e);
        self.map.borrow_mut().insert(key_order(key), e);
        true
    }
    /// Removes the key's resource from the cache and releases it; returns false if the key isn't cached.
    fn uncache_resource(&self, key: &PersistResourceKey) -> bool {
        let removed = self.map.borrow_mut().remove(&key_order(key));
        removed.is_some()
    }
    /// Reports whether the key is cached.
    fn has_cached_resource(&self, key: &PersistResourceKey) -> bool {
        self.map.borrow().contains_key(&key_order(key))
    }
    /// Reports whether this cache may hold the key: with no filter it is always true; otherwise the filter decides.
    fn can_cache_resource(&self, key: &PersistResourceKey) -> bool {
        let f = self.key_filter.borrow().clone();
        f.is_none_or(|f| f.is_key_included(key))
    }
    /// Walks cached resources in map order and adds the key of each one that both this cache's filter and the given filter include to the list.
    /// Returns the number of keys added.
    fn get_cached_resource_list(
        &self,
        list: &Rc<dyn PersistResourceKeyListInterface>,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> u32 {
        let own = self.key_filter.borrow().clone();
        let resources: Vec<_> = self.map.borrow().values().map(|e| e.res.clone()).collect();
        let mut n = 0u32;
        for r in resources {
            let k = r.get_key();
            if own.as_ref().is_none_or(|f| f.is_key_included(&k)) && filter.is_none_or(|f| f.is_key_included(&k)) {
                list.insert(&k);
                n = n.wrapping_add(1);
            }
        }
        n
    }
    /// Lists cached resources of one type, using a type filter for `type_id` on the list version.
    fn get_cached_resource_list_for_type(&self, list: &Rc<dyn PersistResourceKeyListInterface>, type_id: u32) -> u32 {
        let f: Rc<dyn PersistResourceKeyFilter> = crate::resource_manager::PersistResourceKeyFilterByType::new(type_id);
        self.get_cached_resource_list(list, Some(&f))
    }
    /// When garbage collection is inactive, returns true without doing anything.
    /// Otherwise bumps the idle counter; when it was at or above 128, resets it to zero and garbage-collects. Always returns true.
    fn on_idle(&self, _a0: u32) -> bool {
        if !self.gc_active.get() {
            return true;
        }
        let v = self.idle_count.get();
        self.idle_count.set(v.wrapping_add(1));
        if v >= ON_IDLE_GC_PERIOD {
            self.idle_count.set(0);
            self.garbage_collect();
        }
        true
    }
    /// Reports whether garbage collection is active.
    fn is_garbage_collection_active(&self) -> bool {
        self.gc_active.get()
    }
    /// Turns garbage collection on or off. Always returns false.
    fn set_garbage_collection_active(&self, on: bool) -> bool {
        self.gc_active.set(on);
        false
    }
    /// Garbage-collects repeatedly until a pass collects nothing, up to 8 passes.
    /// Returns true if any pass collected something.
    fn force_garbage_collection(&self) -> bool {
        let mut i = 0u32;
        while i < FORCE_GC_PASSES {
            if !self.garbage_collect() {
                return i != 0;
            }
            i += 1;
        }
        true
    }
    /// Releases every cached resource in map order and empties the map.
    fn flush_cache(&self) {
        let all = self.take_all();
        drop(all);
    }
}

#[cfg(test)]
mod tests;
