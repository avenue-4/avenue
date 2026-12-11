//! `Font`: FontSysImpl, Font, the `FreeType` stream for the game's .mxf
//! font files and BufferFontRenderer.
//!
//! Glyphs come from [`ft`], a port of the `FreeType` the game links (a
//! 2.0.4/2.0.5 snapshot built with 32-bit longs and no hinting), which
//! reproduces the game's glyph bitmaps bit for bit.
//!
//! The game's set-up (`Application`: default antialiasing 3; its UI fonts are
//! FontAcquire("Arta", 0, 12, 2, true), which picks "Arta (Italic).mxf")
//! and a line of text into an ARGB8888 buffer. Text is in the font's code
//! page, 8 (UTF-8) for fonts made by FontSysImpl (the only code page the
//! game gives a font, see [`text`]); `y` is the top of the line, the
//! baseline is `get_size_above_baseline()` below it.
//!
//! The text layout methods (word wrap, text areas, ellipsis, paragraphs),
//! the Thai glyph substitution and rendering mode 2 are in [`gzfont`]; the
//! `XGlobal` helpers they use in [`text`]. Rendering mode 2 needs `GS()`
//! ([`GraphicSystemColors`]) and the Thai substitution `LM()`
//! ([`LanguageManagerInterface`]).
//!
//! ```no_run
//! use graphic::font::{FontInterface, FontSurface, FontSysImpl, DEFAULT_COLOR};
//! use graphic::{ct, BufferColorType, BufferInterface, PixelBuffer};
//!
//! let sys = FontSysImpl::new();
//! sys.init();
//! sys.set_default_font_antialiasing(3);
//! sys.add_all_fonts_from_directory("…/Contents/GameData/Fonts/");
//! let font = sys.font_acquire_by_name("Arta", 0, 12, 2, true).unwrap();
//! let buffer = PixelBuffer::new();
//! buffer.init(200, 20, BufferColorType::of(ct::ARGB8888));
//! let text = "Population: 1.024".as_bytes();
//! font.draw_text_line(
//!     Some(FontSurface::Buffer(&*buffer)), 2, 2, text, text.len() as u32,
//!     0xFFFFFFFF, DEFAULT_COLOR, None, None,
//! );
//! sys.font_release(&font);
//! ```

use std::rc::Rc;

use framework::Object;
use framework::math::Rect;

use crate::buffer::BufferInterface;

pub mod fontsys;
pub mod ft;
pub mod gzfont;
pub mod renderer;
pub mod stream;
pub mod text;

pub use fontsys::FontSysImpl;
pub use gzfont::Font;
pub use renderer::BufferFontRenderer;

/// COM identifiers of the module.
pub mod ids {
    /// `cFontCOMDirector::GetDirectorID`.
    pub const DIRECTOR_FONT: u32 = 1520700371;
    /// cFontCOMDirector ctor: AddCls(543635808, `CreateFontSys`).
    pub const CLSID_GZFONTSYS: u32 = 543635808;
    /// cFontCOMDirector ctor: AddCls(446956716, `CreateFontA`).
    pub const CLSID_GZFONT: u32 = 446956716;
    /// cFontCOMDirector ctor: AddCls(147694347, `CreateBufferFontRenderer`).
    pub const CLSID_GZBUFFERFONTRENDERER: u32 = 147694347;
    /// Interface ID for the font interface, `FontInterface`.
    pub const IID_IGZFONT: u32 = 275200352;
    /// Interface ID for the font renderer interface, `FontRenderer`. This is also the ID the app requests from the draw font renderer it creates.
    pub const IID_IGZFONTRENDERER: u32 = 2_830_903_925; // -1464063371 as a signed value
    /// Interface ID for the font system service interface, `FontSysInterface`.
    pub const IID_IGZFONTSYS: u32 = 6764896;
    /// Interface ID for the base `SystemServiceInterface` interface that the font system service exposes.
    pub const IID_IGZSYSTEMSERVICE: u32 = 679458455;
    /// FontSysImpl ctor: serviceID = 543635808.
    pub const SERVICE_GZFONTSYS: u32 = 543635808;
    /// Service priority of the font system service.
    pub const PRIORITY_GZFONTSYS: i32 = 900000;
}

