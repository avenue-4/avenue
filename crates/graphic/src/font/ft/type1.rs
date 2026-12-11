//! Type 1 faces (Arta, Arta Italic and Stoclet are PFB fonts inside .mxf files).
//! `FreeType` 2.13 (freetype-rs, bundled) parses the font program and decodes the charstrings into unscaled outlines (`FT_LOAD_NO_SCALE`), giving integer font units as the earlier integer decoder did. The behaviour that differs from that earlier version is reimplemented here:
//! - Face init: `height = (ascender - descender) * 12 / 10`; the bounding box is kept in 16.16 fixed point (callers divide it back); the style name is what follows the family name in the full name; `max_advance_width` is the advance of the last glyph parsed when computing the maximum advance.
//! - Glyph load: points and advance are scaled with `FT_MulFix` and never rounded; outline flags are `ft_outline_reverse_fill`, plus `ft_outline_high_precision` below 24 ppem.
//!   The unscaled outlines, advances and Unicode charmap of the three fonts are covered by tests that compare against reference data.

use std::ffi::CStr;
use std::os::raw::c_char;

use freetype::ffi as sys;

use super::calc::mul_fix;
use super::outline::{BBox, Outline, Vector, flags};
use super::truetype::{SizeMetrics, encoding, face_flags, style_flags};
use crate::font::stream::{FontStream, ft213};
use framework::cast::*;

thread_local! {
    /// The FT_Library of FreeType 2.13 (one per thread, like the game's
    /// static FontSysLibraryInitializer objects).
    static LIBRARY: sys::FT_Library = {
        let mut lib: sys::FT_Library = std::ptr::null_mut();
        // SAFETY: plain FFI initialisation; the library lives for the thread.
        unsafe { sys::FT_Init_FreeType(&raw mut lib) };
        lib
    };
}

fn library() -> sys::FT_Library {
    LIBRARY.with(|l| *l)
}

// FT_Get_PS_Font_Info / FT_Get_PS_Font_Value are not declared by
// freetype-sys 0.23.
#[repr(C)]
struct PsFontInfoRec {
    version: *mut c_char,
    notice: *mut c_char,
    full_name: *mut c_char,
    family_name: *mut c_char,
    weight: *mut c_char,
    italic_angle: std::os::raw::c_long,
    is_fixed_pitch: u8,
    underline_position: i16,
    underline_thickness: u16,
}

unsafe extern "C" {
    fn FT_Get_PS_Font_Info(face: sys::FT_Face, afont_info: *mut PsFontInfoRec) -> sys::FT_Error;
}

/// `PS_Unicode_Value` of the game's psnames module: `uniXXXX` (four
/// upper-case hexadecimal digits), else the name up to its first dot
/// looked up in the Adobe Glyph List; 0 when unknown.
pub fn ps_unicode_value(name: &[u8]) -> u32 {
    if name.len() >= 3 && &name[..3] == b"uni" {
        let mut value = 0u32;
        let mut count = 4;
        for &c in name.iter().skip(3).take(4).chain(std::iter::repeat(&0u8)).take(4) {
            let d = match c {
                b'0'..=b'9' => u32::from(c - b'0'),
                b'A'..=b'F' => u32::from(c - b'A') + 10,
                _ => break,
            };
            value = (value << 4) + d;
            count -= 1;
        }
        if count == 0 {
            return value;
        }
    }
    let first = name.first().copied().unwrap_or(0);
    let mut key = name;
    if let Some(dot) = name.iter().position(|&c| c == b'.')
        && dot < 64
    {
        key = &name[..dot];
    }
    for &(n, u) in &super::psnames::ADOBE_GLYPHS {
        let nb = n.as_bytes();
        if nb.first() == Some(&first) && nb == key {
            return u32::from(u);
        }
    }
    0
}

