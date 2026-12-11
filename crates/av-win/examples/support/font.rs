//! The demo's text: the game's own fonts (GameData/Fonts/*.mxf) rasterised
//! with `FreeType`, behind `Window`'s FontInterface interface. A stand-in for the
//! Graphic crate's Font, which follows the same route (`FreeType` over a
//! stream that undoes the .mxf XOR).
//!
//! .mxf layout (checked on the retail files): "MXFN", a 32-bit field, the
//! XOR key byte at offset 8, then the TrueType data `XORed` with that key.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use av_win::draw::{BufferInterface, FontInterface};
use av_win::testing::MemBuffer;
use av_win::types::Point;
use framework::cast::*;
use framework::math::Rect;

/// The game's `Fonts` folder (`AVENUE_GAMEDATA`, else the default Steam install); empty when absent.
fn fonts_dir() -> String {
    framework::install_dir::game_data_dir().map(|p| p.join("Fonts").display().to_string()).unwrap_or_default()
}

/// Decrypts a .mxf file into TrueType bytes.
pub fn read_mxf(path: &str) -> Option<Vec<u8>> {
    let b = std::fs::read(path).ok()?;
    if b.len() < 9 || &b[0..4] != b"MXFN" {
        return None;
    }
    let key = b[8];
    Some(b[9..].iter().map(|x| x ^ key).collect())
}

struct Glyph {
    w: i32,
    h: i32,
    left: i32,
    top: i32,
    advance: i32,
    alpha: Vec<u8>,
}

pub struct FtFont {
    ft_face: freetype::Face,
    size: Cell<u32>,
    ascender: Cell<i32>,
    line_h: Cell<i32>,
    color: Cell<(u32, u32)>,
    style: Cell<u32>,
    cache: RefCell<HashMap<(char, u32), Rc<Glyph>>>,
    /// The scale glyphs are currently loaded at (FT size = size * scale).
    loaded_scale: Cell<u32>,
}

thread_local! {
    static LIB: freetype::Library = freetype::Library::init().expect("freetype");
}

impl FtFont {
    pub fn open(file: &str, px: u32) -> Option<Rc<FtFont>> {
        let data = read_mxf(&format!("{}/{file}", fonts_dir()))?;
        let face = LIB.with(|l| l.new_memory_face(data, 0)).ok()?;
        let f = Rc::new(FtFont {
            ft_face: face,
            size: Cell::new(0),
            ascender: Cell::new(0),
            line_h: Cell::new(0),
            color: Cell::new((0xFFFF_FFFF, 0)),
            style: Cell::new(0),
            cache: RefCell::new(HashMap::new()),
            loaded_scale: Cell::new(1),
        });
        f.set_size(px);
        Some(f)
    }

    /// Logical metrics come from scale 1; drawing uses `glyph_at(ch, scale)`.
    fn glyph(&self, ch: char) -> Option<Rc<Glyph>> {
        self.glyph_at(ch, 1)
    }

    fn glyph_at(&self, ch: char, scale: u32) -> Option<Rc<Glyph>> {
        if let Some(g) = self.cache.borrow().get(&(ch, scale)) {
            return Some(g.clone());
        }
        if self.loaded_scale.get() != scale {
            let _ = self.ft_face.set_pixel_sizes(0, self.size.get() * scale);
            self.loaded_scale.set(scale);
        }
        // The Mac build's framework code page is UTF-8 (8): code points.
        let code = ch as usize;
        self.ft_face.load_char(code, freetype::face::LoadFlag::RENDER).ok()?;
        let slot = self.ft_face.glyph();
        let bm = slot.bitmap();
        let (w, h, pitch) = (bm.width(), bm.rows(), bm.pitch());
        let mut alpha = vec![0u8; (w * h).max(0).wrap::<usize>()];
        let buf = bm.buffer();
        for y in 0..h {
            for x in 0..w {
                alpha[(y * w + x).wrap::<usize>()] = buf[(y * pitch + x).wrap::<usize>()];
            }
        }
        let g = Rc::new(Glyph {
            w,
            h,
            left: slot.bitmap_left(),
            top: slot.bitmap_top(),
            advance: (slot.advance().x >> 6).trunc::<i32>(),
            alpha,
        });
        self.cache.borrow_mut().insert((ch, scale), g.clone());
        Some(g)
    }

    fn width(&self, text: &[u8]) -> i32 {
        chars(text).filter_map(|c| self.glyph(c)).map(|g| g.advance).sum()
    }

