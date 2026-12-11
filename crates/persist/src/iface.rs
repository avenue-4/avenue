//! The `Persist` COM interfaces: PersistDBSegment,
//! PersistDBRecord, PersistResourceInterface, the key list and filter, PersistResourceFactory,
//! PersistCacheStrategy and PersistResourceManagerInterface. They live here, next to
//! [`crate::resource_manager::PersistResourceManagerImpl`], and `av_iface` re-exports them under the
//! same names (moved from `av_iface::gz`, which depended on this crate already; no cycle).
//! Slots and IIDs: tools/sc4skel.py --rust-iface. Conventions: docs/reference/av-iface.md.

use framework::DynObj;
use framework::cast::*;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use framework::variant::VariantInterface;
pub use framework::{EngineString, Object};

/// PersistResourceKey: type, group, instance.
pub type PersistResourceKey = crate::ResourceKey;

/// Interface ID 0x856c8cf7 is answered by the directory-files object itself.
/// Callers use `set_allowed_id_positions` (from the segment-creation callback), `get_path`, `get_file_name_from_key` and `get_file_path_from_key` (from the exemplar viewers).
/// It is one trait for all callers, because two partial traits under the same IID would leave the object answering only one of them.
pub trait PersistDBSegmentDirectoryFiles {
    /// Sets the allowed ID positions from the two flags.
    fn set_allowed_id_positions(&self, a: bool, b: bool) -> bool;
    /// The segment's directory path. Setting it stores the path with platform separators and a trailing '/'; `get_path` copies it out.
    /// `get_file_path_from_key` reads the field directly, so the trait needs this accessor to reach it.
    fn path(&self) -> EngineString;
    /// Writes the file name for a resource key into `out`; returns a bool.
    fn get_file_name_from_key(&self, key: &PersistResourceKey, out: &mut EngineString) -> bool;
    /// Gets the file name for the key via `get_file_name_from_key`. If that fails, returns false and leaves `out` untouched.
    /// Otherwise `out` becomes the directory path followed by the file name, and returns true.
    fn get_file_path_from_key(&self, key: &PersistResourceKey, out: &mut EngineString) -> bool {
        let mut name = EngineString::new();
        if !self.get_file_name_from_key(key, &mut name) {
            return false;
        }
        out.copy_from(&self.path());
        out.append(name.as_str());
        true
    }
}
/// Interface ID for `PersistDBSegmentDirectoryFiles`.
pub const IID_IGZ_PERSIST_DB_SEGMENT_DIRECTORY_FILES: u32 = 0x856c_8cf7;
framework::interface_id!(dyn PersistDBSegmentDirectoryFiles = IID_IGZ_PERSIST_DB_SEGMENT_DIRECTORY_FILES);

/// PersistDBRecord (only slot 5 so far; the rest is passed through `PersistDBSegment`).
/// PersistDBRecord's IID (DBSegmentPackedFile's records answer it, 0xe56b8f03).
pub const IID_IGZ_PERSIST_DB_RECORD: u32 = 0xe56b_8f03;
framework::interface_id!(dyn PersistDBRecord = IID_IGZ_PERSIST_DB_RECORD);

pub trait PersistDBRecord: Object {
    /// Returns the record's resource key. Every record carries its key, so this is a pure accessor on the interface.
    fn get_key(&self) -> PersistResourceKey;
    /// Closes the record: returns the owning segment's close-record result, or 0 when the record has no segment.
    /// Called when reading string records. Every record implements it.
    fn close(&self) -> bool;
    /// The record as a serial record, for reading or writing its fields. The default is a record
    /// without field access; the packed-file and loose-file records answer with themselves.
    fn as_serial_record(self: Rc<Self>) -> Option<Rc<dyn PersistDBSerialRecord>> {
        None
    }
}
/// PersistResourceKeyFilter: slots of PersistResourceKeyFilterByType's vtable
/// (tools/sc4skel.py --rust-iface PersistResourceKeyFilter=PersistResourceKeyFilterByType).
/// IID 0x8865cd89 (the interface lookup x2).
pub const IID_IGZ_PERSIST_RESOURCE_KEY_FILTER: u32 = 0x8865cd89;
/// Slot 3 is pure in PersistResourceKeyFilter: every filter implements it.
pub trait PersistResourceKeyFilter: Object {
    /// Reports whether the key passes this by-type filter.
    fn is_key_included(&self, key: &PersistResourceKey) -> bool;
}
framework::interface_id!(dyn PersistResourceKeyFilter = IID_IGZ_PERSIST_RESOURCE_KEY_FILTER);
/// Interface ID 0x656b8f12 for the resource key list.
/// Only the methods used so far are declared; every [`PersistResourceKeyList`] implements them.
pub const IID_IGZ_PERSIST_RESOURCE_KEY_LIST: u32 = 0x656b8f12;
pub trait PersistResourceKeyListInterface: Object {
    /// Inserts the given key into the list; returns a bool.
    fn insert(&self, key: &PersistResourceKey) -> bool;
    /// Returns the number of keys in the list.
    fn size(&self) -> u32;
    /// Returns the key at index `i`.
    fn get_key(&self, i: u32) -> PersistResourceKey;
}
framework::interface_id!(dyn PersistResourceKeyListInterface = IID_IGZ_PERSIST_RESOURCE_KEY_LIST);

