//! `Window`'s draw interfaces bound to the Graphic crate (`crates/graphic`):
//! PixelBuffer / DrawContextAsBuffer, DrawContext, DrawSystemImpl,
//! FontSysImpl / Font (with DrawFontRenderer as the default renderer)
//! and the `Draw` routines the graphs call, as ported there. With this
//! module the windows draw through the original draw-context code path
//! (engines, software span renderers) and their text through the original
//! fonts.
//!
//! The Graphic objects are wrapped ([`GBuf`], [`GCtx`], [`GFont`],
//! [`GFontSys`]) because `Window` keeps its own copies of the vtable traits (it
//! was written while Graphic's draw context and fonts did not exist yet);
//! the wrappers only forward.
//!
//! HD UI (the owner-sanctioned extension, not original behaviour):
//! [`setup_scaled`] lays the windows out in `w × h` logical pixels as
//! [`setup`] does, and draws them at `scale` physical pixels each, as
//! `testing::setup_scaled` does with the test rasteriser. The screen and
//! every private buffer are Graphic's scaled draw-system buffers
//! (`DrawSystemImpl::create_private_buffer_scaled`): their draw contexts take
//! logical coordinates and rasterize at the physical resolution, blts take
//! each source's scale into account (images, scale-1 Buffers, are
//! stretched), and text drawn by the fonts (whose renderer is Graphic's
//! DrawFontRenderer) keeps its logical metrics with glyphs rendered at
//! the size times the scale. The `Draw` routines that write a buffer's
//! surface directly work on its logical pixels ([`GraphicDrawSupport`]).
//! [`GGraphicSystem::screen_rgba`] gives the physical pixels. Scale 1 is
//! the original.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use framework::math::Rect;
use graphic::draw::{
    DrawContextAsBufferInterface, DrawContextInterface as GContextTrait, DrawFontRenderer, DrawSystemImpl,
};
use graphic::font::{Font, FontInterface as GFontTrait, FontRenderer, FontSurface, FontSysImpl};
use graphic::{BufferColorType, BufferInterface as GBufferTrait, PixelBuffer};

use crate::draw::{
    BufferInterface, DrawContextInterface, DrawSystemInterface, FontInterface, FontSysInterface, GraphicSystemInterface,
};
use crate::types::Point;
use framework::cast::*;

/// What changed on the screen surface since [`GGraphicSystem::take_damage`] (port plumbing, not in the
/// original: the compositor's frame commit compares only these pixels, `avenue::platform::frame::commit`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Damage {
    /// No write reached the screen: nothing to compare.
    None,
    /// Something unknown changed (first frame, resize, a routine that writes the surface directly).
    All,
    /// The union of the written rectangles, in physical pixels (`left, top, right, bottom`, clamped to the screen).
    Rect(Rect),
}

/// Port plumbing: the most disjoint rectangles the screen's damage keeps; one more makes the pair whose union
/// grows the least merge ([`add_damage_rect`]). Two small widgets in opposite corners stay two rectangles.
pub const MAX_DAMAGE_RECTS: usize = 16;

/// Port plumbing (no original counterpart: damage feeds the front end's frame commit only, the paint order and
/// the pixels are untouched): adds `r` to `rects`, a list of rectangles at least `near` pixels apart. `r` is
/// merged with every rectangle it overlaps or comes within `near` of (0: touching), repeatedly, so the list stays
/// disjoint; past `max` the pair whose bounding box adds the least area is merged, so far-apart rectangles survive
/// a busy frame. The union of the list always covers every rectangle added. Empty rectangles are ignored.
pub fn add_damage_rect(rects: &mut Vec<Rect>, mut r: Rect, near: i32, max: usize) {
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    // The common case: a draw call repeats a clip rect already covered.
    if rects.iter().any(|o| o.left <= r.left && o.top <= r.top && o.right >= r.right && o.bottom >= r.bottom) {
        return;
    }
    while let Some(i) = rects.iter().position(|o| rects_near(o, &r, near)) {
        r = rect_union(&rects.swap_remove(i), &r);
    }
    rects.push(r);
    while rects.len() > max.max(1) {
        let area = |a: &Rect| i64::from(a.right - a.left) * i64::from(a.bottom - a.top);
        let mut best = (i64::MAX, 0, 1);
        for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                let grow = area(&rect_union(&rects[i], &rects[j])) - area(&rects[i]) - area(&rects[j]);
                if grow < best.0 {
                    best = (grow, i, j);
                }
            }
        }
        let (_, i, j) = best;
        let b = rects.swap_remove(j);
        let mut m = rect_union(&rects.swap_remove(i), &b);
        // The merged box may now reach others: absorb them so the list stays disjoint.
        while let Some(k) = rects.iter().position(|o| rects_near(o, &m, near)) {
            m = rect_union(&rects.swap_remove(k), &m);
        }
        rects.push(m);
    }
}

fn rect_union(a: &Rect, b: &Rect) -> Rect {
    Rect::new(a.left.min(b.left), a.top.min(b.top), a.right.max(b.right), a.bottom.max(b.bottom))
}

/// Whether `a` and `b` overlap or are at most `near` pixels apart on both axes (0: sharing an edge).
fn rects_near(a: &Rect, b: &Rect, near: i32) -> bool {
    a.left <= b.right + near && b.left <= a.right + near && a.top <= b.bottom + near && b.top <= a.bottom + near
}

/// The screen's identity and its accumulated damage, in logical pixels. One screen per thread (the game thread
/// owns the graphic system); [`GGraphicSystem::install_scaled`] resets it.
struct ScreenTrack {
    /// `Rc::as_ptr` of the screen buffer, to tell writes to the screen from writes to a private buffer.
    id: *const (),
    all: bool,
    /// Disjoint rectangles (overlapping or touching writes merged), at most [`MAX_DAMAGE_RECTS`].
    rects: Vec<Rect>,
}

impl ScreenTrack {
    const fn new(id: *const ()) -> ScreenTrack {
        ScreenTrack { id, all: true, rects: Vec::new() }
    }
}

thread_local! {
    static SCREEN: RefCell<ScreenTrack> = const { RefCell::new(ScreenTrack::new(std::ptr::null())) };
}

fn buf_id(b: &Rc<dyn GBufferTrait>) -> *const () {
    Rc::as_ptr(b).cast::<()>()
}

/// True when `b` is the screen buffer.
fn is_screen(b: &Rc<dyn GBufferTrait>) -> bool {
    let id = buf_id(b);
    // `try_with`: the track owns a list, so it has a TLS destructor; buffers dropped after it (thread exit) are
    // not the screen any more.
    SCREEN.try_with(|s| !id.is_null() && s.borrow().id == id).unwrap_or(false)
}

/// Adds `r` (logical pixels, the area a write can change) to the screen's damage.
fn mark_screen(r: &Rect) {
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let _ = SCREEN.try_with(|s| {
        let mut s = s.borrow_mut();
        if !s.all {
            add_damage_rect(&mut s.rects, *r, 0, MAX_DAMAGE_RECTS);
        }
    });
}

fn mark_screen_all() {
    let _ = SCREEN.try_with(|s| {
        let mut s = s.borrow_mut();
        s.all = true;
        s.rects.clear();
    });
}

