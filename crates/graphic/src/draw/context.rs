//! The 2D drawing API on top of a draw context engine.
//! Fields, in plain terms:
//! - `colors`: four u32 colors (0xAARRGGBB), handed to `SetColorTable`.
//! - `native_colors`: four u32 colors in the target's format.
//! - `target`: the buffer being drawn into.
//! - `engine`: the draw context engine that does the actual rendering.
//! - `offset`: the x and y transform offset.
//! - `clip`: the clip rect.
//! - `state`: antialiasing flag, blt modulate flag, alpha blend (i32), line thickness (f32) and one further int.
//! - `canvas`: the canvas area.
//! - `blt_source_area`: the area covered by the blt source set with `SetBltSource`.
//! - `blt_source_set` and `blt_tiling`: flags for whether a blt source is set and whether it tiles.
//! - `suspend_count`: i32 suspend count.
//! - `transforms`: stack of saved transforms (offset plus clip rect).
//! - `states`: stack of saved states.
//! - `points`: Draw's transformed points.
//! - `tess` and `tess_spare`: tessellation output. They are swapped on every `DrawNoTransform`, so nested calls do not overwrite the points being drawn. Tessellation leaves parts of the vector unwritten, so what was there before shows through, which is why both vectors are kept.
//! - `spans`: u32 spans used by the rasterizers.
//! - `refs`: i32 reference count.
//!   Draw's vector of transformed points is a local.
//! # HD UI
//! The UI may render at the display's native resolution. A context with a scale `s` above 1 (set with [`DrawContext::set_scale`], or a target that is a scaled DrawContextAsBuffer, see [`DrawSystemImpl::create_private_buffer_scaled`](crate::draw::DrawSystemImpl::create_private_buffer_scaled)) keeps everything its callers see in logical pixels (offset, clip rect, canvas area, origin), while its engine draws into a target `s` times larger in both axes. The logical to physical step is taken at one point, where the context hands something to the engine: points of Draw, clip rects, blt source placement and scale, tiles, the gradient, the line thickness, and the canvas the engine reports, which comes back divided. So the software and the `SimGL` engines both draw at the physical resolution without knowing about the scale:
//! - Tessellation happens before the step, on the logical geometry (a point is a logical pixel, a non-antialiased line is lengthened by half a logical pixel...), and its output goes to the engine scaled.
//! - The span rasterizers of areas (rects, triangles, quads, polygons, filled ellipses) run on the physical points and clip. At scale 2 a primitive is the scale-1 rasterization of the doubled geometry on a doubled target (exactly, since doubling is exact in floating point).
//! - Strokes the engine wants rasterized (the software engine's lines and curves, which it draws one pixel wide whatever the thickness) are rasterized on the logical grid, and every pixel is drawn as an `s` × `s` block. One pixel of a stroke is a logical pixel, so a line keeps its weight and its pixels match the scale-1 ones.
//! - A blt source is sampled at its own scale: a scale-1 bitmap on a scaled target is stretched by `s`, and a source at the target's scale is copied. A tiled blt between different scales is drawn tile by tile (`BltTiled`) or from a copy of the tile resampled to the target's scale (`SetBlt` + `SetBltTiling`), since the engines do not stretch tiles. A source stretched by the HD factor alone is sampled nearest (`DrawContextEngine::set_blt_nearest`), since `SimGL` would otherwise filter it.
//! - Text on the context path (a `SimGL` screen) is blitted from glyphs of the font at the scaled size in physical pixels ([`DrawContext::with_physical_pixels`], see the font renderer).
//!   At scale 1 none of this runs, and every path is the plain logical one.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::Object;
use framework::math::Rect;

use crate::buffer::BufferInterface;
use crate::draw::interfaces::{DrawContextEngine, DrawContextInterface, draw_result, op};
use crate::draw::x86::cvttss2si;
use crate::surface::BufferSurfaceDesc;
use framework::cast::*;

/// HD UI: the buffer a context draws into for `target` and its scale, when
/// `target` is a scaled DrawContextAsBuffer (its physical buffer is
/// drawn into directly); None for every other buffer.
pub(crate) fn scaled_target(target: &Rc<dyn BufferInterface>) -> Option<(Rc<dyn BufferInterface>, u32)> {
    let ab = target.as_draw_context_buffer()?;
    let s = ab.scale();
    if s <= 1 {
        return None;
    }
    Some((ab.buffer()?, s))
}

/// HD UI: `r` with every coordinate times `s` (wrapping, as the rest of
/// the context's integer arithmetic).
pub(crate) fn scale_rect(r: &Rect, s: u32) -> Rect {
    if s == 1 {
        return *r;
    }
    let s = s.cast_signed();
    Rect::new(r.left.wrapping_mul(s), r.top.wrapping_mul(s), r.right.wrapping_mul(s), r.bottom.wrapping_mul(s))
}

/// HD UI: a physical rect in logical pixels (every coordinate divided by
/// `s`, rounding toward negative infinity; exact for the multiples of `s`
/// the context and the scaled buffers deal in).
pub(crate) fn unscale_rect(r: &Rect, s: u32) -> Rect {
    if s == 1 {
        return *r;
    }
    let s = s.cast_signed();
    Rect::new(r.left.div_euclid(s), r.top.div_euclid(s), r.right.div_euclid(s), r.bottom.div_euclid(s))
}

/// Saved state for `PushTransform`: the offset and clip rect.
#[derive(Clone, Copy, Debug)]
struct Transform {
    offset: (f32, f32),
    clip: Rect,
}

/// Saved state for `PushState`: the 16 bytes of drawing state (antialiasing, blt modulate, alpha blend, line thickness and the related int).
#[derive(Clone, Copy, Debug)]
struct State {
    antialiasing: bool,
    blt_modulate: bool,
    alpha_blend: i32,
    line_thickness: f32,
}

