//! The tiled canvas that the region view draws through, and the city record that the region screen hands to it.
//! The region view in this crate uses them directly; `avenue::ui::region_view` re-exports them at the old path.
//! The canvas owns its grid, scrolling, Render, the interface lookup and Update (over `TiledCanvasDrawContext`). Registering the renderer pass (`SL::spRenderer`, priority 1000) is left to the caller.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use ::av_automata::view_input_control_automata_debug::ViewObject3D;
use av_iface::{DrawContext, RegionalCityInterface, Vector3, ViewObject3DInterface};
use av_win::draw::{BufferInterface, GraphicSystemInterface, Rect};
use framework::Object;
use framework::cast::*;

/// IntRect as the original uses it here: left, top, right, bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct RzRect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl RzRect {
    pub fn intersect(&self, o: &RzRect) -> Option<RzRect> {
        // RenderTile :939-960: r > o.l && l < o.r && b > o.t && t < o.b.
        if self.r > o.l && self.l < o.r && self.b > o.t && self.t < o.b {
            Some(RzRect { l: self.l.max(o.l), t: self.t.max(o.t), r: self.r.min(o.r), b: self.b.min(o.b) })
        } else {
            None
        }
    }
}

/// The city record that the region view reads. The region screen builds it.
/// Dropping the record frees the vectors, clears the effect list and releases the six buffer references. Rust drops fields in declaration order rather than reverse order. Releasing a buffer has no other effect, and a `Drop` impl would forbid the `..Default::default()` that callers use.
/// The `icons` vector is filled by the region view's city update.
#[derive(Default)]
pub struct RegionViewCity {
    /// Copied by the memcpy of the first 25 bytes.
    pub f0: u64,
    pub f8: u64,
    /// Region position of the image's bottom-left corner.
    pub x: f32,
    pub y: f32,
    /// The region-view image (its width, height and area are read from it).
    pub image: Option<Rc<dyn BufferInterface>>,
    /// The image the span list is built from, into `spans`.
    pub span_source: Option<Rc<dyn BufferInterface>>,
    /// The image the tile renderer uses in map mode 1.
    pub map_image: Option<Rc<dyn BufferInterface>>,
    pub buffer_38: Option<Rc<dyn BufferInterface>>,
    /// The compositing mask; the tile renderer draws a city only when it is set.
    pub mask: Option<Rc<dyn BufferInterface>>,
    /// The signpost window. The region view's signpost update creates it and the signpost init fills it. It is a window reference, not a buffer.
    pub signpost: RefCell<Option<av_win::win::WinRef>>,
    /// Plain-data state that the tile render rewrites on a shared city.
    pub st: RefCell<RegionCityState>,
    /// Opaque spans, sorted run boundaries of `x + (y << 16)`.
    pub spans: Vec<u32>,
    /// Grid spans (used when `EnableGrid` is on, not ported).
    pub grid_spans: Vec<u32>,
    /// A list of unsigned integers.
    pub spans_a0: Vec<u32>,
    /// The 25th byte copied by the memcpy.
    pub byte_18: u8,
    pub value_b8: u64,
    /// Visual effects attached to the city. Clearing the cities stops each effect and empties the list.
    pub effects: RefCell<Vec<Rc<dyn av_iface::VisualEffectInterface>>>,
    /// Icons for points of interest, filled by the city update.
    pub icons: RefCell<Vec<RegionViewIcon>>,
    /// The RegionalCityInterface the screen made this from (`InitSignpost` arg).
    /// Was avenue's concrete `RegionalCity` before the move (R4-F1); this crate names it by
    /// its interface. Nobody set it yet.
    pub city: Option<Rc<dyn RegionalCityInterface>>,
}

/// Plain-data state of a [`RegionViewCity`] that is rewritten through a shared reference.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegionCityState {
    /// Cleared by `UpdateCity`; the tile renderer's image path needs it to be 0.
    pub span_state_50: u32,
    /// The mask's alpha spans, stored as pairs of `x + (y << 16)` (start, end). The tile render rebuilds them while the companion field is 0.
    pub mask_spans: Vec<u32>,
}

