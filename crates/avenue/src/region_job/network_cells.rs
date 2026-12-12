//! The network cells of a city save, for a region job's snapshot ([`RegionSnapshot::cities`]).
//!
//! A city save is a DBPF file ([`persist::dbpf`]); the game keeps every object of one class in one class stream,
//! each object being `size u32, crc u32, id, body`, with a 32-bit id up to save version 65 and a 64-bit id after. The
//! surface network pieces live in three such streams: plain pieces ([`CLASS_PIECE`]), pieces with a model of their
//! own ([`CLASS_PREBUILT`]) and bridges ([`CLASS_BRIDGE`], written by the same writer as the prebuilt pieces). Each
//! body is read in the layout the engine's writers give it:
//!
//! - `NetworkOccupant::write` (av-networks): version, the base occupant, transform, four vertices, piece id,
//!   variation, under texture, rotation, the edge store, the add-on parts, the box, the network flags, then fields this
//!   reader does not need;
//! - `Occupant::write` and `ExemplarPropertyHolder::write` (av-lib) for the base occupant;
//! - `EdgeConnectionStore::write` (av-api) for the edge store: a primary (network type, edge config) and more pairs;
//! - `NetworkOccupantWithPreBuiltModel::write`: a version, then the network occupant.
//!
//! Each piece gives one cell per network type it carries with a non-zero edge config: the cell the engine says the
//! piece occupies (`NetworkOccupant::get_occupied_cell`, vertex 0 over 16, rounded), the type, and one bit per side
//! whose edge byte is set (bit 0 west, 1 north, 2 east, 3 south, the bytes' order in the config). A piece with no
//! edge config gives its first network type from its flags, with no edges. Tunnels and the underground networks
//! (pipes, subways) are not surface cells and are not read.
//!
//! A city is read whole or not at all: a file that is no game save (no class directory) or holds a network object
//! this reader cannot follow gives `None`, never part of a network.

use std::io::Cursor;

use av_mods::services::CITY_NETWORK_CELLS_MAX;
use av_networks::network_occupant::convert_network_flags_v5;
use avenue_mod_api::region_job::RegionNetworkCell;
use persist::dbpf::{DBPF, TGI};

#[cfg(doc)]
use avenue_mod_api::region_job::RegionSnapshot;

/// The group of the class streams and of the class directory.
pub(super) const CLASS_GROUP: u32 = 0x299b_2d1b;
/// The class directory: every class the save holds objects of. Only a save the game wrote has one.
pub(super) const CLASS_DIRECTORY: u32 = 0x499b_23fe;
/// The class of a plain network piece.
pub(super) const CLASS_PIECE: u32 = 0xc9c0_5c6e;
/// The class of a network piece with a model of its own.
pub(super) const CLASS_PREBUILT: u32 = 0x49c1_a034;
/// The class of a bridge piece.
pub(super) const CLASS_BRIDGE: u32 = 0x49cc_1bcd;
/// The key of the save's version record.
pub(super) const APP_LOAD_SAVE_VERSION_KEY: (u32, u32, u32) = (0xea3f_f4f5, 0xea3f_f506, 0xea3f_f4f5);
/// The version a save with no version record has.
const SAVE_VERSION_NO_RECORD: u32 = 66;
/// The last save version with 32-bit object ids.
const LAST_32_BIT_ID_VERSION: u32 = 65;
/// The network types a piece's flags may name: bits 0 to 12.
const NETWORK_TYPE_BITS: u32 = 0x1fff;
/// The flag bits a save keeps (`NetworkOccupant::read`).
const KEPT_FLAGS: u32 = 0xffff_1fff;
/// The most add-on parts a saved piece may have (`NetworkOccupant::read`).
const MAX_ADD_ON_PARTS: u32 = 1 << 16;
/// A property value holding an object: its length is not in the record, so the piece cannot be followed.
const VARIANT_OBJECT_TAG: u32 = 0xa9be_e9ac;
/// The bytes of one vertex: position and texture coordinates as five `f32`, then four colour bytes.
const VERTEX_BYTES: usize = 5 * 4 + 4;
/// The bytes of one add-on part: a texture id and three vertices.
const ADD_ON_BYTES: usize = 4 + 3 * VERTEX_BYTES;

