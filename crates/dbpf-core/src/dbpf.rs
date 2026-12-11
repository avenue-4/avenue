//! The DBPF reader: the 1.x header, the 20-byte index and the directory of compressed records.

use crate::cast::*;
use crate::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};

use crate::refpack;

pub const DBPF_MAGIC: [u8; 4] = *b"DBPF";
pub const DBPF_VERSION_MAJOR: u32 = 1;
pub const DBPF_VERSION_MINOR: u32 = 0;

const DIR_TYPE: u32 = 0xE86B1EEF;
const DIR_GROUP: u32 = 0xE86B1EEF;
const DIR_INSTANCE: u32 = 0x286B1F03;

#[derive(Clone, Debug)]
pub struct DBPFHeader {
    pub major_version: u32,
    pub minor_version: u32,
    pub date_created: u32,
    pub date_modified: u32,
    pub index_major_version: u32,
    pub index_entry_count: u32,
    pub index_offset: u32,
    pub index_size: u32,
}

/// Total length of the stream, leaving the position where it was.
fn stream_len<R: Seek>(reader: &mut R) -> io::Result<u64> {
    let here = reader.stream_position()?;
    let len = reader.seek(SeekFrom::End(0))?;
    reader.seek(SeekFrom::Start(here))?;
    Ok(len)
}

/// Reads `size` bytes at `offset`, rejecting a range that runs past the end of the stream. The bytes are read
/// through a bounded `take`, so a corrupt size never allocates more than the stream holds.
fn read_range<R: Read + Seek>(reader: &mut R, offset: u32, size: u32) -> io::Result<Vec<u8>> {
    let len = stream_len(reader)?;
    if u64::from(offset) + u64::from(size) > len {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "DBPF entry runs past the end of the file"));
    }
    reader.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut buf = Vec::new();
    reader.take(u64::from(size)).read_to_end(&mut buf)?;
    if buf.len() != size as usize {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "short DBPF entry"));
    }
    Ok(buf)
}

/// The key of a record. Ord compares type, group, instance in that order (the derive's field order).
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct TGI {
    pub type_id: u32,
    pub group_id: u32,
    pub instance_id: u32,
}

#[derive(Clone, Debug)]
pub struct DBPFEntry {
    pub tgi: TGI,
    pub offset: u32,
    pub size: u32,
    pub compressed: bool,
    pub decompressed_size: Option<u32>,
}

pub struct DBPF {
    pub header: DBPFHeader,
    pub entries: Vec<DBPFEntry>,
    entry_map: HashMap<TGI, usize>,
}