/// The plain-data part of [`DrawContext`].
struct DrawContextState {
    /// Stack of saved transforms.
    transforms: Vec<Transform>,
    /// Stack of saved states.
    states: Vec<State>,
    /// 0x08
    colors: [u32; 4],
    /// 0x18
    native_colors: [u32; 4],
    /// 0x38
    offset: (f32, f32),
    /// 0x40
    clip_rect: Rect,
    /// 0x51
    blt_modulate: bool,
    /// 0x54
    alpha_blend: i32,
    /// 0x60
    canvas_area: Rect,
    /// 0x70
    blt_rect: Rect,
    /// 0x80
    blt_active: bool,
    /// 0x81
    blt_tiling: bool,
    /// 0x84
    suspend_count: i32,
    /// HD UI (not in the original, see the module documentation): the
    /// scale set with [`DrawContext::set_scale`]...
    base_scale: u32,
    /// ... and the one in use: the target's when it is a scaled
    /// DrawContextAsBuffer, else `base_scale`.
    scale: u32,
    /// HD UI: the scale of the current blt source (1 without one).
    blt_source_scale: u32,
    /// HD UI: a stroke is being rasterized on the logical grid (its spans
    /// are logical and drawn as blocks).
    logical_grid: bool,
    /// HD UI: the engine tiles a resampled copy of the tile
    /// (`set_blt_tiling`) instead of the source `SetBlt` gave it.
    hd_tile: bool,
    /// HD UI: the engine was told to sample the blt source nearest
    /// (`DrawContextEngine::set_blt_nearest`).
    blt_nearest: bool,
}

const _: () = {
    const fn ss<T: Send + Sync>() {}
    ss::<DrawContextState>()
};

impl DrawContextState {
    fn new() -> Self {
        Self {
            transforms: Vec::new(),
            states: Vec::new(),
            colors: [0; 4],
            native_colors: [0; 4],
            offset: (0.0, 0.0),
            clip_rect: Rect::default(),
            blt_modulate: false,
            alpha_blend: 0,
            canvas_area: Rect::default(),
            blt_rect: Rect::default(),
            blt_active: false,
            blt_tiling: false,
            suspend_count: 0,
            base_scale: 1,
            scale: 1,
            blt_source_scale: 1,
            logical_grid: false,
            hd_tile: false,
            blt_nearest: false,
        }
    }
}

