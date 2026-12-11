//! Write side of the database segment: opening for writing, the index, hole, compressed-set and header records, space allocation and compression, and record writes and deletes.
//! [`crate::db_segment::DBSegmentPackedFile`] holds one of these while the segment is open with the write bit; the read-only open stays on `res::PackedFileSegment`.
//! Differences from the full segment:
//! - Embedded DBPFs (`FindHeaderRecord`, fileStartingOffset != 0) are not searched when a file is opened for writing: a bad header is rewritten empty.
//! - `CompactDatabase` copies the records into a fresh writer over the temp file. The writer is the segment's file part, and the segment has no open record at that point.
//! - No critical section is taken around WriteFileSpan/SetRecordCompressed: single thread.

use framework::collections::HashMap;
use std::collections::BTreeMap;

use framework::string::EngineString;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};

use av_iface::PersistResourceKey;
use framework::cast::*;

/// kPackedFileHeaderFileIdentifier.
const IDENTIFIER: [u8; 4] = *b"DBPF";
/// The compressed set record, stored under the fixed DIR key as 16-byte entries.
pub const DIR_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0xe86b_1eef, group_id: 0xe86b_1eef, instance_id: 0x286b_1f03 };
/// Sizes where `size - 50 > 15999950` (above 16,000,000 bytes) are never compressed.
const COMPRESS_MIN: u32 = 50;
const COMPRESS_SPAN: u32 = 15_999_950;
/// Compression is kept only when the compressed size over the original size is below 0.8.
const COMPRESS_MAX_RATIO: f32 = 0.8;
/// Above this size the data is copied, not compressed.
const COMPRESS_MAX_INPUT: u32 = 39_999_999;
/// `CompressData`: `EnableQuickCompression` from this size on.
const QUICK_COMPRESSION_MIN: u32 = 250_001;

/// Orders a key for the `index` map: instance, group, type.
fn tgi_order(k: &PersistResourceKey) -> (u32, u32, u32) {
    (k.instance_id, k.group_id, k.type_id)
}
/// Orders a key for the `compressed` set: type, group, instance.
fn key_order(k: &PersistResourceKey) -> (u32, u32, u32) {
    (k.type_id, k.group_id, k.instance_id)
}

