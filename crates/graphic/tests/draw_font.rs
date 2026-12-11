//! Font renderer behaviour on a draw context that records every call
//! (`RecCtx`). Needs the game's fonts (`AVENUE_FONTS_DIR`); skipped without them.

// Each test binary compiles its own copy of the shared helpers.
#[allow(clippy::duplicate_mod)]
#[path = "draw_common/mod.rs"]
mod draw_common;
// Each test binary compiles its own copy of the shared helpers.
#[allow(clippy::duplicate_mod)]
mod support;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use draw_common::{FNV_INIT, Log, fnv};
use framework::Object;
use framework::cast::*;
use framework::math::Rect;
use graphic::buffer::{BufferInterface, PixelBuffer};
use graphic::color_type::{BufferColorType, ct};
use graphic::draw::DrawContextAsBuffer;
use graphic::draw::font_renderer::DrawFontRenderer;
use graphic::draw::interfaces::{DrawContextEngine, DrawContextInterface};
use graphic::font::{DEFAULT_COLOR, Font, FontInterface, FontRenderer, FontSurface};
use graphic::simgl::graphic_system::{
    CanvasInterface, DisplayMetrics, GraphicSystemImpl, PlatformDisplay, pre_init_set_desired_game_resolution,
    pre_init_set_windowed_mode,
};
use graphic::surface::BufferSurfaceDesc;
use graphic::{ids, services};

mod common;

fn fonts_dir() -> Option<PathBuf> {
    let p = common::fonts_dir();
    if p.is_none() {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "SKIPPED: game fonts not found (set AVENUE_FONTS_DIR or AVENUE_GAMEDATA)");
    }
    p
}

// ----------------------------------------------------------- GS()

struct Display(u32);
impl PlatformDisplay for Display {
    fn current_mode(&self) -> (u32, u32, u32) {
        (1024, 768, self.0)
    }
    fn window_max_sizes(&self) -> (i32, i32) {
        (1024, 768)
    }
    fn nth_native_resolution(&self, _n: usize) -> (u32, u32) {
        (1024, 768)
    }
}

struct Canvas;
impl CanvasInterface for Canvas {
    fn uninitialize(&self) -> bool {
        true
    }
    fn restore(&self) -> bool {
        true
    }
    fn force_full_system_redraw(&self) {}
    fn last_cursor_position_x(&self) -> i32 {
        0
    }
    fn last_cursor_position_y(&self) -> i32 {
        0
    }
    fn add_listener(&self, _listener: std::rc::Rc<dyn graphic::simgl::canvas::CanvasListener>) {}
    fn remove_listener(&self, _listener: &std::rc::Rc<dyn graphic::simgl::canvas::CanvasListener>) {}
}

/// `GS()` for the color conversions: a GraphicSystemImpl initialised on a
/// display of `depth` bits, whose screen buffer is ARGB8888 (32) or
/// ARGB4444 (16), the Mac game's screen formats; the C side converts with a
/// game PixelBuffer of the same type. It is the full service during Init
/// (the screen buffer's "native" color type resolves through
/// GraphicSystem2Interface, as with `GS()`), then only the concrete service:
/// draw code reaching GraphicSystem2Interface gets the mock of the e2e part.
fn install_screen_colors(depth: u32) -> Rc<GraphicSystemImpl> {
    pre_init_set_windowed_mode(true);
    pre_init_set_desired_game_resolution(DisplayMetrics::new(1024, 768, depth));
    let gs = GraphicSystemImpl::new();
    services::register_graphic_system(&gs);
    gs.set_platform(Rc::new(Display(depth)));
    gs.set_canvas(Some(Rc::new(Canvas)));
    gs.add_gdriver(support::driver(&[(1024, 768, depth, false)]));
    assert!(gs.init(), "cGZGraphicSystem::Init");
    let sb = gs.screen_buffer().expect("screen buffer");
    let want = if depth > 16 { BufferColorType::new(ct::ARGB8888, 32) } else { BufferColorType::new(ct::ARGB4444, 16) };
    assert_eq!(sb.get_color_type(), want);
    services::unregister::<Rc<dyn graphic::simgl::graphic_system::GraphicSystem2Interface>>(
        ids::SERVICE_GZGRAPHICSYSTEM,
    );
    gs
}