impl DrawContext {
    /// Reads plain state; the borrow ends when `f` returns.
    fn rd<R>(&self, f: impl FnOnce(&DrawContextState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state; `f` must not call back into `self`.
    fn upd<R>(&self, f: impl FnOnce(&mut DrawContextState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }
}

/// DrawContext.
pub struct DrawContext {
    /// Plain-data fields; reached only through short `rd`/`upd` closures.
    st: RefCell<DrawContextState>,
    /// 0x28
    pub(crate) target: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// 0x30
    pub(crate) engine: RefCell<Option<Rc<dyn DrawContextEngine>>>,
    /// 0x50
    pub(crate) antialiasing: Cell<bool>,
    /// 0x58
    pub(crate) line_thickness: Cell<f32>,
    /// 0x5c: the thickness rounded to an integer, at least 1.
    pub(crate) line_thickness_int: Cell<i32>,
    /// 0xd0 / 0xe8: the tessellation vectors; `tess_cur` says which one
    /// is at 0xd0 (`DrawNoTransform` swaps them).
    pub(crate) tess: [RefCell<Vec<f32>>; 2],
    pub(crate) tess_cur: Cell<usize>,
    /// 0x100: the spans the rasterizers build (two words per span).
    pub(crate) spans: RefCell<Vec<u32>>,
    /// HD UI: the last `SetBlt`'s arguments while the context or the source
    /// is scaled (what `SetBltTiling` resamples and `ClearBltTiling` restores).
    hd_blt: RefCell<Option<HdBlt>>,
}

/// HD UI: `SetBlt`'s source, position and scale.
#[derive(Clone)]
struct HdBlt {
    source: Rc<dyn BufferInterface>,
    x: f32,
    y: f32,
    scale_x: f32,
    scale_y: f32,
}

impl DrawContext {
    /// Creates a context with everything zeroed except line thickness, which starts at 1.0 (rounded to 1).
    /// The colors, offset, clip, canvas, blt rect and blt flags start at zero. `SetTarget` hands the colors to the engine.
    pub fn new() -> Rc<DrawContext> {
        Rc::new(DrawContext {
            st: RefCell::new(DrawContextState::new()),
            target: RefCell::new(None),
            engine: RefCell::new(None),
            antialiasing: Cell::new(false),
            line_thickness: Cell::new(1.0),
            line_thickness_int: Cell::new(1),
            tess: [RefCell::new(Vec::new()), RefCell::new(Vec::new())],
            tess_cur: Cell::new(0),
            spans: RefCell::new(Vec::new()),
            hd_blt: RefCell::new(None),
        })
    }

    /// HD UI (not in the original): the target is drawn at `scale`
    /// physical pixels per logical pixel (0 counts as 1). Takes effect with
    /// the next `SetTarget`; a target that is a scaled
    /// DrawContextAsBuffer brings its own scale.
    pub fn set_scale(&self, scale: u32) {
        self.upd(|s| s.base_scale = scale.max(1));
    }

    /// HD UI: the scale the context draws at (1: the original).
    pub fn scale(&self) -> u32 {
        self.rd(|s| s.scale)
    }

    /// HD UI: runs `f` with the context working in physical pixels: scale
    /// 1, the offset and the clip rect times the scale (what the engine
    /// already has), so coordinates given inside are physical. A blt from
    /// a source drawn at the physical resolution (the HD glyph page of the
    /// font renderer) then copies its pixels. Everything is put back after.
    /// At scale 1 just runs `f`.
    pub fn with_physical_pixels<R>(&self, f: impl FnOnce() -> R) -> R {
        let s = self.rd(|s| s.scale);
        if s == 1 {
            return f();
        }
        let (ox, oy) = self.rd(|s| s.offset);
        let clip = self.rd(|s| s.clip_rect);
        let k = s.to_f32_lossy();
        self.upd(|s| s.scale = 1);
        let new_val = (ox * k, oy * k);
        self.upd(|s| s.offset = new_val);
        let new_val = scale_rect(&clip, s);
        self.upd(|s| s.clip_rect = new_val);
        let r = f();
        self.upd(|st| st.scale = s);
        let new_val = (ox, oy);
        self.upd(|s| s.offset = new_val);
        self.upd(|s| s.clip_rect = clip);
        self.recompute_clip_rect();
        r
    }

    /// HD UI: tells the engine whether to sample the blt source nearest
    /// (only sent once the context drew scaled; never at scale 1).
    fn send_blt_nearest(&self, e: &dyn DrawContextEngine, on: bool) {
        if on || self.rd(|s| s.blt_nearest) {
            e.set_blt_nearest(on);
            self.upd(|s| s.blt_nearest = on);
        }
    }

    /// HD UI: logical points (absolute on the target) as the engine takes
    /// them.
    pub(crate) fn engine_points<'a>(&self, points: &'a [f32]) -> Cow<'a, [f32]> {
        let s = self.rd(|s| s.scale);
        if s == 1 {
            return Cow::Borrowed(points);
        }
        let k = s.to_f32_lossy();
        Cow::Owned(points.iter().map(|v| v * k).collect())
    }

    /// HD UI: a logical rect as the engine takes it.
    fn engine_rect(&self, r: &Rect) -> Rect {
        scale_rect(r, self.rd(|s| s.scale))
    }

    /// HD UI: a line thickness in logical pixels as the engine takes it.
    fn engine_thickness(&self, t: f32) -> f32 {
        let s = self.rd(|s| s.scale);
        if s == 1 { t } else { t * s.to_f32_lossy() }
    }

    /// The clip rect the span rasterizers clip to: the engine's (physical)
    /// one, or the logical one while a stroke is rasterized on the logical
    /// grid. At scale 1 the clip rect itself.
    pub(crate) fn raster_clip(&self) -> Rect {
        if self.rd(|s| s.logical_grid) { self.rd(|s| s.clip_rect) } else { self.engine_rect(&self.rd(|s| s.clip_rect)) }
    }

    /// HD UI: runs a stroke rasterizer on the logical grid (its points
    /// logical, its clip the logical one), the spans it hands to the engine
    /// widened to blocks (see `draw_spans`). At scale 1 just runs it.
    fn on_logical_grid(&self, rasterize: impl FnOnce()) {
        if self.rd(|s| s.scale) == 1 {
            return rasterize();
        }
        self.upd(|s| s.logical_grid = true);
        rasterize();
        self.upd(|s| s.logical_grid = false);
    }

    /// The engine, cloned out of its cell so calls into it hold no borrow.
    /// Where the original calls through the engine without checking it
    /// (it crashes without a target) the port does nothing instead.
    pub(crate) fn eng(&self) -> Option<Rc<dyn DrawContextEngine>> {
        self.engine.borrow().clone()
    }

    /// The intersection test and min/max of Clip, `ClipAbsolute` and
    /// `RecomputeClipRect`: an empty result becomes (0, 0, 0, 0).
    pub(crate) fn intersect(a: &Rect, b: &Rect) -> Rect {
        if a.right > b.left && a.left < b.right && a.bottom > b.top && a.top < b.bottom {
            Rect::new(
                if a.left > b.left { a.left } else { b.left },
                if a.top > b.top { a.top } else { b.top },
                if a.right < b.right { a.right } else { b.right },
                if a.bottom < b.bottom { a.bottom } else { b.bottom },
            )
        } else {
            Rect::default()
        }
    }

    /// `RecomputeClipRect`: while a blt source is set (and not tiled) the
    /// engine clips to the area the source covers as well.
    pub(crate) fn recompute_clip_rect(&self) {
        let Some(e) = self.eng() else { return };
        // HD UI: the engine works in physical pixels (the blt rect comes
        // from it).
        let clip = self.engine_rect(&self.rd(|s| s.clip_rect));
        if !self.rd(|s| s.blt_active) || self.rd(|s| s.blt_tiling) {
            e.set_clip_rect(&clip);
            return;
        }
        let r = Self::intersect(&clip, &self.rd(|s| s.blt_rect));
        e.set_clip_rect(&r);
    }

    /// engine->DrawPreclippedSpanList(f100, size / 2) when the span list is
    /// not empty (the tail of every rasterizer).
    ///
    /// HD UI: the spans of a stroke rasterized on the logical grid are
    /// logical; each becomes `scale` physical spans covering its blocks.
    pub(crate) fn draw_spans(&self) {
        let spans = self.spans.borrow();
        if spans.is_empty() {
            return;
        }
        let Some(e) = self.eng() else { return };
        if !self.rd(|s| s.logical_grid) {
            e.draw_preclipped_span_list(&spans, (spans.len() / 2).trunc::<i32>());
            return;
        }
        let s = self.rd(|s| s.scale);
        let mut blocks = Vec::with_capacity(spans.len() * s as usize);
        for w in spans.as_chunks::<2>().0 {
            let (y, x0, x1) = (w[0] >> 16, w[0] & 0xffff, w[1] & 0xffff);
            for k in 0..s {
                let row = y.wrapping_mul(s).wrapping_add(k) << 16;
                blocks.push(row | (x0.wrapping_mul(s) & 0xffff));
                blocks.push(row | (x1.wrapping_mul(s) & 0xffff));
            }
        }
        e.draw_preclipped_span_list(&blocks, (blocks.len() / 2).trunc::<i32>());
    }

    fn engine_draw(&self, op: u32, points: &[f32], count: i32) -> i32 {
        match self.eng() {
            Some(e) => e.draw(op, points, count),
            None => draw_result::HANDLED,
        }
    }

    // The Direct* functions get logical points (absolute on the target).
    // HD UI: the engine gets them scaled (`p`, the same slice at scale 1);
    // tessellators and the rasterizers that only turn a primitive into
    // another (points into rects, ellipses into curves) take the logical
    // points, the span rasterizers of areas the physical ones, those of
    // strokes the logical ones on the logical grid.

    fn direct_draw_point(&self, points: &[f32], count: i32) {
        let p = self.engine_points(points);
        match self.engine_draw(op::POINT, &p, count) {
            draw_result::TESSELATE => self.tesselate_draw_point(points, count),
            draw_result::RASTERIZE => self.rasterize_draw_point(points, count),
            _ => {}
        }
    }

    fn direct_draw_line(&self, points: &[f32], count: i32) {
        let p = self.engine_points(points);
        match self.engine_draw(op::LINE, &p, count) {
            draw_result::TESSELATE => self.tesselate_line(points, count),
            draw_result::RASTERIZE => self.on_logical_grid(|| self.rasterize_line(points, count)),
            _ => {}
        }
    }

    fn direct_draw_cubic_bezier(&self, points: &[f32], count: i32) {
        let p = self.engine_points(points);
        match self.engine_draw(op::CUBIC_BEZIER, &p, count) {
            draw_result::TESSELATE => self.tesselate_cubic_bezier(points, count),
            draw_result::RASTERIZE => self.on_logical_grid(|| self.rasterize_cubic_bezier(points, count)),
            _ => {}
        }
    }

    fn direct_fill_rect(&self, points: &[f32], count: i32) {
        let p = self.engine_points(points);
        match self.engine_draw(op::FILL_RECT, &p, count) {
            draw_result::TESSELATE => self.tesselate_fill_rect(points, count),
            draw_result::RASTERIZE => self.rasterize_fill_rect(&p, count),
            _ => {}
        }
    }

    fn direct_draw_ellipse(&self, points: &[f32], count: i32) {
        let p = self.engine_points(points);
        match self.engine_draw(op::DRAW_ELLIPSE, &p, count) {
            draw_result::TESSELATE => self.tesselate_ellipse(points, count),
            draw_result::RASTERIZE => self.rasterize_ellipse(points, count),
            _ => {}
        }
    }

    fn direct_fill_ellipse(&self, points: &[f32], count: i32) {
        let p = self.engine_points(points);
        match self.engine_draw(op::FILL_ELLIPSE, &p, count) {
            draw_result::TESSELATE => self.tesselate_fill_ellipse(points, count),
            draw_result::RASTERIZE => self.rasterize_fill_ellipse(&p, count),
            _ => {}
        }
    }

    /// Triangles are the one primitive that is never tessellated.
    fn direct_fill_tri(&self, points: &[f32], count: i32) {
        let p = self.engine_points(points);
        if self.engine_draw(op::FILL_TRI, &p, count) == draw_result::RASTERIZE {
            self.rasterize_fill_tri(&p, count);
        }
    }

    fn direct_fill_quad(&self, points: &[f32], count: i32) {
        let p = self.engine_points(points);
        match self.engine_draw(op::FILL_QUAD, &p, count) {
            draw_result::TESSELATE => self.tesselate_fill_quad(points, count),
            draw_result::RASTERIZE => self.rasterize_fill_quad(&p, count),
            _ => {}
        }
    }

    fn direct_fill_polygon(&self, points: &[f32], count: i32) {
        let p = self.engine_points(points);
        match self.engine_draw(op::FILL_POLYGON, &p, count) {
            draw_result::TESSELATE => self.tesselate_fill_polygon(points, count),
            draw_result::RASTERIZE => self.rasterize_fill_polygon(&p, count),
            _ => {}
        }
    }

    /// HD UI: `BltTiled` between a source and a target of different scales,
    /// tile by tile. The software engine copies tiles unstretched, so the
    /// tiled blt is drawn as the plain blts of every tile (or part of one)
    /// that meets `dst_rect` inside the clip rect, each stretched by the
    /// engine; the grid is the one the engine's tiling has: the tile's
    /// top-left corner at (`dst_rect.left + x`, `dst_rect.top + y`) and
    /// every tile width (height) from there.
    fn blt_tiled_by_tiles(&self, source: &Rc<dyn BufferInterface>, src_rect: &Rect, dst_rect: &Rect, x: i32, y: i32) {
        let tw = src_rect.right.wrapping_sub(src_rect.left);
        let th = src_rect.bottom.wrapping_sub(src_rect.top);
        // The clip rect in the caller's coordinates (Clip moves by the
        // truncated offset).
        let (ox, oy) = self.rd(|s| s.offset);
        let (dx, dy) = (cvttss2si(ox), cvttss2si(oy));
        let c = self.rd(|s| s.clip_rect);
        let clip = Rect::new(
            c.left.wrapping_sub(dx),
            c.top.wrapping_sub(dy),
            c.right.wrapping_sub(dx),
            c.bottom.wrapping_sub(dy),
        );
        let vis = Self::intersect(dst_rect, &clip);
        if vis.right <= vis.left || vis.bottom <= vis.top {
            return;
        }
        let (ax, ay) = (i64::from(dst_rect.left.wrapping_add(x)), i64::from(dst_rect.top.wrapping_add(y)));
        let (tw64, th64) = (i64::from(tw), i64::from(th));
        let cx0 = i64::from(vis.left) - (i64::from(vis.left) - ax).rem_euclid(tw64);
        let cy0 = i64::from(vis.top) - (i64::from(vis.top) - ay).rem_euclid(th64);
        let mut cy = cy0;
        while cy < i64::from(vis.bottom) {
            let mut cx = cx0;
            while cx < i64::from(vis.right) {
                let part = Rect::new(
                    cx.max(i64::from(vis.left)).trunc::<i32>(),
                    cy.max(i64::from(vis.top)).trunc::<i32>(),
                    (cx + tw64).min(i64::from(vis.right)).trunc::<i32>(),
                    (cy + th64).min(i64::from(vis.bottom)).trunc::<i32>(),
                );
                let sl = i64::from(src_rect.left) + (i64::from(part.left) - cx);
                let st = i64::from(src_rect.top) + (i64::from(part.top) - cy);
                let src = Rect::new(
                    sl.trunc::<i32>(),
                    st.trunc::<i32>(),
                    (sl + i64::from(part.right - part.left)).trunc::<i32>(),
                    (st + i64::from(part.bottom - part.top)).trunc::<i32>(),
                );
                self.blt(source, &src, &part);
                cx += tw64;
            }
            cy += th64;
        }
    }
}

/// HD UI: the `tile` (physical pixels of `source`, at scale `from`) at
/// scale `to`: a buffer of the tile's logical size times `to`, each pixel
/// the source pixel under it (nearest), with the source's color key. None
/// for an empty tile or one past the source.
fn resampled_tile(source: &dyn BufferInterface, tile: &Rect, from: u32, to: u32) -> Option<Rc<dyn BufferInterface>> {
    let (tw, th) = (tile.right.checked_sub(tile.left)?, tile.bottom.checked_sub(tile.top)?);
    if tw <= 0
        || th <= 0
        || tile.left < 0
        || tile.top < 0
        || tile.right.cast_unsigned() > source.width()
        || tile.bottom.cast_unsigned() > source.height()
    {
        return None;
    }
    let (w, h) = (tw.cast_unsigned() * to / from, th.cast_unsigned() * to / from);
    if w == 0 || h == 0 {
        return None;
    }
    let t: Rc<dyn BufferInterface> = crate::buffer::PixelBuffer::new();
    if !t.init(w, h, source.get_color_type()) {
        return None;
    }
    source.lock(0x800);
    for y in 0..h {
        let sy = tile.top.cast_unsigned() + y * from / to;
        for x in 0..w {
            t.set_pixel(x, y, source.get_pixel(tile.left.cast_unsigned() + x * from / to, sy));
        }
    }
    source.unlock(0x800);
    if let Some(key) = source.get_transparent_color() {
        t.set_transparency(key);
    }
    Some(t)
}

/// HD UI: the scale a blt source is sampled at.
fn source_scale(source: &Rc<dyn BufferInterface>) -> u32 {
    scaled_target(source).map_or(1, |(_, s)| s)
}

fn same_buffer(a: Option<&Rc<dyn BufferInterface>>, b: Option<&Rc<dyn BufferInterface>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        _ => false,
    }
}