    /// Draws onto a test `MemBuffer` (at its HD scale) or onto any other
    /// BufferInterface through `GetPixel` / `SetPixel` in its native format (the
    /// Graphic crate's buffers).
    fn draw(
        &self,
        target: &Rc<dyn BufferInterface>,
        x: i32,
        y: i32,
        text: &[u8],
        color: u32,
        clip: Option<&Rect>,
    ) -> i32 {
        // 0x8000000: "the font's own colour" (WinText with FONT_COLORS).
        let color = if color == 0x0800_0000 { self.color.get().0 } else { color };
        // A buffer that is a draw context (the Graphic crate's
        // DrawContextAsBuffer): render the run into an ARGB buffer and
        // blit it through the context (its transform and clip apply).
        if (&**target as &dyn Any).downcast_ref::<MemBuffer>().is_none()
            && let Some(dc) = target.draw_context()
        {
            return self.draw_via_context(&*dc, x, y, text, color, clip);
        }
        // With the draw system the windows' coordinates are local to the
        // draw context's transform (PlotComposite offsets it to the window):
        // a buffer that is a draw context (DrawContextAsBuffer) gets the
        // glyphs at the context's origin, clipped to its clip rectangle.
        let (ox, oy, dc_clip) = match target.draw_context() {
            Some(dc) => {
                let o = dc.get_origin();
                (o.x, o.y, Some(dc.get_clip_rect()))
            }
            None => (0, 0, None),
        };
        let clip_abs = clip.map(|c| Rect::new(c.left + ox, c.top + oy, c.right + ox, c.bottom + oy));
        let clip = match (clip_abs, dc_clip) {
            (Some(a), Some(b)) => match a.intersect(&b) {
                Some(r) => Some(r),
                None => return x,
            },
            (a, b) => a.or(b),
        };
        let clip = clip.as_ref();
        let (x, y) = (x + ox, y + oy);
        if std::env::var("GZWIN_FONT_DEBUG").is_ok() {
            eprintln!(
                "font draw {:?} at ({x},{y}) origin ({ox},{oy}) clip {:?} color {color:#x}",
                String::from_utf8_lossy(text),
                clip
            );
        }
        let mb = (&**target as &dyn Any).downcast_ref::<MemBuffer>();
        let sc = mb.map_or(1, |m| m.scale().cast_signed());
        let (pw, ph) = mb.map_or((target.width(), target.height()), av_win::testing::MemBuffer::physical_size);
        let get = |px: i32, py: i32| -> u32 {
            if let Some(m) = mb {
                m.get_physical(px, py).unwrap_or(0)
            } else {
                let (r, g, b) =
                    target.convert_native_value_to_rgb(target.get_pixel(px.cast_unsigned(), py.cast_unsigned()));
                u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
            }
        };
        // A DrawContextAsBuffer's SetPixel is a Point through its context
        // (transformed); GetPixel reads the surface itself.
        let (wx, wy) = if mb.is_none() { (ox, oy) } else { (0, 0) };
        let debug = std::env::var("GZWIN_FONT_DEBUG").is_ok();
        let first = std::cell::Cell::new(true);
        let put = |px: i32, py: i32, c: u32| {
            if let Some(m) = mb {
                m.put_physical(px, py, c);
            } else {
                let v = target.convert_rgba_value_to_native(
                    (c >> 16).trunc::<u8>(),
                    (c >> 8).trunc::<u8>(),
                    c.trunc::<u8>(),
                    0xFF,
                );
                target.set_pixel((px - wx).cast_unsigned(), (py - wy).cast_unsigned(), v);
                if debug && first.replace(false) {
                    eprintln!(
                        "  put ({px},{py}) local ({},{}) value {v:#x} read back {:#x}",
                        px - wx,
                        py - wy,
                        target.get_pixel(px.cast_unsigned(), py.cast_unsigned())
                    );
                }
            }
        };

        if mb.is_none() {
            target.lock(0x800);
        }
        let base = (y + self.ascender.get()) * sc;
        let mut pen = x;
        for c in chars(text) {
            let Some(logical) = self.glyph(c) else { continue };
            if let Some(g) = self.glyph_at(c, sc.cast_unsigned()) {
                for gy in 0..g.h {
                    for gx in 0..g.w {
                        let a = u32::from(g.alpha[(gy * g.w + gx).wrap::<usize>()]);
                        if a == 0 {
                            continue;
                        }
                        let px = pen * sc + g.left + gx;
                        let py = base - g.top + gy;
                        if clip.is_some_and(|c| {
                            !(px >= c.left * sc && px < c.right * sc && py >= c.top * sc && py < c.bottom * sc)
                        }) {
                            continue;
                        }
                        if px < 0 || py < 0 || px >= pw.cast_signed() || py >= ph.cast_signed() {
                            continue;
                        }
                        let d = get(px, py);
                        let mix = |s: u32, d: u32| (s * a + d * (255 - a)) / 255;
                        let r = mix((color >> 16) & 0xFF, (d >> 16) & 0xFF);
                        let gg = mix((color >> 8) & 0xFF, (d >> 8) & 0xFF);
                        let b = mix(color & 0xFF, d & 0xFF);
                        put(px, py, 0xFF00_0000 | r << 16 | gg << 8 | b);
                    }
                }
            }
            pen += logical.advance;
        }
        if mb.is_none() {
            target.unlock(0x800);
        }
        pen - ox
    }

