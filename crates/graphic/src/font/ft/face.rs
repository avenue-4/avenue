//! The `FreeType` 2.0.4 calls Font and FontSysImpl make, with the
//! behaviour of the game's build:
//!
//! - `FT_New_Face` opens the file through the game's stream (`FT_New_Stream`
//!   of `Font_ftsystem`) and tries the drivers in module order; of the
//!   formats 2.0.4 knows, TrueType and Type 1 are supported here (the
//!   game's fonts are those two);
//! - `FT_Load_Glyph` with flags 0, then `FT_Get_Glyph` (advance in 16.16);
//! - `FT_Glyph_To_Bitmap` renders with the first renderer that accepts the
//!   mode: raster1 (ftraster.c) for monochrome, smooth (ftgrays.c) for
//!   anti-aliased glyphs (the modules are added in the order cff, t1cid,
//!   pcf, psaux, psnames, raster1, sfnt, smooth, tt, t1, winfnt; raster5
//!   is never registered).

use std::path::Path;

use super::calc::{div_fix, mul_div};
use super::outline::{BBox, Matrix, Outline, Vector, err, vector_transform};
use super::truetype::{SizeMetrics, TtFace, encoding, face_flags};
use super::type1::T1Face;
use super::{grays, raster};
use crate::font::stream::FontStream;
use framework::cast::*;

enum Kind {
    TrueType(TtFace),
    Type1(T1Face),
}

/// `FT_FaceRec` with the fields the game reads.
pub struct Face {
    kind: Kind,
    pub num_glyphs: u32,
    pub face_flags: u32,
    pub style_flags: u32,
    pub family_name: Option<String>,
    pub style_name: Option<String>,
    /// Bounding box of the font face's root. Size setting divides it in place for Type 1 faces.
    pub bbox: BBox,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub height: i16,
    pub max_advance_width: i16,
    charmap_encodings: Vec<u32>,
    /// Index of face->charmap in `charmap_encodings`.
    charmap: Option<usize>,
    /// face->size->metrics.
    pub size: SizeMetrics,
    transform_matrix: Matrix,
    transform_delta: Vector,
    transform_flags: u32,
}

/// An `FT_OutlineGlyph` made by `FT_Get_Glyph`.
#[derive(Clone, Debug)]
pub struct Glyph {
    pub outline: Outline,
    /// advance in 16.16 (slot->advance << 10).
    pub advance: Vector,
}

/// An `FT_BitmapGlyph` made by `FT_Glyph_To_Bitmap`.
#[derive(Clone, Debug, Default)]
pub struct BitmapGlyph {
    pub left: i32,
    pub top: i32,
    pub rows: u32,
    pub width: u32,
    pub pitch: i32,
    pub buffer: Vec<u8>,
    /// 256 for the smooth renderer; raster1 leaves the zeroed value.
    pub num_grays: u16,
    pub advance: Vector,
}

impl Face {
    /// `FT_New_Face(library`, path, 0).
    pub fn new_face(path: impl AsRef<Path>) -> Result<Face, i32> {
        let stream = FontStream::open(path).map_err(|_| 0x01)?; // Cannot_Open_Resource
        Self::from_stream(stream)
    }

    /// `FT_Open_Face` over an opened stream: TrueType, then Type 1 (a
    /// driver that does not recognise the file answers
    /// `FT_Err_Unknown_File_Format` and the next one is tried).
    pub fn from_stream(stream: FontStream) -> Result<Face, i32> {
        match TtFace::load(stream.clone()) {
            Ok(tt) => return Ok(Self::from_tt(tt)),
            Err(0x02) => {}
            Err(e) => return Err(e),
        }
        let t1 = T1Face::load(stream).map_err(|_| 0x02)?;
        Ok(Self::from_t1(t1))
    }