// ------------------------------------------- the recording draw context

/// `drv_draw_font.c`'s `fctx_t`: logs every call. `AddRef` / Release are only
/// made by the renderer here (the C side logs the renderer's alone).
struct RecCtx {
    log: Log,
    /// Prefix of its log lines, when set.
    tag: Cell<Option<&'static str>>,
    /// The buffer the draw-context buffer wraps.
    target: Cell<*const ()>,
    renderer: RefCell<Weak<DrawFontRenderer>>,
    attached: Cell<bool>,
    suspended: Cell<i32>,
    lock_ok: bool,
    origin: Cell<(i32, i32)>,
    mem: Cell<*mut u8>,
    mem_w: Cell<i32>,
}

impl RecCtx {
    fn new(log: &Log, renderer: &Rc<DrawFontRenderer>, lock_ok: bool) -> Rc<RecCtx> {
        Rc::new(RecCtx {
            log: log.clone(),
            tag: Cell::new(None),
            target: Cell::new(std::ptr::null()),
            renderer: RefCell::new(Rc::downgrade(renderer)),
            attached: Cell::new(false),
            suspended: Cell::new(0),
            lock_ok,
            origin: Cell::new((0, 0)),
            mem: Cell::new(std::ptr::null_mut()),
            mem_w: Cell::new(0),
        })
    }
    #[allow(clippy::needless_pass_by_value, reason = "every call site hands over a freshly formatted String")]
    fn rec(&self, s: String) {
        if let Some(t) = self.tag.get() {
            self.log.push(t);
            self.log.push(" ");
        }
        self.log.push(&s);
        self.log.push("\n");
    }
    fn is_page(&self, b: &Rc<dyn BufferInterface>) -> bool {
        let page = self.renderer.borrow().upgrade().and_then(|r| r.page());
        page.is_some_and(|p| std::ptr::addr_eq(Rc::as_ptr(&p), Rc::as_ptr(b)))
    }
}

/// FNV of the buffer's bytes inside `s`, clipped to the buffer
/// (`region_hash`).
fn region_hash(buf: &dyn BufferInterface, s: &Rect) -> u64 {
    let bits = buf.get_color_surface_bits();
    let stride = buf.get_color_surface_stride() as isize;
    let bpp = buf.get_bytes_per_pixel().wrap::<isize>();
    let (w, h) = (buf.width().cast_signed(), buf.height().cast_signed());
    let (l, t, r, b) = (s.left.max(0), s.top.max(0), s.right.min(w), s.bottom.min(h));
    let mut hash = FNV_INIT;
    if bits.is_null() {
        return hash;
    }
    for y in t..b {
        if r > l {
            #[allow(
                clippy::multiple_unsafe_ops_per_block,
                reason = "pointer offset and slice over the one checked row span"
            )]
            // SAFETY: rows t..b, bytes l..r of a surface of width x height.
            let row = unsafe {
                std::slice::from_raw_parts(
                    bits.offset(y as isize * stride + l as isize * bpp),
                    ((r - l) as isize * bpp).cast_unsigned(),
                )
            };
            hash = fnv(row, hash);
        }
    }
    hash
}

impl Object for RecCtx {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => {
                self.rec("AddRef".into());
                1
            }
            framework::refcount::Op::Release => {
                self.rec("Release".into());
                1
            }
            framework::refcount::Op::Get => 1,
        }
    }
}