/// `PS_Build_Unicode_Table`: (unicode, glyph index) for every named glyph
/// with a value other than 0 and 0xFFFF, sorted by Unicode value with the
/// game's libSystem qsort (its order of equal values decides which glyph a
/// lookup finds).
pub fn build_unicode_table(names: &[Option<Vec<u8>>]) -> Vec<(u32, u32)> {
    let mut maps: Vec<(u32, u32)> = names
        .iter()
        .enumerate()
        .filter_map(|(n, name)| {
            let u = ps_unicode_value(name.as_deref()?);
            (u != 0 && u != 0xFFFF).then_some((u, n.trunc::<u32>()))
        })
        .collect();
    // compare_uni_maps: map1->unicode - map2->unicode, as an int.
    super::qsort::qsort(&mut maps, &mut |a: &(u32, u32), b: &(u32, u32)| (a.0.wrapping_sub(b.0).cast_signed()).cmp(&0));
    maps
}

/// `PS_Lookup_Unicode`: binary search; 0xFFFF when absent.
pub fn lookup_unicode(maps: &[(u32, u32)], unicode: u32) -> u32 {
    if maps.is_empty() {
        return 0xFFFF;
    }
    let (mut min, mut max) = (0isize, maps.len().cast_signed() - 1);
    while min <= max {
        let mid = min + (max - min) / 2;
        let m = maps[mid.cast_unsigned()];
        if m.0 == unicode {
            return m.1;
        }
        if min == max {
            break;
        }
        if m.0 < unicode {
            min = mid + 1;
        } else {
            max = mid - 1;
        }
    }
    0xFFFF
}

/// A Type 1 face.
pub struct T1Face {
    face: sys::FT_Face,
    /// The stream `FreeType` reads; it must outlive `face`.
    _stream: Box<sys::FT_StreamRec>,
    pub num_glyphs: u32,
    pub face_flags: u32,
    pub style_flags: u32,
    pub family_name: Option<String>,
    pub style_name: Option<String>,
    /// root->bbox: the `FontBBox` in 16.16, as 2.0.4 stores it.
    pub bbox: BBox,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub height: i16,
    pub max_advance_width: i16,
    /// root->charmaps: the encodings, in 2.0.4's order (the Unicode map
    /// synthesized from glyph names first, then the font's encoding).
    pub charmap_encodings: Vec<u32>,
    /// face->unicode_map of the game's psnames module.
    unicode_map: Vec<(u32, u32)>,
}

impl Drop for T1Face {
    fn drop(&mut self) {
        // SAFETY: `face` came from FT_Open_Face and is released once.
        unsafe { sys::FT_Done_Face(self.face) };
    }
}

fn cstr(p: *const c_char) -> Option<String> {
    if p.is_null() {
        None
    } else {
        // SAFETY: FreeType strings are NUL-terminated.
        Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
    }
}