/// Counts the changes to the key sets of static segments (see
/// [`PersistDBSegment::for_each_static_key`]).
static SEGMENT_MUTATIONS: AtomicU64 = AtomicU64::new(0);

/// Avenue only: tells every key index that a segment was opened, closed, re-indexed or attached to
/// a writer.
pub fn note_segment_mutation() {
    SEGMENT_MUTATIONS.fetch_add(1, Ordering::Relaxed);
}

/// The current value of the segment change counter.
pub fn segment_mutation_stamp() -> u64 {
    SEGMENT_MUTATIONS.load(Ordering::Relaxed)
}

/// Interface ID 0x656b8f0c for the DB segment interface, implemented by the packed-file segment.
/// The whole group of methods is declared together.
pub const IID_IGZ_PERSIST_DB_SEGMENT: u32 = 0x656b8f0c;
/// Port implementer: the persist crate's DBPF segment (`avenue::iface::PersistDBSegment` is the boot's stand-in).
#[av_derive::fakeable]
pub trait PersistDBSegment: Object {
    // Slots 3 to 29 of the segment interface; slots 0 to 2 are the Object methods.
    // Slot 29, `Init(u32, string, bool)`, is kept as the interface's last method.
    fn init(&self) -> bool;
    /// Shuts the segment down; returns a bool.
    fn shutdown(&self) -> bool;
    /// Opens the segment with the two flags and returns the result.
    fn open(&self, readable: bool, writable: bool) -> bool;
    /// Reports whether the segment is open.
    fn is_open(&self) -> bool;
    /// Closes the segment; returns a u32.
    fn close(&self) -> u32;
    /// Flushes the segment; returns a bool.
    fn flush(&self) -> bool;
    /// Copies the segment's path into the given string. Returns no value.
    fn get_path(&self, out_path: &mut EngineString);
    /// Sets the segment's path from the given string; returns a u32.
    fn set_path(&self, new_path: &EngineString) -> u32;
    /// Locks the segment; returns a bool.
    fn lock(&self) -> bool;
    /// Unlocks the segment; returns a bool.
    fn unlock(&self) -> bool;
    /// Returns the segment's ID.
    fn get_segment_id(&self) -> u32;
    /// Sets the segment's ID; returns a bool.
    fn set_segment_id(&self, id: u32) -> bool;
    /// Counts the records, optionally restricted by a key filter; returns a u32.
    fn get_record_count(&self, key_filter: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32;
    /// Fills a key list with the segment's keys, filtered by the given filter.
    fn get_resource_key_list(
        &self,
        out_list: Option<&Rc<dyn PersistResourceKeyListInterface>>,
        key_filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> u32;
    /// Fills the given key list with the segment's keys; returns a bool.
    fn get_resource_key_list_2(&self, out_list: &dyn PersistResourceKeyListInterface) -> bool;
    /// Tests whether a record exists for the key; returns a u32.
    fn test_for_record(&self, res_key: &PersistResourceKey) -> u32;
    /// Returns the size of the record for the key.
    fn get_record_size(&self, res_key: &PersistResourceKey) -> u32;
    /// Opens the record for the key in the given mode; `None` when it cannot be opened.
    fn open_record(&self, res_key: &PersistResourceKey, mode: u32) -> Option<Rc<dyn PersistDBRecord>>;
    /// Creates a new record for the key; `None` when it cannot be created.
    fn create_new_record(&self, res_key: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>>;
    /// Closes the given record; returns a u32.
    fn close_record(&self, rec: Option<&Rc<dyn PersistDBRecord>>) -> u32;
    /// Closes the record behind the given handle; returns a bool.
    fn close_record_2(&self, rec_handle: &mut Option<Rc<dyn PersistDBRecord>>) -> bool;
    /// Aborts the given record; returns a u32.
    fn abort_record(&self, rec: Option<&Rc<dyn PersistDBRecord>>) -> u32;
    /// Aborts the record behind the given handle; returns a bool.
    fn abort_record_2(&self, rec_handle: &mut Option<Rc<dyn PersistDBRecord>>) -> bool;
    /// Deletes the record for the key; returns a u32.
    fn delete_record(&self, res_key: &PersistResourceKey) -> u32;
    /// Reads the record for the key into the buffer, with the size passed by reference; returns a u32.
    fn read_record(&self, res_key: &PersistResourceKey, buf: *mut c_void, out_size: &mut u32) -> u32;
    /// Writes the buffer as the record for the key; returns a u32.
    fn write_record(&self, res_key: &PersistResourceKey, buf: *mut c_void, len: u32) -> u32;
    /// Vtable slot 29: takes a `u32`, an optional string and a `bool`, and returns a `bool`.
    fn init_2(&self, id: u32, path: Option<&EngineString>, create: bool) -> bool;
    /// Avenue only: lets a segment whose key set cannot change on its own be indexed.
    ///
    /// A segment that returns `true` has passed to `f` every key [`Self::test_for_record`]
    /// accepts, and calls [`note_segment_mutation`] before that answer can differ for any key. A
    /// segment that returns `false` (the default) has not called `f` and is asked on every lookup.
    fn for_each_static_key(&self, _f: &mut dyn FnMut(PersistResourceKey)) -> bool {
        false
    }
}
framework::interface_id!(dyn PersistDBSegment = IID_IGZ_PERSIST_DB_SEGMENT);

/// Method table for the `PersistResourceInterface` interface, identified by IID `0x456b8f1d` (1164676893).
pub const IID_IGZ_PERSIST_RESOURCE: u32 = 0x456b8f1d;
/// Port implementer: PersistResource (av_scene3d's FSHTexture and the other resources).
pub trait PersistResourceInterface: Object {
    // Slot 3: returns the resource's key.
    fn get_key(&self) -> PersistResourceKey;
    /// Slot 4: sets the resource's key; returns a `bool`.
    fn set_key(&self, new_key: &PersistResourceKey) -> bool;
    /// Slot 5: returns the resource's type as a `u32`.
    fn get_type(&self) -> u32;
    /// Slot 6: returns the resource's group as a `u32`.
    fn get_group(&self) -> u32;
    /// Slot 7: returns the resource's instance as a `u32`.
    fn get_instance(&self) -> u32;
    /// Slot 8: sets the type from a `u32`; returns a `bool`.
    fn set_type(&self, type_id: u32) -> bool;
    /// Slot 9: sets the group from a `u32`; returns a `bool`.
    fn set_group(&self, group_id: u32) -> bool;
    /// Slot 10: sets the instance from a `u32`; returns a `bool`.
    fn set_instance(&self, instance_id: u32) -> bool;
    /// Slot 11: returns the reference count as a `u32`.
    fn get_ref_count(&self) -> u32;
    /// Not a slot: the PersistBinaryResourceInterface face (the interface lookup 0xca63d8e9) of a
    /// PersistBinaryResource, for the callers that hold the resource by reference
    /// (PersistBinaryResourceFactory's SerialRead/SerialWrite). None for every other resource
    /// (docs/ARCHITECTURE.md "COM in the port": a typed accessor where the port knows the type).
    fn as_binary_resource(&self) -> Option<&dyn crate::binary_resource::PersistBinaryResourceInterface> {
        None
    }
    /// The text of a string resource, for the factory that reads and writes it by reference.
    /// None for every other resource.
    fn as_string(&self) -> Option<&dyn framework::string::StringInterface> {
        None
    }
    // slot 12 FSHTexture::~FSHTexture(): Drop
    // slot 13 FSHTexture::~FSHTexture(): Drop
}
framework::interface_id!(dyn PersistResourceInterface = IID_IGZ_PERSIST_RESOURCE);

/// Ordered list of resource keys backed by a deque; duplicates are kept.
/// Insert appends to the back, Size returns the number of keys, and `GetKey` indexes the deque directly. This is the list created by the available-resource lookup.
pub struct PersistResourceKeyList {
    keys: std::cell::RefCell<std::collections::VecDeque<PersistResourceKey>>,
}

impl PersistResourceKeyList {
    /// `new PersistResourceKeyList()` + `AddRef` (the Rc).
    pub fn new() -> Rc<Self> {
        Rc::new(Self { keys: std::cell::RefCell::default() })
    }
    /// The keys in deque order (what `EnumKeys` walks).
    pub fn keys(&self) -> Vec<PersistResourceKey> {
        self.keys.borrow().iter().copied().collect()
    }
}

impl Object for PersistResourceKeyList {
    // Interface query: IIDs are matched in the order listed below.
    framework::interfaces! { PersistResourceKeyList {
        dyn framework::Object, // Matches IID `0x00000001`, the `Object` interface.
        dyn crate::iface::PersistResourceKeyListInterface, // Matches IID `0x656b8f12`, the `PersistResourceKeyListInterface` interface.,
    } }
    // AddRef/Release: the `Rc` (the original's count has no last-release action and no reader).
}

impl PersistResourceKeyListInterface for PersistResourceKeyList {
    /// Appends the key to the back of the list, keeping duplicates, and returns `true`.
    fn insert(&self, key: &PersistResourceKey) -> bool {
        self.keys.borrow_mut().push_back(*key);
        true
    }
    /// Returns the number of keys in the list.
    fn size(&self) -> u32 {
        self.keys.borrow().len().trunc::<u32>()
    }
    /// Returns the key at index `i`. There is no bounds check beyond indexing, so an out-of-range index panics.
    fn get_key(&self, i: u32) -> PersistResourceKey {
        self.keys.borrow()[i as usize]
    }
}

/// Method table for the persist-resource factory interface, IID `0xa56b8f17`. This IID is also the one requested when the factory is registered.
/// Interface outputs are returned as a [`DynObj`], i.e. the `Rc<dyn IFoo>` that interface lookup produces.
pub const IID_IGZ_PERSIST_RESOURCE_FACTORY: u32 = 0xa56b8f17;
pub trait PersistResourceFactory: Object {
    /// Slot 3: creates an instance from a type id and an IID.
    fn create_instance(
        &self,
        type_id: u32,
        iid: u32,
        out: &mut Option<DynObj>,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool;
    /// Slot 4: creates an instance from a persist DB record and an IID.
    fn create_instance_from_record(
        &self,
        rec: &Rc<dyn PersistDBRecord>,
        iid: u32,
        out: &mut Option<DynObj>,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool;
    /// Slot 5: reads the resource from the given DB record; returns a `bool`.
    fn read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBRecord>) -> bool;
    /// Slot 6: writes the resource to the given DB record; returns a `bool`.
    fn write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBRecord>) -> bool;
}
framework::interface_id!(dyn PersistResourceFactory = IID_IGZ_PERSIST_RESOURCE_FACTORY);

/// Method table for the cache strategy interface, IID `0x6bb923e4`.
/// The garbage-collect method (slot 21) belongs to the implementing type, not to this interface.
pub const IID_IGZ_PERSIST_CACHE_STRATEGY: u32 = 0x6bb923e4;
pub trait PersistCacheStrategy: Object {
    /// Slot 3: initialises the cache strategy; returns a `bool`.
    fn init(&self) -> bool;
    /// Slot 4: shuts the cache strategy down; returns a `bool`.
    fn shutdown(&self) -> bool;
    /// Slot 5: sets the resource-key filter.
    fn set_key_filter(&self, filter: Option<&Rc<dyn PersistResourceKeyFilter>>);
    /// Slot 6: returns the current resource-key filter, if any.
    fn get_key_filter(&self) -> Option<Rc<dyn PersistResourceKeyFilter>>;
    /// Slot 7: looks up a cached resource by key and returns it through the out parameter; returns a `bool`.
    fn get_resource(&self, key: &PersistResourceKey, out: &mut Option<Rc<dyn PersistResourceInterface>>) -> bool;
    /// Slot 8: caches a resource under a key; returns a `bool`.
    fn cache_resource(&self, key: &PersistResourceKey, res: &Rc<dyn PersistResourceInterface>) -> bool;
    /// Slot 9: removes a key's resource from the cache; returns a `bool`.
    fn uncache_resource(&self, key: &PersistResourceKey) -> bool;
    /// Slot 10: returns whether a resource is cached for the key.
    fn has_cached_resource(&self, key: &PersistResourceKey) -> bool;
    /// Slot 11: returns whether the key's resource can be cached.
    fn can_cache_resource(&self, key: &PersistResourceKey) -> bool;
    /// Slot 12: fills the given list with cached keys, filtered by the given key filter.
    fn get_cached_resource_list(
        &self,
        list: &Rc<dyn PersistResourceKeyListInterface>,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> u32;
    /// Slot 13: fills the given list with cached keys of one type; returns a `u32`.
    fn get_cached_resource_list_for_type(&self, list: &Rc<dyn PersistResourceKeyListInterface>, type_id: u32) -> u32;
    /// Slot 14: idle-time hook taking a `u32`; returns a `bool`.
    fn on_idle(&self, budget: u32) -> bool;
    /// Slot 15: returns whether garbage collection is active.
    fn is_garbage_collection_active(&self) -> bool;
    /// Slot 16: turns garbage collection on or off; returns a `bool`.
    fn set_garbage_collection_active(&self, on: bool) -> bool;
    /// Slot 17: forces a garbage collection pass; returns a `bool`.
    fn force_garbage_collection(&self) -> bool;
    /// Slot 18: flushes the cache.
    fn flush_cache(&self);
}
framework::interface_id!(dyn PersistCacheStrategy = IID_IGZ_PERSIST_CACHE_STRATEGY);

/// Out-parameters are typed by hand: `void**` outs are a [`DynObj`] (the `Rc<dyn IFoo>` obtained through query-interface), `T**` outs are `&mut Option<Rc<dyn T>>` (the Rc carries the added reference), and `bool` results are the low byte that callers test.
pub const IID_IGZ_PERSIST_RESOURCE_MANAGER: u32 = 0x656b8efc;
/// Service ID under which the persist resource manager is registered as a system service, at priority 1000000.
pub const SERVICE_IGZ_PERSIST_RESOURCE_MANAGER: u32 = 0x056b906e;
pub type ResourceOut<'a> = &'a mut Option<DynObj>;
#[av_derive::fakeable]
pub trait PersistResourceManagerInterface: Object {
    fn get_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool;
    fn get_private_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool;
    fn get_new_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool;
    fn get_new_resource_2(
        &self,
        type_id: u32,
        iid: u32,
        out: ResourceOut,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool;
    fn register_resource(&self, key: &PersistResourceKey, res: &Rc<dyn PersistResourceInterface>) -> bool;
    fn register_resource_2(&self, res: Option<&Rc<dyn PersistResourceInterface>>) -> bool;
    fn unregister_resource(&self, key: &PersistResourceKey) -> bool;
    fn has_registered_resource(&self, key: &PersistResourceKey) -> bool;
    fn save(&self, key: &PersistResourceKey, seg: &Rc<dyn PersistDBSegment>) -> bool;
    fn save_2(&self, keys: &Rc<dyn PersistResourceKeyListInterface>, seg: &Rc<dyn PersistDBSegment>) -> bool;
    fn save_resource(
        &self,
        res: Option<&Rc<dyn PersistResourceInterface>>,
        key: &PersistResourceKey,
        seg: &Rc<dyn PersistDBSegment>,
    ) -> bool;
    fn test_for_key(&self, key: &PersistResourceKey) -> bool;
    /// The keys of the cached resources the filter accepts, as a new list; the count is the list's size.
    fn get_resource_list(
        &self,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> Option<Rc<dyn PersistResourceKeyListInterface>>;
    /// The keys of the cached resources of one type, as a new list.
    fn get_resource_list_for_type(&self, type_id: u32) -> Option<Rc<dyn PersistResourceKeyListInterface>>;
    /// The keys every segment holds that the filter accepts, as a new list; the count is the list's size.
    fn get_available_resource_list(
        &self,
        filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> Option<Rc<dyn PersistResourceKeyListInterface>>;
    /// The keys of one type every segment holds, as a new list.
    fn get_available_resource_list_for_type(&self, type_id: u32) -> Option<Rc<dyn PersistResourceKeyListInterface>>;
    fn register_object_factory(
        &self,
        clsid: u32,
        type_id: u32,
        factory: Option<&Rc<dyn PersistResourceFactory>>,
    ) -> bool;
    fn unregister_object_factory(&self, clsid: u32) -> bool;
    /// The factory that handles the resource's type.
    fn find_object_factory(&self, res: &dyn PersistResourceInterface) -> Option<Rc<dyn PersistResourceFactory>>;
    /// The factory that handles the key's type.
    fn find_object_factory_2(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistResourceFactory>>;
    /// The factory registered for a resource type.
    fn find_object_factory_3(&self, type_id: u32) -> Option<Rc<dyn PersistResourceFactory>>;
    fn get_factory_count(&self) -> u32;
    fn get_factory_by_index(&self, i: u32) -> Option<Rc<dyn PersistResourceFactory>>;
    fn register_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
    fn register_db_segment_front(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
    fn register_db_segment_back(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
    fn unregister_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
    fn test_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
    /// The first registered segment that holds a record for `key`.
    fn find_db_segment(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>>;
    /// The first registered segment with the given segment id.
    fn find_db_segment_2(&self, segment_id: u32) -> Option<Rc<dyn PersistDBSegment>>;
    fn get_segment_count(&self) -> u32;
    fn get_segment_by_index(&self, i: u32) -> Option<Rc<dyn PersistDBSegment>>;
    fn enumerate_db_segments(&self, out: Option<&mut Vec<Rc<dyn PersistDBSegment>>>, count: &mut u32) -> u32;
    fn enumerate_db_segments_2(&self, f: &mut dyn FnMut(&Rc<dyn PersistDBSegment>) -> bool) -> u32;
    fn open_db_record(&self, key: &PersistResourceKey, out: &mut Option<Rc<dyn PersistDBRecord>>, write: bool) -> bool;
    fn close_db_record(&self, key: &PersistResourceKey, rec: &mut Option<Rc<dyn PersistDBRecord>>) -> bool;
    fn add_cache_strategy(&self, s: Option<&Rc<dyn PersistCacheStrategy>>) -> bool;
    fn remove_cache_strategy(&self, s: Option<&Rc<dyn PersistCacheStrategy>>) -> bool;
    /// Returns whether garbage collection is currently active.
    fn is_garbage_collection_active(&self) -> bool;
    /// Sets whether garbage collection is active.
    fn set_garbage_collection_active(&self, on: bool) -> bool;
    /// Forces a garbage collection run.
    fn force_garbage_collection(&self) -> bool;

    /// Returns the resource as a COM object when it answers `iid`; callers then use `.role::<dyn I>()`.
    /// The default goes through `get_resource`: it first queries with `iid` and reads the result as the object. If that fails, it retries once with IID 1 for `Rc<dyn Object>`, because the stored object may be an `Rc<dyn IFoo>` of a type this crate cannot name.
    fn get_resource_unknown(&self, key: &PersistResourceKey, iid: u32) -> Option<Rc<dyn Object>> {
        face_unknown(|i, out| self.get_resource(key, i, out, 0, None), iid)
    }
    /// Typed variant of the private resource lookup, as [`get_resource_unknown`].
    ///
    /// [`get_resource_unknown`]: PersistResourceManagerInterface::get_resource_unknown
    fn get_private_resource_unknown(&self, key: &PersistResourceKey, iid: u32) -> Option<Rc<dyn Object>> {
        face_unknown(|i, out| self.get_private_resource(key, i, out, 0, None), iid)
    }
}

/// A `GetResource` `out` as `Rc<dyn Object>` (see `get_resource_unknown`).
fn face_unknown(get: impl Fn(u32, ResourceOut) -> bool, iid: u32) -> Option<Rc<dyn Object>> {
    let mut out = None;
    if !get(iid, &mut out) {
        return None;
    }
    out
}
framework::interface_id!(dyn PersistResourceManagerInterface = IID_IGZ_PERSIST_RESOURCE_MANAGER);

#[cfg(test)]
mod tests {
    use super::*;
    use framework::object::RoleLookup;

    /// Answers queries for IID 1 and 0x656b8f12; all other IIDs are refused.
    #[test]
    fn key_list_faces() {
        assert_eq!(PersistResourceKeyList::interface_ids(), &[1, IID_IGZ_PERSIST_RESOURCE_KEY_LIST]);
        let l = PersistResourceKeyList::new();
        assert!(l.role::<dyn Object>().is_some());
        let k = l.role::<dyn PersistResourceKeyListInterface>().unwrap();
        assert!(k.insert(&PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 }));
        assert_eq!(l.size(), 1);
        assert!(l.clone().by_id(IID_IGZ_PERSIST_RESOURCE_KEY_FILTER).is_none());
    }
}

/// Base implementation for resource types whose `key: Cell<PersistResourceKey>` field is counted by the `Rc`.
/// Provides one `impl PersistResourceInterface` with the key accessors and `get_ref_count`, plus the type's own methods after a `;` (`persist_resource_base! { T; fn as_binary_resource(..) {..} }`).
/// See docs/MACROS.md F5.
#[macro_export]
macro_rules! persist_resource_base {
    ($t:ty $(; $($own:tt)*)?) => {
        impl $crate::iface::PersistResourceInterface for $t {
            /// Returns the resource's key.
            fn get_key(&self) -> $crate::iface::PersistResourceKey {
                self.key.get()
            }
            /// Sets the resource's key.
            fn set_key(&self, new_key: &$crate::iface::PersistResourceKey) -> bool {
                self.key.set(*new_key);
                true
            }
            /// Returns the resource type ID.
            fn get_type(&self) -> u32 {
                self.key.get().type_id
            }
            /// Returns the group ID.
            fn get_group(&self) -> u32 {
                self.key.get().group_id
            }
            /// Returns the instance ID.
            fn get_instance(&self) -> u32 {
                self.key.get().instance_id
            }
            /// Sets the resource type ID.
            fn set_type(&self, type_id: u32) -> bool {
                let mut k = self.key.get();
                k.type_id = type_id;
                self.key.set(k);
                true
            }
            /// Sets the group ID.
            fn set_group(&self, group_id: u32) -> bool {
                let mut k = self.key.get();
                k.group_id = group_id;
                self.key.set(k);
                true
            }
            /// Sets the instance ID.
            fn set_instance(&self, instance_id: u32) -> bool {
                let mut k = self.key.get();
                k.instance_id = instance_id;
                self.key.set(k);
                true
            }
            /// Returns the reference count. The `Rc` owns the resource and no caller reads the count, so this reports the one reference a caller holds.
            fn get_ref_count(&self) -> u32 {
                1
            }
            $($($own)*)?
        }
    };
}

/// Trait for the persist DB serial record, limited to its first 57 virtual slots.
/// Slots 27 and 51–54 are pure virtual and are named after a related packed-file read record.
/// `bool` results use only the low byte of the return value.
/// Array accessors take a slice together with the element count the caller supplies.
/// The interface ID is 0xc56b8f08 (-982806776).
pub const IID_IGZ_PERSIST_DB_SERIAL_RECORD: u32 = 0xc56b8f08;
/// Port implementer: the records of the persist segments (DBReadRecordPackedFile and kin).
#[av_derive::fakeable]
pub trait PersistDBSerialRecord: Object {
    /// Returns this record as an `PersistDBRecord`, if available.
    fn as_igz_persist_db_record(&self) -> Option<Rc<dyn PersistDBRecord>>;
    /// Reads a `u8` field into the given reference, returning a `bool`.
    fn get_field_uint8_ref(&self, v: &mut u8) -> bool;
    /// Reads `count` `u8` values from the field into the destination slice, returning a `bool`.
    fn get_field_uint8(&self, dst: &mut [u8], count: u32) -> bool;
    /// Reads an `i8` field into the given reference, returning a `bool`.
    fn get_field_sint8(&self, v: &mut i8) -> bool;
    /// Reads `count` `i8` values from the field into the destination slice, returning a `bool`.
    fn get_field_sint8_array(&self, dst: &mut [i8], count: u32) -> bool;
    /// Reads a `u16` field into the given reference, returning a `bool`.
    fn get_field_uint16(&self, v: &mut u16) -> bool;
    /// Reads `count` `u16` values from the field into the destination slice, returning a `bool`.
    fn get_field_uint16_array(&self, dst: &mut [u16], count: u32) -> bool;
    /// Reads an `i16` field into the given reference, returning a `bool`.
    fn get_field_sint16(&self, v: &mut i16) -> bool;
    /// Reads `count` `i16` values from the field into the destination slice, returning a `bool`.
    fn get_field_sint16_array(&self, dst: &mut [i16], count: u32) -> bool;
    /// Reads a `u32` field into the given reference, returning a `bool`.
    fn get_field_uint32(&self, v: &mut u32) -> bool;
    /// Reads `count` `u32` values from the field into the destination slice, returning a `bool`.
    fn get_field_uint32_array(&self, dst: &mut [u32], count: u32) -> bool;
    /// Reads an `i32` field into the given reference, returning a `bool`.
    fn get_field_sint32(&self, v: &mut i32) -> bool;
    /// Reads `count` `i32` values from the field into the destination slice, returning a `bool`.
    fn get_field_sint32_array(&self, dst: &mut [i32], count: u32) -> bool;
    /// Reads a `u64` field into the given reference, returning a `bool`.
    fn get_field_uint64(&self, v: &mut u64) -> bool;
    /// Reads `count` `u64` values from the field into the destination slice, returning a `bool`.
    fn get_field_uint64_array(&self, dst: &mut [u64], count: u32) -> bool;
    /// Reads an `i64` field into the given reference, returning a `bool`.
    fn get_field_sint64(&self, v: &mut i64) -> bool;
    /// Reads `count` `i64` values from the field into the destination slice, returning a `bool`.
    fn get_field_sint64_array(&self, dst: &mut [i64], count: u32) -> bool;
    /// Reads an `f32` field into the given reference, returning a `bool`.
    fn get_field_float32(&self, v: &mut f32) -> bool;
    /// Reads `count` `f32` values from the field into the destination slice, returning a `bool`.
    fn get_field_float32_array(&self, dst: &mut [f32], count: u32) -> bool;
    /// Reads an `f64` field into the given reference, returning a `bool`.
    fn get_field_float64(&self, v: &mut f64) -> bool;
    /// Reads `count` `f64` values from the field into the destination slice, returning a `bool`.
    fn get_field_float64_array(&self, dst: &mut [f64], count: u32) -> bool;
    /// Reads a string field into the given string, returning a `bool`.
    fn get_field_string(&self, v: &mut EngineString) -> bool;
    /// Reads a resource key field into the given value, returning a `bool`.
    fn get_field_res_key(&self, v: &mut PersistResourceKey) -> bool;
    /// Reads a variant field into the given option, returning a `bool`.
    fn get_field_variant(&self, v: &mut Option<Rc<dyn VariantInterface>>) -> bool;
    /// Reads `count` bytes into `dst`.
    fn get_field_void(&self, dst: &mut [u8], count: u32) -> bool;
    /// Sets a `u8` field to the given value, returning a `bool`.
    fn set_field_uint8(&self, v: u8) -> bool;
    fn set_field_uint8_array(&self, src: &[u8]) -> bool;
    fn set_field_sint8(&self, v: i8) -> bool;
    fn set_field_sint8_array(&self, src: &[i8]) -> bool;
    fn set_field_uint16(&self, v: u16) -> bool;
    fn set_field_uint16_array(&self, src: &[u16]) -> bool;
    fn set_field_sint16(&self, v: i16) -> bool;
    fn set_field_sint16_array(&self, src: &[i16]) -> bool;
    fn set_field_uint32(&self, v: u32) -> bool;
    fn set_field_uint32_array(&self, src: &[u32]) -> bool;
    fn set_field_sint32(&self, v: i32) -> bool;
    fn set_field_sint32_array(&self, src: &[i32]) -> bool;
    fn set_field_uint64(&self, v: u64) -> bool;
    fn set_field_uint64_array(&self, src: &[u64]) -> bool;
    fn set_field_sint64(&self, v: i64) -> bool;
    fn set_field_sint64_array(&self, src: &[i64]) -> bool;
    fn set_field_float32(&self, v: f32) -> bool;
    fn set_field_float32_array(&self, src: &[f32]) -> bool;
    fn set_field_float64(&self, v: f64) -> bool;
    fn set_field_float64_array(&self, src: &[f64]) -> bool;
    fn set_field_string(&self, v: &EngineString) -> bool;
    fn set_field_res_key(&self, v: &PersistResourceKey) -> bool;
    fn set_field_variant(&self, v: &dyn VariantInterface) -> bool;
    fn set_field_void(&self, src: &[u8]) -> bool;
    fn get_size(&self) -> u32;
    fn set_size(&self, size: u32) -> bool;
    fn get_position(&self) -> u32;
    fn seek_absolute(&self, pos: u32) -> bool;
    fn seek_relative(&self, delta: i32) -> bool;
}
framework::interface_id!(dyn PersistDBSerialRecord = IID_IGZ_PERSIST_DB_SERIAL_RECORD);
