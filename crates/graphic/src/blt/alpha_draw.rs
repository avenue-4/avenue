//! `AlphaFill` and `DrawLineAntialiased` are free functions, not methods on the blitter type. The lot configuration editor fills with `AlphaFill`; the minimap and graphs draw their lines with `DrawLineAntialiased`.
//! Neither checks pointers: a `NoClip` rectangle or line reaching past the buffer, or a `DrawLineAntialiased` clip rectangle larger than it, would write around the surface. Those out-of-bounds writes are dropped here (reads outside give 0), and the rest is drawn normally.

use framework::math::Rect;

use crate::blt::alpha::{Layout, blend_pixel, pitch16, row_at, row_count, row_width};
use crate::blt::buffer_extra::clip_line_to_rect;
use crate::blt::clip::generic_buffer_clip;
use crate::blt::surf::{LOCK_BLIT, Surf, cvtt_i64, for_rows_in, offset16, progression_in};
use crate::blt::tables::{AlphaTables, BLEND_5BIT, with_tables};
use crate::buffer::BufferInterface;
use framework::cast::*;

/// The ARGB4444 blend of `AlphaFill` and `DrawLineAntialiased`: each nibble of
/// `src` mixed into `dst` through the 5-bit blendTable5Bit (nibbles used
/// as levels 0..=15), alpha forced to 0xF.
#[inline]
fn blend_4444(t: &AlphaTables, src: u32, dst: u16, alpha: u64) -> u16 {
    let (s, d) = (u64::from(src), u64::from(dst));
    let base = BLEND_5BIT as u64;
    let r = u32::from(t.byte(base + ((s >> 8) & 0xf) * 1024 + ((d >> 8) & 0xf) * 32 + alpha));
    let g = u32::from(t.byte(base + ((s >> 4) & 0xf) * 1024 + ((d >> 4) & 0xf) * 32 + alpha));
    let b = u32::from(t.byte(base + (s & 0xf) * 1024 + (d & 0xf) * 32 + alpha));
    (r << 8 | g << 4 | b | 0xf000).trunc::<u16>()
}

/// The ARGB8888 blend: `dst + (src - dst) * weight / 256` per channel, two
/// channels at a time in 32-bit wrapping arithmetic.
#[inline]
fn blend_8888(src: u32, dst: u32, weight: u32) -> u32 {
    let (srb, sga) = (src & 0xff_00ff, (src >> 8) & 0xff_00ff);
    let (drb, dga) = (dst & 0xff_00ff, dst & 0xff00_ff00);
    let rb = (srb.wrapping_sub(drb).wrapping_mul(weight).wrapping_add(0x80_0080) >> 8).wrapping_add(drb) & 0xff_00ff;
    let ga = sga.wrapping_sub(dga >> 8).wrapping_mul(weight).wrapping_add(dga).wrapping_add(0x80_0080) & 0xff00_ff00;
    ga | rb
}