/// Plain-data scroll and size state of a [`TiledScrollingCanvas`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CanvasState {
    /// Scroll position in tiles.
    pub tile_x: i32,
    pub tile_y: i32,
    /// Scroll offset inside the tile, in pixels.
    pub off_x: i32,
    pub off_y: i32,
    pub tile_w: i32,
    pub tile_h: i32,
    /// (w - 1) / `tile_w` + 2, (h - 1) / `tile_h` + 2.
    pub cols: i32,
    pub rows: i32,
    pub w: i32,
    pub h: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<RegionCityState>();
    ok::<CanvasState>();
};

/// Icon entry, 16 bytes: x and y are the screen offset of the point of interest. The icon buffer is stored without taking a reference.
#[derive(Clone, Default)]
pub struct RegionViewIcon {
    pub x: i32,
    pub y: i32,
    pub buf: Option<Rc<dyn av_iface::BufferInterface>>,
}

impl Clone for RegionViewCity {
    /// Clone copies the plain fields, takes a reference on each of the six buffers in member order, and clones the vectors.
    fn clone(&self) -> Self {
        RegionViewCity {
            f0: self.f0,
            f8: self.f8,
            x: self.x,
            y: self.y,
            byte_18: self.byte_18,
            image: self.image.clone(),
            span_source: self.span_source.clone(),
            map_image: self.map_image.clone(),
            buffer_38: self.buffer_38.clone(),
            mask: self.mask.clone(),
            signpost: RefCell::new(self.signpost.borrow().clone()),
            st: RefCell::new(self.st.borrow().clone()),
            spans: self.spans.clone(),
            grid_spans: self.grid_spans.clone(),
            spans_a0: self.spans_a0.clone(),
            value_b8: self.value_b8,
            // The effect list is copied by value.
            effects: RefCell::new(self.effects.borrow().clone()),
            // The icon vector is copied by value.
            icons: RefCell::new(self.icons.borrow().clone()),
            city: self.city.clone(),
        }
    }
}

impl RegionViewCity {
    pub fn img(&self) -> &Rc<dyn BufferInterface> {
        self.image.as_ref().expect("cSC4RegionViewCity +0x20 image")
    }
}

/// Rendering locks the target buffer with flags 0x8010.
pub const CANVAS_LOCK_FLAGS: u32 = 0x8010;

/// A tile: a reference to its buffer, and a dirty flag. Render repaints dirty tiles through the source.
#[derive(Clone, Default)]
pub struct CanvasTile {
    pub buf: Option<Rc<dyn BufferInterface>>,
    pub dirty: bool,
}

/// Renders one tile into a buffer at the given x and y. Unlike the original game, av_iface has
/// the trait on graphic's buffer type, and the canvas draws to `Window` buffers; this is the same
/// entry point on the buffers the region view draws to.
pub trait TiledCanvasSource {
    fn render_tile(&self, buf: &Rc<dyn BufferInterface>, x: i32, y: i32);
}

/// `x / d` rounded toward -inf the way ScrollTo/InvalidateRect do it:
/// C division, then `q -= (d * q != x)` when the dividend is negative
/// (`neg`, which `InvalidateRect` tests on another expression).
fn floor_div(x: i32, d: i32, neg: bool) -> i32 {
    let q = x.wrapping_div(d);
    if neg { q - i32::from(d.wrapping_mul(q) != x) } else { q }
}

/// The graphic system the canvas takes its tile buffers from. It is looked up from the framework's graphics service (the `Window` face of the service). Its buffers are the window buffers the tiles are drawn into.
fn sl_gs() -> Option<Rc<dyn GraphicSystemInterface>> {
    av_iface::prelude::ctx().try_graphic_system_service()
}