/// A Graphic buffer as a `Window` buffer.
#[derive(Clone)]
pub struct GBuf(pub Rc<dyn GBufferTrait>);

impl GBuf {
    /// Reports a write of `r` (logical pixels, in the coordinates of the call) when this buffer is the screen.
    /// The screen is the draw system's buffer view of a draw context: its fills, blits, points and lines go through
    /// that context, which moves them by its origin and clips them to its clip rect. A window's paint calls the
    /// buffer with coordinates relative to itself while the plot has the context offset to the window, so the area
    /// reported is `r` placed the same way ([`bounded_damage`]), where the pixels actually land.
    fn damage(&self, r: &Rect) {
        if is_screen(&self.0) {
            let placed = match self.as_buffer_obj().and_then(|b| b.peek_context()) {
                Some(ctx) => bounded_damage(&ctx.get_clip_rect(), ctx.get_origin(), r),
                None => *r,
            };
            mark_screen(&placed);
        }
    }
    fn damage_all(&self) {
        if is_screen(&self.0) {
            mark_screen_all();
        }
    }
    fn ctx(&self, c: Rc<dyn GContextTrait>) -> Rc<dyn DrawContextInterface> {
        Rc::new(GCtx(c, std::cell::Cell::new(is_screen(&self.0))))
    }
    fn as_buffer_obj(&self) -> Option<Rc<dyn DrawContextAsBufferInterface>> {
        self.0.as_draw_context_buffer()
    }
}

/// Reports `r` (in the coordinates of the call, as a blit's destination rectangle on `dst` is given) as written on
/// `dst` by a draw that went to its Graphic buffer directly ([`BufferInterface::graphic_buffer`]), past the
/// wrapper's own damage report. Nothing when `dst` is not the screen. Damage only feeds the front end's frame
/// commit (which tiles it uploads, which part of the 3D view's hole it clears); the pixels and the paint order are
/// untouched.
pub fn note_direct_write(dst: &dyn BufferInterface, r: &Rect) {
    if let Some(g) = dst.graphic_buffer() {
        GBuf(g).damage(r);
    }
}

/// The Graphic buffer behind a `Window` buffer ([`BufferInterface::graphic_buffer`]); None for a buffer
/// that is not Graphic's.
fn unwrap_src(b: &dyn BufferInterface) -> Option<Rc<dyn GBufferTrait>> {
    b.graphic_buffer()
}

/// [`unwrap_src`] for the destination of an `Draw` routine that writes the surface directly: the area it
/// changes is not bounded here, so a screen destination is all damaged.
fn unwrap_dst(b: &dyn BufferInterface) -> Option<Rc<dyn GBufferTrait>> {
    let g = unwrap_src(b)?;
    if is_screen(&g) {
        mark_screen_all();
    }
    Some(g)
}

impl BufferInterface for GBuf {
    fn graphic_buffer(&self) -> Option<Rc<dyn GBufferTrait>> {
        Some(self.0.clone())
    }
    fn init(&self, width: u32, height: u32, color_type: u32) -> bool {
        self.damage_all();
        self.0.init(width, height, BufferColorType::of(color_type))
    }
    fn shutdown(&self) -> bool {
        self.damage_all();
        self.0.shutdown()
    }
    fn uninitialize(&self) -> bool {
        self.damage_all();
        self.0.uninitialize()
    }
    framework::delegate! { to self.0;
        fn lock(&self, flags: u32) -> bool;
        fn unlock(&self, flags: u32) -> bool;
        fn is_locked(&self) -> bool;
        fn width(&self) -> u32;
        fn height(&self) -> u32;
        fn get_buffer_area(&self) -> Rect;
    }
    fn get_color_type(&self) -> u32 {
        self.0.get_color_type().color_type
    }
    framework::delegate! { to self.0;
        fn get_bits_per_pixel(&self) -> u32;
        fn get_bytes_per_pixel(&self) -> u32;
        fn get_pixel(&self, x: u32, y: u32) -> u32;
        fn set_transparency(&self, color: u32);
        fn get_transparency(&self) -> bool;
        fn is_pixel_transparent(&self, x: u32, y: u32) -> bool;
        fn get_transparent_color(&self) -> Option<u32>;
        fn remove_transparency(&self);
    }
    fn fill(&self, color: u32, rect: &Rect, clip: Option<&Rect>) -> bool {
        self.damage(rect);
        self.0.fill(color, rect, clip)
    }
    fn fill_all(&self, color: u32, clip: Option<&Rect>) -> bool {
        self.damage_all();
        self.0.fill_all(color, clip)
    }
    fn set_pixel(&self, x: u32, y: u32, value: u32) {
        self.damage(&Rect::new(x.cast_signed(), y.cast_signed(), x.cast_signed() + 1, y.cast_signed() + 1));
        self.0.set_pixel(x, y, value);
    }
    fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, thickness: u32) -> bool {
        // The line's box grown by the thickness (a thick line spreads on both sides of its ends).
        let t = thickness.cast_signed().max(1);
        self.damage(&Rect::new(x1.min(x2) - t, y1.min(y2) - t, x1.max(x2) + t + 1, y1.max(y2) + t + 1));
        self.0.draw_line(x1, y1, x2, y2, color, thickness)
    }
    fn blt(&self, src: &dyn BufferInterface, src_rect: &Rect, dst_rect: &Rect, clip: Option<&Rect>) -> bool {
        self.damage(dst_rect);
        match unwrap_src(src) {
            Some(s) => self.0.blt(s.as_ref(), src_rect, dst_rect, clip),
            None => false,
        }
    }
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32 {
        self.0.convert_rgb_value_to_native(r, g, b)
    }
    fn convert_native_value_to_rgb(&self, value: u32) -> (u8, u8, u8) {
        self.0.convert_native_value_to_rgb(value).unwrap_or((0, 0, 0))
    }
    fn convert_rgba_value_to_native(&self, r: u8, g: u8, b: u8, a: u8) -> u32 {
        self.0.convert_rgba_value_to_native(r, g, b, a)
    }
    fn convert_native_value_to_rgba(&self, value: u32) -> (u8, u8, u8, u8) {
        self.0.convert_native_value_to_rgba(value).unwrap_or((0, 0, 0, 0))
    }
    fn is_ready(&self) -> bool {
        self.0.is_ready()
    }
    /// The interface lookup `(-1422914773)->GetContext()`: only the draw system's
    /// private buffers (DrawContextAsBuffer) have one.
    fn draw_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        self.as_buffer_obj()?.get_context().map(|c| self.ctx(c))
    }
    fn lock_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        self.as_buffer_obj()?.lock_context().map(|c| self.ctx(c))
    }
    fn unlock_context(&self) {
        if let Some(a) = self.as_buffer_obj() {
            a.unlock_context();
        }
    }
    fn set_shade_color(&self, r: u8, g: u8, b: u8, a: u8) -> bool {
        // The buffer's shade part; a draw context's buffer view forwards to the buffer it wraps.
        // A buffer with no shade part refuses.
        self.0.query_set_shade_color(r, g, b, a).unwrap_or(false)
    }
    fn get_shade_color(&self) -> Option<(u8, u8, u8, u8)> {
        self.0.query_shade_color()
    }
}

