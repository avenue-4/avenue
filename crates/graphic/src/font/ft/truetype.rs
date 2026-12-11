//! TrueType faces as `FreeType` 2.0.4 loads them (src/sfnt, src/truetype),
//! built without the bytecode interpreter, without the auto-hinter and
//! without embedded bitmaps in use (no font of the game has EBLC/bloc).
//!
//! "Hinting" therefore only means what `TT_Process_Simple_Glyph` does
//! without the interpreter: the glyph is moved so that its origin phantom
//! point lands on the pixel grid and the advance phantom point is rounded;
//! `compute_glyph_metrics` then takes the advance from `hdmx` when the font
//! has a record for the size. Values that later `FreeType` versions compute
//! differently (face height with no line gap, style flags, names,
//! character maps) follow the 2.0.4 code.

use std::cell::Cell;

use super::calc::mul_fix;
use super::outline::{Outline, Vector, err};
use crate::font::stream::FontStream;
use framework::cast::*;

/// `FT_FACE_FLAG`_* (freetype.h of 2.0.4).
pub mod face_flags {
    pub const SCALABLE: u32 = 1;
    pub const FIXED_SIZES: u32 = 2;
    pub const FIXED_WIDTH: u32 = 4;
    pub const SFNT: u32 = 8;
    pub const HORIZONTAL: u32 = 0x10;
    pub const VERTICAL: u32 = 0x20;
    pub const KERNING: u32 = 0x40;
    pub const FAST_GLYPHS: u32 = 0x80;
    pub const MULTIPLE_MASTERS: u32 = 0x100;
    pub const GLYPH_NAMES: u32 = 0x200;
}

/// `FT_STYLE_FLAG`_*.
pub mod style_flags {
    pub const ITALIC: u32 = 1;
    pub const BOLD: u32 = 2;
}

/// `FT_Encoding` tags (the four characters as a big-endian u32).
pub mod encoding {
    pub const NONE: u32 = 0;
    pub const SYMBOL: u32 = u32::from_be_bytes(*b"symb");
    pub const UNICODE: u32 = u32::from_be_bytes(*b"unic");
    pub const LATIN_2: u32 = u32::from_be_bytes(*b"lat2");
    pub const SJIS: u32 = u32::from_be_bytes(*b"sjis");
    pub const GB2312: u32 = u32::from_be_bytes(*b"gb  ");
    pub const BIG5: u32 = u32::from_be_bytes(*b"big5");
    pub const WANSUNG: u32 = u32::from_be_bytes(*b"wans");
    pub const JOHAB: u32 = u32::from_be_bytes(*b"joha");
    pub const ADOBE_STANDARD: u32 = u32::from_be_bytes(*b"ADOB");
    pub const ADOBE_EXPERT: u32 = u32::from_be_bytes(*b"ADBE");
    pub const ADOBE_CUSTOM: u32 = u32::from_be_bytes(*b"ADBC");
    pub const APPLE_ROMAN: u32 = u32::from_be_bytes(*b"armn");
}

const fn tag(t: [u8; 4]) -> u32 {
    u32::from_be_bytes(t)
}