impl Object for DrawContext {
    // Answers the COM interfaces Object and DrawContextInterface.
    framework::interfaces! { DrawContext {
        dyn Object,
        dyn DrawContextInterface,
    } }
}

impl Drop for DrawContext {
    /// ~DrawContext: shuts the engine down before releasing it.
    fn drop(&mut self) {
        if let Some(e) = self.engine.get_mut().take() {
            e.shutdown();
        }
    }
}

impl DrawContextInterface for DrawContext {
    fn push_transform(&self) {
        self.upd(|s| s.transforms.push(Transform { offset: s.offset, clip: s.clip_rect }));
    }

    /// `ClipReset`: back to the canvas area, without telling the engine.
    fn clip_reset(&self) {
        let new_val = self.rd(|s| s.canvas_area);
        self.upd(|s| s.clip_rect = new_val);
    }

    /// Clip: intersects the clip rect with `rect` moved by the (truncated)
    /// offset.
    fn clip(&self, rect: &Rect) {
        let (ox, oy) = self.rd(|s| s.offset);
        let (dx, dy) = (cvttss2si(ox), cvttss2si(oy));
        let r = Rect::new(
            rect.left.wrapping_add(dx),
            rect.top.wrapping_add(dy),
            rect.right.wrapping_add(dx),
            rect.bottom.wrapping_add(dy),
        );
        let new_val = Self::intersect(&self.rd(|s| s.clip_rect), &r);
        self.upd(|s| s.clip_rect = new_val);
        self.recompute_clip_rect();
    }

