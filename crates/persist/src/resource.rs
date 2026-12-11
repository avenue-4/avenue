use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader, Seek};
use std::path::{Path, PathBuf};

use crate::dbpf::{DBPF, TGI};

pub type ResourceKey = TGI;

/// Metadata about a resource in the archive.
pub struct ResourceInfo {
    pub archive_path: PathBuf,
    pub compressed: bool,
    pub size: u32,
    pub decompressed_size: Option<u32>,
}

/// Manages loaded DBPF archives and provides resource lookup by TGI.
/// Segments registered later override earlier ones for the same TGI.
pub struct PersistResourceManager {
    archives: Vec<LoadedArchive>,
    /// TGI -> entry. A `BTreeMap` (TGI order: type, group, instance), not a `HashMap`: `keys()` and the
    /// `keys_by`_* filters hand the order to their callers, and std's `RandomState` changes it every run (B0272).
    index: BTreeMap<ResourceKey, ArchiveRef>,
}

struct LoadedArchive {
    path: PathBuf,
    dbpf: DBPF,
}

#[derive(Clone, Copy)]
struct ArchiveRef {
    archive_idx: usize,
    entry_idx: usize,
}

impl PersistResourceManager {
    pub fn new() -> Self {
        Self { archives: Vec::new(), index: BTreeMap::new() }
    }

    /// Load a DBPF archive from a file path.
    pub fn load_archive_from_path(&mut self, path: &Path) -> io::Result<()> {
        let file = File::open(path)?;
        let mut reader = BufReader::new(file);
        let dbpf = DBPF::read(&mut reader)?;
        self.register_archive(path.to_path_buf(), dbpf);
        Ok(())
    }

    /// Loads `path` as a plugin only if its extension is one of [`crate::dbpf::PLUGIN_EXTENSIONS`] and its first 4 bytes are "DBPF".
    /// Returns `Ok(false)` without opening the file for any other extension (`.txt`, `.png`, `.DS_Store`, ...), and `Ok(false)` after reading only 4 bytes when the header is not at offset 0, so a large non-DBPF file is never scanned.
    /// Unlike the default loader, which opens every file and falls back to a whole-file header scan, this is the opt-in fast path.
    /// Registers exactly what [`Self::load_archive_from_path`] would.
    pub fn load_plugin_from_path(&mut self, path: &Path) -> io::Result<bool> {
        if !crate::dbpf::is_plugin_file_name(path) {
            return Ok(false);
        }
        let mut reader = BufReader::new(File::open(path)?);
        if !crate::dbpf::has_dbpf_magic_at_start(&mut reader)? {
            return Ok(false);
        }
        reader.seek(std::io::SeekFrom::Start(0))?;
        let dbpf = DBPF::read(&mut reader)?;
        self.register_archive(path.to_path_buf(), dbpf);
        Ok(true)
    }

    /// B0420: [`Self::load_plugin_from_path`] over `paths`, in the order given (later plugins
    /// override earlier ones for the same TGI, as in [`Self::register_archive`]). Returns how
    /// many were registered; stops at the first I/O or parse error of a candidate.
    pub fn load_plugins<P: AsRef<Path>>(&mut self, paths: impl IntoIterator<Item = P>) -> io::Result<usize> {
        let mut loaded = 0;
        for p in paths {
            if self.load_plugin_from_path(p.as_ref())? {
                loaded += 1;
            }
        }
        Ok(loaded)
    }

    /// Register a pre-loaded DBPF archive.
    /// Later archives override earlier ones for the same TGI.
    pub fn register_archive(&mut self, path: PathBuf, dbpf: DBPF) {
        let archive_idx = self.archives.len();
        for (entry_idx, entry) in dbpf.entries.iter().enumerate() {
            self.index.insert(entry.tgi, ArchiveRef { archive_idx, entry_idx });
        }
        self.archives.push(LoadedArchive { path, dbpf });
    }