impl DBPF {
    /// Reads a DBPF archive whose header must be at offset 0; the file is never scanned for an embedded header.
    pub fn read<R: Read + Seek>(reader: &mut R) -> io::Result<Self> {
        let mut magic = [0u8; 4];
        reader.read_exact(&mut magic)?;
        if magic != DBPF_MAGIC {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Not a DBPF file"));
        }

        let major = read_u32(reader)?;
        let minor = read_u32(reader)?;
        let _user_major = read_u32(reader)?;
        let _user_minor = read_u32(reader)?;
        let _flags = read_u32(reader)?;
        let date_created = read_u32(reader)?;
        let date_modified = read_u32(reader)?;
        let index_major = read_u32(reader)?;
        let index_count = read_u32(reader)?;
        let index_offset = read_u32(reader)?;
        let index_size = read_u32(reader)?;

        // A corrupt header must not drive allocation or reads past the real end of the file.
        let len = stream_len(reader)?;
        if u64::from(index_count) * 20 > len || u64::from(index_offset) > len {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "DBPF index does not fit the file"));
        }
        reader.seek(SeekFrom::Start(u64::from(index_offset)))?;

        // Room is reserved only for the entries that fit between the index offset and the end of the file. A count
        // past that still fails at the first missing entry, with the same error as before, but never sizes the
        // allocation.
        let fit = (len - u64::from(index_offset)) / 20;
        let capacity = u32::try_from(fit).map_or(index_count, |fit| index_count.min(fit));
        let mut entries = Vec::with_capacity(capacity.wrap::<usize>());
        let mut entry_map = HashMap::default();

        for i in 0..index_count {
            let type_id = read_u32(reader)?;
            let group_id = read_u32(reader)?;
            let instance_id = read_u32(reader)?;
            let offset = read_u32(reader)?;
            let size = read_u32(reader)?;

            let tgi = TGI { type_id, group_id, instance_id };
            entries.push(DBPFEntry { tgi, offset, size, compressed: false, decompressed_size: None });
            entry_map.insert(tgi, i as usize);
        }

        let mut dbpf = Self {
            header: DBPFHeader {
                major_version: major,
                minor_version: minor,
                date_created,
                date_modified,
                index_major_version: index_major,
                index_entry_count: index_count,
                index_offset,
                index_size,
            },
            entries,
            entry_map,
        };

        dbpf.read_dir_record(reader)?;

        Ok(dbpf)
    }

    fn read_dir_record<R: Read + Seek>(&mut self, reader: &mut R) -> io::Result<()> {
        let dir_tgi = TGI { type_id: DIR_TYPE, group_id: DIR_GROUP, instance_id: DIR_INSTANCE };

        let (offset, size) = match self.entry_map.get(&dir_tgi) {
            Some(&idx) => {
                let e = &self.entries[idx];
                (e.offset, e.size)
            }
            None => return Ok(()),
        };

        let buf = read_range(reader, offset, size)?;

        // Each DIR entry: type(4) + group(4) + instance(4) + decompressed_size(4) = 16 bytes
        let record_count = buf.len() / 16;
        for i in 0..record_count {
            let base = i * 16;
            let t = u32::from_le_bytes([buf[base], buf[base + 1], buf[base + 2], buf[base + 3]]);
            let g = u32::from_le_bytes([buf[base + 4], buf[base + 5], buf[base + 6], buf[base + 7]]);
            let inst = u32::from_le_bytes([buf[base + 8], buf[base + 9], buf[base + 10], buf[base + 11]]);
            let decomp_size = u32::from_le_bytes([buf[base + 12], buf[base + 13], buf[base + 14], buf[base + 15]]);

            let tgi = TGI { type_id: t, group_id: g, instance_id: inst };
            if let Some(&idx) = self.entry_map.get(&tgi) {
                self.entries[idx].compressed = true;
                self.entries[idx].decompressed_size = Some(decomp_size);
            }
        }

        Ok(())
    }

    pub fn get_entry(&self, tgi: &TGI) -> Option<&DBPFEntry> {
        self.entry_map.get(tgi).map(|&i| &self.entries[i])
    }

    pub fn read_entry_raw<R: Read + Seek>(&self, reader: &mut R, entry: &DBPFEntry) -> io::Result<Vec<u8>> {
        read_range(reader, entry.offset, entry.size)
    }

    pub fn read_entry<R: Read + Seek>(&self, reader: &mut R, entry: &DBPFEntry) -> io::Result<Vec<u8>> {
        let raw = self.read_entry_raw(reader, entry)?;

        if !entry.compressed {
            return Ok(raw);
        }

        // Compressed entries have a 4-byte LE size prefix before the RefPack data
        if raw.len() < 9 {
            return Ok(raw);
        }

        let payload = &raw[4..];
        if !refpack::is_compressed(payload) {
            return Ok(raw);
        }

        refpack::decompress(payload)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("RefPack decompression failed: {e}")))
    }

    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    pub fn compressed_entry_count(&self) -> usize {
        self.entries.iter().filter(|e| e.compressed).count()
    }
}

/// File extensions the plugin loader opens, compared case-insensitively. Loading is limited to `.dat`, `.sc4lot`, `.sc4desc` and `.sc4model`. `.sc4` (a saved city, also a DBPF) is accepted too so saves load through the same path. `.dll` is never a DBPF and is not listed.
/// Unlike a loader that opens any file it is given, this list restricts which files are loaded.
pub const PLUGIN_EXTENSIONS: [&str; 5] = ["dat", "sc4lot", "sc4desc", "sc4model", "sc4"];

