//! Font renderer that draws text through a draw context.
//!
//! # How the host installs it
//! At startup, if the framework offers a draw system service, the host creates a renderer through the component factory, sets it as the default font renderer, and then releases its own reference. Every font the font system creates receives this default renderer before it is initialised, so all fonts share one object. It is the only instance of this class that gets created; the class itself is registered by the draw COM director.
//!
//! # The surface
//! The surface given to fonts and the renderer is the buffer the caller draws into, used as a generic COM unknown. `DrawBegin` asks it for a draw-context-as-buffer interface, takes that context with `LockContext`, and tries to `Lock` the context's target:
//! * the lock fails: the context's engine renders into memory the CPU cannot reach. This is the screen's active draw buffer, whose context uses the `SimGL` engine. Text is drawn through the context: glyphs are cached in a texture page and blitted from it (see below). The context stays locked until `DrawEnd` unlocks it.
//! * the lock succeeds (a software engine, such as a private buffer), or the surface is no draw-context buffer at all: everything goes to a buffer font renderer created by the constructor, using the same surface. Glyph and clip rectangles are offset by the context's origin (`GetOrigin`), which is 0 for plain buffers.
//!
//! In Rust the surface is [`FontSurface::Buffer`] (the interface query is a downcast to [`DrawContextAsBuffer`]) or [`FontSurface::Other`] holding a [`DrawContextAsBuffer`] itself. Any other `Other` is not a buffer and goes to the buffer renderer, which refuses it.
//!
//! # Texture pages
//! One 256×256 buffer (`SetGlyphCacheDimensionsHint` changes the size) in ARGB4444, created by the first `DrawBegin` that takes the context path. Glyphs are packed in rows from the top left. A texel is white with the top bits of the glyph's coverage as alpha, using a 256-entry table built for the page's colour type. When a glyph does not fit below the last row, the whole page is reused: the cursor returns to (0, 0) and the cached positions of all fonts are forgotten. Positions are kept per font and character code.
//!
//! The renderer state holds a reference count, the texture page, the packing cursor and current row height, the per-font glyph position maps, the map node of the font of the last `DrawBegin`, the texel table, the buffer renderer, the last context used on the context path, a flag saying whether the buffer renderer draws, and the origin for the buffer renderer.
//!
//! `DrawChars` sets the colour (the font colour, a native screen value converted to RGB and made opaque), pushes transform and state, clips, switches to alpha blending (mode 2) with blt modulation, and blits each glyph from the page with `Blt` in batches of at most 64. A batch takes the glyphs already in the page. When it finds none, the next batch also creates missing glyphs, and when that finds none either, the next batch may reuse the page (`draw_through_context` has the exact order). The rendering mode plays no part on this path, since monochrome glyphs have coverage 0 or 255. In mode 2 the colour is the first palette entry, the background, because `colors[0]` is used whatever the mode.
//!
//! # HD UI
//! An extension approved by the project owner. On a scaled [`DrawContextAsBuffer`] (see [`DrawContextAsBuffer::init_scaled`]), text keeps the font's logical layout and metrics, while its glyphs are rendered at the font's size times the scale. The renderer keeps, per font and scale, a second font of the same file, style and settings at that size (the "HD font"). On the buffer path, every glyph of the line the font hands over is replaced by the HD font's glyph of the same character, placed where the HD font's `DrawTextLine` would put that character when called at the doubled (scaled) pen position and line top. The buffer renderer then draws them into the physical buffer the wrapper holds, with the origin and clip scaled. On the context path (a target the CPU cannot reach, such as the `SimGL` screen) with a context at a scale above 1, the HD font's glyphs are cached in the page under the HD font and blitted with the context in physical pixels, so they are copied, not stretched. At scale 1 none of this runs.

use framework::collections::HashMap;
use std::cell::RefCell;
use std::rc::Rc;

use framework::Object;
use framework::math::Rect;

use crate::buffer::{BufferInterface, PixelBuffer};
use crate::color_type::{BufferColorType, ct};
use crate::draw::context::scale_rect;
use crate::draw::interfaces::{DrawContextAsBufferInterface, DrawContextInterface};
use crate::font::{BufferFontRenderer, Font, FontInterface, FontRenderer, FontSurface, GlyphInfo};
use crate::simgl::graphic_system::GraphicSystemImpl;
use crate::surface::BufferSurfaceDesc;
use framework::cast::*;

/// Lock flags for writes to the texture page, used by `CreateCachedGlyphImg`.
pub const PAGE_LOCK_FLAGS: u32 = 0x8040;

/// The texture page format `CreateTexturePages` asks for: {7, 16}, ARGB4444.
pub const PAGE_COLOR_TYPE: BufferColorType = BufferColorType::new(ct::ARGB4444, 16);

/// The default page size (constructor).
pub const DEFAULT_PAGE_SIZE: (u32, u32) = (256, 256);

/// Glyphs blitted per batch (`DrawChars`' two local arrays of 64).
const BATCH: usize = 64;

