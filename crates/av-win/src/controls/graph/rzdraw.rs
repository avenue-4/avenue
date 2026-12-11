//! Buffer drawing helpers the graphs call.
//! - [`lock`]: the buffer lock flags passed around for each kind of drawing.
//! - [`draw_rectangle_outline`] and [`generic_buffer_clip`]: small helpers, a few lines each.
//! - [`saturation_mask_blt`] / [`saturation_mask_blt_no_clip`]: used by the pie graph's 3D view; they live in this file.
//! - [`DrawSupport`]: routines the graphs call that are not part of `Window` (`FillEllipse`, `DrawFloodFill`, `DrawDrawCircle`, `DrawBltTiled`). The graph code calls them through [`fill_ellipse`], [`draw_flood_fill`], [`draw_draw_circle`] and [`draw_blt_tiled`]; the graphics crate installs its implementations with [`set_rz_draw_support`]. Until then [`FallbackDrawSupport`] is a stand-in that implements them on the buffer primitives (Fill, `GetPixel`, `SetPixel`, Blt), not a full implementation.

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;

use crate::draw::BufferInterface;
use crate::types::Point;

/// Lock flag values used when drawing graphs; each is the flag passed to the buffer's lock and unlock calls for the drawing operation it names.
pub mod lock {
    /// Fill operations: backgrounds, graph area, misc graph rectangles and text info, bars, and ellipses.
    pub const FILL: u32 = 0x8001;
    /// Line drawing: axes, ticks, graph lines, and graph data.
    pub const LINE: u32 = 0x8004;
    /// Rectangle outlines.
    pub const OUTLINE: u32 = 0x8008;
    /// Blits: patterns, graph blits, misc graph pictures, and pie 3D sides.
    pub const BLT: u32 = 0x8010;
    /// `DrawTitles`: destination of the rotated axis label copy.
    pub const RAW_DST: u32 = 0x8020;
    /// `DrawTitles` rotated label source; both `SaturationMaskBltNoClip` buffers.
    pub const RAW_SRC: u32 = 0x8040;
    /// `Set3DViewMaskBuffers`: scan of the second mask.
    pub const MASK_SCAN: u32 = 0x8080;
    /// Pie graph data drawing around the ellipse fill.
    pub const ELLIPSE: u32 = 0x8100;
    /// Pie graph data drawing around the circle draw.
    pub const CIRCLE: u32 = 0x8200;
    /// Pie graph data drawing around the flood fill.
    pub const FLOOD: u32 = 0x8400;
}

/// DrawRectangleOutline(BufferInterface*, …) (framework BufferExtra): the shared
/// port in `draw_support`.
pub use crate::draw_support::draw_rectangle_outline_buffer as draw_rectangle_outline;
use framework::cast::*;

/// Clips `dst` to the buffer area (`GetBufferArea` is read twice) and then to `clip`, moving the edges of `src` by the same amounts. Returns true when `dst` is not empty afterwards.
pub fn generic_buffer_clip(buf: &dyn BufferInterface, src: &mut Rect, dst: &mut Rect, clip: Option<&Rect>) -> bool {
    let right = dst.right;
    let area = buf.get_buffer_area();
    if right > area.right {
        let d = right.wrapping_sub(area.right);
        dst.right = dst.right.wrapping_sub(d);
        src.right = src.right.wrapping_sub(d);
        if dst.right <= dst.left {
            return false;
        }
    }
    let left = dst.left;
    if left < 0 {
        dst.left = 0;
        src.left = src.left.wrapping_sub(left);
        if dst.left >= dst.right {
            return false;
        }
    }
    let bottom = dst.bottom;
    let area = buf.get_buffer_area();
    if bottom > area.bottom {
        let d = bottom.wrapping_sub(area.bottom);
        dst.bottom = dst.bottom.wrapping_sub(d);
        src.bottom = src.bottom.wrapping_sub(d);
        if dst.bottom <= dst.top {
            return false;
        }
    }
    let top = dst.top;
    if top < 0 {
        dst.top = 0;
        src.top = src.top.wrapping_sub(top);
        if dst.top >= dst.bottom {
            return false;
        }
    }
    if let Some(c) = clip {
        if dst.right > c.right {
            let d = dst.right.wrapping_sub(c.right);
            dst.right = c.right;
            src.right = src.right.wrapping_sub(d);
        }
        if c.left > dst.left {
            let d = c.left.wrapping_sub(dst.left);
            dst.left = c.left;
            src.left = src.left.wrapping_add(d);
        }
        if dst.bottom > c.bottom {
            let d = dst.bottom.wrapping_sub(c.bottom);
            dst.bottom = c.bottom;
            src.bottom = src.bottom.wrapping_sub(d);
        }
        if c.top > dst.top {
            let d = c.top.wrapping_sub(dst.top);
            dst.top = c.top;
            src.top = src.top.wrapping_add(d);
        }
    }
    if dst.left >= dst.right {
        return false;
    }
    dst.top < dst.bottom
}

