//! `DrawContextRenderToSimGL` and its factory: the hardware engine built on the `SimGL` driver, used for the screen buffer.
//! Fields beyond the base hardware engine state:
//! - handle to the blt source's hardware cache, and its `SimGL` cache part
//! - driver handle
//! - draw system service, which supplies the cache clock
//! - alpha test threshold used when translucency is off (0.5)
//! - driver state not yet set up (cleared by `HWInit`)
//! - driver state changed, so the UI rendering mode must be reapplied
//! - translucency enabled
//! - something was drawn, so a lazy flush is due
//! - driver can `StretchBlt` (capability flag from the driver's mode data)

use std::cell::RefCell;
use std::rc::Rc;

use framework::Object;
use framework::math::Rect;

use crate::buffer::{BufferHardwareCache, BufferInterface};
use crate::color_type::ct;
use crate::draw::hardware::{HardwareBackend, HardwareState, ImageFragment, ImageTexture, Vertex};

use crate::draw::interfaces::{DrawContextEngine, DrawContextEngineFactory, DrawSystemInterface, op};
use crate::draw::simgl_cache::{BufferSimGLCache, BufferSimGLCacheInterface};
use crate::draw::x86::cvttss2si;
use crate::simgl::driver::GDriverInterface;
use crate::surface::BufferSurfaceDesc;
use framework::cast::*;

/// Driver values the engine passes (eGDDriverState, eGDBlend, eGDTestFunc,
/// eGDMatrixTarget, eGDPrimType, vertex format, texture parameters), as
/// numbers: their meaning belongs to the driver.
mod gd {
    /// Enable/Disable states the engine toggles.
    pub const STATE_0: u32 = 0;
    pub const STATE_1: u32 = 1;
    pub const STATE_4: u32 = 4;
    pub const STATE_5: u32 = 5;
    /// `AlphaFunc` / `BlendFunc` arguments.
    pub const ALPHA_FUNC: u32 = 4;
    pub const BLEND_SRC: u32 = 4;
    pub const BLEND_DST: u32 = 5;
    /// `MatrixMode` targets.
    pub const MODELVIEW: u32 = 0;
    pub const PROJECTION: u32 = 1;
    /// `DrawArrays` primitive types.
    pub const TRIANGLES: u32 = 0;
    pub const QUADS: u32 = 6;
    /// `InterleavedArrays` format of cVertex and its stride.
    pub const VERTEX_FORMAT: u32 = 10;
    pub const VERTEX_STRIDE: i32 = 24;
}

/// `HWDrawTriangleList` / `HWDrawQuadList` batch sizes (vertices).
const MAX_TRIANGLE_VERTICES: i32 = 2046;
const MAX_QUAD_VERTICES: i32 = 2048;

/// Lock flags the blt path uses when locking its source buffer.
const BLT_LOCK: u32 = 0x800;

/// Punt code Draw sends (with a byte 1, then 0) around the plain
/// `StretchBlt` that stands in for a modulated one when translucency is off
/// and the vertex colour is opaque white. `nSGLDX7::cGDriver::Punt` ignores
/// every code.
pub const PUNT_UNTRANSLUCENT_BLT: u32 = 0x6c42_36e7;

/// What Draw returns for a blt it cannot send (unsupported source format,
/// source that does not lock): the context neither tessellates nor
/// rasterizes it, so the rectangle is dropped.
const BLT_UNSUPPORTED: i32 = 3;

