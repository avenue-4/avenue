//! Shared by the carved domain crates and the app.
//! The Persist interfaces the app calls, slot by slot. Method labels follow the same `label.Method args` form, so a Rust fake can log matching lines.
//! Persist is not ported yet: `avenue::res` holds the stand-ins the boot registers (resource manager and packed-file / directory segments over `persist::DBPF`). Only the slots the boot reaches are here; the record / resource object layer is reduced to record bytes, a documented divergence (see `res`).

use std::rc::Rc;

pub use persist::ResourceKey;

pub trait PersistDBSegment {
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
    fn open(&self, read: bool, write: bool) -> bool;
    fn is_open(&self) -> bool;
    fn close(&self) -> bool;
    fn get_path(&self) -> String;
    fn set_path(&self, path: &str) -> bool;
    fn get_segment_id(&self) -> u32;
    fn set_segment_id(&self, id: u32) -> bool;
    fn get_record_count(&self) -> u32;
    fn get_resource_key_list(&self) -> Vec<ResourceKey>;
    fn test_for_record(&self, key: &ResourceKey) -> bool;
    fn get_record_size(&self, key: &ResourceKey) -> Option<u32>;
    /// Returns the decompressed record.
    fn read_record(&self, key: &ResourceKey) -> Option<Vec<u8>>;
    fn write_record(&self, key: &ResourceKey, record_bytes: &[u8]) -> bool;
}

pub type SegmentRef = Rc<dyn PersistDBSegment>;

/// PersistResourceManagerInterface (slots of PersistResourceManagerImpl).
pub trait PersistResourceManagerInterface {
    /// Gets the resource, reduced to the record bytes
    /// of the highest-priority segment that has the key.
    fn get_resource_data(&self, key: &ResourceKey) -> Option<Vec<u8>>;
    fn test_for_key(&self, key: &ResourceKey) -> bool;
    /// Every key of that type (all keys for `None`),
    /// no duplicates, in segment order.
    fn get_resource_key_list(&self, type_id: Option<u32>) -> Vec<ResourceKey>;
    /// Registers a factory CLSID for the resource `TypeID`: a null factory
    /// asks COM for the class (every caller of the app passes null).
    fn register_object_factory(
        &self,
        clsid: u32,
        type_id: u32,
        factory: Option<&Rc<dyn persist::iface::PersistResourceFactory>>,
    ) -> bool;
    /// The CLSID registered for the type.
    fn find_object_factory(&self, type_id: u32) -> Option<u32>;
    fn register_db_segment(&self, seg: SegmentRef) -> bool;
    /// Unregisters the segment, then pushes it onto the back of the deque so it is asked last. Returns `true`.
    fn register_db_segment_back(&self, seg: SegmentRef) -> bool;
    fn unregister_db_segment(&self, seg: &SegmentRef) -> bool;
    fn get_segment_count(&self) -> u32;
    fn get_segment_by_index(&self, i: u32) -> Option<SegmentRef>;
    /// Forces garbage collection; the app calls it from its idle handler.
    fn force_garbage_collection(&self) -> bool;
}

pub type ResourceManagerRef = Rc<dyn PersistResourceManagerInterface>;