/// `d_100a28060`, `d_100a28080`, `d_100a280a0`: alpha, blue (and red) and green
/// bits of color types 4..=9, read by `CreateTexturePages`.
const ALPHA_BITS: [u32; 6] = [0, 0, 1, 4, 8, 8];
const BLUE_BITS: [u32; 6] = [5, 5, 5, 4, 8, 8];
const GREEN_BITS: [u32; 6] = [5, 6, 5, 4, 8, 8];

/// The coverage → texel table of `CreateTexturePages` for a page of
/// `color_type` (other types count as 8 bits per channel): every channel
/// set, and the alpha bits taken from the top of the coverage, as the
/// vector loop computes it:
/// `(((i & (256 - (256 >> a))) * (0xffffffff / (2^a - 1))) >> (32 - a - g - 2b)) & alphaMask) + white`
/// in 32-bit arithmetic. For ARGB4444 the alpha nibble is `i >> 4`.
///
/// Color types without alpha (4 and 5) divide by zero in the original; the
/// page is always created as ARGB4444, so they never get here, and their
/// table is left without alpha.
pub fn texel_table(color_type: u32) -> [u32; 256] {
    let k = color_type.wrapping_sub(4);
    let (a, b, g) =
        if k <= 5 { (ALPHA_BITS[k as usize], BLUE_BITS[k as usize], GREEN_BITS[k as usize]) } else { (8, 8, 8) };
    let gb = g + b;
    let alpha_shift = gb + b;
    // The shifts are 64-bit in the machine code; the results are used as
    // 32-bit values.
    let blue_and_red = ((1u64 << b).trunc::<u32>()).wrapping_add((((1u64 << b) - 1) << gb).trunc::<u32>());
    let white = ((((1u64 << g) - 1) << b).trunc::<u32>()).wrapping_add(blue_and_red).wrapping_sub(1);
    let alpha_mask = (((1u64 << a) - 1) << alpha_shift).trunc::<u32>();
    let shift = 32u32.wrapping_sub(a).wrapping_sub(alpha_shift);
    let alpha_max = i64::from((1u32 << a).wrapping_sub(1).cast_signed()).cast_unsigned();
    let mult = (0xffff_ffffu64.checked_div(alpha_max).unwrap_or(0)).trunc::<u32>();
    let keep = 0x100u32 - (0x100u32 >> a);
    let mut t = [0u32; 256];
    for (i, e) in t.iter_mut().enumerate() {
        let v = (i.trunc::<u32>() & keep).wrapping_mul(mult);
        let v = if shift > 31 { 0 } else { v >> shift };
        *e = (v & alpha_mask).wrapping_add(white);
    }
    t
}

/// The original keys its caches by the FontInterface pointer.
fn font_key(font: &dyn FontInterface) -> usize {
    std::ptr::from_ref::<dyn FontInterface>(font).cast::<()>() as usize
}

/// `surface->the interface lookup (DrawContextAsBufferInterface)`; the reference it
/// takes (the original's AutoRefCount) goes when the `Rc` is dropped.
fn query_draw_context_buffer(surface: FontSurface<'_>) -> Option<Rc<dyn DrawContextAsBufferInterface>> {
    match surface {
        FontSurface::Buffer(b) => b.as_draw_context_buffer(),
        FontSurface::Other(o) => framework::concrete_slot::role_of::<dyn DrawContextAsBufferInterface, _>(o),
    }
}

/// The surface as the buffer renderer gets it: the original passes the same
/// pointer, which that renderer uses as a BufferInterface (here: the object's
/// BufferInterface face, when it has one), and calls `f` with it.
fn with_buffer_surface<R>(surface: FontSurface<'_>, f: impl FnOnce(FontSurface<'_>) -> R) -> R {
    match surface {
        FontSurface::Other(o) => match framework::concrete_slot::role_of::<dyn BufferInterface, _>(o) {
            Some(b) => f(FontSurface::Buffer(&*b)),
            None => f(surface),
        },
        buffer @ FontSurface::Buffer(_) => f(buffer),
    }
}

/// HD UI: the physical buffer behind a scaled DrawContextAsBuffer
/// surface and its scale; None for every other surface (scale 1).
fn hd_surface(surface: FontSurface<'_>) -> Option<(Rc<dyn BufferInterface>, u32)> {
    let ab = query_draw_context_buffer(surface)?;
    let s = ab.scale();
    if s <= 1 {
        return None;
    }
    Some((ab.buffer()?, s))
}

/// HD UI: what an HD font is made from; a font whose settings changed gets
/// a new one.
#[derive(Clone, PartialEq, Debug)]
struct HdSettings {
    path: String,
    size: u32,
    style: u32,
    antialiasing: u32,
    code_page: i32,
    scaling: (f32, f32),
    advance_scaling: (f32, f32),
    spacing: (i32, i32),
    gamma: f32,
    sharpness: f32,
}