/// Style bits for a font, as reported by its style flags.
pub mod style {
    pub const BOLD: u32 = 1;
    pub const ITALIC: u32 = 2;
    /// Drawn into the glyph cache by `CopyGlyphToSourceData`.
    pub const UNDERLINE: u32 = 4;
    pub const STRIKEOUT: u32 = 8;
}

/// Rendering modes for the font renderer. The font's antialiasing setting selects the mode, and any value outside 1..=3 renders as mode 1.
pub mod rendering_mode {
    /// 1-bit glyphs: pixels with coverage >= 128 get the color.
    pub const MONOCHROME: u32 = 1;
    /// Anti-aliased glyphs are colored by looking up their coverage byte in the 128-entry color table set up by the palette. A coverage of 0 leaves the pixel unchanged.
    pub const PALETTE: u32 = 2;
    /// Anti-aliased glyphs blended over the target.
    pub const BLENDED: u32 = 3;
}

/// Sentinel color value meaning "use the font's own color". For the background in mode 2, it means derive the background color.
pub const DEFAULT_COLOR: u32 = 0x0800_0000;

/// The `void* surface` of FontInterface and FontRenderer: a BufferInterface for
/// BufferFontRenderer; other renderers (DrawFontRenderer) take any
/// COM object (`Other`, held by its `Rc`: the interface lookup takes it) and the interface lookup it.
#[derive(Clone, Copy)]
pub enum FontSurface<'a> {
    Buffer(&'a dyn BufferInterface),
    Other(&'a std::rc::Rc<dyn Object>),
}

/// Glyph placement record: where a glyph is drawn and where its coverage bytes sit in the font's glyph cache. It occupies 40 bytes.
#[derive(Clone, Copy, Debug)]
pub struct GlyphInfo<'a> {
    /// Destination rectangle on the surface.
    pub dest: Rect,
    /// The glyph's first pixel in the cache; rows are `stride` apart.
    pub pixels: &'a [u8],
    pub stride: u32,
    pub width: u32,
    pub height: u32,
    pub char_code: u32,
}

