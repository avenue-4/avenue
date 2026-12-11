//! Opens a save and turns it into a [`NeighborSnapshot`].

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use persist::dbpf::{DBPF, TGI};

use super::bytes::Cursor;
use super::occupants as occ;
use super::snapshot::NeighborSnapshot;
use super::terrain;

const CLASS_GROUP: u32 = 0x299b_2d1b;
const CLASS_DIRECTORY: u32 = 0x499b_23fe;
const TERRAIN_GROUP: u32 = 0xe98f_9525;

/// Which optional layers to decode. Buildings, networks, lot textures and terrain are always read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ExtractOptions {
    pub props: bool,
    pub flora: bool,
}

#[derive(Debug)]
pub enum ExtractError {
    Io(std::io::Error),
    /// A record the snapshot cannot do without is missing or malformed.
    Record(&'static str),
}

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "cannot read save: {e}"),
            Self::Record(what) => write!(f, "save record unusable: {what}"),
        }
    }
}

impl std::error::Error for ExtractError {}

impl From<std::io::Error> for ExtractError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Key of the app load/save version record (a little-endian `u32`).
const APP_LOAD_SAVE_VERSION_KEY: (u32, u32, u32) = (0xea3f_f4f5, 0xea3f_f506, 0xea3f_f4f5);

/// Version assumed when a save has no version record.
pub(super) const APP_LOAD_SAVE_VERSION_NO_RECORD: u32 = 66;

/// Per-object header size of 32-bit saves (`size u32, crc u32, id u32`), versions up to 65.
const OBJECT_HEADER_32: usize = 12;

/// Per-object header size of 64-bit saves (`size u32, crc u32, id u64`), versions from 66.
const OBJECT_HEADER_64: usize = 16;

/// Per-object header size for a given app load/save version.
pub(crate) fn object_header_len(save_version: u32) -> usize {
    if save_version <= 65 { OBJECT_HEADER_32 } else { OBJECT_HEADER_64 }
}

/// Reads and decompresses one record; `Ok(None)` when the save has no such record.
fn record<R: Read + Seek>(
    dbpf: &DBPF,
    r: &mut R,
    type_id: u32,
    group_id: u32,
    instance_id: u32,
) -> Result<Option<Vec<u8>>, ExtractError> {
    let Some(entry) = dbpf.get_entry(&TGI { type_id, group_id, instance_id }) else {
        return Ok(None);
    };
    let raw = dbpf.read_entry_raw(r, entry)?;
    if !entry.compressed || raw.len() < 9 {
        return Ok(Some(raw));
    }
    match framework::refpack::decompress_like_game(&raw[4..]) {
        Some(bytes) => Ok(Some(bytes)),
        None => Err(ExtractError::Record("record does not decompress")),
    }
}

fn need<R: Read + Seek>(
    dbpf: &DBPF,
    r: &mut R,
    type_id: u32,
    group_id: u32,
    instance_id: u32,
    what: &'static str,
) -> Result<Vec<u8>, ExtractError> {
    record(dbpf, r, type_id, group_id, instance_id)?.ok_or(ExtractError::Record(what))
}

