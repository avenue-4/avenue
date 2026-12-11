//! Stand-ins for the persist objects the boot creates: the resource manager, and the segments
//! registered for a single .dat/.sc4 file ([`PackedFileFace`]) and for a directory of .dat files
//! ([`DirectoryFilesSegment`]). The directory segment is not the one that indexes loose files.
//! The manager is [`persist::PersistResourceManagerImpl`]. [`ResourceManager`] is the app's thin face
//! over it (`crate::iface`), and segments are registered in it through their persist segment faces
//! ([`PackedFileFace`], [`DirectoryFilesSegment`]). The rules the screens depend on:
//! - Segments are kept in a deque. Registering a segment at the front first removes any existing
//!   entry for it, so the segment registered last is asked first. Lookups (test, find, list) walk
//!   the segments from the front.
//! - Inside one packed file the index is ordered by instance, then group, then type, all unsigned.
//!   When a key is duplicated, the first index entry wins. Key listings use this order, and the DIR
//!   record (type 0xe86b1eef) is never listed.
//! - A directory segment opens every `*.dat` (case-insensitive match) in its tree: readdir order,
//!   files before subdirectories, and only the top level when the path has no trailing '/'
//!   ([`read_directory_file_entries_recursive`]). Each key maps to the file that listed it last, so a
//!   later file wins. Its key list is the files' lists concatenated, duplicates included.
//! - The factory table keeps the class id for each resource type. Lookup answers the first class
//!   registered for the type.
//!   Differences from the original game:
//! - `GetResource` returns only the record bytes from the segment `FindDBSegment` picks. There is no
//!   caching and no factory requirement, since neither resource objects nor COM factories exist here.
//! - `RegisterObjectFactory` with a null factory records the (type, class) pair and returns true. No
//!   COM class lookup is made.
//! - Compressed records are decompressed with `framework::refpack` (4-byte size prefix, then QFS),
//!   the same way as [`persist::DBPF::read_entry`]. No separate decompression routine exists here.
//! - `get_resource_key_list` lists every key of every segment, front first, each segment in its own
//!   order, duplicates kept. The iface doc says there are no duplicates, but this keeps them. There
//!   is no list of cache contents, since there are no cache strategies.
//! - Segments are read-only. Opening for write and `WriteRecord` fail, and the boot opens segments
//!   read-only. `ForceGarbageCollection` has nothing to collect and returns false.
//! - Record locks are not needed on the single UI thread.
//! - Performance (same bytes): decompressed bytes of compressed records are kept in a bounded LRU
//!   ([`DECODED_CACHE_BYTES`], [`DecodedCache`]) keyed by (file open, key), so a repeat read skips
//!   file I/O and QFS. An entry belongs to one open of one file. `Close` drops its entries, a reopen
//!   gets a new open id, and opening a segment for writing on a path drops that path's entries
//!   ([`invalidate_decoded_path`]). A read therefore never sees bytes older than the file.

use framework::collections::HashMap;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::rc::{Rc, Weak};

use persist::iface::note_segment_mutation;
use persist::iface::{
    EngineString, Object, PersistDBRecord, PersistDBSegment as PDBSegment, PersistResourceKey,
    PersistResourceKeyFilter, PersistResourceKeyListInterface, PersistResourceManagerInterface as _,
};

use crate::db_segment::DBSegmentPackedFile;
use framework::cast::*;

use crate::iface::{PersistDBSegment, PersistResourceManagerInterface, ResourceKey, SegmentRef};

/// kPackedFileHeaderFileIdentifier: "DBPF".
const PACKED_FILE_IDENTIFIER: [u8; 4] = *b"DBPF";
/// The directory-of-compressed-records key (`ReadCompressedSetRecord`, :1474:
/// 0xe86b1eef, 0xe86b1eef, 0x286b1f03).
const DIR_KEY: ResourceKey = ResourceKey { type_id: 0xe86b1eef, group_id: 0xe86b1eef, instance_id: 0x286b1f03 };
/// The 16-byte marker looked for in front of an embedded "DBPF" header: 0x80, then the bytes of 0x6c03248fec889d7f >> 8 and 0x2277cf5b5631a6c9.
const EMBEDDED_HEADER_MARKER: [u8; 16] =
    [0x80, 0x9d, 0x88, 0xec, 0x8f, 0x24, 0x03, 0x6c, 0xc9, 0xa6, 0x31, 0x56, 0x5b, 0xcf, 0x77, 0x22];

/// The decompressed-bytes cache's budget (both modes: it only skips work, the bytes are the same).
pub const DECODED_CACHE_BYTES: usize = 256 << 20;
/// Records larger than this are not cached (one record must not flush the whole cache).
const DECODED_CACHE_MAX_ENTRY: usize = DECODED_CACHE_BYTES / 8;

/// A decoded record's bytes and the tick of its last use.
type DecodedEntry = (Rc<[u8]>, u64);

/// The LRU of decompressed record bytes: (open id, key) -> bytes, evicted oldest first past
/// [`DECODED_CACHE_BYTES`].
#[derive(Default)]
pub(crate) struct DecodedCache {
    map: HashMap<(u64, ResourceKey), DecodedEntry>,
    /// Use tick -> entry, oldest first.
    order: BTreeMap<u64, (u64, ResourceKey)>,
    /// Open id -> the file's path (for [`invalidate_decoded_path`]).
    paths: HashMap<u64, String>,
    bytes: usize,
    clock: u64,
}

impl DecodedCache {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// A new open id, unique in the process (the worker's shared cache, [`async_reader`], is keyed by it too).
    fn new_open_id(&mut self, path: &str) -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        self.paths.insert(id, path.to_string());
        id
    }

    fn get(&mut self, id: u64, key: &ResourceKey) -> Option<Rc<[u8]>> {
        let t = self.tick();
        let (bytes, used) = self.map.get_mut(&(id, *key))?;
        let old = std::mem::replace(used, t);
        let bytes = bytes.clone();
        self.order.remove(&old);
        self.order.insert(t, (id, *key));
        Some(bytes)
    }

    fn put(&mut self, id: u64, key: &ResourceKey, bytes: &[u8]) {
        if bytes.len() > DECODED_CACHE_MAX_ENTRY || self.map.contains_key(&(id, *key)) {
            return;
        }
        let t = self.tick();
        self.bytes += bytes.len();
        self.map.insert((id, *key), (Rc::from(bytes), t));
        self.order.insert(t, (id, *key));
        while self.bytes > DECODED_CACHE_BYTES {
            let Some((_, k)) = self.order.pop_first() else { break };
            if let Some((b, _)) = self.map.remove(&k) {
                self.bytes -= b.len();
            }
        }
    }

    fn forget_open(&mut self, id: u64) {
        self.paths.remove(&id);
        let mut gone = 0;
        // order-free: drops every entry of the open; the byte total and the LRU removals do not depend on the visit order.
        self.map.retain(|(i, _), (b, t)| {
            if *i != id {
                return true;
            }
            gone += b.len();
            self.order.remove(t);
            false
        });
        self.bytes -= gone;
    }

    fn forget_path(&mut self, path: &str) {
        // order-free: every open of the path is dropped; the end state does not depend on the order.
        let ids: Vec<u64> = self.paths.iter().filter(|(_, p)| p.as_str() == path).map(|(i, _)| *i).collect();
        for id in ids {
            self.forget_open(id);
        }
    }
}

thread_local! {
    static DECODED: RefCell<DecodedCache> = RefCell::new(DecodedCache::default());
    /// This exists only in Avenue: the open states that hold a memory map (see [`mmap`]), for
    /// [`note_path_written`].
    static MAPPED: RefCell<PrunedMap<Weak<PackedFileState>>> = RefCell::new(PrunedMap::default());
    /// This exists only in Avenue: paths a `PackedFileWriter` opened on this thread; never
    /// memory-mapped again, since the writer may truncate them in place.
    static WRITTEN_PATHS: RefCell<std::collections::HashSet<String>> =
        RefCell::new(std::collections::HashSet::new());
    /// QFS decompressions run by [`PackedFileSegment`] reads (the tests' cache-hit counter).
    static QFS_DECOMPRESSIONS: Cell<u64> = const { Cell::new(0) };
}

fn with_decoded<R>(f: impl FnOnce(&mut DecodedCache) -> R) -> Option<R> {
    DECODED.try_with(|c| f(&mut c.borrow_mut())).ok()
}

/// Drops the cached decompressed bytes of every open of `path` (a writer changed the file).
pub(crate) fn invalidate_decoded_path(path: &str) {
    with_decoded(|c| c.forget_path(path));
    note_path_written(path);
}

/// This exists only in Avenue: `path` is (about to be) opened by a writer. Every live memory map of
/// the path is dropped (its readers go back to `File::read`) and the path is never mapped again on
/// this thread, so a writer's in-place truncation never leaves a mapping past the end of the file.
/// Call it before the writer touches the file.
pub(crate) fn note_path_written(path: &str) {
    read_cache::evict(path);
    async_reader::revoke_path(path);
    let _ = WRITTEN_PATHS.try_with(|w| w.borrow_mut().insert(path.to_string()));
    let _ = MAPPED.try_with(|m| {
        // order-free: every mapping of the path is dropped, whatever the visit order.
        m.borrow_mut().entries.retain(|_, w| {
            let Some(st) = w.upgrade() else { return false };
            if *st.path.borrow() == path {
                // The reads go back to file reads, served by the bounded read-handle cache.
                st.map.borrow_mut().take();
                return false;
            }
            st.map.borrow().is_some()
        });
    });
}

/// This exists only in Avenue: reports the first plugin file that could not be opened (typically
/// "too many open files"), so plugins are not dropped without a trace.
fn log_open_failure_once(path: &str, e: &std::io::Error) {
    static LOGGED: std::sync::Once = std::sync::Once::new();
    LOGGED.call_once(|| crate::log_line!("res: cannot open {path}: {e}; further open failures are not logged"));
}

/// This exists only in Avenue: records that `st` holds a memory map, for [`note_path_written`].
fn note_mapped(st: &Rc<PackedFileState>) {
    let _ = MAPPED.try_with(|m| {
        // Closed or dropped states leave the map as it grows.
        m.borrow_mut().insert(Rc::as_ptr(st).cast::<()>(), Rc::downgrade(st), |w| {
            w.upgrade().is_some_and(|o| o.map.borrow().is_some())
        });
    });
}

/// This exists only in Avenue: the open of `seg` reads through a memory map.
#[cfg(test)]
pub(crate) fn is_mapped(seg: &PackedFileSegment) -> bool {
    seg.st().map.borrow().is_some()
}

/// The QFS decompressions the packed-file reads of this thread ran so far.
#[cfg(test)]
pub(crate) fn qfs_decompressions() -> u64 {
    QFS_DECOMPRESSIONS.with(Cell::get)
}

/// A map from object address to a weak entry that drops its dead entries each time it doubles, so
/// that filling it costs linear time.
struct PrunedMap<V> {
    entries: HashMap<*const (), V>,
    prune_at: usize,
}

// Written out: a derived `Default` would require one of `V`.
impl<V> Default for PrunedMap<V> {
    fn default() -> Self {
        Self { entries: HashMap::default(), prune_at: 0 }
    }
}

impl<V> PrunedMap<V> {
    fn insert(&mut self, address: *const (), value: V, alive: impl Fn(&V) -> bool) {
        if self.entries.len() >= self.prune_at {
            // order-free: removes every dead entry.
            self.entries.retain(|_, v| alive(v));
            self.prune_at = (self.entries.len() * 2).max(64);
        }
        self.entries.insert(address, value);
    }
}

// ---------------------------------------------------------------------------
// PersistResourceManagerImpl
// ---------------------------------------------------------------------------

