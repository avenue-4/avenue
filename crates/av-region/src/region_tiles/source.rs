//! Reads the raw records of one city save that a render-only region tile is built from.
//!
//! Everything here is plain `Send + Sync` data read with ordinary buffered file reads (never a memory map, and
//! never opened for writing, because the game rewrites saves in place), so it runs on any background thread. The
//! occupant class streams stay undecoded: the game thread decodes them with the real occupant readers, so no
//! field is skipped.

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use persist::dbpf::{DBPF, TGI};

use crate::backdrop::RegionRect;

const CLASS_GROUP: u32 = 0x299b_2d1b;
const CLASS_DIRECTORY: u32 = 0x499b_23fe;
const TERRAIN_GROUP: u32 = 0xe98f_9525;
const CLASS_WEATHER_SIMULATOR: u32 = 0x2990_c1bc;

/// Largest weather grid side accepted (cells), matching the simulator's own load bound.
const MAX_WEATHER_CELLS: u32 = 1024;

/// Class ids of the six visual occupant classes.
pub const CLASS_BUILDING: u32 = 0xa9bd_882d;
pub const CLASS_PROP: u32 = 0x2977_aa47;
pub const CLASS_FLORA: u32 = 0xa9c0_5c85;
pub const CLASS_NETWORK: u32 = 0xc9c0_5c6e;
pub const CLASS_NETWORK_PREBUILT: u32 = 0x49c1_a034;
pub const CLASS_LOT_BASE_TEXTURE: u32 = 0xc97f_987c;

/// The occupant classes whose streams are kept.
pub const VISUAL_CLASSES: [u32; 6] =
    [CLASS_BUILDING, CLASS_PROP, CLASS_FLORA, CLASS_NETWORK, CLASS_NETWORK_PREBUILT, CLASS_LOT_BASE_TEXTURE];

/// Most vertices per side accepted; far above a 512 cell city (513), so a corrupt count cannot drive a huge
/// allocation.
const MAX_VERTICES_PER_SIDE: u32 = 4097;

/// Version assumed when a save has no version record.
const SAVE_VERSION_NO_RECORD: u32 = 66;

/// Bytes per per-vertex water record: eight little-endian floats.
const WATER_RECORD_BYTES: usize = 32;

#[derive(Debug)]
pub enum TileSourceError {
    Io(std::io::Error),
    /// A record the tile cannot do without is missing or malformed.
    Record(&'static str),
}

impl fmt::Display for TileSourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "cannot read save: {e}"),
            Self::Record(what) => write!(f, "save record unusable: {what}"),
        }
    }
}

impl std::error::Error for TileSourceError {}

impl From<std::io::Error> for TileSourceError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// One undecoded occupant class stream: the stream of all objects of class `class_id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassStream {
    pub class_id: u32,
    pub bytes: Arc<[u8]>,
}

/// The weather simulator's saved moisture grid: one byte per weather cell, read exactly as the live simulator
/// answers a moisture query, so a render-only tile picks the same ground cover as the city does when it is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MoistureGrid {
    /// Weather cells along X and Z.
    pub cells_x: u32,
    pub cells_z: u32,
    /// One over the weather cell width along X and Z (metres).
    pub inv_cell_width_x: f32,
    pub inv_cell_width_z: f32,
    /// The city's extent along X and Z (metres).
    pub size_x: f32,
    pub size_z: f32,
    /// Moisture bytes, `cells_x * cells_z` entries, indexed `cells_z * cell_x + cell_z`.
    pub values: Vec<u8>,
}

impl MoistureGrid {
    /// The moisture type (0..=15) at city position `(x, z)`: the position is clamped into the city, scaled to a
    /// weather cell, and the cell's moisture byte is divided by 16, the same lookup the live simulator answers.
    pub fn moisture_type(&self, x: f32, z: f32) -> i32 {
        if self.cells_x == 0 || self.cells_z == 0 {
            return 0;
        }
        let clamp = |v: f32, size: f32| {
            if v < 0.0 {
                0.0
            } else if v >= size {
                size - 1.0
            } else {
                v
            }
        };
        let cell = |v: f32, inv: f32, n: u32| ((v * inv).floor().max(0.0) as u32).min(n - 1) as usize;
        let cx = cell(clamp(x, self.size_x), self.inv_cell_width_x, self.cells_x);
        let cz = cell(clamp(z, self.size_z), self.inv_cell_width_z, self.cells_z);
        self.values.get(cx * self.cells_z as usize + cz).map_or(0, |&v| i32::from(v >> 4))
    }
}