/// The destination rect is `src` moved to `at`, clipped by [`generic_buffer_clip`] on `dst`.
pub fn saturation_mask_blt(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    src: &Rect,
    at: Point,
    clip: Option<&Rect>,
) -> bool {
    let mut s = *src;
    let mut d = Rect::new(
        at.x,
        at.y,
        s.right.wrapping_add(at.x).wrapping_sub(s.left),
        s.bottom.wrapping_add(at.y).wrapping_sub(s.top),
    );
    if !generic_buffer_clip(dst, &mut s, &mut d, clip) {
        return false;
    }
    saturation_mask_blt_no_clip(dst, mask, &s, Point::new(d.left, d.top))
}

/// Both buffers are locked with `0x8040`; only a destination whose colour type says 16 bits per pixel (`GetColorType() >> 32 == 16`, i.e. `GetBitsPerPixel`) is touched: every pixel of `src` in the 8-bit mask brightens (mask >= 132) or darkens (mask < 125) the destination pixel at `at` + offset.
/// Pixels are read and written with `GetPixel`/`SetPixel` (raw 8-bit mask values, raw 16-bit destination values) in the same order as a direct walk of the colour surfaces, which the buffer trait does not expose. The row count check uses the mask stride (width times bytes per pixel).
/// Reads the byte at `top * stride + left` of a buffer's colour surface (stride = width × bytes per pixel), read through `GetPixel` (little-endian pixels).
fn mask_byte(mask: &dyn BufferInterface, x: i32, y: i32) -> u8 {
    let bpp = mask.get_bytes_per_pixel().max(1);
    let mw = mask.width().max(1);
    let k = (y.cast_unsigned()).wrapping_mul(mw.wrapping_mul(bpp)).wrapping_add(x.cast_unsigned());
    let p = k / bpp;
    ((mask.get_pixel(p % mw, p / mw) >> (8 * (k % bpp))) & 0xFF) as u8
}

pub fn saturation_mask_blt_no_clip(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    src: &Rect,
    at: Point,
) -> bool {
    if !dst.lock(lock::RAW_SRC) {
        return false;
    }
    if !mask.lock(lock::RAW_SRC) {
        dst.unlock(lock::RAW_SRC);
        return false;
    }
    let mut result = false;
    if dst.get_bits_per_pixel() == 16 {
        let w = src.right.wrapping_sub(src.left);
        let mask_stride = (mask.width() * mask.get_bytes_per_pixel()).cast_signed();
        let rows = src.bottom.wrapping_sub(src.top);
        let total = rows.wrapping_mul(mask_stride);
        if total != 0 {
            for row in 0..rows.max(0) {
                for col in 0..w.max(0) {
                    let (sx, sy) = (src.left.wrapping_add(col), src.top.wrapping_add(row));
                    let (dx, dy) = (at.x.wrapping_add(col), at.y.wrapping_add(row));
                    let native = dst.get_pixel(dx.cast_unsigned(), dy.cast_unsigned()) & 0xFFFF;
                    let (mut r, mut g, mut b) = dst.convert_native_value_to_rgb(native);
                    // The mask is read byte by byte from its colour surface (from the surface base plus `top * stride + left`, advancing one byte per pixel) whatever its depth.
                    let m = i32::from(mask_byte(mask, sx, sy));
                    if m >= 132 {
                        let up =
                            |c: u8| -> u8 { (i32::from(c) + ((i32::from(c ^ 0xFF) * (m - 128)) >> 7)).trunc::<u8>() };
                        r = up(r);
                        g = up(g);
                        b = up(b);
                    } else if m < 125 {
                        let down = |c: u8| -> u8 { ((u32::from(c) * m.cast_unsigned()) >> 7).trunc::<u8>() };
                        r = down(r);
                        g = down(g);
                        b = down(b);
                    }
                    let v = dst.convert_rgb_value_to_native(r, g, b) & 0xFFFF;
                    dst.set_pixel(dx.cast_unsigned(), dy.cast_unsigned(), v);
                }
            }
        }
        result = true;
    }
    mask.unlock(lock::RAW_SRC);
    dst.unlock(lock::RAW_SRC);
    result
}