impl DrawContextInterface for RecCtx {
    fn push_transform(&self) {
        self.rec("PushTransform".into());
    }
    fn clip_reset(&self) {
        self.rec("ClipReset".into());
    }
    fn clip(&self, r: &Rect) {
        self.rec(format!("Clip {} {} {} {}", r.left, r.top, r.right, r.bottom));
    }
    fn clip_absolute(&self, r: &Rect) {
        self.rec(format!("ClipAbsolute {} {} {} {}", r.left, r.top, r.right, r.bottom));
    }
    fn offset(&self, x: i32, y: i32) {
        self.rec(format!("Offset {x} {y}"));
    }
    fn offset_absolute(&self, x: i32, y: i32) {
        self.rec(format!("OffsetAbsolute {x} {y}"));
    }
    fn pop_transform(&self) {
        self.rec("PopTransform".into());
    }
    fn push_state(&self) {
        self.rec("PushState".into());
    }
    fn pop_state(&self) {
        self.rec("PopState".into());
    }
    fn get_canvas_area(&self) -> Rect {
        self.rec("GetCanvasArea".into());
        Rect::default()
    }
    fn get_clip_rect(&self) -> Rect {
        self.rec("GetClipRect".into());
        Rect::default()
    }
    fn get_origin(&self) -> (i32, i32) {
        self.rec("GetOrigin".into());
        self.origin.get()
    }
    fn get_transform_stack_depth(&self) -> i32 {
        self.rec("GetTransformStackDepth".into());
        0
    }
    fn is_target_attached(&self) -> bool {
        self.rec("IsTargetAttached".into());
        self.attached.get()
    }
    fn set_target(&self, t: Option<Rc<dyn BufferInterface>>) {
        let what = match &t {
            None => "null",
            Some(b) if Rc::as_ptr(b).cast::<()>() == self.target.get() => "target",
            Some(_) => "other",
        };
        self.rec(format!("SetTarget {what}"));
        self.attached.set(t.is_some());
    }
    fn get_engine(&self) -> Option<Rc<dyn DrawContextEngine>> {
        self.rec("GetEngine".into());
        None
    }
    fn reset_to_default_state(&self) {
        self.rec("ResetToDefaultState".into());
    }
    fn set_color(&self, c: u32) {
        self.rec(format!("SetColor {c:08x}"));
    }
    fn set_color_index(&self, i: u32, c: u32) {
        self.rec(format!("SetColorIndex {i} {c:08x}"));
    }
    fn set_alpha_blend(&self, m: i32) {
        self.rec(format!("SetAlphaBlend {m}"));
    }
    fn set_blt_modulate(&self, on: bool) {
        self.rec(format!("SetBltModulate {}", i32::from(on)));
    }
    fn set_antialiasing(&self, on: bool) {
        self.rec(format!("SetAntialiasing {}", i32::from(on)));
    }
    fn set_line_thickness(&self, t: f32) {
        self.rec(format!("SetLineThickness {:08x}", t.to_bits()));
    }
    fn clear_gradient(&self) {
        self.rec("ClearGradient".into());
    }
    fn set_gradient_transform(&self, _m: Option<&[[f32; 4]; 3]>, _x: f32, _y: f32) {
        self.rec("SetGradientTransform".into());
    }
    fn clear_blt(&self) {
        self.rec("ClearBlt".into());
    }
    fn set_blt(&self, _s: Option<&Rc<dyn BufferInterface>>, _x: f32, _y: f32, _sx: f32, _sy: f32) {
        self.rec("SetBlt".into());
    }
    fn clear_blt_tiling(&self) {
        self.rec("ClearBltTiling".into());
    }
    fn set_blt_tiling(&self, _t: &Rect) {
        self.rec("SetBltTiling".into());
    }
    fn clear(&self) {
        self.rec("Clear".into());
    }
    fn point(&self, _x: i32, _y: i32) {
        self.rec("Point".into());
    }
    fn line(&self, _a: i32, _b: i32, _c: i32, _d: i32) {
        self.rec("Line".into());
    }
    fn fill(&self, _r: &Rect) {
        self.rec("Fill".into());
    }
    fn ellipse(&self, _a: i32, _b: i32, _c: i32, _d: i32) {
        self.rec("Ellipse".into());
    }
    fn fill_ellipse(&self, _a: i32, _b: i32, _c: i32, _d: i32) {
        self.rec("FillEllipse".into());
    }
    fn blt(&self, source: &Rc<dyn BufferInterface>, s: &Rect, d: &Rect) {
        self.rec(format!(
            "Blt {} src {} {} {} {} dst {} {} {} {} texels {:016x}",
            if self.is_page(source) { "page" } else { "other" },
            s.left,
            s.top,
            s.right,
            s.bottom,
            d.left,
            d.top,
            d.right,
            d.bottom,
            region_hash(source.as_ref(), s)
        ));
    }
    fn blt_tiled(&self, _s: &Rc<dyn BufferInterface>, _a: &Rect, _b: &Rect, _x: i32, _y: i32) {
        self.rec("BltTiled".into());
    }
    fn flush(&self) {
        self.rec("Flush".into());
    }
    fn is_suspended(&self) -> bool {
        self.rec("IsSuspended".into());
        self.suspended.get() > 0
    }
    fn suspend(&self) {
        self.rec("Suspend".into());
        self.suspended.set(self.suspended.get() + 1);
    }
    fn resume(&self) {
        self.rec("Resume".into());
        if self.suspended.get() > 0 {
            self.suspended.set(self.suspended.get() - 1);
        }
    }
    fn draw(&self, _op: u32, _p: &[f32], _n: i32) {
        self.rec("Draw".into());
    }
    fn draw_no_transform(&self, _op: u32, _p: &[f32], _n: i32) {
        self.rec("DrawNoTransform".into());
    }
    fn lock(&self, desc: &mut BufferSurfaceDesc, write: bool) -> bool {
        self.rec(format!("Lock {}", i32::from(write)));
        if !self.lock_ok {
            return false;
        }
        desc.bits = self.mem.get();
        desc.stride = self.mem_w.get() as isize * 4;
        true
    }
    fn unlock(&self) {
        self.rec("Unlock".into());
    }
}

