//! Decoded-sample cache for the macOS sound path.
//! `Load` in snd.rs decodes the whole sound every time a fresh sound object plays. `HitMan` builds a new data source and a new sound for every note (`cHitSegmentDataSourceChannelCreator::Create`), so each UI click, horn or building one-shot re-reads the DB record and re-runs the XA/UTalk decoder on the game thread. Decoding on every play is costly, so this cache keeps the decoded [`PcmData`] of small samples. A repeated sound reuses the same `Arc` (zero copy, since the mixer only reads a complete `PcmData`).
//! The samples are not a function of the resource key alone. A data source keeps its decoder history across `Close`/`Open` (the XA predictor `l1/l2/r1/r2` is never reset), and `HitMan` loads every note twice (`cHitChannel::Load`, then the reload `Play` does after `SetDataSource`), so the second decode starts from the first one's tail. Entries are therefore keyed by (resource key, how many times that data source was decoded before), and [`Progress`] tracks, per live data source, how many decodes `Load` asked for (`logical`) and how many really ran (`real`). When a miss follows hits on the same data source (an eviction in between), `Load` first runs the skipped decodes so the decoder history, and the samples, match what a full sequence of decodes would produce.
//! INTENTIONAL DIVERGENCE (performance only): on a hit the data source is neither opened nor read, so its read position and decoder history stay where they were. Only `Load` reads them back (through the catch-up above). The data size and wave format come from the header, parsed when the creator checked `DataIsValid`. The samples handed to the player are bit-identical.
//! Bounds: only the first [`MAX_ORDINAL`] decodes of a data source are cached, only samples of at most [`MAX_ENTRY_BYTES`] decoded bytes are kept (long music beds decode as before and are never held), and the least recently used entries are evicted above [`MAX_TOTAL_BYTES`]. Disabled in deterministic mode (`framework::clock::deterministic`), so comparison runs decode on every play.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use persist::ResourceKey;

use crate::backend::PcmData;
use crate::interfaces::SndDataSource;

/// Byte cap of the whole cache (decoded `i16` samples).
pub const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;
/// Largest decoded sample kept (about 11 s of 16-bit stereo at 22 kHz).
pub const MAX_ENTRY_BYTES: usize = 2 * 1024 * 1024;
/// Decodes of one data source that are cached: `HitMan`'s Load and the reload
/// of Play. Later reloads decode as before.
pub const MAX_ORDINAL: u32 = 2;

/// A cache key: the resource and the number of earlier decodes of the data
/// source (its decoder history).
pub type SampleKey = (ResourceKey, u32);

/// One decoded sample with the format `CPCMPlayer::Open` received.
#[derive(Clone)]
pub struct CachedSample {
    pub channels: u16,
    pub bits: u16,
    pub rate: u32,
    pub data: Arc<PcmData>,
}

impl CachedSample {
    /// Decoded size in bytes (what counts against the caps).
    pub fn bytes(&self) -> usize {
        self.data.samples.read().map_or(0, |s| s.len()) * size_of::<i16>()
    }
}

struct Entry {
    sample: CachedSample,
    bytes: usize,
    last_use: u64,
}

/// Counters (tests/diagnostics).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub hits: u64,
    pub misses: u64,
    pub inserts: u64,
    pub evictions: u64,
    pub oversized: u64,
    pub entries: usize,
    pub bytes: usize,
}

/// A byte-bounded LRU map from [`SampleKey`] to decoded sample.
pub struct SampleCache {
    entries: BTreeMap<SampleKey, Entry>,
    max_total: usize,
    max_entry: usize,
    bytes: usize,
    tick: u64,
    stats: Stats,
}

impl SampleCache {
    pub fn new(max_total: usize, max_entry: usize) -> Self {
        Self { entries: BTreeMap::new(), max_total, max_entry, bytes: 0, tick: 0, stats: Stats::default() }
    }