impl T1Face {
    /// `T1_Init_Face` over `FreeType` 2.13's parse of the font.
    pub fn load(stream: FontStream) -> Result<T1Face, i32> {
        let mut rec = ft213::new_rec(stream);
        let args = sys::FT_Open_Args {
            flags: sys::FT_OPEN_STREAM,
            memory_base: std::ptr::null(),
            memory_size: 0,
            pathname: std::ptr::null_mut(),
            stream: &raw mut *rec,
            driver: std::ptr::null_mut(),
            num_params: 0,
            params: std::ptr::null_mut(),
        };
        let mut face: sys::FT_Face = std::ptr::null_mut();
        // SAFETY: `rec` stays alive with the returned face.
        let e = unsafe { sys::FT_Open_Face(library(), &raw const args, 0, &raw mut face) };
        if e != 0 {
            return Err(e);
        }
        // SAFETY: a successfully opened face.
        let root = unsafe { &*face };
        // SAFETY: `PsFontInfoRec` is plain C data; all-zero bytes are a valid value (FreeType fills it next).
        let mut info: PsFontInfoRec = unsafe { std::mem::zeroed() };
        // SAFETY: fills `info` with pointers into the face.
        if unsafe { FT_Get_PS_Font_Info(face, &raw mut info) } != 0 {
            // SAFETY: release the face we opened.
            unsafe { sys::FT_Done_Face(face) };
            return Err(0x02);
        }
        let family = cstr(info.family_name);
        let full = cstr(info.full_name);
        let style_name = family.as_ref().map(|fam| {
            // `while (*family && *full == *family)` then the rest of the
            // full name after a space, else "Regular".
            let full = full.clone().unwrap_or_default();
            let (fb, fu) = (fam.as_bytes(), full.as_bytes());
            let mut i = 0;
            while i < fb.len() && i < fu.len() && fu[i] == fb[i] {
                i += 1;
            }
            if fu.get(i) == Some(&b' ') { full[i + 1..].to_string() } else { "Regular".to_string() }
        });
        let mut face_flags = face_flags::SCALABLE | face_flags::HORIZONTAL | face_flags::GLYPH_NAMES;
        if info.is_fixed_pitch != 0 {
            face_flags |= face_flags::FIXED_WIDTH;
        }
        if root.face_flags & sys::FT_FACE_FLAG_MULTIPLE_MASTERS != 0 {
            face_flags |= face_flags::MULTIPLE_MASTERS;
        }
        let mut style_flags = 0;
        if info.italic_angle != 0 {
            style_flags |= style_flags::ITALIC;
        }
        if let Some(w) = cstr(info.weight)
            && (w == "Bold" || w == "Black")
        {
            style_flags |= style_flags::BOLD;
        }
        // 2.13 reports the rounded FontBBox in whole units; 2.0.4 keeps
        // FT_RoundFix(value) in 16.16.
        let bbox = BBox {
            x_min: (root.bbox.xMin.trunc::<i32>()) << 16,
            y_min: (root.bbox.yMin.trunc::<i32>()) << 16,
            x_max: (root.bbox.xMax.trunc::<i32>()) << 16,
            y_max: (root.bbox.yMax.trunc::<i32>()) << 16,
        };
        let ascender = (bbox.y_max >> 16) as i16;
        let descender = (bbox.y_min >> 16) as i16;
        let height = (((i32::from(ascender) - i32::from(descender)) * 12) / 10).trunc::<i16>();
        // Glyph names in glyph order (the same order as 2.0.4's CharStrings
        // table for the game's fonts: their outlines match index by index).
        let names: Vec<Option<Vec<u8>>> = (0..root.num_glyphs.trunc::<u32>())
            .map(|g| {
                let mut buf = [0u8; 128];
                // SAFETY: buffer and size are valid.
                let e = unsafe { sys::FT_Get_Glyph_Name(face, g, buf.as_mut_ptr().cast(), buf.len().trunc::<u32>()) };
                (e == 0).then(|| buf[..buf.iter().position(|&b| b == 0).unwrap_or(0)].to_vec())
            })
            .collect();
        let unicode_map = build_unicode_table(&names);
        let mut charmap_encodings = Vec::new();
        if !unicode_map.is_empty() {
            charmap_encodings.push(encoding::UNICODE);
        }
        // SAFETY: charmaps array of num_charmaps entries.
        let maps = unsafe { std::slice::from_raw_parts(root.charmaps, root.num_charmaps.wrap::<usize>()) };
        for &m in maps {
            // SAFETY: `m` is one of the face's `num_charmaps` charmap pointers (the slice above), each non-null and
            // live while the face is open.
            let enc = unsafe { (*m).encoding };
            if enc != sys::FT_ENCODING_UNICODE {
                charmap_encodings.push(enc);
            }
        }
        let mut t1 = T1Face {
            face,
            _stream: rec,
            num_glyphs: root.num_glyphs.trunc::<u32>(),
            face_flags,
            style_flags,
            family_name: family,
            style_name,
            bbox,
            units_per_em: root.units_per_EM,
            ascender,
            descender,
            height,
            max_advance_width: (bbox.x_max >> 16) as i16,
            charmap_encodings,
            unicode_map,
        };
        // T1_Compute_Max_Advance: the advance of the last glyph parsed.
        if t1.num_glyphs > 0
            && let Ok((_, adv)) = t1.unscaled(t1.num_glyphs - 1)
        {
            t1.max_advance_width = adv.trunc::<i16>();
        }
        Ok(t1)
    }