    /// `ClipAbsolute`: no offset, and the engine gets the clip rect as is
    /// (`RecomputeClipRect` is not called).
    fn clip_absolute(&self, rect: &Rect) {
        let new_val = Self::intersect(&self.rd(|s| s.clip_rect), rect);
        self.upd(|s| s.clip_rect = new_val);
        if let Some(e) = self.eng() {
            e.set_clip_rect(&self.engine_rect(&self.rd(|s| s.clip_rect)));
        }
    }

    fn offset(&self, x: i32, y: i32) {
        let (ox, oy) = self.rd(|s| s.offset);
        let new_val = (x.to_f32_lossy() + ox, y.to_f32_lossy() + oy);
        self.upd(|s| s.offset = new_val);
    }

    fn offset_absolute(&self, x: i32, y: i32) {
        let new_val = (x.to_f32_lossy(), y.to_f32_lossy());
        self.upd(|s| s.offset = new_val);
    }

    /// `PopTransform`: restores offset and clip rect and hands the clip rect
    /// to the engine directly.
    fn pop_transform(&self) {
        let Some(t) = self.upd(|s| s.transforms.pop()) else { return };
        self.upd(|s| s.offset = t.offset);
        self.upd(|s| s.clip_rect = t.clip);
        if let Some(e) = self.eng() {
            e.set_clip_rect(&self.engine_rect(&t.clip));
        }
    }

    fn push_state(&self) {
        let (antialiasing, line_thickness) = (self.antialiasing.get(), self.line_thickness.get());
        self.upd(|s| {
            s.states.push(State {
                antialiasing,
                blt_modulate: s.blt_modulate,
                alpha_blend: s.alpha_blend,
                line_thickness,
            })
        });
    }

    /// `PopState`: through the setters, in this order.
    fn pop_state(&self) {
        let Some(s) = self.rd(|s| s.states.last().copied()) else { return };
        self.set_antialiasing(s.antialiasing);
        self.set_blt_modulate(s.blt_modulate);
        self.set_alpha_blend(s.alpha_blend);
        self.set_line_thickness(s.line_thickness);
        self.upd(|s| s.states.pop());
    }

    fn get_canvas_area(&self) -> Rect {
        self.rd(|s| s.canvas_area)
    }

    fn get_clip_rect(&self) -> Rect {
        self.rd(|s| s.clip_rect)
    }

    fn get_origin(&self) -> (i32, i32) {
        let (ox, oy) = self.rd(|s| s.offset);
        (cvttss2si(ox), cvttss2si(oy))
    }

    fn get_transform_stack_depth(&self) -> i32 {
        self.rd(|s| s.transforms.len()).trunc::<i32>()
    }

    fn is_target_attached(&self) -> bool {
        self.target.borrow().is_some()
    }