    fn draw_via_context(
        &self,
        dc: &dyn av_win::draw::DrawContextInterface,
        x: i32,
        y: i32,
        text: &[u8],
        color: u32,
        clip: Option<&Rect>,
    ) -> i32 {
        let width: i32 = chars(text).filter_map(|c| self.glyph(c)).map(|g| g.advance).sum::<i32>() + 4;
        let height = self.line_h.get() + 4;
        let end = x + width - 4;
        let Some(gs) = av_win::services::gs() else { return end };
        let Some(buf) = gs.create_buffer() else { return end };
        if width <= 0
            || height <= 0
            || !buf.init(width.cast_unsigned(), height.cast_unsigned(), av_win::draw::color_type::ARGB8888)
        {
            return end;
        }
        buf.lock(av_win::draw::lock_flags::WRITE_DISCARD);
        buf.fill_all(buf.convert_rgba_value_to_native(0, 0, 0, 0), None);
        let (r, g, b) = ((color >> 16).trunc::<u8>(), (color >> 8).trunc::<u8>(), color.trunc::<u8>());
        let base = self.ascender.get();
        let mut pen = 0;
        for c in chars(text) {
            let Some(gl) = self.glyph(c) else { continue };
            for gy in 0..gl.h {
                for gx in 0..gl.w {
                    let a = gl.alpha[(gy * gl.w + gx).wrap::<usize>()];
                    let (px, py) = (pen + gl.left + gx, base - gl.top + gy);
                    if a == 0 || px < 0 || py < 0 || px >= width || py >= height {
                        continue;
                    }
                    buf.set_pixel(px.cast_unsigned(), py.cast_unsigned(), buf.convert_rgba_value_to_native(r, g, b, a));
                }
            }
            pen += gl.advance;
        }
        buf.unlock(av_win::draw::lock_flags::WRITE_DISCARD);
        // DrawContext blends a blit with its colour's alpha
        // (ConstantAlpha) unless it modulates (ModulateAlpha: source alpha
        // times the colour's): white, modulated, blended.
        dc.push_state();
        if let Some(c) = clip {
            dc.clip(c);
        }
        dc.set_color(0xFFFF_FFFF);
        dc.set_blt_modulate(true);
        dc.set_alpha_blend(1);
        dc.blt(&buf, &Rect::new(0, 0, width, height), &Rect::new(x, y, x + width, y + height));
        dc.pop_state();
        x + pen
    }
}