/// A little-endian reader over one object body; every read is `None` past the end.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.bytes.split_at_checked(count)?;
        self.bytes = rest;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}

/// Bytes per element of a scalar property value type, `None` for an unknown type.
fn scalar_width(ty: u32) -> Option<usize> {
    Some(match ty {
        0 => 0,
        1 | 5 | 11 | 12 => 1,
        2 | 6 => 2,
        3 | 7 | 9 => 4,
        4 | 8 | 10 => 8,
        _ => return None,
    })
}

/// Bytes per element of an array property value type (bit 15 set), `None` for an unknown type.
fn array_width(ty: u32) -> Option<usize> {
    Some(match ty {
        0x8000 | 0x8001 | 0x8005 | 0x800b | 0x8011 => 1,
        0x8002 | 0x8006 | 0x8010 => 2,
        0x8003 | 0x8007 | 0x8009 => 4,
        0x8004 | 0x8008 | 0x800a => 8,
        _ => return None,
    })
}

/// Steps over one property value: its type, then its element or elements (a string is a length and its characters).
fn skip_value(r: &mut Reader) -> Option<()> {
    let ty = r.u32()?;
    if let Some(width) = scalar_width(ty) {
        return r.take(width).map(drop);
    }
    if ty == 0x800c {
        let len = r.u32()?;
        let count = (len & 0x00ff_ffff) as usize;
        return match len >> 24 {
            0 => r.take(count).map(drop),
            0x10 => r.take(count.checked_mul(2)?).map(drop),
            _ => None,
        };
    }
    let width = array_width(ty)?;
    let count = r.u32()? as usize;
    r.take(count.checked_mul(width)?).map(drop)
}

/// Steps over the base occupant (`Occupant::write`): version 4, counters, highlight, flags, type, box bytes, then the
/// exemplar property holder (version 2, the plain holder, the default exemplar's key).
fn skip_base(r: &mut Reader) -> Option<()> {
    if r.u16()? != 4 {
        return None;
    }
    r.take(2 + 1 + 1 + 4 + 4)?;
    if r.u16()? != 2 || r.u16()? != 2 {
        return None;
    }
    for _ in 0..r.u32()? {
        // The holder's id of the property, then the property's own id and its value.
        r.take(4 + 4)?;
        if r.u32()? == VARIANT_OBJECT_TAG {
            return None;
        }
        skip_value(r)?;
    }
    r.take(3 * 4).map(drop)
}

/// The occupied cell of a piece whose vertex 0 is at `x`, `z` (`NetworkOccupant::get_occupied_cell`, to the bit).
fn occupied_cell(x: f32, z: f32) -> (u32, u32) {
    let round = |v: f32| (v * 0.0625f32 + 12_582_912.0f32).to_bits().wrapping_sub(1_262_485_504);
    (round(x), round(z))
}

/// The sides an edge config connects: bit `n` when byte `n` is set.
fn edge_bits(config: u32) -> u8 {
    config.to_le_bytes().iter().enumerate().filter(|(_, byte)| **byte != 0).fold(0, |bits, (side, _)| bits | 1 << side)
}

