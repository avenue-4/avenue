//! Stand-ins for the Graphic module, for tests and for the example while the
//! Graphic crate's draw context is being written:
//!
//! - [`MemBuffer`]: a BufferInterface over 32-bit `0xAARRGGBB` pixels (native
//!   colour = packed RGB, alpha in the top byte), with the transparent-colour
//!   behaviour PixelBuffer has (colour key in the low 24 bits).
//! - [`SoftDrawContext`]: a DrawContextInterface that rasterises Fill / Blt /
//!   Line / Point into a [`MemBuffer`] with offset, clip, alpha blend and
//!   modulation, and records every call in order (tests compare the call
//!   sequence `Window` makes with the original one).
//! - [`MonoFont`]: a FontInterface with fixed metrics that draws boxes for glyphs.
//! - [`TestGraphicSystem`] / [`TestDrawSystem`]: `GS()` and the draw
//!   system, creating `MemBuffers`.
//!
//! None of this is a port of the original; it is the test double the real
//! Graphic objects replace.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use framework::math::Rect;

use crate::draw::{BufferInterface, DrawContextInterface, DrawSystemInterface, FontInterface, GraphicSystemInterface};
use crate::types::Point;
use framework::cast::*;

/// A software buffer of `0xAARRGGBB` pixels.
pub struct MemBuffer {
    /// Logical size (what `Window` sees).
    w: Cell<u32>,
    h: Cell<u32>,
    /// Physical pixels per logical pixel (HD UI: layout stays logical,
    /// storage and rasterisation are `scale` times finer).
    scale: Cell<u32>,
    pixels: RefCell<Vec<u32>>,
    transparent: Cell<Option<u32>>,
    shade: Cell<Option<(u8, u8, u8, u8)>>,
    locks: Cell<u32>,
    ctx: RefCell<Option<Rc<SoftDrawContext>>>,
    self_weak: RefCell<Weak<MemBuffer>>,
}

impl MemBuffer {
    pub fn new(w: u32, h: u32) -> Rc<MemBuffer> {
        MemBuffer::new_scaled(w, h, 1)
    }

    /// A buffer of `w × h` logical pixels stored at `scale` physical pixels each.
    pub fn new_scaled(w: u32, h: u32, scale: u32) -> Rc<MemBuffer> {
        let scale = scale.max(1);
        let b = Rc::new(MemBuffer {
            w: Cell::new(w),
            h: Cell::new(h),
            scale: Cell::new(scale),
            pixels: RefCell::new(vec![0xFF00_0000; (w * h * scale * scale) as usize]),
            transparent: Cell::new(None),
            shade: Cell::new(None),
            locks: Cell::new(0),
            ctx: RefCell::new(None),
            self_weak: RefCell::new(Weak::new()),
        });
        *b.self_weak.borrow_mut() = Rc::downgrade(&b);
        b
    }

    /// Wraps decoded RGBA pixels (row-major).
    pub fn from_rgba(w: u32, h: u32, rgba: &[u8]) -> Rc<MemBuffer> {
        let b = MemBuffer::new(w, h);
        {
            let mut p = b.pixels.borrow_mut();
            for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate().take((w * h) as usize) {
                p[i] = (u32::from(px[3])) << 24 | (u32::from(px[0])) << 16 | (u32::from(px[1])) << 8 | u32::from(px[2]);
            }
        }
        b
    }