    /// Register with front priority — overrides ALL existing entries for the same TGI.
    pub fn register_archive_front(&mut self, path: PathBuf, dbpf: DBPF) {
        let archive_idx = self.archives.len();
        for (entry_idx, entry) in dbpf.entries.iter().enumerate() {
            self.index.insert(entry.tgi, ArchiveRef { archive_idx, entry_idx });
        }
        self.archives.push(LoadedArchive { path, dbpf });
    }

    pub fn find_resource(&self, key: &ResourceKey) -> bool {
        self.index.contains_key(key)
    }

    /// Get metadata about a resource.
    pub fn get_resource_info(&self, key: &ResourceKey) -> Option<ResourceInfo> {
        let aref = self.index.get(key)?;
        let archive = &self.archives[aref.archive_idx];
        let entry = &archive.dbpf.entries[aref.entry_idx];
        Some(ResourceInfo {
            archive_path: archive.path.clone(),
            compressed: entry.compressed,
            size: entry.size,
            decompressed_size: entry.decompressed_size,
        })
    }

    /// Read a resource's raw data (decompressed if needed).
    pub fn get_resource(&self, key: &ResourceKey) -> io::Result<Vec<u8>> {
        let aref = self.index.get(key).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("TGI not found: {:08X}/{:08X}/{:08X}", key.type_id, key.group_id, key.instance_id),
            )
        })?;
        let archive = &self.archives[aref.archive_idx];
        let entry = &archive.dbpf.entries[aref.entry_idx];
        let mut file = BufReader::new(File::open(&archive.path)?);
        archive.dbpf.read_entry(&mut file, entry)
    }

    /// Iterate all resource keys.
    pub fn keys(&self) -> impl Iterator<Item = &ResourceKey> {
        self.index.keys()
    }

    /// Iterate resources matching a type ID.
    pub fn keys_by_type(&self, type_id: u32) -> impl Iterator<Item = &ResourceKey> {
        self.index.keys().filter(move |k| k.type_id == type_id)
    }

    /// Find all resources matching a group ID.
    pub fn keys_by_group(&self, group_id: u32) -> impl Iterator<Item = &ResourceKey> {
        self.index.keys().filter(move |k| k.group_id == group_id)
    }

    pub fn archive_count(&self) -> usize {
        self.archives.len()
    }

    pub fn total_resources(&self) -> usize {
        self.index.len()
    }
}

impl Default for PersistResourceManager {
    fn default() -> Self {
        Self::new()
    }
}

/// PersistResourceKeyFilter — filters resources by key criteria.
pub trait ResourceKeyFilter {
    fn is_key_included(&self, key: &ResourceKey) -> bool;
}

/// Filters resource keys by type ID.
pub struct ResourceKeyFilterByType {
    type_id: u32,
}

impl ResourceKeyFilterByType {
    pub fn new(type_id: u32) -> Self {
        Self { type_id }
    }
}

impl ResourceKeyFilter for ResourceKeyFilterByType {
    fn is_key_included(&self, key: &ResourceKey) -> bool {
        key.type_id == self.type_id
    }
}

/// A list of resource keys.
pub struct ResourceKeyList {
    keys: Vec<ResourceKey>,
}

impl ResourceKeyList {
    pub fn new() -> Self {
        Self { keys: Vec::new() }
    }

    pub fn insert(&mut self, key: ResourceKey) {
        if !self.keys.contains(&key) {
            self.keys.push(key);
        }
    }

    pub fn remove(&mut self, key: &ResourceKey) -> bool {
        if let Some(pos) = self.keys.iter().position(|k| k == key) {
            self.keys.remove(pos);
            true
        } else {
            false
        }
    }

    pub fn contains(&self, key: &ResourceKey) -> bool {
        self.keys.contains(key)
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &ResourceKey> {
        self.keys.iter()
    }
}

impl Default for ResourceKeyList {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "resource/tests_plugin_loading.rs"]
mod tests_plugin_loading;
