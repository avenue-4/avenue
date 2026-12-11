//! Font state: type, size, cell (line) height, style, colors, antialiasing (on by default), mode-2 fallback (2), gamma (1.25), sharpness, gamma table, scaling, advance scaling, spacing adjustment, code page, draw nesting depth, size above baseline, line gap, renderer, five UTF-16 conversion buffers, SARA AM buffer, source index buffer, default character (space) and its glyph index, the face, glyph info list, current palette, palette list, and monochrome and anti-aliased glyph caches.
//! Every text method converts its argument to UTF-16 with `GetTextAsUnicode` into one of five buffers the font keeps (0 `DrawTextParagraph`, `IsCharAvailable` and `PreloadChars`, 1 `DrawTextLine`, 2 `CalculateWordsToFitInWidth`, 3 `GetStringVisibleWidth`, 4 `GetStringWidth`), then sets its code page to 16 and passes that UTF-16 to the other methods, which take it as is (or substitute it again, see below). The buffers only grow (to 12 units per source unit; code page 16 input that needs substituting resizes to its exact length), so what lies past the converted text is what an earlier, longer conversion left there. The buffers are kept so that reads past the end return the same values: the mode 2 fallback of `CalculateWordsToFitInWidth` on text that converts to nothing, `UTF16ThaiCharGroupLength`'s look ahead, and a code page `ConvertStringEncoding` does not convert, for which the "converted" length is the buffer's size. Reads past a buffer or past the caller's slice give 0.
//! With the language manager's current language Thai (19), `GetTextAsUnicode` replaces the Thai vowels and tone marks that need another position with the private use glyphs of the game's Thai fonts (`MakeSubstitutedString`, `GetSubstitutionChar`), after splitting SARA AM into NIKHAHIT + SARA AA. Text the font passes to itself in code page 16 still has substitutable characters (those that stayed in place), so the nested calls substitute it again.

use framework::collections::HashMap;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use framework::Object;
use framework::math::Rect;

use super::ft::calc::mul_fix;
use super::ft::truetype::{encoding, face_flags, style_flags};
use super::ft::{Face, Matrix, glyph_to_bitmap};
use super::renderer::BufferFontRenderer;
use super::text::{self, CP_UTF16};
use super::{
    DEFAULT_COLOR, FontInterface, FontRenderer, FontSurface, GlyphInfo, GraphicSystemColors, LanguageManagerInterface,
    rendering_mode, style,
};
use crate::simgl::graphic_system::GraphicSystemImpl;
use framework::cast::*;

/// Location of a glyph in the cache and how it is placed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CachedGlyph {
    /// The glyph's rectangle in the cache bitmap.
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    /// `bitmap_left`.
    pub x_offset: i16,
    /// Rows from the top of the cell (size above baseline - `bitmap_top`).
    pub y_offset: i16,
    pub advance: i16,
}

/// One 8-bit bitmap holding the glyphs side by side, with two spare rows above and below (`(height + 4) * width` bytes, data starting at row 2).
#[derive(Default)]
pub struct CachedBitmapData {
    alloc: Vec<u8>,
    width: u32,
    height: u32,
    stride: u32,
    x_cursor: u32,
    glyphs: HashMap<u32, CachedGlyph>,
}

impl CachedBitmapData {
    /// `CachedBitmapData::Clear`.
    fn clear(&mut self) {
        *self = CachedBitmapData::default();
    }

    fn data_offset(&self) -> usize {
        2 * self.width as usize
    }

    /// Row `y` of the bitmap (`width` bytes).
    pub fn row(&self, y: u32) -> &[u8] {
        let o = self.data_offset() + (y * self.stride) as usize;
        &self.alloc[o..o + self.width as usize]
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn stride(&self) -> u32 {
        self.stride
    }

    /// The bitmap from a glyph's first pixel on (rows `stride` apart):
    /// what `DrawTextLine`'s sGlyphInfo points at, for renderers that build
    /// glyph lists of their own (the HD UI of DrawFontRenderer).
    pub fn glyph_pixels(&self, g: &CachedGlyph) -> &[u8] {
        let offset = (g.top.cast_unsigned() * self.stride) as usize + i64::from(g.left).wrap::<usize>();
        &self.alloc[self.data_offset() + offset..]
    }

    fn data_mut(&mut self) -> &mut [u8] {
        let o = self.data_offset();
        &mut self.alloc[o..]
    }
}

/// 32 test characters per code page of `IsCodePageAvailable`.
fn code_page_samples(cp: i32) -> Option<&'static [u32]> {
    Some(match cp {
        0 | 1252 => &[97],
        8 | 16 => return None,
        936 => &[28839, 30005],
        874 => &[3585, 3628],
        932 => &[12385, 12452],
        1250 => &[322],
        950 => &[28500, 28853],
        1251 => &[1025],
        1253 => &[880, 915],
        1254 => &[286],
        1255 => &[1488, 1506],
        1256 => &[1569, 1601],
        1257 => &[352],
        949 => &[49849, 51665],
        _ => &[],
    })
}

/// `d_100a1c490`: the `FT_Encoding` of `IsCharEncodingAvailable`'s encodings 1..=12.
const ENCODINGS: [u32; 12] = [
    encoding::SYMBOL,
    encoding::UNICODE,
    encoding::LATIN_2,
    encoding::SJIS,
    encoding::GB2312,
    encoding::BIG5,
    encoding::WANSUNG,
    encoding::JOHAB,
    encoding::ADOBE_STANDARD,
    encoding::ADOBE_EXPERT,
    encoding::ADOBE_CUSTOM,
    encoding::APPLE_ROMAN,
];

/// LanguageManagerInterface's language ID for Thai, the one
/// `IsSubstitutableCharPresent` asks for (`cmpl $0x13`).
pub const LANGUAGE_THAI: u32 = 19;

/// The SARA AM decomposition: NIKHAHIT and SARA AA.
const SARA_AM: u16 = 0x0E33;
const NIKHAHIT: u16 = 0x0E4D;
const SARA_AA: u16 = 0x0E32;

/// The 128-entry color table of rendering mode 2 (`SetCurrentPalette`).
pub type Palette = [u32; 128];

/// Where a converted text lives: `GetTextAsUnicode`'s `unsigned short*&`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Store {
    /// One of the five vectors in `text_buffers`.
    Buffer(usize),
    /// The vector that `MakeSubstitutedString` splits SARA AM into, held in `sara_am`.
    SaraAm,
}

/// A `const void* text` argument: the caller's bytes, or code page 16 text
/// in one of the font's vectors from `.1` units on (the font passing its
/// converted text to its own methods).
#[derive(Clone, Copy)]
enum Text<'a> {
    Bytes(&'a [u8]),
    Units(Store, usize),
}

/// The plain-data part of [`Font`].
struct FontState {
    ref_count: u32,
    initialized: bool,
    file_path: String,
    name: String,
    font_type: u32,
    size: u32,
    cell_height: u32,
    style: u32,
    font_color: u32,
    background_color: u32,
    antialiasing: u32,
    palette_mode: u32,
    gamma: f32,
    sharpness: f32,
    scale_x: f32,
    scale_y: f32,
    advance_scale: f32,
    spacing_x: i32,
    spacing_y: i32,
    code_page: i32,
    draw_nesting: i32,
    above_baseline: i32,
    line_gap: i32,
    default_char: u32,
    default_glyph: u32,
}

const _: () = {
    const fn ss<T: Send + Sync>() {}
    ss::<FontState>()
};

impl FontState {
    fn new() -> Self {
        Self {
            ref_count: 0,
            initialized: false,
            file_path: String::new(),
            name: String::new(),
            font_type: 0,
            size: 16,
            cell_height: 16,
            style: 0,
            font_color: 0,
            background_color: 0,
            antialiasing: 1,
            palette_mode: 2,
            gamma: 1.25,
            sharpness: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            advance_scale: 1.0,
            spacing_x: 0,
            spacing_y: 0,
            code_page: 0,
            draw_nesting: 0,
            above_baseline: 0,
            line_gap: 0,
            default_char: 32,
            default_glyph: 0,
        }
    }
}