impl HdSettings {
    fn of(f: &Font) -> HdSettings {
        HdSettings {
            path: f.get_file_path(),
            size: f.get_size(),
            style: f.get_style(),
            antialiasing: f.get_antialiasing(),
            code_page: f.get_code_page(),
            scaling: f.get_scaling(),
            advance_scaling: f.get_advance_scaling(),
            spacing: f.get_spacing_adjustment(),
            gamma: f.get_antialiasing_gamma_correction(),
            sharpness: f.get_antialiasing_sharpness(),
        }
    }

    /// The HD font: a font set up the same way the font system's acquire sets up a font (file, size, style, code page, antialiasing, then init), at the size times `scale`. It carries the font's gamma, sharpness and scalings, and its spacing adjustment times `scale`. It is only asked for glyphs, never drawn with.
    fn make(&self, scale: u32) -> Option<Rc<Font>> {
        let f = Font::new();
        framework::refcount::add_ref(&*f); // Adds a reference to the font, matching what the font system's acquire does.
        f.set_file_path(&self.path);
        f.set_size(self.size.wrapping_mul(scale));
        f.set_style(self.style, true);
        f.set_code_page(self.code_page);
        f.set_antialiasing(self.antialiasing);
        f.set_antialiasing_gamma_correction(self.gamma);
        f.set_antialiasing_sharpness(self.sharpness);
        f.set_scaling(self.scaling.0, self.scaling.1);
        f.set_advance_scaling(self.advance_scaling.0, self.advance_scaling.1);
        let s = scale.cast_signed();
        f.set_spacing_adjustment(self.spacing.0.wrapping_mul(s), self.spacing.1.wrapping_mul(s));
        f.init().then_some(f)
    }
}