    pub fn pixels(&self) -> std::cell::Ref<'_, Vec<u32>> {
        self.pixels.borrow()
    }

    /// The pixel at a logical position (top-left physical pixel of its block).
    pub fn pixel(&self, x: u32, y: u32) -> u32 {
        let s = self.scale.get();
        self.get(x.cast_signed() * s.cast_signed(), y.cast_signed() * s.cast_signed())
    }

    pub fn scale(&self) -> u32 {
        self.scale.get()
    }

    /// Physical size of the storage.
    pub fn physical_size(&self) -> (u32, u32) {
        (self.w.get() * self.scale.get(), self.h.get() * self.scale.get())
    }

    /// Writes a physical pixel (fonts and rasterisers use this).
    pub fn put_physical(&self, x: i32, y: i32, c: u32) {
        self.put(x, y, c);
    }

    /// Reads a physical pixel.
    pub fn get_physical(&self, x: i32, y: i32) -> Option<u32> {
        let (pw, ph) = self.physical_size();
        if x < 0 || y < 0 || x >= pw.cast_signed() || y >= ph.cast_signed() {
            return None;
        }
        Some(self.get(x, y))
    }

    /// RGBA bytes (for PNG output).
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.borrow().len() * 4);
        for &p in self.pixels.borrow().iter() {
            out.extend_from_slice(&[(p >> 16).trunc::<u8>(), (p >> 8).trunc::<u8>(), p.trunc::<u8>(), 0xFF]);
        }
        out
    }

    /// The software draw context bound to this buffer, created on first use.
    pub fn soft_context(&self) -> Rc<SoftDrawContext> {
        self.ctx.borrow_mut().get_or_insert_with(|| SoftDrawContext::new(&self.rc())).clone()
    }

    fn rc(&self) -> Rc<MemBuffer> {
        self.self_weak.borrow().upgrade().expect("MemBuffer alive")
    }

    /// Physical write.
    fn put(&self, x: i32, y: i32, c: u32) {
        let (pw, ph) = self.physical_size();
        if x < 0 || y < 0 || x >= pw.cast_signed() || y >= ph.cast_signed() {
            return;
        }
        self.pixels.borrow_mut()[(y.cast_unsigned() * pw + x.cast_unsigned()) as usize] = c;
    }

    /// Physical read.
    fn get(&self, x: i32, y: i32) -> u32 {
        let (pw, _) = self.physical_size();
        self.pixels.borrow()[(y.cast_unsigned() * pw + x.cast_unsigned()) as usize]
    }

    /// Writes a logical pixel (its whole physical block).
    fn put_logical(&self, x: i32, y: i32, c: u32) {
        let s = self.scale.get().cast_signed();
        for yy in 0..s {
            for xx in 0..s {
                self.put(x * s + xx, y * s + yy, c);
            }
        }
    }
}

impl BufferInterface for MemBuffer {
    fn init(&self, width: u32, height: u32, _color_type: u32) -> bool {
        self.w.set(width);
        self.h.set(height);
        let s = self.scale.get();
        *self.pixels.borrow_mut() = vec![0xFF00_0000; (width * height * s * s) as usize];
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn uninitialize(&self) -> bool {
        true
    }
    fn lock(&self, _flags: u32) -> bool {
        self.locks.set(self.locks.get() + 1);
        true
    }
    fn unlock(&self, _flags: u32) -> bool {
        self.locks.set(self.locks.get().saturating_sub(1));
        true
    }
    fn is_locked(&self) -> bool {
        self.locks.get() > 0
    }
    fn width(&self) -> u32 {
        self.w.get()
    }
    fn height(&self) -> u32 {
        self.h.get()
    }
    fn get_buffer_area(&self) -> Rect {
        Rect::new(0, 0, self.w.get().cast_signed(), self.h.get().cast_signed())
    }
    fn get_color_type(&self) -> u32 {
        crate::draw::color_type::XRGB8888
    }
    fn get_bits_per_pixel(&self) -> u32 {
        32
    }
    fn get_bytes_per_pixel(&self) -> u32 {
        4
    }
    fn fill(&self, color: u32, rect: &Rect, clip: Option<&Rect>) -> bool {
        let mut r = *rect;
        if let Some(c) = clip {
            r = Rect::new(r.left.max(c.left), r.top.max(c.top), r.right.min(c.right), r.bottom.min(c.bottom));
        }
        for y in r.top.max(0)..r.bottom.min(self.h.get().cast_signed()) {
            for x in r.left.max(0)..r.right.min(self.w.get().cast_signed()) {
                self.put_logical(x, y, color | 0xFF00_0000);
            }
        }
        true
    }
    fn fill_all(&self, color: u32, clip: Option<&Rect>) -> bool {
        let a = self.get_buffer_area();
        self.fill(color, &a, clip)
    }
    fn get_pixel(&self, x: u32, y: u32) -> u32 {
        self.pixel(x, y) & 0x00FF_FFFF
    }
    fn set_pixel(&self, x: u32, y: u32, value: u32) {
        self.put_logical(x.cast_signed(), y.cast_signed(), value | 0xFF00_0000);
    }
    fn set_transparency(&self, color: u32) {
        self.transparent.set(Some(color & 0x00FF_FFFF));
    }
    fn get_transparency(&self) -> bool {
        self.transparent.get().is_some()
    }
    fn is_pixel_transparent(&self, x: u32, y: u32) -> bool {
        if x >= self.w.get() || y >= self.h.get() {
            return false;
        }
        let p = self.pixel(x, y);
        match self.transparent.get() {
            Some(k) => p & 0x00FF_FFFF == k,
            None => p >> 24 == 0,
        }
    }
    fn get_transparent_color(&self) -> Option<u32> {
        self.transparent.get()
    }
    fn remove_transparency(&self) {
        self.transparent.set(None);
    }
    fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, _thickness: u32) -> bool {
        raster_line(x1, y1, x2, y2, |x, y| self.put_logical(x, y, color | 0xFF00_0000));
        true
    }
    fn blt(&self, src: &dyn BufferInterface, src_rect: &Rect, dst_rect: &Rect, clip: Option<&Rect>) -> bool {
        let key = src.get_transparent_color();
        for y in 0..src_rect.bottom - src_rect.top {
            for x in 0..src_rect.right - src_rect.left {
                let (dx, dy) = (dst_rect.left + x, dst_rect.top + y);
                if let Some(c) = clip
                    && !c.contains(dx, dy)
                {
                    continue;
                }
                let (sx, sy) = (src_rect.left + x, src_rect.top + y);
                if sx < 0 || sy < 0 || sx >= src.width().cast_signed() || sy >= src.height().cast_signed() {
                    continue;
                }
                let p = src.get_pixel(sx.cast_unsigned(), sy.cast_unsigned());
                if key.is_some_and(|k| p & 0x00FF_FFFF == k) {
                    continue;
                }
                self.put_logical(dx, dy, p | 0xFF00_0000);
            }
        }
        true
    }
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32 {
        crate::types::pack_rgb(r, g, b)
    }
    fn convert_native_value_to_rgb(&self, value: u32) -> (u8, u8, u8) {
        crate::types::unpack_rgb(value)
    }
    fn convert_rgba_value_to_native(&self, r: u8, g: u8, b: u8, a: u8) -> u32 {
        (u32::from(a)) << 24 | crate::types::pack_rgb(r, g, b)
    }
    fn convert_native_value_to_rgba(&self, value: u32) -> (u8, u8, u8, u8) {
        let (r, g, b) = crate::types::unpack_rgb(value);
        (r, g, b, (value >> 24) as u8)
    }
    fn is_ready(&self) -> bool {
        true
    }
    fn draw_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        Some(self.soft_context())
    }
    fn set_shade_color(&self, r: u8, g: u8, b: u8, a: u8) -> bool {
        self.shade.set(Some((r, g, b, a)));
        true
    }
    fn get_shade_color(&self) -> Option<(u8, u8, u8, u8)> {
        self.shade.get()
    }
}