impl Font {
    /// Reads plain state; the borrow ends when `f` returns.
    fn rd<R>(&self, f: impl FnOnce(&FontState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state; `f` must not call back into `self`.
    fn upd<R>(&self, f: impl FnOnce(&mut FontState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }
}

/// Font.
pub struct Font {
    /// Plain-data fields; reached only through short `rd`/`upd` closures.
    st: RefCell<FontState>,
    gamma_table: RefCell<Vec<u8>>,
    renderer: RefCell<Option<Rc<dyn FontRenderer>>>,
    /// The five `u16` vectors that `GetTextAsUnicode` fills, one per text buffer.
    text_buffers: [RefCell<Vec<u16>>; 5],
    /// The SARA AM decomposition made by `MakeSubstitutedString`.
    sara_am: RefCell<Vec<u16>>,
    /// For every unit of the decomposed text, the index of the unit it came from,
    /// and the length at the end.
    glyph_source: RefCell<Vec<u32>>,
    face: RefCell<Option<Face>>,
    /// The palette that `DrawTextLine` hands the renderer in mode 2.
    current_palette: RefCell<Option<Rc<Palette>>>,
    /// The palettes made so far, most recent first, at most four.
    palettes: RefCell<VecDeque<Rc<Palette>>>,
    /// [monochrome (antialiasing 1), anti-aliased].
    caches: [RefCell<CachedBitmapData>; 2],
}

/// `LM()->GetCurrentLanguage()`: the language manager registered under
/// its service ID; English (1, LanguageManager's default) when none is.
fn current_language() -> u32 {
    crate::services::get::<Rc<dyn LanguageManagerInterface>>(framework::language::LANGUAGE_SERVICE_ID)
        .map_or(1, |lm| lm.get_current_language())
}

/// `GS()` as `SetCurrentPalette` uses it: whatever is registered under the
/// graphic system's service ID as [`GraphicSystemColors`], else the
/// GraphicSystemImpl itself (the director registers it as
/// `Rc<GraphicSystemImpl>`).
fn graphic_system() -> Option<Rc<dyn GraphicSystemColors>> {
    crate::services::get::<Rc<dyn GraphicSystemColors>>(crate::ids::SERVICE_GZGRAPHICSYSTEM).or_else(|| {
        crate::services::get::<Rc<GraphicSystemImpl>>(crate::ids::SERVICE_GZGRAPHICSYSTEM)
            .map(|g| g as Rc<dyn GraphicSystemColors>)
    })
}

/// `ConvertNativeValueToRGB` / `ConvertRGBValueToNative` (unsigned&, r, g, b): forwarded to the screen buffer, which does the conversions for the screen's color type; false without one.
impl GraphicSystemColors for GraphicSystemImpl {
    fn convert_native_value_to_rgb(&self, value: u32) -> Option<(u8, u8, u8)> {
        crate::buffer::BufferInterface::convert_native_value_to_rgb(&*self.screen_buffer()?, value)
    }
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> Option<u32> {
        Some(crate::buffer::BufferInterface::convert_rgb_value_to_native(&*self.screen_buffer()?, r, g, b))
    }
}

/// `GetSubstitutionCharCount(c)`: how many substitutes the Thai character has: 1 for YO YING, MAI HAN-AKAT, SARA AM, the upper vowels 0x0E34..=0x0E37, MAITAIKHU and NIKHAHIT, 3 for the tone marks and THANTHAKHAT, 0 otherwise. Does not depend on the font instance.
pub fn get_substitution_char_count(c: u16) -> u32 {
    match c {
        0x0E0D | 0x0E31 | 0x0E33..=0x0E37 | 0x0E47 | 0x0E4D => 1,
        0x0E48..=0x0E4C => 3,
        _ => 0,
    }
}

/// `GetSubstitutionChar(c, n)`: substitute `n` of `c` in the Thai fonts' private use area (1 shifted left, 2 lowered, 3 lowered and shifted left for the tone marks and THANTHAKHAT; 1 for the others: YO YING without its lower part, the upper vowels shifted left), or `c`. SARA AM has a count but no substitute.
pub fn get_substitution_char(c: u16, n: u32) -> u16 {
    let three = |a: u16, b: u16, d: u16| match n {
        1 => a,
        2 => b,
        3 => d,
        _ => c,
    };
    match c {
        0x0E0D if n == 1 => 0xF70F,
        0x0E31 if n == 1 => 0xF710,
        0x0E34 if n == 1 => 0xF701,
        0x0E35 if n == 1 => 0xF702,
        0x0E36 if n == 1 => 0xF703,
        0x0E37 if n == 1 => 0xF704,
        0x0E47 if n == 1 => 0xF712,
        0x0E48 => three(0xF713, 0xF70A, 0xF705),
        0x0E49 => three(0xF714, 0xF70B, 0xF706),
        0x0E4A => three(0xF715, 0xF70C, 0xF707),
        0x0E4B => three(0xF716, 0xF70D, 0xF708),
        0x0E4C => three(0xF717, 0xF70E, 0xF709),
        0x0E4D if n == 1 => 0xF711,
        _ => c,
    }
}

/// The signed divisions of `CalculateTextArea` (`idivl`): the original traps
/// (SIGFPE) on a zero divisor; here the quotient is 0.
fn idiv(a: i32, b: i32) -> i32 {
    a.checked_div(b).unwrap_or(0)
}

/// `UTF16IsAllowedToBeginLine` and friends see the unit; these spaces are
/// the ones `GetStringVisibleWidth` and the word wrap skip: ' ' and
/// 0x2002..=0x200B.
fn is_space(c: u16) -> bool {
    c == 32 || u32::from(c).wrapping_sub(0x2002) < 10
}

impl Font {
    pub fn new() -> Rc<Font> {
        Rc::new(Font {
            st: RefCell::new(FontState::new()),
            gamma_table: RefCell::new(Vec::new()),
            renderer: RefCell::new(None),
            text_buffers: Default::default(),
            sara_am: RefCell::new(Vec::new()),
            glyph_source: RefCell::new(Vec::new()),
            face: RefCell::new(None),
            current_palette: RefCell::new(None),
            palettes: RefCell::new(VecDeque::new()),
            caches: [RefCell::new(CachedBitmapData::default()), RefCell::new(CachedBitmapData::default())],
        })
    }

    /// `GetAppropriateCachedBitmapData`.
    fn cache_index(&self) -> usize {
        usize::from(self.rd(|s| s.antialiasing) != 1)
    }

    /// The glyph cache drawing currently uses (for tests and renderers).
    pub fn cache(&self) -> std::cell::Ref<'_, CachedBitmapData> {
        self.caches[self.cache_index()].borrow()
    }

    fn clear_caches(&self) {
        self.caches[0].borrow_mut().clear();
        self.caches[1].borrow_mut().clear();
    }

    /// `FT_Font_GetStyleFlags`: bold and italic from the face's style
    /// flags, then "italic" / "bold" in the lower-cased style name.
    pub fn style_flags_of(face: &Face) -> u32 {
        let bold = u32::from(face.style_flags & style_flags::BOLD != 0);
        let mut s = bold | u32::from(face.style_flags & style_flags::ITALIC != 0) << 1;
        if let Some(name) = &face.style_name {
            let lower = name.to_lowercase();
            if lower.contains("italic") {
                s = bold | 2;
            }
            if lower.contains("bold") {
                s |= 1;
            }
        }
        s
    }

    /// `BuildAntialiasingLookupArray`.
    fn build_antialiasing_lookup_array(&self) {
        let gamma = self.rd(|s| s.gamma);
        let sharpness = self.rd(|s| s.sharpness);
        if gamma == 1.0 && sharpness == 0.0 {
            self.gamma_table.borrow_mut().clear();
            self.caches[1].borrow_mut().clear();
            return;
        }
        let mut lut = self.gamma_table.borrow_mut();
        lut.resize(256, 0);
        self.caches[1].borrow_mut().clear();
        // `pow` (f64) here and `powf` in the three lines below both come from the x86 libm (`framework::x86_libm`).
        let pw = framework::x86_libm::pow(f64::from(sharpness) + 1.0, 3.321928094887362).to_f32_lossy();
        use framework::x86_libm::powf;
        for i in 0..256usize {
            let t = (i.trunc::<i32>()).to_f32_lossy() / 255.0f32;
            let p = powf(t, gamma);
            let mut v = if gamma == 1.0 { t } else { p };
            if sharpness != 0.0 {
                let c = if 1.0f32 < v { 1.0 } else { v };
                if i <= 127 {
                    v = powf(c + c, pw) * 0.5;
                } else {
                    let d = 1.0f32 - c;
                    v = powf(d + d, pw) * -0.5 + 1.0;
                }
            }
            lut[i] = ((v * 255.0f32).trunc_sat::<i32>()).trunc::<u8>();
        }
    }

    /// `ReallocateSourceData`.
    fn reallocate_source_data(source: &mut CachedBitmapData, width: u32, height: u32) {
        if source.width >= width && source.height >= height {
            return;
        }
        let size = (height.wrapping_add(4)).wrapping_mul(width) as usize;
        let mut alloc = vec![0u8; size];
        if !source.alloc.is_empty() && source.height != 0 {
            let old = source.data_offset();
            let new = 2 * width as usize;
            for r in 0..source.height as usize {
                let s = old + r * source.stride as usize;
                let d = new + r * width as usize;
                alloc[d..d + source.width as usize].copy_from_slice(&source.alloc[s..s + source.width as usize]);
            }
        }
        source.alloc = alloc;
        source.width = width;
        source.height = height;
        source.stride = width;
    }

    /// `CopyGlyphToSourceData`, as the machine code does it: the bitmap is
    /// copied at `glyph.left`; underline / strikeout bars are drawn from
    /// `x` over the glyph's advance; `right` is only updated when `x` is
    /// not 0.
    #[allow(clippy::too_many_arguments)]
    fn copy_glyph_to_source_data(
        &self,
        source: &mut CachedBitmapData,
        glyph: &mut CachedGlyph,
        x: i32,
        y: i32,
        buffer: &[u8],
        width: u32,
        rows: u32,
        pitch: u32,
        grays: u32,
    ) {
        let st = self.rd(|s| s.style);
        let mut copy_w = width;
        if st & 0xc != 0 {
            let adv = i32::from(glyph.advance);
            copy_w = if adv <= 0 || (adv.cast_unsigned()) < width { width } else { adv.cast_unsigned() };
            let xoff = i32::from(glyph.x_offset);
            if xoff > 0 {
                glyph.left += xoff;
                copy_w = copy_w.wrapping_add(xoff.cast_unsigned());
                glyph.right += xoff;
                glyph.x_offset = 0;
            }
        }
        let end = copy_w.wrapping_add(x.cast_unsigned());
        source.x_cursor = end;
        if end >= source.width {
            let h = source.height.max(self.rd(|s| s.cell_height));
            Self::reallocate_source_data(source, (copy_w << 5).wrapping_add(x.cast_unsigned()), h);
        }
        let mut rows_c = rows;
        if rows.wrapping_add(y.cast_unsigned()) > source.height {
            Self::reallocate_source_data(source, source.width, rows.wrapping_add(y.cast_unsigned()));
            rows_c = source.height.saturating_sub(y.cast_unsigned());
        }
        if width != 0 && rows_c != 0 {
            let expanded;
            let (src, src_pitch): (&[u8], usize) = if grays == 2 {
                let mut e = vec![0u8; (rows_c * width) as usize];
                for r in 0..rows_c as usize {
                    for c in 0..width as usize {
                        let byte = buffer[r * pitch as usize + (c >> 3)];
                        e[r * width as usize + c] = if (0x80 >> (c & 7)) & byte != 0 { 0xFF } else { 0 };
                    }
                }
                expanded = e;
                (&expanded, width as usize)
            } else {
                (buffer, pitch as usize)
            };
            let lut = self.gamma_table.borrow();
            let use_lut = self.rd(|s| s.antialiasing) != 1 && !lut.is_empty();
            let stride = source.stride as usize;
            let mut d = (y.cast_unsigned() * source.stride) as usize + i64::from(glyph.left).wrap::<usize>();
            let w = width as usize;
            let out = source.data_mut();
            for r in 0..rows_c as usize {
                out[d..d + w].copy_from_slice(&src[r * src_pitch..r * src_pitch + w]);
                if use_lut {
                    for b in &mut out[d..d + w] {
                        *b = lut[*b as usize];
                    }
                }
                d += stride;
            }
        }
        if st & 0xc == 0 {
            return;
        }
        let size = self.rd(|s| s.size);
        let cell = self.rd(|s| s.cell_height);
        let bar = |source: &mut CachedBitmapData, glyph: &mut CachedGlyph, row0: i32, thick: i32| {
            if row0 < 0 || row0.cast_unsigned() >= cell {
                return;
            }
            let mut k = 0;
            loop {
                let o = ((row0 + k).cast_unsigned() * source.stride) as usize + i64::from(x).wrap::<usize>();
                let n = i64::from(copy_w.cast_signed()).wrap::<usize>();
                source.data_mut()[o..o + n].fill(0xFF);
                if k + 1 >= thick || (row0 + k + 1).cast_unsigned() >= cell {
                    break;
                }
                k += 1;
            }
            if glyph.bottom < row0 + k + 1 {
                glyph.bottom = row0 + k + 1;
            }
        };
        if st & style::UNDERLINE != 0 {
            let thick = if size < 16 {
                1
            } else if size < 26 {
                2
            } else if size < 36 {
                3
            } else {
                4
            };
            let row0 = self.rd(|s| s.above_baseline) - i32::from(glyph.y_offset) + thick;
            bar(source, glyph, row0, thick);
        }
        if st & style::STRIKEOUT != 0 {
            let thick = if size < 24 {
                1
            } else if size < 48 {
                2
            } else if size < 72 {
                3
            } else {
                4
            };
            let row0 = self.rd(|s| s.above_baseline) - i32::from(glyph.y_offset) - (cell >> 2).cast_signed();
            bar(source, glyph, row0, thick);
        }
        glyph.left = x;
        if x != 0 {
            glyph.right = end.cast_signed();
        }
    }

    /// `AddCharData`: render the glyph of `code` into cache `which`.
    fn add_char_data(&self, code: u32, which: usize) -> CachedGlyph {
        let mut cache = self.caches[which].borrow_mut();
        let face_ref = self.face.borrow();
        let mono = self.rd(|s| s.antialiasing) == 1;
        let grays = if mono { 2 } else { 256 };
        let rendered = face_ref.as_ref().and_then(|face| {
            let mut gi = face.get_char_index(code);
            if gi == 0 {
                gi = self.rd(|s| s.default_glyph);
                if gi == 0 {
                    return None;
                }
            }
            let glyph = face.load_glyph(gi).ok()?;
            let bitmap = glyph_to_bitmap(&glyph, mono);
            if let Ok(b) = &bitmap
                && (b.num_grays | 0x100) != 0x100
            {
                return None;
            }
            Some((
                glyph,
                bitmap.ok(),
                face.face_flags & face_flags::FIXED_WIDTH != 0,
                face.max_advance_width,
                face.size.x_scale,
            ))
        });
        let x = cache.x_cursor.cast_signed();
        let mut g = CachedGlyph::default();
        if let Some((glyph, bitmap, fixed, max_adv, x_scale)) = rendered {
            let mut adv = glyph.advance.x.to_f32_lossy() * self.rd(|s| s.advance_scale);
            if fixed {
                adv = mul_fix(i32::from(max_adv), x_scale).to_f32_lossy() * self.rd(|s| s.advance_scale) * 0.015625f32;
            } else {
                adv *= 1.5258789e-5f32;
            }
            g.advance = (adv.trunc_sat::<i32>()).trunc::<i16>();
            if code == 0xFEFF || code == 0x200B {
                g.advance = 0;
            }
            let (rows, width, pitch, buf, grays) = if let Some(b) = &bitmap {
                g.y_offset = (self.rd(|s| s.above_baseline) - b.top).trunc::<i16>();
                g.x_offset = b.left.trunc::<i16>();
                (b.rows, b.width, b.pitch.cast_unsigned(), b.buffer.as_slice(), grays)
            } else {
                g.y_offset = self.rd(|s| s.above_baseline).trunc::<i16>();
                (0, 0, 0, &[][..], 2)
            };
            g.left = x;
            g.top = 0;
            g.right = width.cast_signed() + x;
            g.bottom = rows.cast_signed();
            self.copy_glyph_to_source_data(&mut cache, &mut g, x, 0, buf, width, rows, pitch, grays);
        } else {
            // The box drawn for characters without a glyph.
            let s = self.rd(|s| s.cell_height) >> 1;
            g.left = x;
            g.right = x + s.cast_signed();
            g.top = 0;
            g.bottom = s.cast_signed();
            g.advance =
                ((s.cast_signed().to_f32_lossy() * self.rd(|s| s.advance_scale)).trunc_sat::<i32>()).trunc::<i16>();
            if code == 0xFEFF || code == 0x200B {
                g.advance = 0;
                self.copy_glyph_to_source_data(&mut cache, &mut g, x, 0, &[], 0, 0, 0, 2);
            } else {
                let n = s as usize;
                let mut b = vec![0u8; n * n];
                for col in 0..n {
                    for row in 0..n {
                        if col == n - 1 || col == 0 || row == 0 || row == n - 1 {
                            b[row * n + col] = 0xFF;
                        }
                    }
                }
                self.copy_glyph_to_source_data(&mut cache, &mut g, x, 0, &b, s, s, s, 256);
            }
        }
        cache.glyphs.insert(code, g);
        g
    }

    /// `GetCharData`: the cached glyph of `code`, rendered on first use.
    pub fn get_char_data(&self, code: u32) -> Option<CachedGlyph> {
        let which = self.cache_index();
        if let Some(g) = self.caches[which].borrow().glyphs.get(&code) {
            return Some(*g);
        }
        Some(self.add_char_data(code, which))
    }

    // ---- text sources -------------------------------------------------

    fn store(&self, s: Store) -> &RefCell<Vec<u16>> {
        match s {
            Store::Buffer(i) => &self.text_buffers[i],
            Store::SaraAm => &self.sara_am,
        }
    }

    /// Code page 16 unit `i` of a text.
    fn unit(&self, t: Text<'_>, i: usize) -> u16 {
        match t {
            Text::Bytes(b) => {
                let byte = |k: usize| b.get(k).copied().unwrap_or(0);
                u16::from_le_bytes([byte(2 * i), byte(2 * i + 1)])
            }
            Text::Units(s, off) => self.store(s).borrow().get(off + i).copied().unwrap_or(0),
        }
    }

    /// A text's bytes (a vector's units as little-endian pairs).
    fn bytes<'a>(&self, t: Text<'a>) -> Cow<'a, [u8]> {
        match t {
            Text::Bytes(b) => Cow::Borrowed(b),
            Text::Units(s, off) => Cow::Owned(text::utf16_bytes(self.store(s).borrow().get(off..).unwrap_or(&[]))),
        }
    }