thread_local! {
    /// The segments made here (data pointer -> object), so the app's face of a segment
    /// (`crate::iface::SegmentRef`, no interface lookup) can be told apart: a packed file or a
    /// multi-packed directory.
    static APP_SEGMENTS: RefCell<PrunedMap<AppSegmentWeak>> = RefCell::new(PrunedMap::default());
    /// The app resource managers alive (their persist manager), for [`persist_rm_of`].
    static MANAGERS: RefCell<Vec<Weak<ResourceManager>>> = const { RefCell::new(Vec::new()) };
}

/// One of the two app segment types made here, weakly held by [`APP_SEGMENTS`].
enum AppSegmentWeak {
    Packed(Weak<PackedFileSegment>),
    Directory(Weak<DirectoryFilesSegment>),
}

/// One of the two app segment types made here.
enum AppSegmentObject {
    Packed(Rc<PackedFileSegment>),
    Directory(Rc<DirectoryFilesSegment>),
}

impl AppSegmentWeak {
    fn alive(&self) -> bool {
        match self {
            AppSegmentWeak::Packed(w) => w.strong_count() > 0,
            AppSegmentWeak::Directory(w) => w.strong_count() > 0,
        }
    }

    fn upgrade(&self) -> Option<AppSegmentObject> {
        match self {
            AppSegmentWeak::Packed(w) => w.upgrade().map(AppSegmentObject::Packed),
            AppSegmentWeak::Directory(w) => w.upgrade().map(AppSegmentObject::Directory),
        }
    }
}

fn note_app_segment(obj: AppSegmentWeak, segment_ptr: *const ()) {
    let _ = APP_SEGMENTS.try_with(|v| {
        v.borrow_mut().insert(segment_ptr, obj, AppSegmentWeak::alive);
    });
}

fn app_segment_object(seg: &SegmentRef) -> Option<AppSegmentObject> {
    let ptr = Rc::as_ptr(seg).cast::<()>();
    APP_SEGMENTS.try_with(|v| v.borrow().entries.get(&ptr).and_then(AppSegmentWeak::upgrade)).ok().flatten()
}

/// The persist resource manager under the app's face: `persist::PersistResourceManagerImpl` (service
/// 0x056b906e, CLSID 0x656b8f27) is the manager; this is the thin face the app's readers
/// (`crate::iface::PersistResourceManagerInterface`) call. Every slot goes to the persist manager.
///
/// Differences from the original game (structure):
/// - The app's segments (`crate::iface::SegmentRef`) are registered in the persist manager as their
///   persist segment face: a packed file as a [`PackedFileFace`] (a packed file segment on the same
///   file state), a directory as the [`DirectoryFilesSegment`] itself (the directory segment type).
///   Any other app segment (test fakes) goes through [`AppSegmentFace`].
/// - `get_resource_data` (the record bytes) is `FindDBSegment` + `GetRecordSize` + `ReadRecord` on
///   the persist manager's segment; `GetResource` proper (the resource objects of the factories) is
///   the persist manager's own.
/// - RegisterObjectFactory(clsid, type, null) is the persist manager's: COM's class object for
///   the CLSID, false when COM has none (the old stand-in kept every pair).
pub struct ResourceManager {
    rm: Rc<persist::PersistResourceManagerImpl>,
    /// The app face and the persist face of every segment registered through this face.
    faces: RefCell<Faces>,
}

/// The two faces of each registered segment, found by the address of either one. The map holds a
/// reference to both, so an address is never reused while it is a key.
#[derive(Default)]
struct Faces {
    /// App segment address to its persist face.
    by_segment: HashMap<*const (), Rc<dyn PDBSegment>>,
    /// Persist face address to its app segment.
    by_face: HashMap<*const (), SegmentRef>,
}

impl Faces {
    fn face(&self, seg: &SegmentRef) -> Option<Rc<dyn PDBSegment>> {
        self.by_segment.get(&Rc::as_ptr(seg).cast::<()>()).cloned()
    }
}

impl ResourceManager {
    pub fn new() -> Rc<Self> {
        let me = Rc::new(ResourceManager { rm: persist::PersistResourceManagerImpl::new(), faces: RefCell::default() });
        let _ = MANAGERS.try_with(|v| {
            let mut v = v.borrow_mut();
            v.retain(|w| w.strong_count() > 0);
            v.push(Rc::downgrade(&me));
        });
        me
    }

    /// The persist PersistResourceManagerImpl (what `SL::spRM` points to).
    pub fn persist(&self) -> Rc<persist::PersistResourceManagerImpl> {
        self.rm.clone()
    }

    /// The persist face of an app segment (made once, kept with it).
    fn face_of(&self, seg: &SegmentRef) -> Rc<dyn PDBSegment> {
        if let Some(f) = self.faces.borrow().face(seg) {
            return f;
        }
        let face: Rc<dyn PDBSegment> = match app_segment_object(seg) {
            Some(AppSegmentObject::Packed(p)) => PackedFileFace::over(&p),
            Some(AppSegmentObject::Directory(d)) => d,
            None => AppSegmentFace::new(seg.clone()),
        };
        let mut faces = self.faces.borrow_mut();
        faces.by_segment.insert(Rc::as_ptr(seg).cast::<()>(), face.clone());
        faces.by_face.insert(Rc::as_ptr(&face).cast::<()>(), seg.clone());
        face
    }

    fn app_segment_of(&self, face: &Rc<dyn PDBSegment>) -> Option<SegmentRef> {
        self.faces.borrow().by_face.get(&Rc::as_ptr(face).cast::<()>()).cloned()
    }

    /// Registers a segment at the front of the lookup order, unregistering it first if it is already present, so it is consulted before the others.
    // Callers hand over an owned segment handle.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "public method; callers in other crates pass the segment by value"
    )]
    pub fn register_db_segment_front(&self, seg: SegmentRef) -> bool {
        let f = self.face_of(&seg);
        self.rm.register_db_segment_front(&f)
    }

    /// Registers a segment at the back of the lookup order, so it is consulted after the others.
    // Callers hand over an owned segment handle.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "public method; callers in other crates pass the segment by value"
    )]
    pub fn register_db_segment_back(&self, seg: SegmentRef) -> bool {
        let f = self.face_of(&seg);
        self.rm.register_db_segment_back(&f)
    }

    /// Finds the segment that holds `key`, as the app's face of it (`None` for a segment registered without one, e.g. a city's DB segment).
    pub fn find_db_segment(&self, key: &ResourceKey) -> Option<SegmentRef> {
        self.app_segment_of(&self.rm.find_db_segment(key)?)
    }
}

/// The app's resource manager as registered in the framework ([`register_service_faces`]); `None`
/// while it is not registered.
pub fn resource_manager_service() -> Option<Rc<dyn PersistResourceManagerInterface>> {
    av_iface::prelude::ctx().service_face::<dyn PersistResourceManagerInterface>(
        crate::ids::SID_RESOURCE_MANAGER,
        crate::ids::IID_IGZPERSISTRESOURCEMANAGER,
    )
}

/// Registers the two faces that system-service lookups return for the app's resource manager: the app's own trait ([`resource_manager_service`]) and the persist manager behind it, `persist::iface::PersistResourceManagerInterface`, which the game context's typed lookup (`ctx().service`) yields.
pub fn register_service_faces(rm: &Rc<ResourceManager>) {
    let face: Rc<dyn PersistResourceManagerInterface> = rm.clone();
    av_iface::prelude::ctx().add_service_face_any(
        crate::ids::SID_RESOURCE_MANAGER,
        crate::ids::IID_IGZPERSISTRESOURCEMANAGER,
        face,
    );
    let persist_face: Rc<dyn persist::iface::PersistResourceManagerInterface> = rm.rm.clone();
    av_iface::prelude::ctx().add_service_face::<dyn persist::iface::PersistResourceManagerInterface>(
        crate::ids::SID_RESOURCE_MANAGER,
        persist_face,
    );
}

/// The persist manager behind an app resource manager face (`None` for another implementer).
pub fn persist_rm_of(rm: &Rc<dyn PersistResourceManagerInterface>) -> Option<Rc<persist::PersistResourceManagerImpl>> {
    let p = Rc::as_ptr(rm).cast::<()>();
    MANAGERS
        .try_with(|v| {
            v.borrow()
                .iter()
                .filter_map(std::rc::Weak::upgrade)
                .find(|m| Rc::as_ptr(m).cast::<()>() == p)
                .map(|m| m.rm.clone())
        })
        .ok()
        .flatten()
}

/// The largest record read into memory in one piece.
const MAX_RECORD_SIZE: u32 = 256 << 20;

/// False for the "no record" size and for sizes no real record reaches, so a corrupt directory entry
/// cannot request a multi-gigabyte buffer.
fn record_size_is_sane(size: u32) -> bool {
    size != u32::MAX && size <= MAX_RECORD_SIZE
}

/// True when an index of `count` 20-byte entries at `start + index_offset` fits inside a file of `len` bytes.
fn index_fits_in_file(count: u32, start: u32, index_offset: u32, len: u64) -> bool {
    let avail = len.saturating_sub(u64::from(start) + u64::from(index_offset));
    u64::from(count) * 20 <= avail
}