/// A Graphic draw context as a `Window` draw context.
/// The second field tells whether the context draws into the screen: then each drawing call reports the context's clip rect (absolute logical pixels, every output is clipped to it) as damage.
pub struct GCtx(pub Rc<dyn GContextTrait>, pub std::cell::Cell<bool>);

impl GCtx {
    /// Reports the area a drawing call can change: the clip rect.
    fn damage(&self) {
        if self.1.get() {
            mark_screen(&self.0.get_clip_rect());
        }
    }

    /// Reports the area a fill or blit of `rect` (context coordinates) can change: the clip rect intersected with `rect` moved by the context's origin ([`bounded_damage`]).
    /// Damage only feeds the front end's frame commit; the pixels and the paint order are untouched. Presenting a private buffer to the screen resets the clip to the whole canvas, so reporting the clip made every present a full-screen damage: the frame path then cleared the whole 3D hole and compared the whole screen every city frame (about 19% of the game thread in a live profile), although only the window's own rectangle had been written.
    fn damage_rect(&self, rect: &Rect) {
        if self.1.get() {
            mark_screen(&bounded_damage(&self.0.get_clip_rect(), self.0.get_origin(), rect));
        }
    }
}

/// The screen area a fill of `rect` (context coordinates) drawn with the origin `origin` (the context's truncated offset) and the clip `clip` (absolute) can change: `rect` moved by `origin`, grown by one pixel on every side (an offset with a fraction, an edge pixel a span rounds outwards), intersected with `clip`. Every pixel the context writes for a `Fill`, `Blt` or `BltTiled` (each a `FILL_RECT` of the destination with a blit source, clipped to the clip rect) lies inside it. Empty when nothing is written.
pub fn bounded_damage(clip: &Rect, origin: (i32, i32), rect: &Rect) -> Rect {
    let (ox, oy) = origin;
    let moved = Rect::new(
        rect.left.saturating_add(ox).saturating_sub(1),
        rect.top.saturating_add(oy).saturating_sub(1),
        rect.right.saturating_add(ox).saturating_add(1),
        rect.bottom.saturating_add(oy).saturating_add(1),
    );
    Rect::new(
        clip.left.max(moved.left),
        clip.top.max(moved.top),
        clip.right.min(moved.right),
        clip.bottom.min(moved.bottom),
    )
}

impl DrawContextInterface for GCtx {
    framework::delegate! { to self.0;
        fn push_transform(&self);
        fn clip_reset(&self);
        fn clip(&self, rect: &Rect);
        fn clip_absolute(&self, rect: &Rect);
    }
    fn offset(&self, p: Point) {
        self.0.offset(p.x, p.y);
    }
    fn offset_absolute(&self, p: Point) {
        self.0.offset_absolute(p.x, p.y);
    }
    framework::delegate! { to self.0;
        fn pop_transform(&self);
        fn push_state(&self);
        fn pop_state(&self);
        fn get_canvas_area(&self) -> Rect;
        fn get_clip_rect(&self) -> Rect;
    }
    fn get_origin(&self) -> Point {
        let (x, y) = self.0.get_origin();
        Point::new(x, y)
    }
    fn get_transform_stack_depth(&self) -> u32 {
        self.0.get_transform_stack_depth().cast_unsigned()
    }
    fn is_target_attached(&self) -> bool {
        self.0.is_target_attached()
    }
    fn set_target(&self, target: Option<Rc<dyn BufferInterface>>) -> bool {
        let t = target.as_deref().and_then(unwrap_src);
        let ok = t.is_some() || target.is_none();
        self.1.set(t.as_ref().is_some_and(is_screen));
        self.0.set_target(t);
        ok
    }
    framework::delegate! { to self.0;
        fn reset_to_default_state(&self);
        fn set_color(&self, color: u32);
    }
    fn set_color2(&self, index: u32, color: u32) {
        self.0.set_color_index(index, color);
    }
    framework::delegate! { to self.0;
        fn set_alpha_blend(&self, mode: i32);
        fn set_blt_modulate(&self, on: bool);
        fn set_antialiasing(&self, on: bool);
        fn set_line_thickness(&self, thickness: f32);
        fn clear_gradient(&self);
        fn set_gradient_transform(&self, matrix: Option<&[[f32; 4]; 3]>, x: f32, y: f32);
        fn clear_blt(&self);
    }
    fn set_blt(&self, source: Option<Rc<dyn BufferInterface>>, ox: f32, oy: f32, sx: f32, sy: f32) {
        let s = source.as_deref().and_then(unwrap_src);
        self.0.set_blt(s.as_ref(), ox, oy, sx, sy);
    }
    framework::delegate! { to self.0;
        fn clear_blt_tiling(&self);
        fn set_blt_tiling(&self, rect: &Rect);
    }
    fn clear(&self) {
        self.damage();
        self.0.clear();
    }
    fn point(&self, x: i32, y: i32) {
        self.damage();
        self.0.point(x, y);
    }
    fn line(&self, x1: i32, y1: i32, x2: i32, y2: i32) {
        self.damage();
        self.0.line(x1, y1, x2, y2);
    }
    fn fill(&self, rect: &Rect) {
        self.damage_rect(rect);
        self.0.fill(rect);
    }
    fn ellipse(&self, l: i32, t: i32, r: i32, b: i32) {
        self.damage();
        self.0.ellipse(l, t, r, b);
    }
    fn fill_ellipse(&self, l: i32, t: i32, r: i32, b: i32) {
        self.damage();
        self.0.fill_ellipse(l, t, r, b);
    }
    fn blt(&self, src: &Rc<dyn BufferInterface>, src_rect: &Rect, dst_rect: &Rect) {
        self.damage_rect(dst_rect);
        if let Some(s) = unwrap_src(src.as_ref()) {
            self.0.blt(&s, src_rect, dst_rect);
        }
    }
    fn blt_tiled(&self, src: &Rc<dyn BufferInterface>, src_rect: &Rect, dst_rect: &Rect, ox: i32, oy: i32) {
        self.damage_rect(dst_rect);
        if let Some(s) = unwrap_src(src.as_ref()) {
            self.0.blt_tiled(&s, src_rect, dst_rect, ox, oy);
        }
    }
    framework::delegate! { to self.0;
        fn flush(&self);
        fn is_suspended(&self) -> bool;
        fn suspend(&self);
        fn resume(&self);
    }
    fn draw(&self, op: u32, coords: &[f32]) {
        self.damage();
        self.0.draw(op, coords, (coords.len() / 2).trunc::<i32>());
    }
    fn draw_no_transform(&self, op: u32, coords: &[f32]) {
        self.damage();
        self.0.draw_no_transform(op, coords, (coords.len() / 2).trunc::<i32>());
    }
    fn graphic_context(&self) -> Option<Rc<dyn GContextTrait>> {
        Some(self.0.clone())
    }
}