    /// `text + n` in the current code page's units.
    fn advance_text<'a>(&self, t: Text<'a>, n: u32) -> Text<'a> {
        let n = n as usize;
        match t {
            Text::Bytes(b) => {
                let step = if self.rd(|s| s.code_page) == CP_UTF16 { 2 * n } else { n };
                Text::Bytes(b.get(step..).unwrap_or(&[]))
            }
            Text::Units(s, off) => Text::Units(s, off + n),
        }
    }

    /// The `std::vector::resize` the original does when a vector is
    /// smaller than `n` units (new units are 0).
    fn grow(&self, s: Store, n: u32) {
        let mut v = self.store(s).borrow_mut();
        if v.len() < n as usize {
            v.resize(n as usize, 0);
        }
    }

    /// GetTextAsUnicode(text, len, out, outLen, buffer, track): `text` as
    /// UTF-16 and its length. Code page 16 text comes back as is unless it
    /// needs substituting. `track` first clears the source index vector,
    /// which `MakeSubstitutedString` then fills (`CalculateWordsToFitInWidth`
    /// maps its count back through it).
    fn text_as_unicode<'a>(&self, text: Text<'a>, len: u32, buffer: usize, track: bool) -> (Text<'a>, u32) {
        if track {
            self.glyph_source.borrow_mut().clear();
        }
        let store = Store::Buffer(buffer);
        if self.rd(|s| s.code_page) == CP_UTF16 {
            if !self.is_substitutable_char_present(text, len) {
                return (text, len);
            }
            self.grow(store, len.wrapping_mul(2));
            let n = self.convert_string_to_unicode(text, len, buffer);
            let (s, n) = self.make_substituted_string(store, n, track);
            return (Text::Units(s, 0), n);
        }
        self.grow(store, len.wrapping_mul(12));
        let n = self.convert_string_to_unicode(text, len, buffer);
        if self.is_substitutable_char_present(Text::Units(store, 0), n) {
            let (s, n) = self.make_substituted_string(store, n, track);
            return (Text::Units(s, 0), n);
        }
        (Text::Units(store, 0), n)
    }

    /// ConvertStringToUnicode(text, len, vector): code page 16 resizes the
    /// vector to `len` and copies; anything else is `ConvertStringEncoding`
    /// with the vector's size as the output length, which is what comes
    /// back (so a code page it does not convert yields the whole vector).
    fn convert_string_to_unicode(&self, text: Text<'_>, len: u32, buffer: usize) -> u32 {
        let cp = self.rd(|s| s.code_page);
        if cp == CP_UTF16 {
            let src: Vec<u16> = (0..len as usize).map(|i| self.unit(text, i)).collect();
            let mut v = self.text_buffers[buffer].borrow_mut();
            v.resize(len as usize, 0);
            v.copy_from_slice(&src);
            return len;
        }
        let bytes = self.bytes(text);
        let mut v = self.text_buffers[buffer].borrow_mut();
        let mut dst_len = v.len().trunc::<u32>();
        text::convert_to_utf16(&bytes, len, cp, &mut v, &mut dst_len);
        dst_len
    }

    /// IsSubstitutableCharPresent(text, len): the current language is Thai
    /// and one of the `len` units has a substitute count.
    fn is_substitutable_char_present(&self, t: Text<'_>, len: u32) -> bool {
        if current_language() != LANGUAGE_THAI || len == 0 {
            return false;
        }
        (0..len as usize).any(|i| get_substitution_char_count(self.unit(t, i)) != 0)
    }

    /// MakeSubstitutedString(src, len, out, outLen, track), in place in
    /// `src`'s vector. Text with a SARA AM is first copied into the SARA AM
    /// vector with every SARA AM split into NIKHAHIT + SARA AA (the
    /// NIKHAHIT going before the tone mark when one precedes), recording
    /// for each unit the index it came from when `track` is set, and the
    /// text length at the end in any case; the copy is then substituted
    /// (without tracking) and is the result.
    ///
    /// The substitution walks the characters with the class of each
    /// (`UTF16GetThaiCharType`), the one before and after: YO YING before a
    /// lower vowel loses its lower part; a tone mark (9) or THANTHAKHAT
    /// with no upper vowel before it is lowered (+2); an upper vowel or
    /// mark after a tall consonant (PO PLA, FO FA, FO FAN, LO CHULA), or
    /// after a character that got substitute 1, is shifted left (+1); SARA
    /// U / UU after a tall consonant shift the next mark the same way.
    fn make_substituted_string(&self, src: Store, n: u32, track: bool) -> (Store, u32) {
        if n == 0 {
            return (src, 0);
        }
        let input: Vec<u16> = (0..n as usize).map(|i| self.unit(Text::Units(src, 0), i)).collect();
        if input.contains(&SARA_AM) {
            {
                let mut tmp = self.sara_am.borrow_mut();
                let mut idx = self.glyph_source.borrow_mut();
                tmp.clear();
                for (p, &c) in input.iter().enumerate() {
                    let p32 = p.trunc::<u32>();
                    if c != SARA_AM {
                        tmp.push(c);
                        if track {
                            idx.push(p32);
                        }
                        continue;
                    }
                    if p > 0 && text::utf16_get_thai_char_type(u32::from(input[p - 1])) == 9 {
                        let at = tmp.len() - 1;
                        tmp.insert(at, NIKHAHIT);
                        if track {
                            let at = idx.len().saturating_sub(1);
                            idx.insert(at, p32);
                        }
                    } else {
                        tmp.push(NIKHAHIT);
                        if track {
                            idx.push(p32);
                        }
                    }
                    tmp.push(SARA_AA);
                    if track {
                        idx.push(p32);
                    }
                }
                idx.push(n);
            }
            let m = self.sara_am.borrow().len().trunc::<u32>();
            return self.make_substituted_string(Store::SaraAm, m, false);
        }
        let ty = |c: u16| text::utf16_get_thai_char_type(u32::from(c));
        let mut out = self.store(src).borrow_mut();
        let mut cur = input[0];
        let mut cur_type = ty(cur);
        let mut prev: u16 = 0;
        let mut prev_type = 0;
        let mut last_level = 0u32;
        for i in 0..n as usize {
            let next = if i + 1 < n as usize { input[i + 1] } else { 0 };
            let next_type = if next == 0 { 0 } else { ty(next) };
            let mut level = 0u32;
            let sub = if cur == 0x0E0D && next != 0 && (next_type.cast_unsigned()).wrapping_sub(6) <= 2 {
                get_substitution_char(0x0E0D, 1)
            } else if cur_type.cast_unsigned() > 15 {
                cur
            } else if (0xEE00 >> cur_type) & 1 != 0 {
                let base = u32::from(last_level == 1 || prev == 0x0E1B || (prev | 2) == 0x0E1F || prev == 0x0E2C);
                let lowered = if prev_type >= 10 { base } else { base + 2 };
                level = if cur_type == 9 || cur == 0x0E4C { lowered } else { base };
                if level != 0 { get_substitution_char(cur, level) } else { cur }
            } else {
                if (0xC0 >> cur_type) & 1 != 0 {
                    let d = prev.wrapping_sub(0x0E1B);
                    if d <= 0x11 && (0x20015u32 >> d) & 1 != 0 {
                        level = 1;
                    }
                }
                cur
            };
            if let Some(o) = out.get_mut(i) {
                *o = sub;
            }
            last_level = level;
            prev_type = cur_type;
            cur_type = next_type;
            prev = cur;
            cur = next;
        }
        (src, n)
    }

    /// `GetTextAsUnicode` with code page `text`'s bytes: the UTF-16 units
    /// (with the Thai substitution when the language is Thai) of one of the
    /// five vectors (0..=4) or of the input.
    pub fn get_text_as_unicode(&self, text: &[u8], len: u32, buffer: usize, track: bool) -> Vec<u16> {
        let (t, n) = self.text_as_unicode(Text::Bytes(text), len, buffer.min(4), track);
        (0..n as usize).map(|i| self.unit(t, i)).collect()
    }

    /// The source index vector (`glyph_source`) as the last substitution left it.
    pub fn glyph_source_indices(&self) -> Vec<u32> {
        self.glyph_source.borrow().clone()
    }

    /// `ConvertCharToUnicode`: the first character of `text` and the units
    /// it takes; (0, None) for an empty text (the original then leaves the
    /// caller's count alone). Code page 0 widens a high byte; code page 8
    /// and the others convert `GetCharLength` units, the count being what
    /// `ConvertStringEncoding` consumed (0 for an invalid sequence or a code
    /// page it does not convert). When nothing is converted the original
    /// returns its uninitialized one-unit local; here the character is 0.
    fn convert_char_to_unicode(&self, text: Text<'_>, len: u32) -> (u32, Option<u32>) {
        if len == 0 {
            return (0, None);
        }
        let cp = self.rd(|s| s.code_page);
        if cp == CP_UTF16 {
            return (u32::from(self.unit(text, 0)), Some(2));
        }
        let bytes = self.bytes(text);
        let b0 = bytes.first().copied().unwrap_or(0);
        if b0 < 0x80 {
            return (u32::from(b0), Some(1));
        }
        let mut u = [0u16; 1];
        let mut one = 1u32;
        if cp == 0 {
            text::convert_to_utf16(&bytes, 1, 0, &mut u, &mut one);
            return (u32::from(u[0]), Some(1));
        }
        let l = text::char_length(&bytes, len, cp);
        let consumed = text::convert_to_utf16(&bytes, l, cp, &mut u, &mut one);
        (u32::from(u[0]), Some(consumed))
    }

    /// The character `GetAdvanceWidth`, `CharWidth` and `GetXOffset` look at:
    /// the first unit in code page 16, `ConvertCharToUnicode` otherwise.
    fn first_code(&self, text: Text<'_>, len: u32) -> u32 {
        if self.rd(|s| s.code_page) == CP_UTF16 {
            u32::from(self.unit(text, 0))
        } else {
            self.convert_char_to_unicode(text, len).0
        }
    }

    /// The line gap that `SetSize` computes (no accessor in the interface).
    pub fn line_gap(&self) -> i32 {
        self.rd(|s| s.line_gap)
    }

    /// `GetXOffset` (non-interface slot 59).
    pub fn get_x_offset(&self, text: &[u8], len: u32) -> i32 {
        if !self.rd(|s| s.initialized) {
            return 0;
        }
        let c = self.first_code(Text::Bytes(text), len);
        self.get_char_data(c).map_or(0, |g| i32::from(g.x_offset))
    }

    fn advance_width_impl(&self, text: Text<'_>, len: u32) -> i32 {
        if !self.rd(|s| s.initialized) {
            return 0;
        }
        let c = self.first_code(text, len);
        self.get_char_data(c).map_or(0, |g| self.rd(|s| s.spacing_x) + i32::from(g.advance))
    }

    fn mode_for_renderer(&self, mode: u32) -> u32 {
        if mode.wrapping_sub(1) < 3 { mode } else { rendering_mode::MONOCHROME }
    }

    // ---- measuring ----------------------------------------------------

    /// `GetStringWidth`: the advance (plus the spacing adjustment) of the
    /// first unit of every composed character (a Thai cluster's marks add
    /// nothing), in code page 16 over the converted text.
    fn string_width_impl(&self, text: Text<'_>, len: u32) -> u32 {
        if len == 0 {
            return 0;
        }
        let (u, n) = self.text_as_unicode(text, len, 4, false);
        let saved = self.rd(|s| s.code_page);
        self.upd(|s| s.code_page = CP_UTF16);
        let mut w: i32 = 0;
        let mut p = 0u32;
        while p < n {
            let at = self.advance_text(u, p);
            w = w.wrapping_add(self.advance_width_impl(at, 1));
            let rest = n - p;
            let step = if (self.unit(at, 0) & 0xFF80) == 0x0E00 {
                text::utf16_thai_char_group_length(|i| self.unit(at, i), rest)
            } else {
                1
            };
            p += step;
        }
        self.upd(|s| s.code_page = saved);
        w.cast_unsigned()
    }

    /// `GetStringVisibleWidth`: `GetStringWidth` without the trailing spaces,
    /// and the length without them. The original hands `LengthFromGlyphCount`
    /// the count it zeroed at the start, so code pages other than 0 and 16
    /// report 0.
    fn string_visible_width_impl(&self, text: Text<'_>, len: u32) -> (u32, u32) {
        if len == 0 {
            return (0, 0);
        }
        let (u, mut n) = self.text_as_unicode(text, len, 3, false);
        while n > 0 && is_space(self.unit(u, n as usize - 1)) {
            n -= 1;
        }
        if n == 0 {
            return (0, 0);
        }
        let saved = self.rd(|s| s.code_page);
        self.upd(|s| s.code_page = CP_UTF16);
        let w = self.string_width_impl(u, n);
        self.upd(|s| s.code_page = saved);
        let out = if (saved | 0x10) == 16 { n } else { text::length_from_glyph_count(&self.bytes(text), 0, saved) };
        (w, out)
    }

    /// `CalculateWordsToFitInWidth`: how many units of `text` fit in `width`
    /// as whole words (`UTF16GetWord`, judged by their visible width, their
    /// trailing spaces then counted in), stopping after a line break.
    ///
    /// When not even the first word fits, `mode` decides: 1 takes words
    /// up to the first space or line break whatever their width, 2 the
    /// characters (Thai clusters whole) that fit, at least one; others
    /// nothing. A break count then takes in a space that follows a
    /// non-space. In code page 16 over the converted text; the count is
    /// mapped back through the SARA AM source indices when there are any,
    /// then to source units (`LengthFromGlyphCount`); `out_width` gets
    /// `GetStringWidth` of that.
    fn words_to_fit_impl(&self, text: Text<'_>, len: u32, width: u32, out_width: Option<&mut u32>, mode: u32) -> u32 {
        if width == 0 || len == 0 {
            if let Some(o) = out_width {
                *o = 0;
            }
            return 0;
        }
        let (u, n) = self.text_as_unicode(text, len, 2, true);
        let saved = self.rd(|s| s.code_page);
        self.upd(|s| s.code_page = CP_UTF16);
        let at = |i: u32| self.unit(u, i as usize);
        // Some(count): adjust and keep it; None: the mode fallback.
        let mut found: Option<u32> = None;
        let mut total = 0u32;
        if n != 0 {
            total = n;
            let mut acc = 0u32;
            let mut pos = 0u32;
            loop {
                let c = at(pos);
                if c == 13 || c == 10 {
                    found = Some(pos + 1);
                    break;
                }
                let here = self.advance_text(u, pos);
                let w = text::utf16_get_word(|i| self.unit(here, i), n - pos);
                let (vis, _) = self.string_visible_width_impl(here, w);
                if vis.wrapping_add(acc) > width {
                    found = (pos != 0).then_some(pos);
                    break;
                }
                let sw = self.string_width_impl(here, w);
                let next = pos.wrapping_add(w);
                if vis > width {
                    found = (next != 0).then_some(next);
                    break;
                }
                acc = sw.wrapping_add(acc);
                pos = next;
                if n <= pos {
                    found = (pos != 0).then_some(pos);
                    break;
                }
            }
        }
        let count = match found {
            Some(c) => Some(c),
            None => match mode {
                1 if total != 0 => {
                    let mut k = 0u32;
                    loop {
                        let c = u32::from(at(k));
                        if (c <= 13 && (0x2401 >> c) & 1 != 0) || is_space(c.trunc::<u16>()) {
                            break;
                        }
                        let here = self.advance_text(u, k);
                        k = k.wrapping_add(text::utf16_get_word(|i| self.unit(here, i), total.wrapping_sub(k)));
                        if total <= k {
                            break;
                        }
                    }
                    Some(k)
                }
                2 => {
                    let mut k = 0u32;
                    let next = loop {
                        let here = self.advance_text(u, k);
                        let step = if text::utf16_is_thai_char(u32::from(at(k))) {
                            text::utf16_thai_char_group_length(|i| self.unit(here, i), total.wrapping_sub(k))
                        } else {
                            1
                        };
                        let next = k.wrapping_add(step);
                        if self.string_width_impl(u, next) >= width {
                            break next;
                        }
                        k = next;
                    };
                    let mut c = if k != 0 { k } else { next };
                    if c < total {
                        let gs = self.glyph_source.borrow();
                        if !gs.is_empty() {
                            let g = |i: u32| gs.get(i as usize).copied().unwrap_or(0);
                            c += u32::from(g(c.wrapping_sub(1)) == g(c));
                        }
                    }
                    Some(c)
                }
                _ => None,
            },
        };
        let mut result = 0u32;
        if let Some(mut c) = count {
            if (c.cast_signed()) >= 2 && c < total {
                let before = at(c - 1);
                if !is_space(before) && is_space(at(c)) {
                    c += 1;
                }
            }
            result = c;
        }
        self.upd(|s| s.code_page = saved);
        let mapped = {
            let gs = self.glyph_source.borrow();
            if gs.is_empty() { result } else { gs.get(result as usize).copied().unwrap_or(0) }
        };
        let units =
            if saved == CP_UTF16 { mapped } else { text::length_from_glyph_count(&self.bytes(text), mapped, saved) };
        if let Some(o) = out_width {
            *o = self.string_width_impl(text, units);
        }
        units
    }

    /// `CalculateCharsToFitInWidth`: characters (`GetCharLength` units of the
    /// font's code page) added one by one while `GetStringWidth` of the
    /// prefix stays below `width`; the last one is dropped when it went
    /// over.
    fn chars_to_fit_impl(&self, text: Text<'_>, len: u32, width: u32, out_width: Option<&mut u32>) -> u32 {
        let (count, w) = if len == 0 || width == 0 {
            (0, 0)
        } else {
            let mut w = 0u32;
            let mut pos = 0u32;
            let (mut prev_pos, mut prev_w);
            loop {
                prev_pos = pos;
                prev_w = w;
                let cp = self.rd(|s| s.code_page);
                let l = if cp == CP_UTF16 {
                    text::char_length(&[], len - pos, cp)
                } else {
                    text::char_length(&self.bytes(self.advance_text(text, pos)), len - pos, cp)
                };
                pos = prev_pos.wrapping_add(l);
                w = self.string_width_impl(text, pos);
                if pos >= len || w >= width {
                    break;
                }
            }
            if w > width { (prev_pos, prev_w) } else { (pos, w) }
        };
        if let Some(o) = out_width {
            *o = w;
        }
        count
    }

    /// `CalculateNumberOfLines`: `CalculateWordsToFitInWidth` (mode 2) line
    /// after line until the text is used up; a width of 0 is taken as 1.
    fn number_of_lines_impl(&self, text: Text<'_>, len: u32, width: u32) -> u32 {
        let w = if width != 0 { width } else { 1 };
        let mut lines = 0u32;
        let mut at = 0u32;
        let mut rest = len;
        while at < len {
            let n = self.words_to_fit_impl(self.advance_text(text, at), rest, w, None, 2);
            at = at.wrapping_add(n);
            rest = rest.wrapping_sub(n);
            lines += 1;
        }
        lines
    }

    /// `CalculateWidthOfLines`: the smallest multiple of 10 in 20..=4000
    /// (binary search) at which the text takes no more than `height` /
    /// line height lines; 0 if none. A line height of 0 makes the original
    /// divide by zero (SIGFPE); here the line count limit is then 0.
    fn width_of_lines_impl(&self, text: Text<'_>, len: u32, height: u32) -> u32 {
        let lh = self.get_line_height().cast_unsigned();
        let max_lines = height.checked_div(lh).unwrap_or(0);
        let (mut lo, mut hi) = (2u32, 400u32);
        loop {
            let mid = u32::midpoint(lo, hi);
            let lines = self.number_of_lines_impl(text, len, mid * 10);
            if lines > max_lines {
                lo = mid + 1;
            } else {
                if lo == hi {
                    return lo * 10;
                }
                hi = mid;
            }
            if lo > hi {
                return 0;
            }
        }
    }

    // ---- drawing ------------------------------------------------------

    /// SetCurrentPalette(fg, bg): makes the mode 2 color table of `fg` over
    /// `bg` current. The last four tables are kept (most recent first) and
    /// reused when entry 127 is `fg` and entry 0 is `bg`, whatever the
    /// screen format is now. A new table holds 8 entries of `bg`, 14 runs
    /// of 8 entries stepping from `bg` towards `fg` and 8 entries of `fg`:
    /// the steps come from `GS()`'s `ConvertNativeValueToRGB` of the low 16
    /// bits of each color (the original keeps them in unsigned shorts, so
    /// on a 32-bit screen the red channel is lost), `c0 + (c1 - c0) * k /
    /// 16` per channel (k = 0..=13, truncating division, low byte), and
    /// `ConvertRGBValueToNative`. Where the graphic system fails (no screen
    /// buffer, a color type it does not convert) the original uses its
    /// uninitialized locals; here those values are 0.
    pub fn set_current_palette(&self, fg: u32, bg: u32) {
        if let Some(p) = &*self.current_palette.borrow()
            && p[127] == fg
            && p[0] == bg
        {
            return;
        }
        let mut list = self.palettes.borrow_mut();
        if let Some(i) = list.iter().position(|p| p[127] == fg && p[0] == bg) {
            let p = list[i].clone();
            if i != 0 {
                list.remove(i);
                list.push_front(p.clone());
            }
            *self.current_palette.borrow_mut() = Some(p);
            return;
        }
        let gs = graphic_system();
        let rgb = |v: u32| gs.as_ref().and_then(|g| g.convert_native_value_to_rgb(v & 0xFFFF)).unwrap_or((0, 0, 0));
        let (r1, g1, b1) = rgb(fg);
        let (r0, g0, b0) = rgb(bg);
        let mut pal: Palette = [0; 128];
        pal[..8].fill(bg);
        for k in 0..15i32 {
            let step = |c0: u8, c1: u8| (i32::from(c0) + (i32::from(c1) - i32::from(c0)) * k / 16).trunc::<u8>();
            let (r, g, b) = (step(r0, r1), step(g0, g1), step(b0, b1));
            let v = gs.as_ref().and_then(|s| s.convert_rgb_value_to_native(r, g, b)).unwrap_or(0);
            let o = 8 + 8 * k.wrap::<usize>();
            pal[o..o + 8].fill(v);
        }
        pal[120..].fill(fg);
        if list.len() > 3 {
            list.pop_back();
        }
        let pal = Rc::new(pal);
        list.push_front(pal.clone());
        *self.current_palette.borrow_mut() = Some(pal);
    }

    /// The current mode 2 palette.
    pub fn current_palette(&self) -> Option<Rc<Palette>> {
        self.current_palette.borrow().clone()
    }

    /// How many palettes the list (`palettes`) keeps.
    pub fn cached_palette_count(&self) -> usize {
        self.palettes.borrow().len()
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_line_impl(
        &self,
        surface: Option<FontSurface<'_>>,
        mut x: i32,
        mut y: i32,
        text_in: Text<'_>,
        len: u32,
        mut color: u32,
        background: u32,
        clip: Option<&Rect>,
        pos: Option<&mut (i32, i32)>,
    ) -> bool {
        let ok = self.rd(|s| s.initialized);
        if len == 0 || !ok {
            return ok;
        }
        let (u, n) = self.text_as_unicode(text_in, len, 1, false);
        let mut mode = self.rd(|s| s.antialiasing);
        let which = self.cache_index();
        if mode == rendering_mode::PALETTE {
            let mut bg = background;
            if bg == DEFAULT_COLOR {
                mode = self.rd(|s| s.palette_mode);
                if mode == 2 {
                    bg = if color < 1 { u32::MAX } else { 0 };
                }
            }
            self.set_current_palette(color, bg);
        }
        if color == DEFAULT_COLOR {
            color = self.rd(|s| s.font_color);
        }
        let rmode = self.mode_for_renderer(mode);
        let mut began = false;
        let renderer = self.renderer.borrow().clone();
        if let (Some(s), Some(r)) = (surface, renderer.as_ref())
            && self.rd(|s| s.draw_nesting) == 0
        {
            if !r.draw_begin(self, s, rmode) {
                return false;
            }
            self.upd(|s| s.draw_nesting += 1);
            began = true;
        }
        if let Some(p) = pos.as_deref() {
            x = p.0;
            y = p.1;
        }
        let units: Vec<u16> = (0..n as usize).map(|i| self.unit(u, i)).collect();
        for &c in &units {
            self.get_char_data(u32::from(c));
        }
        struct Pending {
            dest: Rect,
            offset: usize,
            width: u32,
            height: u32,
            code: u32,
        }
        let mut pending = Vec::new();
        for &c in &units {
            let mut code = u32::from(c);
            let mut g = self.get_char_data(code);
            if g.is_none() {
                code = self.rd(|s| s.default_char);
                g = self.get_char_data(code);
            }
            let Some(g) = g else { continue };
            let w = g.right - g.left;
            let h = g.bottom - g.top;
            let left = i32::from(g.x_offset) + x;
            let top = self.rd(|s| s.spacing_y) + (i32::from(g.y_offset) + y);
            let dest = Rect::new(left, top, left + w, top + h);
            let hidden = match clip {
                None => false,
                Some(cr) => !(cr.right > left && cr.bottom > top && left + w > cr.left) || top + h <= cr.top,
            };
            if h != 0 && w != 0 && !hidden {
                let cache = self.caches[which].borrow();
                let offset = (g.top.cast_unsigned() * cache.stride) as usize + i64::from(g.left).wrap::<usize>();
                pending.push(Pending { dest, offset, width: w.cast_unsigned(), height: h.cast_unsigned(), code });
            }
            x = x + i32::from(g.advance) + self.rd(|s| s.spacing_x);
        }
        if let (Some(s), Some(r)) = (surface, renderer.as_ref())
            && !pending.is_empty()
        {
            let cache = self.caches[which].borrow();
            let base = cache.data_offset();
            let stride = cache.stride;
            let glyphs: Vec<GlyphInfo<'_>> = pending
                .iter()
                .map(|p| GlyphInfo {
                    dest: p.dest,
                    pixels: &cache.alloc[base + p.offset..],
                    stride,
                    width: p.width,
                    height: p.height,
                    char_code: p.code,
                })
                .collect();
            let palette = self.current_palette();
            let colors: &[u32] = match (&palette, mode == rendering_mode::PALETTE) {
                (Some(p), true) => &p[..],
                _ => std::slice::from_ref(&color),
            };
            r.draw_chars(self, s, &glyphs, rmode, colors, clip);
        }
        if let Some(p) = pos {
            *p = (x, y);
        }
        if began {
            if let (Some(s), Some(r)) = (surface, renderer.as_ref()) {
                r.draw_end(self, s, rmode);
            }
            self.upd(|s| s.draw_nesting -= 1);
        }
        true
    }
}