/// One 16-bit pixel blended towards `color` by a 5-bit `level`, by color
/// type (4/6: 555, 5: 565, 7: 4444); other types are left alone.
#[inline]
fn blend16(t: &AlphaTables, color_type: u32, color: u32, dst: u16, level: u64) -> Option<u16> {
    match color_type {
        4 | 6 => Some(blend_pixel(t, Layout::Rgb555, color, dst, level)),
        5 => Some(blend_pixel(t, Layout::Rgb565, color, dst, level)),
        7 => Some(blend_4444(t, color, dst, level)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// AlphaFill
// ---------------------------------------------------------------------------

/// Clips `rect` to the buffer and `clip` with [`generic_buffer_clip`] (source rect {0, 0, w, h}), then calls [`alpha_fill_no_clip`].
pub fn alpha_fill(color: u32, alpha: f32, buffer: &dyn BufferInterface, rect: &Rect, clip: Option<&Rect>) -> bool {
    let mut src = Rect::new(0, 0, rect.right.wrapping_sub(rect.left), rect.bottom.wrapping_sub(rect.top));
    let mut dst = *rect;
    if !generic_buffer_clip(buffer, &mut src, &mut dst, clip) {
        return false;
    }
    alpha_fill_no_clip(color, alpha, buffer, &dst)
}

/// Blends the native `color` over `rect` with one alpha, level `alpha * 32` truncated. 16-bit buffers of types 4..=7 use the 5-bit blend table (32 levels). 32-bit buffers are only blended when ARGB8888 (type 9), where the same level is used as an 8-bit weight (`(src - dst) * level / 256`, so at most an eighth of the way). Other buffers are only locked.
pub fn alpha_fill_no_clip(color: u32, alpha: f32, buffer: &dyn BufferInterface, rect: &Rect) -> bool {
    if !buffer.lock(LOCK_BLIT) {
        return false;
    }
    let ct = buffer.get_color_type();
    let level = cvtt_i64(alpha * 32.0).trunc::<u32>();
    let surf = Surf::of(buffer);
    let w = row_width(rect);
    if ct.bits_per_pixel == 16 {
        if (4..=7).contains(&ct.color_type) {
            let pitch = pitch16(buffer);
            let row0 = offset16(rect.left, rect.top, pitch);
            let rows = row_count(rect.bottom.wrapping_sub(rect.top), pitch);
            with_tables(|t| {
                for_rows_in(&surf, row0, 2 * i64::from(pitch), rows, w, 2, |r, x0, x1| {
                    let row = row_at(row0, r, 2 * i64::from(pitch));
                    for x in x0..x1 {
                        let v = surf.get16(row + 2 * x);
                        if let Some(out) = blend16(t, ct.color_type, color, v, u64::from(level)) {
                            surf.put16(row + 2 * x, out);
                        }
                    }
                });
            });
        }
    } else if ct.bits_per_pixel == 32 && ct.color_type == 9 {
        // This exists only in Avenue, not in the original game. The UI layer's buffer reports
        // whether it is an alpha layer, and when it is, the colour is made fully opaque, so the
        // blend (alpha included) leaves its coverage in the alpha byte.
        let layer_color = if buffer.is_alpha_layer() { color | 0xff00_0000 } else { color };
        let pitch = buffer.get_color_surface_stride().cast_unsigned() >> 2;
        let row0 = 4 * i64::from(rect.left) + 4 * i64::from((rect.top.cast_unsigned()).wrapping_mul(pitch));
        let rows = row_count(rect.bottom.wrapping_sub(rect.top), pitch);
        for_rows_in(&surf, row0, 4 * i64::from(pitch), rows, w, 4, |r, x0, x1| {
            let row = row_at(row0, r, 4 * i64::from(pitch));
            for x in x0..x1 {
                let v = surf.get32(row + 4 * x);
                surf.put32(row + 4 * x, blend_8888(layer_color, v, level));
            }
        });
    }
    buffer.unlock(LOCK_BLIT);
    true
}

// ---------------------------------------------------------------------------
// DrawLineAntialiased
// ---------------------------------------------------------------------------

/// Thickness other than 1 is drawn by the buffer's `DrawLine`. Otherwise the segment is clipped with `ClipLineToRect` to a rectangle built from the buffer size and `clip`, and drawn by [`draw_line_antialiased_no_clip`].
/// That rectangle is built with the min/max comparisons inverted: left/top take the minimum of 0 and the clip's values, and right/bottom take the maximum of the buffer size and the clip's values, so `clip` can only widen it, never narrow it.
/// The empty-rectangle check runs after this widening, so it returns early (true, drawing nothing) only for a buffer with no width or height. A clip rectangle with no width or height behaves like no clip at all.
/// The line is then drawn whole within the widened rectangle: pixels outside the surface are dropped, while those inside are drawn (pixels past the right edge run on into the next row).
#[allow(clippy::too_many_arguments)]
pub fn draw_line_antialiased(
    buffer: &dyn BufferInterface,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    color: u32,
    thickness: i32,
    clip: Option<&Rect>,
) -> bool {
    if thickness != 1 {
        return buffer.draw_line(x1, y1, x2, y2, color, thickness.cast_unsigned());
    }
    let w = buffer.width().cast_signed();
    let h = buffer.height().cast_signed();
    let (mut left, mut top, mut right, mut bottom) = (0, 0, w, h);
    if let Some(c) = clip {
        left = if c.left > 0 { 0 } else { c.left };
        top = if c.top > 0 { 0 } else { c.top };
        right = if w > c.right { w } else { c.right };
        bottom = if h > c.bottom { h } else { c.bottom };
        if left == right || top == bottom {
            return true;
        }
    }
    let (mut ax, mut ay, mut bx, mut by) = (x1, y1, x2, y2);
    if !clip_line_to_rect(&mut ax, &mut ay, &mut bx, &mut by, left, top, right.wrapping_sub(1), bottom.wrapping_sub(1))
    {
        return true;
    }
    draw_line_antialiased_no_clip(buffer, ax, ay, bx, by, color, 1)
}

/// DrawLineAntialiasedNoClip(buffer, x1, y1, x2, y2, color, thickness):
/// Wu's antialiased line. Thickness other than 1 goes to the buffer's
/// `DrawLine`. Works on 16-, 24- and 32-bit buffers (locking the buffer
/// unless it is already locked):
///
/// * horizontal lines are a plain fill from the leftmost x up to, not
///   including, the rightmost one; vertical lines a plain fill including
///   both ends; 45° lines plain pixels;
/// * other lines draw both end points in plain `color` and, for every
///   step in between along the major axis, two pixels across the line
///   weighted by the 16-bit error term (5-bit weights through
///   blendTable5Bit for types 4..=7, 8-bit weights for types 8 and 9).
///
/// End points and plain fills are written as 16-bit pixels when the buffer
/// has 16 bits per pixel and as 32-bit ones otherwise, whatever the type.
#[allow(clippy::too_many_arguments)]
pub fn draw_line_antialiased_no_clip(
    buffer: &dyn BufferInterface,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    color: u32,
    thickness: i32,
) -> bool {
    if thickness != 1 {
        return buffer.draw_line(x1, y1, x2, y2, color, thickness.cast_unsigned());
    }
    let mut locked_here = false;
    if !buffer.is_locked() {
        if !buffer.lock(LOCK_BLIT) {
            return false;
        }
        locked_here = true;
    }
    let ct = buffer.get_color_type();
    let bpp = ct.bits_per_pixel;
    if bpp <= 32 && (0x1_0101_0000u64 >> bpp) & 1 != 0 {
        let stride = buffer.get_color_surface_stride().cast_unsigned();
        let line = AaLine {
            surf: Surf::of(buffer),
            pitch16: stride >> 1,
            pitch32: stride >> 2,
            wide: bpp != 16,
            color_type: ct.color_type,
            // This exists only in Avenue, not in the original game. When the UI layer's buffer is
            // an alpha layer at 32 bits per pixel, the line colour is made fully opaque, so the
            // 8888 blend (alpha included) leaves its coverage in the alpha byte.
            color: if buffer.is_alpha_layer() && bpp == 32 { color | 0xff00_0000 } else { color },
        };
        with_tables(|t| line.draw(t, x1, y1, x2, y2));
    }
    if locked_here {
        buffer.unlock(LOCK_BLIT);
    }
    true
}

/// The state of `DrawLineAntialiasedNoClip` once the buffer is known.
struct AaLine {
    surf: Surf,
    pitch16: u32,
    pitch32: u32,
    /// Plain pixels are u32 (bits per pixel other than 16).
    wide: bool,
    color_type: u32,
    color: u32,
}

/// Carries of the error term of the Y- and X-major walks: after step `k`
/// (0-based) the 16-bit error is `(k + 1) * adjust` wrapped, and the minor
/// coordinate has moved once for every wrap so far. An `adjust` of 0 (a
/// line more than 65536 times longer than wide) moves it on every step: the
/// original's test `old >= new` holds when the error does not change.
fn carries(k: u64, adjust: u16) -> u64 {
    if adjust == 0 { k + 1 } else { ((k + 1) * u64::from(adjust)) >> 16 }
}

/// Calls `step(k)` for the steps `k` of `lo..hi`, in order, leaving out
/// runs of steps that `bounds` shows store nothing inside the surface:
/// `bounds(a, b)` gives the lowest and highest byte offset steps `a..=b`
/// access (an access being `size` bytes), or `None` when it cannot tell.
fn visit_inside(
    lo: u64,
    hi: u64,
    len: i64,
    size: i64,
    bounds: &impl Fn(u64, u64) -> Option<(i64, i64)>,
    step: &mut impl FnMut(u64),
) {
    if hi - lo <= 16 {
        for k in lo..hi {
            step(k);
        }
        return;
    }
    if let Some((min, max)) = bounds(lo, hi - 1)
        && (max + size <= 0 || min >= len)
    {
        return;
    }
    let mid = lo + (hi - lo) / 2;
    visit_inside(lo, mid, len, size, bounds, step);
    visit_inside(mid, hi, len, size, bounds, step);
}

/// `x` as i32 when the i64 value fits, `None` when it would have wrapped.
fn fits(x: i64) -> Option<i64> {
    i32::try_from(x).is_ok().then_some(x)
}

impl AaLine {
    /// Byte offset of plain pixel (x, y): `pitch * y + x` in 32 bits,
    /// sign-extended.
    fn plain_offset(&self, x: i32, y: i32) -> i64 {
        if self.wide {
            4 * i64::from((self.pitch32.cast_signed()).wrapping_mul(y).wrapping_add(x))
        } else {
            2 * i64::from((self.pitch16.cast_signed()).wrapping_mul(y).wrapping_add(x))
        }
    }

    fn plain(&self, off: i64) {
        if self.wide { self.surf.put32(off, self.color) } else { self.surf.put16(off, self.color.trunc::<u16>()) }
    }

    /// Plain pixels at `start + k * step` for `k` in `0..n`, those inside
    /// the surface. They all store the same value, so a `step` of 0 stores
    /// once.
    fn plain_run(&self, start: i64, step: i64, n: u64) {
        let size = if self.wide { 4 } else { 2 };
        let n = if step == 0 { n.min(1) } else { n };
        let (lo, hi) = progression_in(start, step, n, size, self.surf.len());
        for k in lo..hi {
            self.plain(start + k.cast_signed() * step);
        }
    }

    /// Blends the pixel at byte offset `off` towards the color, weighted by
    /// the top bits of the 16-bit error term `err` (5 bits for 16-bit
    /// types, 8 for 32-bit ones); `invert` takes their complement (the
    /// pixel on the near side of the line).
    fn blend(&self, t: &AlphaTables, off: i64, err: u16, invert: bool) {
        match self.color_type {
            4..=7 => {
                let w = u64::from(err >> 11);
                let level = if invert { w ^ 0x1f } else { w };
                let v = self.surf.get16(off);
                if let Some(out) = blend16(t, self.color_type, self.color, v, level) {
                    self.surf.put16(off, out);
                }
            }
            8 | 9 => {
                let w = u32::from(err >> 8);
                let weight = if invert { w ^ 0xff } else { w };
                let v = self.surf.get32(off);
                self.surf.put32(off, blend_8888(self.color, v, weight));
            }
            _ => {}
        }
    }

    fn draw(&self, t: &AlphaTables, x1: i32, y1: i32, x2: i32, y2: i32) {
        let (pixel, pitch) = if self.wide { (4i64, self.pitch32) } else { (2i64, self.pitch16) };
        let len = self.surf.len();
        if y1 == y2 {
            // A do-while up to `start + pixel * (hi - lo)`, the count
            // sign-extended from 32 bits: one pixel when it overflows.
            let (lo, hi) = (x1.min(x2), x1.max(x2));
            if hi > lo {
                let n = i64::from(hi.wrapping_sub(lo)).max(1);
                self.plain_run(self.plain_offset(lo, y1), pixel, n.cast_unsigned());
            }
            return;
        }
        let max_y = y1.max(y2);
        if x1 == x2 {
            let min_y = y1.min(y2);
            let count = 1i32.wrapping_sub(min_y).wrapping_add(max_y).wrapping_mul(pitch.cast_signed());
            if count > 0 {
                // From the top pixel while below `start + pixel * count`,
                // one row at a time.
                let step = pixel * i64::from(pitch);
                let n = (pixel * i64::from(count) + step - 1) / step;
                self.plain_run(self.plain_offset(x1, min_y), step, n.cast_unsigned());
            }
            return;
        }
        let (x_top, y_top, x_bot) = if y1 > y2 { (x2, y2, x1) } else { (x1, y1, x2) };
        self.plain(self.plain_offset(x_top, y_top));
        let dx = x_bot.wrapping_sub(x_top);
        let adx = dx.wrapping_abs();
        let dy = max_y.wrapping_sub(y_top);
        let x_dir = (dx >> 31) | 1;
        let p16 = i64::from(self.pitch16);
        let p32 = i64::from(self.pitch32);
        if adx == dy {
            // 45°: plain pixels from the one after the top down to the end.
            let (off, step) = if self.wide {
                (4 * ((i64::from(y_top) + 1) * p32 + i64::from(x_top) + i64::from(x_dir)), 4 * (p32 + i64::from(x_dir)))
            } else {
                (2 * ((i64::from(y_top) + 1) * p16 + i64::from(x_top) + i64::from(x_dir)), 2 * (p16 + i64::from(x_dir)))
            };
            self.plain_run(off, step, u64::from(dy.cast_unsigned()));
            return;
        }
        // The blends of types 8 and 9 address the surface as 32-bit pixels,
        // those of types 4..=7 as 16-bit ones; other types blend nothing.
        let (size, p) = if (8..=9).contains(&self.color_type) { (4i64, p32) } else { (2i64, p16) };
        let blends = (4..=9).contains(&self.color_type);
        if dy > adx {
            // Y-major: one row per step, the error term moving x. Step k
            // blends (x, y_top + 1 + k) and its neighbour towards x_dir,
            // x having moved by x_dir once per carry.
            if dy != 1 && blends {
                let adjust = (((adx.cast_unsigned()) << 16) / dy.cast_unsigned()).trunc::<u16>();
                let row0 = size * (i64::from(y_top) + 1) * p;
                let row_at = |k: u64| row0.wrapping_add((k.cast_signed()).wrapping_mul(size * p));
                let x_at = |k: u64| i64::from(x_top) + i64::from(x_dir) * carries(k, adjust).cast_signed();
                let bounds = |a: u64, b: u64| {
                    let (xa, xb) = (fits(x_at(a))?, fits(x_at(b))?);
                    let (ra, rb) = (
                        row0.checked_add((a.cast_signed()).checked_mul(size * p)?)?,
                        row0.checked_add((b.cast_signed()).checked_mul(size * p)?)?,
                    );
                    let lo = ra.checked_add(size * (xa.min(xb) + i64::from(x_dir).min(0)))?;
                    let hi = rb.checked_add(size * (xa.max(xb) + i64::from(x_dir).max(0)))?;
                    Some((lo, hi))
                };
                visit_inside(0, u64::from(dy.wrapping_sub(1).cast_unsigned()), len, size, &bounds, &mut |k| {
                    let err = ((k + 1) * u64::from(adjust)).trunc::<u16>();
                    let x = x_top.wrapping_add(x_dir.wrapping_mul(carries(k, adjust).trunc::<i32>()));
                    let row = row_at(k);
                    self.blend(t, row.wrapping_add(size * i64::from(x)), err, true);
                    self.blend(t, row.wrapping_add(size * (i64::from(x) + i64::from(x_dir))), err, false);
                });
            }
        } else if adx != 1 && blends {
            // X-major: one column per step, the error term moving y. Step k
            // blends (x_top + x_dir * (k + 1), y) and the pixel below, y
            // having moved down once per carry; the row offset is y * pitch
            // in 32 bits.
            let adjust = (((dy.cast_unsigned()) << 16) / adx.cast_unsigned()).trunc::<u16>();
            let col0 = size * (i64::from(x_top) + i64::from(x_dir));
            let col_at = |k: u64| col0 + k.cast_signed() * size * i64::from(x_dir);
            let y_at = |k: u64| i64::from(y_top) + carries(k, adjust).cast_signed();
            let bounds = |a: u64, b: u64| {
                let (ya, yb) = (fits(y_at(a))?, fits(y_at(b))?);
                let (ra, rb) = (fits(ya * p)?, fits(yb * p)?);
                let (ca, cb) = (col_at(a), col_at(b));
                Some((ca.min(cb) + size * ra, ca.max(cb) + size * (rb + p)))
            };
            visit_inside(0, u64::from(adx.wrapping_sub(1).cast_unsigned()), len, size, &bounds, &mut |k| {
                let err = ((k + 1) * u64::from(adjust)).trunc::<u16>();
                let y = y_top.wrapping_add(carries(k, adjust).trunc::<i32>());
                let off = col_at(k) + size * i64::from(y.wrapping_mul(p.trunc::<i32>()));
                self.blend(t, off, err, true);
                self.blend(t, off + size * p, err, false);
            });
        }
        self.plain(self.plain_offset(x_bot, max_y));
    }
}