    /// `SetTarget`: drops the old engine (Shutdown first), asks the draw
    /// system for an engine for the new target and replays the whole state
    /// into it. The clip rect becomes the target's area and the offset 0;
    /// blt source, tiling and suspension are reset.
    ///
    /// Without a draw system or a matching engine the original calls
    /// through a null engine; here the context is left without one.
    ///
    /// HD UI: the engine's target is the physical buffer of a scaled
    /// DrawContextAsBuffer (the context then draws at its scale, else at
    /// the one of [`DrawContext::set_scale`]); clip rect and canvas area
    /// are kept in logical pixels.
    fn set_target(&self, target: Option<Rc<dyn BufferInterface>>) {
        if same_buffer(self.target.borrow().as_ref(), target.as_ref()) {
            return;
        }
        let old = self.engine.borrow_mut().take();
        if let Some(e) = old {
            e.shutdown();
        }
        *self.target.borrow_mut() = target.clone();
        let Some(target) = target else { return };
        let (target, scale) = scaled_target(&target).unwrap_or((target, self.rd(|s| s.base_scale)));
        self.upd(|s| s.scale = scale);
        let new_val = unscale_rect(&target.get_buffer_area(), scale);
        self.upd(|s| s.clip_rect = new_val);
        let new_val = (0.0, 0.0);
        self.upd(|s| s.offset = new_val);
        let engine = crate::draw::system::draw_system().and_then(|ds| ds.create_engine(&target));
        *self.engine.borrow_mut() = engine.clone();
        let Some(e) = engine else { return };
        e.init(&target);
        e.set_clip_rect(&self.engine_rect(&self.rd(|s| s.clip_rect)));
        e.set_color_table(0, 4, &self.rd(|s| s.colors));
        e.set_alpha_blend(self.rd(|s| s.alpha_blend));
        e.set_blt_modulate(self.rd(|s| s.blt_modulate));
        e.set_antialiasing(self.antialiasing.get());
        e.set_line_thickness(self.engine_thickness(self.line_thickness.get()));
        let mut unused = Rect::default();
        e.set_blt_source(None, 0.0, 0.0, 0.0, 0.0, &mut unused);
        e.set_gradient_transform(None, 0.0, 0.0);
        let mut area = Rect::default();
        e.get_canvas_area(&mut area);
        let new_val = unscale_rect(&area, scale);
        self.upd(|s| s.canvas_area = new_val);
        self.upd(|s| s.blt_active = false);
        self.upd(|s| s.blt_tiling = false);
        self.upd(|s| s.blt_source_scale = 1);
        self.upd(|s| s.suspend_count = 0);
    }

    fn get_engine(&self) -> Option<Rc<dyn DrawContextEngine>> {
        self.eng()
    }

    fn as_gz_draw_context(&self) -> Option<&DrawContext> {
        Some(self)
    }

    fn reset_to_default_state(&self) {
        self.set_alpha_blend(0);
        self.set_blt_modulate(false);
        self.set_antialiasing(false);
        self.set_line_thickness(1.0);
        self.clear_blt();
        self.clear_blt_tiling();
        self.clear_gradient();
    }

    fn set_color(&self, color: u32) {
        self.set_color_index(0, color);
    }

    /// SetColor(index, color): also converts the color to the target's
    /// native format and hands the whole table to the engine. The original
    /// does not check `index` (only 0..3 are used).
    fn set_color_index(&self, index: u32, color: u32) {
        let i = index as usize;
        if i >= 4 {
            return;
        }
        let mut colors = self.rd(|s| s.colors);
        colors[i] = color;
        self.upd(|s| s.colors = colors);
        if let Some(t) = self.target.borrow().clone() {
            let mut native = self.rd(|s| s.native_colors);
            native[i] = t.convert_rgb_value_to_native(
                (color >> 16).trunc::<u8>(),
                (color >> 8).trunc::<u8>(),
                color.trunc::<u8>(),
            );
            self.upd(|s| s.native_colors = native);
        }
        if let Some(e) = self.eng() {
            e.set_color_table(0, 4, &colors);
        }
    }

    fn set_alpha_blend(&self, mode: i32) {
        if self.rd(|s| s.alpha_blend) == mode {
            return;
        }
        self.upd(|s| s.alpha_blend = mode);
        if let Some(e) = self.eng() {
            e.set_alpha_blend(mode);
        }
    }

    fn set_blt_modulate(&self, on: bool) {
        if self.rd(|s| s.blt_modulate) == on {
            return;
        }
        self.upd(|s| s.blt_modulate = on);
        if let Some(e) = self.eng() {
            e.set_blt_modulate(on);
        }
    }

    fn set_antialiasing(&self, on: bool) {
        if self.antialiasing.get() == on {
            return;
        }
        self.antialiasing.set(on);
        if let Some(e) = self.eng() {
            e.set_antialiasing(on);
        }
    }

    /// `SetLineThickness`: negative (and NaN) thickness becomes 0; the
    /// integer copy is the thickness + 0.5 truncated, at least 1.
    fn set_line_thickness(&self, thickness: f32) {
        if self.line_thickness.get() == thickness {
            return;
        }
        let t = if thickness > 0.0 { thickness } else { 0.0 };
        self.line_thickness.set(t);
        let n = cvttss2si(t + 0.5);
        self.line_thickness_int.set(if n != 0 { n } else { 1 });
        if let Some(e) = self.eng() {
            e.set_line_thickness(self.engine_thickness(t));
        }
    }

    fn clear_gradient(&self) {
        if let Some(e) = self.eng() {
            e.set_gradient_transform(None, 0.0, 0.0);
        }
    }

    /// `SetGradientTransform`: passed through untouched (the offset is not
    /// applied).
    ///
    /// HD UI: the origin is a logical target position and the derivatives
    /// are per logical pixel; the engine gets them per physical pixel.
    fn set_gradient_transform(&self, matrix: Option<&[[f32; 4]; 3]>, x: f32, y: f32) {
        let Some(e) = self.eng() else { return };
        let s = self.rd(|s| s.scale);
        match matrix {
            Some(m) if s != 1 => {
                let k = s.to_f32_lossy();
                let mut p = *m;
                for c in 0..4 {
                    p[1][c] = m[1][c] / k;
                    p[2][c] = m[2][c] / k;
                }
                e.set_gradient_transform(Some(&p), x * k, y * k);
            }
            _ => e.set_gradient_transform(matrix, x, y),
        }
    }

    /// `ClearBlt`: SetBlt(0, 0, 0, 1, 1), then the flag is cleared and the
    /// clip recomputed once more.
    fn clear_blt(&self) {
        self.set_blt(None, 0.0, 0.0, 1.0, 1.0);
        self.upd(|s| s.blt_active = false);
        self.recompute_clip_rect();
    }