impl FontInterface for FtFont {
    fn get_name(&self) -> String {
        self.ft_face.family_name().unwrap_or_default()
    }
    fn get_style(&self) -> u32 {
        self.style.get()
    }
    fn get_style_bit(&self, bit: i32) -> bool {
        self.style.get() & (1 << bit) != 0
    }
    fn set_style(&self, bit: i32, on: bool) {
        let s = self.style.get();
        self.style.set(if on { s | 1 << bit } else { s & !(1 << bit) });
    }
    fn get_size(&self) -> u32 {
        self.size.get()
    }
    fn set_size(&self, size: u32) {
        if size == self.size.get() {
            return;
        }
        self.size.set(size);
        let _ = self.ft_face.set_pixel_sizes(0, size);
        self.loaded_scale.set(1);
        self.cache.borrow_mut().clear();
        if let Some(m) = self.ft_face.size_metrics() {
            self.ascender.set((m.ascender >> 6).trunc::<i32>());
            self.line_h.set((m.height >> 6).trunc::<i32>());
        }
    }
    fn get_font_color(&self) -> u32 {
        self.color.get().0
    }
    fn get_font_background_color(&self) -> u32 {
        self.color.get().1
    }
    fn set_font_color(&self, fg: u32, bg: u32) {
        self.color.set((fg, bg));
    }
    fn get_antialiasing(&self) -> i32 {
        1
    }
    fn set_antialiasing(&self, _mode: i32) {}
    fn get_code_page(&self) -> i32 {
        1252
    }
    fn get_line_height(&self) -> i32 {
        self.line_h.get()
    }
    fn char_width(&self, text: &[u8]) -> i32 {
        chars(text).next().and_then(|c| self.glyph(c)).map_or(0, |g| g.advance)
    }
    fn char_height(&self, _text: &[u8]) -> i32 {
        self.line_h.get()
    }
    fn get_size_above_baseline(&self) -> i32 {
        self.ascender.get()
    }
    fn get_size_below_baseline(&self) -> i32 {
        self.line_h.get() - self.ascender.get()
    }
    fn get_advance_width(&self, text: &[u8]) -> i32 {
        self.char_width(text)
    }
    fn calculate_words_to_fit_in_width(&self, text: &[u8], width: u32, out_width: &mut u32, _mode: u32) -> u32 {
        // Counts bytes (what the callers index the text with).
        let mut w = 0;
        let mut n = 0;
        for c in chars(text) {
            let a = self.glyph(c).map_or(0, |g| g.advance);
            if w + a > width.cast_signed() {
                break;
            }
            w += a;
            n += c.len_utf8().trunc::<u32>();
        }
        *out_width = w.cast_unsigned();
        n
    }
    fn calculate_chars_to_fit_in_width(&self, text: &[u8], width: u32, out_width: &mut u32) -> u32 {
        self.calculate_words_to_fit_in_width(text, width, out_width, 0)
    }
    fn calculate_number_of_lines(&self, text: &[u8], width: u32) -> u32 {
        wrap(self, text, width.cast_signed()).len().max(1).trunc::<u32>()
    }
    fn calculate_width_of_lines(&self, text: &[u8], width: u32) -> u32 {
        wrap(self, text, width.cast_signed()).iter().map(|l| self.width(l)).max().unwrap_or(0).cast_unsigned()
    }
    fn calculate_text_area(&self, text: &[u8], rect: &mut Rect, _a: bool, _b: bool) -> bool {
        rect.right = rect.left + self.width(text);
        rect.bottom = rect.top + self.line_h.get();
        true
    }
    fn calculate_text_area_ex(&self, text: &[u8], rect: &mut Rect, _a: i32, _b: i32, _c: i32) -> bool {
        self.calculate_text_area(text, rect, false, false)
    }
    fn text_area(&self, text: &[u8], rect: &mut Rect) -> bool {
        self.calculate_text_area(text, rect, false, false)
    }
    fn get_string_width(&self, text: &[u8]) -> i32 {
        self.width(text)
    }
    fn get_string_visible_width(&self, text: &[u8], out: &mut u32) -> i32 {
        let w = self.width(text);
        *out = w.cast_unsigned();
        w
    }
    fn format_for_ellipsis(&self, out: &mut Vec<u8>, input: &[u8], rect: &Rect, _flag: bool) -> bool {
        out.clear();
        out.extend_from_slice(input);
        let max = rect.right - rect.left;
        if self.width(input) <= max {
            return false;
        }
        while !out.is_empty() && self.width(out) + self.width(b"...") > max {
            out.pop();
        }
        out.extend_from_slice(b"...");
        true
    }
    fn draw_text_line(
        &self,
        target: &Rc<dyn BufferInterface>,
        x: i32,
        y: i32,
        text: &[u8],
        color: u32,
        _flags: u32,
        clip: Option<&Rect>,
        out_end: Option<&mut Point>,
    ) -> bool {
        let end = self.draw(target, x, y, text, color, clip);
        if let Some(e) = out_end {
            *e = Point::new(end, y);
        }
        true
    }
    fn draw_text_paragraph(
        &self,
        target: &Rc<dyn BufferInterface>,
        rect: &Rect,
        text: &[u8],
        align: i32,
        color: u32,
        _flags: u32,
        clip: Option<&Rect>,
        out_end: Option<&mut Point>,
    ) -> bool {
        let lines = wrap(self, text, rect.right - rect.left);
        let lh = self.line_h.get();
        let total = lh * lines.len().trunc::<i32>();
        // alignment bits as WinText uses them: 4 = centre horizontally,
        // 1/2 = right; vertical centring when the rect is taller.
        let mut y = rect.top
            + if align & 0x10 != 0 || align & 4 != 0 { ((rect.bottom - rect.top) - total).max(0) / 2 } else { 0 };
        let mut end = Point::new(rect.left, rect.top);
        for l in lines {
            let w = self.width(&l);
            let x = match align & 0x7 {
                4 | 5 => rect.left + ((rect.right - rect.left) - w) / 2,
                6 | 2 => rect.right - w,
                _ => rect.left,
            };
            let e = self.draw(target, x, y, &l, color, clip);
            end = Point::new(e, y);
            y += lh;
        }
        if let Some(o) = out_end {
            *o = end;
        }
        true
    }
}