/// Dropping the font first shuts it down, which hands the renderer back (`SetRenderer(0)`: its Shutdown and Release). Destruction only happens through the last Release, which has already shut the font down (Shutdown is then a no-op); a Rust font can also be dropped with references still counted, and gets the same teardown here.
impl Drop for Font {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Object for Font {
    // Exposes the `Object` and `FontInterface` interfaces.
    framework::interfaces! { Font {
        dyn Object,
        dyn FontInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => {
                self.upd(|s| s.ref_count += 1);
                self.rd(|s| s.ref_count)
            }
            // Release: the last reference shuts the font down.
            framework::refcount::Op::Release => {
                if self.rd(|s| s.ref_count) >= 2 {
                    self.upd(|s| s.ref_count -= 1);
                    return self.rd(|s| s.ref_count);
                }
                self.shutdown();
                self.upd(|s| s.ref_count = 0);
                0
            }
            framework::refcount::Op::Get => self.rd(|s| s.ref_count),
        }
    }
}

impl FontInterface for Font {
    fn as_gz_font(&self) -> Option<&Font> {
        Some(self)
    }
    /// Init: open the face, attach .afm/.pfm metrics to Type 1 programs,
    /// select the first of the Unicode, Apple Roman, Latin-2, SJIS and
    /// Big5 charmaps, size it, read name/style/type, apply the scaling and
    /// create a BufferFontRenderer if none was set.
    fn init(&self) -> bool {
        if self.rd(|s| s.initialized) {
            return true;
        }
        let path = self.rd(|s| s.file_path.clone());
        if path.is_empty() || !std::path::Path::new(&path).exists() {
            return false;
        }
        let Ok(mut face) = Face::new_face(&path) else { return false };
        let lower = path.to_lowercase();
        if let Some(dot) = lower.rfind('.') {
            let ext = &lower[dot..];
            if ext == ".pfb" || ext == ".pfa" {
                let base = &path[..dot];
                let afm = format!("{base}.afm");
                if std::path::Path::new(&afm).exists() && face.attach_file(&afm) != 0 {
                    let pfm = format!("{base}.pfm");
                    if std::path::Path::new(&pfm).exists() {
                        face.attach_file(&pfm);
                    }
                }
            }
        }
        for enc in [encoding::UNICODE, encoding::APPLE_ROMAN, encoding::LATIN_2, encoding::SJIS, encoding::BIG5] {
            if face.select_charmap(enc) == 0 {
                break;
            }
        }
        *self.face.borrow_mut() = Some(face);
        let size = self.rd(|s| s.size);
        if size != 0 && !self.set_size(size) {
            return false;
        }
        {
            let face_ref = self.face.borrow();
            let face = face_ref.as_ref().unwrap();
            if let Some(n) = &face.family_name {
                self.upd(|s| s.name = n.clone());
            }
            let new_val = Self::style_flags_of(face) | (self.rd(|s| s.style) & 0x3c);
            self.upd(|s| s.style = new_val);
            let new_val = ((face.face_flags >> 2) & 1) + 1;
            self.upd(|s| s.font_type = new_val);
        }
        let (sx, sy) = (self.rd(|s| s.scale_x), self.rd(|s| s.scale_y));
        if !(sx == 1.0 && sy == 1.0) {
            let m =
                Matrix { xx: (sx * 65536.0).trunc_sat::<i32>(), xy: 0, yx: 0, yy: (sy * 65536.0).trunc_sat::<i32>() };
            self.face.borrow_mut().as_mut().unwrap().set_transform(Some(m), None);
        }
        let dg = self.face.borrow().as_ref().unwrap().get_char_index(self.rd(|s| s.default_char));
        self.upd(|s| s.default_glyph = dg);
        self.upd(|s| s.initialized = true);
        if self.renderer.borrow().is_none() {
            let r: Rc<dyn FontRenderer> = BufferFontRenderer::new();
            framework::refcount::add_ref(&*r); // Adds a reference when the font is initialised.
            *self.renderer.borrow_mut() = Some(r);
        }
        self.build_antialiasing_lookup_array();
        true
    }

