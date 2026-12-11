//! Exists only in Avenue, below the game's interfaces, with no counterpart in the game itself: the `Send + Sync` record reader that the model loader's pre-decode worker uses (`av_render::model_background_loader::port_predecode::set_port_async_reader`), and the thread-safe cache of records that worker has decompressed, which [`super::PackedFileSegment`]'s record read checks before running QFS.
//! Records are normally read and decompressed on the main thread. The segments are `Rc` state on the game thread, so the pre-decode worker cannot touch them. Each successful `Open` of a packed file instead publishes its index here (path, record offsets and sizes, the compressed set), and the worker reads the spans through its own read-only file handles.
//! Whatever the worker decompresses goes into one LRU keyed by (open id, key), the key of the game thread's own [`super::DecodedCache`], so the game thread's next read of that record is a copy, not a QFS run. The bytes are exactly what a direct read produces (the same span, the same `framework::refpack::decompress` of the stream after the 4-byte size), so where they come from never changes what the game sees.
//! Invalidation follows the game thread's cache: `Close` and a writer opening the path ([`super::note_path_written`]) revoke the open id first, and the worker stores a result only while its open id is still live (checked under the same lock), so no bytes of a file a writer touches are ever served.
//! Off unless the host turns it on ([`install_async_reader`]): deterministic mode and automated runs never do, so they stay single-threaded and publish nothing.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::iface::ResourceKey;
use crate::model_background_loader::port_predecode::{PortAsyncReader, PortTgi, set_port_async_reader};

/// The shared cache's budget (decompressed bytes); past it the oldest entries go.
pub const SHARED_DECODED_BYTES: usize = 128 << 20;
/// Records larger than this are not kept (one record must not flush the cache).
const SHARED_MAX_ENTRY: usize = SHARED_DECODED_BYTES / 8;
/// File handles the worker keeps open at most (a plugin folder has thousands of files).
const MAX_OPEN_FILES: usize = 64;

static ENABLED: AtomicBool = AtomicBool::new(false);
static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
/// The worker's read-only handles, by open id. Never locked together with [`SHARED`].
static FILES: Mutex<Option<HashMap<u64, File>>> = Mutex::new(None);

/// Where one record lies (a published index entry).
#[derive(Clone)]
struct Loc {
    open_id: u64,
    path: Arc<str>,
    /// fileStartingOffset + the record's offset.
    at: u64,
    size: u32,
    /// In the open's compressed set (DIR record).
    compressed: bool,
}

/// The cached file bytes by (open id, key), with the use tick of each entry.
type Cache = HashMap<(u64, ResourceKey), (Arc<[u8]>, u64)>;

#[derive(Default)]
struct Shared {
    /// The last opened file listing a key wins (a plugin over the base files); a miss only costs the
    /// game thread its own read, since the cache is keyed by the open the game thread reads.
    index: HashMap<ResourceKey, Loc>,
    /// Open ids whose file is open and unwritten, with their path.
    live: HashMap<u64, Arc<str>>,
    cache: Cache,
    /// Use tick -> entry, oldest first.
    order: BTreeMap<u64, (u64, ResourceKey)>,
    bytes: usize,
    clock: u64,
}

impl Shared {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn get(&mut self, id: u64, key: &ResourceKey) -> Option<Arc<[u8]>> {
        let t = self.tick();
        let (bytes, used) = self.cache.get_mut(&(id, *key))?;
        let old = std::mem::replace(used, t);
        let bytes = bytes.clone();
        self.order.remove(&old);
        self.order.insert(t, (id, *key));
        Some(bytes)
    }

    fn put(&mut self, id: u64, key: &ResourceKey, bytes: Arc<[u8]>) {
        if bytes.len() > SHARED_MAX_ENTRY || !self.live.contains_key(&id) || self.cache.contains_key(&(id, *key)) {
            return;
        }
        let t = self.tick();
        self.bytes += bytes.len();
        self.cache.insert((id, *key), (bytes, t));
        self.order.insert(t, (id, *key));
        while self.bytes > SHARED_DECODED_BYTES {
            let Some((_, k)) = self.order.pop_first() else { break };
            if let Some((b, _)) = self.cache.remove(&k) {
                self.bytes -= b.len();
            }
        }
    }

    fn revoke(&mut self, id: u64) {
        if self.live.remove(&id).is_none() {
            return;
        }
        // order-free: retain by a per-entry predicate; which entries stay does not depend on the visit order.
        self.index.retain(|_, l| l.open_id != id);
        let mut gone = 0;
        let order = &mut self.order;
        // order-free: drops every entry of the open; the byte total and the LRU removals do not depend on the visit order.
        self.cache.retain(|(i, _), (b, t)| {
            if *i != id {
                return true;
            }
            gone += b.len();
            order.remove(t);
            false
        });
        self.bytes -= gone;
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with_shared<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    f(lock(&SHARED).get_or_insert_with(Shared::default))
}

fn forget_files(ids: &[u64]) {
    if let Some(files) = lock(&FILES).as_mut() {
        for id in ids {
            files.remove(id);
        }
    }
}

/// Whether the shared reader is on (the host turned it on for live play).
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

/// Turns the shared reader on or off. Off drops everything published and cached.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Release);
    if !on {
        *lock(&SHARED) = None;
        *lock(&FILES) = None;
    }
}