fn be16(d: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([d[at], d[at + 1]])
}
fn bei16(d: &[u8], at: usize) -> i16 {
    be16(d, at).cast_signed()
}
fn be32(d: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

#[derive(Clone, Copy, Debug)]
struct TableEntry {
    tag: u32,
    offset: u32,
    length: u32,
}

/// `TT_Header` (head).
#[derive(Clone, Copy, Debug, Default)]
pub struct Header {
    pub flags: u16,
    pub units_per_em: u16,
    pub x_min: i16,
    pub y_min: i16,
    pub x_max: i16,
    pub y_max: i16,
    pub mac_style: u16,
    pub index_to_loc_format: i16,
}

/// `TT_HoriHeader` (hhea) with its hmtx arrays.
#[derive(Clone, Debug, Default)]
pub struct HoriHeader {
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub advance_width_max: u16,
    pub number_of_hmetrics: u16,
    /// (advance, bearing)
    pub long_metrics: Vec<(u16, i16)>,
    pub short_metrics: Vec<i16>,
}

#[derive(Clone, Debug)]
struct NameRec {
    platform_id: u16,
    encoding_id: u16,
    language_id: u16,
    name_id: u16,
    bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
struct HdmxRec {
    ppem: u8,
    widths: Vec<u8>,
}

/// The format-specific data of a loaded cmap subtable.
#[derive(Clone, Debug)]
enum CmapData {
    Format0 { glyph_ids: Vec<u8> },
    Format2 { sub_header_keys: Vec<u16>, sub_headers: Vec<(u16, u16, i16, u16)>, glyph_ids: Vec<u16> },
    Format4 { segments: Vec<(u16, u16, i16, u16)>, glyph_ids: Vec<u16>, last_segment: Cell<usize> },
    Format6 { first_code: u16, glyph_ids: Vec<u16> },
}

/// `TT_CharMapRec`: a cmap subtable, loaded on first use like 2.0.4 does.
#[derive(Clone, Debug)]
pub struct CharMap {
    pub platform_id: u16,
    pub encoding_id: u16,
    pub encoding: u32,
    format: u16,
    length: u16,
    offset: u64,
    // `Some(None)`: loaded, and the table was unusable.
    #[allow(clippy::option_option)]
    data: std::cell::RefCell<Option<Option<CmapData>>>,
}

/// `TT_Face`: everything `SFNT_Load_Face` and `TT_Init_Face` read.
pub struct TtFace {
    stream: FontStream,
    tables: Vec<TableEntry>,
    pub header: Header,
    pub num_glyphs: u16,
    max_size_of_instructions: u16,
    pub horizontal: HoriHeader,
    vertical_info: bool,
    pub os2_version: u16,
    os2_fs_selection: u16,
    pub is_fixed_pitch: u32,
    hdmx: Vec<HdmxRec>,
    has_kern_pairs: bool,
    names: Vec<NameRec>,
    pub charmaps: Vec<CharMap>,
    glyph_locations: Vec<u32>,
    num_locations: u16,
    glyf_offset: Option<u64>,
}

/// `TT_Size` metrics used by the glyph loader.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SizeMetrics {
    pub x_ppem: u16,
    pub y_ppem: u16,
    pub x_scale: i32,
    pub y_scale: i32,
}

/// What `TT_Load_Glyph` leaves in the glyph slot.
#[derive(Clone, Debug, Default)]
pub struct TtGlyph {
    pub outline: Outline,
    /// metrics.horiAdvance (26.6).
    pub hori_advance: i32,
    /// linearHoriAdvance in font units (scaled later by `FT_Load_Glyph`).
    pub linear_hori_advance: i32,
}

impl TtFace {
    /// `TT_Init_Face`: the sfnt header and table directory, then every
    /// table `SFNT_Load_Face` loads, then `loca`. Fails like 2.0.4 does
    /// when a required table is missing.
    pub fn load(stream: FontStream) -> Result<TtFace, i32> {
        let hdr = stream.frame(0, 12)?;
        let format_tag = be32(&hdr, 0);
        if format_tag != 0x0001_0000 && format_tag != tag(*b"true") {
            return Err(0x02); // Unknown_File_Format
        }
        let num_tables = be16(&hdr, 4) as usize;
        let dir = stream.frame(12, num_tables * 16)?;
        let tables = (0..num_tables)
            .map(|i| TableEntry {
                tag: be32(&dir, i * 16),
                offset: be32(&dir, i * 16 + 8),
                length: be32(&dir, i * 16 + 12),
            })
            .collect();
        let mut face = TtFace {
            stream,
            tables,
            header: Header::default(),
            num_glyphs: 0,
            max_size_of_instructions: 0,
            horizontal: HoriHeader::default(),
            vertical_info: false,
            os2_version: 0xFFFF,
            os2_fs_selection: 0,
            is_fixed_pitch: 0,
            hdmx: Vec::new(),
            has_kern_pairs: false,
            names: Vec::new(),
            charmaps: Vec::new(),
            glyph_locations: Vec::new(),
            num_locations: 0,
            glyf_offset: None,
        };
        face.load_header()?;
        face.load_max_profile()?;
        face.load_cmap()?;
        face.load_names()?;
        face.load_post()?;
        face.load_metrics()?;
        face.load_os2()?;
        face.load_hdmx()?;
        face.load_kern();
        face.load_locations()?;
        face.glyf_offset = face.table(tag(*b"glyf")).map(|t| u64::from(t.offset));
        Ok(face)
    }

    fn table(&self, t: u32) -> Option<TableEntry> {
        self.tables.iter().copied().find(|e| e.tag == t)
    }

    /// `goto_table` + `ACCESS_Frame(len)` over a whole table.
    fn table_frame(&self, t: u32, len: Option<usize>) -> Result<Option<(TableEntry, Vec<u8>)>, i32> {
        let Some(e) = self.table(t) else { return Ok(None) };
        let n = len.unwrap_or(e.length as usize);
        Ok(Some((e, self.stream.frame(u64::from(e.offset), n)?)))
    }

    fn load_header(&mut self) -> Result<(), i32> {
        let Some((_, d)) = self.table_frame(tag(*b"head"), Some(54))? else { return Err(err::TABLE_MISSING) };
        self.header = Header {
            flags: be16(&d, 16),
            units_per_em: be16(&d, 18),
            x_min: bei16(&d, 36),
            y_min: bei16(&d, 38),
            x_max: bei16(&d, 40),
            y_max: bei16(&d, 42),
            mac_style: be16(&d, 44),
            index_to_loc_format: bei16(&d, 50),
        };
        Ok(())
    }

    fn load_max_profile(&mut self) -> Result<(), i32> {
        let Some((_, d)) = self.table_frame(tag(*b"maxp"), Some(32))? else { return Err(err::TABLE_MISSING) };
        self.num_glyphs = be16(&d, 4);
        self.max_size_of_instructions = be16(&d, 26);
        Ok(())
    }

    /// `TT_Load_CMap` + `find_encoding`: the subtable directory only; each
    /// subtable is loaded the first time a character is looked up in it.
    fn load_cmap(&mut self) -> Result<(), i32> {
        let Some(e) = self.table(tag(*b"cmap")) else { return Err(0x92) };
        let start = u64::from(e.offset);
        let h = self.stream.frame(start, 4)?;
        let n = be16(&h, 2) as usize;
        let recs = self.stream.frame(start + 4, n * 8)?;
        for i in 0..n {
            let platform_id = be16(&recs, i * 8);
            let encoding_id = be16(&recs, i * 8 + 2);
            let off = u64::from(be32(&recs, i * 8 + 4));
            let sub = self.stream.frame(start.wrapping_add(off), 6)?;
            self.charmaps.push(CharMap {
                platform_id,
                encoding_id,
                encoding: find_encoding(platform_id, encoding_id),
                format: be16(&sub, 0),
                length: be16(&sub, 2),
                offset: start.wrapping_add(off) + 6,
                data: std::cell::RefCell::new(None),
            });
        }
        Ok(())
    }

    fn load_names(&mut self) -> Result<(), i32> {
        let Some(e) = self.table(tag(*b"name")) else { return Err(0x91) };
        let pos = u64::from(e.offset);
        let h = self.stream.frame(pos, 6)?;
        let count = be16(&h, 2) as usize;
        let storage_offset = u64::from(be16(&h, 4));
        let recs = self.stream.frame(pos + 6, count * 12)?;
        let mut storage_size = 0usize;
        let mut raw = Vec::with_capacity(count);
        for i in 0..count {
            let r = &recs[i * 12..i * 12 + 12];
            let len = be16(r, 8) as usize;
            let off = be16(r, 10) as usize;
            storage_size = storage_size.max(off + len);
            raw.push((be16(r, 0), be16(r, 2), be16(r, 4), be16(r, 6), len, off));
        }
        let storage =
            if storage_size > 0 { self.stream.frame(pos + storage_offset, storage_size)? } else { Vec::new() };
        self.names = raw
            .into_iter()
            .map(|(platform_id, encoding_id, language_id, name_id, len, off)| NameRec {
                platform_id,
                encoding_id,
                language_id,
                name_id,
                bytes: storage.get(off..off + len).map_or_default(<[u8]>::to_vec),
            })
            .collect();
        Ok(())
    }

    fn load_post(&mut self) -> Result<(), i32> {
        let Some((_, d)) = self.table_frame(tag(*b"post"), Some(32))? else { return Err(0x94) };
        self.is_fixed_pitch = be32(&d, 12);
        Ok(())
    }

    /// `TT_Load_Metrics_Header` + `TT_Load_Metrics` for hhea/hmtx, and the
    /// vertical header (only its presence matters here).
    fn load_metrics(&mut self) -> Result<(), i32> {
        let Some((_, d)) = self.table_frame(tag(*b"hhea"), Some(36))? else { return Err(0x8F) };
        let h = &mut self.horizontal;
        h.ascender = bei16(&d, 4);
        h.descender = bei16(&d, 6);
        h.line_gap = bei16(&d, 8);
        h.advance_width_max = be16(&d, 10);
        h.number_of_hmetrics = be16(&d, 34);
        let Some(e) = self.table(tag(*b"hmtx")) else { return Err(0x93) };
        let num_longs = i32::from(self.horizontal.number_of_hmetrics);
        let num_shorts = i32::from(self.num_glyphs) - num_longs;
        let checked = (e.length.cast_signed() - num_longs * 4) / 2;
        if num_shorts < 0 {
            return Err(0x96); // Invalid_Horiz_Metrics
        }
        let d = self.stream.frame(u64::from(e.offset), e.length as usize)?;
        let h = &mut self.horizontal;
        h.long_metrics = (0..num_longs.wrap::<usize>()).map(|i| (be16(&d, i * 4), bei16(&d, i * 4 + 2))).collect();
        let base = num_longs.wrap::<usize>() * 4;
        let n = num_shorts.min(checked).max(0).wrap::<usize>();
        h.short_metrics = (0..n).map(|i| bei16(&d, base + i * 2)).collect();
        if num_shorts > checked && checked > 0 {
            let val = h.short_metrics[checked.wrap::<usize>() - 1];
            h.short_metrics.resize(num_shorts.wrap::<usize>(), val);
        } else {
            h.short_metrics.resize(num_shorts.wrap::<usize>(), 0);
        }
        if let Some((_, _)) = self.table_frame(tag(*b"vhea"), Some(36))? {
            self.vertical_info = true;
        }
        Ok(())
    }

    fn load_os2(&mut self) -> Result<(), i32> {
        match self.table_frame(tag(*b"OS/2"), Some(78))? {
            Some((_, d)) => {
                self.os2_version = be16(&d, 0);
                self.os2_fs_selection = be16(&d, 62);
            }
            None => self.os2_version = 0xFFFF,
        }
        Ok(())
    }

    fn load_hdmx(&mut self) -> Result<(), i32> {
        let Some(e) = self.table(tag(*b"hdmx")) else { return Ok(()) };
        let d = self.stream.frame(u64::from(e.offset), 8)?;
        let version = be16(&d, 0);
        let num_records = bei16(&d, 2);
        let record_size = be32(&d, 4).cast_signed();
        if version != 0 {
            return Ok(());
        }
        let num_glyphs = i32::from(self.num_glyphs);
        let skip = record_size - (num_glyphs + 2);
        let mut pos = u64::from(e.offset) + 8;
        for _ in 0..num_records.max(0) {
            let head = self.stream.frame(pos, 2)?;
            let widths = self.stream.frame(pos + 2, num_glyphs.wrap::<usize>())?;
            pos += 2 + num_glyphs.wrap::<u64>();
            if skip > 0 {
                pos += skip.wrap::<u64>();
            }
            self.hdmx.push(HdmxRec { ppem: head[0], widths });
        }
        Ok(())
    }

    /// `TT_Load_Kern`: only whether a horizontal format-0 subtable with
    /// pairs exists (`FT_FACE_FLAG_KERNING`); the game never asks for
    /// kerning.
    fn load_kern(&mut self) {
        let Some(e) = self.table(tag(*b"kern")) else { return };
        let mut pos = u64::from(e.offset);
        // version, nTables
        let Ok(h) = self.stream.frame(pos, 4) else { return };
        pos += 4;
        for _ in 0..be16(&h, 2) {
            let Ok(s) = self.stream.frame(pos, 6) else { return };
            let length = u32::from(be16(&s, 2)).wrapping_sub(6);
            let coverage = be16(&s, 4);
            pos += 6;
            if coverage == 0x0001 {
                // ALLOC_ARRAY(kern_pairs, num_pairs): a NULL array (no flag)
                // when the subtable has no pairs.
                if let Ok(p) = self.stream.frame(pos, 8) {
                    self.has_kern_pairs = be16(&p, 0) != 0;
                }
                return;
            }
            pos = pos.wrapping_add(u64::from(length));
        }
    }

    fn load_locations(&mut self) -> Result<(), i32> {
        let Some(e) = self.table(tag(*b"loca")) else { return Err(0x90) };
        let long = self.header.index_to_loc_format != 0;
        if long {
            self.num_locations = (e.length >> 2).trunc::<u16>();
            let d = self.stream.frame(u64::from(e.offset), self.num_locations as usize * 4)?;
            self.glyph_locations = (0..self.num_locations as usize).map(|i| be32(&d, i * 4)).collect();
        } else {
            self.num_locations = (e.length >> 1).trunc::<u16>();
            let d = self.stream.frame(u64::from(e.offset), self.num_locations as usize * 2)?;
            self.glyph_locations = (0..self.num_locations as usize).map(|i| u32::from(be16(&d, i * 2)) * 2).collect();
        }
        Ok(())
    }

    /// root->face_flags as `SFNT_Load_Face` sets them.
    pub fn face_flags(&self) -> u32 {
        let mut f = 0;
        if self.table(tag(*b"glyf")).is_some() || self.table(tag(*b"CFF ")).is_some() {
            f |= face_flags::SCALABLE;
        }
        f |= face_flags::SFNT | face_flags::HORIZONTAL | face_flags::GLYPH_NAMES;
        if self.is_fixed_pitch != 0 {
            f |= face_flags::FIXED_WIDTH;
        }
        if self.vertical_info {
            f |= face_flags::VERTICAL;
        }
        if self.has_kern_pairs {
            f |= face_flags::KERNING;
        }
        f
    }

    /// root->style_flags: OS/2 fsSelection bits 0 and 5, else head's
    /// macStyle.
    pub fn style_flags(&self) -> u32 {
        let mut f = 0;
        if self.table(tag(*b"glyf")).is_some() && self.os2_version != 0xFFFF {
            if self.os2_fs_selection & 1 != 0 {
                f |= style_flags::ITALIC;
            }
            if self.os2_fs_selection & 32 != 0 {
                f |= style_flags::BOLD;
            }
        } else {
            if self.header.mac_style & 1 != 0 {
                f |= style_flags::BOLD;
            }
            if self.header.mac_style & 2 != 0 {
                f |= style_flags::ITALIC;
            }
        }
        f
    }

    /// root->height: ascender - descender + line gap, plus 15% when the
    /// font has no line gap.
    pub fn height(&self) -> i16 {
        let h = &self.horizontal;
        let mut height = (i32::from(h.ascender) - i32::from(h.descender) + i32::from(h.line_gap)).trunc::<i16>();
        if h.line_gap == 0 {
            height = ((i32::from(height) * 115 + 50) / 100).trunc::<i16>();
        }
        height
    }

    /// `Get_Name`: the first record with this ID that is Microsoft
    /// (encoding <= 1, English), Apple Unicode, or Macintosh with
    /// language 0. Two-byte strings keep only their low bytes.
    pub fn get_name(&self, name_id: u16) -> Option<String> {
        for r in &self.names {
            if r.name_id != name_id {
                continue;
            }
            let wide = if (r.platform_id == 3 && r.encoding_id <= 1 && (r.language_id & 0x3FF) == 0x009)
                || r.platform_id == 0
            {
                Some(true)
            } else if r.platform_id == 1 && r.language_id == 0 {
                Some(false)
            } else {
                None
            };
            if let Some(wide) = wide {
                let bytes: Vec<u8> =
                    if wide { (0..r.bytes.len() / 2).map(|m| r.bytes[2 * m + 1]).collect() } else { r.bytes.clone() };
                // The C string ends at the first NUL.
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                return Some(bytes[..end].iter().map(|&b| b as char).collect());
            }
        }
        None
    }

    /// `TT_CharMap_Load` for `map` (once), then the format's lookup.
    pub fn char_index(&self, map: usize, code: u32) -> u32 {
        let cm = &self.charmaps[map];
        if cm.data.borrow().is_none() {
            let loaded = self.load_charmap(cm).ok();
            *cm.data.borrow_mut() = Some(loaded);
        }
        let data = cm.data.borrow();
        let Some(Some(d)) = data.as_ref() else { return 0 };
        match d {
            CmapData::Format0 { glyph_ids } => {
                if code <= 0xFF {
                    u32::from(glyph_ids[code as usize])
                } else {
                    0
                }
            }
            CmapData::Format2 { sub_header_keys, sub_headers, glyph_ids } => {
                let mut char_lo = code & 0xFF;
                let char_hi = code >> 8;
                if char_hi == 0 {
                    if sub_header_keys[char_lo as usize] == 0 {
                        return u32::from(glyph_ids.get(char_lo as usize).copied().unwrap_or(0));
                    }
                    return 0;
                }
                let index1 = sub_header_keys[(char_hi & 0xFF) as usize] as usize;
                if index1 == 0 {
                    return 0;
                }
                let (first_code, entry_count, id_delta, id_range_offset) = sub_headers[index1];
                char_lo = char_lo.wrapping_sub(u32::from(first_code));
                if char_lo < u32::from(entry_count) {
                    let offset = u32::from(id_range_offset / 2) + char_lo;
                    if offset < glyph_ids.len().trunc::<u32>() {
                        let r = u32::from(glyph_ids[offset as usize]);
                        if r != 0 {
                            return r.wrapping_add(i32::from(id_delta).cast_unsigned()) & 0xFFFF;
                        }
                    }
                }
                0
            }
            CmapData::Format4 { segments, glyph_ids, last_segment } => {
                let seg_count = segments.len();
                let mut found = None;
                if let Some(&(end, start, _, _)) = segments.get(last_segment.get()) {
                    // The cache test uses `<`: a code equal to endCount
                    // falls through to the search.
                    if code.wrapping_sub(u32::from(start)) < u32::from(end).wrapping_sub(u32::from(start)) {
                        found = Some(last_segment.get());
                    }
                }
                if found.is_none() {
                    for (i, &(end, start, _, _)) in segments.iter().enumerate() {
                        if code > u32::from(end) {
                            continue;
                        }
                        if code >= u32::from(start) {
                            found = Some(i);
                            break;
                        }
                    }
                }
                let Some(i) = found else { return 0 };
                last_segment.set(i);
                let (_, start, delta, range) = segments[i];
                if range == 0 {
                    code.wrapping_add(i32::from(delta).cast_unsigned()) & 0xFFFF
                } else {
                    let index1 = u32::from(range / 2)
                        .wrapping_add(code.wrapping_sub(u32::from(start)))
                        .wrapping_add(i.trunc::<u32>())
                        .wrapping_sub(seg_count.trunc::<u32>());
                    if (index1 as usize) < glyph_ids.len() && glyph_ids[index1 as usize] != 0 {
                        u32::from(glyph_ids[index1 as usize]).wrapping_add(i32::from(delta).cast_unsigned()) & 0xFFFF
                    } else {
                        0
                    }
                }
            }
            CmapData::Format6 { first_code, glyph_ids } => {
                let c = code.wrapping_sub(u32::from(*first_code));
                u32::from(glyph_ids.get(c as usize).copied().unwrap_or(0))
            }
        }
    }

    fn load_charmap(&self, cm: &CharMap) -> Result<CmapData, i32> {
        let s = &self.stream;
        let pos = cm.offset;
        match cm.format {
            0 => Ok(CmapData::Format0 { glyph_ids: s.frame(pos, 256)? }),
            2 => {
                let keys = s.frame(pos, 512)?;
                let mut num_sh = 0u16;
                let sub_header_keys: Vec<u16> = (0..256)
                    .map(|i| {
                        let u = be16(&keys, i * 2) / 8;
                        num_sh = num_sh.max(u);
                        u
                    })
                    .collect();
                let l = (((i64::from(cm.length) - 2 * (256 + 3) - i64::from(num_sh) * 8) & 0xFFFF) / 2).wrap::<usize>();
                let sh = s.frame(pos + 512, (num_sh as usize + 1) * 8)?;
                let sub_headers = (0..=num_sh as usize)
                    .map(|i| {
                        let r = &sh[i * 8..];
                        let raw = be16(r, 6);
                        let range = raw.wrapping_sub(((num_sh as usize - i) * 8).trunc::<u16>()).wrapping_sub(2);
                        (be16(r, 0), be16(r, 2), bei16(r, 4), range)
                    })
                    .collect();
                let g = s.frame(pos + 512 + (u64::from(num_sh) + 1) * 8, l * 2)?;
                Ok(CmapData::Format2 {
                    sub_header_keys,
                    sub_headers,
                    glyph_ids: (0..l).map(|i| be16(&g, i * 2)).collect(),
                })
            }
            4 => {
                let h = s.frame(pos, 8)?;
                let num_seg = (be16(&h, 0) / 2) as usize;
                let d = s.frame(pos + 8, (num_seg * 4 + 1) * 2)?;
                let segments = (0..num_seg)
                    .map(|i| {
                        let end = be16(&d, i * 2);
                        let start = be16(&d, (num_seg + 1 + i) * 2);
                        let delta = bei16(&d, (2 * num_seg + 1 + i) * 2);
                        let range = be16(&d, (3 * num_seg + 1 + i) * 2);
                        (end, start, delta, range)
                    })
                    .collect();
                let l = (((i64::from(cm.length) - (16 + 8 * num_seg.wrap::<i64>())) & 0xFFFF) / 2).wrap::<usize>();
                let g = s.frame(pos + 8 + ((num_seg * 4 + 1) * 2) as u64, l * 2)?;
                Ok(CmapData::Format4 {
                    segments,
                    glyph_ids: (0..l).map(|i| be16(&g, i * 2)).collect(),
                    last_segment: Cell::new(0),
                })
            }
            6 => {
                let h = s.frame(pos, 4)?;
                let first_code = be16(&h, 0);
                let n = be16(&h, 2) as usize;
                let g = s.frame(pos + 4, n * 2)?;
                Ok(CmapData::Format6 { first_code, glyph_ids: (0..n).map(|i| be16(&g, i * 2)).collect() })
            }
            _ => Err(0x0F),
        }
    }

    /// `TT_Get_Metrics` + `Get_HMetrics(check` = true).
    fn hmetrics(&self, index: u32) -> (i16, u16) {
        let h = &self.horizontal;
        let k = u32::from(h.number_of_hmetrics);
        let (bearing, mut advance) = if index < k {
            let (a, b) = h.long_metrics[index as usize];
            (b, a)
        } else {
            let b = h.short_metrics.get((index - k) as usize).copied().unwrap_or(0);
            (b, h.long_metrics.get(k as usize - 1).map_or(0, |m| m.0))
        };
        if self.is_fixed_pitch != 0 {
            advance = h.advance_width_max;
        }
        (bearing, advance)
    }

    /// `TT_Load_Glyph` with `FT_LOAD_DEFAULT` (the only flags Font uses):
    /// scaled, "hinted" in the interpreter-less sense.
    pub fn load_glyph(&self, size: &SizeMetrics, glyph_index: u32) -> Result<TtGlyph, i32> {
        let Some(glyf_offset) = self.glyf_offset else { return Err(err::TABLE_MISSING) };
        let mut ld = Loader {
            face: self,
            size: *size,
            glyf_offset,
            points: Vec::new(),
            tags: Vec::new(),
            contours: Vec::new(),
            pp1: Vector::default(),
            pp2: Vector::default(),
            left_bearing: 0,
            advance: 0,
            linear: 0,
            linear_def: false,
            bbox: crate::font::ft::BBox::default(),
        };
        ld.load(glyph_index)?;
        // compute_glyph_metrics. TT_Load_Glyph sets ft_outline_high_precision
        // below 24 ppem, but compute_glyph_metrics then assigns the whole
        // FT_Outline of the slot's glyph loader (`glyph->outline =
        // loader->base.outline`), whose flags are never set: TrueType
        // outlines reach the renderers with flags 0 (checked against the
        // game: slot outline flags are 0 at every size).
        let mut outline = Outline { points: ld.points, tags: ld.tags, contours: ld.contours, flags: 0 };
        outline.translate(-ld.pp1.x, 0);
        let linear = if self.is_fixed_pitch != 0 { i32::from(self.horizontal.advance_width_max) } else { ld.linear };
        let mut hori_advance = ld.pp2.x.wrapping_sub(ld.pp1.x);
        if self.is_fixed_pitch == 0
            && let Some(r) = self.hdmx.iter().find(|r| u16::from(r.ppem) == size.x_ppem)
        {
            hori_advance = i32::from(r.widths[glyph_index as usize]) << 6;
        }
        Ok(TtGlyph { outline, hori_advance, linear_hori_advance: linear })
    }
}

/// `find_encoding` of sfobjs.c.
fn find_encoding(platform_id: u16, encoding_id: u16) -> u32 {
    match (platform_id, encoding_id) {
        (2 | 0, _) | (3, 1) => encoding::UNICODE,
        (1, 0) => encoding::APPLE_ROMAN,
        (3, 0) => encoding::SYMBOL,
        (3, 2) => encoding::SJIS,
        (3, 3) => encoding::GB2312,
        (3, 4) => encoding::BIG5,
        (3, 5) => encoding::WANSUNG,
        (3, 6) => encoding::JOHAB,
        _ => encoding::NONE,
    }
}

// Composite flags (ttgload.c).
const ARGS_ARE_WORDS: u16 = 0x0001;
const ARGS_ARE_XY_VALUES: u16 = 0x0002;
const ROUND_XY_TO_GRID: u16 = 0x0004;
const WE_HAVE_A_SCALE: u16 = 0x0008;
const MORE_COMPONENTS: u16 = 0x0020;
const WE_HAVE_AN_XY_SCALE: u16 = 0x0040;
const WE_HAVE_A_2X2: u16 = 0x0080;
const USE_MY_METRICS: u16 = 0x0200;

struct SubGlyph {
    index: u32,
    flags: u16,
    arg1: i32,
    arg2: i32,
    transform: super::outline::Matrix,
}

/// `TT_Loader`: the state `load_truetype_glyph` threads through the
/// recursion. `points/tags/contours` are the glyph loader's base outline
/// (phantom points are never added to it).
struct Loader<'f> {
    face: &'f TtFace,
    size: SizeMetrics,
    glyf_offset: u64,
    points: Vec<Vector>,
    tags: Vec<u8>,
    contours: Vec<i16>,
    pp1: Vector,
    pp2: Vector,
    left_bearing: i32,
    advance: i32,
    linear: i32,
    linear_def: bool,
    bbox: super::outline::BBox,
}