    /// Shutdown: the renderer goes, the glyph caches are cleared, the current palette is dropped and the palette list emptied, then the face is closed.
    fn shutdown(&self) -> bool {
        if !self.rd(|s| s.initialized) {
            return true;
        }
        self.set_renderer(None);
        self.clear_caches();
        *self.current_palette.borrow_mut() = None;
        self.palettes.borrow_mut().clear();
        *self.face.borrow_mut() = None;
        self.upd(|s| s.initialized = false);
        true
    }

    fn get_name(&self) -> String {
        self.rd(|s| s.name.clone())
    }
    fn get_style(&self) -> u32 {
        self.rd(|s| s.style)
    }
    fn has_style(&self, s: u32) -> bool {
        (self.rd(|s| s.style) & s) == s
    }
    /// `SetStyle`: only the underline/strikeout and higher bits (0x3c).
    fn set_style(&self, s: u32, on: bool) {
        let v = s & 0x3c;
        if on {
            self.upd(|s| s.style |= v);
        } else {
            self.upd(|s| s.style &= !v);
        }
    }
    fn get_type(&self) -> u32 {
        self.rd(|s| s.font_type)
    }
    fn get_size(&self) -> u32 {
        self.rd(|s| s.size)
    }

    /// `SetSize`: refused once a glyph is cached; up to 2048 pixels. The
    /// cell height is the box from the font's bbox (yMax, and yMin when it
    /// reaches a pixel below the baseline) minus one; a Type 1 box (16.16
    /// in this `FreeType`) is converted in place first.
    fn set_size(&self, size: u32) -> bool {
        if size == 0 || !self.caches[0].borrow().glyphs.is_empty() || !self.caches[1].borrow().glyphs.is_empty() {
            return false;
        }
        let clamped_size = size.min(2048);
        self.upd(|s| s.size = clamped_size);
        let mut face_ref = self.face.borrow_mut();
        let Some(face) = face_ref.as_mut() else { return true };
        let e = face.set_pixel_sizes(clamped_size, clamped_size);
        let mut ymax = face.bbox.y_max;
        if ymax >= 65537 {
            face.bbox.x_min /= 65536;
            face.bbox.y_min /= 65536;
            face.bbox.x_max /= 65536;
            face.bbox.y_max /= 65536;
            ymax = face.bbox.y_max;
        }
        let ys = face.size.y_scale;
        let top = mul_fix(ymax, ys);
        let bottom = mul_fix(face.bbox.y_min, ys);
        let gap = mul_fix(i32::from(face.height) - i32::from(face.ascender) - i32::from(face.descender), ys);
        let new_val = gap / 64;
        self.upd(|s| s.line_gap = new_val);
        let new_val = mul_fix(ymax, ys) / 64;
        self.upd(|s| s.above_baseline = new_val);
        let cell_box_height = (top - if bottom < -63 { bottom } else { 0 }) / 64;
        let new_val = if cell_box_height - 1 != 0 { (cell_box_height - 1).cast_unsigned() } else { 1 };
        self.upd(|s| s.cell_height = new_val);
        e == 0
    }