    /// HD UI: the source's top-left corner goes to the physical position of
    /// (x, y) and the scale becomes physical target pixels per physical
    /// source pixel: a scaled DrawContextAsBuffer is read through the
    /// buffer it wraps, at its scale; any other source has scale 1.
    fn set_blt(&self, source: Option<&Rc<dyn BufferInterface>>, x: f32, y: f32, scale_x: f32, scale_y: f32) {
        let Some(e) = self.eng() else { return };
        let (ox, oy) = self.rd(|s| s.offset);
        let mut r = self.rd(|s| s.blt_rect);
        let s = self.rd(|s| s.scale);
        let scaled_source = source.and_then(scaled_target);
        self.upd(|s| s.hd_tile = false);
        let ok = if s == 1 && scaled_source.is_none() {
            self.upd(|s| s.blt_source_scale = 1);
            *self.hd_blt.borrow_mut() = None;
            self.send_blt_nearest(&*e, false);
            e.set_blt_source(source, x + ox, y + oy, scale_x, scale_y, &mut r)
        } else {
            let (src, ss) = match &scaled_source {
                Some((b, ss)) => (Some(b), *ss),
                None => (source, 1),
            };
            self.upd(|s| s.blt_source_scale = ss);
            *self.hd_blt.borrow_mut() = source.map(|b| HdBlt { source: b.clone(), x, y, scale_x, scale_y });
            // A UI bitmap the caller does not stretch is stretched by the
            // HD factor only: a whole number of physical pixels per source
            // pixel, sampled nearest (SimGL filters stretched textures).
            let whole = s.is_multiple_of(ss) && s != ss;
            self.send_blt_nearest(&*e, whole && scale_x == 1.0 && scale_y == 1.0);
            let k = s.to_f32_lossy();
            let q = k / ss.to_f32_lossy();
            e.set_blt_source(src, (x + ox) * k, (y + oy) * k, scale_x * q, scale_y * q, &mut r)
        };
        self.upd(|s| s.blt_rect = r);
        self.upd(|s| s.blt_active = ok);
        self.recompute_clip_rect();
    }

    /// HD UI: after a tiling of a resampled tile (`set_blt_tiling`) the
    /// engine gets `SetBlt`'s own source back.
    fn clear_blt_tiling(&self) {
        self.upd(|s| s.blt_tiling = false);
        if let Some(e) = self.eng() {
            e.clear_blt_tiling();
        }
        if self.rd(|s| s.hd_tile) {
            let saved = self.hd_blt.borrow().clone();
            if let Some(b) = saved {
                self.set_blt(Some(&b.source), b.x, b.y, b.scale_x, b.scale_y);
            }
        }
        self.recompute_clip_rect();
    }

    /// HD UI: the tile is in source pixels, physical ones for a scaled
    /// source. The engines copy tiles unstretched, so between a source and
    /// a target of different scales (`SetBlt` unstretched) the engine gets a
    /// copy of the tile resampled to the target's scale (`resampled_tile`)
    /// as its source, at `SetBlt`'s position: the tiling of the scale-1
    /// drawing, every pixel a block.
    fn set_blt_tiling(&self, tile: &Rect) {
        self.upd(|s| s.blt_tiling = true);
        if let Some(e) = self.eng() {
            let s = self.rd(|s| s.scale);
            let ss = self.rd(|s| s.blt_source_scale);
            let hd = self.hd_blt.borrow().clone().filter(|b| s != ss && b.scale_x == 1.0 && b.scale_y == 1.0);
            let resampled = hd.as_ref().and_then(|b| {
                let physical = scaled_target(&b.source).map_or_else(|| b.source.clone(), |(p, _)| p);
                resampled_tile(&*physical, &scale_rect(tile, ss), ss, s).map(|t| (b, t))
            });
            match resampled {
                Some((b, t)) => {
                    let (ox, oy) = self.rd(|s| s.offset);
                    let k = s.to_f32_lossy();
                    let mut r = self.rd(|s| s.blt_rect);
                    self.send_blt_nearest(&*e, false);
                    let ok = e.set_blt_source(Some(&t), (b.x + ox) * k, (b.y + oy) * k, 1.0, 1.0, &mut r);
                    self.upd(|s| s.blt_rect = r);
                    self.upd(|s| s.blt_active = ok);
                    self.upd(|s| s.hd_tile = true);
                    e.set_blt_tiling(&t.get_buffer_area());
                }
                None => e.set_blt_tiling(&scale_rect(tile, ss)),
            }
        }
        self.recompute_clip_rect();
    }

    /// Clear: fills the clip rect (already absolute: `DrawNoTransform`).
    fn clear(&self) {
        let c = self.rd(|s| s.clip_rect);
        self.draw_no_transform(
            op::FILL_RECT,
            &[c.left.to_f32_lossy(), c.top.to_f32_lossy(), c.right.to_f32_lossy(), c.bottom.to_f32_lossy()],
            2,
        );
    }

    /// Point: the pixel center.
    fn point(&self, x: i32, y: i32) {
        self.draw(op::POINT, &[x.to_f32_lossy() + 0.5, y.to_f32_lossy() + 0.5], 1);
    }

    /// Line: between pixel centers.
    fn line(&self, x1: i32, y1: i32, x2: i32, y2: i32) {
        self.draw(
            op::LINE,
            &[x1.to_f32_lossy() + 0.5, y1.to_f32_lossy() + 0.5, x2.to_f32_lossy() + 0.5, y2.to_f32_lossy() + 0.5],
            2,
        );
    }

    fn fill(&self, rect: &Rect) {
        self.draw(
            op::FILL_RECT,
            &[rect.left.to_f32_lossy(), rect.top.to_f32_lossy(), rect.right.to_f32_lossy(), rect.bottom.to_f32_lossy()],
            2,
        );
    }

    /// Ellipse: the original passes eDrawingOp 5 (`FillEllipse`) here too, so
    /// it draws a filled ellipse.
    fn ellipse(&self, left: i32, top: i32, right: i32, bottom: i32) {
        self.draw(
            op::FILL_ELLIPSE,
            &[left.to_f32_lossy(), top.to_f32_lossy(), right.to_f32_lossy(), bottom.to_f32_lossy()],
            2,
        );
    }

    fn fill_ellipse(&self, left: i32, top: i32, right: i32, bottom: i32) {
        self.draw(
            op::FILL_ELLIPSE,
            &[left.to_f32_lossy(), top.to_f32_lossy(), right.to_f32_lossy(), bottom.to_f32_lossy()],
            2,
        );
    }