/// True when `path` has one of [`PLUGIN_EXTENSIONS`] (any case). Names with no extension
/// (`.DS_Store`, `README`) are not plugins. Checks only the name; the file is not opened.
pub fn is_plugin_file_name(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| PLUGIN_EXTENSIONS.iter().any(|p| p.eq_ignore_ascii_case(e)))
}

/// True when the first 4 bytes of `reader` are [`DBPF_MAGIC`]. Reads at most 4 bytes from offset 0 and never scans further. The scanning fallback used elsewhere reads the whole file in 512-byte chunks looking for an embedded header. A file shorter than 4 bytes is not a DBPF.
pub fn has_dbpf_magic_at_start<R: Read + Seek>(reader: &mut R) -> io::Result<bool> {
    reader.seek(SeekFrom::Start(0))?;
    let mut magic = [0u8; 4];
    match reader.read_exact(&mut magic) {
        Ok(()) => Ok(magic == DBPF_MAGIC),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

fn read_u32<R: Read>(reader: &mut R) -> io::Result<u32> {
    let mut buf = [0u8; 4];
    reader.read_exact(&mut buf)?;
    Ok(u32::from_le_bytes(buf))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_corrupt_files {
    use super::*;
    use std::io::Cursor;

    fn header(count: u32, offset: u32) -> Vec<u8> {
        let mut b = DBPF_MAGIC.to_vec();
        // major, minor, user major/minor, flags, created, modified, index major
        b.extend([1u32, 0, 0, 0, 0, 0, 0, 7].iter().flat_map(|v| v.to_le_bytes()));
        b.extend(count.to_le_bytes());
        b.extend(offset.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b
    }

    /// An index count that cannot fit the file is rejected before the entry table is allocated.
    #[test]
    fn index_count_larger_than_file_is_rejected() {
        let mut c = Cursor::new(header(u32::MAX, 36));
        assert!(DBPF::read(&mut c).is_err());
    }

    /// An index offset past the end of the file is rejected.
    #[test]
    fn index_offset_past_end_is_rejected() {
        let mut c = Cursor::new(header(0, 9999));
        assert!(DBPF::read(&mut c).is_err());
    }

    /// Behaviour: an index that holds fewer entries than its count still fails with the end-of-stream error.
    #[test]
    fn index_shorter_than_its_count_fails_at_the_missing_entry() {
        // 48-byte header, then one 20-byte entry of a declared two.
        let mut b = header(2, 48);
        for v in [1u32, 2, 3, 0, 0] {
            b.extend(v.to_le_bytes());
        }
        let err = DBPF::read(&mut Cursor::new(b)).err().expect("the second entry is missing");
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }

    /// An entry whose range runs past the end of the file fails cleanly and allocates nothing for the lie.
    #[test]
    fn entry_past_end_is_rejected() {
        let mut c = Cursor::new(vec![0u8; 16]);
        assert!(read_range(&mut c, 8, u32::MAX).is_err());
        assert_eq!(read_range(&mut c, 4, 8).unwrap().len(), 8);
    }

    /// A well-formed file with one entry still reads.
    #[test]
    fn valid_file_reads() {
        // 48-byte header, a 4-byte payload at 48, then the one-entry index at 52.
        let mut b = header(1, 52);
        b.extend([0xaa, 0xbb, 0xcc, 0xdd]);
        for v in [1u32, 2, 3, 48, 4] {
            b.extend(v.to_le_bytes());
        }
        let mut c = Cursor::new(b);
        let d = DBPF::read(&mut c).unwrap();
        let e = d.get_entry(&TGI { type_id: 1, group_id: 2, instance_id: 3 }).unwrap().clone();
        assert_eq!(d.read_entry_raw(&mut c, &e).unwrap(), [0xaa, 0xbb, 0xcc, 0xdd]);
    }
}