    fn get_font_color(&self) -> u32 {
        self.rd(|s| s.font_color)
    }
    fn get_font_background_color(&self) -> u32 {
        self.rd(|s| s.background_color)
    }
    fn set_font_color(&self, color: u32, background: u32) {
        self.upd(|s| s.font_color = color);
        self.upd(|s| s.background_color = background);
    }
    fn get_antialiasing(&self) -> u32 {
        self.rd(|s| s.antialiasing)
    }
    /// `SetAntialiasing`: 0 is ignored.
    fn set_antialiasing(&self, mode: u32) {
        if mode != 0 {
            self.upd(|s| s.antialiasing = mode);
        }
    }
    fn get_antialiasing_gamma_correction(&self) -> f32 {
        self.rd(|s| s.gamma)
    }
    fn set_antialiasing_gamma_correction(&self, gamma: f32) {
        let v = if 0.0 > gamma { 0.0 } else { gamma };
        let v = if 10.0 < v { 10.0 } else { v };
        if self.rd(|s| s.gamma) == v {
            return;
        }
        self.upd(|s| s.gamma = v);
        self.build_antialiasing_lookup_array();
    }
    fn get_antialiasing_sharpness(&self) -> f32 {
        self.rd(|s| s.sharpness)
    }
    fn set_antialiasing_sharpness(&self, sharpness: f32) {
        let v = if -1.0 > sharpness { -1.0 } else { sharpness };
        let v = if 1.0 < v { 1.0 } else { v };
        if v == self.rd(|s| s.sharpness) {
            return;
        }
        self.upd(|s| s.sharpness = v);
        self.build_antialiasing_lookup_array();
    }
    fn get_file_path(&self) -> String {
        self.rd(|s| s.file_path.clone())
    }
    fn set_file_path(&self, path: &str) {
        self.upd(|s| s.file_path = path.to_string());
    }
    fn get_code_page(&self) -> i32 {
        self.rd(|s| s.code_page)
    }
    fn set_code_page(&self, cp: i32) -> bool {
        self.upd(|s| s.code_page = cp);
        true
    }

    /// `IsCodePageAvailable`: the font has glyphs for the code page's
    /// sample characters (8 and 16 are always available).
    fn is_code_page_available(&self, cp: i32) -> bool {
        let Some(samples) = code_page_samples(cp) else { return true };
        let face_ref = self.face.borrow();
        let Some(face) = face_ref.as_ref() else { return samples.is_empty() };
        samples.iter().all(|&c| face.get_char_index(c) != 0)
    }

    /// `IsCharEncodingAvailable`: selects the encoding's charmap and then
    /// the Unicode one again (a face without Unicode keeps the other).
    fn is_char_encoding_available(&self, enc: i32) -> bool {
        let mut face_ref = self.face.borrow_mut();
        let Some(face) = face_ref.as_mut() else { return false };
        let tag = if (enc - 1).cast_unsigned() <= 11 { ENCODINGS[(enc - 1).wrap::<usize>()] } else { 0 };
        let ok = face.select_charmap(tag) == 0;
        face.select_charmap(encoding::UNICODE);
        ok
    }

    /// `IsCharAvailable`: every unit of the converted (and substituted) text
    /// has a glyph in the face's charmap.
    fn is_char_available(&self, text_in: &[u8], len: u32) -> bool {
        if len == 0 {
            return true;
        }
        let (u, n) = self.text_as_unicode(Text::Bytes(text_in), len, 0, false);
        let face_ref = self.face.borrow();
        let Some(face) = face_ref.as_ref() else { return n == 0 };
        (0..n as usize).all(|i| face.get_char_index(u32::from(self.unit(u, i))) != 0)
    }