/// maxss: the first operand when it is greater, else the second (NaN
/// included).
fn maxss(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

/// minss: the first operand when it is less, else the second.
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

/// `(int)ceilf(v - 0.5)` (roundss $0xa, cvttss2si): the pixel a
/// coordinate falls on.
fn pixel(v: f32) -> i32 {
    cvttss2si((v + -0.5f32).ceil())
}

/// eGDTextureFormat, eGDType and "opaque" (no alpha channel) of a blt
/// source's colour type: X1R5G5B5 and X8R8G8B8 are opaque, R5G6B5 and the
/// 8-bit type have no driver format.
fn blt_format(color_type: u32) -> Option<(u32, u32, bool)> {
    match color_type {
        ct::RGB555 => Some((3, 10, true)),
        ct::ARGB1555 => Some((3, 10, false)),
        ct::ARGB4444 => Some((3, 13, false)),
        ct::XRGB8888 => Some((2, 1, true)),
        ct::ARGB8888 => Some((3, 1, false)),
        _ => None,
    }
}

/// The locked source's memory from byte `offset` to its end, the span the
/// original's pixel pointer reaches into. An offset outside the surface
/// gives an empty span (the original would hand out a pointer past the
/// buffer).
fn source_span(src: &dyn BufferInterface, offset: isize) -> &[u8] {
    let bits = src.get_color_surface_bits();
    let len = (src.get_color_surface_stride().max(0).wrap::<usize>()).saturating_mul(src.height() as usize);
    if bits.is_null() || offset < 0 || offset.cast_unsigned() > len {
        return &[];
    }
    // SAFETY: the source is locked; its surface is `len` bytes from `bits`.
    let start = unsafe { bits.add(offset.cast_unsigned()) };
    // SAFETY: `offset <= len` (checked above), so `len - offset` bytes follow `start` inside the locked surface.
    unsafe { std::slice::from_raw_parts(start, len - offset.cast_unsigned()) }
}

/// Plain-data engine state of the `SimGL` engine (everything but the handles).
#[derive(Clone, Copy, Debug)]
struct SimGlEngineState {
    /// Alpha test threshold used when translucency is off.
    threshold: f32,
    /// Driver state not yet set up (cleared by `HWInit`'s first update).
    needs_setup: bool,
    /// Driver state changed, so the UI rendering mode must be reapplied.
    state_changed: bool,
    /// Translucency enabled.
    translucency: bool,
    /// Something was drawn, so a lazy flush is due.
    drew: bool,
    /// Driver can `StretchBlt`.
    can_stretch_blt: bool,
}

impl Default for SimGlEngineState {
    fn default() -> Self {
        Self {
            threshold: 0.5,
            needs_setup: false,
            state_changed: false,
            translucency: true,
            drew: false,
            can_stretch_blt: false,
        }
    }
}

const _: fn() = || {
    fn s<T: Send + Sync>() {}
    s::<SimGlEngineState>()
};

/// DrawContextRenderToSimGL.
pub struct DrawContextRenderToSimGL {
    base: HardwareState,
    /// 0xf0
    cache: RefCell<Option<Rc<dyn BufferHardwareCache>>>,
    /// 0xf8: the same object seen as BufferSimGLCacheInterface (it can outlive
    /// 0xf0: HWSetImage(null) only drops 0xf0).
    simgl_cache: RefCell<Option<Rc<dyn BufferHardwareCache>>>,
    /// 0x100
    driver: RefCell<Option<Rc<dyn GDriverInterface>>>,
    /// 0x108
    draw_system: Option<Rc<dyn DrawSystemInterface>>,
    /// Plain-data engine flags and threshold.
    st: RefCell<SimGlEngineState>,
}

impl DrawContextRenderToSimGL {
    /// Constructor; keeps the draw system service, which supplies the cache clock.
    pub fn new() -> Rc<DrawContextRenderToSimGL> {
        Rc::new(DrawContextRenderToSimGL {
            base: HardwareState::new(),
            cache: RefCell::new(None),
            simgl_cache: RefCell::new(None),
            driver: RefCell::new(None),
            draw_system: crate::draw::system::draw_system(),
            st: RefCell::new(SimGlEngineState::default()),
        })
    }

    /// Runs `f` on the engine state; the borrow ends before this returns.
    fn with_st<R>(&self, f: impl FnOnce(&mut SimGlEngineState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }

    /// The hardware part, for inspection.
    pub fn hardware(&self) -> &HardwareState {
        &self.base
    }

    /// The driver, cloned out of its cell (the original calls through it
    /// unchecked; without one nothing is done).
    fn drv(&self) -> Option<Rc<dyn GDriverInterface>> {
        self.driver.borrow().clone()
    }

    /// Runs `f` on the image's hardware cache seen as a tiled texture cache; None when no image cache is set.
    fn with_simgl_cache<R>(&self, f: impl FnOnce(&dyn BufferSimGLCacheInterface) -> R) -> Option<R> {
        let cache = self.simgl_cache.borrow().clone()?;
        let simgl = cache.as_simgl_cache()?;
        Some(f(&*simgl))
    }

    /// The fixed part of the driver state the UI rendering relies on
    /// (shared by Resume and the first `HWUpdateState`).
    fn set_base_driver_state(&self, d: &dyn GDriverInterface) {
        d.disable(gd::STATE_4);
        d.alpha_func(gd::ALPHA_FUNC, 0.5);
        d.disable(gd::STATE_5);
        d.disable(gd::STATE_1);
        d.blend_func(gd::BLEND_SRC, gd::BLEND_DST);
        d.matrix_mode(gd::MODELVIEW);
        d.load_identity();
    }

    /// The `SetUIRenderingMode` / `LazyFlush` pair of Suspend and `HWShutdown`.
    fn release_screen(&self) {
        let Some(gs) = crate::services::graphic_system() else { return };
        if self.with_st(|st| std::mem::take(&mut st.state_changed)) {
            gs.set_ui_rendering_mode();
        }
        if self.with_st(|st| std::mem::take(&mut st.drew)) {
            gs.lazy_flush();
        }
    }

    /// `HWDrawTriangleList` / `HWDrawQuadList`: batches through
    /// `InterleavedArrays` + `DrawArrays`.
    fn draw_batches(&self, vertices: &[Vertex], prim: u32, limit: i32) {
        let mut n = vertices.len().trunc::<i32>();
        let mut at = 0usize;
        if let Some(d) = self.drv() {
            while n > 0 {
                let c = if n < limit + 1 { n } else { limit };
                // SAFETY: the driver reads the vertices during DrawArrays,
                // while `vertices` is borrowed.
                unsafe {
                    d.interleaved_arrays(gd::VERTEX_FORMAT, gd::VERTEX_STRIDE, vertices[at..].as_ptr().cast::<u8>());
                };
                d.draw_arrays(prim, 0, c);
                at += c.wrap::<usize>();
                n -= c;
            }
        }
        self.with_st(|st| st.drew = true);
    }

    /// Blt branch of `Draw`: each filled rectangle (`count / 2` of them, four floats each) is clipped to the clip rect, snapped to pixels (`ceil(v - 0.5)`) and mapped back into the blt source through its position and scale.
    /// The source pixels go to the driver's `StretchBlt` untouched; the driver scales them to the destination.
    /// With blt tiling the source span is cut into tiles, one unscaled blt each, placed from the blt position.
    /// The engine state (`HWUpdateState`, the transform) is not involved.
    fn draw_stretch_blt(&self, src: &Rc<dyn BufferInterface>, points: &[f32], count: i32) -> i32 {
        let Some(d) = self.drv() else { return 0 };
        let rects = (count >> 1).max(0).wrap::<usize>();
        for p in points.as_chunks::<4>().0.iter().take(rects) {
            let clip = self.base.st.borrow().clip;
            let l = maxss(clip.left.to_f32_lossy(), p[0]);
            let r = minss(clip.right.to_f32_lossy(), p[2]);
            let (x0, x1) = (pixel(l), pixel(r));
            if x1 <= x0 {
                continue;
            }
            let t = maxss(clip.top.to_f32_lossy(), p[1]);
            let b = minss(clip.bottom.to_f32_lossy(), p[3]);
            let (y0, y1) = (pixel(t), pixel(b));
            if y1 <= y0 {
                continue;
            }
            let (px, py) = self.base.st.borrow().blt_pos;
            let (scale_x, scale_y) = self.base.st.borrow().blt_scale;
            // GetTransparentColor leaves the key word alone without a colour
            // key; the original then passes an unwritten stack word, 0 here.
            let key = src.get_transparent_color();
            let (color_key, key) = (key.is_some(), key.unwrap_or(0));
            let Some((format, data_type, opaque)) = blt_format(src.get_color_type().color_type) else {
                return BLT_UNSUPPORTED;
            };
            if !src.lock(BLT_LOCK) {
                return BLT_UNSUPPORTED;
            }
            let sx0 = pixel((l - px) / scale_x);
            let sy0 = pixel((t - py) / scale_y);
            let sx1 = pixel((r - px) / scale_x);
            let sy1 = pixel((b - py) / scale_y);
            let bpp = src.get_bytes_per_pixel().cast_signed();
            let stride = src.get_color_surface_stride();
            d.pixel_store(0, stride.wrapping_div(bpp));
            let blt = |x: i32, y: i32, w: i32, h: i32, sw: i32, sh: i32, offset: isize| {
                let data = source_span(src.as_ref(), offset);
                self.send_blt(d.as_ref(), [x, y, w, h, sw, sh], format, data_type, data, color_key, key, opaque);
            };
            if self.base.st.borrow().tiling {
                let tile = self.base.st.borrow().tile;
                self.for_each_tile(
                    &tile,
                    [sx0, sy0, sx1, sy1],
                    (cvttss2si(px), cvttss2si(py)),
                    |dx, dy, dw, dh, cs, rs| {
                        let offset = tile.top.wrapping_add(rs).wrapping_mul(stride) as isize
                            + tile.left.wrapping_add(cs).wrapping_mul(bpp) as isize;
                        blt(dx, dy, dw, dh, dw, dh, offset);
                    },
                );
            } else {
                let offset = stride.wrapping_mul(sy0) as isize + bpp.wrapping_mul(sx0) as isize;
                blt(
                    x0,
                    y0,
                    x1.wrapping_sub(x0),
                    y1.wrapping_sub(y0),
                    sx1.wrapping_sub(sx0),
                    sy1.wrapping_sub(sy0),
                    offset,
                );
            }
            src.unlock(BLT_LOCK);
            self.with_st(|st| st.drew = true);
        }
        0
    }

    /// The tile loop of the blt branch: the source span `s` (x0, y0, x1, y1)
    /// cut by the tile size into the tiles it crosses (floor division),
    /// rows of tiles outer. `f` gets the destination rectangle (from the
    /// blt position `origin`, unscaled) and the span's start inside the
    /// tile. An empty tile makes the original divide by zero (a SIGFPE);
    /// nothing is drawn here instead.
    fn for_each_tile(
        &self,
        tile: &Rect,
        s: [i32; 4],
        origin: (i32, i32),
        mut f: impl FnMut(i32, i32, i32, i32, i32, i32),
    ) {
        let tw = tile.right.wrapping_sub(tile.left);
        let th = tile.bottom.wrapping_sub(tile.top);
        let [sx0, sy0, sx1, sy1] = s;
        let floor_start = |v: i32, n: i32| (if v >= 0 { v } else { v.wrapping_add(1).wrapping_sub(n) }).checked_div(n);
        let floor_end = |v: i32, n: i32| v.wrapping_add(if v > 0 { -1 } else { n.wrapping_neg() }).checked_div(n);
        let (Some(tx0), Some(ty0), Some(tx1), Some(ty1)) =
            (floor_start(sx0, tw), floor_start(sy0, th), floor_end(sx1, tw), floor_end(sy1, th))
        else {
            return;
        };
        let mut ty = ty0;
        while ty <= ty1 {
            let row = ty.wrapping_mul(th);
            let rs = sy0.wrapping_sub(row).max(0);
            let re = sy1.wrapping_sub(row).min(th);
            let dy = row.wrapping_add(origin.1).wrapping_add(rs);
            let mut tx = tx0;
            while tx <= tx1 {
                let col = tx.wrapping_mul(tw);
                let cs = sx0.wrapping_sub(col).max(0);
                let ce = sx1.wrapping_sub(col).min(tw);
                let dx = origin.0.wrapping_add(col).wrapping_add(cs);
                f(dx, dy, ce.wrapping_sub(cs), re.wrapping_sub(rs), cs, rs);
                tx = tx.wrapping_add(1);
            }
            ty = ty.wrapping_add(1);
        }
    }

    /// Picks the blt slot as Draw does: plain without alpha blending,
    /// `StretchBltAlpha` (with the vertex colour) unless the blt is modulated
    /// and the source has alpha, then `StretchBltAlphaModulate` — or, with
    /// translucency off and an opaque white vertex colour, a plain
    /// `StretchBlt` bracketed by `Punt(PUNT_UNTRANSLUCENT_BLT`, 1 / 0).
    #[allow(clippy::too_many_arguments)]
    fn send_blt(
        &self,
        d: &dyn GDriverInterface,
        r: [i32; 6],
        format: u32,
        data_type: u32,
        pixels: &[u8],
        color_key: bool,
        key: u32,
        opaque: bool,
    ) {
        let [x, y, w, h, sw, sh] = r;
        let color = self.base.st.borrow().colors[0];
        let translucency = self.st.borrow().translucency;
        if !self.base.st.borrow().alpha_blend {
            d.stretch_blt(x, y, w, h, sw, sh, format, data_type, pixels, color_key, key);
        } else if !self.base.st.borrow().blt_modulate || opaque {
            d.stretch_blt_alpha(x, y, w, h, sw, sh, format, data_type, pixels, color_key, key, color);
        } else if !translucency && color == 0xffff_ffff {
            let mut on = 1u8;
            d.punt(PUNT_UNTRANSLUCENT_BLT, (&raw mut on).cast());
            d.stretch_blt(x, y, w, h, sw, sh, format, data_type, pixels, color_key, key);
            on = 0;
            d.punt(PUNT_UNTRANSLUCENT_BLT, (&raw mut on).cast());
        } else {
            d.stretch_blt_alpha_modulate(x, y, w, h, sw, sh, format, data_type, pixels, color_key, key, color);
        }
    }
}

impl HardwareBackend for DrawContextRenderToSimGL {
    /// `HWInit`: takes the graphic system's driver and reads whether it can
    /// `StretchBlt` (sGDMode byte 46; always 0 with the Mac driver).
    fn hw_init(&self) -> bool {
        let Some(gs) = crate::services::graphic_system() else { return false };
        let d = gs.get_gdriver();
        *self.driver.borrow_mut() = d.clone();
        let Some(d) = d else { return false };
        let mode = d.get_current_video_mode_info().unwrap_or_default();
        self.with_st(|st| {
            st.can_stretch_blt = mode.flag_2e != 0;
            st.needs_setup = true;
        });
        true
    }

    fn hw_shutdown(&self) {
        if self.driver.borrow_mut().take().is_none() {
            return;
        }
        self.release_screen();
    }

    /// `HWUpdateState`: the first time also sets the fixed state; then
    /// texturing follows the blt source, alpha test / blending follow the
    /// alpha mode, the translucency setting and the source's color key,
    /// and the texture environment follows blt modulate.
    fn hw_update_state(&self) {
        self.with_st(|st| st.state_changed = true);
        let Some(d) = self.drv() else { return };
        if self.with_st(|st| std::mem::take(&mut st.needs_setup)) {
            if let Some(gs) = crate::services::graphic_system() {
                gs.set_ui_rendering_mode();
            }
            self.set_base_driver_state(d.as_ref());
        }
        let source = self.base.blt_source.borrow().clone();
        if source.is_some() {
            d.enable(gd::STATE_5);
        } else {
            d.disable(gd::STATE_5);
        }
        let st = *self.st.borrow();
        if self.base.st.borrow().alpha_blend {
            if st.translucency || self.base.st.borrow().alpha_blend_full {
                d.enable(gd::STATE_4);
                d.alpha_func(gd::ALPHA_FUNC, 0.0);
            } else {
                d.disable(gd::STATE_4);
                d.alpha_func(gd::ALPHA_FUNC, st.threshold);
            }
            d.enable(gd::STATE_0);
        } else {
            d.disable(gd::STATE_4);
            d.alpha_func(gd::ALPHA_FUNC, 0.5);
            if source.is_some_and(|s| s.get_transparency()) {
                d.enable(gd::STATE_0);
            } else {
                d.disable(gd::STATE_0);
            }
        }
        d.tex_env_mode(0, 0, u32::from(self.base.st.borrow().blt_modulate));
    }

    /// `HWSetViewport`: y measured from the bottom of the target.
    fn hw_set_viewport(&self, r: &Rect) {
        self.with_st(|st| st.state_changed = true);
        if let Some(d) = self.drv() {
            d.set_viewport(
                r.left.cast_unsigned(),
                self.base.st.borrow().height.wrapping_sub(r.bottom).cast_unsigned(),
                r.right.wrapping_sub(r.left).cast_unsigned(),
                r.bottom.wrapping_sub(r.top).cast_unsigned(),
            );
        }
    }

    fn hw_set_transform(&self, m: &[f32; 16]) {
        self.with_st(|st| st.state_changed = true);
        if let Some(d) = self.drv() {
            d.matrix_mode(gd::PROJECTION);
            d.load_matrix(m);
        }
    }

    /// `HWSetImage`: the source's hardware cache, created (a
    /// BufferSimGLCache) when it has none.
    fn hw_set_image(&self, image: Option<&Rc<dyn BufferInterface>>) -> bool {
        *self.cache.borrow_mut() = None;
        let Some(image) = image else { return false };
        let mut cache = image.get_hardware_cache();
        if cache.is_none() {
            let created: Rc<dyn BufferHardwareCache> = BufferSimGLCache::new();
            if image.set_hardware_cache(Some(created.clone())) {
                cache = Some(created);
            }
        }
        *self.cache.borrow_mut() = cache.clone();
        if let Some(c) = cache {
            *self.simgl_cache.borrow_mut() = None;
            let is_simgl = c.as_simgl_cache().is_some();
            if is_simgl {
                *self.simgl_cache.borrow_mut() = Some(c);
                return true;
            }
            *self.cache.borrow_mut() = None;
        }
        *self.simgl_cache.borrow_mut() = None;
        false
    }

    /// `HWGetImageFragments`: refreshes the cache at the draw system's clock
    /// and lists every tile and sub-tile.
    fn hw_get_image_fragments(&self, textures: &mut Vec<ImageTexture>, fragments: &mut Vec<ImageFragment>) {
        if let Some(c) = self.cache.borrow().clone() {
            let clock = self.draw_system.as_ref().map_or(0, |ds| ds.get_buffer_cache_clock());
            c.refresh(clock);
        }
        let _ = self.with_simgl_cache(|cache| {
            let count = cache.get_tile_count().cast_signed();
            for i in 0..count.max(0).cast_unsigned() {
                let tile = cache.get_tile(i);
                textures.push(ImageTexture {
                    texture: tile.texture,
                    fragment_count: tile.sub_tiles.len().trunc::<u32>(),
                    size: tile.size,
                });
                for s in &tile.sub_tiles {
                    let (w, h) = (s.width.cast_signed(), s.height.cast_signed());
                    let (sx, sy, tx, ty) =
                        (s.src_x.cast_signed(), s.src_y.cast_signed(), s.tile_x.cast_signed(), s.tile_y.cast_signed());
                    fragments.push(ImageFragment {
                        image: Rect::new(sx, sy, w.wrapping_add(sx), h.wrapping_add(sy)),
                        tile: Rect::new(tx, ty, w.wrapping_add(tx), h.wrapping_add(ty)),
                    });
                }
            }
        });
    }

    /// `HWSetTexture`: stage 0; filtering when stretched, wrapping or
    /// clamping.
    fn hw_set_texture(&self, texture: u32, filtered: bool, wrap: bool) {
        let Some(d) = self.drv() else { return };
        d.set_texture(texture, 0);
        let f = u32::from(filtered);
        d.tex_parameter(0, 1, f);
        d.tex_parameter(0, 0, f);
        let w = if wrap { 3 } else { 2 };
        d.tex_parameter(0, 2, w);
        d.tex_parameter(0, 3, w);
    }

    fn hw_draw_triangle_list(&self, vertices: &[Vertex]) {
        self.draw_batches(vertices, gd::TRIANGLES, MAX_TRIANGLE_VERTICES);
    }

    fn hw_draw_quad_list(&self, vertices: &[Vertex]) {
        self.draw_batches(vertices, gd::QUADS, MAX_QUAD_VERTICES);
    }
}

impl Object for DrawContextRenderToSimGL {
    // Exposes the unknown base interface and the draw context engine interface.
    framework::interfaces! { DrawContextRenderToSimGL {
        dyn Object,
        dyn DrawContextEngine,
    } }
}

impl DrawContextEngine for DrawContextRenderToSimGL {
    fn init(&self, target: &Rc<dyn BufferInterface>) -> bool {
        self.base.init(self, target)
    }

    /// Shutdown: `HWShutdown`.
    fn shutdown(&self) {
        self.hw_shutdown();
    }

    fn get_canvas_area(&self, area: &mut Rect) {
        self.base.get_canvas_area(area);
    }

    fn set_clip_rect(&self, clip: &Rect) {
        self.base.set_clip_rect(clip);
    }

    fn set_color_table(&self, start: i32, count: i32, colors: &[u32]) {
        self.base.set_color_table(start, count, colors);
    }

    fn set_alpha_blend(&self, mode: i32) {
        self.base.set_alpha_blend(mode);
    }

    fn set_blt_modulate(&self, on: bool) {
        self.base.set_blt_modulate(on);
    }

    fn set_antialiasing(&self, on: bool) {
        self.base.set_antialiasing(on);
    }

    fn set_line_thickness(&self, _thickness: f32) {}

    fn set_gradient_transform(&self, matrix: Option<&[[f32; 4]; 3]>, x: f32, y: f32) {
        self.base.set_gradient_transform(matrix, x, y);
    }

    fn set_blt_source(
        &self,
        source: Option<&Rc<dyn BufferInterface>>,
        x: f32,
        y: f32,
        scale_x: f32,
        scale_y: f32,
        out: &mut Rect,
    ) -> bool {
        self.base.set_blt_source(self, source, x, y, scale_x, scale_y, out)
    }

    fn clear_blt_tiling(&self) {
        self.base.clear_blt_tiling();
    }

    fn set_blt_tiling(&self, tile: &Rect) {
        self.base.set_blt_tiling(tile);
    }

    /// HD UI: the hardware part samples the next blt sources nearest.
    fn set_blt_nearest(&self, on: bool) {
        self.base.st.borrow_mut().blt_nearest = on;
    }

    fn flush(&self) {}

    /// Suspend: the hardware part marks everything dirty, then the screen
    /// gets its UI mode back and a lazy flush if something was drawn.
    fn suspend(&self) {
        self.base.suspend();
        self.release_screen();
    }

    /// Resume: reads the translucency setting and resets the fixed driver
    /// state (texturing is turned on with the alpha test).
    fn resume(&self) {
        self.with_st(|st| st.translucency = true);
        if let Some(gs) = crate::services::graphic_system() {
            gs.set_ui_rendering_mode();
            let t = gs.is_translucency_enabled();
            let threshold = (!t).then(|| gs.get_translucency_threshold());
            self.with_st(|st| {
                st.translucency = t;
                if let Some(th) = threshold {
                    st.threshold = th;
                }
            });
        }
        let Some(d) = self.drv() else { return };
        d.disable(gd::STATE_4);
        d.enable(gd::STATE_0);
        d.alpha_func(gd::ALPHA_FUNC, 0.5);
        d.disable(gd::STATE_5);
        d.disable(gd::STATE_1);
        d.blend_func(gd::BLEND_SRC, gd::BLEND_DST);
        d.matrix_mode(gd::MODELVIEW);
        d.load_identity();
    }

    fn lock_target(&self, _desc: &mut BufferSurfaceDesc, _write: bool) -> bool {
        false
    }

    fn unlock_target(&self) {}

    /// Draw: filled rectangles with a blt source go straight to the
    /// driver's `StretchBlt`* when the video mode reports the blt capability
    /// (0x11c, sGDMode byte 46; never set by the Mac driver, whose
    /// `StretchBlt`* only set an error); everything else goes through the
    /// hardware part.
    fn draw(&self, op: u32, points: &[f32], count: i32) -> i32 {
        if op == op::FILL_RECT && self.st.borrow().can_stretch_blt {
            let source = self.base.blt_source.borrow().clone();
            if let Some(src) = source {
                return self.draw_stretch_blt(&src, points, count);
            }
        }
        self.base.draw(self, op, points, count)
    }

    fn draw_preclipped_span_list(&self, _spans: &[u32], _count: i32) {}
}

/// DrawContextRenderToSimGLFactory: engines for screen buffers only.
pub struct DrawContextRenderToSimGLFactory {}

impl DrawContextRenderToSimGLFactory {
    pub fn new() -> Rc<DrawContextRenderToSimGLFactory> {
        Rc::new(DrawContextRenderToSimGLFactory {})
    }
}

impl Object for DrawContextRenderToSimGLFactory {
    // Exposes the draw context engine factory interface and the unknown base interface.
    framework::interfaces! { DrawContextRenderToSimGLFactory {
        dyn DrawContextEngineFactory,
        dyn Object,
    } }
}

impl DrawContextEngineFactory for DrawContextRenderToSimGLFactory {
    /// `CreateEngine`: only for targets that QI to ScreenBufferInterface.
    fn create_engine(&self, target: &Rc<dyn BufferInterface>) -> Option<Rc<dyn DrawContextEngine>> {
        target.query_screen_buffer()?;
        let e: Rc<dyn DrawContextEngine> = DrawContextRenderToSimGL::new();
        Some(e)
    }
}