/// The host's switch (live play only: `!automated_run() && !deterministic()`): on, the pre-decode worker reads
/// through [`read_for_worker`] and the packed files opened from now on publish their index; off, neither.
pub fn install_async_reader(on: bool) {
    set_enabled(on);
    let reader: Option<PortAsyncReader> = on.then(|| Arc::new(read_for_worker) as PortAsyncReader);
    set_port_async_reader(reader);
}

/// A packed file's successful `Open`: its records (key, offset from fileStartingOffset `start`, stored size) and
/// its compressed set, published for the worker. The DIR record is not published.
pub(crate) fn publish(
    open_id: u64,
    path: &str,
    start: u32,
    records: impl Iterator<Item = (ResourceKey, u32, u32)>,
    compressed: impl Fn(&ResourceKey) -> bool,
) {
    if !enabled() || open_id == 0 {
        return;
    }
    let path: Arc<str> = Arc::from(path);
    with_shared(|s| {
        s.live.insert(open_id, path.clone());
        for (key, offset, size) in records {
            let loc = Loc {
                open_id,
                path: path.clone(),
                at: u64::from(start) + u64::from(offset),
                size,
                compressed: compressed(&key),
            };
            s.index.insert(key, loc);
        }
    });
}

/// `Close` of the open `open_id`: its index entries and cached bytes go, and nothing more is stored for it.
pub(crate) fn revoke(open_id: u64) {
    if !enabled() || open_id == 0 {
        return;
    }
    with_shared(|s| s.revoke(open_id));
    forget_files(&[open_id]);
}

/// A writer is about to open `path`: every open of it is revoked (see [`revoke`]).
pub(crate) fn revoke_path(path: &str) {
    if !enabled() {
        return;
    }
    let ids = with_shared(|s| {
        // order-free: every open of the path is dropped; the end state does not depend on the order.
        let ids: Vec<u64> = s.live.iter().filter(|(_, p)| &***p == path).map(|(i, _)| *i).collect();
        for id in &ids {
            s.revoke(*id);
        }
        ids
    });
    forget_files(&ids);
}

/// The game thread's read: the bytes the worker decompressed for (open, key), if it did.
pub(crate) fn cached(open_id: u64, key: &ResourceKey) -> Option<Arc<[u8]>> {
    if !enabled() || open_id == 0 {
        return None;
    }
    with_shared(|s| s.get(open_id, key))
}

/// `ReadFileSpan` of `loc` through the worker's own handle of the file.
fn read_span(loc: &Loc) -> Option<Vec<u8>> {
    let mut files = lock(&FILES);
    let files = files.get_or_insert_with(HashMap::new);
    if !files.contains_key(&loc.open_id) {
        if files.len() >= MAX_OPEN_FILES {
            files.clear();
        }
        files.insert(loc.open_id, File::open(&*loc.path).ok()?);
    }
    let f = files.get_mut(&loc.open_id)?;
    let mut buf = vec![0u8; loc.size as usize];
    f.seek(SeekFrom::Start(loc.at)).ok()?;
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// The reader the pre-decode worker calls ([`PortAsyncReader`], any thread): the record of `tgi` in the last opened
/// file listing it. A compressed record is decompressed here exactly as `DoReadRecord` does (the stream after the
/// 4-byte size), stored in the shared cache for the game thread, and returned decompressed; a plain one is returned
/// as stored. Decompressed bytes that would themselves pass for a QFS stream are returned as the stored stream
/// instead, so the worker's `port_predecode_entry` decompresses that once and gets the same bytes.
pub fn read_for_worker(tgi: PortTgi) -> Option<Vec<u8>> {
    if !enabled() {
        return None;
    }
    let key = ResourceKey { type_id: tgi.0, group_id: tgi.1, instance_id: tgi.2 };
    let (loc, hit) = with_shared(|s| {
        let loc = s.index.get(&key)?.clone();
        let hit = if loc.compressed { s.get(loc.open_id, &key) } else { None };
        Some((loc, hit))
    })?;
    if let Some(bytes) = hit {
        return Some(bytes.to_vec());
    }
    let raw = read_span(&loc)?;
    if !loc.compressed || raw.len() < 9 || !framework::refpack::is_compressed(&raw[4..]) {
        return Some(raw);
    }
    let Some(out) = framework::refpack::decompress_like_game(&raw[4..]) else { return Some(raw[4..].to_vec()) };
    let out: Arc<[u8]> = out.into();
    with_shared(|s| s.put(loc.open_id, &key, out.clone()));
    if framework::refpack::is_compressed(&out) { Some(raw[4..].to_vec()) } else { Some(out.to_vec()) }
}