    fn from_tt(tt: TtFace) -> Face {
        let charmap_encodings: Vec<u32> = tt.charmaps.iter().map(|c| c.encoding).collect();
        let charmap = charmap_encodings.iter().position(|&e| e == encoding::UNICODE);
        Face {
            num_glyphs: u32::from(tt.num_glyphs),
            face_flags: tt.face_flags(),
            style_flags: tt.style_flags(),
            family_name: tt.get_name(1),
            style_name: tt.get_name(2),
            bbox: BBox {
                x_min: i32::from(tt.header.x_min),
                y_min: i32::from(tt.header.y_min),
                x_max: i32::from(tt.header.x_max),
                y_max: i32::from(tt.header.y_max),
            },
            units_per_em: tt.header.units_per_em,
            ascender: tt.horizontal.ascender,
            descender: tt.horizontal.descender,
            height: tt.height(),
            max_advance_width: tt.horizontal.advance_width_max.cast_signed(),
            charmap_encodings,
            charmap,
            size: SizeMetrics::default(),
            transform_matrix: Matrix::IDENTITY,
            transform_delta: Vector::default(),
            transform_flags: 0,
            kind: Kind::TrueType(tt),
        }
    }

    fn from_t1(t1: T1Face) -> Face {
        let charmap = t1.charmap_encodings.iter().position(|&e| e == encoding::UNICODE);
        Face {
            num_glyphs: t1.num_glyphs,
            face_flags: t1.face_flags,
            style_flags: t1.style_flags,
            family_name: t1.family_name.clone(),
            style_name: t1.style_name.clone(),
            bbox: t1.bbox,
            units_per_em: t1.units_per_em,
            ascender: t1.ascender,
            descender: t1.descender,
            height: t1.height,
            max_advance_width: t1.max_advance_width,
            charmap_encodings: t1.charmap_encodings.clone(),
            charmap,
            size: SizeMetrics::default(),
            transform_matrix: Matrix::IDENTITY,
            transform_delta: Vector::default(),
            transform_flags: 0,
            kind: Kind::Type1(t1),
        }
    }

    pub fn is_type1(&self) -> bool {
        matches!(self.kind, Kind::Type1(_))
    }

    /// `FT_Attach_File`: only Type 1 faces accept metrics files (2.0.4's
    /// TrueType driver has no `attach_file`: `FT_Err_Unimplemented_Feature`).
    pub fn attach_file(&self, path: impl AsRef<Path>) -> i32 {
        let Ok(stream) = FontStream::open(path) else { return 0x01 };
        match &self.kind {
            Kind::Type1(t1) => t1.attach(stream),
            Kind::TrueType(_) => 0x07,
        }
    }

    /// `FT_Select_Charmap`: the first charmap with this encoding.
    pub fn select_charmap(&mut self, enc: u32) -> i32 {
        if self.charmap_encodings.is_empty() {
            return 0x26; // Invalid_CharMap_Handle
        }
        match self.charmap_encodings.iter().position(|&e| e == enc) {
            Some(i) => {
                self.charmap = Some(i);
                0
            }
            None => err::INVALID_ARGUMENT,
        }
    }

    /// `FT_Get_Char_Index` through face->charmap (0 without one).
    pub fn get_char_index(&self, code: u32) -> u32 {
        let Some(i) = self.charmap else { return 0 };
        match &self.kind {
            Kind::TrueType(tt) => tt.char_index(i, code),
            Kind::Type1(t1) => t1.char_index(self.charmap_encodings[i], code),
        }
    }

    /// `FT_Set_Pixel_Sizes`.
    pub fn set_pixel_sizes(&mut self, mut width: u32, mut height: u32) -> i32 {
        if width == 0 {
            width = height;
        } else if height == 0 {
            height = width;
        }
        width = width.max(1);
        height = height.max(1);
        self.size.x_ppem = width.trunc::<u16>();
        self.size.y_ppem = height.trunc::<u16>();
        if self.face_flags & face_flags::SCALABLE != 0 {
            self.size.x_scale = div_fix(i32::from(self.size.x_ppem) << 6, i32::from(self.units_per_em));
            self.size.y_scale = div_fix(i32::from(self.size.y_ppem) << 6, i32::from(self.units_per_em));
        }
        0
    }