fn raster_line(x1: i32, y1: i32, x2: i32, y2: i32, mut f: impl FnMut(i32, i32)) {
    let (dx, dy) = ((x2 - x1).abs(), -(y2 - y1).abs());
    let (sx, sy) = (if x1 < x2 { 1 } else { -1 }, if y1 < y2 { 1 } else { -1 });
    let (mut x, mut y, mut err) = (x1, y1, dx + dy);
    loop {
        f(x, y);
        if x == x2 && y == y2 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

#[derive(Clone, Copy)]
struct DcState {
    color: u32,
    alpha: i32,
    modulate: bool,
}

/// A recording, rasterising DrawContextInterface over a [`MemBuffer`].
pub struct SoftDrawContext {
    target: RefCell<Weak<MemBuffer>>,
    origin: Cell<Point>,
    clip: Cell<Rect>,
    transforms: RefCell<Vec<(Point, Rect)>>,
    state: Cell<DcState>,
    states: RefCell<Vec<DcState>>,
    suspended: Cell<bool>,
    /// Every call, as `name(args)`.
    pub log: RefCell<Vec<String>>,
}

impl SoftDrawContext {
    pub fn new(target: &Rc<MemBuffer>) -> Rc<SoftDrawContext> {
        let area = target.get_buffer_area();
        Rc::new(SoftDrawContext {
            target: RefCell::new(Rc::downgrade(target)),
            origin: Cell::new(Point::new(0, 0)),
            clip: Cell::new(area),
            transforms: RefCell::new(Vec::new()),
            state: Cell::new(DcState { color: u32::MAX, alpha: 0, modulate: false }),
            states: RefCell::new(Vec::new()),
            suspended: Cell::new(false),
            log: RefCell::new(Vec::new()),
        })
    }

    fn rec(&self, s: String) {
        self.log.borrow_mut().push(s);
    }

    pub fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }

    fn target(&self) -> Option<Rc<MemBuffer>> {
        self.target.borrow().upgrade()
    }

    fn canvas(&self) -> Rect {
        self.target().map_or(Rect::new(0, 0, 0, 0), |t| t.get_buffer_area())
    }

    fn blend(dst: u32, src: u32, a: u32) -> u32 {
        let mix = |d: u32, s: u32| (s * a + d * (255 - a)) / 255;
        let r = mix((dst >> 16) & 0xFF, (src >> 16) & 0xFF);
        let g = mix((dst >> 8) & 0xFF, (src >> 8) & 0xFF);
        let b = mix(dst & 0xFF, src & 0xFF);
        0xFF00_0000 | r << 16 | g << 8 | b
    }

    /// Plots one logical pixel (its physical block) inside the clip.
    fn plot(&self, t: &MemBuffer, x: i32, y: i32, color: u32) {
        let c = self.clip.get();
        if !c.contains(x, y) || x < 0 || y < 0 || x >= t.w.get().cast_signed() || y >= t.h.get().cast_signed() {
            return;
        }
        let sc = t.scale.get().cast_signed();
        for yy in 0..sc {
            for xx in 0..sc {
                self.plot_physical(t, x * sc + xx, y * sc + yy, color);
            }
        }
    }

    fn plot_physical(&self, t: &MemBuffer, px: i32, py: i32, color: u32) {
        let a = color >> 24;
        if a == 0xFF || a == 0 && self.state.get().alpha == 0 {
            t.put(px, py, color | 0xFF00_0000);
        } else if let Some(d) = t.get_physical(px, py) {
            t.put(px, py, Self::blend(d, color, a));
        }
    }
}

impl DrawContextInterface for SoftDrawContext {
    fn push_transform(&self) {
        self.rec("PushTransform".into());
        self.transforms.borrow_mut().push((self.origin.get(), self.clip.get()));
    }
    fn clip_reset(&self) {
        self.rec("ClipReset".into());
        self.clip.set(self.canvas());
    }
    fn clip(&self, r: &Rect) {
        self.rec(format!("Clip({},{},{},{})", r.left, r.top, r.right, r.bottom));
        let o = self.origin.get();
        let r = Rect::new(r.left + o.x, r.top + o.y, r.right + o.x, r.bottom + o.y);
        let c = self.clip.get();
        self.clip.set(Rect::new(c.left.max(r.left), c.top.max(r.top), c.right.min(r.right), c.bottom.min(r.bottom)));
    }
    fn clip_absolute(&self, r: &Rect) {
        self.rec(format!("ClipAbsolute({},{},{},{})", r.left, r.top, r.right, r.bottom));
        let c = self.clip.get();
        self.clip.set(Rect::new(c.left.max(r.left), c.top.max(r.top), c.right.min(r.right), c.bottom.min(r.bottom)));
    }
    fn offset(&self, p: Point) {
        self.rec(format!("Offset({},{})", p.x, p.y));
        let o = self.origin.get();
        self.origin.set(Point::new(o.x + p.x, o.y + p.y));
    }
    fn offset_absolute(&self, p: Point) {
        self.rec(format!("OffsetAbsolute({},{})", p.x, p.y));
        self.origin.set(p);
    }
    fn pop_transform(&self) {
        self.rec("PopTransform".into());
        if let Some((o, c)) = self.transforms.borrow_mut().pop() {
            self.origin.set(o);
            self.clip.set(c);
        }
    }
    fn push_state(&self) {
        self.rec("PushState".into());
        self.states.borrow_mut().push(self.state.get());
    }
    fn pop_state(&self) {
        self.rec("PopState".into());
        if let Some(s) = self.states.borrow_mut().pop() {
            self.state.set(s);
        }
    }
    fn get_canvas_area(&self) -> Rect {
        self.canvas()
    }
    fn get_clip_rect(&self) -> Rect {
        self.clip.get()
    }
    fn get_origin(&self) -> Point {
        self.origin.get()
    }
    fn get_transform_stack_depth(&self) -> u32 {
        self.rec("GetTransformStackDepth".into());
        self.transforms.borrow().len().trunc::<u32>()
    }
    fn is_target_attached(&self) -> bool {
        self.target().is_some()
    }
    fn set_target(&self, target: Option<Rc<dyn BufferInterface>>) -> bool {
        let t = target.and_then(|t| {
            let any: Rc<dyn Any> = t.clone().into_rc_any_hack();
            any.downcast::<MemBuffer>().ok()
        });
        *self.target.borrow_mut() = t.as_ref().map(Rc::downgrade).unwrap_or_default();
        t.is_some()
    }
    fn reset_to_default_state(&self) {
        self.rec("ResetToDefaultState".into());
        self.state.set(DcState { color: u32::MAX, alpha: 0, modulate: false });
    }
    fn set_color(&self, color: u32) {
        self.rec(format!("SetColor({color:#x})"));
        let mut s = self.state.get();
        s.color = color;
        self.state.set(s);
    }
    fn set_color2(&self, index: u32, color: u32) {
        self.rec(format!("SetColor2({index},{color:#x})"));
        if index == 0 {
            let mut s = self.state.get();
            s.color = color;
            self.state.set(s);
        }
    }
    fn set_alpha_blend(&self, mode: i32) {
        self.rec(format!("SetAlphaBlend({mode})"));
        let mut s = self.state.get();
        s.alpha = mode;
        self.state.set(s);
    }
    fn set_blt_modulate(&self, on: bool) {
        self.rec(format!("SetBltModulate({on})"));
        let mut s = self.state.get();
        s.modulate = on;
        self.state.set(s);
    }
    fn set_antialiasing(&self, on: bool) {
        self.rec(format!("SetAntialiasing({on})"));
    }
    fn set_line_thickness(&self, t: f32) {
        self.rec(format!("SetLineThickness({t})"));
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
    fn set_blt(&self, _source: Option<Rc<dyn BufferInterface>>, ox: f32, oy: f32, sx: f32, sy: f32) {
        self.rec(format!("SetBlt({ox},{oy},{sx},{sy})"));
    }
    fn clear_blt_tiling(&self) {
        self.rec("ClearBltTiling".into());
    }
    fn set_blt_tiling(&self, r: &Rect) {
        self.rec(format!("SetBltTiling({},{},{},{})", r.left, r.top, r.right, r.bottom));
    }
    fn clear(&self) {
        self.rec("Clear".into());
    }
    fn point(&self, x: i32, y: i32) {
        self.rec(format!("Point({x},{y})"));
        if let Some(t) = self.target() {
            let o = self.origin.get();
            self.plot(&t, x + o.x, y + o.y, self.state.get().color);
        }
    }
    fn line(&self, x1: i32, y1: i32, x2: i32, y2: i32) {
        self.rec(format!("Line({x1},{y1},{x2},{y2})"));
        if let Some(t) = self.target() {
            let o = self.origin.get();
            let c = self.state.get().color;
            raster_line(x1 + o.x, y1 + o.y, x2 + o.x, y2 + o.y, |x, y| self.plot(&t, x, y, c));
        }
    }
    fn fill(&self, r: &Rect) {
        self.rec(format!("Fill({},{},{},{})", r.left, r.top, r.right, r.bottom));
        if let Some(t) = self.target() {
            let o = self.origin.get();
            let c = self.state.get().color;
            for y in r.top + o.y..r.bottom + o.y {
                for x in r.left + o.x..r.right + o.x {
                    self.plot(&t, x, y, c);
                }
            }
        }
    }
    fn ellipse(&self, l: i32, t: i32, r: i32, b: i32) {
        self.rec(format!("Ellipse({l},{t},{r},{b})"));
    }
    fn fill_ellipse(&self, l: i32, t: i32, r: i32, b: i32) {
        self.rec(format!("FillEllipse({l},{t},{r},{b})"));
    }
    fn blt(&self, src: &Rc<dyn BufferInterface>, s: &Rect, d: &Rect) {
        self.rec(format!(
            "Blt({},{},{},{} -> {},{},{},{})",
            s.left, s.top, s.right, s.bottom, d.left, d.top, d.right, d.bottom
        ));
        let Some(t) = self.target() else { return };
        let Some(sb) = (&**src as &dyn std::any::Any).downcast_ref::<MemBuffer>() else { return };
        let o = self.origin.get();
        let st = self.state.get();
        let key = sb.transparent.get();
        let (sw, sh) = (s.right - s.left, s.bottom - s.top);
        let (dw, dh) = (d.right - d.left, d.bottom - d.top);
        if sw <= 0 || sh <= 0 || dw <= 0 || dh <= 0 {
            return;
        }
        let (mr, mg, mb, ma) = if st.color == u32::MAX {
            (255, 255, 255, 255)
        } else {
            (
                (st.color >> 16) & 0xFF,
                (st.color >> 8) & 0xFF,
                st.color & 0xFF,
                if st.color >> 24 == 0 { 255 } else { st.color >> 24 },
            )
        };
        // Physical rasterisation: destination pixels at the target's scale,
        // source sampled at the source's own scale.
        let ts = t.scale.get().cast_signed();
        let ss = sb.scale.get().cast_signed();
        let cl = self.clip.get();
        let (cx0, cy0, cx1, cy1) = (cl.left * ts, cl.top * ts, cl.right * ts, cl.bottom * ts);
        let (dx0, dy0) = ((d.left + o.x) * ts, (d.top + o.y) * ts);
        let (pdw, pdh) = (dw * ts, dh * ts);
        let (psw, psh) = (sw * ss, sh * ss);
        let (spw, sph) = sb.physical_size();
        for y in 0..pdh {
            let py = dy0 + y;
            if py < cy0 || py >= cy1 {
                continue;
            }
            for x in 0..pdw {
                let px = dx0 + x;
                if px < cx0 || px >= cx1 {
                    continue;
                }
                let sx = s.left * ss + x * psw / pdw;
                let sy = s.top * ss + y * psh / pdh;
                if sx < 0 || sy < 0 || sx >= spw.cast_signed() || sy >= sph.cast_signed() {
                    continue;
                }
                let p = sb.get(sx, sy);
                if key.is_some_and(|k| p & 0x00FF_FFFF == k) {
                    continue;
                }
                let mut a = if st.alpha != 0 { p >> 24 } else { 255 };
                let mut c = p;
                if st.modulate || st.color != u32::MAX {
                    let r = ((p >> 16) & 0xFF) * mr / 255;
                    let g = ((p >> 8) & 0xFF) * mg / 255;
                    let b = (p & 0xFF) * mb / 255;
                    c = r << 16 | g << 8 | b;
                    a = a * ma / 255;
                }
                if a == 0 {
                    continue;
                }
                if a >= 255 {
                    t.put(px, py, c | 0xFF00_0000);
                } else if let Some(dpx) = t.get_physical(px, py) {
                    t.put(px, py, Self::blend(dpx, c, a));
                }
            }
        }
    }
    fn blt_tiled(&self, src: &Rc<dyn BufferInterface>, s: &Rect, d: &Rect, _ox: i32, _oy: i32) {
        self.rec(format!(
            "BltTiled({},{},{},{} -> {},{},{},{})",
            s.left, s.top, s.right, s.bottom, d.left, d.top, d.right, d.bottom
        ));
        let (sw, sh) = (s.right - s.left, s.bottom - s.top);
        if sw <= 0 || sh <= 0 {
            return;
        }
        let mut y = d.top;
        while y < d.bottom {
            let mut x = d.left;
            let h = sh.min(d.bottom - y);
            while x < d.right {
                let w = sw.min(d.right - x);
                let sr = Rect::new(s.left, s.top, s.left + w, s.top + h);
                let dr = Rect::new(x, y, x + w, y + h);
                let saved = self.log.borrow().len();
                self.blt(src, &sr, &dr);
                self.log.borrow_mut().truncate(saved);
                x += w;
            }
            y += h;
        }
    }
    fn flush(&self) {
        self.rec("Flush".into());
    }
    fn is_suspended(&self) -> bool {
        self.suspended.get()
    }
    fn suspend(&self) {
        self.rec("Suspend".into());
        self.suspended.set(true);
    }
    fn resume(&self) {
        self.rec("Resume".into());
        self.suspended.set(false);
    }
    fn draw(&self, op: u32, coords: &[f32]) {
        self.rec(format!("Draw({op},{coords:?})"));
    }
    fn draw_no_transform(&self, op: u32, coords: &[f32]) {
        self.rec(format!("DrawNoTransform({op},{coords:?})"));
    }
}

/// Helper so `set_target` can recover a `MemBuffer` from `Rc<dyn BufferInterface>`.
trait AsRcAny {
    fn into_rc_any_hack(self) -> Rc<dyn Any>;
}

impl AsRcAny for Rc<dyn BufferInterface> {
    fn into_rc_any_hack(self) -> Rc<dyn Any> {
        // BufferInterface: Any, so the vtable upcast is available.
        self
    }
}

/// A fixed-metric font: every byte is `char_w` wide, lines are `line_h`
/// high; glyphs are drawn as filled boxes (enough to see layout).
pub struct MonoFont {
    pub char_w: i32,
    pub line_h: i32,
    pub name: String,
    color: Cell<(u32, u32)>,
    style: Cell<u32>,
    size: Cell<u32>,
    /// `(x, y, text)` of every DrawTextLine/DrawTextParagraph.
    pub drawn: RefCell<Vec<(i32, i32, String)>>,
}

impl MonoFont {
    pub fn new(char_w: i32, line_h: i32) -> Rc<MonoFont> {
        Rc::new(MonoFont {
            char_w,
            line_h,
            name: "Mono".into(),
            color: Cell::new((0xFFFF_FFFF, 0)),
            style: Cell::new(0),
            size: Cell::new(line_h.cast_unsigned()),
            drawn: RefCell::new(Vec::new()),
        })
    }

    fn draw_glyphs(&self, target: &dyn BufferInterface, x: i32, y: i32, text: &[u8], color: u32, clip: Option<&Rect>) {
        for (i, &ch) in text.iter().enumerate() {
            if ch == b' ' {
                continue;
            }
            let gx = x + i.trunc::<i32>() * self.char_w;
            for yy in y + 2..y + self.line_h - 2 {
                for xx in gx + 1..gx + self.char_w - 1 {
                    if clip.is_none_or(|c| c.contains(xx, yy)) {
                        target.set_pixel(xx.cast_unsigned(), yy.cast_unsigned(), color);
                    }
                }
            }
        }
    }
}

impl FontInterface for MonoFont {
    fn get_name(&self) -> String {
        self.name.clone()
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
        self.size.set(size);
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
        0
    }
    fn set_antialiasing(&self, _mode: i32) {}
    fn get_code_page(&self) -> i32 {
        1252
    }
    fn get_line_height(&self) -> i32 {
        self.line_h
    }
    fn char_width(&self, _text: &[u8]) -> i32 {
        self.char_w
    }
    fn char_height(&self, _text: &[u8]) -> i32 {
        self.line_h
    }
    fn get_size_above_baseline(&self) -> i32 {
        self.line_h * 3 / 4
    }
    fn get_size_below_baseline(&self) -> i32 {
        self.line_h - self.line_h * 3 / 4
    }
    fn get_advance_width(&self, _text: &[u8]) -> i32 {
        self.char_w
    }
    fn calculate_words_to_fit_in_width(&self, text: &[u8], width: u32, out_width: &mut u32, _mode: u32) -> u32 {
        let n = (width.cast_signed() / self.char_w.max(1)).min(text.len().trunc::<i32>()).max(0).cast_unsigned();
        *out_width = n * self.char_w.cast_unsigned();
        n
    }
    fn calculate_chars_to_fit_in_width(&self, text: &[u8], width: u32, out_width: &mut u32) -> u32 {
        self.calculate_words_to_fit_in_width(text, width, out_width, 0)
    }
    fn calculate_number_of_lines(&self, text: &[u8], width: u32) -> u32 {
        let per = (width.cast_signed() / self.char_w.max(1)).max(1).wrap::<usize>();
        text.len().div_ceil(per).max(1).trunc::<u32>()
    }
    fn calculate_width_of_lines(&self, text: &[u8], width: u32) -> u32 {
        (text.len().trunc::<u32>() * self.char_w.cast_unsigned()).min(width)
    }
    fn calculate_text_area(&self, text: &[u8], rect: &mut Rect, _a: bool, _b: bool) -> bool {
        rect.right = rect.left + text.len().trunc::<i32>() * self.char_w;
        rect.bottom = rect.top + self.line_h;
        true
    }
    fn calculate_text_area_ex(&self, text: &[u8], rect: &mut Rect, _a: i32, _b: i32, _c: i32) -> bool {
        self.calculate_text_area(text, rect, false, false)
    }
    fn text_area(&self, text: &[u8], rect: &mut Rect) -> bool {
        self.calculate_text_area(text, rect, false, false)
    }
    fn get_string_width(&self, text: &[u8]) -> i32 {
        text.len().trunc::<i32>() * self.char_w
    }
    fn get_string_visible_width(&self, text: &[u8], out: &mut u32) -> i32 {
        let w = self.get_string_width(text);
        *out = w.cast_unsigned();
        w
    }
    fn format_for_ellipsis(&self, out: &mut Vec<u8>, input: &[u8], rect: &Rect, _flag: bool) -> bool {
        let max = ((rect.right - rect.left) / self.char_w.max(1)).max(0).wrap::<usize>();
        out.clear();
        if input.len() <= max {
            out.extend_from_slice(input);
            false
        } else {
            out.extend_from_slice(&input[..max.saturating_sub(3)]);
            out.extend_from_slice(b"...");
            true
        }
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
        self.drawn.borrow_mut().push((x, y, String::from_utf8_lossy(text).into_owned()));
        self.draw_glyphs(&**target, x, y, text, color, clip);
        if let Some(e) = out_end {
            *e = Point::new(x + text.len().trunc::<i32>() * self.char_w, y);
        }
        true
    }
    fn draw_text_paragraph(
        &self,
        target: &Rc<dyn BufferInterface>,
        rect: &Rect,
        text: &[u8],
        _align: i32,
        color: u32,
        _flags: u32,
        clip: Option<&Rect>,
        out_end: Option<&mut Point>,
    ) -> bool {
        self.drawn.borrow_mut().push((rect.left, rect.top, String::from_utf8_lossy(text).into_owned()));
        self.draw_glyphs(&**target, rect.left, rect.top, text, color, clip);
        if let Some(e) = out_end {
            *e = Point::new(rect.left + text.len().trunc::<i32>() * self.char_w, rect.top);
        }
        true
    }
}

/// `GS()` for tests: native colour = packed RGB; the active draw buffer
/// is a `MemBuffer` of the given size.
pub struct TestGraphicSystem {
    pub screen: Rc<MemBuffer>,
    pub cursor_shown: Cell<bool>,
}

impl TestGraphicSystem {
    pub fn new(w: u32, h: u32) -> Rc<TestGraphicSystem> {
        TestGraphicSystem::new_scaled(w, h, 1)
    }

    /// A screen of `w × h` UI pixels rendered at `scale` (HD UI).
    pub fn new_scaled(w: u32, h: u32, scale: u32) -> Rc<TestGraphicSystem> {
        Rc::new(TestGraphicSystem { screen: MemBuffer::new_scaled(w, h, scale), cursor_shown: Cell::new(true) })
    }
}

impl GraphicSystemInterface for TestGraphicSystem {
    fn create_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        Some(MemBuffer::new_scaled(0, 0, self.screen.scale()))
    }
    fn active_draw_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        Some(self.screen.clone())
    }
    fn show_cursor(&self, show: bool) -> bool {
        self.cursor_shown.set(show);
        true
    }
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32 {
        crate::types::pack_rgb(r, g, b)
    }
    fn convert_native_value_to_rgb(&self, value: u32) -> (u8, u8, u8) {
        crate::types::unpack_rgb(value)
    }
}