/// The Graphic-module drawing routines the graphs call (not part of `Window`).
pub trait DrawSupport {
    /// FillEllipse(BufferInterface*, int l, int t, int r, int b, unsigned color)
    /// (framework BufferExtra): Lock(0x8001), a SpanList ellipse
    /// (l, t, r + 1, b + 1) drawn in `color`, Unlock(0x8001).
    fn fill_ellipse(&self, buf: &Rc<dyn BufferInterface>, l: i32, t: i32, r: i32, b: i32, color: u32) -> bool;
    /// DrawFloodFill(BufferInterface*, int x, int y, unsigned color).
    fn flood_fill(&self, buf: &Rc<dyn BufferInterface>, x: i32, y: i32, color: u32) -> bool;
    /// DrawDrawCircle(BufferInterface*, int l, int t, int r, int b, unsigned color, unsigned thickness).
    #[allow(clippy::too_many_arguments)]
    fn draw_circle(
        &self,
        buf: &Rc<dyn BufferInterface>,
        l: i32,
        t: i32,
        r: i32,
        b: i32,
        color: u32,
        thickness: u32,
    ) -> bool;
    /// DrawBltTiled(BufferInterface* dst, BufferInterface* src, const IntRect& srcRect,
    /// const IntRect& dstRect, int offsetX, int offsetY, IntRect* clip).
    #[allow(clippy::too_many_arguments)]
    fn blt_tiled(
        &self,
        dst: &Rc<dyn BufferInterface>,
        src: &Rc<dyn BufferInterface>,
        src_rect: &Rect,
        dst_rect: &Rect,
        ox: i32,
        oy: i32,
        clip: Option<&Rect>,
    ) -> bool;
}

thread_local! {
    static SUPPORT: RefCell<Option<Rc<dyn DrawSupport>>> = const { RefCell::new(None) };
}

/// Installs the implementation of the Graphic drawing routines (the Graphic
/// crate's ports, or a test recorder); `None` restores [`FallbackDrawSupport`].
pub fn set_rz_draw_support(s: Option<Rc<dyn DrawSupport>>) {
    SUPPORT.with(|c| *c.borrow_mut() = s);
}

fn support() -> Rc<dyn DrawSupport> {
    SUPPORT.with(|c| c.borrow().clone()).unwrap_or_else(|| Rc::new(FallbackDrawSupport))
}

/// `FillEllipse(buf, l, t, r, b, color)`.
pub fn fill_ellipse(buf: &Rc<dyn BufferInterface>, l: i32, t: i32, r: i32, b: i32, color: u32) -> bool {
    support().fill_ellipse(buf, l, t, r, b, color)
}

/// `DrawFloodFill(buf, x, y, color)`.
pub fn draw_flood_fill(buf: &Rc<dyn BufferInterface>, x: i32, y: i32, color: u32) -> bool {
    support().flood_fill(buf, x, y, color)
}

/// `DrawDrawCircle(buf, l, t, r, b, color, thickness)`.
#[allow(clippy::too_many_arguments)]
pub fn draw_draw_circle(
    buf: &Rc<dyn BufferInterface>,
    l: i32,
    t: i32,
    r: i32,
    b: i32,
    color: u32,
    thickness: u32,
) -> bool {
    support().draw_circle(buf, l, t, r, b, color, thickness)
}

/// `DrawBltTiled(dst, src, srcRect, dstRect, ox, oy, clip)`.
#[allow(clippy::too_many_arguments)]
pub fn draw_blt_tiled(
    dst: &Rc<dyn BufferInterface>,
    src: &Rc<dyn BufferInterface>,
    src_rect: &Rect,
    dst_rect: &Rect,
    ox: i32,
    oy: i32,
    clip: Option<&Rect>,
) -> bool {
    support().blt_tiled(dst, src, src_rect, dst_rect, ox, oy, clip)
}

/// Implementation of [`DrawSupport`] on the BufferInterface primitives, used
/// while no Graphic implementation is installed. Not a port: it produces the
/// shapes the original routines draw (filled ellipse, 4-connected flood fill,
/// ellipse outline, tiling), without their exact rasterisation.
pub struct FallbackDrawSupport;