/// The draw system's tick service, as the framework drives it: the draw system's init adds it to the framework tick and its shutdown removes it. It holds the draw system weakly (the draw system holds the closure that registers this). Only its `OnTick` is called by the framework with the tick; it is also the draw system's entry in the framework's service list ([`wire_draw_system_tick`]: added when the director starts, with service id -349264949 and priority 1500000), whose Init has already run once `Window`'s setup has run.
pub struct DrawSystemTick {
    system: Weak<DrawSystemImpl>,
    service_id: std::cell::Cell<u32>,
    running: std::cell::Cell<bool>,
}

impl av_base::Service for DrawSystemTick {
    fn service_id(&self) -> u32 {
        self.service_id.get()
    }
    fn set_service_id(&self, id: u32) {
        self.service_id.set(id);
    }
    fn service_priority(&self) -> i32 {
        self.system.upgrade().map_or(0, |s| s.service_priority())
    }
    /// Tick priority 0, as for every system service (this is the overload the framework dispatches through, not the const one).
    fn service_tick_priority(&self) -> i32 {
        0
    }
    fn is_service_running(&self) -> bool {
        self.running.get()
    }
    fn set_service_running(&self, running: bool) {
        self.running.set(running);
    }
    fn init(&self) -> bool {
        // Window's setup has already run the draw system's init (a second init would add a second factory).
        self.system.upgrade().is_some_and(|s| s.is_running() || s.init())
    }
    fn shutdown(&self) -> bool {
        self.system.upgrade().is_some_and(|s| s.shutdown())
    }
    /// Tick entry point of the draw system.
    fn on_tick(&self, n: u32) -> bool {
        self.system.upgrade().is_none_or(|s| s.on_tick(n))
    }
    fn on_idle(&self, _n: u32) -> bool {
        true
    }
}

/// Hands `ds` the framework's `AddToTick` / `RemoveFromTick`
/// ([`DrawSystemImpl::set_framework_tick`]): `GetFramework()` is
/// [`av_base::Framework::current`]; with no framework (the window tests)
/// nothing is registered.
pub fn wire_draw_system_tick(ds: &Rc<DrawSystemImpl>) {
    let svc: Rc<DrawSystemTick> = Rc::new(DrawSystemTick {
        system: Rc::downgrade(ds),
        service_id: std::cell::Cell::new(ds.service_id()),
        running: std::cell::Cell::new(false),
    });
    // Registers the draw system as a framework system service when the director starts (service id eb2ea3cb).
    if let Some(fw) = av_base::Framework::current() {
        let me: av_base::ServiceRef = svc.clone();
        fw.add_system_service(me);
    }
    ds.set_framework_tick(Some(Rc::new(move |add| {
        let Some(fw) = av_base::Framework::current() else { return };
        let me: av_base::ServiceRef = svc.clone();
        if add {
            fw.add_to_tick(me);
        } else {
            fw.remove_from_tick(&me);
        }
    })));
}

/// Creates a private buffer at the screen's scale for the draw-system slot (HD UI; a scale of 1 is the unscaled behaviour).
pub struct GDrawSystem {
    pub system: Rc<DrawSystemImpl>,
    pub scale: u32,
}

impl DrawSystemInterface for GDrawSystem {
    fn create_private_buffer(&self, width: i32, height: i32, color_type: u32) -> Option<Rc<dyn BufferInterface>> {
        // Window asks for color type 1 ("native"). The private buffer is initialised with it, and native is resolved to ARGB8888/32 when the screen depth is above 16 (the screen here is 32-bit). The private buffer keeps the alpha of what is blitted into it (PNG controls), and presenting blends with it.
        let ct =
            if color_type == crate::draw::color_type::NATIVE { crate::draw::color_type::ARGB8888 } else { color_type };
        self.system
            .create_private_buffer_scaled(width, height, ct, self.scale)
            .map(|b| Rc::new(GBuf(b)) as Rc<dyn BufferInterface>)
    }
}

/// `GS()` for `Window` on top of Graphic's software path: the screen is a
/// draw-system private buffer (DrawContextAsBuffer over an X8R8G8B8
/// PixelBuffer), so windows draw with DrawContext and its software
/// engine. (The game's screen buffer is `SimGL`'s ScreenBuffer.)
pub struct GGraphicSystem {
    pub draw_system: Rc<DrawSystemImpl>,
    /// The screen, `w × h` logical pixels ([`GGraphicSystem::screen`]); replaced by
    /// [`GGraphicSystem::resize_screen`] when the canvas takes the size the graphic system chose.
    screen: RefCell<Rc<dyn GBufferTrait>>,
    /// HD UI: physical pixels per logical pixel of the screen and the
    /// private buffers.
    pub scale: u32,
    /// Exists only in Avenue: the screen is the front end's UI layer
    /// ([`GGraphicSystem::set_alpha_layer`]).
    alpha_layer: std::cell::Cell<bool>,
}

impl GGraphicSystem {
    /// Creates and registers the draw system, makes a `w × h` X8R8G8B8
    /// screen and installs both as `Window`'s `GS()` and draw system, the
    /// Graphic `Draw` routines, and the font system ([`GFontSys::install`],
    /// once the draw system service is there: the default font renderer
    /// is only made with one).
    pub fn install(w: u32, h: u32) -> Option<Rc<GGraphicSystem>> {
        GGraphicSystem::install_scaled(w, h, 1)
    }

    /// HD UI: [`GGraphicSystem::install`] with a screen of `w × h` logical
    /// pixels drawn at `scale` (and private buffers at the same scale).
    pub fn install_scaled(w: u32, h: u32, scale: u32) -> Option<Rc<GGraphicSystem>> {
        let scale = scale.max(1);
        let ds = DrawSystemImpl::new();
        wire_draw_system_tick(&ds);
        ds.init();
        graphic::draw::system::register_draw_system(&ds);
        let screen = ds.create_private_buffer_scaled(
            w.cast_signed(),
            h.cast_signed(),
            crate::draw::color_type::XRGB8888,
            scale,
        )?;
        SCREEN.with(|t| *t.borrow_mut() = ScreenTrack::new(buf_id(&screen)));
        let gs = Rc::new(GGraphicSystem {
            draw_system: ds.clone(),
            screen: RefCell::new(screen),
            scale,
            alpha_layer: std::cell::Cell::new(false),
        });
        crate::services::set_gs(Some(gs.clone()));
        crate::services::set_draw_system(Some(Rc::new(GDrawSystem { system: ds, scale })));
        crate::controls::graph::rzdraw::set_rz_draw_support(Some(Rc::new(GraphicDrawSupport)));
        GFontSys::install();
        Some(gs)
    }

    /// The screen buffer (`w × h` logical pixels).
    pub fn screen(&self) -> Rc<dyn GBufferTrait> {
        self.screen.borrow().clone()
    }

    /// The screen becomes a new `w × h` buffer of the same color type and scale. The front end calls it when the canvas initialises at its chosen size (the canvas rect). Nothing is drawn before that point, so no content is carried over. Same size: nothing.
    pub fn resize_screen(&self, w: u32, h: u32) -> bool {
        let cur = self.screen();
        if (cur.width(), cur.height()) == (w, h) {
            return true;
        }
        let Some(screen) = self.draw_system.create_private_buffer_scaled(
            w.cast_signed(),
            h.cast_signed(),
            crate::draw::color_type::XRGB8888,
            self.scale,
        ) else {
            return false;
        };
        if self.alpha_layer.get() {
            screen.set_alpha_layer(true);
        }
        SCREEN.with(|t| *t.borrow_mut() = ScreenTrack::new(buf_id(&screen)));
        *self.screen.borrow_mut() = screen;
        true
    }