    /// A stretched blt is a fill with the source set as blt source.
    /// Size tests treat `right <= left` as empty even when the subtraction overflows, while the scale uses the wrapped difference.
    /// The source is placed at `dst - src` and then scaled around its own origin, not around `src_rect`. Once stretched, the samples move off the source rect, and a shrunk rect away from (0, 0) samples past the source: a 21×13 source blitted from (6, 4, 11, 11) to (2, 30, 22, 34) reads row 13. Such reads return whatever follows the source in game memory; the software engine (`soft_render/blit.rs`) reads 0 instead.
    fn blt(&self, source: &Rc<dyn BufferInterface>, src_rect: &Rect, dst_rect: &Rect) {
        if src_rect.right <= src_rect.left
            || src_rect.bottom <= src_rect.top
            || dst_rect.right <= dst_rect.left
            || dst_rect.bottom <= dst_rect.top
        {
            return;
        }
        let sw = src_rect.right.wrapping_sub(src_rect.left);
        let sh = src_rect.bottom.wrapping_sub(src_rect.top);
        let dw = dst_rect.right.wrapping_sub(dst_rect.left);
        let dh = dst_rect.bottom.wrapping_sub(dst_rect.top);
        self.set_blt(
            Some(source),
            dst_rect.left.wrapping_sub(src_rect.left).to_f32_lossy(),
            dst_rect.top.wrapping_sub(src_rect.top).to_f32_lossy(),
            dw.to_f32_lossy() / sw.to_f32_lossy(),
            dh.to_f32_lossy() / sh.to_f32_lossy(),
        );
        self.clear_blt_tiling();
        self.fill(dst_rect);
        self.clear_blt();
    }

    /// `BltTiled`: `src_rect` is the tile, repeated from (dst.left + x,
    /// dst.top + y).
    ///
    /// HD UI: between a source and a target of different scales, tile by
    /// tile (`blt_tiled_by_tiles`).
    fn blt_tiled(&self, source: &Rc<dyn BufferInterface>, src_rect: &Rect, dst_rect: &Rect, x: i32, y: i32) {
        if src_rect.right <= src_rect.left
            || src_rect.bottom <= src_rect.top
            || dst_rect.right <= dst_rect.left
            || dst_rect.bottom <= dst_rect.top
        {
            return;
        }
        if self.rd(|s| s.scale) != source_scale(source) {
            return self.blt_tiled_by_tiles(source, src_rect, dst_rect, x, y);
        }
        self.set_blt(
            Some(source),
            dst_rect.left.wrapping_add(x).to_f32_lossy(),
            dst_rect.top.wrapping_add(y).to_f32_lossy(),
            1.0,
            1.0,
        );
        self.set_blt_tiling(src_rect);
        self.fill(dst_rect);
        self.clear_blt_tiling();
        self.clear_blt();
    }

    fn flush(&self) {
        if let Some(e) = self.eng() {
            e.flush();
        }
    }

    fn is_suspended(&self) -> bool {
        self.rd(|s| s.suspend_count) > 0
    }

    /// Suspend: counts, and flushes + suspends the engine every time.
    fn suspend(&self) {
        self.upd(|s| s.suspend_count += 1);
        if let Some(e) = self.eng() {
            e.flush();
            e.suspend();
        }
    }

    /// Resume: the engine resumes when the count gets back to 0.
    fn resume(&self) {
        let n = self.rd(|s| s.suspend_count);
        if n == 0 {
            return;
        }
        let new_val = n - 1;
        self.upd(|s| s.suspend_count = new_val);
        if n - 1 == 0
            && let Some(e) = self.eng()
        {
            e.resume();
        }
    }

    /// Draw: adds the offset to every point.
    fn draw(&self, op: u32, points: &[f32], count: i32) {
        let n = count.max(0).wrap::<usize>();
        let (ox, oy) = self.rd(|s| s.offset);
        let mut moved = vec![0.0f32; n * 2];
        for i in 0..n {
            moved[i * 2] = points[i * 2] + ox;
            moved[i * 2 + 1] = points[i * 2 + 1] + oy;
        }
        self.draw_no_transform(op, &moved, count);
    }

    /// `DrawNoTransform`: the engine decides whether it draws the primitive,
    /// or wants it tessellated or rasterized. Unknown ops are ignored. The
    /// tessellation vectors swap places first.
    fn draw_no_transform(&self, op: u32, points: &[f32], count: i32) {
        self.tess_cur.set(1 - self.tess_cur.get());
        match op {
            op::POINT => self.direct_draw_point(points, count),
            op::LINE => self.direct_draw_line(points, count),
            op::CUBIC_BEZIER => self.direct_draw_cubic_bezier(points, count),
            op::FILL_RECT => self.direct_fill_rect(points, count),
            op::DRAW_ELLIPSE => self.direct_draw_ellipse(points, count),
            op::FILL_ELLIPSE => self.direct_fill_ellipse(points, count),
            op::FILL_TRI => self.direct_fill_tri(points, count),
            op::FILL_QUAD => self.direct_fill_quad(points, count),
            op::FILL_POLYGON => self.direct_fill_polygon(points, count),
            _ => {}
        }
    }

    fn lock(&self, desc: &mut BufferSurfaceDesc, write: bool) -> bool {
        match self.eng() {
            Some(e) => e.lock_target(desc, write),
            None => false,
        }
    }

    fn unlock(&self) {
        if let Some(e) = self.eng() {
            e.unlock_target();
        }
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_and_sync() {
        fn ss<T: Send + Sync>() {}
        ss::<DrawContextState>();
    }

    #[test]
    fn default_state_has_the_constructor_defaults() {
        let s = DrawContextState::new();
        assert_eq!((s.colors, s.native_colors, s.offset), ([0; 4], [0; 4], (0.0, 0.0)));
        assert_eq!((s.scale, s.base_scale, s.blt_source_scale), (1, 1, 1));
        assert!(s.transforms.is_empty() && s.states.is_empty() && !s.blt_active);
    }

    #[test]
    fn transform_and_state_stacks_round_trip_without_borrow_panics() {
        let dc = DrawContext::new();
        dc.upd(|s| s.offset = (3.0, 4.0));
        dc.push_transform();
        dc.upd(|s| s.offset = (0.0, 0.0));
        assert_eq!(dc.get_transform_stack_depth(), 1);
        dc.pop_transform();
        assert_eq!(dc.rd(|s| s.offset), (3.0, 4.0));
        assert_eq!(dc.get_transform_stack_depth(), 0);
        dc.push_state();
        dc.pop_state();
        assert_eq!(dc.rd(|s| s.states.len()), 0);
    }
}