// ------------------------------------------------------------ helpers

fn new_buffer(w: u32, h: u32, ty: u32) -> Rc<PixelBuffer> {
    let b = PixelBuffer::new();
    framework::refcount::add_ref(&*b);
    let bpp = if ty == 8 || ty == 9 {
        32
    } else if ty == 2 {
        8
    } else {
        16
    };
    assert!(b.init(w, h, BufferColorType::new(ty, bpp)));
    b
}

/// `drv_draw_font.c`'s `proxy_t`: what fonts get instead of the renderer;
/// forwards everything and logs what `DrawBegin`, `DrawChars` and `DrawEnd`
/// return.
struct Proxy {
    r: Rc<DrawFontRenderer>,
    log: Log,
}

impl Object for Proxy {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&*self.r),
            framework::refcount::Op::Release => framework::refcount::release(&*self.r),
            framework::refcount::Op::Get => framework::refcount::get(&*self.r),
        }
    }
}

impl FontRenderer for Proxy {
    fn init(&self, font: &dyn FontInterface) -> bool {
        FontRenderer::init(&*self.r, font)
    }
    fn shutdown(&self, font: &dyn FontInterface) -> bool {
        FontRenderer::shutdown(&*self.r, font)
    }
    fn draw_begin(&self, font: &dyn FontInterface, surface: FontSurface<'_>, mode: u32) -> bool {
        let v = self.r.draw_begin(font, surface, mode);
        self.log.push(&format!("R.DrawBegin {}\n", i32::from(v)));
        v
    }
    fn draw_end(&self, font: &dyn FontInterface, surface: FontSurface<'_>, mode: u32) -> bool {
        let v = self.r.draw_end(font, surface, mode);
        self.log.push(&format!("R.DrawEnd {}\n", i32::from(v)));
        v
    }
    fn draw_chars(
        &self,
        font: &dyn FontInterface,
        surface: FontSurface<'_>,
        glyphs: &[graphic::font::GlyphInfo<'_>],
        mode: u32,
        colors: &[u32],
        clip: Option<&Rect>,
    ) -> bool {
        let v = self.r.draw_chars(font, surface, glyphs, mode, colors, clip);
        self.log.push(&format!("R.DrawChars {}\n", i32::from(v)));
        v
    }
    framework::delegate! { to self.r;
        fn prep_char(&self, c: u32, px: &[u8], rc: &Rect, stride: u32) -> bool;
        fn set_glyph_cache_dimensions_hint(&self, w: u32, h: u32);
    }
}

/// A renderer (one reference, as the test holds it) and its proxy.
struct Rend {
    r: Rc<DrawFontRenderer>,
    p: Rc<dyn FontRenderer>,
}

fn proxy_of(r: &Rc<DrawFontRenderer>, log: &Log) -> Rc<dyn FontRenderer> {
    Rc::new(Proxy { r: r.clone(), log: log.clone() })
}

fn new_renderer(log: &Log) -> Rend {
    let r = DrawFontRenderer::new();
    framework::refcount::add_ref(&*r);
    let p = proxy_of(&r, log);
    Rend { r, p }
}

/// `new_font`: path, size, renderer (its proxy), antialiasing, Init.
fn new_font(dir: &Path, file: &str, size: u32, aa: u32, rend: &Rend) -> Rc<Font> {
    let f = Font::new();
    framework::refcount::add_ref(&*f);
    f.set_file_path(dir.join(file).to_str().unwrap());
    f.set_size(size);
    f.set_renderer(Some(rend.p.clone()));
    f.set_antialiasing(aa);
    assert!(f.init(), "{file}: Init");
    f
}

/// `new_draw_buffer`: a DrawContextAsBuffer over `target` drawing with
/// `ctx` (the test holds a reference).
fn new_draw_buffer(ctx: Rc<dyn DrawContextInterface>, target: &Rc<PixelBuffer>) -> Rc<DrawContextAsBuffer> {
    let ab = DrawContextAsBuffer::new();
    framework::refcount::add_ref(&*ab);
    let t: Rc<dyn BufferInterface> = target.clone();
    ab.init(ctx, t);
    ab
}

fn new_as_buffer(c: &Rc<RecCtx>, target: &Rc<PixelBuffer>) -> Rc<DrawContextAsBuffer> {
    c.target.set(Rc::as_ptr(target).cast::<()>());
    new_draw_buffer(c.clone(), target)
}

const TEXT0: &[u8] = b"Hello, SimCity 4!";

fn font_addr(f: &Font) -> usize {
    std::ptr::from_ref::<Font>(f) as usize
}

/// `log_cursor` and `log_current`.
fn log_state(log: &Log, r: &DrawFontRenderer, font: &Font) {
    let ((cx, cy), row) = r.cursor();
    log.push(&format!("cursor {cx} {cy} row {row}\n"));
    log_current(log, r, font);
}

fn log_current(log: &Log, r: &DrawFontRenderer, font: &Font) {
    let what = match r.current_font() {
        None => "none",
        Some(f) if f == font_addr(font) => "self",
        Some(_) => "other",
    };
    log.push(&format!("current {what}\n"));
}

/// `line()`: `DrawTextLine`, its result and pen, the page cursor and the
/// current font.
#[allow(clippy::too_many_arguments)]
fn line(
    log: &Log,
    font: &Font,
    surface: Option<FontSurface<'_>>,
    r: Option<&DrawFontRenderer>,
    x: i32,
    y: i32,
    text: &[u8],
    cp: i32,
    color: u32,
    bg: u32,
    clip: Option<&Rect>,
    pos: Option<(i32, i32)>,
) {
    font.set_code_page(cp);
    let mut p = pos;
    let ok = font.draw_text_line(surface, x, y, text, text.len().trunc::<u32>(), color, bg, clip, p.as_mut());
    let (px, py) = p.unwrap_or((0, 0));
    log.push(&format!("DrawTextLine {} pos {px} {py}\n", i32::from(ok)));
    if let Some(r) = r {
        log_state(log, r, font);
    }
}

fn surface(ab: &DrawContextAsBuffer) -> FontSurface<'_> {
    FontSurface::Buffer(ab)
}