    /// Port plumbing: what was written to the screen since the last call, and resets it (the first call, a
    /// resize and any write the wrappers cannot bound give [`Damage::All`]). Every write path that goes
    /// through [`GBuf`], [`GCtx`] and [`GraphicDrawSupport`] reports its area; code that locks the surface itself
    /// ([`GGraphicSystem::with_screen_bits`]) calls [`GGraphicSystem::mark_damage`] for what it writes.
    ///
    /// [`Damage::Rect`] is the bounding box of the rectangles [`GGraphicSystem::take_damage_rects`] keeps apart.
    pub fn take_damage(&self) -> Damage {
        self.take_damage_inner(None)
    }

    /// [`GGraphicSystem::take_damage`] keeping the written areas apart: `out` (cleared first) gets the disjoint
    /// rectangles (physical pixels, clamped to the screen, at most [`MAX_DAMAGE_RECTS`]) whose union covers every
    /// write, so two small widgets in opposite corners are two small rectangles, not one box over the screen.
    /// Returns what [`GGraphicSystem::take_damage`] would: `out` is empty for `All` and `None`, and its bounding
    /// box for `Rect`. No allocation once `out` has the capacity.
    pub fn take_damage_rects(&self, out: &mut Vec<Rect>) -> Damage {
        out.clear();
        self.take_damage_inner(Some(out))
    }

    fn take_damage_inner(&self, mut out: Option<&mut Vec<Rect>>) -> Damage {
        let (w, h) = self.physical_size();
        let s = self.scale.max(1).cast_signed();
        let c = |v: i32, max: u32| v.saturating_mul(s).clamp(0, max.cast_signed());
        SCREEN
            .try_with(|t| {
                let mut t = t.borrow_mut();
                if std::mem::replace(&mut t.all, false) {
                    t.rects.clear();
                    return Damage::All;
                }
                let mut bounds: Option<Rect> = None;
                for r in &t.rects {
                    let p = Rect::new(c(r.left, w), c(r.top, h), c(r.right, w), c(r.bottom, h));
                    if p.right <= p.left || p.bottom <= p.top {
                        continue;
                    }
                    bounds = Some(bounds.map_or(p, |b| rect_union(&b, &p)));
                    if let Some(o) = out.as_deref_mut() {
                        o.push(p);
                    }
                }
                t.rects.clear();
                bounds.map_or(Damage::None, Damage::Rect)
            })
            .unwrap_or(Damage::All)
    }

    /// Adds a rectangle of logical pixels written through the surface bits to the damage.
    pub fn mark_damage(&self, r: &Rect) {
        mark_screen(r);
    }

    /// Adds the whole screen to the damage.
    pub fn mark_damage_all(&self) {
        mark_screen_all();
    }

    /// Exists only in Avenue: plumbing for the front end's GPU frame
    /// (`graphic::wgpu_driver::compositor`): the screen becomes the UI layer, an X8R8G8B8 buffer
    /// whose alpha byte is coverage; a screen made by [`GGraphicSystem::resize_screen`] keeps it.
    /// The colours the GUI draws are the same; the alpha byte tells the compositor where the 3D
    /// shows through. Off (the original's screen) unless the front end asks.
    pub fn set_alpha_layer(&self, on: bool) -> bool {
        self.alpha_layer.set(on);
        mark_screen_all();
        self.screen().set_alpha_layer(on)
    }

    /// See [`GGraphicSystem::set_alpha_layer`].
    pub fn is_alpha_layer(&self) -> bool {
        self.alpha_layer.get()
    }

    /// The screen's physical pixels as stored (X8R8G8B8 words, B G R A bytes; with the layer on
    /// the alpha byte is coverage), locked for `f`: (bits, stride in bytes, width, height).
    /// None when the surface is not a 32-bit one with a positive stride.
    pub fn with_screen_bits<R>(&self, f: impl FnOnce(&mut [u8], usize, u32, u32) -> R) -> Option<R> {
        let src = self.physical_screen();
        let (w, h) = (src.width(), src.height());
        src.lock(0x800);
        let bits = src.get_color_surface_bits();
        let stride = src.get_color_surface_stride();
        let r = if !bits.is_null() && src.get_bytes_per_pixel() == 4 && stride > 0 && h > 0 {
            let len = stride.wrap::<usize>() * (h as usize - 1) + w as usize * 4;
            // SAFETY: the locked surface holds `h` rows of `stride` bytes, the last at least `w`
            // pixels long; nothing else touches it during `f` (this thread holds the lock).
            Some(f(unsafe { std::slice::from_raw_parts_mut(bits, len) }, stride.wrap::<usize>(), w, h))
        } else {
            None
        };
        src.unlock(0x800);
        r
    }

    /// The buffer holding the screen's physical pixels: the screen itself
    /// at scale 1, the buffer it wraps at a larger scale.
    fn physical_screen(&self) -> Rc<dyn GBufferTrait> {
        let screen = self.screen();
        if self.scale > 1
            && let Some(b) = screen.as_draw_context_buffer().and_then(|a| a.buffer())
        {
            return b;
        }
        screen
    }

    /// The screen's size in physical pixels (its logical size times the
    /// scale).
    pub fn physical_size(&self) -> (u32, u32) {
        let b = self.physical_screen();
        (b.width(), b.height())
    }

    /// The screen as RGBA bytes: its physical pixels, row by row.
    pub fn screen_rgba(&self) -> Vec<u8> {
        let src = self.physical_screen();
        let (w, h) = (src.width(), src.height());
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        src.lock(0x800);
        // Port (speed): a 32-bit X8R8G8B8 surface is read row by row from the bits its Lock
        // describes (ConvertNativeValueToRGB of type 8/9 is the low three bytes); GetPixel per
        // pixel re-locks the context each time.
        let bits = src.get_color_surface_bits();
        let stride = src.get_color_surface_stride() as isize;
        let screen = self.screen();
        if !bits.is_null() && src.get_bytes_per_pixel() == 4 && matches!(screen.get_color_type().color_type, 8 | 9) {
            for y in 0..h {
                // SAFETY: row y of the locked w × h surface.
                let row_ptr = unsafe { bits.offset(y.wrap::<isize>() * stride) };
                #[allow(
                    clippy::cast_ptr_alignment,
                    reason = "aligned by construction: the surface bits are 4-byte aligned"
                )]
                // SAFETY: the row holds `w` pixels (4 bytes each); the surface bits are 4-byte aligned for 32-bit formats.
                let row = unsafe { std::slice::from_raw_parts(row_ptr as *const u32, w as usize) };
                for &v in row {
                    out.extend_from_slice(&[(v >> 16).trunc::<u8>(), (v >> 8).trunc::<u8>(), v.trunc::<u8>(), 255]);
                }
            }
            src.unlock(0x800);
            return out;
        }
        for y in 0..h {
            for x in 0..w {
                let (r, g, b) = screen.convert_native_value_to_rgb(src.get_pixel(x, y)).unwrap_or((0, 0, 0));
                out.extend_from_slice(&[r, g, b, 255]);
            }
        }
        src.unlock(0x800);
        out
    }
}

