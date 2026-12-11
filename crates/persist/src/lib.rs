#![forbid(unsafe_code)]

pub mod binary_resource;
pub mod binary_serializer;
pub mod cache_strategy;
pub mod dbpf;
pub mod dbpf_writer;
pub mod fast_compression;
pub mod iface;
pub mod record;
pub mod resource;
pub mod resource_manager;
pub mod serializer;
pub mod string_resource;

pub use binary_resource::{PersistBinaryResource, PersistBinaryResourceFactory, PersistBinaryResourceInterface};
pub use binary_serializer::{DependentResource, PersistSerializable, read_root, write_root};
pub use cache_strategy::PersistCacheStrategyBasic;
pub use dbpf::DBPF;
pub use dbpf_writer::DBPFWriter;
pub use record::{FieldString, SerialRecord};
pub use resource::{
    PersistResourceManager, ResourceInfo, ResourceKey, ResourceKeyFilter, ResourceKeyFilterByType, ResourceKeyList,
};
pub use resource_manager::PersistResourceManagerImpl;