/// Extracts a neighbour from a seekable reader holding a `.sc4` save.
pub fn extract_from_reader<R: Read + Seek>(r: &mut R, opts: ExtractOptions) -> Result<NeighborSnapshot, ExtractError> {
    let dbpf = DBPF::read(r)?;
    let header = need(&dbpf, r, 0xca02_7edb, 0xca02_7ee1, 0, "regional header")?;
    let rect = terrain::parse_regional_header(&header).ok_or(ExtractError::Record("regional header"))?;

    let misc = need(&dbpf, r, 0x8a91_e7e3, TERRAIN_GROUP, 3, "terrain misc")?;
    let misc = terrain::parse_terrain_misc(&misc).ok_or(ExtractError::Record("terrain misc"))?;
    let alt = need(&dbpf, r, 0xa9dd_6ff4, TERRAIN_GROUP, 1, "terrain altitudes")?;
    let heights = terrain::parse_altitudes(&alt, misc.0, misc.1).ok_or(ExtractError::Record("terrain altitudes"))?;
    let mut edges: [Option<Vec<f32>>; 4] = Default::default();
    for (i, slot) in edges.iter_mut().enumerate() {
        if let Some(b) = record(&dbpf, r, 0xa9dd_6ff4, TERRAIN_GROUP, 100 + i as u32)? {
            *slot = terrain::parse_edge(&b);
        }
    }
    let water = match record(&dbpf, r, 0x8a91_e7ef, TERRAIN_GROUP, 4)? {
        Some(b) => terrain::parse_water(&b).unwrap_or_default(),
        None => Vec::new(),
    };

    let mut snap =
        NeighborSnapshot { rect, terrain: terrain::build_grid(misc, heights, edges, water), ..Default::default() };

    let (vt, vg, vi) = APP_LOAD_SAVE_VERSION_KEY;
    let save_version = record(&dbpf, r, vt, vg, vi)?
        .and_then(|b| b.get(..4).and_then(|s| s.try_into().ok()).map(u32::from_le_bytes))
        .unwrap_or(APP_LOAD_SAVE_VERSION_NO_RECORD);
    let header_len = object_header_len(save_version);

    let dir = need(&dbpf, r, CLASS_DIRECTORY, CLASS_GROUP, 0, "class directory")?;
    let mut c = Cursor::new(&dir);
    c.skip(4).ok_or(ExtractError::Record("class directory"))?;
    let classes = c.u32().ok_or(ExtractError::Record("class directory"))?;
    c.skip(4).ok_or(ExtractError::Record("class directory"))?;
    for _ in 0..classes {
        let (Some(clsid), Some(_count)) = (c.u32(), c.u32()) else {
            return Err(ExtractError::Record("class directory"));
        };
        let wanted = match clsid {
            occ::CLASS_BUILDING | occ::CLASS_NETWORK | occ::CLASS_NETWORK_PREBUILT | occ::CLASS_LOT_BASE_TEXTURE => {
                true
            }
            occ::CLASS_PROP => opts.props,
            occ::CLASS_FLORA => opts.flora,
            _ => false,
        };
        if !wanted {
            continue;
        }
        if let Some(stream) = record(&dbpf, r, clsid, CLASS_GROUP, 0)? {
            decode_stream(&mut snap, clsid, &stream, header_len);
        }
    }
    Ok(snap)
}

/// Splits a class stream into its objects (`size u32, crc u32, id, body`, where the id is 4 or 8 bytes so the header
/// is `header_len` bytes) and decodes each.
pub(super) fn decode_stream(snap: &mut NeighborSnapshot, clsid: u32, stream: &[u8], header_len: usize) {
    let mut c = Cursor::new(stream);
    while c.remaining() >= header_len {
        let start = c.pos();
        let Some(size) = c.u32().map(|s| s as usize) else { break };
        if size < header_len || start + size > stream.len() {
            snap.skipped_objects += 1;
            break;
        }
        let body = &stream[start + header_len..start + size];
        c.skip(size - 4).expect("size checked above");
        let ok = match clsid {
            occ::CLASS_BUILDING => occ::parse_building(body).map(|v| snap.buildings.push(v)),
            occ::CLASS_PROP => occ::parse_prop(body).map(|v| snap.props.push(v)),
            occ::CLASS_FLORA => occ::parse_flora(body).map(|v| snap.flora.push(v)),
            occ::CLASS_NETWORK => occ::parse_network(body).map(|v| snap.net_quads.push(v)),
            occ::CLASS_NETWORK_PREBUILT => occ::parse_network_prebuilt(body).map(|v| snap.net_prebuilt.push(v)),
            occ::CLASS_LOT_BASE_TEXTURE => occ::parse_lot_base_texture(body).map(|v| snap.lot_tex.push(v)),
            _ => Some(()),
        };
        if ok.is_none() {
            snap.skipped_objects += 1;
        }
    }
}

/// Extracts a neighbour from a save file with buffered reads (no memory map, so a save rewritten in place cannot
/// fault the reader).
pub fn extract_neighbor(path: &Path, opts: ExtractOptions) -> Result<NeighborSnapshot, ExtractError> {
    let mut r = BufReader::new(File::open(path)?);
    extract_from_reader(&mut r, opts)
}

type CacheKey = (PathBuf, ExtractOptions);
type CacheEntry = (u64, Option<SystemTime>, Arc<NeighborSnapshot>);

fn cache() -> &'static Mutex<HashMap<CacheKey, CacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<CacheKey, CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// Like [`extract_neighbor`], but reuses the last result while the file's length and modification time are
/// unchanged.
pub fn extract_neighbor_cached(path: &Path, opts: ExtractOptions) -> Result<Arc<NeighborSnapshot>, ExtractError> {
    let meta = std::fs::metadata(path)?;
    let stamp = (meta.len(), meta.modified().ok());
    let key = (path.to_path_buf(), opts);
    if let Some((len, mtime, snap)) = cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key)
        && (*len, *mtime) == stamp
    {
        return Ok(Arc::clone(snap));
    }
    let snap = Arc::new(extract_neighbor(path, opts)?);
    cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, (stamp.0, stamp.1, Arc::clone(&snap)));
    Ok(snap)
}