impl GraphicSystemInterface for GGraphicSystem {
    fn create_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        Some(Rc::new(GBuf(PixelBuffer::new())))
    }
    fn active_draw_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        Some(Rc::new(GBuf(self.screen())))
    }
    fn show_cursor(&self, _show: bool) -> bool {
        true
    }
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32 {
        self.screen.borrow().convert_rgb_value_to_native(r, g, b)
    }
    fn convert_native_value_to_rgb(&self, value: u32) -> (u8, u8, u8) {
        self.screen.borrow().convert_native_value_to_rgb(value).unwrap_or((0, 0, 0))
    }
}

/// The Graphic routines the graph classes call (`controls::graph::rzdraw`): `FillEllipse`, `DrawFloodFill`, `DrawDrawCircle` and `DrawBltTiled`. A buffer that is not a Graphic buffer cannot reach them; the call then answers false.
/// HD UI: the coordinates are logical on a scaled buffer too. `FillEllipse` (spans drawn with the buffer's Fill) and `DrawBltTiled` (the buffer's draw context) go through buffer calls the scaled buffer takes in logical units; `DrawFloodFill` and `DrawDrawCircle` write the surface directly and run on its logical pixels ([`on_logical_pixels`]).
pub struct GraphicDrawSupport;

/// HD UI: runs an `Draw` routine that reads and writes a buffer's surface
/// directly on the logical pixels of a scaled draw-system buffer: on a
/// scale-1 PixelBuffer of its logical size and color type holding the
/// top-left physical pixel of every logical one, after which the logical
/// pixels the routine changed are written back as whole blocks (the others
/// keep their physical detail). The result is the routine's on the
/// buffer's logical image, as at scale 1. Any other buffer goes to the
/// routine as it is.
fn on_logical_pixels(buf: &dyn GBufferTrait, routine: impl FnOnce(&dyn GBufferTrait) -> bool) -> bool {
    let Some(ab) = buf.as_draw_context_buffer() else { return routine(buf) };
    let s = ab.scale();
    let Some(physical) = ab.buffer().filter(|_| s > 1) else { return routine(buf) };
    let (w, h) = (buf.width(), buf.height());
    let copy = PixelBuffer::new();
    if !GBufferTrait::init(&*copy, w, h, physical.get_color_type()) {
        return false;
    }
    let mut before = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let v = physical.get_pixel(x * s, y * s);
            copy.set_pixel(x, y, v);
            before.push(v);
        }
    }
    let result = routine(&*copy);
    // A write lock, so the buffer's change counter moves as it does when
    // its context draws.
    physical.lock(graphic::buffer::LOCK_WRITE);
    for y in 0..h {
        for x in 0..w {
            let v = copy.get_pixel(x, y);
            if v == before[(y * w + x) as usize] {
                continue;
            }
            for py in y * s..(y + 1) * s {
                for px in x * s..(x + 1) * s {
                    physical.set_pixel(px, py, v);
                }
            }
        }
    }
    physical.unlock(graphic::buffer::LOCK_WRITE);
    result
}

impl crate::controls::graph::rzdraw::DrawSupport for GraphicDrawSupport {
    /// `FillEllipse` returns nothing (void in the binary; no caller reads a
    /// result): true once it ran on a Graphic buffer.
    fn fill_ellipse(&self, buf: &Rc<dyn BufferInterface>, l: i32, t: i32, r: i32, b: i32, color: u32) -> bool {
        let Some(g) = unwrap_dst(buf.as_ref()) else { return false };
        graphic::blt::buffer_extra::fill_ellipse(g.as_ref(), l, t, r, b, color);
        true
    }
    fn flood_fill(&self, buf: &Rc<dyn BufferInterface>, x: i32, y: i32, color: u32) -> bool {
        unwrap_dst(buf.as_ref()).is_some_and(|g| {
            on_logical_pixels(g.as_ref(), |b| graphic::blt::flood_fill::draw_flood_fill(b, x, y, color))
        })
    }
    fn draw_circle(
        &self,
        buf: &Rc<dyn BufferInterface>,
        l: i32,
        t: i32,
        r: i32,
        b: i32,
        color: u32,
        thickness: u32,
    ) -> bool {
        unwrap_dst(buf.as_ref()).is_some_and(|g| {
            on_logical_pixels(g.as_ref(), |buf| {
                graphic::blt::draw_circle::draw_draw_circle(buf, l, t, r, b, color, thickness)
            })
        })
    }
    fn blt_tiled(
        &self,
        dst: &Rc<dyn BufferInterface>,
        src: &Rc<dyn BufferInterface>,
        src_rect: &Rect,
        dst_rect: &Rect,
        ox: i32,
        oy: i32,
        clip: Option<&Rect>,
    ) -> bool {
        match (unwrap_dst(dst.as_ref()), unwrap_src(src.as_ref())) {
            (Some(d), Some(s)) => {
                graphic::blt::draw_extra::draw_blt_tiled(d.as_ref(), s.as_ref(), src_rect, dst_rect, ox, oy, clip)
            }
            _ => false,
        }
    }
}

/// A Graphic font as a `Window` font. Each `Window` slot forwards to the font slot at the same vtable offset. Text is passed as (bytes, length in code page units).
/// A drawing target is the buffer to draw to; the font gets the Graphic buffer inside it ([`FontSurface::Buffer`], the surface its renderer asks for), and a target that is no Graphic buffer is not drawn on (false).
/// HD UI: on a scaled buffer the font's renderer draws the glyphs of a second font of the same face at the size times the scale, where the logical layout puts them; every measuring slot keeps answering the logical font's metrics.
pub struct GFont(pub Rc<Font>);

impl GFont {
    /// `len` of `text`: bytes, or u16 units in code page 16. (FontSysImpl
    /// only makes code page 8 fonts, see `graphic::font::text`.)
    fn units(&self, text: &[u8]) -> u32 {
        let n = text.len();
        (if GFontTrait::get_code_page(&*self.0) == graphic::font::text::CP_UTF16 { n / 2 } else { n }).trunc::<u32>()
    }
}

/// A `IntPoint*` the font reads and writes: `DrawTextLine` starts at it and
/// leaves the pen there, `DrawTextParagraph` takes its x for the first line
/// and stores the end of the last one.
fn with_pos<R>(pos: Option<&mut Point>, f: impl FnOnce(Option<&mut (i32, i32)>) -> R) -> R {
    match pos {
        None => f(None),
        Some(p) => {
            let mut v = (p.x, p.y);
            let r = f(Some(&mut v));
            *p = Point::new(v.0, v.1);
            r
        }
    }
}