/// The characters of a UTF-8 byte string (invalid bytes as U+FFFD).
fn chars(text: &[u8]) -> std::vec::IntoIter<char> {
    String::from_utf8_lossy(text).chars().collect::<Vec<_>>().into_iter()
}

fn wrap(f: &FtFont, text: &[u8], width: i32) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    for para in text.split(|&c| c == b'\n') {
        let mut line: Vec<u8> = Vec::new();
        for word in para.split(|&c| c == b' ') {
            let candidate = if line.is_empty() { word.to_vec() } else { [line.as_slice(), b" ", word].concat() };
            if !line.is_empty() && f.width(&candidate) > width {
                lines.push(std::mem::take(&mut line));
                line = word.to_vec();
            } else {
                line = candidate;
            }
        }
        lines.push(line);
    }
    lines
}

/// The demo's stand-in for the game's FontStyle.ini (loaded by the game, not by
/// Window): the font style names the UI scripts use, mapped to control
/// manager font IDs (`SetFontMapping`) and system fonts (`SetSystemFont`) made
/// from the game's Arial .mxf files. Sizes are chosen to look right; the
/// real styles come from the game's resources.
pub fn install_font_styles() {
    use av_win::ctrl_mgr::sys;
    let Some(wcm) = av_win::services::wcm() else { return };
    let regular = |px: u32| FtFont::open("Arial MT.mxf", px).map(|f| f as Rc<dyn FontInterface>);
    let bold = |px: u32| FtFont::open("Arial MT (Bold).mxf", px).map(|f| f as Rc<dyn FontInterface>);
    // Fonts the controls ask for by ID.
    for (id, f) in [
        (sys::FONT_DEFAULT, regular(11)),
        (sys::FONT_BUTTON, bold(11)),
        (sys::FONT_DIALOG, regular(11)),
        (sys::FONT_929678244, bold(11)),
        (sys::FONT_680934512, regular(11)),
        (0x1318, regular(11)),
    ] {
        wcm.set_system_font(id, f);
    }
    let styles: [(&str, bool, u32); 48] = [
        ("BdgtLedgerHeader", true, 11),
        ("BdgtLedgerLineHeavy", true, 10),
        ("BdgtLedgerLineLite", false, 10),
        ("BdgtSummaryCurrentBal", true, 12),
        ("BdgtSummaryIO", false, 11),
        ("BdgtSummaryMoEndCash", true, 11),
        ("BdgtSummaryMoYrly", false, 11),
        ("ButtonLabel", true, 11),
        ("ChartTickText", false, 9),
        ("DataInsetHeader", true, 11),
        ("DataInsetLegend", false, 10),
        ("GenBodyLight", false, 11),
        ("GenBodyMedium", false, 11),
        ("GenButton", true, 11),
        ("GenHeader", true, 13),
        ("GenSubHeader", true, 12),
        ("Heading3", true, 14),
        ("Heading4", true, 12),
        ("Legend", false, 10),
        ("MayorFunds", true, 12),
        ("MayorMRating", true, 11),
        ("MayorNeedsBars", false, 10),
        ("MayorNeedsHeader", true, 11),
        ("MayorPop", true, 12),
        ("MayorRCI", true, 10),
        ("MessageBody", false, 11),
        ("MessageHeader", true, 13),
        ("MySimCatalogNameBox", false, 11),
        ("MySimPageNum", false, 10),
        ("MySimProfileData", false, 11),
        ("MySimProfileLabel", true, 11),
        ("NewsBody", false, 11),
        ("NewsHeader", true, 13),
        ("PUckDate", false, 10),
        ("PUckTimeRollOver", false, 10),
        ("Plain", false, 11),
        ("PuckCity", true, 12),
        ("RegionLabel", true, 11),
        ("RegionLauncherCityName", true, 13),
        ("RegionLauncherFunds", false, 11),
        ("RegionLauncherMR", false, 11),
        ("RegionLauncherMayorName", false, 11),
        ("RegionLauncherPop", false, 11),
        ("RegionPopulation", false, 11),
        ("RegionRegionName", true, 13),
        ("WindowTitle", true, 12),
        ("main9", false, 9),
        ("Main9", false, 9),
    ];
    for (i, (name, is_bold, px)) in styles.iter().enumerate() {
        let id = 0x7E00_0000_u32.cast_signed() + i.trunc::<i32>();
        wcm.set_font_mapping(id, Some(name));
        wcm.set_system_font(id, if *is_bold { bold(*px) } else { regular(*px) });
    }
}