/// The raw records of one city save.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TileSourceData {
    pub rect: RegionRect,
    /// Vertex counts along X and Z.
    pub vx: u32,
    pub vz: u32,
    pub size_type: i32,
    pub min_height: f32,
    pub max_height: f32,
    /// The misc record's third float, the terrain's sea level value.
    pub sea_level: f32,
    /// Altitude per vertex, `vx * vz` entries, indexed `vx * z + x`.
    pub altitudes: Vec<f32>,
    /// The four stored border strips by edge id; `None` when the save has none.
    pub edges: [Option<Vec<f32>>; 4],
    /// Per-vertex flags, `vx * vz` entries; empty when the save has no such record.
    pub vertex_flags: Vec<u16>,
    /// Per-vertex water records, all eight floats each (depth, spring, two levels, velocity xyz, sediment); empty
    /// when the save has no water record.
    pub water: Vec<[f32; 8]>,
    /// The app load/save version: object ids are 32-bit up to 65 and 64-bit from 66.
    pub save_version: u32,
    /// The weather simulator's moisture grid; `None` when the save has no readable weather record.
    pub moisture: Option<MoistureGrid>,
    /// The undecoded streams of the visual occupant classes the save contains.
    pub class_streams: Vec<ClassStream>,
}

impl TileSourceData {
    /// The stream of class `class_id`, if the save has one.
    pub fn class_stream(&self, class_id: u32) -> Option<&Arc<[u8]>> {
        self.class_streams.iter().find(|s| s.class_id == class_id).map(|s| &s.bytes)
    }
}

/// Reads and decompresses one record; `Ok(None)` when the save has no such record.
fn record<R: Read + Seek>(
    dbpf: &DBPF,
    r: &mut R,
    type_id: u32,
    group_id: u32,
    instance_id: u32,
) -> Result<Option<Vec<u8>>, TileSourceError> {
    let Some(entry) = dbpf.get_entry(&TGI { type_id, group_id, instance_id }) else {
        return Ok(None);
    };
    let raw = dbpf.read_entry_raw(r, entry)?;
    if !entry.compressed || raw.len() < 9 {
        return Ok(Some(raw));
    }
    framework::refpack::decompress_like_game(&raw[4..])
        .map(Some)
        .ok_or(TileSourceError::Record("record does not decompress"))
}