/// The draw system for tests: private buffers are `MemBuffers` (at the
/// screen's scale).
pub struct TestDrawSystem {
    pub scale: u32,
}

impl DrawSystemInterface for TestDrawSystem {
    fn create_private_buffer(&self, width: i32, height: i32, _color_type: u32) -> Option<Rc<dyn BufferInterface>> {
        Some(MemBuffer::new_scaled(width.max(0).cast_unsigned(), height.max(0).cast_unsigned(), self.scale))
    }
}

/// Installs a fresh window manager, control manager, message server and the
/// test graphic services on this thread; returns the manager and the screen.
pub fn setup(w: u32, h: u32) -> (Rc<crate::mgr::WindowManager>, Rc<TestGraphicSystem>) {
    setup_scaled(w, h, 1)
}

/// [`setup`] with an HD screen: `w × h` UI pixels drawn at `scale`.
pub fn setup_scaled(w: u32, h: u32, scale: u32) -> (Rc<crate::mgr::WindowManager>, Rc<TestGraphicSystem>) {
    crate::services::clear_all();
    crate::win::base::reset_draw_active_cache();
    let gs = TestGraphicSystem::new_scaled(w, h, scale);
    crate::services::set_gs(Some(gs.clone()));
    crate::services::set_draw_system(Some(Rc::new(TestDrawSystem { scale })));
    crate::services::set_ms(Some(crate::rz::MessageServer::new()));
    crate::com::register_director();
    let (wm, _cm) = crate::com::on_start();
    if let Some(main) = wm.get_main_window() {
        main.set_area(0, 0, w.cast_signed(), h.cast_signed());
    }
    (wm, gs)
}