    /// `PreloadChars`: `GetCharData` of every unit of the converted text.
    fn preload_chars(&self, text_in: &[u8], len: u32) -> bool {
        let ok = self.rd(|s| s.initialized);
        if len == 0 || !ok {
            return ok;
        }
        let (u, n) = self.text_as_unicode(Text::Bytes(text_in), len, 0, false);
        for i in 0..n as usize {
            self.get_char_data(u32::from(self.unit(u, i)));
        }
        ok
    }

    fn get_scaling(&self) -> (f32, f32) {
        (self.rd(|s| s.scale_x), self.rd(|s| s.scale_y))
    }
    /// `SetScaling`: clears the caches and installs the FT transform.
    fn set_scaling(&self, x: f32, y: f32) {
        let clamp = |v: f32| {
            let v = if 0.01 > v { 0.01 } else { v };
            if 1000.0 < v { 1000.0 } else { v }
        };
        let (x, y) = (clamp(x), clamp(y));
        if x == self.rd(|s| s.scale_x) && y == self.rd(|s| s.scale_y) {
            return;
        }
        self.upd(|s| s.scale_x = x);
        self.upd(|s| s.scale_y = y);
        self.clear_caches();
        if let Some(face) = self.face.borrow_mut().as_mut() {
            let m = Matrix { xx: (x * 65536.0).trunc_sat::<i32>(), xy: 0, yx: 0, yy: (65536.0 * y).trunc_sat::<i32>() };
            face.set_transform(Some(m), None);
        }
    }
    fn get_advance_scaling(&self) -> (f32, f32) {
        (self.rd(|s| s.advance_scale), 1.0)
    }
    fn set_advance_scaling(&self, x: f32, _y: f32) {
        let v = if 0.1 > x { 0.1 } else { x };
        let v = if 10.0 < v { 10.0 } else { v };
        if self.rd(|s| s.advance_scale) == v {
            return;
        }
        self.upd(|s| s.advance_scale = v);
        self.clear_caches();
    }
    fn get_spacing_adjustment(&self) -> (i32, i32) {
        (self.rd(|s| s.spacing_x), self.rd(|s| s.spacing_y))
    }
    fn set_spacing_adjustment(&self, x: i32, y: i32) {
        self.upd(|s| s.spacing_x = x);
        self.upd(|s| s.spacing_y = y);
    }
    fn get_line_height(&self) -> i32 {
        self.rd(|s| s.cell_height).cast_signed() + self.rd(|s| s.spacing_y)
    }
    fn char_width(&self, text_in: &[u8], len: u32) -> i32 {
        if !self.rd(|s| s.initialized) {
            return 0;
        }
        let c = self.first_code(Text::Bytes(text_in), len);
        self.get_char_data(c).map_or(0, |g| g.right - g.left)
    }
    fn char_height(&self, _text: &[u8], _len: u32) -> i32 {
        self.rd(|s| s.cell_height).cast_signed()
    }
    fn get_size_above_baseline(&self) -> i32 {
        self.rd(|s| s.above_baseline) + self.rd(|s| s.spacing_y)
    }
    fn get_size_below_baseline(&self) -> i32 {
        self.get_line_height() - self.get_size_above_baseline()
    }
    fn get_advance_width(&self, text_in: &[u8], len: u32) -> i32 {
        self.advance_width_impl(Text::Bytes(text_in), len)
    }

    fn calculate_words_to_fit_in_width(
        &self,
        text_in: &[u8],
        len: u32,
        width: u32,
        out_width: Option<&mut u32>,
        mode: u32,
    ) -> u32 {
        self.words_to_fit_impl(Text::Bytes(text_in), len, width, out_width, mode)
    }

    fn calculate_chars_to_fit_in_width(
        &self,
        text_in: &[u8],
        len: u32,
        width: u32,
        out_width: Option<&mut u32>,
    ) -> u32 {
        self.chars_to_fit_impl(Text::Bytes(text_in), len, width, out_width)
    }

    fn calculate_number_of_lines(&self, text_in: &[u8], len: u32, width: u32) -> u32 {
        self.number_of_lines_impl(Text::Bytes(text_in), len, width)
    }

    fn calculate_width_of_lines(&self, text_in: &[u8], len: u32, height: u32) -> u32 {
        self.width_of_lines_impl(Text::Bytes(text_in), len, height)
    }

    /// CalculateTextArea(text, len, rect, `multi_line`, `fit_width)`: without
    /// `multi_line` the one-line size; with it and `fit_width` the height
    /// `CalculateNumberOfLines` gives at the rectangle's width; with only
    /// `multi_line` the width `CalculateWidthOfLines` gives for its height.
    /// The machine code returns whatever its last store left in eax: the
    /// new bottom, or the new right in the last case. (A null text, which
    /// a slice cannot be, takes the `len == 0` branch in the original.)
    fn calculate_text_area(&self, text_in: &[u8], len: u32, rect: &mut Rect, multi_line: bool, fit_width: bool) -> u32 {
        let t = Text::Bytes(text_in);
        if len == 0 {
            rect.right = rect.left;
        } else if !multi_line {
            rect.right = rect.left.wrapping_add(self.string_width_impl(t, len).cast_signed());
        } else if !fit_width {
            let h = rect.bottom.wrapping_sub(rect.top).cast_unsigned();
            rect.right = (self.width_of_lines_impl(t, len, h).cast_signed()).wrapping_add(rect.left);
            return rect.right.cast_unsigned();
        } else {
            let lh = self.get_line_height();
            let lines = self.number_of_lines_impl(t, len, rect.right.wrapping_sub(rect.left).cast_unsigned());
            rect.bottom = (lines.cast_signed()).wrapping_mul(lh).wrapping_add(rect.top);
            return rect.bottom.cast_unsigned();
        }
        rect.bottom = self.get_line_height().wrapping_add(rect.top);
        rect.bottom.cast_unsigned()
    }

    /// CalculateTextArea(text, len, rect, `min_width`, `max_width`,
    /// `max_height)`: a rectangle at the rectangle's top left for the text,
    /// one line when it is narrower than `min_width` (or than `max_width`
    /// when it is not narrower than twice `min_width`), else two lines when
    /// that fits under `max_width` and `max_height`, else the fewest lines
    /// from width / `max_width` + 1 that fit. -1 for either width means 12
    /// and 32 times the width of 'a' (twice the minimum when that is
    /// larger); `max_height` is at least a line. A line break in the text
    /// skips to the many-lines search with a width of 1. False (and an
    /// empty rectangle) when nothing fits. A maximum width of 0 (given, or
    /// from a 0 `CharWidth`) or a line height of 0 makes the original trap
    /// in `idivl` (SIGFPE); here the quotient is 0.
    ///
    /// The scan for line breaks steps through the text with
    /// `ConvertCharToUnicode` over the whole length each time, and in bytes
    /// even in code page 16 (so it only sees the first half of UTF-16
    /// text); a character it cannot convert (an invalid UTF-8 sequence,
    /// a code page `ConvertStringEncoding` does not convert) counts 0 units,
    /// and the original then loops for ever, as this port does.
    fn calculate_text_area_bounded(
        &self,
        text_in: &[u8],
        len: u32,
        rect: &mut Rect,
        min_width: i32,
        max_width: i32,
        max_height: i32,
    ) -> bool {
        let t = Text::Bytes(text_in);
        let lh = self.get_line_height();
        let max_h = if lh >= max_height { lh } else { max_height };
        let (min_w, max_w) = if min_width != -1 && max_width != -1 {
            (min_width, max_width)
        } else {
            // CharWidth(&'a', 1) on a one-byte stack local; code page 16
            // reads a unit, whose high byte is the low byte of the max
            // height local stored right above it (-0x35 / -0x34).
            let cw = self.char_width(&[b'a', max_h.trunc::<u8>()], 1);
            let min_w = if min_width == -1 { cw.wrapping_mul(12) } else { min_width };
            let mx = if max_width == -1 { cw.wrapping_shl(5) } else { max_width };
            (min_w, if mx > min_w { mx } else { min_w.wrapping_mul(2) })
        };
        let mut newline = false;
        if len != 0 {
            let mut p = 0u32;
            while p < len {
                let (c, n) = self.convert_char_to_unicode(Text::Bytes(text_in.get(p as usize..).unwrap_or(&[])), len);
                if c == 10 {
                    newline = true;
                    break;
                }
                p = p.wrapping_add(n.unwrap_or(0));
            }
        }
        let set = |rect: &mut Rect, w: i32, h: i32| {
            rect.right = rect.left.wrapping_add(w);
            rect.bottom = rect.top.wrapping_add(h);
        };
        let sw = if newline { 1 } else { self.string_width_impl(t, len).cast_signed() };
        if !newline {
            if sw < min_w {
                set(rect, sw, lh);
                return true;
            }
            if sw < min_w.wrapping_mul(2) {
                let two = lh.wrapping_mul(2);
                let w2 = self.width_of_lines_impl(t, len, two.cast_unsigned());
                if two <= max_h && w2 < max_w.cast_unsigned() {
                    set(rect, w2.cast_signed(), two);
                    return true;
                }
            }
            if sw < max_w {
                set(rect, sw, lh);
                return true;
            }
        }
        let mut k = idiv(sw, max_w).wrapping_add(1);
        let max_lines = idiv(max_h, lh);
        let mut h = lh.wrapping_mul(k);
        while k < max_lines {
            let w = self.width_of_lines_impl(t, len, h.cast_unsigned());
            if h <= max_h && w < max_w.cast_unsigned() && w != 0 {
                set(rect, w.cast_signed(), h);
                return true;
            }
            k += 1;
            h = h.wrapping_add(lh);
        }
        set(rect, 0, 0);
        false
    }

    /// `TextArea`: (0, 0, `GetStringWidth`, `CharHeight`); returns the width
    /// (what eax holds at the end).
    fn text_area(&self, text_in: &[u8], len: u32, rect: &mut Rect) -> u32 {
        let h = self.char_height(&[], 0);
        *rect = Rect::new(0, 0, 0, h);
        rect.right = self.string_width_impl(Text::Bytes(text_in), len).cast_signed();
        rect.right.cast_unsigned()
    }

    fn get_string_width(&self, text_in: &[u8], len: u32) -> u32 {
        self.string_width_impl(Text::Bytes(text_in), len)
    }

    fn get_string_visible_width(&self, text_in: &[u8], len: u32) -> (u32, u32) {
        self.string_visible_width_impl(Text::Bytes(text_in), len)
    }