    /// `Get_Char_Index` of the Type 1 driver for charmap `enc`: the Unicode
    /// map goes through `PS_Lookup_Unicode` (0xFFFF becomes 0); the font's
    /// own encodings are looked up by `FreeType` 2.13.
    pub fn char_index(&self, enc: u32, code: u32) -> u32 {
        if enc == encoding::UNICODE {
            let g = lookup_unicode(&self.unicode_map, code);
            return if g == 0xFFFF { 0 } else { g };
        }
        // SAFETY: valid face (the handle's invariant); `enc` is an encoding FreeType validates.
        if unsafe { sys::FT_Select_Charmap(self.face, enc) } != 0 {
            return 0;
        }
        // SAFETY: valid face, with the charmap selected above.
        unsafe { sys::FT_Get_Char_Index(self.face, sys::FT_ULong::from(code)) }
    }

    /// The glyph in font units: outline and advance (decoder.builder).
    pub fn unscaled(&self, index: u32) -> Result<(Outline, i32), i32> {
        #[allow(clippy::multiple_unsafe_ops_per_block)]
        // FreeType slot reads that borrow from one another (slice from outline pointers)
        // SAFETY: valid face; the slot is read right after loading, and the outline's point/tag/contour arrays hold
        // `n_points` / `n_points` / `n_contours` entries until the next load, so the slices built from them stay valid for
        // the copies made below.
        unsafe {
            let e = sys::FT_Load_Glyph(self.face, index, sys::FT_LOAD_NO_SCALE);
            if e != 0 {
                return Err(e);
            }
            let slot = &*(*self.face).glyph;
            let o = &slot.outline;
            let np = o.n_points.wrap::<usize>();
            let nc = o.n_contours.wrap::<usize>();
            let pts = if np > 0 { std::slice::from_raw_parts(o.points, np) } else { &[] };
            let tags = if np > 0 { std::slice::from_raw_parts(o.tags as *const u8, np) } else { &[] };
            let cont = if nc > 0 { std::slice::from_raw_parts(o.contours, nc) } else { &[] };
            let outline = Outline {
                points: pts.iter().map(|p| Vector::new(p.x.trunc::<i32>(), p.y.trunc::<i32>())).collect(),
                tags: tags.iter().map(|&t| t & 3).collect(),
                contours: cont.to_vec(),
                flags: 0,
            };
            Ok((outline, slot.metrics.horiAdvance.trunc::<i32>()))
        }
    }

    /// `T1_Load_Glyph` (2.0.4) with `FT_LOAD_DEFAULT`: returns the outline and
    /// metrics.horiAdvance in 26.6.
    pub fn load_glyph(&self, size: &SizeMetrics, index: u32) -> Result<(Outline, i32), i32> {
        let (mut outline, advance) = self.unscaled(index)?;
        outline.flags = flags::REVERSE_FILL;
        if size.y_ppem < 24 {
            outline.flags |= flags::HIGH_PRECISION;
        }
        for p in &mut outline.points {
            p.x = mul_fix(p.x, size.x_scale);
            p.y = mul_fix(p.y, size.y_scale);
        }
        Ok((outline, mul_fix(advance, size.x_scale)))
    }

    /// `FT_Attach_File`: AFM/PFM metrics for the face.
    pub fn attach(&self, stream: FontStream) -> i32 {
        let mut rec = ft213::new_rec(stream);
        let mut args = sys::FT_Open_Args {
            flags: sys::FT_OPEN_STREAM,
            memory_base: std::ptr::null(),
            memory_size: 0,
            pathname: std::ptr::null_mut(),
            stream: &raw mut *rec,
            driver: std::ptr::null_mut(),
            num_params: 0,
            params: std::ptr::null_mut(),
        };
        // SAFETY: FreeType reads the stream during the call and closes it
        // (an FT_OPEN_STREAM record is not freed by FreeType: `rec` is).
        unsafe { sys::FT_Attach_Stream(self.face, &raw mut args) }
    }
}