// ========================================================== part path

// ========================================================== part page

// ======================================================== part buffer

// =========================================================== part ctx

/// A holds the surface, B draws a whole line (B's `DrawEnd` leaves no
/// current font), then A draws: the original crashes there (the null node
/// in `DrawChars`), so this pins the port's documented behavior instead —
/// A's first glyph is created again (its texels written again at the
/// cursor, which advances by its width), which makes A current again; all
/// of them are blitted from the positions A's map kept.
#[test]
fn drawing_without_a_current_font_reuses_the_font_positions() {
    let Some(dir) = fonts_dir() else { return };
    let _gs = install_screen_colors(32);
    let log = Log::default();
    let rend = new_renderer(&log);
    let r = &rend.r;
    let c = RecCtx::new(&log, r, false);
    let ab = new_as_buffer(&c, &new_buffer(320, 64, 9));
    let a = new_font(&dir, "Arta.mxf", 12, 3, &rend);
    let b = new_font(&dir, "Arial MT.mxf", 12, 3, &rend);
    a.lock_surface_for_font_use(FontSurface::Buffer(&*ab));
    line(&log, &a, Some(surface(&ab)), Some(r), 4, 6, b"xyz", 0, 0x00FFFFFF, DEFAULT_COLOR, None, None);
    let first: Vec<(i32, i32)> = b"xyz".iter().map(|&ch| r.cached_position(&*a, u32::from(ch)).unwrap()).collect();
    line(&log, &b, Some(surface(&ab)), Some(r), 4, 26, b"xyzw", 0, 0x00FFFFFF, DEFAULT_COLOR, None, None);
    assert_eq!(r.current_font(), None, "B's DrawEnd clears the current font");
    let (before, _) = r.cursor();
    log.take();
    line(&log, &a, Some(surface(&ab)), Some(r), 4, 46, b"xyz", 0, 0x00FFFFFF, DEFAULT_COLOR, None, None);
    let text = log.take();
    let blits: Vec<(i32, i32)> = text
        .lines()
        .filter_map(|l| l.strip_prefix("Blt page src "))
        .map(|l| {
            let v: Vec<i32> = l.split_whitespace().take(2).map(|t| t.parse().unwrap()).collect();
            (v[0], v[1])
        })
        .collect();
    let mut sorted = blits.clone();
    sorted.sort_unstable();
    let mut want = first.clone();
    want.sort_unstable();
    assert_eq!(sorted, want, "A's old positions are blitted from:\n{text}");
    let (after, _) = r.cursor();
    assert_eq!(after.0 - before.0, a.char_width(b"x", 1), "the first glyph's texels are written again:\n{text}");
    assert_eq!(r.current_font(), Some(font_addr(&a)));
    a.unlock_surface_for_font_use(FontSurface::Buffer(&*ab));
}