    /// `FT_Set_Transform`.
    pub fn set_transform(&mut self, matrix: Option<Matrix>, delta: Option<Vector>) {
        self.transform_flags = 0;
        let m = matrix.unwrap_or(Matrix::IDENTITY);
        self.transform_matrix = m;
        if (m.xy | m.yx) != 0 || m.xx != 0x1_0000 || m.yy != 0x1_0000 {
            self.transform_flags |= 1;
        }
        let d = delta.unwrap_or_default();
        self.transform_delta = d;
        if (d.x | d.y) != 0 {
            self.transform_flags |= 2;
        }
    }

    /// `FT_Load_Glyph(face`, index, `FT_LOAD_DEFAULT`) then `FT_Get_Glyph`.
    pub fn load_glyph(&self, index: u32) -> Result<Glyph, i32> {
        if index >= self.num_glyphs {
            return Err(err::INVALID_ARGUMENT);
        }
        let (mut outline, hori_advance) = match &self.kind {
            Kind::TrueType(tt) => {
                let g = tt.load_glyph(&self.size, index)?;
                (g.outline, g.hori_advance)
            }
            Kind::Type1(t1) => t1.load_glyph(&self.size, index)?,
        };
        let mut advance = Vector::new(hori_advance, 0);
        if self.transform_flags != 0 {
            // ft_raster1_transform (the current outline renderer).
            outline.transform(&self.transform_matrix);
            outline.translate(self.transform_delta.x, self.transform_delta.y);
            advance = vector_transform(advance, &self.transform_matrix);
        }
        Ok(Glyph { outline, advance: Vector::new(advance.x << 10, advance.y << 10) })
    }

    /// linearHoriAdvance scaling of `FT_Load_Glyph` (kept for completeness;
    /// the game reads slot->advance).
    pub fn linear_advance(&self, units: i32) -> i32 {
        mul_div(units, i32::from(self.size.x_ppem) << 16, i32::from(self.units_per_em))
    }
}

/// `FT_Glyph_To_Bitmap(&glyph`, mono ? `ft_render_mode_mono` :
/// `ft_render_mode_normal`, NULL, destroy).
pub fn glyph_to_bitmap(glyph: &Glyph, mono: bool) -> Result<BitmapGlyph, i32> {
    let mut outline = glyph.outline.clone();
    // ft_raster1_render / ft_smooth_render: grid-fitted control box.
    let mut cbox = outline.get_cbox();
    cbox.x_min &= -64;
    cbox.y_min &= -64;
    cbox.x_max = (cbox.x_max + 63) & -64;
    cbox.y_max = (cbox.y_max + 63) & -64;
    let width = ((cbox.x_max - cbox.x_min) >> 6).cast_unsigned();
    let height = ((cbox.y_max - cbox.y_min) >> 6).cast_unsigned();
    let pitch = if mono { (width + 7) >> 3 } else { width };
    let mut buffer = vec![0u8; (u64::from(pitch) * u64::from(height)).wrap::<usize>()];
    outline.translate(-cbox.x_min, -cbox.y_min);
    let e = if mono {
        raster::render(
            &outline,
            raster::MonoTarget {
                rows: height.cast_signed(),
                width: width.cast_signed(),
                pitch: pitch.cast_signed(),
                buffer: &mut buffer,
            },
        )
    } else {
        grays::render(
            &outline,
            grays::GrayTarget {
                rows: height.cast_signed(),
                width: width.cast_signed(),
                pitch: pitch.cast_signed(),
                buffer: &mut buffer,
            },
        )
    };
    if e != 0 {
        return Err(e);
    }
    Ok(BitmapGlyph {
        left: cbox.x_min >> 6,
        top: cbox.y_max >> 6,
        rows: height,
        width,
        pitch: pitch.cast_signed(),
        buffer,
        num_grays: if mono { 0 } else { 256 },
        advance: glyph.advance,
    })
}