/// The record bytes of `key` in a persist segment: `GetRecordSize` then `ReadRecord` into a buffer
/// of that size; -1 from either is no record.
pub fn read_segment_record(seg: &dyn PDBSegment, key: &ResourceKey) -> Option<Vec<u8>> {
    let size = seg.get_record_size(key);
    if !record_size_is_sane(size) {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let mut n = size;
    if seg.read_record(key, buf.as_mut_ptr().cast::<c_void>(), &mut n) == u32::MAX {
        return None;
    }
    buf.truncate(n as usize);
    Some(buf)
}

impl PersistResourceManagerInterface for ResourceManager {
    /// Finds the segment for `key` and reads its record bytes via [`read_segment_record`].
    fn get_resource_data(&self, key: &ResourceKey) -> Option<Vec<u8>> {
        read_segment_record(&*self.rm.find_db_segment(key)?, key)
    }
    /// Reports whether any segment holds `key`.
    fn test_for_key(&self, key: &ResourceKey) -> bool {
        self.rm.test_for_key(key)
    }
    /// Lists the keys of every segment, optionally only those of `type_id`.
    fn get_resource_key_list(&self, type_id: Option<u32>) -> Vec<ResourceKey> {
        let out = match type_id {
            Some(t) => self.rm.get_available_resource_list_for_type(t),
            None => self.rm.get_available_resource_list(None),
        };
        out.map(|l| (0..l.size()).map(|i| l.get_key(i)).collect()).unwrap_or_default()
    }
    /// Records the (type, class) pair for a resource type. A null factory is not resolved through COM; the pair is recorded and `true` is returned.
    fn register_object_factory(
        &self,
        clsid: u32,
        type_id: u32,
        factory: Option<&Rc<dyn persist::iface::PersistResourceFactory>>,
    ) -> bool {
        self.rm.register_object_factory(clsid, type_id, factory)
    }
    /// Returns the first class id registered for `type_id`, if any.
    fn find_object_factory(&self, type_id: u32) -> Option<u32> {
        self.rm.factory_clsid_for_type(type_id)
    }
    /// Registers a segment; same as [`register_db_segment_front`].
    fn register_db_segment(&self, seg: SegmentRef) -> bool {
        self.register_db_segment_front(seg)
    }
    /// Registers a segment at the back of the lookup order.
    fn register_db_segment_back(&self, seg: SegmentRef) -> bool {
        ResourceManager::register_db_segment_back(self, seg)
    }
    /// Removes a segment from the lookup order.
    fn unregister_db_segment(&self, seg: &SegmentRef) -> bool {
        let face = self.faces.borrow().face(seg);
        match face {
            Some(f) => self.rm.unregister_db_segment(&f),
            None => false,
        }
    }
    /// Returns how many segments are registered.
    fn get_segment_count(&self) -> u32 {
        self.rm.get_segment_count()
    }
    /// Returns the segment at position `i` in lookup order, as the app's face (`None` for a segment registered without one).
    fn get_segment_by_index(&self, i: u32) -> Option<SegmentRef> {
        let f = self.rm.get_segment_by_index(i)?;
        self.app_segment_of(&f)
    }
    /// Nothing is cached, so there is nothing to collect; returns false.
    fn force_garbage_collection(&self) -> bool {
        self.rm.force_garbage_collection()
    }
}

// ---------------------------------------------------------------------------
// The persist faces of the app's segments
// ---------------------------------------------------------------------------

/// Lists the keys of this packed file in index order (`KeyTGIOrder`), skipping the DIR record type (0xe86b1eef). Returns 0 when the file is closed (no read or write mode bits). Otherwise each key the filter accepts (if there is one) is added to the list when there is one, and counted.
pub(crate) fn packed_file_key_list(
    seg: &PackedFileSegment,
    list: Option<&dyn PersistResourceKeyListInterface>,
    filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
) -> u32 {
    let st = seg.st();
    if st.core.get().mode.trailing_zeros() >= 2 {
        return 0;
    }
    let keys: Vec<ResourceKey> = st.index.borrow().values().map(|r| r.key).collect();
    let mut n = 0;
    for k in keys {
        if k.type_id != DIR_KEY.type_id && filter.is_none_or(|f| f.is_key_included(&k)) {
            if let Some(l) = list {
                l.insert(&k);
            }
            n += 1;
        }
    }
    n
}

/// The packed-file segment the resource manager holds for an app file: [`crate::db_segment::DBSegmentPackedFile`] (records, open/close) over the same file state, with its key listing implemented here.
pub struct PackedFileFace {
    gz: Rc<DBSegmentPackedFile>,
}

impl PackedFileFace {
    /// The face of `seg` (one file, two handles: see [`PackedFileSegment`]).
    pub fn over(seg: &PackedFileSegment) -> Rc<Self> {
        let gz = DBSegmentPackedFile::new();
        gz.inner.share_state_of(seg);
        Self::with(gz)
    }

    /// The face of a DBSegmentPackedFile.
    pub fn with(gz: Rc<DBSegmentPackedFile>) -> Rc<Self> {
        Rc::new(PackedFileFace { gz })
    }

    pub fn packed_file(&self) -> &Rc<DBSegmentPackedFile> {
        &self.gz
    }
}

impl Object for PackedFileFace {
    // Answers interface queries for the persist segment interface (0x656b8f0c) and the base unknown interface (1).
    framework::interfaces! { PackedFileFace {
        dyn PDBSegment,
        dyn Object,
    } }
}

impl PDBSegment for PackedFileFace {
    framework::delegate! { to self.gz;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
        fn open(&self, write: bool, create: bool) -> bool;
    }
    fn is_open(&self) -> bool {
        PDBSegment::is_open(&*self.gz)
    }
    fn close(&self) -> u32 {
        PDBSegment::close(&*self.gz)
    }
    fn flush(&self) -> bool {
        self.gz.flush()
    }
    fn get_path(&self, out: &mut EngineString) {
        PDBSegment::get_path(&*self.gz, out);
    }
    fn set_path(&self, path: &EngineString) -> u32 {
        PDBSegment::set_path(&*self.gz, path)
    }
    framework::delegate! { to self.gz;
        fn lock(&self) -> bool;
        fn unlock(&self) -> bool;
    }
    fn get_segment_id(&self) -> u32 {
        PDBSegment::get_segment_id(&*self.gz)
    }
    fn set_segment_id(&self, segment_id: u32) -> bool {
        PDBSegment::set_segment_id(&*self.gz, segment_id)
    }
    fn get_record_count(&self, filter: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32 {
        PDBSegment::get_record_count(&*self.gz, filter)
    }
    /// Lists the packed file's keys; see [`packed_file_key_list`].
    fn get_resource_key_list(
        &self,
        out_list: Option<&Rc<dyn PersistResourceKeyListInterface>>,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> u32 {
        packed_file_key_list(&self.gz.inner, out_list.map(|l| &**l as &dyn PersistResourceKeyListInterface), filter)
    }
    /// Lists every key with no filter; returns whether any key was listed.
    fn get_resource_key_list_2(&self, list: &dyn PersistResourceKeyListInterface) -> bool {
        packed_file_key_list(&self.gz.inner, Some(list), None) != 0
    }
    fn test_for_record(&self, key: &PersistResourceKey) -> u32 {
        PDBSegment::test_for_record(&*self.gz, key)
    }
    fn for_each_static_key(&self, f: &mut dyn FnMut(PersistResourceKey)) -> bool {
        PDBSegment::for_each_static_key(&*self.gz, f)
    }
    fn get_record_size(&self, key: &PersistResourceKey) -> u32 {
        PDBSegment::get_record_size(&*self.gz, key)
    }
    framework::delegate! { to self.gz;
        fn open_record(&self, key: &PersistResourceKey, disposition: u32) -> Option<Rc<dyn PersistDBRecord>>;
        fn create_new_record(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>>;
        fn close_record(&self, record: Option<&Rc<dyn PersistDBRecord>>) -> u32;
        fn close_record_2(&self, record_slot: &mut Option<Rc<dyn PersistDBRecord>>) -> bool;
        fn abort_record(&self, record: Option<&Rc<dyn PersistDBRecord>>) -> u32;
        fn abort_record_2(&self, record_slot: &mut Option<Rc<dyn PersistDBRecord>>) -> bool;
        fn delete_record(&self, key: &PersistResourceKey) -> u32;
    }
    fn read_record(&self, key: &PersistResourceKey, buffer: *mut c_void, out_size: &mut u32) -> u32 {
        PDBSegment::read_record(&*self.gz, key, buffer, out_size)
    }
    fn write_record(&self, key: &PersistResourceKey, buffer: *mut c_void, buffer_len: u32) -> u32 {
        PDBSegment::write_record(&*self.gz, key, buffer, buffer_len)
    }
    fn init_2(&self, access: u32, dir: Option<&EngineString>, create: bool) -> bool {
        self.gz.init_2(access, dir, create)
    }
}

/// The PersistDBSegment face of an app segment of another type (the boot only makes
/// [`PackedFileSegment`]s and [`DirectoryFilesSegment`]s; this serves the tests' segments): the
/// app slots it has (test, size, read, key list, open/close, path, ID); no record objects.
pub struct AppSegmentFace {
    seg: SegmentRef,
}

impl AppSegmentFace {
    pub fn new(seg: SegmentRef) -> Rc<Self> {
        Rc::new(AppSegmentFace { seg })
    }
}

impl Object for AppSegmentFace {
    framework::interfaces! { AppSegmentFace {
        dyn PDBSegment,
        dyn Object,
    } }
}

impl PDBSegment for AppSegmentFace {
    framework::delegate! { to self.seg;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
        fn open(&self, write: bool, create: bool) -> bool;
        fn is_open(&self) -> bool;
    }
    fn close(&self) -> u32 {
        u32::from(self.seg.close())
    }
    fn flush(&self) -> bool {
        true
    }
    fn get_path(&self, out: &mut EngineString) {
        *out = EngineString::from_str(&self.seg.get_path());
    }
    fn set_path(&self, path: &EngineString) -> u32 {
        u32::from(self.seg.set_path(path.as_str()))
    }
    fn lock(&self) -> bool {
        true
    }
    fn unlock(&self) -> bool {
        true
    }
    framework::delegate! { to self.seg;
        fn get_segment_id(&self) -> u32;
        fn set_segment_id(&self, segment_id: u32) -> bool;
    }
    fn get_record_count(&self, filter: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32 {
        match filter {
            None => self.seg.get_record_count(),
            Some(f) => self.seg.get_resource_key_list().iter().filter(|k| f.is_key_included(k)).count().trunc::<u32>(),
        }
    }
    fn get_resource_key_list(
        &self,
        out_list: Option<&Rc<dyn PersistResourceKeyListInterface>>,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> u32 {
        let mut n = 0;
        for k in self.seg.get_resource_key_list() {
            if filter.is_none_or(|f| f.is_key_included(&k)) {
                if let Some(l) = out_list {
                    l.insert(&k);
                }
                n += 1;
            }
        }
        n
    }
    fn get_resource_key_list_2(&self, list: &dyn PersistResourceKeyListInterface) -> bool {
        let keys = self.seg.get_resource_key_list();
        for k in &keys {
            list.insert(k);
        }
        !keys.is_empty()
    }
    fn test_for_record(&self, key: &PersistResourceKey) -> u32 {
        u32::from(self.seg.test_for_record(key))
    }
    fn get_record_size(&self, key: &PersistResourceKey) -> u32 {
        self.seg.get_record_size(key).unwrap_or(u32::MAX)
    }
    /// Opens a record for the key. The app segment has no record objects of its own: read access (bit 1) gives an in-memory record holding the bytes, and write access (bit 2) gives a write record holding them (empty for a new key). A missing key opened read-only gives none. With no access bit, nothing is read.
    fn open_record(&self, key: &PersistResourceKey, access: u32) -> Option<Rc<dyn PersistDBRecord>> {
        if access.trailing_zeros() >= 2 {
            return None;
        }
        let bytes = self.seg.read_record(key);
        let rec = match (access & 2 != 0, bytes) {
            (true, b) => crate::db_segment::ReadRecord::detached(*key, b.unwrap_or_default(), true),
            (false, Some(b)) => crate::db_segment::ReadRecord::detached(*key, b, false),
            (false, None) => return None,
        };
        Some(rec as Rc<dyn PersistDBRecord>)
    }
    /// Creates a new empty write record for the key if the segment does not already hold it.
    fn create_new_record(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>> {
        if self.seg.test_for_record(key) {
            return None;
        }
        Some(crate::db_segment::ReadRecord::detached(*key, Vec::new(), true) as Rc<dyn PersistDBRecord>)
    }
    /// `CloseRecord`: a write record's bytes go to the segment (`WriteRecord`); a read record just
    /// closes.
    fn close_record(&self, record: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        let Some(r) = record else { return 0 };
        let Some(rec) = crate::db_segment::ReadRecord::concrete(r) else { return 0 };
        let bytes = rec.written_bytes();
        match bytes {
            Some(b) => u32::from(self.seg.write_record(&r.get_key(), &b)),
            None => 1,
        }
    }
    fn close_record_2(&self, _a0: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        false
    }
    fn abort_record(&self, _a0: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        0
    }
    fn abort_record_2(&self, _a0: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        false
    }
    fn delete_record(&self, _a0: &PersistResourceKey) -> u32 {
        0
    }
    /// A null buffer answers the record size (`GetRecordSize`: the DIR size of a compressed
    /// record) without reading or decompressing the record.
    fn read_record(&self, key: &PersistResourceKey, buffer: *mut c_void, out_size: &mut u32) -> u32 {
        if buffer.is_null() {
            *out_size = 0;
            return self.seg.get_record_size(key).unwrap_or(u32::MAX);
        }
        let Some(bytes) = self.seg.read_record(key) else {
            *out_size = 0;
            return u32::MAX;
        };
        let n = bytes.len().min(*out_size as usize);
        // SAFETY: the caller's buffer holds *a2 bytes (the original's contract); n <= *a2.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.cast::<u8>(), n) };
        *out_size = n.trunc::<u32>();
        n.trunc::<u32>()
    }
    fn write_record(&self, key: &PersistResourceKey, buffer: *mut c_void, buffer_len: u32) -> u32 {
        let data = if buffer.is_null() {
            &[][..]
        } else {
            // SAFETY: the caller's buffer holds a2 bytes.
            unsafe { std::slice::from_raw_parts(buffer as *const u8, buffer_len as usize) }
        };
        u32::from(self.seg.write_record(key, data))
    }
    fn init_2(&self, _a0: u32, _a1: Option<&EngineString>, _a2: bool) -> bool {
        false
    }
}

// ---------------------------------------------------------------------------
// DBSegmentPackedFile
// ---------------------------------------------------------------------------

/// `KeyTGIOrder`: instance, group, type.
fn tgi_order(k: &ResourceKey) -> (u32, u32, u32) {
    (k.instance_id, k.group_id, k.type_id)
}

struct Record {
    key: ResourceKey,
    offset: u32,
    size: u32,
}

/// The plain-data part of [`PackedFileState`].
#[derive(Clone, Copy, Default)]
struct PackedCore {
    /// Whether it has been initialized.
    init: bool,
    /// Open mode (1 read, 2 write; `IsOpen` = mode & 3).
    mode: u8,
    segment_id: u32,
    /// fileStartingOffset (`FindHeaderRecord` for an embedded DBPF).
    start: u32,
    /// This exists only in Avenue: this open's id in the decompressed-bytes cache (0 while closed).
    open_id: u64,
}

/// The plain-data part of [`DirectoryFilesSegment`].
#[derive(Clone, Copy, Default)]
struct DirCore {
    /// Whether it is initialized, and whether it is open.
    init: bool,
    open: bool,
    /// The ID given to every file segment.
    segment_id: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<PackedCore>();
    ok::<DirCore>();
};

impl PackedFileState {
    /// Applies `f` to the plain-data state; no borrow is held afterwards.
    fn update(&self, f: impl FnOnce(&mut PackedCore)) {
        let mut c = self.core.get();
        f(&mut c);
        self.core.set(c);
    }

    /// Returns this open's cache id and resets it to 0.
    fn take_open_id(&self) -> u64 {
        let mut c = self.core.get();
        let id = std::mem::take(&mut c.open_id);
        self.core.set(c);
        id
    }
}

impl DirectoryFilesSegment {
    fn update(&self, f: impl FnOnce(&mut DirCore)) {
        let mut c = self.core.get();
        f(&mut c);
        self.core.set(c);
    }
}

/// The state of one opened DBPF file (DBSegmentPackedFile's members the reads use).
struct PackedFileState {
    /// Flags, mode, ids and offsets (plain data).
    core: Cell<PackedCore>,
    /// The file's path.
    path: RefCell<String>,
    /// The open file.
    file: RefCell<Option<File>>,
    /// The index map, keyed by `tgi_order`.
    index: RefCell<BTreeMap<(u32, u32, u32), Record>>,
    /// The compressed set: key -> decompressed size.
    compressed: RefCell<HashMap<ResourceKey, u32>>,
    /// This exists only in Avenue: a read-only memory map of `file` that serves reads without
    /// system calls; `None` while closed, when mapping failed, off Unix, or once a writer opened
    /// the path.
    map: RefCell<Option<mmap::MmapRegion>>,
}

/// A packed file segment, file side (one DBPF file, read-only): the header, index and compressed
/// set. The record side and the persist segment face are
/// [`crate::db_segment::DBSegmentPackedFile`], whose `inner` is one of these.
///
/// Differences from the original game (structure): the state is shared (`Rc<PackedFileState>`): the
/// segment the boot opens with the app's face (`SetupPackedFileSegment`) and the `inner` of the
/// `DBSegmentPackedFile` the resource manager gets ([`PackedFileFace`]) are two handles of the
/// one packed file segment the original has (one file, one index).
pub struct PackedFileSegment {
    st: RefCell<Rc<PackedFileState>>,
}

impl PackedFileSegment {
    pub fn new() -> Rc<Self> {
        let seg = Rc::new(PackedFileSegment {
            st: RefCell::new(Rc::new(PackedFileState {
                core: Cell::new(PackedCore::default()),
                path: RefCell::new(String::new()),
                file: RefCell::new(None),
                index: RefCell::new(BTreeMap::new()),
                compressed: RefCell::new(HashMap::default()),
                map: RefCell::new(None),
            })),
        });
        note_app_segment(AppSegmentWeak::Packed(Rc::downgrade(&seg)), Rc::as_ptr(&seg).cast::<()>());
        seg
    }

    fn st(&self) -> Rc<PackedFileState> {
        self.st.borrow().clone()
    }

    /// Makes this segment a second handle of `other`'s file (see the type's notes).
    fn share_state_of(&self, other: &PackedFileSegment) {
        *self.st.borrow_mut() = other.st();
        note_segment_mutation();
    }

    /// Calls `f` with every key of the index, the compression directory included.
    pub(crate) fn for_each_index_key(&self, f: &mut dyn FnMut(ResourceKey)) {
        self.st().index.borrow().values().for_each(|r| f(r.key));
    }

    /// Whether the compressed set has the key.
    pub fn is_compressed(&self, key: &ResourceKey) -> bool {
        self.st().compressed.borrow().contains_key(key)
    }

    /// The index entry's size, looked up by `tgi_order`: the bytes on disk, before decompression.
    pub fn index_size(&self, key: &ResourceKey) -> Option<u32> {
        self.st().index.borrow().get(&tgi_order(key)).map(|r| r.size)
    }

    /// Checks whether `path` is a database file. Returns 0 when it starts with "DBPF". Otherwise, when `search` is set, returns the offset found by [`find_header_record`] (-1 if none). Returns -1 when the file cannot be opened or is shorter than 4 bytes.
    pub fn is_database_file(path: &str, search: bool) -> i32 {
        let Ok(mut f) = File::open(path) else { return -1 };
        let mut id = [0u8; 4];
        if f.read_exact(&mut id).is_err() {
            return -1;
        }
        if id == PACKED_FILE_IDENTIFIER {
            return 0;
        }
        if search { find_header_record(&mut f) } else { -1 }
    }

    /// The whole record at `key`, read from `f` (or the memory map when it holds the span).
    #[cfg(test)]
    fn read_raw(&self, f: &mut File, key: &ResourceKey) -> Option<Vec<u8>> {
        self.with_raw(Some(f), key, <[u8]>::to_vec)
    }

    /// Installs an already parsed file into this (initialised, not yet open) segment and returns
    /// whether it is open. It does what [`PersistDBSegment::open`] does after reading the file,
    /// so a segment opened from a [`ParsedPackedFile`] ends up in the same state as one opened
    /// directly. A path that a writer has touched is opened the ordinary way instead.
    pub(crate) fn open_parsed(&self, parsed: ParsedPackedFile) -> bool {
        if WRITTEN_PATHS.try_with(|w| w.borrow().contains(&parsed.path)).unwrap_or(true) {
            return self.set_path_and_open(&parsed.path);
        }
        if self.st().core.get().mode & 3 != 0 || !self.st().core.get().init || parsed.path.is_empty() {
            return false;
        }
        *self.st().path.borrow_mut() = parsed.path.clone();
        self.st().update(|s| s.mode = 1);
        note_segment_mutation();
        self.install_parsed(parsed);
        true
    }

    fn set_path_and_open(&self, path: &str) -> bool {
        PersistDBSegment::set_path(self, path) && PersistDBSegment::open(self, true, false)
    }

    /// Moves the parsed header, index and compressed set into the state and publishes the file.
    fn install_parsed(&self, parsed: ParsedPackedFile) {
        let st = self.st();
        let ParsedPackedFile { path, file, start, index, compressed, map } = parsed;
        st.update(|s| s.start = start);
        *st.map.borrow_mut() = map;
        if st.map.borrow().is_some() {
            note_mapped(&st);
        }
        *st.index.borrow_mut() = index;
        note_segment_mutation();
        *st.compressed.borrow_mut() = compressed;
        // A mapping stays valid after the descriptor closes, and unmapped reads reopen through the
        // bounded cache, so no descriptor is held per plugin.
        *st.file.borrow_mut() = file;
        let id = with_decoded(|c| c.new_open_id(&path)).unwrap_or(0);
        st.update(|s| s.open_id = id);
        if async_reader::enabled() {
            // Port plumbing: the index for the pre-decode worker (see `async_reader`).
            let (index, compressed) = (st.index.borrow(), st.compressed.borrow());
            let records =
                index.values().filter(|r| r.key.type_id != DIR_KEY.type_id).map(|r| (r.key, r.offset, r.size));
            async_reader::publish(id, &path, st.core.get().start, records, |k| compressed.contains_key(k));
        }
    }

    /// `ReadFileSpan` (:3788) of the whole record, handed to `use_bytes`: a slice of the memory
    /// map when there is one and it holds the span (no copy, no syscall), else the bytes read
    /// from `f`.
    fn with_raw<R>(&self, f: Option<&mut File>, key: &ResourceKey, use_bytes: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let st = self.st();
        let (offset, size) = {
            let index = st.index.borrow();
            let r = index.get(&tgi_order(key))?;
            (r.offset, r.size)
        };
        let at = u64::from(st.core.get().start) + u64::from(offset);
        if let Some(bytes) = st.map.borrow().as_ref().and_then(|m| m.span(at, size)) {
            return Some(use_bytes(bytes));
        }
        let mut buf = vec![0u8; size as usize];
        match f {
            Some(f) => {
                f.seek(SeekFrom::Start(at)).ok()?;
                f.read_exact(&mut buf).ok()?;
            }
            None => read_cache::read_at(&st.path.borrow(), at, &mut buf)?,
        }
        Some(use_bytes(&buf))
    }
}

/// A DBPF file whose header, index and compressed set were read, ready to be installed into a
/// [`PackedFileSegment`] on the thread that owns the segments. Reading it touches no shared state, so
/// many files can be parsed at once.
pub(crate) struct ParsedPackedFile {
    path: String,
    /// An open handle, kept only for a segment that must hold one. Parsed read-only files never do:
    /// their reads go through the bounded [`read_cache`], so thousands of plugins never exhaust the
    /// descriptor limit.
    file: Option<File>,
    start: u32,
    index: BTreeMap<(u32, u32, u32), Record>,
    compressed: HashMap<ResourceKey, u32>,
    map: Option<mmap::MmapRegion>,
}

/// Reads the header, index and compressed set of the DBPF in `f` (`len` bytes, possibly embedded
/// after other data: `start` is the offset of the header and may move). `None` when the header or
/// the index fails verification.
fn parse_header_and_index(
    f: &mut File,
    map: Option<&mmap::MmapRegion>,
    len: u64,
    start: &mut u32,
    retried: bool,
) -> Option<(BTreeMap<(u32, u32, u32), Record>, HashMap<ResourceKey, u32>)> {
    // The header record: 96 bytes at the starting offset.
    let mut h = [0u8; 96];
    f.seek(SeekFrom::Start(u64::from(*start))).ok()?;
    f.read_exact(&mut h).ok()?;
    let u = |o: usize| u32::from_le_bytes(h[o..o + 4].try_into().unwrap());
    if !verify_header_record_integrity(&h, len) {
        let found = find_header_record(f);
        if found == -1 {
            *start = 0;
            return None;
        }
        *start = found.cast_unsigned();
        // One retry at the offset found.
        if retried {
            return None;
        }
        return parse_header_and_index(f, map, len, start, true);
    }
    let (count, index_offset) = (u(0x24), u(0x28));
    // The index record: `count` entries of 20 bytes at start + offset.
    let mut index = BTreeMap::new();
    if count != 0 {
        if !index_fits_in_file(count, *start, index_offset, len) {
            return None;
        }
        let mut buf = vec![0u8; count as usize * 20];
        f.seek(SeekFrom::Start(u64::from(*start) + u64::from(index_offset))).ok()?;
        f.read_exact(&mut buf).ok()?;
        for e in buf.as_chunks::<20>().0 {
            let w = |o: usize| u32::from_le_bytes(e[o..o + 4].try_into().unwrap());
            let key = ResourceKey { type_id: w(0), group_id: w(4), instance_id: w(8) };
            index.entry(tgi_order(&key)).or_insert(Record { key, offset: w(12), size: w(16) });
        }
        if index
            .values()
            .any(|r| r.offset < 96 || u64::from(r.offset) >= len || u64::from(r.offset) + u64::from(r.size) > len)
        {
            return None;
        }
    }
    // The compressed set: 16-byte entries, the first of a key wins.
    let mut compressed = HashMap::default();
    if let Some(rec) = index.get(&tgi_order(&DIR_KEY)) {
        let at = u64::from(*start) + u64::from(rec.offset);
        let from_map = map.and_then(|m| m.span(at, rec.size).map(<[u8]>::to_vec));
        let dir = from_map.or_else(|| {
            let mut buf = vec![0u8; rec.size as usize];
            f.seek(SeekFrom::Start(at)).ok()?;
            f.read_exact(&mut buf).ok()?;
            Some(buf)
        });
        for e in dir.iter().flat_map(|d| d.as_chunks::<16>().0) {
            let w = |o: usize| u32::from_le_bytes(e[o..o + 4].try_into().unwrap());
            compressed.entry(ResourceKey { type_id: w(0), group_id: w(4), instance_id: w(8) }).or_insert(w(12));
        }
    }
    Some((index, compressed))
}

/// Whether `path` may be read through a memory map: only the base install's read-only `.dat` files. Plugins, saves and
/// regions are user content that a mod manager or a sync tool can rewrite in place, which would fault a live mapping
/// (SIGBUS), so those are always read with `File::read`.
pub(crate) fn may_map_path(path: &str) -> bool {
    let p = std::path::Path::new(path);
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dat")) {
        return false;
    }
    !p.components().any(|c| {
        let c = c.as_os_str().to_string_lossy();
        ["plugins", "saves", "regions"].iter().any(|u| c.eq_ignore_ascii_case(u))
    })
}

/// Opens and parses the DBPF at `path` without touching any segment state. `allow_map` lets the
/// reads go through a memory map. `None` when the file cannot be opened or is not a valid DBPF.
pub(crate) fn parse_packed_file(path: &str, allow_map: bool) -> Option<ParsedPackedFile> {
    let opened = File::open(path);
    let mut f = match opened {
        Ok(f) => f,
        Err(e) => {
            log_open_failure_once(path, &e);
            return None;
        }
    };
    let len = f.metadata().map_or(0, |m| m.len());
    if len == 0 {
        return None;
    }
    let map = if allow_map { mmap::MmapRegion::map(&f, len) } else { None };
    let mut start = 0u32;
    let (index, compressed) = parse_header_and_index(&mut f, map.as_ref(), len, &mut start, false)?;
    drop(f);
    let file = None;
    Some(ParsedPackedFile { path: path.to_string(), file, start, index, compressed, map })
}

/// What a plugin file must pass before it is opened.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PluginCheck {
    /// Nothing: the file is opened as it is.
    None,
    /// The fast-load check ([`is_fast_plugin_file`]).
    FastPlugin,
    /// The standard database-file check, which scans a file that does not start with "DBPF".
    Database,
}

/// Parses every file of `paths` on the worker threads. The result has one entry per path, in the
/// order of `paths`, so installing the entries in order registers them exactly as opening the files
/// one at a time would. A file that fails its check or its parse is `None`.
pub(crate) fn parse_packed_files(paths: &[String], check: PluginCheck) -> Vec<Option<ParsedPackedFile>> {
    use rayon::prelude::*;
    paths
        .par_iter()
        .map(|path| {
            match check {
                PluginCheck::None => {}
                PluginCheck::FastPlugin if !is_fast_plugin_file(path) => return None,
                PluginCheck::FastPlugin => {}
                PluginCheck::Database if PackedFileSegment::is_database_file(path, true) == -1 => return None,
                PluginCheck::Database => {}
            }
            parse_packed_file(path, may_map_path(path))
        })
        .collect()
}

/// `VerifyHeaderRecordIntegrity` (:5277).
fn verify_header_record_integrity(h: &[u8; 96], len: u64) -> bool {
    let u = |o: usize| u64::from(u32::from_le_bytes(h[o..o + 4].try_into().unwrap()));
    h[0..4] == PACKED_FILE_IDENTIFIER
        && u(0x04) <= 1
        && u(0x24) <= 134_217_726
        && u(0x28) < len
        && u(0x28) + u(0x2c) <= len
        && u(0x30) <= 134_217_726
        && u(0x34) < len
        && u(0x34) + u(0x38) <= len
}

/// Scans the file in 512-byte reads that overlap by 16 bytes, looking for [`EMBEDDED_HEADER_MARKER`]. At the first marker of a read it checks for "DBPF" right after the marker and returns that offset. If the first marker of a read is not followed by "DBPF", that read is abandoned and later markers in it are not examined. That marker's offset is returned if nothing else matches; it is never reset to -1.
/// [`read_header_and_index`] falls back to this scan when the header at the starting offset fails verification, with a single retry (`bHereAlready`). Tests in `tests/res_reg.rs` cover this.
/// Plugin files are pre-filtered before reaching the scan. In live gameplay, plugin loaders skip non-plugin extensions and files without "DBPF" at offset 0 ([`is_fast_plugin_file`]). So a plugin file is scanned only when it starts with "DBPF" but its header is broken.
fn find_header_record(f: &mut File) -> i32 {
    let Ok(len) = f.seek(SeekFrom::End(0)) else { return -1 };
    if len < 17 {
        return -1;
    }
    let mut result: i32 = -1;
    let mut pos: i64 = 0;
    loop {
        let chunk_start = pos;
        let mut buf = [0u8; 512];
        if f.seek(SeekFrom::Start(chunk_start.cast_unsigned())).is_err() {
            break;
        }
        let mut n = 0usize;
        while n < 512 {
            match f.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(_) => return result,
            }
        }
        let data = &buf[..n];
        let mut i = 0usize;
        while n >= 16 && n - i >= 16 {
            let span = n - i - 15;
            let Some(j) = data[i..i + span].iter().position(|&b| b == 0x80).map(|p| p + i) else { break };
            if data[j..j + 16] == EMBEDDED_HEADER_MARKER {
                result = (j.wrap::<i64>() + chunk_start + 16).trunc::<i32>();
                let mut id = [0u8; 4];
                if f.seek(SeekFrom::Start(u64::from(result.cast_unsigned()))).is_ok()
                    && f.read_exact(&mut id).is_ok()
                    && id == PACKED_FILE_IDENTIFIER
                {
                    return result;
                }
                break;
            }
            i = j + 1;
        }
        pos = chunk_start + n.wrap::<i64>() - 16;
        if n != 512 {
            break;
        }
    }
    result
}

impl PersistDBSegment for PackedFileSegment {
    /// Init (:1164).
    fn init(&self) -> bool {
        self.st().update(|s| s.init = true);
        true
    }
    /// Shutdown (:1185).
    fn shutdown(&self) -> bool {
        if !self.st().core.get().init {
            return true;
        }
        self.st().update(|s| s.init = false);
        if self.st().core.get().mode & 3 != 0 {
            self.close();
        }
        true
    }
    /// Open (:1200). A failed open closes the file but leaves the mode set, as
    /// the original does (`IsOpen` stays true until Close/Shutdown).
    fn open(&self, read: bool, write: bool) -> bool {
        if self.st().core.get().mode & 3 != 0
            || self.st().path.borrow().is_empty()
            || !(read || write)
            || !self.st().core.get().init
        {
            return false;
        }
        if write {
            return false; // read-only stand-in
        }
        self.st().update(|s| s.mode = 1);
        note_segment_mutation();
        let path = self.st().path.borrow().clone();
        let allow_map = may_map_path(&path) && !WRITTEN_PATHS.try_with(|w| w.borrow().contains(&path)).unwrap_or(true);
        match parse_packed_file(&path, allow_map) {
            Some(parsed) => {
                self.install_parsed(parsed);
                true
            }
            None => {
                // An unreadable file leaves no mode behind; one that fails verification leaves it set.
                if File::open(&path).is_err() {
                    self.st().update(|s| s.mode = 0);
                }
                false
            }
        }
    }
    fn is_open(&self) -> bool {
        self.st().core.get().mode & 3 != 0
    }
    /// Close (:1534).
    fn close(&self) -> bool {
        if self.st().core.get().mode.trailing_zeros() >= 2 {
            return true;
        }
        note_segment_mutation();
        self.st().index.borrow_mut().clear();
        self.st().compressed.borrow_mut().clear();
        *self.st().file.borrow_mut() = None;
        read_cache::evict(&self.st().path.borrow());
        self.st().map.borrow_mut().take();
        self.st().update(|s| s.mode = 0);
        let id = self.st().take_open_id();
        with_decoded(|c| c.forget_open(id));
        async_reader::revoke(id);
        true
    }
    fn get_path(&self) -> String {
        self.st().path.borrow().clone()
    }
    /// `SetPath` (:3669): refused while open.
    fn set_path(&self, path: &str) -> bool {
        if self.st().core.get().mode & 3 != 0 {
            return false;
        }
        *self.st().path.borrow_mut() = path.to_string();
        true
    }
    fn get_segment_id(&self) -> u32 {
        self.st().core.get().segment_id
    }
    fn set_segment_id(&self, id: u32) -> bool {
        self.st().update(|s| s.segment_id = id);
        true
    }
    /// GetRecordCount(null) (:3888): the size of the index map.
    fn get_record_count(&self) -> u32 {
        self.st().index.borrow().len().trunc::<u32>()
    }
    /// `GetResourceKeyList` (:4253): `KeyTGIOrder`, without the DIR record; empty when closed.
    fn get_resource_key_list(&self) -> Vec<ResourceKey> {
        if !self.is_open() {
            return Vec::new();
        }
        self.st().index.borrow().values().map(|r| r.key).filter(|k| k.type_id != DIR_KEY.type_id).collect()
    }
    /// `DoTestForRecord` (:2408).
    fn test_for_record(&self, key: &ResourceKey) -> bool {
        self.is_open() && self.st().index.borrow().contains_key(&tgi_order(key))
    }
    /// `DoGetRecordSize` (:2877): the DIR size of a compressed record, else the index size.
    fn get_record_size(&self, key: &ResourceKey) -> Option<u32> {
        if !self.is_open() {
            return None;
        }
        if let Some(&s) = self.st().compressed.borrow().get(key) {
            return Some(s);
        }
        self.st().index.borrow().get(&tgi_order(key)).map(|r| r.size)
    }
    /// `DoReadRecord`: the record, decompressed when it is in the compressed set. Decompressed
    /// bytes come from / go to the [`DecodedCache`] (an open id of 0 is never cached).
    fn read_record(&self, key: &ResourceKey) -> Option<Vec<u8>> {
        if !self.is_open() {
            return None;
        }
        let st = self.st();
        let compressed = st.compressed.borrow().contains_key(key);
        let id = st.core.get().open_id;
        if compressed && id != 0 {
            if let Some(b) = with_decoded(|c| c.get(id, key)).flatten() {
                return Some(b.to_vec());
            }
            // Port plumbing: the pre-decode worker already decompressed it (`async_reader`): no QFS run here.
            if let Some(b) = async_reader::cached(id, key) {
                return Some(b.to_vec());
            }
        }
        // The QFS stream is decompressed straight from the mapped span (no copy of the raw
        // bytes); a plain record is copied out once.
        let out = {
            let mut file = st.file.borrow_mut();
            self.with_raw(file.as_mut(), key, |raw| {
                if !compressed || raw.len() < 9 || !framework::refpack::is_compressed(&raw[4..]) {
                    return Err(raw.to_vec());
                }
                let _ = QFS_DECOMPRESSIONS.try_with(|n| n.set(n.get() + 1));
                Ok(framework::refpack::decompress_like_game(&raw[4..]))
            })?
        };
        let out = match out {
            Err(plain) => return Some(plain),
            Ok(out) => out?,
        };
        if id != 0 {
            with_decoded(|c| c.put(id, key, &out));
        }
        Some(out)
    }
    fn write_record(&self, key: &ResourceKey, record_data: &[u8]) -> bool {
        let _ = (key, record_data);
        false
    }
}

// ---------------------------------------------------------------------------
// PersistDBSegmentMultiPackedFiles
// ---------------------------------------------------------------------------

/// Every `*.dat` of a directory tree as one segment, with the app's face and the persist segment face the resource manager holds. Each file is a [`PackedFileFace`].
pub struct DirectoryFilesSegment {
    core: Cell<DirCore>,
    /// The directory path, and the path filter (`"*.dat"` by default).
    path: RefCell<String>,
    filter: RefCell<String>,
    /// The open file segments, in directory order.
    files: RefCell<Vec<Rc<PackedFileFace>>>,
    /// Key -> index into `files` (the file that listed it last).
    map: RefCell<HashMap<ResourceKey, usize>>,
    /// A listing of the whole tree under `path` made by the caller (every file, in walk order),
    /// used by the next open instead of walking the directory again.
    prelisted: RefCell<Option<Vec<String>>>,
}

/// Same object as [`DirectoryFilesSegment`], under its original name.
pub type MultiPackedFilesSegment = DirectoryFilesSegment;

impl DirectoryFilesSegment {
    /// Creates an empty directory segment with the default `*.dat` filter.
    pub fn new() -> Rc<Self> {
        let seg = Rc::new(DirectoryFilesSegment {
            core: Cell::new(DirCore::default()),
            path: RefCell::new(String::new()),
            filter: RefCell::new("*.dat".to_string()),
            files: RefCell::new(Vec::new()),
            map: RefCell::new(HashMap::default()),
            prelisted: RefCell::new(None),
        });
        note_app_segment(AppSegmentWeak::Directory(Rc::downgrade(&seg)), Rc::as_ptr(&seg).cast::<()>());
        seg
    }

    /// Hands the segment the listing of every file under its path, as
    /// [`read_directory_file_entries_recursive`] gives it for the filter `*`. The next open keeps
    /// the files that match the segment's filter, in listing order, which is exactly what walking
    /// the directory with that filter lists, without a second walk.
    pub fn set_prelisted(&self, all_files: Vec<String>) {
        *self.prelisted.borrow_mut() = Some(all_files);
    }

    /// Sets the filter that picks which files of the directory are opened.
    pub fn set_path_filter(&self, filter: &str) {
        *self.filter.borrow_mut() = filter.to_string();
    }

    /// The `map` file for the key (`find`), when open.
    fn face_for(&self, key: &ResourceKey) -> Option<Rc<PackedFileFace>> {
        if !self.core.get().open {
            return None;
        }
        let i = *self.map.borrow().get(key)?;
        self.files.borrow().get(i).cloned()
    }

    fn file_for(&self, key: &ResourceKey) -> Option<Rc<PackedFileSegment>> {
        self.face_for(key).map(|f| f.gz.inner.clone())
    }

    /// Returns the number of files opened as segments.
    pub fn get_segment_count(&self) -> u32 {
        self.files.borrow().len().trunc::<u32>()
    }

    /// Returns the segment at index `i` (no extra bounds check).
    pub fn get_segment_by_index(&self, i: u32) -> Rc<dyn PDBSegment> {
        self.files.borrow()[i as usize].clone()
    }

    /// The key of a record, as the persist segment face reports it. The records come from the files' packed-file segments.
    fn record_key(rec: &Rc<dyn PersistDBRecord>) -> PersistResourceKey {
        let r = crate::db_segment::ReadRecord::concrete(rec).expect("a record of a cGZDBSegmentPackedFile");

        r.key()
    }
}

impl PersistDBSegment for DirectoryFilesSegment {
    /// Marks the segment as initialised.
    fn init(&self) -> bool {
        self.update(|s| s.init = true);
        true
    }
    /// Closes the segment if it is open, then clears the initialised flag.
    fn shutdown(&self) -> bool {
        if self.core.get().open {
            PersistDBSegment::close(self);
        }
        self.update(|s| s.init = false);
        true
    }
    /// Opens the segment for reading only. Every file found by the recursive directory listing for the path and filter becomes a packed-file segment: its path and segment ID are set, it is initialised, and it is opened read-only. The segment counts as open as soon as one file opens. The result of initialising each file is not checked.
    fn open(&self, read: bool, write: bool) -> bool {
        if !read || write || self.path.borrow().is_empty() {
            return false;
        }
        let list = match self.prelisted.borrow_mut().take() {
            Some(all) => {
                let filter = self.filter.borrow();
                all.into_iter()
                    .filter(|p| fnmatch_casefold(&filter, &p[p.rfind(['/', '\\']).map_or(0, |i| i + 1)..]))
                    .collect()
            }
            None => {
                let mut list = Vec::new();
                read_directory_file_entries_recursive(&self.path.borrow(), &self.filter.borrow(), &mut list);
                list
            }
        };
        let mut any = false;
        // In live gameplay, a listed file that is not a plugin by name, or does not start with "DBPF", is skipped before opening. Otherwise opening would scan the whole file in [`find_header_record`] when its header fails verification.
        let check = if fast_plugin_loading() { PluginCheck::FastPlugin } else { PluginCheck::None };
        // The files are read in parallel; they are installed one at a time in listing order, so the
        // segment ends up as if each had been opened in turn.
        let parsed = parse_packed_files(&list, check);
        for (file, parsed) in list.iter().zip(parsed) {
            let Some(parsed) = parsed else { continue };
            let face = PackedFileFace::with(DBSegmentPackedFile::new());
            let seg = face.gz.inner.clone();
            seg.set_path(file);
            seg.set_segment_id(self.core.get().segment_id);
            if seg.init() && seg.open_parsed(parsed) {
                let i = {
                    let mut files = self.files.borrow_mut();
                    files.push(face.clone());
                    files.len() - 1
                };
                let mut map = self.map.borrow_mut();
                for k in seg.get_resource_key_list() {
                    map.insert(k, i);
                }
                any = true;
            }
        }
        self.update(|s| s.open = any);
        any
    }
    fn is_open(&self) -> bool {
        self.core.get().open
    }
    /// Closes, shuts down and releases every file.
    fn close(&self) -> bool {
        let files = std::mem::take(&mut *self.files.borrow_mut());
        for f in &files {
            PDBSegment::close(&**f);
            PDBSegment::shutdown(&**f);
        }
        self.map.borrow_mut().clear();
        self.update(|s| s.open = false);
        true
    }
    fn get_path(&self) -> String {
        self.path.borrow().clone()
    }
    /// Sets the directory path. Refused (returns false) while the segment is open.
    fn set_path(&self, path: &str) -> bool {
        if self.core.get().open {
            return false;
        }
        *self.path.borrow_mut() = path.to_string();
        true
    }
    fn get_segment_id(&self) -> u32 {
        self.core.get().segment_id
    }
    fn set_segment_id(&self, id: u32) -> bool {
        self.update(|s| s.segment_id = id);
        true
    }
    /// Returns the number of records, which is the size of the key map.
    fn get_record_count(&self) -> u32 {
        self.map.borrow().len().trunc::<u32>()
    }
    /// Lists each file's keys, in file order.
    fn get_resource_key_list(&self) -> Vec<ResourceKey> {
        let files: Vec<Rc<PackedFileFace>> = self.files.borrow().clone();
        files.iter().flat_map(|f| f.gz.inner.get_resource_key_list()).collect()
    }
    fn test_for_record(&self, key: &ResourceKey) -> bool {
        self.file_for(key).is_some_and(|f| f.test_for_record(key))
    }
    /// Returns 0 rather than -1 when the segment is closed or the key is unknown.
    fn get_record_size(&self, key: &ResourceKey) -> Option<u32> {
        match self.file_for(key) {
            Some(f) => f.get_record_size(key),
            None => Some(0),
        }
    }
    fn read_record(&self, key: &ResourceKey) -> Option<Vec<u8>> {
        self.file_for(key)?.read_record(key)
    }
    /// Always returns false.
    fn write_record(&self, key: &ResourceKey, record_data: &[u8]) -> bool {
        let _ = (key, record_data);
        false
    }
}

impl Object for DirectoryFilesSegment {
    framework::interfaces! { DirectoryFilesSegment {
        dyn PDBSegment,
        dyn Object,
    } }
}

/// The persist segment face of the directory segment: the same state as the app's face; the record
/// methods go to the file the `map` field gives for the key.
impl PDBSegment for DirectoryFilesSegment {
    fn init(&self) -> bool {
        PersistDBSegment::init(self)
    }
    fn shutdown(&self) -> bool {
        PersistDBSegment::shutdown(self)
    }
    fn open(&self, read: bool, create: bool) -> bool {
        PersistDBSegment::open(self, read, create)
    }
    /// Reports whether the segment is open.
    fn is_open(&self) -> bool {
        self.core.get().open
    }
    fn close(&self) -> u32 {
        u32::from(PersistDBSegment::close(self))
    }
    /// Always reports success (returns true).
    fn flush(&self) -> bool {
        true
    }
    fn get_path(&self, out: &mut EngineString) {
        *out = EngineString::from_str(&self.path.borrow());
    }
    fn set_path(&self, path: &EngineString) -> u32 {
        u32::from(PersistDBSegment::set_path(self, path.as_str()))
    }
    /// Enters the segment's critical section; always returns true.
    fn lock(&self) -> bool {
        true
    }
    fn unlock(&self) -> bool {
        true
    }
    fn get_segment_id(&self) -> u32 {
        self.core.get().segment_id
    }
    fn set_segment_id(&self, segment_id: u32) -> bool {
        self.update(|s| s.segment_id = segment_id);
        true
    }
    /// Returns the size of the record map; the filter argument is ignored.
    fn get_record_count(&self, _a0: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32 {
        self.map.borrow().len().trunc::<u32>()
    }
    /// Under the lock, lists each file's keys with the filter applied, in file order.
    fn get_resource_key_list(
        &self,
        list: Option<&Rc<dyn PersistResourceKeyListInterface>>,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> u32 {
        let files: Vec<Rc<PackedFileFace>> = self.files.borrow().clone();
        files.iter().fold(0u32, |n, f| n.wrapping_add(f.get_resource_key_list(list, filter)))
    }
    /// Lists all keys with no filter; returns true when the result is nonzero.
    fn get_resource_key_list_2(&self, list: &dyn PersistResourceKeyListInterface) -> bool {
        let files: Vec<Rc<PackedFileFace>> = self.files.borrow().clone();
        files.iter().fold(0u32, |n, f| n.wrapping_add(packed_file_key_list(&f.gz.inner, Some(list), None))) != 0
    }
    /// Delegates to the file that holds the key; returns 0 when there is none.
    fn test_for_record(&self, key: &PersistResourceKey) -> u32 {
        self.face_for(key).map_or(0, |f| f.test_for_record(key))
    }
    /// Delegates to the file that holds the key; returns 0 when there is none.
    fn get_record_size(&self, key: &PersistResourceKey) -> u32 {
        self.face_for(key).map_or(0, |f| f.get_record_size(key))
    }
    /// Delegates to the file that holds the key; `None` when there is none.
    fn open_record(&self, key: &PersistResourceKey, mode: u32) -> Option<Rc<dyn PersistDBRecord>> {
        self.face_for(key).and_then(|f| f.open_record(key, mode))
    }
    /// Never creates a record.
    fn create_new_record(&self, _a0: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>> {
        None
    }
    /// Closes the record through the file its key belongs to. Always returns 0, including for a null record.
    fn close_record(&self, record: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        if !self.core.get().open {
            return 0;
        }
        let rec = record.expect("DoCloseRecord(0): the original dereferences it");
        let key = Self::record_key(rec);
        if let Some(f) = self.face_for(&key) {
            f.close_record(Some(rec));
        }
        0
    }
    /// Closing through a record pointer always returns 0 here, so the pointer is left unchanged.
    fn close_record_2(&self, rec: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        self.close_record(rec.as_ref()) != 0
    }
    /// Aborts the record the same way as closing it, but through the file's abort path.
    fn abort_record(&self, record: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        if !self.core.get().open {
            return 0;
        }
        let rec = record.expect("DoAbortRecord(0): the original dereferences it");
        let key = Self::record_key(rec);
        if let Some(f) = self.face_for(&key) {
            f.abort_record(Some(rec));
        }
        0
    }
    /// Aborting through a record pointer always returns 0 here, so the pointer is kept.
    fn abort_record_2(&self, rec: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        self.abort_record(rec.as_ref()) != 0
    }
    /// Always returns 0.
    fn delete_record(&self, _a0: &PersistResourceKey) -> u32 {
        0
    }
    /// Delegates to the file that holds the key; returns 0 when there is none.
    fn read_record(&self, key: &PersistResourceKey, buf: *mut c_void, out_size: &mut u32) -> u32 {
        match self.face_for(key) {
            Some(f) => f.read_record(key, buf, out_size),
            None => 0,
        }
    }
    /// Always returns 0.
    fn write_record(&self, _a0: &PersistResourceKey, _a1: *mut c_void, _a2: u32) -> u32 {
        0
    }
    /// Sets the segment ID, sets the path, then initialises the segment; returns true.
    /// A null path is dereferenced, so callers must pass a valid path.
    fn init_2(&self, id: u32, path: Option<&EngineString>, _a2: bool) -> bool {
        PDBSegment::set_segment_id(self, id);
        PDBSegment::set_path(self, path.expect("Init(id, null path): the original dereferences it"));
        PDBSegment::init(self);
        true
    }
}

/// `fnmatch(pattern, name, FNM_CASEFOLD)` (`FileFindNext`) for the `*` / `?`
/// patterns the app uses, ASCII case folding.
pub(crate) fn fnmatch_casefold(pattern: &str, name: &str) -> bool {
    fn m(p: &[u8], n: &[u8]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            Some((b'*', rest)) => (0..=n.len()).any(|i| m(rest, &n[i..])),
            Some((b'?', rest)) => !n.is_empty() && m(rest, &n[1..]),
            Some((c, rest)) => n.first().is_some_and(|d| d.eq_ignore_ascii_case(c)) && m(rest, &n[1..]),
        }
    }
    m(pattern.as_bytes(), name.as_bytes())
}

/// One readdir pass (FileFindFirst/Next): (name, `is_dir`) of the entries
/// matching `filter`, in readdir order, without "." and "..".
fn find_entries(dir: &str, filter: &str) -> Vec<(String, bool)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !fnmatch_casefold(filter, &name) {
            continue;
        }
        // FileFindNext stats the full path (follows links).
        let Ok(md) = std::fs::metadata(e.path()) else { continue };
        out.push((name, md.is_dir()));
    }
    out
}

fn with_separator(dir: &str) -> String {
    if dir.ends_with('/') { dir.to_string() } else { format!("{dir}/") }
}

/// Returns the names of the files in `dir` that match `filter`, in the NTFS listing order ([`sort_like_ntfs`]).
/// Every loader listing goes through here so the load order never depends on the file system's own order.
pub(crate) fn read_sorted_directory_file_entries(dir: &str, filter: &str) -> Vec<String> {
    let mut names = read_directory_file_entries(dir, filter);
    sort_like_ntfs(&mut names);
    names
}

/// Returns the names of the files in `dir` that match `filter`, in the file system's own order.
pub(crate) fn read_directory_file_entries(dir: &str, filter: &str) -> Vec<String> {
    find_entries(&with_separator(dir), filter).into_iter().filter(|e| !e.1).map(|e| e.0).collect()
}

/// Collects the full paths of the files in `dir` matching `filter`, then recurses into each subdirectory (listed with the default filter `*`) as `dir + name + "/"`.
/// The separator is not added, so a `dir` without a trailing '/' recurses into paths that do not exist and lists only its own files. Plugin directories all end with '/'.
/// Fixes the macOS plugin-count crash: entries go into a growable Vec with no fixed buffer or entry limit, and the recursion path string is only a capacity hint. Memory corruption above a few hundred plugins is not reproduced (tested with 330 files in nested folders plus 210 empty subfolders).
pub fn read_directory_file_entries_recursive(dir: &str, filter: &str, out: &mut Vec<String>) {
    let listed = with_separator(dir);
    let mut files: Vec<String> = find_entries(&listed, filter).into_iter().filter(|e| !e.1).map(|e| e.0).collect();
    let mut dirs: Vec<String> = find_entries(&listed, "*").into_iter().filter(|e| e.1).map(|e| e.0).collect();
    sort_like_ntfs(&mut files);
    sort_like_ntfs(&mut dirs);
    for name in files {
        out.push(format!("{listed}{name}"));
    }
    for name in dirs {
        read_directory_file_entries_recursive(&format!("{dir}{name}/"), filter, out);
    }
}

/// This exists only in Avenue: the plugin load order the community relies on. On
/// Windows, `FindFirstFile`/`FindNextFile` on NTFS return names in the volume's upper-case
/// collation, so `z_`-prefixed overrides (the NAM, `zzz_` patches) load last and win. readdir on
/// APFS/ext4 gives hash or creation order, which made the winner arbitrary. Ascending ASCII
/// upper-case name, ties by the raw bytes. Deterministic runs sort too, so NTFS and APFS visit
/// the files in the same order.
pub(crate) fn sort_like_ntfs(names: &mut [String]) {
    names.sort_by(|a, b| {
        let ka = a.bytes().map(|c| c.to_ascii_uppercase());
        let kb = b.bytes().map(|c| c.to_ascii_uppercase());
        ka.cmp(kb).then_with(|| a.cmp(b))
    });
}

/// True when plugin loading takes the fast path: a mod's `plugin_scan` rule asks for it
/// (`framework::extension::rules::PluginScan::ExtensionAndMagic`).
/// Off by default (and in every automated run that sets no rule), where plugin files are opened and scanned one-for-one, matching the standard loader.
pub fn fast_plugin_loading() -> bool {
    use framework::extension::rules::{self, PluginScan};
    rules::with_current(|r| r.plugin_scan == PluginScan::ExtensionAndMagic)
}

/// Fast plugin scan: whether a file found in a plugin folder is loaded on the fast path.
/// The extension is checked first, so a non-plugin file is never opened. A plugin file must start with 'DBPF' at offset 0 (4 bytes read).
/// The standard loader instead opens every file and, when it does not start with 'DBPF', searches the whole file for an embedded header. A DBPF embedded after offset 0 is therefore no longer loaded on this path.
pub fn is_fast_plugin_file(path: &str) -> bool {
    let p = std::path::Path::new(path);
    if !persist::dbpf::is_plugin_file_name(p) {
        return false;
    }
    let Ok(mut f) = File::open(p) else { return false };
    persist::dbpf::has_dbpf_magic_at_start(&mut f).unwrap_or(false)
}

/// Returns the extension from the last '.' in the file name, including the dot; empty when there is none.
pub(crate) fn get_path_extension(path: &str) -> &str {
    let name = &path[path.rfind(['/', '\\']).map_or(0, |i| i + 1)..];
    name.rfind('.').map_or("", |i| &name[i..])
}

pub mod async_reader;
pub use async_reader::install_async_reader;
mod mmap;
#[cfg(test)]
mod tests_async_reader;
#[cfg(test)]
pub(crate) mod tests_decoded_cache;
#[cfg(test)]
mod tests_mmap;
#[cfg(test)]
pub(crate) mod tests_plugin_loading;

#[cfg(test)]
mod tests_plugin_scan_rule {
    use super::fast_plugin_loading;
    use crate::mod_world::rules::publish_for_test;
    use framework::extension::rules::{PluginScan, RuleSet};

    /// Behaviour: the `plugin_scan` rule alone turns the fast plugin path on; the original rule keeps the standard loader.
    /// Why: port-only (docs/MODDING.md, rules): a mod asks for the fast scan through the rule.
    #[test]
    fn the_plugin_scan_rule_takes_the_fast_path() {
        {
            let _rules = publish_for_test(RuleSet::default());
            assert!(!fast_plugin_loading());
        }
        let _rules = publish_for_test(RuleSet { plugin_scan: PluginScan::ExtensionAndMagic, ..RuleSet::default() });
        assert!(fast_plugin_loading());
    }
}

#[cfg(test)]
mod tests_plugin_order {
    //! This exists only in Avenue: the plugin load order in live play, using NTFS's upper-case
    //! collation so the community's `z_`/`zzz_` overrides load last on every OS (readdir order on
    //! APFS/ext4 is arbitrary).
    use super::*;

    #[test]
    fn sort_like_ntfs_ignores_case() {
        let mut names: Vec<String> = ["z_mod.dat", "A_mod.dat", "b_mod.dat"].map(String::from).to_vec();
        sort_like_ntfs(&mut names);
        assert_eq!(names, ["A_mod.dat", "b_mod.dat", "z_mod.dat"]);
    }

    /// Names equal but for case are ordered by their raw bytes; `_` (0x5f) sorts after the
    /// upper-cased letters, as on NTFS, so a `zzz_` patch follows every `Z`-letter name.
    #[test]
    fn sort_like_ntfs_ties_and_underscore() {
        let mut names: Vec<String> =
            ["b.dat", "B.dat", "zzz_patch.dat", "Zebra.dat", "NAM.dat"].map(String::from).to_vec();
        sort_like_ntfs(&mut names);
        assert_eq!(names, ["B.dat", "b.dat", "NAM.dat", "Zebra.dat", "zzz_patch.dat"]);
    }

    /// Deterministic runs sort the Plugins walk exactly like live runs, whatever order the file system lists.
    #[test]
    fn plugins_walk_is_sorted_in_deterministic_mode() {
        let was = framework::clock::deterministic();
        framework::clock::set_deterministic(true);
        let dir = tempfile::tempdir().expect("temp dir");
        for n in ["zzz.dat", "B.dat", "a.dat", "Zed.dat"] {
            std::fs::write(dir.path().join(n), b"").unwrap();
        }
        std::fs::create_dir(dir.path().join("y_sub")).unwrap();
        std::fs::write(dir.path().join("y_sub").join("c.dat"), b"").unwrap();
        std::fs::create_dir(dir.path().join("X_sub")).unwrap();
        std::fs::write(dir.path().join("X_sub").join("d.dat"), b"").unwrap();
        let root = format!("{}/", dir.path().display());
        let mut out = Vec::new();
        read_directory_file_entries_recursive(&root, "*.dat", &mut out);
        framework::clock::set_deterministic(was);
        let rel: Vec<String> = out.iter().map(|p| p.strip_prefix(&root).unwrap_or(p).replace('\\', "/")).collect();
        assert_eq!(rel, ["a.dat", "B.dat", "Zed.dat", "zzz.dat", "X_sub/d.dat", "y_sub/c.dat"]);
    }

    /// The recursive Plugins walk in live mode returns files case-insensitively sorted, and the
    /// subfolders in that order after the files.
    #[test]
    fn plugins_walk_is_case_insensitive_in_live_mode() {
        let was = framework::clock::deterministic();
        framework::clock::set_deterministic(false);
        let dir = tempfile::tempdir().expect("temp dir");
        for n in ["z_mod.dat", "A_mod.dat", "b_mod.dat"] {
            std::fs::write(dir.path().join(n), b"").unwrap();
        }
        std::fs::create_dir(dir.path().join("y_sub")).unwrap();
        std::fs::write(dir.path().join("y_sub").join("c.dat"), b"").unwrap();
        std::fs::create_dir(dir.path().join("X_sub")).unwrap();
        std::fs::write(dir.path().join("X_sub").join("d.dat"), b"").unwrap();
        let root = format!("{}/", dir.path().display());
        let mut out = Vec::new();
        read_directory_file_entries_recursive(&root, "*.dat", &mut out);
        framework::clock::set_deterministic(was);
        let rel: Vec<String> = out.iter().map(|p| p.strip_prefix(&root).unwrap_or(p).replace('\\', "/")).collect();
        assert_eq!(rel, ["A_mod.dat", "b_mod.dat", "z_mod.dat", "X_sub/d.dat", "y_sub/c.dat"]);
    }
}

#[cfg(test)]
mod segment_key_tests {
    use super::tests_decoded_cache::compressed_dbpf;
    use super::tests_plugin_loading::{key, scratch_dir};
    use super::*;
    use persist::iface::segment_mutation_stamp;

    fn plugin(tag: &str) -> String {
        let path = scratch_dir(tag).join("k.sc4lot").to_str().unwrap().to_string();
        std::fs::write(&path, compressed_dbpf()).unwrap();
        path
    }

    fn open_face(path: &str) -> (Rc<PackedFileSegment>, Rc<PackedFileFace>) {
        let seg = PackedFileSegment::new();
        assert!(seg.init() && seg.set_path(path) && seg.open(true, false));
        let face = PackedFileFace::over(&seg);
        assert!(PDBSegment::init(&*face));
        (seg, face)
    }

    fn static_keys(face: &PackedFileFace) -> Option<Vec<ResourceKey>> {
        let mut keys = Vec::new();
        face.for_each_static_key(&mut |k| keys.push(k)).then_some(keys)
    }

    /// An open read-only file offers every key its record test accepts, the compression directory
    /// included. Closing and reopening it advances the change counter, and a closed file offers
    /// nothing.
    #[test]
    fn read_only_file_offers_its_keys_and_signals_changes() {
        let (seg, face) = open_face(&plugin("static-keys"));
        let keys = static_keys(&face).expect("open and read only");
        assert!([key(1), key(2), DIR_KEY].iter().all(|k| keys.contains(k)));
        assert!(keys.iter().all(|k| face.test_for_record(k) != 0));
        assert_eq!(keys.len(), seg.get_record_count() as usize);

        let before = segment_mutation_stamp();
        assert!(seg.close());
        assert!(segment_mutation_stamp() > before, "close");
        assert_eq!(static_keys(&face), None);
        let before = segment_mutation_stamp();
        assert!(seg.open(true, false));
        assert!(segment_mutation_stamp() > before, "open");
        assert!(static_keys(&face).is_some());
    }

    /// A segment with a writer attached offers no keys, and attaching and dropping the writer both
    /// advance the change counter.
    #[test]
    fn segment_with_a_writer_offers_no_keys() {
        let gz = DBSegmentPackedFile::new();
        let face = PackedFileFace::with(gz);
        assert!(PDBSegment::init(&*face));
        assert!(PDBSegment::set_path(&*face, &EngineString::from_str(&plugin("writer-keys"))) != 0);
        let before = segment_mutation_stamp();
        assert!(PDBSegment::open(&*face, true, true));
        assert!(segment_mutation_stamp() > before, "writer attached");
        assert_eq!(static_keys(&face), None);
        let before = segment_mutation_stamp();
        assert!(PDBSegment::close(&*face) != 0);
        assert!(segment_mutation_stamp() > before, "writer dropped");
    }

    /// A record left open across a reopen with other contents keeps answering the record test for a
    /// key the new index lacks, so that segment must be asked on every lookup.
    #[test]
    fn stale_open_record_keeps_a_file_out_of_the_index() {
        let path = plugin("stale-record");
        let (seg, face) = open_face(&path);
        let record = face.open_record(&key(2), 1).expect("record 2");
        assert!(seg.close());
        let mut empty = compressed_dbpf();
        empty[0x24..0x28].fill(0);
        let other = scratch_dir("stale-record-2").join("k.sc4lot");
        std::fs::write(&other, empty).unwrap();
        assert!(seg.set_path(other.to_str().unwrap()) && seg.open(true, false));
        assert_ne!(face.test_for_record(&key(2)), 0);
        assert_eq!(static_keys(&face), None);
        drop(record);
    }

    /// The app face finds its segments by address: registering one twice keeps one entry, and
    /// lookups and removal give the app segment back.
    #[test]
    fn registered_app_segment_is_found_by_its_face() {
        let (seg, _) = open_face(&plugin("app-faces"));
        let rm = ResourceManager::new();
        let app: SegmentRef = seg;
        assert!(rm.register_db_segment_front(app.clone()));
        assert!(rm.register_db_segment_back(app.clone()));
        assert_eq!(rm.get_segment_count(), 1);
        let found = rm.find_db_segment(&key(1)).expect("found");
        assert_eq!(Rc::as_ptr(&found).cast::<()>(), Rc::as_ptr(&app).cast::<()>());
        assert!(rm.unregister_db_segment(&app));
        assert_eq!(rm.get_segment_count(), 0);
    }

    /// The weak registries drop dead entries as they grow instead of on every insert.
    #[test]
    fn pruned_map_drops_dead_entries_as_it_grows() {
        let mut map = PrunedMap::<bool>::default();
        for i in 0..10_000usize {
            map.insert(std::ptr::without_provenance(i + 1), i % 100 == 0, |alive| *alive);
        }
        assert!(map.entries.len() < 400, "{}", map.entries.len());
        assert_eq!(map.entries.values().filter(|alive| **alive).count(), 100);
    }
}

#[cfg(test)]
mod oom_guard_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn record_size_cap_rejects_huge_and_missing() {
        assert!(record_size_is_sane(0));
        assert!(record_size_is_sane(MAX_RECORD_SIZE));
        assert!(!record_size_is_sane(MAX_RECORD_SIZE + 1));
        assert!(!record_size_is_sane(0xFFFF_FFFE));
        assert!(!record_size_is_sane(u32::MAX));
    }

    #[test]
    fn index_must_fit_in_the_file() {
        assert!(index_fits_in_file(2, 0, 96, 136));
        assert!(!index_fits_in_file(2, 0, 96, 135));
        assert!(!index_fits_in_file(134_217_726, 0, 95, 96));
        assert!(!index_fits_in_file(1, 0, 200, 100));
    }

    #[test]
    fn hostile_96_byte_header_is_rejected_without_allocating_the_index() {
        let mut h = [0u8; 96];
        h[0..4].copy_from_slice(&PACKED_FILE_IDENTIFIER);
        h[0x24..0x28].copy_from_slice(&134_217_726u32.to_le_bytes());
        h[0x28..0x2c].copy_from_slice(&95u32.to_le_bytes());
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(&h).unwrap();
        tmp.flush().unwrap();
        assert!(parse_packed_file(tmp.path().to_str().unwrap(), false).is_none());
    }
}

/// A small bounded cache of open read-only handles, keyed by path, for plugin files that are read
/// without a memory map. Holding one descriptor per plugin would exhaust the process limit with
/// tens of thousands of plugins, so parsing closes the file and reads reopen it through here.
mod read_cache {
    use std::fs::File;
    use std::io::{Read, Seek, SeekFrom};
    use std::sync::{Arc, Mutex, OnceLock};

    /// The most read-only handles kept open at once.
    pub(super) const CAPACITY: usize = 64;

    type Slot = Arc<Mutex<File>>;

    /// Least recently used first.
    fn cache() -> &'static Mutex<Vec<(String, Slot)>> {
        static CACHE: OnceLock<Mutex<Vec<(String, Slot)>>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(Vec::with_capacity(CAPACITY)))
    }

    /// The handle for `path`, opened when absent; the least recently used one is closed to make room.
    fn slot(path: &str) -> Option<Slot> {
        let mut entries = cache().lock().ok()?;
        if let Some(i) = entries.iter().position(|(p, _)| p == path) {
            let hit = entries.remove(i);
            let slot = hit.1.clone();
            entries.push(hit);
            return Some(slot);
        }
        let slot = Arc::new(Mutex::new(File::open(path).ok()?));
        if entries.len() >= CAPACITY {
            entries.remove(0);
        }
        entries.push((path.to_string(), slot.clone()));
        Some(slot)
    }

    /// Fills `buf` from `path` at byte `at`. The cache lock is released before the read.
    pub(super) fn read_at(path: &str, at: u64, buf: &mut [u8]) -> Option<()> {
        let slot = slot(path)?;
        let mut f = slot.lock().ok()?;
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(buf).ok()
    }

    /// Closes the cached handle of `path`. Called before a path is written, renamed, deleted or
    /// closed so no reader keeps it open (a Windows rewrite would otherwise hit a sharing violation).
    pub(super) fn evict(path: &str) {
        if let Ok(mut entries) = cache().lock() {
            entries.retain(|(p, _)| p != path);
        }
    }

    /// How many handles are cached.
    #[cfg(test)]
    pub(super) fn len() -> usize {
        cache().lock().map_or(0, |e| e.len())
    }

    /// Whether `path` has a cached handle.
    #[cfg(test)]
    pub(super) fn contains(path: &str) -> bool {
        cache().lock().is_ok_and(|e| e.iter().any(|(p, _)| p == path))
    }
}

#[cfg(test)]
mod tests_read_cache {
    //! Unmapped plugin files hold no descriptor of their own; their reads go through a bounded cache.

    use super::tests_plugin_loading::{dbpf_bytes, key, scratch_dir};
    use super::*;

    #[test]
    fn unmapped_plugin_parse_holds_no_open_file_handle() {
        let path = scratch_dir("rc-parse").join("p.dat").to_str().unwrap().to_string();
        std::fs::write(&path, dbpf_bytes(&[key(1)])).unwrap();
        let parsed = parse_packed_file(&path, false).expect("valid dbpf");
        assert!(parsed.file.is_none());
        assert!(parsed.map.is_none());
    }

    #[test]
    fn unmapped_segment_reads_records_on_demand_and_evicts_cache() {
        let dir = scratch_dir("rc-many");
        let count = read_cache::CAPACITY + 20;
        let mut segs = Vec::new();
        let mut paths = Vec::new();
        for i in 0..count {
            let path = dir.join(format!("p{i}.dat")).to_str().unwrap().to_string();
            std::fs::write(&path, dbpf_bytes(&[key(i as u32)])).unwrap();
            let seg = PackedFileSegment::new();
            assert!(seg.init());
            let parsed = parse_packed_file(&path, false).unwrap();
            assert!(parsed.file.is_none());
            assert!(seg.open_parsed(parsed));
            assert!(seg.st().file.borrow().is_none());
            segs.push(seg);
            paths.push(path);
        }
        for _ in 0..2 {
            for (i, seg) in segs.iter().enumerate() {
                assert_eq!(seg.read_record(&key(i as u32)).unwrap(), vec![0x5au8; 8]);
                assert!(read_cache::len() <= read_cache::CAPACITY);
            }
        }
        // Evicting a path before a rewrite closes its handle, and reads reopen it afterwards.
        let last = paths.last().unwrap();
        assert!(read_cache::contains(last));
        note_path_written(last);
        assert!(!read_cache::contains(last));
        std::fs::write(last, dbpf_bytes(&[key(count as u32 - 1)])).unwrap();
        assert_eq!(segs.last().unwrap().read_record(&key(count as u32 - 1)).unwrap(), vec![0x5au8; 8]);
        for seg in &segs {
            assert!(seg.close());
        }
        assert!(!read_cache::contains(&paths[0]));
    }
}
