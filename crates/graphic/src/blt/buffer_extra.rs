//! The plain-buffer drawing helpers: `ClipLineToRect`, `DrawRaisedRect`, `DrawRectangleOutline`, `FillEllipse` and `DrawTriangle`. `GenericBufferClip` and `GenericBufferClipStretch` live in [`clip`](super::clip). The span list that `FillEllipse` and `DrawTriangle` draw with is [`SpanList`].
//! The callers in the game lock the buffer around `DrawRectangleOutline` and `DrawTriangle` themselves; `DrawRaisedRect` and `FillEllipse` lock it here.

use framework::math::Rect;

use crate::buffer::{BufferInterface, PixelBuffer};
use crate::draw::span_list::SpanList;
use framework::cast::*;

/// Lock flags of `FillEllipse` and of `DrawRaisedRect`'s fill (`SpanList::`
/// Draw locks with them too).
const LOCK_FILL: u32 = 0x8001;

/// Lock flags of `DrawRaisedRect`'s four lines.
const LOCK_LINES: u32 = 0x8004;

/// Cohen–Sutherland clipping of the segment to the inclusive rectangle, in place. False when the segment misses it.
/// Follows the same steps as [`PixelBuffer::clip_rect`]: outcodes 1 above `top`, 2 below `bottom`, 4 left of `left`, 8 right of `right`, tried in the order 1, 2, 8, 4, intersections with 32-bit wrapping products and truncating division.
#[allow(clippy::too_many_arguments)]
pub fn clip_line_to_rect(
    x1: &mut i32,
    y1: &mut i32,
    x2: &mut i32,
    y2: &mut i32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
) -> bool {
    PixelBuffer::clip_rect(x1, y1, x2, y2, left, top, right, bottom)
}

/// DrawRaisedRect(BufferInterface*, const IntRect&, unsigned char r, unsigned
/// char g, unsigned char b, bool raised, bool fill): the buffer version of
/// a beveled rectangle. Each channel plus and minus 0x38, clamped to
/// 0..=255, gives the light and the dark color (swapped when not
/// `raised`); all three colors go through `ConvertRGBValueToNative`.
///
/// When `fill`, `rect` is filled with (r, g, b) under Lock(0x8001) (no
/// fill if the lock fails). Then, under Lock(0x8004), four one-pixel
/// `DrawLines` inside `rect`: top and left in the light color, right and
/// bottom in the dark one, from `left`/`top` to `right - 1`/`bottom - 1`.
/// True unless the fill or one of the lines failed.
pub fn draw_raised_rect(
    buffer: &dyn BufferInterface,
    rect: &Rect,
    r: u8,
    g: u8,
    b: u8,
    raised: bool,
    fill: bool,
) -> bool {
    let delta: i32 = if raised { 0x38 } else { -0x38 };
    let shade = |v: u8, d: i32| (i32::from(v) + d).clamp(0, 255).trunc::<u8>();
    let fill_color = buffer.convert_rgb_value_to_native(r, g, b);
    let light = buffer.convert_rgb_value_to_native(shade(r, delta), shade(g, delta), shade(b, delta));
    let dark = buffer.convert_rgb_value_to_native(shade(r, -delta), shade(g, -delta), shade(b, -delta));
    let mut failed = false;
    if fill && buffer.lock(LOCK_FILL) {
        failed = !buffer.fill(fill_color, rect, None);
        buffer.unlock(LOCK_FILL);
    }
    if buffer.lock(LOCK_LINES) {
        let (l, t) = (rect.left, rect.top);
        let (r1, b1) = (rect.right.wrapping_sub(1), rect.bottom.wrapping_sub(1));
        failed |= !buffer.draw_line(l, t, r1, t, light, 1);
        failed |= !buffer.draw_line(l, t, l, b1, light, 1);
        failed |= !buffer.draw_line(r1, t, r1, b1, dark, 1);
        failed |= !buffer.draw_line(l, b1, r1, b1, dark, 1);
        buffer.unlock(LOCK_LINES);
    }
    !failed
}

/// DrawRectangleOutline(BufferInterface*, const IntRect&, unsigned int color,
/// unsigned int thickness): four `DrawLines` of `thickness`, stopping at the
/// first that fails (false); the last one's result otherwise. Top from
/// (left, top) to (right - 1, top), bottom from (left, bottom - t) to
/// (right - 1, bottom - t), right from (right - t, top) to (right - t,
/// bottom - 1), left from (left, top) to (left, bottom - 1).
pub fn draw_rectangle_outline(buffer: &dyn BufferInterface, rect: &Rect, color: u32, thickness: u32) -> bool {
    let t = thickness.cast_signed();
    let (l, top) = (rect.left, rect.top);
    let (r1, b1) = (rect.right.wrapping_sub(1), rect.bottom.wrapping_sub(1));
    let (rt, bt) = (rect.right.wrapping_sub(t), rect.bottom.wrapping_sub(t));
    buffer.draw_line(l, top, r1, top, color, thickness)
        && buffer.draw_line(l, bt, r1, bt, color, thickness)
        && buffer.draw_line(rt, top, rt, b1, color, thickness)
        && buffer.draw_line(l, top, l, b1, color, thickness)
}

/// If the buffer lock `Lock(0x8001)` succeeds, draws an ellipse as a span list in the box (left, top) to (right + 1, bottom + 1), converted to floats, filled with `Fill`. Does nothing when the lock fails.
pub fn fill_ellipse(buffer: &dyn BufferInterface, left: i32, top: i32, right: i32, bottom: i32, color: u32) {
    if !buffer.lock(LOCK_FILL) {
        return;
    }
    let mut list = SpanList::new();
    list.set_ellipse(
        left.to_f32_lossy(),
        top.to_f32_lossy(),
        right.wrapping_add(1).to_f32_lossy(),
        bottom.wrapping_add(1).to_f32_lossy(),
    );
    list.draw(buffer, color);
    buffer.unlock(LOCK_FILL);
}

/// Draws the triangle as a span list built with `SetPolygonSimple` from the three points, filled with `Fill`, which locks the buffer with 0x8001.
#[allow(clippy::too_many_arguments)]
pub fn draw_triangle(buffer: &dyn BufferInterface, x1: f32, y1: f32, x2: f32, y2: f32, x3: f32, y3: f32, color: u32) {
    let mut list = SpanList::new();
    list.set_polygon_simple(&[x1, y1, x2, y2, x3, y3], 3);
    list.draw(buffer, color);
}