/// The cells of one network occupant body (`NetworkOccupant::write`), appended to `cells`.
fn read_piece(r: &mut Reader, cells: &mut Vec<RegionNetworkCell>) -> Option<()> {
    let version = r.u16()?;
    // Version 4 and older keep their transform in another layout.
    if !(5..=8).contains(&version) {
        return None;
    }
    skip_base(r)?;
    let transform = r.u8()?;
    let rotation = if transform & 4 != 0 { 9 } else { 0 };
    let translation = if transform & 1 != 0 { 3 } else { 0 };
    let scale = usize::from(transform & 2 != 0);
    r.take(4 * (rotation + translation + scale))?;
    let (x, _, z) = (r.f32()?, r.f32()?, r.f32()?);
    r.take(2 * 4 + 4 + 3 * VERTEX_BYTES)?;
    // Piece id, variation, under texture, rotation and flip.
    r.take(4 + 1 + 4 + 1)?;
    if r.u16()? != 2 {
        return None;
    }
    let extra = r.u8()?;
    let mut pairs = vec![(r.u8()?, r.u32()?)];
    for _ in 0..extra {
        pairs.push((r.u8()?, r.u32()?));
    }
    let add_ons = r.u32()?;
    if add_ons > MAX_ADD_ON_PARTS {
        return None;
    }
    r.take(add_ons as usize * ADD_ON_BYTES)?;
    r.take(6 * 4)?;
    let mut flags = r.u32()?;
    if version <= 5 {
        flags = convert_network_flags_v5(flags);
    }
    let flags = flags & KEPT_FLAGS;
    let (x, z) = occupied_cell(x, z);
    let before = cells.len();
    for (network, config) in pairs {
        if config != 0 {
            cells.push(RegionNetworkCell { x, z, network, edges: edge_bits(config) });
        }
    }
    let types = flags & NETWORK_TYPE_BITS;
    if cells.len() == before && types != 0 {
        let network = u8::try_from(types.trailing_zeros()).ok()?;
        cells.push(RegionNetworkCell { x, z, network, edges: 0 });
    }
    Some(())
}

/// The cells of one prebuilt or bridge body: its own version (3 or 4), then a network occupant.
fn read_prebuilt(r: &mut Reader, cells: &mut Vec<RegionNetworkCell>) -> Option<()> {
    if !(3..=4).contains(&r.u16()?) {
        return None;
    }
    read_piece(r, cells)
}

/// The bodies of a class stream's objects, in stream order; `None` when an object's size is damaged.
fn bodies(stream: &[u8], header: usize) -> Option<Vec<&[u8]>> {
    let mut found = Vec::new();
    let mut rest = stream;
    while !rest.is_empty() {
        let size = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        if size < header || size > rest.len() {
            return None;
        }
        found.push(&rest[header..size]);
        rest = &rest[size..];
    }
    Some(found)
}

/// The surface network cells of the city save `bytes`, sorted by row, column, type and edges; `None` when it is no
/// game save, a network object cannot be followed, or it holds more than [`CITY_NETWORK_CELLS_MAX`] cells.
pub(super) fn city_network_cells(bytes: &[u8]) -> Option<Vec<RegionNetworkCell>> {
    let mut reader = Cursor::new(bytes);
    let dbpf = DBPF::read(&mut reader).ok()?;
    let mut record = |type_id: u32, group_id: u32, instance_id: u32| -> Option<Option<Vec<u8>>> {
        match dbpf.get_entry(&TGI { type_id, group_id, instance_id }) {
            None => Some(None),
            Some(entry) => dbpf.read_entry(&mut reader, entry).ok().map(Some),
        }
    };
    record(CLASS_DIRECTORY, CLASS_GROUP, 0)??;
    let (vt, vg, vi) = APP_LOAD_SAVE_VERSION_KEY;
    let version = match record(vt, vg, vi)? {
        None => SAVE_VERSION_NO_RECORD,
        // A version record too short to read counts as version 0, as the engine's loader takes it.
        Some(bytes) => bytes.first_chunk::<4>().map_or(0, |v| u32::from_le_bytes(*v)),
    };
    let header = if version <= LAST_32_BIT_ID_VERSION { 12 } else { 16 };
    let mut cells = Vec::new();
    for class in [CLASS_PIECE, CLASS_PREBUILT, CLASS_BRIDGE] {
        let Some(stream) = record(class, CLASS_GROUP, 0)? else { continue };
        for body in bodies(&stream, header)? {
            let mut r = Reader { bytes: body };
            if class == CLASS_PIECE { read_piece(&mut r, &mut cells) } else { read_prebuilt(&mut r, &mut cells) }?;
        }
        if cells.len() > CITY_NETWORK_CELLS_MAX {
            return None;
        }
    }
    cells.sort_by_key(|c| (c.z, c.x, c.network, c.edges));
    Some(cells)
}