impl FallbackDrawSupport {
    fn ellipse_spans(l: i32, t: i32, r: i32, b: i32) -> Vec<(i32, i32, i32)> {
        // Ellipse inscribed in (l, t, r + 1, b + 1), as the span list is set up.
        let (x0, y0, x1, y1) = (l.to_f32_lossy(), t.to_f32_lossy(), (r.to_f32_lossy()) + 1.0, (b.to_f32_lossy()) + 1.0);
        let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let (rx, ry) = ((x1 - x0) * 0.5, (y1 - y0) * 0.5);
        let mut spans = Vec::new();
        if rx <= 0.0 || ry <= 0.0 {
            return spans;
        }
        for y in t..=b {
            let dy = (y.to_f32_lossy() + 0.5 - cy) / ry;
            if dy.abs() > 1.0 {
                continue;
            }
            let half = rx * (1.0 - dy * dy).sqrt();
            let xs = (cx - half).round().trunc_sat::<i32>();
            let xe = (cx + half).round().trunc_sat::<i32>();
            if xe > xs {
                spans.push((y, xs, xe));
            }
        }
        spans
    }
}

impl DrawSupport for FallbackDrawSupport {
    fn fill_ellipse(&self, buf: &Rc<dyn BufferInterface>, l: i32, t: i32, r: i32, b: i32, color: u32) -> bool {
        if !buf.lock(lock::FILL) {
            return false;
        }
        for (y, xs, xe) in Self::ellipse_spans(l, t, r, b) {
            buf.fill(color, &Rect::new(xs, y, xe, y + 1), None);
        }
        buf.unlock(lock::FILL);
        true
    }

    fn flood_fill(&self, buf: &Rc<dyn BufferInterface>, x: i32, y: i32, color: u32) -> bool {
        let (w, h) = (buf.width().cast_signed(), buf.height().cast_signed());
        if x < 0 || y < 0 || x >= w || y >= h {
            return false;
        }
        let seed = buf.get_pixel(x.cast_unsigned(), y.cast_unsigned());
        if seed == color {
            return true;
        }
        let mut stack = vec![(x, y)];
        while let Some((px, py)) = stack.pop() {
            if px < 0 || py < 0 || px >= w || py >= h {
                continue;
            }
            if buf.get_pixel(px.cast_unsigned(), py.cast_unsigned()) != seed {
                continue;
            }
            buf.set_pixel(px.cast_unsigned(), py.cast_unsigned(), color);
            stack.push((px + 1, py));
            stack.push((px - 1, py));
            stack.push((px, py + 1));
            stack.push((px, py - 1));
        }
        true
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
        let (cx, cy) = ((l.to_f32_lossy() + r.to_f32_lossy()) * 0.5, (t.to_f32_lossy() + b.to_f32_lossy()) * 0.5);
        let (rx, ry) = ((r - l).to_f32_lossy() * 0.5, (b - t).to_f32_lossy() * 0.5);
        if rx < 0.0 || ry < 0.0 {
            return false;
        }
        let steps = (((rx + ry) * 4.0).trunc_sat::<i32>()).max(8);
        let mut prev: Option<(i32, i32)> = None;
        for i in 0..=steps {
            let a = i.to_f32_lossy() / steps.to_f32_lossy() * std::f32::consts::TAU;
            let p = ((cx + rx * a.cos()).round().trunc_sat::<i32>(), (cy + ry * a.sin()).round().trunc_sat::<i32>());
            if let Some(q) = prev {
                buf.draw_line(q.0, q.1, p.0, p.1, color, thickness);
            }
            prev = Some(p);
        }
        true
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
        let (tw, th) = (src_rect.right - src_rect.left, src_rect.bottom - src_rect.top);
        if tw <= 0 || th <= 0 {
            return false;
        }
        let start_x = dst_rect.left - ox.rem_euclid(tw);
        let start_y = dst_rect.top - oy.rem_euclid(th);
        let mut y = start_y;
        while y < dst_rect.bottom {
            let mut x = start_x;
            while x < dst_rect.right {
                let mut d = Rect::new(
                    x.max(dst_rect.left),
                    y.max(dst_rect.top),
                    (x + tw).min(dst_rect.right),
                    (y + th).min(dst_rect.bottom),
                );
                let mut s = Rect::new(
                    src_rect.left + (d.left - x),
                    src_rect.top + (d.top - y),
                    src_rect.left + (d.right - x),
                    src_rect.top + (d.bottom - y),
                );
                if let Some(c) = clip
                    && !generic_buffer_clip(dst.as_ref(), &mut s, &mut d, Some(c))
                {
                    x += tw;
                    continue;
                }
                dst.blt(src.as_ref(), &s, &d, None);
                x += tw;
            }
            y += th;
        }
        true
    }
}
