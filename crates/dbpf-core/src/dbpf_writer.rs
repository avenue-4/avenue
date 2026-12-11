//! The DBPF writer. It reads no clock: the caller gives every time stamp, in seconds since the Unix epoch.

use crate::cast::*;
use crate::collections::{HashMap, HashSet};
use std::collections::BTreeMap;
use std::io::{self, Read, Seek, SeekFrom, Write};

use crate::dbpf::{DBPF, DBPF_MAGIC, TGI};
use crate::refpack;

const DIR_TYPE: u32 = 0xE86B1EEF;
const DIR_GROUP: u32 = 0xE86B1EEF;
const DIR_INSTANCE: u32 = 0x286B1F03;
const COMPRESSION_MIN_SIZE: u32 = 50;
const COMPRESSION_MAX_SIZE: u32 = 16_000_000;
const COMPRESSION_QUICK_MIN_SIZE: usize = 250_001;
const COMPRESSION_MAX_RATIO: f32 = 0.8;
const HEADER_SIZE: usize = 96;

const HOLE_USE_ALLOCATE: u32 = 2;

#[derive(Clone, Debug)]
struct RecordDataInfo {
    offset: u32,
    size: u32,
}

/// Writes records into a DBPF file, reusing the space of replaced and deleted ones.
pub struct DBPFWriter {
    index: HashMap<TGI, RecordDataInfo>,
    // Holes are keyed by size alone, as the game keeps them: a second hole with an
    // already-present size is dropped.
    holes: BTreeMap<u32, u32>,
    compressed_set: HashMap<TGI, u32>,
    compress_all: bool,
    compress_by_type: HashSet<u32>,
    compress_by_group: HashSet<u32>,
    hole_use_flags: u32,
    header: [u8; HEADER_SIZE],
    file_length: u32,
    // Set once a write or flush fails part way: the file and the in-memory index may disagree, so every later
    // write and flush is refused instead of publishing an index that points at the wrong bytes.
    failed: bool,
}

fn get_u32(h: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(h[off..off + 4].try_into().unwrap())
}