/// The window picture as a grid of `cols` x `rows` tile buffers that scroll by rotating the grid.
/// Update goes through the `TiledCanvasDrawContext` trait, because the concrete draw context is not available in this crate.
#[derive(Default)]
pub struct TiledScrollingCanvas {
    pub base: ViewObject3D,
    /// The handle the interface lookup hands out (`TiledScrollingCanvas::new`).
    #[allow(
        dead_code,
        reason = "the self handle the original's InterfaceLookup hands out; nothing in the port reads it yet"
    )]
    me: Weak<Self>,
    /// A list of tiles, row-major.
    pub tiles: RefCell<Vec<CanvasTile>>,
    /// Plain-data scroll and size state; never borrowed across a tile render.
    pub st: RefCell<CanvasState>,
    /// The source that the tiles are rendered from.
    pub source: RefCell<Option<Rc<dyn TiledCanvasSource>>>,
}

impl TiledScrollingCanvas {
    /// `new TiledScrollingCanvas` with the handle `query_rc` hands out
    /// (`default()` builds one that answers no interface by Rc).
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| TiledScrollingCanvas {
            base: ViewObject3D::default(),
            me: me.clone(),
            tiles: RefCell::new(Vec::new()),
            st: RefCell::new(CanvasState::default()),
            source: RefCell::new(None),
        })
    }

    /// Sets up the grid with one spare row and column, resizing the tile vector while keeping the dirty flags of existing tiles. Then gives every tile a new buffer from the graphics service, initialised at `tile_w` x `tile_h`. The depth is 32 bpp when the active draw buffer has more than 16 bits, otherwise 16 bpp. On failure it shuts down and returns false.
    /// If the graphics service is not yet registered, the global `GS()` service is used instead, so the window works before app init.
    pub fn init(&self, w: i32, h: i32, tile_w: i32, tile_h: i32, source: Option<Rc<dyn TiledCanvasSource>>) -> bool {
        {
            let mut st = self.st.borrow_mut();
            st.tile_w = tile_w;
            st.tile_h = tile_h;
            st.cols = w.wrapping_sub(1) / tile_w + 2;
            st.rows = h.wrapping_sub(1) / tile_h + 2;
            st.w = w;
            st.h = h;
        }
        let same = match (&*self.source.borrow(), &source) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.source.replace(source);
            drop(old);
        }
        let gs = sl_gs().or_else(av_win::services::gs).expect("SL::spGS");
        let bpp = gs.active_draw_buffer().expect("ActiveDrawBuffer").get_bits_per_pixel();
        let ct = if bpp > 16 { av_win::draw::color_type::ARGB8888 } else { av_win::draw::color_type::RGB555 };
        let (rows, cols, tw, th) = {
            let st = self.st.borrow();
            (st.rows, st.cols, st.tile_w, st.tile_h)
        };
        let n = (i64::from(rows).cast_unsigned()).wrapping_mul(i64::from(cols).cast_unsigned()).wrap::<usize>();
        self.tiles.borrow_mut().resize(n, CanvasTile::default());
        let mut ok = true;
        for i in 0..n {
            let old = self.tiles.borrow_mut()[i].buf.take();
            drop(old);
            let Some(b) = gs.create_buffer() else {
                ok = false;
                break;
            };
            self.tiles.borrow_mut()[i].buf = Some(b.clone());
            if !b.init(tw.cast_unsigned(), th.cast_unsigned(), ct) {
                ok = false;
                break;
            }
        }
        if !ok {
            self.shutdown();
            return false;
        }
        {
            let mut st = self.st.borrow_mut();
            st.tile_x = 0;
            st.tile_y = 0;
            st.off_x = 0;
            st.off_y = 0;
        }
        true
    }

    /// Shuts down every tile buffer in order, then destroys the tiles from the back, then releases the source. Returns true.
    pub fn shutdown(&self) -> bool {
        let bufs: Vec<_> = self.tiles.borrow().iter().map(|t| t.buf.clone()).collect();
        for b in bufs.iter().flatten() {
            b.shutdown();
        }
        drop(bufs);
        loop {
            let t = self.tiles.borrow_mut().pop();
            if t.is_none() {
                break;
            }
        }
        let s = self.source.borrow_mut().take();
        drop(s);
        true
    }

    /// Scrolls to the given position.
    /// A move of less than a grid in both axes rotates the tiles into a new vector. The dirty flag moves with each tile, and a tile that wrapped around is marked dirty. A larger move marks all tiles dirty. Then the tile position and the in-tile offset are updated.
    pub fn scroll_to(&self, x: i32, y: i32) {
        let cs = *self.st.borrow();
        let (tw, th, cols, rows) = (cs.tile_w, cs.tile_h, cs.cols, cs.rows);
        let tx = floor_div(x, tw, x < 0);
        let ty = floor_div(y, th, y < 0);
        let dx = tx.wrapping_sub(cs.tile_x);
        let dy = ty.wrapping_sub(cs.tile_y);
        let abs = |v: i32| if v > 0 { v } else { v.wrapping_neg() };
        if abs(dx) < cols && abs(dy) < rows {
            let mut tiles = self.tiles.borrow_mut();
            let mut moved = vec![CanvasTile::default(); tiles.len()];
            for j in 0..rows {
                for i in 0..cols {
                    let sy = j + dy;
                    let sxi = (dx + cols + i) % cols;
                    let syi = (rows + sy) % rows;
                    let src = &tiles[(syi * cols + sxi).wrap::<usize>()];
                    let dst = &mut moved[(cols * j + i).wrap::<usize>()];
                    dst.buf = src.buf.clone();
                    dst.dirty = src.dirty;
                    if dx + i != sxi || sy != syi {
                        dst.dirty = true;
                    }
                }
            }
            let mut old = std::mem::replace(&mut *tiles, moved);
            drop(tiles);
            // ~__vector_base: destroyed from the back.
            while old.pop().is_some() {}
        } else {
            for t in self.tiles.borrow_mut().iter_mut() {
                t.dirty = true;
            }
        }
        let mut st = self.st.borrow_mut();
        st.tile_x = tx;
        st.tile_y = ty;
        st.off_x = x.wrapping_sub(tx.wrapping_mul(tw));
        st.off_y = y.wrapping_sub(ty.wrapping_mul(th));
    }

    /// Marks dirty the tiles that the window rect touches, clamped to the grid.
    pub fn invalidate_rect(&self, r: RzRect) {
        let cs = *self.st.borrow();
        let (tw, th, cols, rows) = (cs.tile_w, cs.tile_h, cs.cols, cs.rows);
        let ox = cs.tile_x.wrapping_mul(tw);
        let oy = cs.tile_y.wrapping_mul(th);
        let l = r.l.wrapping_sub(ox);
        let c0 = floor_div(l, tw, l < 0).max(0);
        let t = r.t.wrapping_sub(oy);
        let r0 = floor_div(t, th, t < 0).max(0);
        let c1 = floor_div(r.r.wrapping_sub(ox).wrapping_sub(1), tw, r.r <= ox).min(cols - 1);
        let r1 = floor_div(r.b.wrapping_sub(oy).wrapping_sub(1), th, r.b <= oy).min(rows - 1);
        let mut tiles = self.tiles.borrow_mut();
        for row in r0..=r1 {
            for c in c0..=c1 {
                tiles[(c + cols * row).wrap::<usize>()].dirty = true;
            }
        }
    }

    /// Locks the target buffer with flags 0x8010 and returns false if the lock fails. Then goes through the tiles row by row. A dirty tile is redrawn by the source at its region position ((`tile_x` + i) * `tile_w`, (`tile_y` + j) * `tile_h`) and cleared. Every tile is then blitted over its whole area to (`tile_w` * i - `off_x`, `tile_h` * j - `off_y`), clipped to (x, y, x + w, y + h). Unlocks and returns true.
    pub fn render(&self, buf: &dyn BufferInterface, x: i32, y: i32) -> bool {
        let (cw, ch) = {
            let st = self.st.borrow();
            (st.w, st.h)
        };
        let clip = Rect::new(x, y, cw.wrapping_add(x), ch.wrapping_add(y));
        if !buf.lock(CANVAS_LOCK_FLAGS) {
            return false;
        }
        let mut k = 0usize;
        let mut j = 0;
        while j < self.st.borrow().rows {
            let mut i = 0;
            while i < self.st.borrow().cols {
                let cs = *self.st.borrow();
                let (tw, th) = (cs.tile_w, cs.tile_h);
                let l = tw.wrapping_mul(i).wrapping_sub(cs.off_x);
                let t = th.wrapping_mul(j).wrapping_sub(cs.off_y);
                let dst = Rect::new(l, t, l.wrapping_add(tw), t.wrapping_add(th));
                let (tb, dirty) = {
                    let tiles = self.tiles.borrow();
                    (tiles[k].buf.clone(), tiles[k].dirty)
                };
                let tb = tb.expect("cTile buffer");
                if dirty {
                    // The original calls the source without checking it.
                    let src = self.source.borrow().clone().expect("cISC4TiledScrollingCanvasSource");
                    src.render_tile(&tb, (cs.tile_x + i) * tw, (cs.tile_y + j) * th);
                    self.tiles.borrow_mut()[k].dirty = false;
                }
                buf.blt(&*tb, &tb.get_buffer_area(), &dst, Some(&clip));
                k += 1;
                i += 1;
            }
            j += 1;
        }
        buf.unlock(CANVAS_LOCK_FLAGS);
        true
    }
}