impl FontInterface for GFont {
    framework::delegate! { to self.0;
        fn get_name(&self) -> String;
        fn get_style(&self) -> u32;
    }
    /// GetStyle(int): every bit of `style` set.
    fn get_style_bit(&self, style: i32) -> bool {
        self.0.has_style(style.cast_unsigned())
    }
    fn set_style(&self, style: i32, on: bool) {
        self.0.set_style(style.cast_unsigned(), on);
    }
    fn get_size(&self) -> u32 {
        self.0.get_size()
    }
    fn set_size(&self, size: u32) {
        self.0.set_size(size);
    }
    framework::delegate! { to self.0;
        fn get_font_color(&self) -> u32;
        fn get_font_background_color(&self) -> u32;
        fn set_font_color(&self, color: u32, background: u32);
    }
    fn get_antialiasing(&self) -> i32 {
        self.0.get_antialiasing().cast_signed()
    }
    fn set_antialiasing(&self, mode: i32) {
        self.0.set_antialiasing(mode.cast_unsigned());
    }
    framework::delegate! { to self.0;
        fn get_code_page(&self) -> i32;
        fn get_line_height(&self) -> i32;
    }
    fn char_width(&self, text: &[u8]) -> i32 {
        self.0.char_width(text, self.units(text))
    }
    fn char_height(&self, text: &[u8]) -> i32 {
        self.0.char_height(text, self.units(text))
    }
    framework::delegate! { to self.0;
        fn get_size_above_baseline(&self) -> i32;
        fn get_size_below_baseline(&self) -> i32;
    }
    fn get_advance_width(&self, text: &[u8]) -> i32 {
        self.0.get_advance_width(text, self.units(text))
    }
    fn calculate_words_to_fit_in_width(&self, text: &[u8], width: u32, out_width: &mut u32, mode: u32) -> u32 {
        self.0.calculate_words_to_fit_in_width(text, self.units(text), width, Some(out_width), mode)
    }
    fn calculate_chars_to_fit_in_width(&self, text: &[u8], width: u32, out_width: &mut u32) -> u32 {
        self.0.calculate_chars_to_fit_in_width(text, self.units(text), width, Some(out_width))
    }
    fn calculate_number_of_lines(&self, text: &[u8], width: u32) -> u32 {
        self.0.calculate_number_of_lines(text, self.units(text), width)
    }
    /// CalculateWidthOfLines(text, len, height).
    fn calculate_width_of_lines(&self, text: &[u8], height: u32) -> u32 {
        self.0.calculate_width_of_lines(text, self.units(text), height)
    }
    /// CalculateTextArea(text, len, rect, multiLine, fitWidth) returns what
    /// its last store left in eax (a coordinate); `Window`'s slot keeps
    /// whether that is non-zero (no `Window` caller reads it).
    fn calculate_text_area(&self, text: &[u8], rect: &mut Rect, multi_line: bool, fit_width: bool) -> bool {
        self.0.calculate_text_area(text, self.units(text), rect, multi_line, fit_width) != 0
    }
    /// CalculateTextArea(text, len, rect, minWidth, maxWidth, maxHeight).
    fn calculate_text_area_ex(
        &self,
        text: &[u8],
        rect: &mut Rect,
        min_width: i32,
        max_width: i32,
        max_height: i32,
    ) -> bool {
        self.0.calculate_text_area_bounded(text, self.units(text), rect, min_width, max_width, max_height)
    }
    /// `TextArea` returns the width it stored; non-zero here.
    fn text_area(&self, text: &[u8], rect: &mut Rect) -> bool {
        self.0.text_area(text, self.units(text), rect) != 0
    }
    fn get_string_width(&self, text: &[u8]) -> i32 {
        self.0.get_string_width(text, self.units(text)).cast_signed()
    }
    /// GetStringVisibleWidth(text, len, unsigned& visibleLen): the width,
    /// and the length without trailing spaces in `visible_len` (0 first).
    fn get_string_visible_width(&self, text: &[u8], visible_len: &mut u32) -> i32 {
        let (w, n) = self.0.get_string_visible_width(text, self.units(text));
        *visible_len = n;
        w.cast_signed()
    }
    /// FormatForEllipsis(StringInterface& text, const StringInterface& ellipsis,
    /// rect, skip): the first string is the text, cut in place; the second
    /// the ellipsis appended. Returns the text's length before (non-zero).
    fn format_for_ellipsis(&self, text: &mut Vec<u8>, ellipsis: &[u8], rect: &Rect, skip: bool) -> bool {
        self.0.format_for_ellipsis(text, ellipsis, rect, skip) != 0
    }
    /// DrawTextLine(target, x, y, text, len, color, background, clip, pos).
    fn draw_text_line(
        &self,
        target: &Rc<dyn BufferInterface>,
        x: i32,
        y: i32,
        text: &[u8],
        color: u32,
        background: u32,
        clip: Option<&Rect>,
        pos: Option<&mut Point>,
    ) -> bool {
        let Some(b) = unwrap_src(target.as_ref()) else { return false };
        let n = self.units(text);
        with_pos(pos, |p| {
            self.0.draw_text_line(Some(FontSurface::Buffer(b.as_ref())), x, y, text, n, color, background, clip, p)
        })
    }
    /// DrawTextParagraph(target, rect, text, len, align, color, background,
    /// clip, pos). The "2003 Electronic Arts" step is the font's: the text
    /// `Window` hands over is drawn as given.
    fn draw_text_paragraph(
        &self,
        target: &Rc<dyn BufferInterface>,
        rect: &Rect,
        text: &[u8],
        align: i32,
        color: u32,
        background: u32,
        clip: Option<&Rect>,
        pos: Option<&mut Point>,
    ) -> bool {
        let Some(b) = unwrap_src(target.as_ref()) else { return false };
        let n = self.units(text);
        with_pos(pos, |p| {
            self.0.draw_text_paragraph(
                Some(FontSurface::Buffer(b.as_ref())),
                rect,
                text,
                n,
                align,
                color,
                background,
                clip,
                p,
            )
        })
    }
    /// The caller's text goes to the font's in-place `DrawTextParagraph`, which rewrites the notice and lays out the text knowing it found it, with or without a target.
    fn draw_text_paragraph_in_place(
        &self,
        target: Option<&Rc<dyn BufferInterface>>,
        rect: &Rect,
        text: &mut [u8],
        align: i32,
        color: u32,
        background: u32,
        clip: Option<&Rect>,
        pos: Option<&mut Point>,
    ) -> bool {
        let n = self.units(text);
        let src = target.and_then(|t| unwrap_src(t.as_ref()));
        let surface = src.as_ref().map(|b| FontSurface::Buffer(b.as_ref()));
        with_pos(pos, |p| {
            self.0.draw_text_paragraph_in_place(surface, rect, text, n, align, color, background, clip, p)
        })
    }
    fn lock_surface_for_font_use(&self, target: &Rc<dyn BufferInterface>) -> bool {
        unwrap_src(target.as_ref()).is_some_and(|b| self.0.lock_surface_for_font_use(FontSurface::Buffer(b.as_ref())))
    }
    fn unlock_surface_for_font_use(&self, target: &Rc<dyn BufferInterface>) -> bool {
        unwrap_src(target.as_ref()).is_some_and(|b| self.0.unlock_surface_for_font_use(FontSurface::Buffer(b.as_ref())))
    }
    fn graphic_font(&self) -> Option<Rc<Font>> {
        Some(self.0.clone())
    }
}