fn u32_at(h: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(h[o..o + 4].try_into().unwrap())
}
fn put_u32(h: &mut [u8], o: usize, v: u32) {
    h[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
/// `time(0)` as the header stores it.
fn now() -> u32 {
    // Through the platform clock (framework::clock; fixed in deterministic mode).
    framework::clock::c_time().trunc::<u32>()
}

/// The members of DBSegmentPackedFile that the write mode uses.
pub struct PackedFileWriter {
    /// 2 for write, 3 for read and write.
    pub mode: u32,
    /// The open handle (`None` once Close ran: `CompactDatabase` closes and reopens the segment).
    file: Option<File>,
    /// The segment's location (Open, `CompactDatabase`'s renames).
    path: String,
    /// True while `CompactDatabase` is running.
    in_compaction: bool,
    /// The 96-byte header record (index count, offset and size, then hole count, offset and size).
    header: [u8; 96],
    /// Set to 0, 0 by the constructor; `WriteHeaderRecord` writes the second value into the header
    /// record.
    user_version: (u32, u32),
    /// Maps each key, ordered by instance, group, type, to its record's offset and size.
    index: BTreeMap<(u32, u32, u32), (PersistResourceKey, u32, u32)>,
    /// Set when the index changed.
    index_dirty: bool,
    /// Bit flags, set to 3 by the constructor: bit 0 enables compaction on Flush, bit 1 enables
    /// `AllocateSpace` from holes.
    hole_use_flags: u32,
    /// holeCompactionMinimumRatio (ctor 0x3e19999a = 0.15f).
    hole_compaction_ratio: f32,
    /// Free regions, ordered by size only (a region of a size already there is dropped by
    /// `free_space`): size -> offset.
    holes: BTreeMap<u32, u32>,
    /// Set when the free regions changed.
    holes_dirty: bool,
    /// Use counts per type, and per group in `group_use`, kept by `increment_type_and_group_use`.
    type_use: HashMap<u32, i32>,
    group_use: HashMap<u32, i32>,
    /// Set when the compressed set changed.
    compressed_dirty: bool,
    /// Compress every record (set to true by the constructor).
    compress_all: bool,
    /// Maps each key, ordered by type, group, instance, to its decompressed size.
    compressed: BTreeMap<(u32, u32, u32), (PersistResourceKey, u32)>,
}

impl PackedFileWriter {
    /// Opens with the write bit, creating the file if missing. An empty file gets an empty header record. Otherwise the header is read; if it is bad, it is rewritten empty with a fresh index map. A good header is followed by reading the index, hole and compressed-set records.
    pub fn open(path: &str, read: bool) -> Option<Self> {
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).ok()?;
        let mut w = PackedFileWriter {
            mode: if read { 3 } else { 2 },
            file: Some(file),
            path: path.to_string(),
            in_compaction: false,
            header: [0; 96],
            user_version: (0, 0),
            index: BTreeMap::new(),
            index_dirty: false,
            hole_use_flags: 3,
            hole_compaction_ratio: f32::from_bits(0x3e19_999a),
            holes: BTreeMap::new(),
            holes_dirty: false,
            type_use: HashMap::default(),
            group_use: HashMap::default(),
            compressed_dirty: false,
            compress_all: true,
            compressed: BTreeMap::new(),
        };
        if w.length() == 0 && !w.write_empty_header_record() {
            return None;
        }
        if !w.read_header_record() {
            return w.write_empty_header_record().then_some(w);
        }
        (w.read_index_record() && w.read_hole_record() && w.read_compressed_set_record()).then_some(w)
    }

    /// Length of the file; 0 when closed.
    fn length(&self) -> u32 {
        self.file.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len().trunc::<u32>())
    }

    /// Sets the file length; false when closed.
    fn set_length(&mut self, n: u64) -> bool {
        self.file.as_ref().is_some_and(|f| f.set_len(n).is_ok())
    }

    /// Writes an empty header: bytes from 24 on are zeroed, then 'DBPF', version 1, 0, the user version, created and modified times set to now, and index version 7. Writes it and sets the length to 96 bytes.
    fn write_empty_header_record(&mut self) -> bool {
        let mut h = [0u8; 96];
        h[0..4].copy_from_slice(&IDENTIFIER);
        put_u32(&mut h, 0x04, 1);
        put_u32(&mut h, 0x0c, self.user_version.0);
        put_u32(&mut h, 0x10, self.user_version.1);
        put_u32(&mut h, 0x18, now());
        put_u32(&mut h, 0x1c, now());
        put_u32(&mut h, 0x20, 7);
        self.header = h;
        self.write_header_record() && self.set_length(96)
    }

    /// Reads the header and verifies its integrity.
    fn read_header_record(&mut self) -> bool {
        let len = u64::from(self.length());
        let mut h = [0u8; 96];
        let Some(file) = self.file.as_mut() else { return false };
        if file.seek(SeekFrom::Start(0)).is_err() || file.read_exact(&mut h).is_err() {
            return false;
        }
        let u = |o: usize| u64::from(u32_at(&h, o));
        let ok = h[0..4] == IDENTIFIER
            && u(0x04) <= 1
            && u(0x24) <= 134_217_726
            && u(0x28) < len
            && u(0x28) + u(0x2c) <= len
            && u(0x30) <= 134_217_726
            && u(0x34) < len
            && u(0x34) + u(0x38) <= len;
        if ok {
            self.header = h;
        }
        ok
    }

    /// Reads the index: count times 20 bytes. When a key appears more than once, the first entry wins.
    fn read_index_record(&mut self) -> bool {
        let (count, offset) = (u32_at(&self.header, 0x24), u32_at(&self.header, 0x28));
        if count == 0 {
            return true;
        }
        let Some(buf) = self.read_file_span(offset, count * 20) else { return false };
        for e in buf.as_chunks::<20>().0 {
            let key = PersistResourceKey { type_id: u32_at(e, 0), group_id: u32_at(e, 4), instance_id: u32_at(e, 8) };
            if let std::collections::btree_map::Entry::Vacant(slot) = self.index.entry(tgi_order(&key)) {
                slot.insert((key, u32_at(e, 12), u32_at(e, 16)));
                self.increment_type_and_group_use(key.type_id, key.group_id, true);
            }
        }
        true
    }

    /// Reads the holes: count times 8 bytes (offset, size), added to the free-space set.
    fn read_hole_record(&mut self) -> bool {
        let (count, offset) = (u32_at(&self.header, 0x30), u32_at(&self.header, 0x34));
        if count == 0 {
            return true;
        }
        let Some(buf) = self.read_file_span(offset, count * 8) else { return false };
        for e in buf.as_chunks::<8>().0 {
            self.holes.entry(u32_at(e, 4)).or_insert(u32_at(e, 0));
        }
        true
    }

    /// Reads the compressed set from the DIR record's 16-byte entries.
    fn read_compressed_set_record(&mut self) -> bool {
        let Some(&(_, off, size)) = self.index.get(&tgi_order(&DIR_KEY)) else { return true };
        let Some(buf) = self.read_file_span(off, size) else { return false };
        for e in buf.as_chunks::<16>().0 {
            let key = PersistResourceKey { type_id: u32_at(e, 0), group_id: u32_at(e, 4), instance_id: u32_at(e, 8) };
            self.compressed.entry(key_order(&key)).or_insert((key, u32_at(e, 12)));
        }
        true
    }

    /// `ReadFileSpan` (:3788).
    pub fn read_file_span(&mut self, offset: u32, size: u32) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; size as usize];
        let file = self.file.as_mut()?;
        file.seek(SeekFrom::Start(u64::from(offset))).ok()?;
        file.read_exact(&mut buf).ok()?;
        Some(buf)
    }

    /// Seeks to the offset and writes the data.
    fn write_file_span(&mut self, bytes: &[u8], offset: u32) -> bool {
        let Some(file) = self.file.as_mut() else { return false };
        file.seek(SeekFrom::Start(u64::from(offset))).ok() == Some(u64::from(offset)) && file.write_all(bytes).is_ok()
    }

    /// The index entry of a key: (offset, size).
    pub fn index_entry(&self, key: &PersistResourceKey) -> Option<(u32, u32)> {
        self.index.get(&tgi_order(key)).map(|&(_, o, s)| (o, s))
    }
    /// The decompressed size of a compressed record.
    pub fn compressed_size(&self, key: &PersistResourceKey) -> Option<u32> {
        self.compressed.get(&key_order(key)).map(|&(_, s)| s)
    }
    /// The index keys in `KeyTGIOrder`.
    pub fn keys(&self) -> Vec<PersistResourceKey> {
        self.index.values().map(|&(k, _, _)| k).collect()
    }
    /// Returns the record's bytes, decompressed if it is in the compressed set.
    pub fn read_record(&mut self, key: &PersistResourceKey) -> Option<Vec<u8>> {
        let (off, size) = self.index_entry(key)?;
        let raw = self.read_file_span(off, size)?;
        if self.compressed_size(key).is_none() || raw.len() < 9 {
            return Some(raw);
        }
        framework::refpack::decompress_like_game(&raw[4..])
    }

    /// Closes any open records, flushes, then drops the maps and the file. Returns the flush result.
    pub fn close(mut self) -> bool {
        self.close_in_place()
    }

    /// Whether the file is open in read or write mode. `CompactDatabase` can leave it closed.
    pub fn is_open(&self) -> bool {
        self.mode & 3 != 0
    }

    /// Closes with no open record. When closed, returns true. With the write bit, flushes first (its result is returned); then empties the index, use counts, holes and compressed set (dirty flags kept), closes the file and sets the mode to 0.
    fn close_in_place(&mut self) -> bool {
        if self.mode.trailing_zeros() >= 2 {
            return true;
        }
        let ok = if self.mode & 2 != 0 { self.flush(0) } else { true };
        self.index.clear();
        self.type_use.clear();
        self.group_use.clear();
        self.holes.clear();
        self.compressed.clear();
        self.file = None;
        self.mode = 0;
        ok
    }

    /// Without the write bit, returns true. Otherwise writes the compressed set. If hole flag bit 0 is set and the database should be compacted, compacts it (the result is ignored). Then writes the index, holes and header, and flushes the file. `open_records` is the number of open records, which compaction checks.
    pub fn flush(&mut self, open_records: usize) -> bool {
        if self.mode & 2 == 0 {
            return true;
        }
        if !self.write_compressed_set_record() {
            return false;
        }
        if self.hole_use_flags & 1 != 0 && self.should_compact_database() {
            self.compact_database(open_records);
        }
        self.write_index_record()
            && self.write_hole_record()
            && self.write_header_record()
            && self.file.as_mut().is_some_and(|f| f.flush().is_ok())
    }

    /// The header's hole record span is freed (`free_space`) and its count, offset and size zeroed,
    /// and `holes_dirty` cleared (`CompactDatabase`, twice).
    fn drop_hole_record(&mut self) {
        self.free_space(u32_at(&self.header, 0x34), u32_at(&self.header, 0x38));
        for o in [0x30, 0x34, 0x38] {
            put_u32(&mut self.header, o, 0);
        }
        self.holes_dirty = false;
    }

    /// Compacts the database under the critical section. Returns false if a compaction is already running; otherwise marks one as running for this call. Returns false without a mode.
    /// If the free set is empty: no hole record in the header returns true. Otherwise that record's span is freed (added to the set) and the header hole fields are zeroed; if the set is still empty, returns false.
    /// Then, only with the write bit and no open records: drops the header's hole record if it has one. If the index is empty, clears the compressed set and index fields (hole set kept), truncates the file to the 96-byte header, and returns true.
    /// Otherwise, picks two temp names in the file's directory (`TempDBSegmentPackedFile_` prefix), removing the second if it exists. A new segment is created over the first name, opened read/write, and given every record, with its hole flags cleared; it is then closed. This segment's hole flag bit 0 is cleared permanently and it is closed. The file is renamed to the second name and the first name to the file (renaming back on failure), then the segment is reopened read/write, and that open is the result.
    /// Every failure returns false. The new segment is closed if still open, and both temp files are removed if they exist.
    fn compact_database(&mut self, open_records: usize) -> bool {
        if self.in_compaction {
            return false;
        }
        self.in_compaction = true;
        let r = self.compact_database_body(open_records);
        self.in_compaction = false;
        r
    }

    fn compact_database_body(&mut self, open_records: usize) -> bool {
        if self.mode.trailing_zeros() >= 2 {
            return false;
        }
        if self.holes.is_empty() {
            if u32_at(&self.header, 0x30) == 0 {
                return true;
            }
            self.drop_hole_record();
            if self.holes.is_empty() {
                return false;
            }
        }
        if self.mode & 2 == 0 || open_records != 0 {
            return false;
        }
        if u32_at(&self.header, 0x30) != 0 {
            self.drop_hole_record();
        }
        if self.index.is_empty() {
            self.compressed.clear();
            self.zero_index_fields();
            self.index_dirty = false;
            self.set_length(96);
            return true;
        }
        let path = EngineString::from_str(&self.path);
        let mut dir = EngineString::new();
        framework::file::get_path_directory(&path, &mut dir);
        let mut temp = EngineString::from_str("TempDBSegmentPackedFile_");
        let mut backup = EngineString::from_str("TempDBSegmentPackedFile_");
        if !framework::file::make_temp_file_name(&dir, &mut temp, None) {
            return false;
        }
        let mut ok = false;
        if framework::file::make_temp_file_name(&dir, &mut backup, None) {
            if framework::file::file_exists(&backup) {
                framework::file::remove(&backup);
            }
            if let Some(mut dst) = PackedFileWriter::open(temp.as_str(), true) {
                self.copy_database_records(&mut dst);
                dst.hole_use_flags = 0;
                if dst.close_in_place() {
                    self.hole_use_flags &= !1;
                    if self.close_in_place() && framework::file::rename(&path, &backup) {
                        if framework::file::rename(&temp, &path) {
                            ok = self.reopen();
                        } else {
                            framework::file::rename(&backup, &path);
                        }
                    }
                }
                if dst.is_open() {
                    dst.close_in_place();
                }
            }
            if framework::file::file_exists(&backup) {
                framework::file::remove(&backup);
            }
        }
        if framework::file::file_exists(&temp) {
            framework::file::remove(&temp);
        }
        ok
    }

    /// Reopens this closed segment over its path in read/write mode, reloading the file state. Hole flags, compaction ratio, compress-all, user version and path are kept.
    fn reopen(&mut self) -> bool {
        if self.mode & 3 != 0 || self.path.is_empty() {
            return false;
        }
        let Some(w) = PackedFileWriter::open(&self.path, true) else { return false };
        self.mode = w.mode;
        self.file = w.file;
        self.header = w.header;
        self.index = w.index;
        self.index_dirty = w.index_dirty;
        self.holes = w.holes;
        self.holes_dirty = w.holes_dirty;
        self.type_use = w.type_use;
        self.group_use = w.group_use;
        self.compressed_dirty = w.compressed_dirty;
        self.compressed = w.compressed;
        true
    }

    /// Copies every key of this open segment, in index order without the DIR type, into `dst`. Returns how many were copied.
    fn copy_database_records(&mut self, dst: &mut PackedFileWriter) -> u32 {
        if self.mode.trailing_zeros() >= 2 {
            return 0;
        }
        let keys: Vec<PersistResourceKey> = self.keys().into_iter().filter(|k| k.type_id != DIR_KEY.type_id).collect();
        keys.iter().map(|k| u32::from(self.copy_database_record(dst, k))).sum()
    }

    /// Copies one record to `dst` without testing for it. A compressed record is copied raw and marked compressed in the destination with its decompressed size; returns true. If that fails, or the record is plain, it is read decompressed into a buffer of its size and written. An empty record is not written.
    fn copy_database_record(&mut self, dst: &mut PackedFileWriter, key: &PersistResourceKey) -> bool {
        let Some((off, size)) = self.index_entry(key) else { return false };
        if let Some(decompressed) = self.compressed_size(key)
            && let Some(raw) = self.read_file_span(off, size)
            && dst.write_record_raw(key, &raw)
        {
            dst.set_record_compressed(key, true, decompressed);
            return true;
        }
        let Some(bytes) = self.read_record(key) else { return false };
        if bytes.is_empty() {
            return false;
        }
        dst.do_write_record(key, &bytes)
    }

    /// Writes already-compressed bytes for a key that is not open. Drops the old entry, allocates space and writes (on failure frees the space and returns false). Then inserts the entry, increments the use count and marks the index dirty.
    fn write_record_raw(&mut self, key: &PersistResourceKey, compressed_bytes: &[u8]) -> bool {
        if self.mode & 2 == 0 {
            return false;
        }
        self.drop_entry(key);
        let size = compressed_bytes.len().trunc::<u32>();
        let Some(off) = self.allocate_space(size) else { return false };
        if !self.write_file_span(compressed_bytes, off) {
            self.free_space(off, size);
            return false;
        }
        self.insert_entry(key, off, size);
        self.increment_type_and_group_use(key.type_id, key.group_id, true);
        self.index_dirty = true;
        true
    }

    /// Sums the hole sizes. Returns false when the file length is at or below that total. Otherwise compares holes to live data (length minus holes) as a float against the compaction ratio.
    fn should_compact_database(&self) -> bool {
        let len = self.length();
        let holes = self.holes.keys().fold(0u32, |a, &s| a.wrapping_add(s));
        if len <= holes {
            return false;
        }
        (holes.to_f32_lossy()) / ((len - holes).to_f32_lossy()) > self.hole_compaction_ratio
    }

    /// Writes the compressed set only when it is marked dirty. Deletes the DIR record, then writes the set as 16-byte entries (key, decompressed size) through the normal write path; the DIR type is never compressed. Clears the dirty flag on success.
    fn write_compressed_set_record(&mut self) -> bool {
        if !self.compressed_dirty {
            return true;
        }
        self.do_delete_record(&DIR_KEY);
        let mut buf = Vec::with_capacity(self.compressed.len() * 16);
        for &(k, s) in self.compressed.values() {
            for v in [k.type_id, k.group_id, k.instance_id, s] {
                buf.extend_from_slice(&v.to_le_bytes());
            }
        }
        if !self.do_write_record(&DIR_KEY, &buf) {
            return false;
        }
        self.compressed_dirty = false;
        true
    }

    /// Writes the index only when marked dirty. An empty index frees the old span and zeroes the header fields.
    /// Otherwise sets count and size (count times 20) in the header. If the size changed, frees the old span and allocates a new one; on failure the fields are zeroed and the write fails. Writes the entries in key order (type, group, instance, offset, size). A failed write frees the span and zeroes the fields. Clears the dirty flag in every case.
    fn write_index_record(&mut self) -> bool {
        if !self.index_dirty {
            return true;
        }
        let count = self.index.len().trunc::<u32>();
        let size = count.wrapping_mul(20);
        let old_size = u32_at(&self.header, 0x2c);
        let ok;
        if size == 0 {
            ok = self.free_space(u32_at(&self.header, 0x28), old_size);
            self.zero_index_fields();
        } else {
            put_u32(&mut self.header, 0x24, count);
            put_u32(&mut self.header, 0x2c, size);
            let mut placed = true;
            if old_size != size {
                placed = self.free_space(u32_at(&self.header, 0x28), old_size);
                if placed {
                    put_u32(&mut self.header, 0x28, 0);
                    if let Some(o) = self.allocate_space(size) {
                        put_u32(&mut self.header, 0x28, o);
                    } else {
                        placed = false;
                        self.zero_index_fields();
                    }
                }
            }
            if placed {
                let mut buf = Vec::with_capacity(size as usize);
                for &(k, o, s) in self.index.values() {
                    for v in [k.type_id, k.group_id, k.instance_id, o, s] {
                        buf.extend_from_slice(&v.to_le_bytes());
                    }
                }
                let off = u32_at(&self.header, 0x28);
                ok = self.write_file_span(&buf, off);
                if !ok && off != 0 {
                    self.free_space(off, u32_at(&self.header, 0x2c));
                    self.zero_index_fields();
                }
            } else {
                ok = false;
            }
        }
        self.index_dirty = false;
        ok
    }

    fn zero_index_fields(&mut self) {
        put_u32(&mut self.header, 0x24, 0);
        put_u32(&mut self.header, 0x28, 0);
        put_u32(&mut self.header, 0x2c, 0);
    }

    /// Writes the hole list only when marked dirty. If the hole count changed, frees the old span (which may add a hole) and, if holes remain, allocates count times 8 bytes using the count at that moment. Allocation may split a hole and change the count again. A failure zeroes the fields.
    /// With no holes, the fields are zeroed. Otherwise count and size are set in the header and the holes (offset, size) are written in size order at the hole offset, using the count at that moment, even if the allocated span was for a different count. Clears the dirty flag.
    fn write_hole_record(&mut self) -> bool {
        if !self.holes_dirty {
            return true;
        }
        let mut ok = true;
        let mut placed = true;
        if self.holes.len().trunc::<u32>() != u32_at(&self.header, 0x30) {
            placed = self.free_space(u32_at(&self.header, 0x34), u32_at(&self.header, 0x38));
            if placed && !self.holes.is_empty() {
                let size = (self.holes.len().trunc::<u32>()) << 3;
                put_u32(&mut self.header, 0x38, size);
                match self.allocate_space(size) {
                    Some(o) => put_u32(&mut self.header, 0x34, o),
                    None => placed = false,
                }
            }
            if !placed {
                for o in [0x30, 0x34, 0x38] {
                    put_u32(&mut self.header, o, 0);
                }
                ok = false;
            }
        }
        if placed {
            if self.holes.is_empty() {
                for o in [0x30, 0x34, 0x38] {
                    put_u32(&mut self.header, o, 0);
                }
            } else {
                let count = self.holes.len().trunc::<u32>();
                put_u32(&mut self.header, 0x30, count);
                put_u32(&mut self.header, 0x38, count * 8);
                let mut buf = Vec::with_capacity(count as usize * 8);
                for (&s, &o) in &self.holes {
                    buf.extend_from_slice(&o.to_le_bytes());
                    buf.extend_from_slice(&s.to_le_bytes());
                }
                let off = u32_at(&self.header, 0x34);
                ok = self.write_file_span(&buf, off);
            }
        }
        self.holes_dirty = false;
        ok
    }

    /// Writes the header at offset 0: 'DBPF', version 1, 0, the user version at byte 16, and the current time at byte 28.
    fn write_header_record(&mut self) -> bool {
        let mut h = self.header;
        h[0..4].copy_from_slice(&IDENTIFIER);
        put_u32(&mut h, 0x04, 1);
        put_u32(&mut h, 0x08, 0);
        put_u32(&mut h, 0x10, self.user_version.1);
        put_u32(&mut h, 0x1c, now());
        self.write_file_span(&h, 0)
    }

    /// With hole reuse enabled (bit 1), takes the first hole in size order that is at least `size` big and frees its remainder. Otherwise grows the file by `size` and returns the old length as the offset.
    fn allocate_space(&mut self, size: u32) -> Option<u32> {
        let len = self.length();
        if self.hole_use_flags & 2 != 0
            && let Some((&hs, &ho)) = self.holes.range(size..).next()
        {
            self.holes.remove(&hs);
            self.free_space(ho.wrapping_add(size), hs - size);
            return Some(ho);
        }
        if !self.set_length(u64::from(size.wrapping_add(len))) {
            return None;
        }
        Some(len)
    }

    /// A zero offset or size does nothing. Otherwise adds the hole to the set unless a hole of that size is already there. Marks holes dirty either way. Always returns true.
    fn free_space(&mut self, offset: u32, size: u32) -> bool {
        if offset == 0 || size == 0 {
            return true;
        }
        self.holes.entry(size).or_insert(offset);
        self.holes_dirty = true;
        true
    }

    /// When off, removes the key from the compressed set, marking it dirty if it was present. When on, updates the size if the key is present, or inserts the key and marks it dirty.
    fn set_record_compressed(&mut self, key: &PersistResourceKey, on: bool, size: u32) {
        if !on {
            if self.compressed.remove(&key_order(key)).is_some() {
                self.compressed_dirty = true;
            }
        } else if let Some(e) = self.compressed.get_mut(&key_order(key)) {
            e.1 = size;
        } else {
            self.compressed.insert(key_order(key), (*key, size));
            self.compressed_dirty = true;
        }
    }

    /// Increments or decrements the use counts for the type and the group. A count reaching zero is removed.
    fn increment_type_and_group_use(&mut self, type_id: u32, group_id: u32, up: bool) {
        for (map, k) in [(&mut self.type_use, type_id), (&mut self.group_use, group_id)] {
            if up {
                *map.entry(k).or_insert(0) += 1;
            } else if let Some(n) = map.get_mut(&k) {
                *n -= 1;
                if *n <= 0 {
                    map.remove(&k);
                }
            }
        }
    }

    /// Compressible when size is between 50 and 16,000,000 inclusive and the key is not the DIR type. Then the compress-all flag decides; otherwise the type and group sets are checked, which nothing currently populates.
    fn should_compress_key(&self, key: &PersistResourceKey, size: u32) -> bool {
        if size.wrapping_sub(COMPRESS_MIN) > COMPRESS_SPAN || key.type_id == DIR_KEY.type_id {
            return false;
        }
        self.compress_all
    }

    /// Compresses data as `[u32 length + 4][refpack]`, using the quick path for inputs over 250,000 bytes. The result is kept only when compressed size over size is below 0.8. Inputs above 39,999,999 bytes are copied rather than compressed, and the ratio check then rejects them.
    fn compress(input: &[u8]) -> Option<Vec<u8>> {
        let n = input.len().trunc::<u32>();
        if n.wrapping_sub(COMPRESS_MIN) > COMPRESS_SPAN || n > COMPRESS_MAX_INPUT {
            return None;
        }
        let stream = framework::refpack::compress(input, n >= QUICK_COMPRESSION_MIN);
        let total = stream.len().trunc::<u32>() + 4;
        if !((total.to_f32_lossy()) / (n.to_f32_lossy()) < COMPRESS_MAX_RATIO) {
            return None;
        }
        let mut out = Vec::with_capacity(total as usize);
        out.extend_from_slice(&total.to_le_bytes());
        out.extend_from_slice(&stream);
        Some(out)
    }

    /// The existing index entry of a key leaves: use count down, out of the compressed set,
    /// erased, its span freed, `index_dirty` set.
    fn drop_entry(&mut self, key: &PersistResourceKey) -> bool {
        let Some((_, off, size)) = self.index.remove(&tgi_order(key)) else { return false };
        self.increment_type_and_group_use(key.type_id, key.group_id, false);
        self.set_record_compressed(key, false, 0);
        self.free_space(off, size);
        self.index_dirty = true;
        true
    }

    /// Inserts the index entry (`std::map::insert`: an existing key keeps its entry).
    fn insert_entry(&mut self, key: &PersistResourceKey, off: u32, size: u32) {
        self.index.entry(tgi_order(key)).or_insert((*key, off, size));
    }

    /// Deletes a record that is not open. Returns false when it has no index entry.
    pub fn do_delete_record(&mut self, key: &PersistResourceKey) -> bool {
        self.drop_entry(key)
    }

    /// Writes a record that is not open. Drops the old entry. Compresses the data when the key and data allow it, recording the original size. Allocates space and writes; on failure frees the space and returns false. Inserts the entry, increments the use count and marks the index dirty.
    pub fn do_write_record(&mut self, key: &PersistResourceKey, bytes: &[u8]) -> bool {
        self.drop_entry(key);
        let mut stored: &[u8] = bytes;
        let packed;
        if self.should_compress_key(key, bytes.len().trunc::<u32>())
            && let Some(p) = Self::compress(bytes)
        {
            self.set_record_compressed(key, true, bytes.len().trunc::<u32>());
            packed = p;
            stored = &packed;
        }
        let size = stored.len().trunc::<u32>();
        let Some(off) = self.allocate_space(size) else { return false };
        if !self.write_file_span(stored, off) {
            self.free_space(off, size);
            return false;
        }
        self.insert_entry(key, off, size);
        self.increment_type_and_group_use(key.type_id, key.group_id, true);
        self.index_dirty = true;
        true
    }

    /// Writes a record's bytes, dropping any old entry first. An empty record is stored as an entry at offset 0 with size 0.
    /// If the key is compressible, the bytes are read back and compressed. When that succeeds, space is allocated and written (on failure the space is freed and it falls back to a plain write), the use count is incremented, and the record is marked compressed with its size.
    /// Otherwise (not compressible, or the data did not shrink), space is allocated for the full size and written with the buffer truncated to that size, copying min(buffer length, size) bytes. The entry is inserted, the use count incremented and the index marked dirty. A failed write frees the space.
    pub fn write_record_internal(&mut self, key: &PersistResourceKey, bytes: &[u8]) -> bool {
        self.drop_entry(key);
        let size = bytes.len().trunc::<u32>();
        if size == 0 {
            self.insert_entry(key, 0, 0);
            self.increment_type_and_group_use(key.type_id, key.group_id, true);
            self.index_dirty = true;
            return true;
        }
        if self.should_compress_key(key, size)
            && let Some(p) = Self::compress(bytes)
        {
            // A failed AllocateSpace/WriteFileSpan falls through to the plain write.
            if let Some(off) = self.allocate_space(p.len().trunc::<u32>()) {
                if self.write_file_span(&p, off) {
                    self.increment_type_and_group_use(key.type_id, key.group_id, true);
                    self.set_record_compressed(key, true, size);
                    self.insert_entry(key, off, p.len().trunc::<u32>());
                    self.index_dirty = true;
                    return true;
                }
                self.free_space(off, p.len().trunc::<u32>());
            }
        }
        let Some(off) = self.allocate_space(size) else { return false };
        if self.write_file_span(bytes, off) {
            self.insert_entry(key, off, size);
            self.increment_type_and_group_use(key.type_id, key.group_id, true);
            self.index_dirty = true;
            return true;
        }
        self.free_space(off, size);
        false
    }
}