impl Loader<'_> {
    /// `load_truetype_glyph`.
    fn load(&mut self, glyph_index: u32) -> Result<(), i32> {
        let face = self.face;
        if glyph_index >= u32::from(face.num_glyphs) {
            return Err(err::INVALID_GLYPH_INDEX);
        }
        let x_scale = self.size.x_scale;
        let y_scale = self.size.y_scale;
        let (lsb, aw) = face.hmetrics(glyph_index);
        self.left_bearing = i32::from(lsb);
        self.advance = i32::from(aw);
        if !self.linear_def {
            self.linear_def = true;
            self.linear = i32::from(aw);
        }
        let offset = face.glyph_locations.get(glyph_index as usize).copied().unwrap_or(0);
        let mut count = 0u32;
        if glyph_index < u32::from(face.num_locations).wrapping_sub(1) {
            count = face.glyph_locations[glyph_index as usize + 1].wrapping_sub(offset);
        }
        if count == 0 {
            // An empty glyph (a space): no outline, unrounded advance.
            self.bbox = crate::font::ft::BBox::default();
            self.pp1.x = 0;
            self.pp2.x = mul_fix(self.advance, x_scale);
            return Ok(());
        }
        let frame = face.stream.frame(self.glyf_offset + u64::from(offset), count as usize)?;
        let mut cur = Cursor { d: &frame, at: 0 };
        let n_contours = i32::from(cur.short()?);
        self.bbox = super::outline::BBox {
            x_min: i32::from(cur.short()?),
            y_min: i32::from(cur.short()?),
            x_max: i32::from(cur.short()?),
            y_max: i32::from(cur.short()?),
        };
        self.pp1 = Vector::new(mul_fix(self.bbox.x_min - self.left_bearing, x_scale), 0);
        self.pp2 = Vector::new(mul_fix(self.bbox.x_min - self.left_bearing + self.advance, x_scale), 0);
        if n_contours >= 0 {
            return self.load_simple(&mut cur, n_contours);
        }
        // Composite glyph.
        let start_point = self.points.len();
        let subglyphs = Self::read_composite(&mut cur)?;
        for sg in &subglyphs {
            let pp1 = self.pp1;
            let pp2 = self.pp2;
            let num_base_points = self.points.len();
            self.load(sg.index)?;
            if sg.flags & USE_MY_METRICS == 0 {
                self.pp1 = pp1;
                self.pp2 = pp2;
            }
            let num_points = self.points.len();
            let num_new_points = num_points - num_base_points;
            if sg.flags & (WE_HAVE_A_SCALE | WE_HAVE_AN_XY_SCALE | WE_HAVE_A_2X2) != 0 {
                for p in &mut self.points[num_base_points..] {
                    *p = super::outline::vector_transform(*p, &sg.transform);
                }
            }
            let (x, y);
            if sg.flags & ARGS_ARE_XY_VALUES == 0 {
                // Point matching: arg1 is a point of the glyph built so far
                // (from start_point), arg2 a point of the new component.
                let k = sg.arg1.cast_unsigned() as usize;
                let l = sg.arg2.cast_unsigned() as usize;
                if start_point + k >= num_base_points || l >= num_new_points {
                    return Err(err::INVALID_COMPOSITE);
                }
                let p1 = self.points[start_point + k];
                let p2 = self.points[num_base_points + l];
                x = p1.x.wrapping_sub(p2.x);
                y = p1.y.wrapping_sub(p2.y);
            } else {
                let mut xx = mul_fix(sg.arg1, x_scale);
                let mut yy = mul_fix(sg.arg2, y_scale);
                if sg.flags & ROUND_XY_TO_GRID != 0 {
                    xx = (xx + 32) & -64;
                    yy = (yy + 32) & -64;
                }
                x = xx;
                y = yy;
            }
            if x | y != 0 {
                for p in &mut self.points[num_base_points..] {
                    p.x = p.x.wrapping_add(x);
                    p.y = p.y.wrapping_add(y);
                }
            }
        }
        Ok(())
    }

    /// `TT_Load_Composite_Glyph`.
    fn read_composite(cur: &mut Cursor<'_>) -> Result<Vec<SubGlyph>, i32> {
        let mut out = Vec::new();
        loop {
            let flags = cur.ushort()?;
            let index = u32::from(cur.ushort()?);
            let (arg1, arg2) = if flags & ARGS_ARE_WORDS != 0 {
                (i32::from(cur.short()?), i32::from(cur.short()?))
            } else {
                (i32::from(cur.char()?), i32::from(cur.char()?))
            };
            let (mut xx, mut xy, mut yx, mut yy) = (0x1_0000, 0, 0, 0x1_0000);
            if flags & WE_HAVE_A_SCALE != 0 {
                xx = i32::from(cur.short()?) << 2;
                yy = xx;
            } else if flags & WE_HAVE_AN_XY_SCALE != 0 {
                xx = i32::from(cur.short()?) << 2;
                yy = i32::from(cur.short()?) << 2;
            } else if flags & WE_HAVE_A_2X2 != 0 {
                xx = i32::from(cur.short()?) << 2;
                xy = i32::from(cur.short()?) << 2;
                yx = i32::from(cur.short()?) << 2;
                yy = i32::from(cur.short()?) << 2;
            }
            out.push(SubGlyph { index, flags, arg1, arg2, transform: super::outline::Matrix { xx, xy, yx, yy } });
            if flags & MORE_COMPONENTS == 0 {
                break;
            }
        }
        Ok(out)
    }

    /// `TT_Load_Simple_Glyph` + `TT_Process_Simple_Glyph`.
    fn load_simple(&mut self, cur: &mut Cursor<'_>, n_contours: i32) -> Result<(), i32> {
        let mut ends = Vec::with_capacity(n_contours.wrap::<usize>());
        for _ in 0..n_contours {
            ends.push(cur.ushort()?.cast_signed());
        }
        let n_points = if n_contours > 0 { i32::from(ends[n_contours.wrap::<usize>() - 1]) + 1 } else { 0 };
        let n_ins = cur.ushort()?;
        if n_ins > self.face.max_size_of_instructions {
            return Err(err::TOO_MANY_HINTS);
        }
        if cur.at + n_ins as usize > cur.d.len() {
            return Err(err::TOO_MANY_HINTS);
        }
        cur.at += n_ins as usize;
        let n = n_points.max(0).wrap::<usize>();
        let mut tags = vec![0u8; n];
        let mut i = 0;
        while i < n {
            let c = cur.byte()?;
            tags[i] = c;
            if c & 8 != 0 {
                let mut count = cur.byte()?;
                while count > 0 {
                    i += 1;
                    // The C loop writes through `*++flag` without a bound.
                    if i < n {
                        tags[i] = c;
                    }
                    count -= 1;
                }
            }
            i += 1;
        }
        let mut pts = vec![Vector::default(); n + 2];
        let mut x = 0i32;
        for k in 0..n {
            let f = tags[k];
            let mut d = 0i32;
            if f & 2 != 0 {
                d = i32::from(cur.byte()?);
                if f & 16 == 0 {
                    d = -d;
                }
            } else if f & 16 == 0 {
                d = i32::from(cur.short()?);
            }
            x = x.wrapping_add(d);
            pts[k].x = x;
        }
        let mut y = 0i32;
        for k in 0..n {
            let f = tags[k];
            let mut d = 0i32;
            if f & 4 != 0 {
                d = i32::from(cur.byte()?);
                if f & 32 == 0 {
                    d = -d;
                }
            } else if f & 32 == 0 {
                d = i32::from(cur.short()?);
            }
            y = y.wrapping_add(d);
            pts[k].y = y;
        }
        for t in &mut tags {
            *t &= super::outline::tag::ON;
        }
        // Phantom points from the unscaled lsb and advance.
        pts[n] = Vector::new(self.bbox.x_min - self.left_bearing, 0);
        pts[n + 1] = Vector::new(pts[n].x + self.advance, 0);
        for p in &mut pts {
            p.x = mul_fix(p.x, self.size.x_scale);
            p.y = mul_fix(p.y, self.size.y_scale);
        }
        // Hinting without the interpreter: move the origin onto the grid
        // and round the advance point.
        let px = pts[n].x;
        let dx = ((px + 32) & -64) - px;
        if dx != 0 {
            for p in &mut pts {
                p.x = p.x.wrapping_add(dx);
            }
        }
        pts[n + 1].x = (pts[n + 1].x + 32) & -64;
        self.pp1 = pts[n];
        self.pp2 = pts[n + 1];
        pts.truncate(n);
        let point_base = self.points.len().trunc::<i16>();
        self.points.extend_from_slice(&pts);
        self.tags.extend_from_slice(&tags);
        for e in ends {
            self.contours.push(e.wrapping_add(point_base));
        }
        Ok(())
    }
}

/// GET_* over a frame; reading past the end is an error (the frame was
/// sized by `loca`, the C macros would read beyond it).
struct Cursor<'a> {
    d: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn byte(&mut self) -> Result<u8, i32> {
        let v = *self.d.get(self.at).ok_or(err::INVALID_OUTLINE)?;
        self.at += 1;
        Ok(v)
    }
    fn char(&mut self) -> Result<i8, i32> {
        Ok(self.byte()?.cast_signed())
    }
    fn ushort(&mut self) -> Result<u16, i32> {
        let hi = self.byte()?;
        let lo = self.byte()?;
        Ok(u16::from_be_bytes([hi, lo]))
    }
    fn short(&mut self) -> Result<i16, i32> {
        Ok(self.ushort()?.cast_signed())
    }
}
