//! The DB record that the segment data sources read through, opened from the resource manager under this key.
//! Reads are all-or-nothing: a read that would extend past the end of the record (position + n > size) fails without reading anything.
//! DBPF records are little-endian and the reader does not byte-swap, since the target platform is little-endian.

use persist::ResourceKey;

use crate::resources;
use framework::cast::*;

/// An open record (the whole record is held in memory, as the RAM records
/// of compressed entries are in the original).
pub struct RecordStream {
    data: Vec<u8>,
    pos: usize,
}

impl RecordStream {
    /// OpenDBRecord(key, &rec, false): `None` when no segment has the key.
    pub fn open(key: &ResourceKey) -> Option<Self> {
        resources::read_record(key).map(|data| Self { data, pos: 0 })
    }

    /// A stream over bytes already in memory (tests).
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self { data: bytes, pos: 0 }
    }

    /// `GetSize()`.
    pub fn size(&self) -> u32 {
        self.data.len().trunc::<u32>()
    }

    /// Current read position.
    pub fn position(&self) -> u32 {
        self.pos.trunc::<u32>()
    }

    /// Bytes not read yet.
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// GetFieldVoid(dst, n): copies `dst.len()` bytes or fails untouched.
    pub fn get_void(&mut self, dst: &mut [u8]) -> bool {
        let n = dst.len();
        if self.pos + n > self.data.len() {
            return false;
        }
        dst.copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        true
    }

    /// GetFieldUint32(&v, 1).
    pub fn get_u32(&mut self) -> Option<u32> {
        let mut b = [0u8; 4];
        self.get_void(&mut b).then(|| u32::from_le_bytes(b))
    }
}
