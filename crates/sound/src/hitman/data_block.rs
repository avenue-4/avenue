//! A loaded .hit file: its bytes, its entry points (`unordered_map`<id, offset>) and its file name.
//! Track code addresses are a [`CodePtr`]: the shared buffer plus an offset. A track therefore holds a reference to the block, which keeps the bytes alive.

use framework::collections::HashMap;
use std::cell::RefCell;
use std::rc::Rc;

use framework::cast::*;

/// A position in a block's bytes (`unsigned char*` of the original).
#[derive(Clone)]
pub struct CodePtr {
    pub data: Rc<[u8]>,
    pub pos: usize,
}

impl CodePtr {
    pub fn new(bytes: Rc<[u8]>, pos: usize) -> Self {
        Self { data: bytes, pos }
    }
    /// The address the original would hold (for debug info lookups).
    pub fn address(&self) -> usize {
        self.data.as_ptr() as usize + self.pos
    }
    /// Byte at `pos + k`; bytes past the end read as 0 (the original reads
    /// past the buffer, undefined behaviour).
    pub fn byte(&self, k: usize) -> u8 {
        self.data.get(self.pos + k).copied().unwrap_or(0)
    }
    /// Little-endian i32 at `pos + k` (same out-of-range rule).
    pub fn i32_at(&self, k: usize) -> i32 {
        i32::from_le_bytes([self.byte(k), self.byte(k + 1), self.byte(k + 2), self.byte(k + 3)])
    }
}

pub struct HitTrackDataBlock {
    /// f10 / f40: data start and size.
    data: RefCell<Rc<[u8]>>,
    /// f18: entry point id → offset.
    entry_points: RefCell<HashMap<u32, u32>>,
    /// f48: file name (upper case, see `SetFilename`).
    filename: RefCell<String>,
}

impl HitTrackDataBlock {
    pub fn new() -> Rc<Self> {
        Rc::new(HitTrackDataBlock {
            data: RefCell::new(Rc::from(Vec::new().into_boxed_slice())),
            entry_points: RefCell::new(HashMap::default()),
            filename: RefCell::new(String::new()),
        })
    }

    /// `DataStartAddress()`.
    pub fn data_start_address(&self) -> Rc<[u8]> {
        self.data.borrow().clone()
    }

    /// `DataSize()`.
    pub fn data_size(&self) -> u32 {
        self.data.borrow().len().trunc::<u32>()
    }

    /// GetEntryPointOffset(id, &offset).
    pub fn get_entry_point_offset(&self, id: u32) -> Option<u32> {
        self.entry_points.borrow().get(&id).copied()
    }

    /// GetFilename(StringInterface&).
    pub fn get_filename(&self) -> String {
        self.filename.borrow().clone()
    }

    /// SetDataBlock(ptr, size).
    pub fn set_data_block(&self, block_bytes: Rc<[u8]>) -> bool {
        *self.data.borrow_mut() = block_bytes;
        true
    }

    /// AddEntryPoint(id, offset): `map[id] = offset` (a later id wins).
    pub fn add_entry_point(&self, id: u32, offset: u32) -> bool {
        self.entry_points.borrow_mut().insert(id, offset);
        true
    }

    /// The entry points (diagnostics).
    pub fn entry_points(&self) -> Vec<(u32, u32)> {
        // order-free: sorted by (offset, id), a total order, right below
        let mut v: Vec<_> = self.entry_points.borrow().iter().map(|(k, v)| (*k, *v)).collect();
        v.sort_by_key(|e| (e.1, e.0));
        v
    }

    /// Stores the name. If it has no drive (always the case on the Mac, see [`crate::rzutil::hit_fullpath_upper`]), it is resolved against the application directory into a full path of at most 260 bytes, then converted to upper case.
    pub fn set_filename(&self, name: &str) {
        *self.filename.borrow_mut() = crate::rzutil::hit_fullpath_upper(name, &crate::rzutil::adir());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{com, ids, rzutil::AppDirectory};

    #[test]
    fn set_filename_is_made_absolute_with_adir_and_upper_cased() {
        com::reset_thread_registries();
        let b = HitTrackDataBlock::new();
        // No file system: Fullpath with an empty base, then MakeUpper.
        b.set_filename("Sound/Tracks.hit");
        assert_eq!(b.get_filename(), "SOUND/TRACKS.HIT");
        com::add_service(ids::SERVICE_FILESYSTEM, AppDirectory("/Game/App/".to_string()));
        // ADir() (not the data directory) is the base.
        com::add_service::<String>(ids::SERVICE_FILESYSTEM, "/Game/Data/".to_string());
        b.set_filename("Sound/../Hit/a.hit");
        assert_eq!(b.get_filename(), "/GAME/APP/HIT/A.HIT");
        com::reset_thread_registries();
    }
}
