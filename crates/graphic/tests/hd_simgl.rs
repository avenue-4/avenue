//! HD UI on the `SimGL` engine (the owner-sanctioned extension, not original
//! behaviour; see `graphic::draw::context`). A `SimGL` screen context drawing
//! at scale 2 against the same engine at scale 1, through the recording
//! driver of the draw tests (the original only draws at scale 1):
//!
//! - a UI bitmap the caller does not stretch is stretched by the HD scale
//!   only and its texture is sampled nearest; a stretch the caller asks
//!   for keeps the original's filtering, and scale 1 is unchanged;
//! - text through the font renderer's context path is the font at twice
//!   the size, each glyph copied (not stretched) at the doubled pen
//!   positions (needs the game's fonts; skipped without them).

mod draw_common;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use draw_common::{Log, MockGraphicSystem, RecordingDriver};
use framework::Object;
use framework::cast::*;
use framework::math::Rect;
use graphic::buffer::{BufferInterface, PixelBuffer};
use graphic::color_type::BufferColorType;
use graphic::draw::interfaces::{
    DrawContextEngine, DrawContextEngineFactory, DrawContextInterface, DrawSystemInterface,
};
use graphic::draw::system::register_draw_system;
use graphic::draw::{DrawContext, DrawContextAsBuffer, DrawContextRenderToSimGL, DrawFontRenderer, DrawSystemImpl};
use graphic::font::{DEFAULT_COLOR, FontInterface, FontRenderer, FontSurface, FontSysImpl};

struct Factory(RefCell<Option<Rc<dyn DrawContextEngine>>>);
impl Object for Factory {}
impl DrawContextEngineFactory for Factory {
    fn create_engine(&self, _target: &Rc<dyn BufferInterface>) -> Option<Rc<dyn DrawContextEngine>> {
        self.0.borrow().clone()
    }
}

fn new_buffer(w: u32, h: u32) -> Rc<PixelBuffer> {
    let b = PixelBuffer::new();
    framework::refcount::add_ref(&*b);
    assert!(b.init(w, h, BufferColorType::new(8, 32)));
    b
}

/// The recording driver as `GS()`'s, a draw system whose engine factory
/// hands out `SimGL` engines, and the log.
fn simgl_setup() -> (Log, Rc<Factory>) {
    let log = Log::default();
    let driver = RecordingDriver::new(log.clone());
    let gs = MockGraphicSystem::new(log.clone(), driver);
    gs.install();
    let ds = DrawSystemImpl::new();
    let factory = Rc::new(Factory(RefCell::new(None)));
    ds.add_engine(factory.clone());
    register_draw_system(&ds);
    (log, factory)
}

/// A context at `scale` on a new `SimGL` engine aimed at `screen`.
fn simgl_context(factory: &Factory, screen: &Rc<PixelBuffer>, scale: u32) -> Rc<DrawContext> {
    let e: Rc<dyn DrawContextEngine> = DrawContextRenderToSimGL::new();
    framework::refcount::add_ref(&*e);
    *factory.0.borrow_mut() = Some(e);
    let c = DrawContext::new();
    framework::refcount::add_ref(&*c);
    c.set_scale(scale);
    let t: Rc<dyn BufferInterface> = screen.clone();
    c.set_target(Some(t));
    c
}

/// The values of the texture filter parameters (`TexParameter` 0 0 / 0 1)
/// the engine sent.
fn filters(log: &str) -> Vec<u32> {
    log.lines()
        .filter_map(|l| l.strip_prefix("TexParameter 0 "))
        .filter_map(|r| {
            let mut it = r.split(' ');
            let p = it.next()?;
            let v = it.next()?;
            matches!(p, "0" | "1").then(|| v.parse().ok()).flatten()
        })
        .collect()
}

#[test]
fn hd_ui_bitmaps_are_sampled_nearest_on_simgl() {
    let (log, factory) = simgl_setup();
    let screen = new_buffer(320, 240);
    let src = new_buffer(8, 8);
    for y in 0..8 {
        for x in 0..8 {
            src.set_pixel(x, y, 0xff00_0000 | (x * 30) << 16 | (y * 30) << 8);
        }
    }
    let src: Rc<dyn BufferInterface> = src;
    let blt = |scale: u32, dst: Rect| {
        let c = simgl_context(&factory, &screen, scale);
        log.take();
        c.blt(&src, &Rect::new(0, 0, 8, 8), &dst);
        c.flush();
        let l = log.take();
        let f = filters(&l);
        assert!(!f.is_empty(), "scale {scale}: no texture set\n{l}");
        f
    };
    // Scale 1 as in the original: unstretched unfiltered, stretched filtered.
    assert!(blt(1, Rect::new(10, 10, 18, 18)).iter().all(|&v| v == 0));
    assert!(blt(1, Rect::new(10, 10, 26, 26)).iter().all(|&v| v == 1));
    // Scale 2: the HD stretch alone is nearest; a stretch the caller asks
    // for is filtered as at scale 1.
    assert!(blt(2, Rect::new(10, 10, 18, 18)).iter().all(|&v| v == 0));
    assert!(blt(2, Rect::new(10, 10, 26, 26)).iter().all(|&v| v == 1));
    // A same-scale-as-1 blt after an HD one is back to the original's.
    assert!(blt(1, Rect::new(10, 10, 26, 26)).iter().all(|&v| v == 1));
}