fn need<R: Read + Seek>(
    dbpf: &DBPF,
    r: &mut R,
    key: (u32, u32, u32),
    what: &'static str,
) -> Result<Vec<u8>, TileSourceError> {
    record(dbpf, r, key.0, key.1, key.2)?.ok_or(TileSourceError::Record(what))
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(b: &[u8], at: usize) -> Option<f32> {
    u32_at(b, at).map(f32::from_bits)
}

/// `(rect)` from the regional header record.
fn parse_regional_header(b: &[u8]) -> Option<RegionRect> {
    if u16_at(b, 2)? > 13 {
        return None;
    }
    let i = |at| u32_at(b, at).map(u32::cast_signed);
    let rect = RegionRect { tile_x: i(4)?, tile_y: i(8)?, size_x: i(12)?, size_y: i(16)? };
    (rect.size_x > 0 && rect.size_y > 0).then_some(rect)
}

/// Floats starting at `at`, `n` of them; `None` when the slice is too short.
fn floats(b: &[u8], at: usize, n: usize) -> Option<Vec<f32>> {
    let raw = b.get(at..at.checked_add(n.checked_mul(4)?)?)?;
    Some(raw.chunks_exact(4).map(|c| f32::from_bits(u32::from_le_bytes([c[0], c[1], c[2], c[3]]))).collect())
}

fn parse_flags(b: &[u8], n: usize) -> Option<Vec<u16>> {
    if u16_at(b, 0)? != 1 {
        return None;
    }
    let raw = b.get(2..2usize.checked_add(n.checked_mul(2)?)?)?;
    Some(raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
}

fn parse_water(b: &[u8]) -> Option<Vec<[f32; 8]>> {
    if u16_at(b, 0)? > 1 {
        return None;
    }
    let n = u32_at(b, 2)? as usize;
    let raw = b.get(6..6usize.checked_add(n.checked_mul(WATER_RECORD_BYTES)?)?)?;
    Some(
        raw.chunks_exact(WATER_RECORD_BYTES)
            .map(|rec| {
                let mut e = [0f32; 8];
                for (slot, c) in e.iter_mut().zip(rec.chunks_exact(4)) {
                    *slot = f32::from_bits(u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
                }
                e
            })
            .collect(),
    )
}

/// Byte cursor over a decompressed object record.
struct Cursor<'a> {
    b: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn skip(&mut self, n: usize) -> Option<()> {
        self.at = self.at.checked_add(n)?;
        (self.at <= self.b.len()).then_some(())
    }

    fn u32(&mut self) -> Option<u32> {
        let v = u32_at(self.b, self.at)?;
        self.at += 4;
        Some(v)
    }

    fn f32(&mut self) -> Option<f32> {
        self.u32().map(f32::from_bits)
    }

    /// A saved grid of bytes: row count, column count, then the rows.
    fn byte_grid(&mut self) -> Option<(u32, u32, &[u8])> {
        let (rows, cols) = (self.u32()?, self.u32()?);
        if rows > MAX_WEATHER_CELLS || cols > MAX_WEATHER_CELLS {
            return None;
        }
        let n = (rows * cols) as usize;
        let start = self.at;
        self.skip(n)?;
        Some((rows, cols, &self.b[start..start + n]))
    }
}

/// The moisture grid from the weather simulator record. The record is the simulator's object header followed by
/// its saved state; the moisture grid follows the temperature grids, the water rectangles, the temperature
/// iterator and five tunables.
fn parse_moisture(b: &[u8], header_len: usize) -> Option<MoistureGrid> {
    let mut c = Cursor { b, at: header_len };
    if u16_at(b, c.at)? > 2 {
        return None;
    }
    c.skip(2)?;
    let (cells_x, cells_z) = (c.u32()?, c.u32()?);
    if cells_x > MAX_WEATHER_CELLS || cells_z > MAX_WEATHER_CELLS {
        return None;
    }
    c.skip(8)?; // cell widths
    let (inv_cell_width_x, inv_cell_width_z) = (c.f32()?, c.f32()?);
    let (size_x, size_z) = (c.f32()?, c.f32()?);
    c.skip(6 * 4 + 4 * 4)?; // six integers (cells per cell, cycle lengths, radius, season), four temperatures
    c.byte_grid()?; // temperature
    c.byte_grid()?; // sea moderation flags
    let rects = c.u32()? as usize;
    c.skip(rects.checked_mul(16)?)?;
    c.skip(3 + 5 * 4)?; // iterator flags and rectangle plus modulus
    let cells = c.u32()? as usize;
    c.skip(cells.checked_mul(2)?.checked_add(3 * 4)?)?;
    c.skip(5 * 4)?; // moderation and slope tunables
    let (rows, cols, values) = c.byte_grid()?;
    (rows == cells_x && cols == cells_z && inv_cell_width_x.is_finite() && inv_cell_width_z.is_finite()).then(|| {
        MoistureGrid { cells_x, cells_z, inv_cell_width_x, inv_cell_width_z, size_x, size_z, values: values.to_vec() }
    })
}

/// Reads one city from a seekable reader holding a `.sc4` save.
pub fn read_tile_source_from_reader<R: Read + Seek>(r: &mut R) -> Result<TileSourceData, TileSourceError> {
    let dbpf = DBPF::read(r)?;
    let header = need(&dbpf, r, (0xca02_7edb, 0xca02_7ee1, 0), "regional header")?;
    let rect = parse_regional_header(&header).ok_or(TileSourceError::Record("regional header"))?;

    let misc = need(&dbpf, r, (0x8a91_e7e3, TERRAIN_GROUP, 3), "terrain misc")?;
    let bad = TileSourceError::Record("terrain misc");
    if u16_at(&misc, 0) != Some(2) {
        return Err(bad);
    }
    let (Some(vx), Some(vz), Some(size_type)) = (u32_at(&misc, 2), u32_at(&misc, 6), u32_at(&misc, 10)) else {
        return Err(bad);
    };
    let (Some(min_height), Some(max_height), Some(sea_level)) =
        (f32_at(&misc, 14), f32_at(&misc, 18), f32_at(&misc, 22))
    else {
        return Err(bad);
    };
    if !(2..=MAX_VERTICES_PER_SIDE).contains(&vx) || !(2..=MAX_VERTICES_PER_SIDE).contains(&vz) {
        return Err(bad);
    }
    let count = (vx * vz) as usize;

    let alt = need(&dbpf, r, (0xa9dd_6ff4, TERRAIN_GROUP, 1), "terrain altitudes")?;
    if u16_at(&alt, 0) != Some(2) {
        return Err(TileSourceError::Record("terrain altitudes"));
    }
    let altitudes = floats(&alt, 2, count).ok_or(TileSourceError::Record("terrain altitudes"))?;

    let mut edges: [Option<Vec<f32>>; 4] = Default::default();
    for (i, slot) in edges.iter_mut().enumerate() {
        if let Some(b) = record(&dbpf, r, 0xa9dd_6ff4, TERRAIN_GROUP, 100 + i as u32)?
            && u16_at(&b, 0) == Some(1)
            && let Some(n) = u32_at(&b, 2)
        {
            *slot = floats(&b, 6, n as usize);
        }
    }

    let vertex_flags = match record(&dbpf, r, 0x8a91_e7e0, TERRAIN_GROUP, 2)? {
        Some(b) => parse_flags(&b, count).unwrap_or_default(),
        None => Vec::new(),
    };
    let water = match record(&dbpf, r, 0x8a91_e7ef, TERRAIN_GROUP, 4)? {
        Some(b) => parse_water(&b).unwrap_or_default(),
        None => Vec::new(),
    };

    // 32-bit saves store the version as a u32 and 64-bit ones as a u64; the low half is the version in both.
    let save_version = record(&dbpf, r, 0xea3f_f4f5, 0xea3f_f506, 0xea3f_f4f5)?
        .and_then(|b| u32_at(&b, 0))
        .unwrap_or(SAVE_VERSION_NO_RECORD);
    let header_len = crate::backdrop::object_header_len(save_version);
    let moisture =
        record(&dbpf, r, CLASS_WEATHER_SIMULATOR, CLASS_GROUP, 0)?.and_then(|b| parse_moisture(&b, header_len));

    let dir = need(&dbpf, r, (CLASS_DIRECTORY, CLASS_GROUP, 0), "class directory")?;
    let bad_dir = TileSourceError::Record("class directory");
    let classes = u32_at(&dir, 4).ok_or(bad_dir)?;
    let mut class_streams = Vec::new();
    for i in 0..classes as usize {
        let at = 12 + i * 8;
        let Some(class_id) = u32_at(&dir, at) else {
            return Err(TileSourceError::Record("class directory"));
        };
        if !VISUAL_CLASSES.contains(&class_id) {
            continue;
        }
        if let Some(bytes) = record(&dbpf, r, class_id, CLASS_GROUP, 0)? {
            class_streams.push(ClassStream { class_id, bytes: bytes.into() });
        }
    }

    Ok(TileSourceData {
        rect,
        vx,
        vz,
        size_type: size_type.cast_signed(),
        min_height,
        max_height,
        sea_level,
        altitudes,
        edges,
        vertex_flags,
        water,
        save_version,
        moisture,
        class_streams,
    })
}

/// Reads one city from a save file with buffered reads.
pub fn read_tile_source(path: &Path) -> Result<TileSourceData, TileSourceError> {
    let mut r = BufReader::new(File::open(path)?);
    read_tile_source_from_reader(&mut r)
}

type CacheEntry = (u64, Option<SystemTime>, Arc<TileSourceData>);

fn cache() -> &'static Mutex<HashMap<PathBuf, CacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// Like [`read_tile_source`], but reuses the last result while the file's length and modification time are
/// unchanged.
pub fn read_tile_source_cached(path: &Path) -> Result<Arc<TileSourceData>, TileSourceError> {
    let meta = std::fs::metadata(path)?;
    let stamp = (meta.len(), meta.modified().ok());
    let lock = || cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((len, mtime, data)) = lock().get(path)
        && (*len, *mtime) == stamp
    {
        return Ok(Arc::clone(data));
    }
    let data = Arc::new(read_tile_source(path)?);
    lock().insert(path.to_path_buf(), (stamp.0, stamp.1, Arc::clone(&data)));
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Option<PathBuf> {
        // cargo test runs from the package directory.
        let p = Path::new("../../scenarios/fixtures/E2E-Big-City-10y.sc4").to_path_buf();
        p.exists().then_some(p)
    }

    fn timbuktu() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        let p = Path::new(&home).join("Documents/SimCity 4/Regions/Timbuktu/City - Big City Tutorial.sc4");
        p.exists().then_some(p)
    }

    fn check_common(d: &TileSourceData) {
        let n = (d.vx * d.vz) as usize;
        assert_eq!(d.altitudes.len(), n);
        assert_eq!(d.vertex_flags.len(), n, "vertex flags: one per vertex");
        assert!(d.water.is_empty() || d.water.len() == n, "water: one record per vertex");
        for kind in [CLASS_BUILDING, CLASS_NETWORK] {
            assert!(d.class_stream(kind).is_some_and(|s| !s.is_empty()), "class {kind:#x} stream");
        }
    }

    /// Behaviour: the reader returns the vertex flags, the full 8-float water records, the save version and the
    /// raw class streams. Why: the render-only terrain and the real occupants are built from exactly these.
    #[test]
    fn source_reads_flags_and_full_water() {
        if let Some(path) = fixture() {
            let d = read_tile_source(&path).expect("fixture reads");
            check_common(&d);
            assert_eq!((d.vx, d.vz), (129, 129));
            assert!(d.save_version >= 66, "64-bit fixture, got {}", d.save_version);
            // Same data as the backdrop reader (depth is the first float). Water is optional in a save,
            // so a dry fixture must yield no records and a wet one a full 8-float record per vertex.
            let snap = crate::backdrop::extract_neighbor(&path, Default::default()).unwrap();
            if snap.terrain.water_depth.is_empty() {
                assert!(d.water.is_empty(), "a dry save has no water records");
            } else {
                assert_eq!(d.water.len(), (d.vx * d.vz) as usize, "one water record per vertex");
                assert!(d.water.iter().flatten().all(|v| v.is_finite()));
                assert_eq!(snap.terrain.water_depth, d.water.iter().map(|w| w[0]).collect::<Vec<_>>());
            }
            assert_eq!(snap.terrain.heights, d.altitudes);
            assert_eq!(snap.rect, d.rect);
        }
        if let Some(path) = timbuktu() {
            let d = read_tile_source(&path).expect("Timbuktu reads");
            check_common(&d);
            assert_eq!(d.save_version, 65, "32-bit save");
        }
    }

    /// Behaviour: the weather simulator's moisture grid is read from both 32-bit and 64-bit saves, with one byte per
    /// weather cell and real (non-zero) moisture. Why: a render-only tile picks its ground cover from this grid; a
    /// missing grid reads as moisture 0 everywhere, which paints every neighbour as dry desert.
    #[test]
    fn source_reads_weather_moisture_grid() {
        for path in [fixture(), timbuktu()].into_iter().flatten() {
            let d = read_tile_source(&path).expect("save reads");
            let m = d.moisture.as_ref().expect("weather moisture grid");
            assert_eq!((m.cells_x, m.cells_z), (128, 128), "{path:?}: 16 m weather cells over the city");
            assert_eq!(m.values.len(), 128 * 128);
            assert!((m.size_x - 2048.0).abs() < 1e-3 && (m.size_z - 2048.0).abs() < 1e-3, "{path:?}");
            let mean = m.values.iter().map(|&v| f64::from(v >> 4)).sum::<f64>() / m.values.len() as f64;
            assert!((3.0..=15.0).contains(&mean), "{path:?}: mean moisture type {mean}");
        }
    }

    /// Behaviour: the moisture lookup clamps the position into the city, picks the weather cell by the inverse
    /// cell width and returns the cell byte divided by 16. Why: it must answer exactly as the live simulator does,
    /// so the tile's ground cover equals the cover the open city shows.
    #[test]
    fn moisture_lookup_matches_simulator_rule() {
        let m = MoistureGrid {
            cells_x: 2,
            cells_z: 2,
            inv_cell_width_x: 1.0 / 16.0,
            inv_cell_width_z: 1.0 / 16.0,
            size_x: 32.0,
            size_z: 32.0,
            values: vec![0x10, 0x2f, 0x30, 0xf0],
        };
        assert_eq!(m.moisture_type(0.0, 0.0), 1);
        assert_eq!(m.moisture_type(0.0, 16.0), 2, "z selects the inner index");
        assert_eq!(m.moisture_type(16.0, 0.0), 3, "x selects the outer index");
        assert_eq!(m.moisture_type(-5.0, 100.0), 2, "clamped into the city");
        assert_eq!(m.moisture_type(31.99, 31.99), 15);
        assert_eq!(m.moisture_type(1e9, 1e9), 15);
        assert_eq!(MoistureGrid::default().moisture_type(1.0, 1.0), 0);
    }

    /// Behaviour: a second cached read of an unchanged file shares the first result.
    #[test]
    fn cached_read_reuses_unchanged_file() {
        let Some(path) = fixture() else { return };
        let a = read_tile_source_cached(&path).unwrap();
        let b = read_tile_source_cached(&path).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn missing_file_is_an_io_error() {
        assert!(matches!(read_tile_source(Path::new("/nonexistent/x.sc4")), Err(TileSourceError::Io(_))));
    }

    #[test]
    fn water_record_is_eight_floats_per_vertex() {
        let mut b = vec![1, 0];
        b.extend(2u32.to_le_bytes());
        for i in 0..16 {
            b.extend((i as f32).to_le_bytes());
        }
        let w = parse_water(&b).unwrap();
        assert_eq!(w, vec![[0., 1., 2., 3., 4., 5., 6., 7.], [8., 9., 10., 11., 12., 13., 14., 15.]]);
        assert!(parse_water(&b[..b.len() - 1]).is_none(), "truncated record");
    }
}