/// The game's GameData/Fonts: `AVENUE_FONTS_DIR`, else the `Fonts` folder of the game data
/// directory (`AVENUE_GAMEDATA`, else the Steam install); None when it is not a directory.
pub fn game_fonts_dir() -> Option<PathBuf> {
    let p = match std::env::var_os("AVENUE_FONTS_DIR") {
        Some(p) => PathBuf::from(p),
        None => fonts_dir_in(&framework::install_dir::game_data_dir()?),
    };
    p.is_dir().then_some(p)
}

/// The `Fonts` folder of `data`, whatever the case of its name (Linux file systems tell cases apart).
fn fonts_dir_in(data: &std::path::Path) -> PathBuf {
    let exact = data.join("Fonts");
    if exact.is_dir() {
        return exact;
    }
    std::fs::read_dir(data)
        .ok()
        .and_then(|rd| rd.flatten().find(|e| e.file_name().eq_ignore_ascii_case("Fonts")))
        .map_or(exact, |e| e.path())
}

#[cfg(test)]
mod fonts_dir_tests {
    #[test]
    fn fonts_folder_is_found_in_any_case() {
        let root = std::env::temp_dir().join(format!("av-win-fonts-case-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("fonts")).unwrap();
        let found = super::fonts_dir_in(&root);
        assert!(found.is_dir());
        assert!(found.file_name().unwrap().eq_ignore_ascii_case("Fonts"));
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// The Graphic font system as `Window`'s font service (looked up by service ids 543635808, 6764896). Its slots are the font system's own.
pub struct GFontSys {
    pub sys: Rc<FontSysImpl>,
    /// The `Window` font made for each Font handed out.
    fonts: RefCell<Vec<Weak<GFont>>>,
}

impl GFontSys {
    pub fn new(sys: Rc<FontSysImpl>) -> Rc<GFontSys> {
        Rc::new(GFontSys { sys, fonts: RefCell::new(Vec::new()) })
    }

    /// The `Window` font of a Graphic font, one per Font: `FontAcquire` hands
    /// a shared font out again as the same pointer, and `Window` compares font
    /// pointers (WinGraph's `SetFont`, the grid's cell formats).
    pub fn font(&self, font: Rc<Font>) -> Rc<dyn FontInterface> {
        let mut fonts = self.fonts.borrow_mut();
        fonts.retain(|w| w.strong_count() > 0);
        if let Some(f) = fonts.iter().filter_map(Weak::upgrade).find(|f| Rc::ptr_eq(&f.0, &font)) {
            return f;
        }
        let f = Rc::new(GFont(font));
        fonts.push(Rc::downgrade(&f));
        f
    }

    /// The game's font set-up, then `Window`'s font service:
    /// - the font system's service is added when the font director starts, and the framework inits it (Init: the font IDs 5, 9, 6 and 10);
    /// - the window control manager set-up: default font antialiasing is set to 3 and, when there is a draw system service, the default font renderer is created from the draw director (its own reference released);
    /// - the font set-up adds all fonts from the game's Fonts folder ([`game_fonts_dir`]); without one the service has no fonts and `FontAcquire` finds none. The first such call, for the user's plugin folder, and the font IDs and styles given to the control manager afterwards belong to the application.
    pub fn install() -> Option<Rc<GFontSys>> {
        use graphic::director;
        director::font_director_on_start(&director::font_director());
        let sys = graphic::services::font_system()?;
        sys.init();
        sys.set_default_font_antialiasing(3);
        if graphic::draw::draw_system().is_some() {
            let iid = graphic::font::ids::IID_IGZFONTRENDERER;
            if let Some(obj) = director::gzdraw_director().get_class_object(graphic::ids::CLSID_GZDRAWFONTRENDERER, iid)
                && let Some(r) = director::com_object::<DrawFontRenderer>(&obj)
            {
                framework::refcount::release(&*r); // Reference from the object's own interface lookup, released here.
                let renderer: Rc<dyn FontRenderer> = r.clone();
                sys.set_default_font_renderer(Some(renderer));
                framework::refcount::release(&*r);
            }
        }
        if let Some(dir) = game_fonts_dir() {
            sys.add_all_fonts_from_directory(&format!("{}/", dir.to_string_lossy()));
        }
        let fs = GFontSys::new(sys);
        crate::services::set_font_sys(Some(fs.clone()));
        Some(fs)
    }
}

impl FontSysInterface for GFontSys {
    /// Font lookup by face names: `names`, font type, size, style and share flag, in that order. `Window`'s trait names these parameters (size, style, codePage, flag); its callers pass these values in this order (e.g. "Arta", 0, 12, 2, true).
    fn font_acquire(
        &self,
        names: &str,
        font_type: i32,
        size: u32,
        style: i32,
        share: bool,
    ) -> Option<Rc<dyn FontInterface>> {
        self.sys
            .font_acquire_by_name(names, font_type.cast_unsigned(), size, style.cast_unsigned(), share)
            .map(|f| self.font(f))
    }
    /// Font lookup by id: id, size, style, color and share flag. `Window`'s trait passes the last three as (int, style, flag). The folder row's init uses (9, 15, 0, 0, true).
    fn font_acquire_by_id(
        &self,
        id: i32,
        size: u32,
        style: i32,
        color: u32,
        share: bool,
    ) -> Option<Rc<dyn FontInterface>> {
        self.sys.font_acquire_by_id(id, size, style.cast_unsigned(), color, share).map(|f| self.font(f))
    }
    /// Font release: returns the reference count left by the release, or 0 for a font the system does not manage (any font not Graphic's).
    fn font_release(&self, font: &Rc<dyn FontInterface>) -> bool {
        font.graphic_font().is_some_and(|f| self.sys.font_release(&f) != 0)
    }
}

/// [`crate::testing::setup`] on the Graphic draw path: window manager,
/// control manager and message server as there, `GS()`, the draw system
/// and the font system from [`GGraphicSystem::install`].
pub fn setup(w: u32, h: u32) -> Option<(Rc<crate::mgr::WindowManager>, Rc<GGraphicSystem>)> {
    setup_scaled(w, h, 1)
}

/// HD UI: [`setup`] with a screen of `w × h` UI pixels drawn at `scale`
/// (as [`crate::testing::setup_scaled`]).
pub fn setup_scaled(w: u32, h: u32, scale: u32) -> Option<(Rc<crate::mgr::WindowManager>, Rc<GGraphicSystem>)> {
    crate::services::clear_all();
    crate::win::base::reset_draw_active_cache();
    let gs = GGraphicSystem::install_scaled(w, h, scale)?;
    crate::services::set_ms(Some(crate::rz::MessageServer::new()));
    crate::com::register_director();
    let (wm, _cm) = crate::com::on_start();
    if let Some(main) = wm.get_main_window() {
        main.set_area(0, 0, w.cast_signed(), h.cast_signed());
    }
    Some((wm, gs))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_ghost;
#[cfg(test)]
mod tests_plot_overlap;