#[cfg(test)]
mod large_record_tests {
    use super::*;

    /// A compressible buffer in which every 64-byte block carries its own index, so a shifted,
    /// truncated or repeated block cannot compare equal.
    fn patterned(len: usize, seed: u8) -> Vec<u8> {
        let mut v = vec![seed; len];
        for (i, block) in v.chunks_mut(64).enumerate() {
            let tag = i.trunc::<u32>().to_le_bytes();
            let n = tag.len().min(block.len());
            block[..n].copy_from_slice(&tag[..n]);
        }
        v
    }

    fn key(instance_id: u32) -> PersistResourceKey {
        PersistResourceKey { type_id: 0x1234_5678, group_id: 0x9abc_def0, instance_id }
    }

    /// Records of the sizes a city with very many props reaches: RefPack up to 16,000,000 bytes,
    /// stored as they are above that. All come back byte for byte after the file is reopened, and
    /// the index and the compressed-record directory describe exactly what is in the file.
    #[test]
    fn multi_megabyte_records_survive_a_save_and_reopen() {
        let path = std::env::temp_dir().join(format!("avenue-large-records-{}.sc4", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let path_str = path.to_str().unwrap();
        // (instance, length, stored compressed)
        let cases = [(1, 6_000_000, true), (2, 15_900_000, true), (3, 17_000_000, false), (4, 4096, true)];
        let records: Vec<Vec<u8>> = cases.iter().map(|&(i, len, _)| patterned(len, i.trunc::<u8>())).collect();

        let mut w = PackedFileWriter::open(path_str, true).unwrap();
        for (&(i, _, _), bytes) in cases.iter().zip(&records) {
            assert!(w.do_write_record(&key(i), bytes), "write {i}");
        }
        assert!(w.close());

        let mut r = PackedFileWriter::open(path_str, true).unwrap();
        let file_len = u64::from(r.length());
        let mut spans = Vec::new();
        for (&(i, len, compressed), bytes) in cases.iter().zip(&records) {
            let (off, stored) = r.index_entry(&key(i)).unwrap();
            assert!(off >= 96 && u64::from(off) + u64::from(stored) <= file_len, "span of {i}");
            spans.push((off, stored));
            assert_eq!(r.compressed_size(&key(i)), compressed.then(|| len.trunc::<u32>()), "directory of {i}");
            assert_eq!((stored as usize) < len, compressed, "stored size of {i}");
            assert!(r.read_record(&key(i)).as_ref() == Some(bytes), "bytes of {i}");
        }
        // One 16-byte directory entry per compressed record, itself stored uncompressed.
        let compressed_count = cases.iter().filter(|c| c.2).count();
        assert_eq!(r.read_record(&DIR_KEY).map(|d| d.len()), Some(compressed_count * 16));
        assert_eq!(r.compressed_size(&DIR_KEY), None);
        assert_eq!(r.keys().len(), cases.len() + 1);
        spans.push(r.index_entry(&DIR_KEY).unwrap());
        spans.sort_unstable();
        assert!(spans.windows(2).all(|s| s[0].0 + s[0].1 <= s[1].0), "records overlap: {spans:?}");
        assert!(r.close());
        let _ = std::fs::remove_file(&path);
    }
}