    /// The sample of `key`, marked most recently used.
    pub fn get(&mut self, key: &SampleKey) -> Option<CachedSample> {
        self.tick += 1;
        if let Some(e) = self.entries.get_mut(key) {
            e.last_use = self.tick;
            self.stats.hits += 1;
            Some(e.sample.clone())
        } else {
            self.stats.misses += 1;
            None
        }
    }

    /// Keeps `sample` under `key` unless it is larger than the entry cap;
    /// evicts the least recently used entries until the total fits. Returns
    /// whether it was kept.
    pub fn insert(&mut self, key: SampleKey, sample: CachedSample) -> bool {
        let bytes = sample.bytes();
        if bytes > self.max_entry || bytes > self.max_total {
            self.stats.oversized += 1;
            return false;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.bytes -= old.bytes;
        }
        while self.bytes + bytes > self.max_total {
            let Some(lru) = self.entries.iter().min_by_key(|(_, e)| e.last_use).map(|(k, _)| *k) else {
                break;
            };
            if let Some(old) = self.entries.remove(&lru) {
                self.bytes -= old.bytes;
                self.stats.evictions += 1;
            }
        }
        self.tick += 1;
        self.entries.insert(key, Entry { sample, bytes, last_use: self.tick });
        self.bytes += bytes;
        self.stats.inserts += 1;
        true
    }

    pub fn contains(&self, key: &SampleKey) -> bool {
        self.entries.contains_key(key)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    pub fn stats(&self) -> Stats {
        Stats { entries: self.entries.len(), bytes: self.bytes, ..self.stats }
    }
}

/// Decodes of one data source: asked for by `Load` (`logical`, hits
/// included) and really run (`real`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub real: u32,
    pub logical: u32,
}

struct Tracked {
    ds: Weak<dyn SndDataSource>,
    progress: Progress,
}

/// Dead entries are dropped once the progress table grows past this.
const PRUNE_AT: usize = 1024;

thread_local! {
    /// The game thread's cache (`Snd` objects are `Rc`, game thread only).
    static CACHE: RefCell<SampleCache> = RefCell::new(SampleCache::new(MAX_TOTAL_BYTES, MAX_ENTRY_BYTES));
    /// Progress of the live data sources, by address.
    static PROGRESS: RefCell<HashMap<usize, Tracked>> = RefCell::new(HashMap::new());
}

fn addr(ds: &Rc<dyn SndDataSource>) -> usize {
    Rc::as_ptr(ds).cast::<()>() as usize
}

/// Whether a sample of `key` may be cached: live play only, and only for
/// DB-backed data sources (an all-zero key is not a resource).
pub fn enabled_for(key: &ResourceKey) -> bool {
    !framework::clock::deterministic() && (key.type_id | key.group_id | key.instance_id) != 0
}

/// The progress of `ds` (zero for one never loaded; a dead entry at a reused
/// address counts as never loaded).
pub fn progress(ds: &Rc<dyn SndDataSource>) -> Progress {
    PROGRESS
        .with(|p| p.borrow().get(&addr(ds)).filter(|t| t.ds.strong_count() > 0).map(|t| t.progress).unwrap_or_default())
}

pub fn set_progress(ds: &Rc<dyn SndDataSource>, progress: Progress) {
    PROGRESS.with(|p| {
        let mut p = p.borrow_mut();
        if p.len() >= PRUNE_AT {
            // order-free: retain by a per-entry predicate; which entries stay does not depend on the visit order.
            p.retain(|_, t| t.ds.strong_count() > 0);
        }
        p.insert(addr(ds), Tracked { ds: Rc::downgrade(ds), progress });
    });
}

pub fn get(key: &SampleKey) -> Option<CachedSample> {
    CACHE.with(|c| c.borrow_mut().get(key))
}

pub fn insert(key: SampleKey, sample: CachedSample) -> bool {
    CACHE.with(|c| c.borrow_mut().insert(key, sample))
}

/// Drops every entry of this thread's cache (tests, or after the sound
/// resources change). The progress table stays: it describes live objects.
pub fn clear() {
    CACHE.with(|c| c.borrow_mut().clear());
}