mod common;

fn fonts_dir() -> Option<PathBuf> {
    let p = common::fonts_dir();
    if p.is_none() {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "SKIPPED: game fonts not found (set AVENUE_FONTS_DIR or AVENUE_GAMEDATA)");
    }
    p
}

/// The glyph quads of a log, sorted: the vertex positions of every
/// `DrawArrays` (the viewport, matrix and texture coordinates depend on
/// where the page holds the glyph and are left out), and whether each quad
/// is as large as the texels it maps (`uv × page size`).
fn quads(log: &str, page: f32) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut copied = true;
    let mut current: Option<Vec<Vec<f32>>> = None;
    let flush = |q: Vec<Vec<f32>>, out: &mut Vec<String>, copied: &mut bool| {
        if q.len() == 4 {
            let (w, h) = (q[2][0] - q[0][0], q[2][1] - q[0][1]);
            let (tw, th) = ((q[2][4] - q[0][4]) * page, (q[2][5] - q[0][5]) * page);
            *copied &= (w - tw).abs() < 1e-3 && (h - th).abs() < 1e-3;
        }
        out.push(q.iter().map(|v| format!("({}, {})", v[0], v[1])).collect::<Vec<_>>().join(" "));
    };
    for l in log.lines() {
        if let Some(v) = l.strip_prefix("  v ") {
            let w: Vec<f32> = v.split(' ').map(|w| f32::from_bits(u32::from_str_radix(w, 16).unwrap())).collect();
            if let Some(c) = current.as_mut() {
                c.push(w);
            }
            continue;
        }
        if let Some(c) = current.take() {
            flush(c, &mut out, &mut copied);
        }
        if l.starts_with("DrawArrays") {
            current = Some(Vec::new());
        }
    }
    if let Some(c) = current {
        flush(c, &mut out, &mut copied);
    }
    out.sort();
    (out, copied)
}

#[test]
fn hd_text_on_simgl_is_the_double_size_font_copied() {
    let Some(dir) = fonts_dir() else { return };
    let (log, factory) = simgl_setup();
    let sys = FontSysImpl::new();
    framework::refcount::add_ref(&*sys);
    sys.init();
    sys.set_default_font_antialiasing(3);
    let renderer: Rc<dyn FontRenderer> = DrawFontRenderer::new();
    sys.set_default_font_renderer(Some(renderer));
    sys.add_all_fonts_from_directory(&format!("{}/", dir.to_string_lossy()));
    let font = sys.font_acquire_by_name("Arta", 0, 12, 2, true).expect("Arta 12");
    let big = sys.font_acquire_by_name("Arta", 0, 24, 2, true).expect("Arta 24");
    let text: &[u8] = b"Population: 1.024";
    let screen = new_buffer(800, 600);
    let surface_for = |scale: u32| {
        let c = simgl_context(&factory, &screen, scale);
        let ab = DrawContextAsBuffer::new();
        framework::refcount::add_ref(&*ab);
        let t: Rc<dyn BufferInterface> = screen.clone();
        ab.init(c.clone(), t);
        (c, ab)
    };
    // Scale 2: the 12-point line.
    let (c, ab) = surface_for(2);
    log.take();
    assert!(font.draw_text_line(
        Some(FontSurface::Buffer(&*ab)),
        4,
        6,
        text,
        text.len().trunc::<u32>(),
        0xffff_ffff,
        DEFAULT_COLOR,
        None,
        None
    ));
    c.flush();
    let hd = log.take();
    // Scale 1: the 24-point font, one character at a time at the doubled
    // pen positions of the 12-point layout.
    let mut pens = Vec::new();
    let mut pos = (4, 6);
    for i in 0..text.len() {
        pens.push(pos);
        font.draw_text_line(None, 0, 0, &text[i..=i], 1, 0xffff_ffff, DEFAULT_COLOR, None, Some(&mut pos));
    }
    let (c, ab) = surface_for(1);
    log.take();
    for (i, &(x, y)) in pens.iter().enumerate() {
        big.draw_text_line(
            Some(FontSurface::Buffer(&*ab)),
            2 * x,
            2 * y,
            &text[i..=i],
            1,
            0xffff_ffff,
            DEFAULT_COLOR,
            None,
            None,
        );
    }
    c.flush();
    let lo = log.take();
    let ((a, copied), (b, _)) = (quads(&hd, 256.0), quads(&lo, 256.0));
    assert!(copied, "a glyph is stretched:\n{hd}");
    assert!(b.len() >= 10, "no glyphs drawn:\n{lo}");
    assert_eq!(a.len(), b.len(), "glyph count");
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(x, y);
    }
    // Copied, not stretched.
    assert!(filters(&hd).iter().all(|&v| v == 0), "{hd}");
    sys.font_release(&font);
    sys.font_release(&big);
}