/// HD UI: the font's glyphs as `hd` (the same font at `scale` times the
/// size) draws them, handed to `draw`. Each glyph of `glyphs` (which
/// `layout`'s `DrawTextLine` made: its destination is the pen x plus the
/// glyph's x offset, and the line top plus the spacing and the glyph's y
/// offset) becomes `hd`'s glyph of the same character at the pen and line
/// top times `scale`, placed by `hd`'s own offsets and spacing. Characters
/// `hd` draws empty are left out, as `DrawTextLine` leaves them out.
fn hd_glyphs<R>(
    layout: &Font,
    hd: &Font,
    scale: u32,
    glyphs: &[GlyphInfo<'_>],
    draw: impl FnOnce(&[GlyphInfo<'_>]) -> R,
) -> R {
    let s = scale.cast_signed();
    let (_, layout_spacing) = layout.get_spacing_adjustment();
    let (_, hd_spacing) = hd.get_spacing_adjustment();
    // Every HD glyph in the cache first: rendering one may move the bitmap.
    let placed: Vec<_> = glyphs
        .iter()
        .filter_map(|g| {
            let lg = layout.get_char_data(g.char_code)?;
            let hg = hd.get_char_data(g.char_code)?;
            let pen = g.dest.left.wrapping_sub(i32::from(lg.x_offset));
            let top = g.dest.top.wrapping_sub(layout_spacing).wrapping_sub(i32::from(lg.y_offset));
            Some((g.char_code, pen.wrapping_mul(s), top.wrapping_mul(s), hg))
        })
        .collect();
    let cache = hd.cache();
    let out: Vec<GlyphInfo<'_>> = placed
        .iter()
        .filter_map(|&(code, x, y, hg)| {
            let (w, h) = (hg.right - hg.left, hg.bottom - hg.top);
            if w == 0 || h == 0 {
                return None;
            }
            let left = x.wrapping_add(i32::from(hg.x_offset));
            let top = hd_spacing.wrapping_add(i32::from(hg.y_offset)).wrapping_add(y);
            Some(GlyphInfo {
                dest: Rect::new(left, top, left.wrapping_add(w), top.wrapping_add(h)),
                pixels: cache.glyph_pixels(&hg),
                stride: cache.stride(),
                width: w.cast_unsigned(),
                height: h.cast_unsigned(),
                char_code: code,
            })
        })
        .collect();
    draw(&out)
}

/// `ConvertNativeValueToRGB` on the graphic system asks the screen buffer and returns true whenever one exists. It yields 0, 0, 0 when there is no graphic system (the call would crash through the null graphic system in `DrawChars`), when there is no screen buffer, or when the screen buffer's colour type is outside 4..=9. In the last two cases the buffer writes nothing, and `DrawChars` would go on with uninitialised r, g, b bytes.
fn native_value_to_rgb(native: u32) -> (u8, u8, u8) {
    crate::services::get::<Rc<GraphicSystemImpl>>(crate::ids::SERVICE_GZGRAPHICSYSTEM)
        .and_then(|gs| gs.screen_buffer())
        .and_then(|sb| sb.convert_native_value_to_rgb(native))
        .unwrap_or((0, 0, 0))
}

fn moved(r: &Rect, (x, y): (i32, i32)) -> Rect {
    Rect::new(r.left.wrapping_add(x), r.top.wrapping_add(y), r.right.wrapping_add(x), r.bottom.wrapping_add(y))
}

/// Per font, the page position of each cached character.
type GlyphPositions = HashMap<usize, HashMap<u32, (i32, i32)>>;
/// Per font and scale, the HD font and the settings it was made with.
type HdFontCache = HashMap<(usize, u32), (HdSettings, Rc<Font>)>;

/// Plain-data scalar state of the font renderer.
#[derive(Clone, Copy, Debug)]
struct FontRendererState {
    /// Texture page size.
    page_size: (u32, u32),
    /// Packing cursor in the page.
    cursor: (i32, i32),
    /// Height of the current glyph row.
    row_height: i32,
    /// The font whose positions `DrawChars` looks glyphs up in.
    current_font: Option<usize>,
    /// The buffer renderer draws this time.
    use_buffer_renderer: bool,
    /// Origin of the buffer renderer.
    origin: (i32, i32),
}

impl Default for FontRendererState {
    fn default() -> Self {
        Self {
            page_size: DEFAULT_PAGE_SIZE,
            cursor: (0, 0),
            row_height: 0,
            current_font: None,
            use_buffer_renderer: false,
            origin: (0, 0),
        }
    }
}

const _: fn() = || {
    fn s<T: Send + Sync>() {}
    s::<FontRendererState>()
};

/// DrawFontRenderer.
pub struct DrawFontRenderer {
    /// Plain-data scalar state.
    st: RefCell<FontRendererState>,
    /// 0x18
    page: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// 0x30: per font, the page position of each cached character.
    glyph_images: RefCell<GlyphPositions>,
    /// 0x60
    texels: RefCell<[u32; 256]>,
    /// 0x460
    buffer_renderer: Option<Rc<dyn FontRenderer>>,
    /// 0x468
    context: RefCell<Option<Rc<dyn DrawContextInterface>>>,
    /// HD UI (not in the original): per font (key as the caches) and
    /// scale, the HD font and the settings it was made with.
    hd_fonts: RefCell<HdFontCache>,
}

impl DrawFontRenderer {
    /// `COM_CreateDrawFontRenderer` / the constructor: 256×256 pages,
    /// no page yet, and a BufferFontRenderer from
    /// COM()->CreateInstance(147694347, FontRenderer) (one reference).
    /// The texel table is only read once a page exists, and the page's
    /// creation fills it (the original leaves the bytes `new` gave).
    pub fn new() -> Rc<DrawFontRenderer> {
        let buffer_renderer: Rc<dyn FontRenderer> = BufferFontRenderer::new();
        framework::refcount::add_ref(&*buffer_renderer); // Takes a reference to the buffer renderer, as the constructor does.
        Rc::new(DrawFontRenderer {
            st: RefCell::new(FontRendererState::default()),
            page: RefCell::new(None),
            glyph_images: RefCell::new(HashMap::default()),
            texels: RefCell::new([0; 256]),
            buffer_renderer: Some(buffer_renderer),
            context: RefCell::new(None),
            hd_fonts: RefCell::new(HashMap::default()),
        })
    }

    /// HD UI: the HD font of `font` at `scale` (made on first use and
    /// again when the font's settings changed); None when `font` is no
    /// Font or the HD font cannot be initialized.
    pub fn hd_font(&self, font: &dyn FontInterface, scale: u32) -> Option<Rc<Font>> {
        let layout = font.as_gz_font()?;
        let key = (font_key(font), scale);
        let settings = HdSettings::of(layout);
        if let Some((have, f)) = self.hd_fonts.borrow().get(&key)
            && *have == settings
        {
            return Some(f.clone());
        }
        let f = settings.make(scale)?;
        self.hd_fonts.borrow_mut().insert(key, (settings, f.clone()));
        Some(f)
    }

    /// HD UI: `DrawChars` on the buffer path for a surface at `scale`: the
    /// HD font's glyphs (`hd_glyphs`), moved by the origin and clipped by
    /// the clip, both scaled, drawn by the buffer renderer into the
    /// physical buffer. Without an HD font nothing is drawn (true, as a
    /// `DrawChars` without glyphs).
    #[allow(clippy::too_many_arguments)]
    fn draw_chars_hd(
        &self,
        font: &dyn FontInterface,
        physical: &Rc<dyn BufferInterface>,
        scale: u32,
        glyphs: &[GlyphInfo<'_>],
        mode: u32,
        colors: &[u32],
        clip: Option<&Rect>,
    ) -> bool {
        let (Some(layout), Some(hd)) = (font.as_gz_font(), self.hd_font(font, scale)) else { return true };
        let (ox, oy) = self.st.borrow().origin;
        let s = scale.cast_signed();
        let origin = (ox.wrapping_mul(s), oy.wrapping_mul(s));
        let clip = clip.map(|c| moved(&scale_rect(c, scale), origin));
        hd_glyphs(layout, &hd, scale, glyphs, |hd_glyphs| {
            let moved_glyphs: Vec<GlyphInfo<'_>> =
                hd_glyphs.iter().map(|g| GlyphInfo { dest: moved(&g.dest, origin), ..*g }).collect();
            self.buffer_renderer.as_ref().is_some_and(|r| {
                r.draw_chars(font, FontSurface::Buffer(physical.as_ref()), &moved_glyphs, mode, colors, clip.as_ref())
            })
        })
    }

    /// The texture page (None before the first context-path `DrawBegin`).
    pub fn page(&self) -> Option<Rc<dyn BufferInterface>> {
        self.page.borrow().clone()
    }

    /// The page size `SetGlyphCacheDimensionsHint` set.
    pub fn page_size(&self) -> (u32, u32) {
        self.st.borrow().page_size
    }

    /// Where the next glyph goes in the page and the current row height.
    pub fn cursor(&self) -> ((i32, i32), i32) {
        (self.st.borrow().cursor, self.st.borrow().row_height)
    }

    /// The page position of `char_code` for `font`, if cached.
    pub fn cached_position(&self, font: &dyn FontInterface, char_code: u32) -> Option<(i32, i32)> {
        self.glyph_images.borrow().get(&font_key(font))?.get(&char_code).copied()
    }

    /// The draw context of the last `DrawBegin` that drew through one.
    pub fn context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        self.context.borrow().clone()
    }

    /// The font `DrawChars` looks glyphs up in (its address, the key of the
    /// caches): the font of the last context-path `DrawBegin` or glyph
    /// creation; none after `DrawEnd`.
    pub fn current_font(&self) -> Option<usize> {
        self.st.borrow().current_font
    }

    /// The coverage → texel table the last page creation built.
    pub fn texels(&self) -> [u32; 256] {
        *self.texels.borrow()
    }

    /// `CreateTexturePages`: releases the page and makes a new one with
    /// COM()->CreateInstance(PixelBuffer -999238875, BufferInterface), then
    /// [`DrawFontRenderer::install_page`]. (`CreateInstance` of PixelBuffer
    /// cannot fail here; when it does in the original, the table is kept,
    /// the page stays null and the page is emptied all the same.)
    fn create_texture_pages(&self) {
        let old = self.page.borrow_mut().take();
        if let Some(old) = old {
            framework::refcount::release(&*old); // Releases the previous texture page when a new one replaces it.
        }
        self.install_page(PixelBuffer::new());
    }

    /// The rest of `CreateTexturePages` once `CreateInstance` gave `page` (with
    /// its one reference): Init with the page size in ARGB4444 (whatever it
    /// answers), the texel table for the color type the page then reports,
    /// and an empty page: cursor and row height 0, every font's positions
    /// forgotten.
    fn install_page(&self, page: Rc<dyn BufferInterface>) {
        framework::refcount::add_ref(&*page); // Takes a reference to the newly created texture page.
        let (w, h) = self.st.borrow().page_size;
        page.init(w, h, PAGE_COLOR_TYPE);
        *self.texels.borrow_mut() = texel_table(page.get_color_type().color_type);
        *self.page.borrow_mut() = Some(page);
        self.st.borrow_mut().cursor = (0, 0);
        self.st.borrow_mut().row_height = 0;
        self.glyph_images.borrow_mut().clear();
    }

    /// CreateCachedGlyphImg(font, glyph, allowReset): finds the glyph a place
    /// in the page, records it for `font`, and writes its texels.
    ///
    /// The glyph goes at the cursor when it fits there (the row height
    /// becomes the larger of the two); otherwise the cursor moves to the
    /// start of the next row (x 0, y + row height — kept even when the
    /// glyph then does not fit either) and, if the glyph does not fit below
    /// the page either, the call fails unless `allow_reset`, which empties
    /// the page (cursor (0, 0), every font's positions forgotten) and puts
    /// it at (0, 0) whatever its size. A glyph on a new row starts the row
    /// height at its own. The position recorded is the one found, unless
    /// the font already had one for that character (then that one is
    /// returned, while the texels still go to the new place). The texels
    /// are written under Lock(0x8040), 8, 16, 24 or 32 bits per pixel, and
    /// the cursor moves right by the glyph width; when the lock fails
    /// nothing is written and the cursor stays.
    ///
    /// The original writes past the page when a glyph is larger than the
    /// page (and reads past the glyph data for an inconsistent stride);
    /// here writes outside the page's pixels and reads outside the glyph
    /// slice are skipped (reads as 0).
    fn create_cached_glyph_img(
        &self,
        font: &dyn FontInterface,
        glyph: &GlyphInfo<'_>,
        allow_reset: bool,
    ) -> Option<(i32, i32)> {
        // The original calls through the page without a null check; there
        // is always one after the context-path DrawBegin.
        let page = self.page.borrow().clone()?;
        let w = glyph.width.cast_signed();
        let h = glyph.height.cast_signed();
        let page_w = page.width().cast_signed();
        let page_h = page.height().cast_signed();
        let (x, y) = self.st.borrow().cursor;

        let row_height = if x.wrapping_add(w) <= page_w && y.wrapping_add(h) <= page_h {
            let current = self.st.borrow().row_height;
            if current < h { h } else { current }
        } else {
            let next_row = y.wrapping_add(self.st.borrow().row_height);
            self.st.borrow_mut().cursor = (0, next_row);
            if next_row.wrapping_add(h) > page_h {
                if !allow_reset {
                    return None;
                }
                self.st.borrow_mut().cursor = (0, 0);
                self.st.borrow_mut().row_height = 0;
                self.glyph_images.borrow_mut().clear();
            }
            h
        };
        self.st.borrow_mut().row_height = row_height;
        let place = self.st.borrow().cursor;
        let key = font_key(font);
        let value = *self.glyph_images.borrow_mut().entry(key).or_default().entry(glyph.char_code).or_insert(place);
        // f58 = find(font): the entry may be new.
        self.st.borrow_mut().current_font = Some(key);
        if !page.lock(PAGE_LOCK_FLAGS) {
            return Some(value);
        }
        let bits = page.get_color_surface_bits();
        let stride = i64::from(page.get_color_surface_stride().cast_unsigned());
        let bytes_per_pixel = i64::from(page.get_bytes_per_pixel().cast_signed());
        let (x, y) = self.st.borrow().cursor;
        let kind = page.get_bits_per_pixel().wrapping_sub(8).rotate_right(3);
        if kind <= 3 && !bits.is_null() {
            let size = (stride * i64::from(page.height())).max(0);
            let texels = self.texels.borrow();
            let pixel_bytes = i64::from(kind) + 1;
            let mut row_start = i64::from(y) * stride + i64::from(x) * bytes_per_pixel;
            for row in 0..h.max(0).wrap::<usize>() {
                let src_row = row * glyph.stride as usize;
                for col in 0..w.max(0).wrap::<usize>() {
                    let coverage = glyph.pixels.get(src_row + col).copied().unwrap_or(0);
                    let texel = texels[coverage as usize].to_le_bytes();
                    let at = row_start + col.wrap::<i64>() * pixel_bytes;
                    if at < 0 || at + pixel_bytes > size {
                        continue;
                    }
                    // SAFETY: `at .. at + pixel_bytes` lies inside the
                    // page's stride * height bytes.
                    let dst = unsafe { bits.add(at.wrap::<usize>()) };
                    // SAFETY: as above for the `pixel_bytes` copied; `bits` is non-null and `texel` is a local array, so the
                    // ranges cannot overlap.
                    unsafe { std::ptr::copy_nonoverlapping(texel.as_ptr(), dst, pixel_bytes.wrap::<usize>()) };
                }
                row_start += stride;
            }
        }
        self.st.borrow_mut().cursor = (x.wrapping_add(w), y);
        page.unlock(PAGE_LOCK_FLAGS);
        Some(value)
    }

    /// `DrawChars` on the context path (see the module documentation); the batch loop:
    /// * a sweep walks the glyphs still to draw and takes each one whose position is cached for the current font or, in a creating sweep, one that `CreateCachedGlyphImg` manages to place. A taken glyph leaves the list, and the walk then skips the glyph after it (the iterator returned by `erase` is advanced past it). The skipped glyph stays for a later sweep. A sweep ends at the end of the list or after 64 glyphs.
    /// * a sweep that took glyphs blits them in order. The next sweep only takes cached glyphs again and may not reset the page.
    /// * a sweep that took none makes the next one a creating sweep. If it already was one, the next may also reset the page. Taking a glyph withdraws that permission.
    ///
    /// Without a current font (font A holds the surface with `LockSurfaceForFontUse`, font B draws a whole line and B's `DrawEnd` clears it, then A draws), the lookup would dereference a null map node and crash. Here nothing is found until a creating sweep. For the first glyph, `CreateCachedGlyphImg` hands back the position A's map still has, and the glyph is blitted from there. The texels are written again at the cursor, which advances, and A becomes the current font again, so A's other glyphs are found where they were.
    fn draw_through_context(
        &self,
        font: &dyn FontInterface,
        glyphs: &[GlyphInfo<'_>],
        colors: &[u32],
        clip: Option<&Rect>,
    ) -> bool {
        let Some(ctx) = self.context.borrow().clone() else { return true };
        if let Some(r) = self.draw_through_context_hd(&ctx, font, glyphs, colors, clip) {
            return r;
        }
        self.draw_through_context_at(&ctx, font, glyphs, colors, clip)
    }

    /// HD UI: the context path on a context drawing at a scale above 1 (a
    /// `SimGL` screen): the HD font's glyphs (`hd_glyphs`, in physical
    /// pixels), cached in the page under the HD font and blitted with the
    /// context working in physical pixels, so each glyph is copied, not
    /// stretched. The logical font stays the current font afterwards. None
    /// at scale 1, for a font that is no Font or without an HD font
    /// (the logical glyphs are then stretched by the context).
    fn draw_through_context_hd(
        &self,
        ctx: &Rc<dyn DrawContextInterface>,
        font: &dyn FontInterface,
        glyphs: &[GlyphInfo<'_>],
        colors: &[u32],
        clip: Option<&Rect>,
    ) -> Option<bool> {
        let gz = ctx.as_gz_draw_context()?;
        let scale = gz.scale();
        if scale <= 1 {
            return None;
        }
        let layout = font.as_gz_font()?;
        let hd = self.hd_font(font, scale)?;
        let layout_key = self.st.borrow().current_font;
        self.glyph_images.borrow_mut().entry(font_key(&*hd)).or_default();
        self.st.borrow_mut().current_font = Some(font_key(&*hd));
        let clip = clip.map(|c| scale_rect(c, scale));
        let r = hd_glyphs(layout, &hd, scale, glyphs, |hd_glyphs| {
            gz.with_physical_pixels(|| self.draw_through_context_at(ctx, &*hd, hd_glyphs, colors, clip.as_ref()))
        });
        self.st.borrow_mut().current_font = layout_key;
        Some(r)
    }

    /// The context path of `DrawChars` proper.
    fn draw_through_context_at(
        &self,
        ctx: &Rc<dyn DrawContextInterface>,
        font: &dyn FontInterface,
        glyphs: &[GlyphInfo<'_>],
        colors: &[u32],
        clip: Option<&Rect>,
    ) -> bool {
        let ctx = ctx.clone();
        // The original calls through the context and the page without a
        // null check; both exist after every context-path DrawBegin.
        let Some(page) = self.page() else { return true };
        let (r, g, b) = native_value_to_rgb(colors.first().copied().unwrap_or(0));
        ctx.set_color(0xff00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b));
        ctx.push_transform();
        if let Some(c) = clip {
            ctx.clip(c);
        }
        ctx.push_state();
        ctx.set_alpha_blend(2);
        ctx.set_blt_modulate(true);
        let mut remaining: Vec<usize> = (0..glyphs.len()).collect();
        let mut creating = false;
        let mut allow_reset = false;
        while !remaining.is_empty() {
            let mut batch: Vec<(usize, (i32, i32))> = Vec::with_capacity(BATCH);
            let mut i = 0;
            while i < remaining.len() {
                let index = remaining[i];
                let glyph = &glyphs[index];
                let current = self.st.borrow().current_font;
                let cached = current
                    .and_then(|k| self.glyph_images.borrow().get(&k).and_then(|m| m.get(&glyph.char_code).copied()));
                let place = match cached {
                    Some(p) => Some(p),
                    None if creating => self.create_cached_glyph_img(font, glyph, allow_reset),
                    None => None,
                };
                if let Some(p) = place {
                    batch.push((index, p));
                    remaining.remove(i);
                    allow_reset = false;
                    if i >= remaining.len() {
                        break;
                    }
                }
                if batch.len() >= BATCH {
                    break;
                }
                i += 1;
            }
            if batch.is_empty() {
                if creating {
                    allow_reset = true;
                } else {
                    creating = true;
                }
                continue;
            }
            for &(index, (x, y)) in &batch {
                let d = glyphs[index].dest;
                let src = Rect::new(
                    x,
                    y,
                    d.right.wrapping_add(x).wrapping_sub(d.left),
                    d.bottom.wrapping_add(y).wrapping_sub(d.top),
                );
                ctx.blt(&page, &src, &d);
            }
            creating = false;
            allow_reset = false;
        }
        ctx.set_alpha_blend(0);
        ctx.set_blt_modulate(false);
        ctx.pop_state();
        ctx.pop_transform();
        true
    }
}

impl Object for DrawFontRenderer {
    // Interfaces answered by the query: the generic unknown interface and the font renderer interface.
    framework::interfaces! { DrawFontRenderer {
        dyn Object,
        dyn FontRenderer,
    } }
}

impl Drop for DrawFontRenderer {
    /// ~DrawFontRenderer: releases the context, the buffer renderer and
    /// (after the caches) the page.
    fn drop(&mut self) {
        if let Some(c) = self.context.get_mut().take() {
            framework::refcount::release(&*c); // Releases the reference taken while answering the interface query.
        }
        if let Some(r) = self.buffer_renderer.take() {
            framework::refcount::release(&*r); // Releases the reference taken while answering the interface query.
        }
        self.glyph_images.get_mut().clear();
        if let Some(p) = self.page.get_mut().take() {
            framework::refcount::release(&*p); // Releases the reference taken while answering the interface query.
        }
    }
}

impl FontRenderer for DrawFontRenderer {
    /// Init: nothing to do.
    fn init(&self, _font: &dyn FontInterface) -> bool {
        true
    }

    /// Shutdown: forgets the font's cached positions (the texels stay in
    /// the page). HD UI: and its HD fonts.
    fn shutdown(&self, font: &dyn FontInterface) -> bool {
        let key = font_key(font);
        self.glyph_images.borrow_mut().remove(&key);
        // order-free: a pure predicate; dropping the cached HD fonts has no output
        self.hd_fonts.borrow_mut().retain(|&(k, _), _| k != key);
        true
    }

    /// `DrawBegin`: picks the path for the surface (see the module
    /// documentation). On the context path the context is kept (`AddRef`,
    /// the previous one released), the page is created if there is none and
    /// the font gets an (empty) entry, which becomes the one `DrawChars` looks
    /// glyphs up in; the result is true. Otherwise the buffer renderer's
    /// `DrawBegin` answers.
    ///
    /// The original crashes on a draw-context buffer without a context;
    /// here such a buffer goes to the buffer renderer.
    fn draw_begin(&self, font: &dyn FontInterface, surface: FontSurface<'_>, mode: u32) -> bool {
        self.st.borrow_mut().use_buffer_renderer = true;
        self.st.borrow_mut().origin = (0, 0);
        let as_buffer = query_draw_context_buffer(surface);
        if let Some(ab) = &as_buffer
            && let Some(ctx) = ab.lock_context()
        {
            let mut desc = BufferSurfaceDesc::default();
            if ctx.lock(&mut desc, true) {
                let origin = ctx.get_origin();
                self.st.borrow_mut().origin = origin;
                ab.unlock_context();
            } else {
                ctx.unlock();
                let old = self.context.borrow().clone();
                let same = old.as_ref().is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(&ctx)));
                if !same {
                    framework::refcount::add_ref(&*ctx); // Takes a reference to the draw context used by `DrawBegin`.
                    *self.context.borrow_mut() = Some(ctx);
                    if let Some(o) = old {
                        framework::refcount::release(&*o); // Releases the object obtained in `DrawBegin`.
                    }
                }
                self.st.borrow_mut().use_buffer_renderer = false;
            }
        }
        let result = if self.st.borrow().use_buffer_renderer {
            // HD UI: the buffer renderer draws into the physical buffer.
            let physical = hd_surface(surface).map(|(b, _)| b);
            let begin = |target: FontSurface<'_>| {
                self.buffer_renderer.as_ref().is_some_and(|r| r.draw_begin(font, target, mode))
            };
            match &physical {
                Some(b) => begin(FontSurface::Buffer(b.as_ref())),
                None => with_buffer_surface(surface, begin),
            }
        } else {
            if self.page.borrow().is_none() {
                self.create_texture_pages();
            }
            let key = font_key(font);
            self.glyph_images.borrow_mut().entry(key).or_default();
            self.st.borrow_mut().current_font = Some(key);
            true
        };
        // The interface lookup's reference goes with `as_buffer`
        drop(as_buffer);
        result
    }

    /// `DrawEnd`: the buffer renderer's `DrawEnd`, or, on the context path,
    /// `UnlockContext` of the surface (the context itself is kept) and no
    /// current font; true. (The original does not check that the surface is
    /// still a draw-context buffer.)
    fn draw_end(&self, font: &dyn FontInterface, surface: FontSurface<'_>, mode: u32) -> bool {
        if self.st.borrow().use_buffer_renderer {
            let physical = hd_surface(surface).map(|(b, _)| b);
            let end =
                |target: FontSurface<'_>| self.buffer_renderer.as_ref().is_some_and(|r| r.draw_end(font, target, mode));
            return match &physical {
                Some(b) => end(FontSurface::Buffer(b.as_ref())),
                None => with_buffer_surface(surface, end),
            };
        }
        self.st.borrow_mut().current_font = None;
        if let Some(ab) = query_draw_context_buffer(surface) {
            ab.unlock_context();
        }
        true
    }

    /// `DrawChars`: on the buffer path the glyph rectangles (the original
    /// moves the caller's array in place; the font does not read it again)
    /// and the clip are moved by the origin and the buffer renderer draws,
    /// its result returned; otherwise the glyphs are blitted through the
    /// context (`draw_through_context`) and the
    /// result is true.
    fn draw_chars(
        &self,
        font: &dyn FontInterface,
        surface: FontSurface<'_>,
        glyphs: &[GlyphInfo<'_>],
        mode: u32,
        colors: &[u32],
        clip: Option<&Rect>,
    ) -> bool {
        if self.st.borrow().use_buffer_renderer {
            if let Some((physical, scale)) = hd_surface(surface) {
                return self.draw_chars_hd(font, &physical, scale, glyphs, mode, colors, clip);
            }
            let origin = self.st.borrow().origin;
            let glyphs: Vec<GlyphInfo<'_>> =
                glyphs.iter().map(|g| GlyphInfo { dest: moved(&g.dest, origin), ..*g }).collect();
            let clip = clip.map(|c| moved(c, origin));
            return with_buffer_surface(surface, |target| {
                self.buffer_renderer
                    .as_ref()
                    .is_some_and(|r| r.draw_chars(font, target, &glyphs, mode, colors, clip.as_ref()))
            });
        }
        self.draw_through_context(font, glyphs, colors, clip)
    }

    /// `PrepChar`: nothing to do.
    fn prep_char(&self, _char_code: u32, _pixels: &[u8], _rect: &Rect, _stride: u32) -> bool {
        true
    }

    /// `SetGlyphCacheDimensionsHint`: the new page size, and a new, empty
    /// page right away.
    fn set_glyph_cache_dimensions_hint(&self, width: u32, height: u32) {
        self.st.borrow_mut().page_size = (width, height);
        self.create_texture_pages();
    }
}

#[cfg(test)]
mod tests;