/// Counters of this thread's cache.
pub fn stats() -> Stats {
    CACHE.with(|c| c.borrow().stats())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn res(i: u32) -> ResourceKey {
        ResourceKey { type_id: 0x2026_960b, group_id: 1, instance_id: i }
    }

    fn key(i: u32) -> SampleKey {
        (res(i), 0)
    }

    fn sample(n_samples: usize) -> CachedSample {
        CachedSample { channels: 1, bits: 16, rate: 22050, data: Arc::new(PcmData::new(1, 22050, vec![7; n_samples])) }
    }

    /// A hit returns the very `Arc` inserted (zero copy).
    #[test]
    fn hit_returns_the_same_arc() {
        let mut c = SampleCache::new(1000, 1000);
        let s = sample(10);
        assert!(c.get(&key(1)).is_none());
        assert!(c.insert(key(1), s.clone()));
        let hit = c.get(&key(1)).unwrap();
        assert!(Arc::ptr_eq(&hit.data, &s.data));
        let st = c.stats();
        assert_eq!((st.hits, st.misses, st.entries, st.bytes), (1, 1, 1, 20));
    }

    /// The decode ordinal is part of the key (decoder history differs).
    #[test]
    fn ordinals_are_separate_entries() {
        let mut c = SampleCache::new(1000, 1000);
        assert!(c.insert((res(1), 0), sample(10)));
        assert!(c.get(&(res(1), 1)).is_none());
        assert!(c.insert((res(1), 1), sample(10)));
        assert_eq!(c.stats().entries, 2);
    }

    /// Samples above the per-entry cap (music beds) are never kept.
    #[test]
    fn oversized_samples_bypass_the_cache() {
        let mut c = SampleCache::new(1000, 100);
        assert!(!c.insert(key(1), sample(51)), "102 bytes > 100");
        assert!(!c.contains(&key(1)));
        assert!(c.insert(key(2), sample(50)), "100 bytes fit");
        let st = c.stats();
        assert_eq!((st.oversized, st.entries, st.bytes), (1, 1, 100));
    }

    /// Above the total cap the least recently used entries go first.
    #[test]
    fn lru_eviction_enforces_the_byte_cap() {
        let mut c = SampleCache::new(100, 100);
        assert!(c.insert(key(1), sample(20))); // 40 bytes
        assert!(c.insert(key(2), sample(20))); // 80
        assert!(c.get(&key(1)).is_some(), "1 is now more recent than 2");
        assert!(c.insert(key(3), sample(20))); // 120 > 100: evict 2
        assert!(c.contains(&key(1)) && !c.contains(&key(2)) && c.contains(&key(3)));
        assert_eq!(c.stats().bytes, 80);
        assert!(c.insert(key(4), sample(50))); // 180: evict 1 then 3
        assert!(!c.contains(&key(1)) && !c.contains(&key(3)) && c.contains(&key(4)));
        let st = c.stats();
        assert_eq!((st.evictions, st.entries, st.bytes), (3, 1, 100));
    }

    /// Re-inserting a key replaces it without double counting.
    #[test]
    fn reinsert_replaces_the_entry() {
        let mut c = SampleCache::new(100, 100);
        assert!(c.insert(key(1), sample(20)));
        assert!(c.insert(key(1), sample(30)));
        let st = c.stats();
        assert_eq!((st.entries, st.bytes, st.evictions), (1, 60, 0));
    }

    /// Zero keys (path or test sources) never cache; the deterministic mode
    /// never caches (differential runs decode on every play, as the original).
    /// No other test of this crate reads the deterministic switch.
    #[test]
    fn zero_keys_and_deterministic_mode_are_not_cached() {
        assert!(!enabled_for(&ResourceKey { type_id: 0, group_id: 0, instance_id: 0 }));
        assert!(enabled_for(&res(1)));
        framework::clock::set_deterministic(true);
        let on = enabled_for(&res(1));
        framework::clock::set_deterministic(false);
        assert!(!on);
    }
}