/// FontRenderer: vtable order of BufferFontRenderer /
/// DrawFontRenderer (the interface lookup and the reference count, Init, Shutdown,
/// `DrawBegin`, `DrawEnd`, `DrawChars`). `PrepChar` and
/// `SetGlyphCacheDimensionsHint` exist only in DrawFontRenderer (slots
/// 10 and 11 after its destructors); they are here with no-op defaults so
/// that renderer can be driven through this trait.
pub trait FontRenderer: Object {
    fn init(&self, font: &dyn FontInterface) -> bool;
    fn shutdown(&self, font: &dyn FontInterface) -> bool;
    fn draw_begin(&self, font: &dyn FontInterface, surface: FontSurface<'_>, mode: u32) -> bool;
    fn draw_end(&self, font: &dyn FontInterface, surface: FontSurface<'_>, mode: u32) -> bool;
    /// `colors` is the font color (modes 1 and 3) or the 128-entry palette
    /// (mode 2).
    fn draw_chars(
        &self,
        font: &dyn FontInterface,
        surface: FontSurface<'_>,
        glyphs: &[GlyphInfo<'_>],
        mode: u32,
        colors: &[u32],
        clip: Option<&Rect>,
    ) -> bool;
    fn prep_char(&self, _char_code: u32, _pixels: &[u8], _rect: &Rect, _stride: u32) -> bool {
        true
    }
    fn set_glyph_cache_dimensions_hint(&self, _width: u32, _height: u32) {}
}
framework::interface_id!(dyn FontRenderer = ids::IID_IGZFONTRENDERER);

/// Word-wrap mode that controls what happens when not even the first word fits the available width.
pub mod word_wrap {
    /// Nothing fits (0).
    pub const NONE: u32 = 0;
    /// The words up to the first space or line break, however wide (1).
    pub const FIRST_WORD: u32 = 1;
    /// As many characters as fit, Thai clusters whole, at least one (2;
    /// what `CalculateNumberOfLines` and `DrawTextParagraph` use).
    pub const BREAK_WORD: u32 = 2;
}

/// The language manager that the font code reaches through the service locator.
/// Only `get_current_language` is used here, and it decides whether the Thai glyph substitution
/// runs.
/// Register an implementation with [`crate::services::register`] under
/// `framework::language::LANGUAGE_SERVICE_ID` as `Rc<dyn LanguageManagerInterface>`; without one the
/// language is English.
pub trait LanguageManagerInterface {
    fn get_current_language(&self) -> u32;
}

/// Palette setup uses two color conversions from the graphic system: native value to RGB, and RGB to native value. The Rust trait has no failure return, so a failed conversion leaves the outputs untouched.
/// The graphic system implements these through its screen buffer. The font first looks for an `Rc<dyn GraphicSystemColors>` registered under the graphic system's service ID, then falls back to the `Rc<GraphicSystemImpl>` that the director registers.
pub trait GraphicSystemColors {
    fn convert_native_value_to_rgb(&self, value: u32) -> Option<(u8, u8, u8)>;
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> Option<u32>;
}

/// FontInterface (vtable of Font, slots 3..=56). Text arguments are the
/// original `const void* text, unsigned length` pairs: raw bytes in the
/// font's code page, `len` counting code page units (u16 units, little
/// endian, for code page 16; see [`text::utf16_bytes`]). Where the
/// original reads past `len` (see [`gzfont`]) it reads on into the slice;
/// past the slice, 0.
pub trait FontInterface: Object {
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
    fn get_name(&self) -> String;
    fn get_style(&self) -> u32;
    /// GetStyle(int): every bit of `style` set.
    fn has_style(&self, style: u32) -> bool;
    fn set_style(&self, style: u32, on: bool);
    fn get_type(&self) -> u32;
    fn get_size(&self) -> u32;
    fn set_size(&self, size: u32) -> bool;
    fn get_font_color(&self) -> u32;
    fn get_font_background_color(&self) -> u32;
    fn set_font_color(&self, color: u32, background: u32);
    fn get_antialiasing(&self) -> u32;
    fn set_antialiasing(&self, mode: u32);
    fn get_antialiasing_gamma_correction(&self) -> f32;
    fn set_antialiasing_gamma_correction(&self, gamma: f32);
    fn get_antialiasing_sharpness(&self) -> f32;
    fn set_antialiasing_sharpness(&self, sharpness: f32);
    fn get_file_path(&self) -> String;
    fn set_file_path(&self, path: &str);
    fn get_code_page(&self) -> i32;
    fn set_code_page(&self, code_page: i32) -> bool;
    fn is_code_page_available(&self, code_page: i32) -> bool;
    fn is_char_encoding_available(&self, encoding: i32) -> bool;
    fn is_char_available(&self, text: &[u8], len: u32) -> bool;
    fn preload_chars(&self, text: &[u8], len: u32) -> bool;
    fn get_scaling(&self) -> (f32, f32);
    fn set_scaling(&self, x: f32, y: f32);
    fn get_advance_scaling(&self) -> (f32, f32);
    fn set_advance_scaling(&self, x: f32, y: f32);
    fn get_spacing_adjustment(&self) -> (i32, i32);
    fn set_spacing_adjustment(&self, x: i32, y: i32);
    fn get_line_height(&self) -> i32;
    fn char_width(&self, text: &[u8], len: u32) -> i32;
    fn char_height(&self, text: &[u8], len: u32) -> i32;
    fn get_size_above_baseline(&self) -> i32;
    fn get_size_below_baseline(&self) -> i32;
    fn get_advance_width(&self, text: &[u8], len: u32) -> i32;
    /// CalculateWordsToFitInWidth(text, len, width, unsigned* outWidth,
    /// WordWrapMode): the units of the words that fit (see
    /// [`word_wrap`]); `out_width` gets their width.
    fn calculate_words_to_fit_in_width(
        &self,
        text: &[u8],
        len: u32,
        width: u32,
        out_width: Option<&mut u32>,
        mode: u32,
    ) -> u32;
    /// CalculateCharsToFitInWidth(text, len, width, unsigned* outWidth).
    fn calculate_chars_to_fit_in_width(&self, text: &[u8], len: u32, width: u32, out_width: Option<&mut u32>) -> u32;
    /// CalculateNumberOfLines(text, len, width).
    fn calculate_number_of_lines(&self, text: &[u8], len: u32, width: u32) -> u32;
    /// CalculateWidthOfLines(text, len, height).
    fn calculate_width_of_lines(&self, text: &[u8], len: u32, height: u32) -> u32;
    /// CalculateTextArea(text, len, IntRect&, bool, bool).
    fn calculate_text_area(&self, text: &[u8], len: u32, rect: &mut Rect, multi_line: bool, fit_width: bool) -> u32;
    /// CalculateTextArea(text, len, IntRect&, int, int, int).
    fn calculate_text_area_bounded(
        &self,
        text: &[u8],
        len: u32,
        rect: &mut Rect,
        min_width: i32,
        max_width: i32,
        max_height: i32,
    ) -> bool;
    /// TextArea(text, len, IntRect&).
    fn text_area(&self, text: &[u8], len: u32, rect: &mut Rect) -> u32;
    fn get_string_width(&self, text: &[u8], len: u32) -> u32;
    /// `GetStringVisibleWidth`: (width, length without trailing spaces).
    fn get_string_visible_width(&self, text: &[u8], len: u32) -> (u32, u32);
    /// FormatForEllipsis(StringInterface& text, const StringInterface& ellipsis,
    /// const IntRect&, bool skip).
    fn format_for_ellipsis(&self, text: &mut Vec<u8>, ellipsis: &[u8], rect: &Rect, skip: bool) -> u32;
    /// DrawTextLine(surface, x, y, text, len, color, background, clip,
    /// pos): `pos`, when given, is both the start position and where the
    /// pen ends.
    #[allow(clippy::too_many_arguments)]
    fn draw_text_line(
        &self,
        surface: Option<FontSurface<'_>>,
        x: i32,
        y: i32,
        text: &[u8],
        len: u32,
        color: u32,
        background: u32,
        clip: Option<&Rect>,
        pos: Option<&mut (i32, i32)>,
    ) -> bool;
    /// DrawTextParagraph(surface, const IntRect&, text, len, align, color,
    /// background, clip, pos).
    #[allow(clippy::too_many_arguments)]
    fn draw_text_paragraph(
        &self,
        surface: Option<FontSurface<'_>>,
        rect: &Rect,
        text: &[u8],
        len: u32,
        align: i32,
        color: u32,
        background: u32,
        clip: Option<&Rect>,
        pos: Option<&mut (i32, i32)>,
    ) -> bool;
    fn get_renderer(&self) -> Option<Rc<dyn FontRenderer>>;
    fn set_renderer(&self, renderer: Option<Rc<dyn FontRenderer>>);
    fn lock_surface_for_font_use(&self, surface: FontSurface<'_>) -> bool;
    fn unlock_surface_for_font_use(&self, surface: FontSurface<'_>) -> bool;
    /// HD UI (not in the original): the port's Font behind this
    /// interface, for the HD font paths of DrawFontRenderer (its
    /// settings and glyph layout); None for any other implementation. No
    /// COM call, so recording fakes see nothing.
    fn as_gz_font(&self) -> Option<&gzfont::Font> {
        None
    }
}
framework::interface_id!(dyn FontInterface = ids::IID_IGZFONT);