// ========================================================== part misc

/// `FontSurface::Other` holding the draw-context buffer is the same
/// surface as `FontSurface::Buffer` of it, on both paths (no fixture: the
/// original has one `void*`).
#[test]
fn other_surface_is_the_draw_context_buffer() {
    let Some(dir) = fonts_dir() else { return };
    let _gs = install_screen_colors(32);
    let run = |other: bool, lock_ok: bool| {
        let log = Log::default();
        let rend = new_renderer(&log);
        let c = RecCtx::new(&log, &rend.r, lock_ok);
        let mut mem = vec![0u8; 160 * 40 * 4];
        c.mem.set(mem.as_mut_ptr());
        c.mem_w.set(160);
        c.origin.set((3, 4));
        let ab = new_as_buffer(&c, &new_buffer(160, 40, 9));
        let font = new_font(&dir, "Arta.mxf", 12, 3, &rend);
        let ab_unk: std::rc::Rc<dyn framework::Object> = ab.clone();
        let s = if other { FontSurface::Other(&ab_unk) } else { FontSurface::Buffer(&*ab) };
        line(&log, &font, Some(s), Some(&rend.r), 4, 6, TEXT0, 0, 0xFF3C78B4, DEFAULT_COLOR, None, None);
        log.push(&format!("memory {:016x}\n", fnv(&mem, FNV_INIT)));
        log.take()
    };
    for lock_ok in [false, true] {
        let buffer = run(false, lock_ok);
        assert!(buffer.contains(if lock_ok { "GetOrigin" } else { "Blt page" }));
        assert_eq!(run(true, lock_ok), buffer);
    }
}

// ======================================================= part install

// =========================================================== part e2e