    /// FormatForEllipsis(text, ellipsis, rect, skip): unless `skip`, cuts
    /// `text` (bytes, `CalculateCharsToFitInWidth`) when it is wider than the
    /// rectangle so that it fits with `ellipsis` after it, drops the spaces
    /// before the cut and appends `ellipsis`; when the ellipsis alone does
    /// not fit, `text` is emptied and nothing appended. Returns the
    /// original length.
    fn format_for_ellipsis(&self, text_io: &mut Vec<u8>, ellipsis: &[u8], rect: &Rect, skip: bool) -> u32 {
        let len = text_io.len().trunc::<u32>();
        if skip {
            return len;
        }
        let w = rect.right.wrapping_sub(rect.left);
        if self.chars_to_fit_impl(Text::Bytes(text_io), len, w.cast_unsigned(), None) >= len {
            return len;
        }
        let ew = self.string_width_impl(Text::Bytes(ellipsis), ellipsis.len().trunc::<u32>()).cast_signed();
        let room = w.wrapping_sub(ew);
        if room <= 0 {
            text_io.clear();
            return len;
        }
        let fit = self.chars_to_fit_impl(Text::Bytes(text_io), len, room.cast_unsigned(), None);
        text_io.resize(fit as usize, 0);
        while text_io.last() == Some(&b' ') {
            text_io.pop();
        }
        text_io.extend_from_slice(ellipsis);
        len
    }

    fn draw_text_line(
        &self,
        surface: Option<FontSurface<'_>>,
        x: i32,
        y: i32,
        text_in: &[u8],
        len: u32,
        color: u32,
        background: u32,
        clip: Option<&Rect>,
        pos: Option<&mut (i32, i32)>,
    ) -> bool {
        self.draw_text_line_impl(surface, x, y, Text::Bytes(text_in), len, color, background, clip, pos)
    }

    /// DrawTextParagraph(surface, rect, text, len, align, color,
    /// background, clip, pos): `DrawTextLine` line after line
    /// (`CalculateWordsToFitInWidth` mode 2 at the rectangle's width,
    /// without the line breaks a line ends in) from the rectangle's top
    /// while lines start above its bottom; `align` 0 left, 1 centered
    /// (half the width minus half the line, rounding toward zero), 2
    /// right, other values keep the previous x. `pos`, when given, is the
    /// first line's x, and gets the end of the last line drawn (or the
    /// start of the last line when nothing was drawn on it).
    ///
    /// The Mac build first looks for "2003 Electronic Arts" (strstr, up to
    /// the first 0 byte) and overwrites it with "2014 Electronic Arts" in
    /// the caller's buffer; then a rectangle top of 2 starts at y 0. The
    /// text is borrowed here, so the patch is applied to a copy that is
    /// drawn and the caller's bytes keep "2003": every call draws as the
    /// original's first draw of that buffer does. A caller that keeps its
    /// text and draws it again (WinText's caption) uses
    /// [`Font::draw_text_paragraph_in_place`], whose later draws find
    /// "2014" and start at the rectangle's top, as in the game. When no
    /// line starts (an empty rectangle or no text left), the original
    /// stores two uninitialized locals into `pos`; here `pos` is left
    /// alone.
    fn draw_text_paragraph(
        &self,
        surface: Option<FontSurface<'_>>,
        rect: &Rect,
        text_in: &[u8],
        len: u32,
        align: i32,
        color: u32,
        background: u32,
        clip: Option<&Rect>,
        pos: Option<&mut (i32, i32)>,
    ) -> bool {
        let found = copyright_notice(text_in);
        let patched: Cow<'_, [u8]> = match found {
            Some(i) => {
                let mut v = text_in.to_vec();
                v[i..i + COPYRIGHT_OLD.len()].copy_from_slice(COPYRIGHT_NEW);
                Cow::Owned(v)
            }
            None => Cow::Borrowed(text_in),
        };
        self.paragraph(surface, rect, &patched, found.is_some(), len, align, color, background, clip, pos)
    }

    fn get_renderer(&self) -> Option<Rc<dyn FontRenderer>> {
        self.renderer.borrow().clone()
    }

    /// `SetRenderer`: `AddRef` + Init of the new one, Shutdown + Release of the
    /// old one.
    fn set_renderer(&self, r: Option<Rc<dyn FontRenderer>>) {
        let same = match (&*self.renderer.borrow(), &r) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(n) = &r {
            framework::refcount::add_ref(&**n); // Adds a reference when the renderer is set.
            n.init(self);
        }
        let old = self.renderer.borrow_mut().take();
        if let Some(o) = old {
            o.shutdown(self);
            framework::refcount::release(&*o); // Releases the renderer being replaced when the renderer is set.
        }
        *self.renderer.borrow_mut() = r;
    }

    fn lock_surface_for_font_use(&self, surface: FontSurface<'_>) -> bool {
        if self.rd(|s| s.draw_nesting) == 0
            && let Some(r) = self.renderer.borrow().clone()
        {
            r.draw_begin(self, surface, self.mode_for_renderer(self.rd(|s| s.antialiasing)));
        }
        self.upd(|s| s.draw_nesting += 1);
        true
    }

    fn unlock_surface_for_font_use(&self, surface: FontSurface<'_>) -> bool {
        if self.rd(|s| s.draw_nesting) == 1
            && let Some(r) = self.renderer.borrow().clone()
        {
            r.draw_end(self, surface, self.mode_for_renderer(self.rd(|s| s.antialiasing)));
        }
        self.upd(|s| s.draw_nesting -= 1);
        true
    }
}

impl Font {
    /// `DrawTextParagraph` after its copyright step: `found` says whether the
    /// notice was in the text (a rectangle top of 2 then starts at y 0).
    #[allow(clippy::too_many_arguments)]
    fn paragraph(
        &self,
        surface: Option<FontSurface<'_>>,
        rect: &Rect,
        patched: &[u8],
        found: bool,
        len: u32,
        align: i32,
        color: u32,
        background: u32,
        clip: Option<&Rect>,
        pos: Option<&mut (i32, i32)>,
    ) -> bool {
        let ok = self.rd(|s| s.initialized);
        if len == 0 || !ok {
            return ok;
        }
        let (u, n) = self.text_as_unicode(Text::Bytes(patched), len, 0, false);
        let saved = self.rd(|s| s.code_page);
        self.upd(|s| s.code_page = CP_UTF16);
        let renderer = self.renderer.borrow().clone();
        let mode = self.mode_for_renderer(self.rd(|s| s.antialiasing));
        let mut began = false;
        if let (Some(s), Some(r)) = (surface, renderer.as_ref())
            && self.rd(|s| s.draw_nesting) == 0
        {
            if !r.draw_begin(self, s, mode) {
                self.upd(|s| s.code_page = saved);
                return false;
            }
            self.upd(|s| s.draw_nesting += 1);
            began = true;
        }
        let mut x = rect.left;
        let mut y = if found && rect.top == 2 { 0 } else { rect.top };
        let lh = self.get_line_height();
        let width = rect.right.wrapping_sub(rect.left);
        if width > 0 {
            if let Some(p) = pos.as_deref()
                && p.0 != rect.left
            {
                x = p.0;
            }
            let mut last: Option<(i32, i32)> = None;
            if y < rect.bottom {
                let half = (width.cast_unsigned() >> 1).cast_signed();
                let mut at = 0u32;
                let mut rest = n;
                loop {
                    if at >= n {
                        break;
                    }
                    let here = self.advance_text(u, at);
                    let k = self.words_to_fit_impl(here, rest, width.cast_unsigned(), None, 2);
                    match align {
                        0 => x = rect.left,
                        1 => {
                            x = rect
                                .left
                                .wrapping_add(half)
                                .wrapping_sub(self.string_width_impl(here, k).cast_signed() / 2);
                        }
                        2 => x = rect.right.wrapping_sub(self.string_width_impl(here, k).cast_signed()),
                        _ => {}
                    }
                    let mut line_pos = (x, y);
                    if let Some(s) = surface {
                        let mut m = k;
                        if (k.cast_signed()) > 0 {
                            while m > 0 && matches!(self.unit(here, m as usize - 1), 10 | 13) {
                                m -= 1;
                            }
                        }
                        if m != 0 {
                            let p = if pos.is_some() { Some(&mut line_pos) } else { None };
                            self.draw_text_line_impl(Some(s), x, y, here, m, color, background, clip, p);
                        }
                    }
                    if pos.is_some() {
                        last = Some(line_pos);
                    }
                    at = at.wrapping_add(k);
                    rest = rest.wrapping_sub(k);
                    y = y.wrapping_add(lh);
                    if y >= rect.bottom {
                        break;
                    }
                }
            }
            if let (Some(p), Some(l)) = (pos, last) {
                *p = l;
            }
        }
        if began {
            if let (Some(s), Some(r)) = (surface, renderer.as_ref()) {
                r.draw_end(self, s, mode);
            }
            self.upd(|s| s.draw_nesting -= 1);
        }
        self.upd(|s| s.code_page = saved);
        true
    }

    /// `DrawTextParagraph` on text the caller keeps, treating its `const void*` as in-place: "2003 Electronic Arts" (up to the first 0 byte) becomes "2014 Electronic Arts" in the caller's bytes, so the next draw of the same buffer no longer finds it and starts at the rectangle's top.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_paragraph_in_place(
        &self,
        surface: Option<FontSurface<'_>>,
        rect: &Rect,
        text: &mut [u8],
        len: u32,
        align: i32,
        color: u32,
        background: u32,
        clip: Option<&Rect>,
        pos: Option<&mut (i32, i32)>,
    ) -> bool {
        let found = copyright_notice(text);
        if let Some(i) = found {
            text[i..i + COPYRIGHT_OLD.len()].copy_from_slice(COPYRIGHT_NEW);
        }
        self.paragraph(surface, rect, text, found.is_some(), len, align, color, background, clip, pos)
    }
}

/// The notice the Mac build updates in `DrawTextParagraph`.
const COPYRIGHT_OLD: &[u8] = b"2003 Electronic Arts";
const COPYRIGHT_NEW: &[u8] = b"2014 Electronic Arts";

/// strstr(text, "2003 Electronic Arts") up to the first 0 byte.
fn copyright_notice(text: &[u8]) -> Option<usize> {
    let nul = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    text[..nul].windows(COPYRIGHT_OLD.len()).position(|w| w == COPYRIGHT_OLD)
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_and_sync() {
        fn ss<T: Send + Sync>() {}
        ss::<FontState>();
    }

    #[test]
    fn default_state_has_the_constructor_defaults() {
        let s = FontState::new();
        assert_eq!((s.size, s.cell_height, s.antialiasing, s.palette_mode), (16, 16, 1, 2));
        assert_eq!((s.gamma, s.scale_x, s.default_char), (1.25, 1.0, 32));
        assert!(!s.initialized && s.file_path.is_empty() && s.name.is_empty());
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let font = Font::new();
        font.set_file_path("a.ttf");
        assert_eq!(font.get_file_path(), "a.ttf");
        font.set_style(0xc, true);
        font.set_style(0x4, false);
        assert_eq!(font.get_style() & 0x3c, 0x8);
        assert_eq!(font.count_op(framework::refcount::Op::AddRef), 1);
        assert_eq!(font.count_op(framework::refcount::Op::AddRef), 2);
        assert_eq!(font.count_op(framework::refcount::Op::Get), 2);
    }
}