thread_local! {
    /// The framework of [`framework_with_idle`], kept alive for the thread
    /// (the window manager only holds it weakly, like the original's fb0
    /// pointer into the framework that owns it).
    static TEST_FRAMEWORK: std::cell::RefCell<Option<Rc<av_base::Framework>>> = const { std::cell::RefCell::new(None) };
}

/// A Framework for window tests: `canvas` is its event pump
/// ([`crate::platform::install_event_pump`]), `wm` is registered as a system
/// service and ticks in it ([`crate::mgr::WindowManager::attach_framework`]), and
/// `idle` runs as a second ticking service, after the manager, on every
/// `OnIdle` (the modal loop calls it after every pump). While `idle` runs it
/// is out of its slot: an `OnIdle` nested in it (a modal loop opened from
/// it) ticks the manager only. Replaces the previous one on this thread.
pub fn framework_with_idle(
    wm: &Rc<crate::mgr::WindowManager>,
    canvas: &Rc<crate::platform::WinEventQueue>,
    idle: impl FnMut() + 'static,
) -> Rc<av_base::Framework> {
    let fw = av_base::Framework::new();
    fw.add_system_service(wm.clone());
    wm.attach_framework(&fw);
    crate::platform::install_event_pump(&fw, canvas);
    let hook: av_base::ServiceRef = Rc::new(IdleHook(std::cell::RefCell::new(Some(Box::new(idle)))));
    fw.add_to_tick(hook);
    TEST_FRAMEWORK.with(|t| *t.borrow_mut() = Some(fw.clone()));
    fw
}

/// The `idle` of [`framework_with_idle`] as a tick service.
struct IdleHook(std::cell::RefCell<Option<Box<dyn FnMut()>>>);

impl av_base::Service for IdleHook {
    fn service_id(&self) -> u32 {
        0x1D1E_0000
    }
    fn set_service_id(&self, _id: u32) {}
    fn service_priority(&self) -> i32 {
        0
    }
    fn service_tick_priority(&self) -> i32 {
        0
    }
    fn is_service_running(&self) -> bool {
        true
    }
    fn set_service_running(&self, _running: bool) {}
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn on_tick(&self, _n: u32) -> bool {
        let f = self.0.borrow_mut().take();
        if let Some(mut f) = f {
            f();
            let mut slot = self.0.borrow_mut();
            if slot.is_none() {
                *slot = Some(f);
            }
        }
        true
    }
    fn on_idle(&self, _n: u32) -> bool {
        true
    }
}