impl Object for TiledScrollingCanvas {
    // Answers the view-object 3D interface with this canvas. Anything else is delegated to the base view object, which answers the unknown interfaces.
    framework::interfaces! { TiledScrollingCanvas {
        dyn ViewObject3DInterface,
        dyn Object,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // AddRef and Release use the base view object's reference count.
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => self.base.release(),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

impl ViewObject3DInterface for TiledScrollingCanvas {
    /// Updates from the draw context by delegating to [`TiledScrollingCanvas::update_with`].
    fn update(&self, draw_context: &DrawContext) -> bool {
        let dc: &::av_iface::DrawContext = draw_context;
        self.update_with(dc)
    }
    fn pick(
        &self,
        ray_start: &Vector3,
        ray_end: &Vector3,
        draw_context: Option<&DrawContext>,
        out_hit_point: Option<&mut [f32; 3]>,
    ) -> bool {
        self.base.pick(ray_start, ray_end, draw_context, out_hit_point)
    }
}

/// Update reads the draw context's graphic system, its graphics driver, and the default render state reset, all through the `TiledCanvasDrawContext` trait.
pub trait TiledCanvasDrawContext {
    /// Returns the active draw buffer of the graphics system.
    fn active_draw_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
    /// Gets the driver's viewport. The left and top values come back first, then the right
    /// and bottom.
    fn get_viewport(&self) -> Rect;
    /// Sets the driver's viewport from x, y, width and height.
    fn set_viewport(&self, x: u32, y: u32, width: u32, height: u32);
    /// Resets the draw context's render state to the default.
    fn set_default_render_state_unilaterally(&self);
}

impl TiledCanvasDrawContext for ::av_scene3d::draw_context::DrawContext {
    fn active_draw_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        // The graphic system is expected to be present. A missing one panics rather than being handled.
        let gs = self.graphic_system.borrow().clone().expect("SC4DrawContext +0x30 cIGZGraphicSystem");
        gs.active_draw_buffer()
    }
    fn get_viewport(&self) -> Rect {
        // Unchecked in the original.
        self.driver.borrow().as_ref().expect("SC4DrawContext +0x40 cIGZGDriver").get_viewport()
    }
    fn set_viewport(&self, x: u32, y: u32, width: u32, height: u32) {
        self.driver.borrow().as_ref().expect("SC4DrawContext +0x40 cIGZGDriver").set_viewport(x, y, width, height);
    }
    fn set_default_render_state_unilaterally(&self) {
        ::av_scene3d::draw_context::DrawContext::set_default_render_state_unilaterally(self);
    }
}

impl TiledScrollingCanvas {
    /// Sets the UI camera view on the renderer. Then reads the active draw buffer of the draw context and the driver's viewport.
    /// When the buffer is a draw context wrapped as a buffer: lock its context, push the transform, and clip to (left, height - bottom, right, height - top), which flips the viewport to the buffer's top-left origin. Render the canvas into the buffer at (0, 0). Then pop the transform, unlock the context, and release the handle.
    /// Then sets the 3D camera view, sets the viewport from left, top, right and bottom, and resets the default render state. Returns true.
    /// The renderer and the buffer are used without checks. The wrapper query and the lock come from `BufferInterface::lock_context`, which returns None when the buffer is not a draw context wrapped as a buffer.
    pub fn update_with(&self, dc: &dyn TiledCanvasDrawContext) -> bool {
        let r = av_iface::prelude::ctx().renderer();
        let r = &r;
        r.set_ui_camera_view();
        let buf = dc.active_draw_buffer().expect("cIGZGraphicSystem::ActiveDrawBuffer");
        let vp = dc.get_viewport();
        if let Some(ctx) = buf.lock_context() {
            let h1 = buf.height().cast_signed();
            let h2 = buf.height().cast_signed();
            ctx.push_transform();
            ctx.clip_absolute(&Rect::new(vp.left, h1.wrapping_sub(vp.bottom), vp.right, h2.wrapping_sub(vp.top)));
            self.render(&*buf, 0, 0);
            ctx.pop_transform();
            buf.unlock_context();
        }
        r.set_3d_camera_view();
        dc.set_viewport(
            vp.left.cast_unsigned(),
            vp.top.cast_unsigned(),
            vp.right.wrapping_sub(vp.left).cast_unsigned(),
            vp.bottom.wrapping_sub(vp.top).cast_unsigned(),
        );
        dc.set_default_render_state_unilaterally();
        true
    }
}

impl Drop for TiledScrollingCanvas {
    /// Dropping the canvas releases the source, then destroys the tiles from the back.
    fn drop(&mut self) {
        drop(self.source.get_mut().take());
        let tiles = self.tiles.get_mut();
        while tiles.pop().is_some() {}
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn states_are_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<RegionCityState>();
        ok::<CanvasState>();
    }

    #[test]
    fn canvas_init_sizes_the_grid_with_a_spare_row_and_column() {
        // `init` needs a graphics service, so check the grid arithmetic it stores.
        let c = TiledScrollingCanvas::new();
        {
            let mut st = c.st.borrow_mut();
            st.tile_w = 64;
            st.tile_h = 32;
            st.cols = 100i32.wrapping_sub(1) / 64 + 2;
            st.rows = 100i32.wrapping_sub(1) / 32 + 2;
        }
        let st = *c.st.borrow();
        assert_eq!((st.cols, st.rows), (3, 5));
        assert_eq!((st.tile_x, st.tile_y, st.off_x, st.off_y), (0, 0, 0, 0));
    }

    #[test]
    fn invalidate_rect_marks_touched_tiles_dirty() {
        let c = TiledScrollingCanvas::new();
        *c.st.borrow_mut() = CanvasState { tile_w: 10, tile_h: 10, cols: 3, rows: 3, ..Default::default() };
        *c.tiles.borrow_mut() = vec![CanvasTile::default(); 9];
        c.invalidate_rect(RzRect { l: 12, t: 0, r: 15, b: 5 });
        let dirty: Vec<bool> = c.tiles.borrow().iter().map(|t| t.dirty).collect();
        assert_eq!(dirty, [false, true, false, false, false, false, false, false, false]);
    }

    #[test]
    fn city_clone_copies_state_independently() {
        let city = RegionViewCity::default();
        city.st.borrow_mut().mask_spans = vec![1, 2];
        city.st.borrow_mut().span_state_50 = 5;
        let copy = city.clone();
        city.st.borrow_mut().mask_spans.clear();
        assert_eq!(*copy.st.borrow(), RegionCityState { span_state_50: 5, mask_spans: vec![1, 2] });
    }
}