fn put_u32(h: &mut [u8], off: usize, v: u32) {
    h[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn too_large(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}

/// A byte length as the 32-bit size the format stores.
fn checked_len(len: usize) -> io::Result<u32> {
    u32::try_from(len).map_err(|_| too_large("DBPF record is larger than the format's 4 GiB limit"))
}

/// Whether `[start, end)` overlaps a range of `taken`, whose ranges (start -> end) never overlap each other.
fn overlaps(taken: &BTreeMap<u64, u64>, start: u64, end: u64) -> bool {
    // Only the last range starting before `end` can reach past `start`: the earlier ones end before it begins.
    taken.range(..end).next_back().is_some_and(|(_, &e)| e > start)
}

/// Marks the non-empty range `[offset, offset + size)` as in use. Returns false, marking nothing, when the range
/// runs past `file_length` or touches a range already marked.
fn claim(taken: &mut BTreeMap<u64, u64>, offset: u32, size: u32, file_length: u64) -> bool {
    let start = u64::from(offset);
    let end = start + u64::from(size);
    if end > file_length || overlaps(taken, start, end) {
        return false;
    }
    taken.insert(start, end);
    true
}

impl DBPFWriter {
    /// A writer for an empty file, with `timestamp` as its creation and modification time.
    pub fn new(timestamp: u32) -> Self {
        let mut header = [0u8; HEADER_SIZE];
        header[0..4].copy_from_slice(&DBPF_MAGIC);
        put_u32(&mut header, 4, 1);
        put_u32(&mut header, 24, timestamp);
        put_u32(&mut header, 28, timestamp);
        put_u32(&mut header, 32, 7);
        Self {
            index: HashMap::default(),
            holes: BTreeMap::new(),
            compressed_set: HashMap::default(),
            compress_all: false,
            compress_by_type: HashSet::default(),
            compress_by_group: HashSet::default(),
            hole_use_flags: 3,
            header,
            file_length: HEADER_SIZE.trunc::<u32>(),
            failed: false,
        }
    }

    /// A writer that continues the file `dbpf` was read from, keeping its header, index and holes.
    ///
    /// The writer later frees and reuses space on the strength of this file's metadata, so the file is checked
    /// in full before anything is built from it. It is refused (`InvalidData`) when:
    /// - it is larger than 4 GiB, or its header's index fields differ from the ones `dbpf` was read with;
    /// - the index size is not 20 bytes per entry, or the hole table size is neither 8 bytes per entry nor the
    ///   8 bytes more the writer leaves when placing the table consumes a whole hole;
    /// - the index table, the hole table or any non-empty record lies inside the header, past the end of the
    ///   file, or overlaps another of them.
    ///
    /// Hole table entries that are empty, lie inside the header, run past the end, or overlap the header, the
    /// index, the hole table, a record or an earlier hole are dropped: handing them out would overwrite live data.
    pub fn from_dbpf<R: Read + Seek>(dbpf: &DBPF, reader: &mut R) -> io::Result<Self> {
        let mut header = [0u8; HEADER_SIZE];
        reader.seek(SeekFrom::Start(0))?;
        reader.read_exact(&mut header)?;
        let file_length = reader.seek(SeekFrom::End(0))?;
        let file_length = u32::try_from(file_length).map_err(|_| invalid("DBPF file is larger than 4 GiB"))?;
        let len = u64::from(file_length);

        // Every byte range in use, start -> end; the header always is.
        let mut taken = BTreeMap::new();
        taken.insert(0u64, HEADER_SIZE.trunc::<u64>());

        let index_count = get_u32(&header, 36);
        let index_offset = get_u32(&header, 40);
        let index_size = get_u32(&header, 44);
        let read_with = (dbpf.header.index_entry_count, dbpf.header.index_offset, dbpf.header.index_size);
        if (index_count, index_offset, index_size) != read_with
            || dbpf.entries.len().trunc::<u64>() != u64::from(index_count)
        {
            return Err(invalid("DBPF header does not match the archive it was read with"));
        }
        if u64::from(index_size) != u64::from(index_count) * 20 {
            return Err(invalid("DBPF index size does not match its entry count"));
        }
        if index_size > 0 && !claim(&mut taken, index_offset, index_size, len) {
            return Err(invalid("DBPF index table overlaps other data or runs past the end of the file"));
        }

        let hole_count = get_u32(&header, 48);
        let hole_offset = get_u32(&header, 52);
        let hole_size = get_u32(&header, 56);
        // A corrupt header must not size the table beyond the file.
        if hole_count > 0 && u64::from(hole_offset) + u64::from(hole_count) * 8 > len {
            return Err(invalid("DBPF hole table does not fit the file"));
        }
        let table_bytes = u64::from(hole_count) * 8;
        if u64::from(hole_size) != table_bytes && u64::from(hole_size) != table_bytes + 8 {
            return Err(invalid("DBPF hole table size does not match its entry count"));
        }
        if hole_size > 0 && !claim(&mut taken, hole_offset, hole_size, len) {
            return Err(invalid("DBPF hole table overlaps other data or runs past the end of the file"));
        }

        // The whole index is checked before the writer is built: a record the writer later replaces has its
        // space freed, which must never free bytes another record, the header or a table still uses.
        for entry in &dbpf.entries {
            if entry.size > 0 && !claim(&mut taken, entry.offset, entry.size, len) {
                return Err(invalid("DBPF record overlaps other data or runs past the end of the file"));
            }
        }

        // The file's own header, times included, replaces the one of `new`.
        let mut w = Self::new(0);
        w.header = header;

        let dir_tgi = TGI { type_id: DIR_TYPE, group_id: DIR_GROUP, instance_id: DIR_INSTANCE };
        for entry in &dbpf.entries {
            if entry.tgi == dir_tgi {
                continue;
            }
            w.index.insert(entry.tgi, RecordDataInfo { offset: entry.offset, size: entry.size });
            if entry.compressed {
                w.compressed_set.insert(entry.tgi, entry.decompressed_size.unwrap_or(0));
            }
        }
        // The DIR record's own space is released when it is rewritten. A key listed twice answers its last
        // entry, as the reader's lookup does.
        if let Some(dir) = dbpf.get_entry(&dir_tgi) {
            w.index.insert(dir.tgi, RecordDataInfo { offset: dir.offset, size: dir.size });
        }

        if hole_count > 0 {
            let table_len = usize::try_from(table_bytes).map_err(|_| invalid("DBPF hole table does not fit memory"))?;
            reader.seek(SeekFrom::Start(u64::from(hole_offset)))?;
            let mut buf = vec![0u8; table_len];
            reader.read_exact(&mut buf)?;
            for rec in buf.as_chunks::<8>().0 {
                let offset = get_u32(rec, 0);
                let size = get_u32(rec, 4);
                // Holes are keyed by size: a later hole of an already-present size is dropped and so must not
                // block the space it names.
                if size == 0 || w.holes.contains_key(&size) {
                    continue;
                }
                if claim(&mut taken, offset, size, len) {
                    w.holes.insert(size, offset);
                }
            }
        }

        w.file_length = file_length;
        Ok(w)
    }

    pub fn enable_compression_all(&mut self, enable: bool) {
        self.compress_all = enable;
    }

    pub fn enable_compression_by_type(&mut self, type_id: u32, enable: bool) {
        if enable {
            self.compress_by_type.insert(type_id);
        } else {
            self.compress_by_type.remove(&type_id);
        }
    }

    pub fn enable_compression_by_group(&mut self, group_id: u32, enable: bool) {
        if enable {
            self.compress_by_group.insert(group_id);
        } else {
            self.compress_by_group.remove(&group_id);
        }
    }

    pub fn set_hole_use_flags(&mut self, flags: u32) {
        self.hole_use_flags = flags;
    }

    pub fn set_user_version(&mut self, major: u32, minor: u32) {
        put_u32(&mut self.header, 12, major);
        put_u32(&mut self.header, 16, minor);
    }

    /// Whether a record of this key and size is a candidate for compression.
    fn should_compress(&self, tgi: &TGI, size: u32) -> bool {
        if !(COMPRESSION_MIN_SIZE..=COMPRESSION_MAX_SIZE).contains(&size) || tgi.type_id == DIR_TYPE {
            return false;
        }
        self.compress_all
            || self.compress_by_type.contains(&tgi.type_id)
            || self.compress_by_group.contains(&tgi.group_id)
    }

    /// Returns the stored form of a record (4-byte total length prefix + `RefPack` stream) if
    /// compressing it is worth it.
    fn try_compress(record_data: &[u8]) -> Option<Vec<u8>> {
        let stream = refpack::compress(record_data, record_data.len() >= COMPRESSION_QUICK_MIN_SIZE);
        let total = u32::try_from(stream.len()).ok()?.checked_add(4)?;
        if !((total.to_f32_lossy()) / (record_data.len().to_f32_lossy()) < COMPRESSION_MAX_RATIO) {
            return None;
        }
        let mut rec = Vec::with_capacity(stream.len() + 4);
        rec.extend_from_slice(&total.to_le_bytes());
        rec.extend_from_slice(&stream);
        Some(rec)
    }

    /// Takes the smallest hole that fits, or else appends at the end of the file. Fails, changing nothing, when
    /// the space would end past the format's 32-bit offsets.
    fn allocate_space(&mut self, size: u32) -> io::Result<u32> {
        if self.hole_use_flags & HOLE_USE_ALLOCATE != 0
            && let Some((&hole_size, &offset)) = self.holes.range(size..).next()
        {
            let rest = offset.checked_add(size).ok_or_else(|| too_large("DBPF hole lies past the 4 GiB limit"))?;
            self.holes.remove(&hole_size);
            self.free_space(rest, hole_size - size);
            return Ok(offset);
        }
        let offset = self.file_length;
        let end = offset.checked_add(size);
        self.file_length = end.ok_or_else(|| too_large("DBPF file would grow past the 4 GiB limit"))?;
        Ok(offset)
    }

    /// Records a hole. Offset 0 and size 0 mean there is nothing to free.
    fn free_space(&mut self, offset: u32, size: u32) {
        if offset == 0 || size == 0 {
            return;
        }
        self.holes.entry(size).or_insert(offset);
    }

    /// Refuses to go on once a write or flush has failed part way.
    fn ensure_usable(&self) -> io::Result<()> {
        if self.failed {
            return Err(io::Error::other("DBPF writer refuses to continue after an earlier failed write"));
        }
        Ok(())
    }

    /// Latches the writer shut when `result` is an error.
    fn fail_closed<T>(&mut self, result: io::Result<T>) -> io::Result<T> {
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    /// Stores `record_data` under `tgi`, replacing any earlier record of that key. A record too large for the
    /// format is refused before anything changes; any later failure (I/O included) leaves the writer refusing
    /// every further write and flush, since the file no longer matches the index it holds.
    pub fn write_record<W: Write + Seek>(&mut self, writer: &mut W, tgi: TGI, record_data: &[u8]) -> io::Result<()> {
        self.ensure_usable()?;
        let len = checked_len(record_data.len())?;
        let result = self.store_record(writer, tgi, record_data, len);
        self.fail_closed(result)
    }

    /// `write_record` without the guards; `len` is `record_data.len()`.
    fn store_record<W: Write + Seek>(
        &mut self,
        writer: &mut W,
        tgi: TGI,
        record_data: &[u8],
        len: u32,
    ) -> io::Result<()> {
        if let Some(old) = self.index.remove(&tgi) {
            self.free_space(old.offset, old.size);
        }
        self.compressed_set.remove(&tgi);

        if len == 0 {
            self.index.insert(tgi, RecordDataInfo { offset: 0, size: 0 });
            return Ok(());
        }

        let compressed = if self.should_compress(&tgi, len) { Self::try_compress(record_data) } else { None };
        let stored: &[u8] = compressed.as_deref().unwrap_or(record_data);

        let size = checked_len(stored.len())?;
        let offset = self.allocate_space(size)?;
        writer.seek(SeekFrom::Start(u64::from(offset)))?;
        writer.write_all(stored)?;

        self.index.insert(tgi, RecordDataInfo { offset, size });
        if compressed.is_some() {
            self.compressed_set.insert(tgi, len);
        }
        Ok(())
    }

    pub fn delete_record(&mut self, tgi: &TGI) -> bool {
        if let Some(old) = self.index.remove(tgi) {
            self.free_space(old.offset, old.size);
            self.compressed_set.remove(tgi);
            true
        } else {
            false
        }
    }

    /// Writes the directory, index, holes and header, with `timestamp` as the modification time. A failure part
    /// way leaves the writer refusing every further write and flush.
    pub fn flush<W: Write + Seek>(&mut self, writer: &mut W, timestamp: u32) -> io::Result<()> {
        self.ensure_usable()?;
        let result = self.flush_all(writer, timestamp);
        self.fail_closed(result)
    }

    fn flush_all<W: Write + Seek>(&mut self, writer: &mut W, timestamp: u32) -> io::Result<()> {
        self.write_dir_record(writer)?;
        self.write_index_record(writer)?;
        self.write_hole_record(writer)?;
        self.write_header_record(writer, timestamp)?;
        writer.flush()
    }

    /// Writes the directory of compressed records and their decompressed sizes.
    fn write_dir_record<W: Write + Seek>(&mut self, writer: &mut W) -> io::Result<()> {
        let dir_tgi = TGI { type_id: DIR_TYPE, group_id: DIR_GROUP, instance_id: DIR_INSTANCE };
        self.delete_record(&dir_tgi);

        if self.compressed_set.is_empty() {
            return Ok(());
        }

        // order-free: sorted by the unique TGI right below
        let mut entries: Vec<_> = self.compressed_set.iter().map(|(t, s)| (*t, *s)).collect();
        entries.sort_by_key(|(t, _)| (t.type_id, t.group_id, t.instance_id));

        let mut dir_data = Vec::with_capacity(entries.len() * 16);
        for (tgi, decomp_size) in &entries {
            dir_data.extend_from_slice(&tgi.type_id.to_le_bytes());
            dir_data.extend_from_slice(&tgi.group_id.to_le_bytes());
            dir_data.extend_from_slice(&tgi.instance_id.to_le_bytes());
            dir_data.extend_from_slice(&decomp_size.to_le_bytes());
        }
        let len = checked_len(dir_data.len())?;
        self.store_record(writer, dir_tgi, &dir_data, len)
    }

    fn write_index_record<W: Write + Seek>(&mut self, writer: &mut W) -> io::Result<()> {
        let old_offset = get_u32(&self.header, 40);
        let old_size = get_u32(&self.header, 44);
        self.free_space(old_offset, old_size);

        let count = u32::try_from(self.index.len()).map_err(|_| too_large("DBPF index has too many entries"))?;
        let size = count.checked_mul(20).ok_or_else(|| too_large("DBPF index is larger than 4 GiB"))?;
        let offset = if count == 0 { 0 } else { self.allocate_space(size)? };

        // order-free: sorted by the unique TGI right below
        let mut entries: Vec<_> = self.index.iter().collect();
        entries.sort_by_key(|(t, _)| (t.type_id, t.group_id, t.instance_id));

        let mut index_data = Vec::with_capacity(entries.len() * 20);
        for (tgi, info) in &entries {
            index_data.extend_from_slice(&tgi.type_id.to_le_bytes());
            index_data.extend_from_slice(&tgi.group_id.to_le_bytes());
            index_data.extend_from_slice(&tgi.instance_id.to_le_bytes());
            index_data.extend_from_slice(&info.offset.to_le_bytes());
            index_data.extend_from_slice(&info.size.to_le_bytes());
        }
        if count > 0 {
            writer.seek(SeekFrom::Start(u64::from(offset)))?;
            writer.write_all(&index_data)?;
        }

        put_u32(&mut self.header, 36, count);
        put_u32(&mut self.header, 40, offset);
        put_u32(&mut self.header, 44, size);
        Ok(())
    }

    /// Writes the hole table.
    fn write_hole_record<W: Write + Seek>(&mut self, writer: &mut W) -> io::Result<()> {
        let old_offset = get_u32(&self.header, 52);
        let old_size = get_u32(&self.header, 56);
        self.free_space(old_offset, old_size);

        if self.holes.is_empty() {
            put_u32(&mut self.header, 48, 0);
            put_u32(&mut self.header, 52, 0);
            put_u32(&mut self.header, 56, 0);
            return Ok(());
        }

        // Allocating the record can itself split a hole, so size it first. When it consumes a whole hole the
        // table lists one entry fewer than it was sized for, and the header keeps the allocated size: that byte
        // layout is kept as is, and it is the size the next flush frees again.
        let size = u32::try_from(self.holes.len())
            .ok()
            .and_then(|n| n.checked_mul(8))
            .ok_or_else(|| too_large("DBPF hole table is larger than 4 GiB"))?;
        let offset = self.allocate_space(size)?;

        let mut hole_data = Vec::with_capacity(self.holes.len() * 8);
        for (&hole_size, &hole_offset) in &self.holes {
            hole_data.extend_from_slice(&hole_offset.to_le_bytes());
            hole_data.extend_from_slice(&hole_size.to_le_bytes());
        }
        writer.seek(SeekFrom::Start(u64::from(offset)))?;
        writer.write_all(&hole_data)?;

        // At most `size / 8`, so it fits.
        put_u32(&mut self.header, 48, self.holes.len().trunc::<u32>());
        put_u32(&mut self.header, 52, offset);
        put_u32(&mut self.header, 56, size);
        Ok(())
    }

    /// Rewrites the cached 96-byte header, refreshing only
    /// identifier, version and modification time.
    fn write_header_record<W: Write + Seek>(&mut self, writer: &mut W, timestamp: u32) -> io::Result<()> {
        self.header[0..4].copy_from_slice(&DBPF_MAGIC);
        put_u32(&mut self.header, 4, 1);
        put_u32(&mut self.header, 8, 0);
        put_u32(&mut self.header, 28, timestamp);
        writer.seek(SeekFrom::Start(0))?;
        writer.write_all(&self.header)
    }

    pub fn entry_count(&self) -> usize {
        self.index.len()
    }

    pub fn has_record(&self, tgi: &TGI) -> bool {
        self.index.contains_key(tgi)
    }

    /// Total bytes of the holes, saturating at `u32::MAX` (holes never overlap, so within a 4 GiB file the sum
    /// is exact).
    pub fn free_space_total(&self) -> u32 {
        self.holes.keys().fold(0u32, |total, &size| total.saturating_add(size))
    }

    pub fn hole_count(&self) -> usize {
        self.holes.len()
    }
}

#[cfg(test)]
mod tests;
