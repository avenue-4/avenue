//! The `DrawSupport` helpers that the `Window` controls paint with.
//! - `DrawBltEdge(DrawContextInterface*, BufferInterface*, const IntRect&, const IntRect&, bool)`: a 3x3 "nine slice" blit.
//! - `DrawRaisedRect(DrawContextInterface*, const IntRect&, unsigned, bool, bool)` and the `(…, uchar r, uchar g, uchar b, bool, bool)` overload: a filled rectangle with a 3D bevel.
//! - `Draw3DRectangleOutline(DrawContextInterface*, const IntRect&, unsigned, unsigned)`.
//! - `DrawRectangleOutline(DrawContextInterface*, const IntRect&, unsigned, unsigned)`.
//!   Every function issues exactly the same draw-context calls, in the same order; tests compare them through `SoftDrawContext`'s log.

use std::rc::Rc;

use framework::cast::*;
use framework::math::Rect;

use crate::draw::{BufferInterface, DrawContextInterface};

/// DrawBltEdge(dc, buffer, src, dst, center).
///
/// `src` is the top-left tile of a 3x3 grid of `w x h` tiles laid out
/// left to right, top to bottom in `buffer`. The corners are blitted, the
/// edges (and the centre when `center`) are tiled with `BltTiled(…, 0, 0)`.
/// The colour is the buffer's shade colour when the buffer answers
/// IID -2032719017 and returns one (`a << 24 | r << 16 | g << 8 | b`), else
/// 0xFFFFFFFF. Everything is bracketed by PushState/PopState.
pub fn draw_blt_edge(
    dc: &dyn DrawContextInterface,
    buffer: &Rc<dyn BufferInterface>,
    src: &Rect,
    dst: &Rect,
    center: bool,
) {
    // -0x38: source tile, -0x48: destination rect (both start as `src`)
    let mut s = *src;
    let mut d = *src;
    let w = src.right.wrapping_sub(src.left);
    let h = src.bottom.wrapping_sub(src.top);
    dc.push_state();
    match buffer.get_shade_color() {
        Some((r, g, b, a)) => {
            dc.set_color((u32::from(a)) << 24 | (u32::from(r)) << 16 | (u32::from(g)) << 8 | u32::from(b));
        }
        None => dc.set_color(0xFFFF_FFFF),
    }
    // Top-left corner: the destination rect moved to dst's origin.
    let (dx, dy) = (dst.left.wrapping_sub(d.left), dst.top.wrapping_sub(d.top));
    d.left = dst.left;
    d.right = d.right.wrapping_add(dx);
    d.top = dst.top;
    d.bottom = d.bottom.wrapping_add(dy);
    dc.blt(buffer, &s, &d);
    // Top edge.
    s.left = s.left.wrapping_add(w);
    s.right = s.right.wrapping_add(w);
    d.left = dst.left.wrapping_add(w);
    d.right = dst.right.wrapping_sub(w);
    if d.left < d.right {
        dc.blt_tiled(buffer, &s, &d, 0, 0);
    }
    // Top-right corner.
    s.left = s.left.wrapping_add(w);
    s.right = s.right.wrapping_add(w);
    d.left = d.right;
    d.right = dst.right;
    dc.blt(buffer, &s, &d);
    // Left edge: back to the first column, one tile row down.
    let row_top = src.top.wrapping_add(h);
    let shift_x = src.left.wrapping_sub(s.left);
    let shift_y = row_top.wrapping_sub(s.top);
    s.left = src.left;
    s.right = s.right.wrapping_add(shift_x);
    s.top = row_top;
    s.bottom = s.bottom.wrapping_add(shift_y);
    d.left = dst.left;
    d.top = d.bottom;
    d.right = dst.left.wrapping_add(w);
    d.bottom = dst.bottom.wrapping_sub(h);
    if d.top < d.bottom {
        dc.blt_tiled(buffer, &s, &d, 0, 0);
    }
    // Centre.
    s.left = s.left.wrapping_add(w);
    s.right = s.right.wrapping_add(w);
    d.left = d.right;
    d.right = dst.right.wrapping_sub(w);
    if d.left < d.right && center && d.top < d.bottom {
        dc.blt_tiled(buffer, &s, &d, 0, 0);
    }
    // Right edge.
    s.left = s.left.wrapping_add(w);
    s.right = s.right.wrapping_add(w);
    d.left = d.right;
    d.right = dst.right;
    if d.top < d.bottom {
        dc.blt_tiled(buffer, &s, &d, 0, 0);
    }
    // Bottom-left corner: first column, next tile row.
    let old_top = s.top;
    let old_bottom = s.bottom;
    s.right = src.left.wrapping_sub(s.left).wrapping_add(s.right);
    s.left = src.left;
    s.top = old_bottom;
    s.bottom = old_bottom.wrapping_mul(2).wrapping_sub(old_top);
    let edge_bottom = d.bottom;
    d.left = dst.left;
    d.right = dst.left.wrapping_add(w);
    d.top = edge_bottom;
    d.bottom = h.wrapping_add(edge_bottom);
    dc.blt(buffer, &s, &d);
    // Bottom edge.
    s.left = s.left.wrapping_add(w);
    s.right = s.right.wrapping_add(w);
    d.left = d.right;
    d.right = dst.right.wrapping_sub(w);
    if d.left < d.right {
        dc.blt_tiled(buffer, &s, &d, 0, 0);
    }
    // Bottom-right corner.
    s.left = s.left.wrapping_add(w);
    s.right = s.right.wrapping_add(w);
    d.left = d.right;
    d.right = dst.right;
    dc.blt(buffer, &s, &d);
    dc.pop_state();
}

/// DrawRaisedRect(dc, rect, unsigned color, bool raised, bool): splits
/// the packed colour into bytes and calls the r/g/b overload. The last
/// argument is not forwarded (the original always passes false; the
/// overload never reads it either).
pub fn draw_raised_rect(dc: &dyn DrawContextInterface, rect: &Rect, color: u32, raised: bool, _unused: bool) {
    draw_raised_rect_rgb(
        dc,
        rect,
        (color >> 16).trunc::<u8>(),
        (color >> 8).trunc::<u8>(),
        color.trunc::<u8>(),
        raised,
        false,
    );
}

/// Clamps a bevel component to 0..=255 the way the r/g/b overload does.
fn bevel_component(v: i32) -> u32 {
    if v < 0 {
        0
    } else if v > 255 {
        255
    } else {
        v.cast_unsigned()
    }
}

/// DrawRaisedRect(dc, rect, r, g, b, bool raised, bool): fills `rect`
/// with `0xFF000000 | rgb`, then outlines it with
/// Draw3DRectangleOutline(light, dark), where light/dark are the colour
/// plus/minus 56 per component (clamped; swapped when not raised).
pub fn draw_raised_rect_rgb(
    dc: &dyn DrawContextInterface,
    rect: &Rect,
    r: u8,
    g: u8,
    b: u8,
    raised: bool,
    _unused: bool,
) {
    let d: i32 = if raised { 0x38 } else { -0x38 };
    let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
    let dark = 0xFF00_0000 | bevel_component(r - d) << 16 | bevel_component(g - d) << 8 | bevel_component(b - d);
    let light = 0xFF00_0000 | bevel_component(r + d) << 16 | bevel_component(g + d) << 8 | bevel_component(b + d);
    let fill = ((r << 16 | g << 8).cast_unsigned()).wrapping_add(b.cast_unsigned()).wrapping_sub(0x0100_0000);
    dc.set_color(fill);
    dc.fill(rect);
    draw_3d_rectangle_outline(dc, rect, light, dark);
}

/// Draw3DRectangleOutline(dc, rect, c1, c2): top and left edges in `c1`,
/// bottom and right edges in `c2`, each a one pixel Fill.
pub fn draw_3d_rectangle_outline(dc: &dyn DrawContextInterface, rect: &Rect, c1: u32, c2: u32) {
    let (l, t, r, b) = (rect.left, rect.top, rect.right, rect.bottom);
    dc.set_color(c1);
    dc.fill(&Rect::new(l, t, r, t.wrapping_add(1)));
    dc.fill(&Rect::new(l, t, l.wrapping_add(1), b));
    dc.set_color(c2);
    dc.fill(&Rect::new(l.wrapping_add(1), b.wrapping_sub(1), r, b));
    dc.fill(&Rect::new(r.wrapping_sub(1), t.wrapping_add(1), r, b));
}

/// DrawRectangleOutline(dc, rect, color, thickness): four Fills inside
/// PushState/PopState with SetLineThickness((float)thickness). The rect's
/// right and bottom are treated as inclusive.
pub fn draw_rectangle_outline(dc: &dyn DrawContextInterface, rect: &Rect, color: u32, thickness: u32) {
    let th = thickness.cast_signed();
    let (l, t, r, b) = (rect.left, rect.top, rect.right, rect.bottom);
    dc.push_state();
    dc.set_line_thickness(thickness.to_f32_lossy());
    dc.set_color(color);
    dc.fill(&Rect::new(l, t, th.wrapping_sub(1).wrapping_add(r), t.wrapping_add(th)));
    let inner_bottom = b.wrapping_add(1 - th);
    dc.fill(&Rect::new(l, t.wrapping_add(th), l.wrapping_add(th), inner_bottom));
    dc.fill(&Rect::new(th.wrapping_add(r).wrapping_sub(1), t.wrapping_add(th), r.wrapping_add(1), inner_bottom));
    dc.fill(&Rect::new(l, b.wrapping_add(1).wrapping_sub(th), r.wrapping_add(1), b.wrapping_add(1)));
    dc.pop_state();
}

/// Draws the outline of a rectangle in a buffer as four `DrawLine` calls (top, bottom, right, left), stopping at the first that fails. Returns the last call's result. The tool tip and the graphs both call it.
pub fn draw_rectangle_outline_buffer(buf: &dyn BufferInterface, r: &Rect, color: u32, thickness: u32) -> bool {
    let th = thickness.cast_signed();
    if !buf.draw_line(r.left, r.top, r.right.wrapping_sub(1), r.top, color, thickness) {
        return false;
    }
    let y = r.bottom.wrapping_sub(th);
    if !buf.draw_line(r.left, y, r.right.wrapping_sub(1), y, color, thickness) {
        return false;
    }
    let x = r.right.wrapping_sub(th);
    if !buf.draw_line(x, r.top, x, r.bottom.wrapping_sub(1), color, thickness) {
        return false;
    }
    buf.draw_line(r.left, r.top, r.left, r.bottom.wrapping_sub(1), color, thickness)
}

/// The hook that copies a window's 3D pixels over the software screen.
type ComposeWindow3d = std::rc::Rc<dyn Fn(framework::math::Rect)>;

thread_local! {
    static COMPOSE_WINDOW_3D: std::cell::RefCell<Option<ComposeWindow3d>> = const { std::cell::RefCell::new(None) };
}

/// The GUI here draws to a software screen while 3D models are drawn on the wgpu driver, so a window that draws a 3D model in its paint (the advisor heads) would leave the model under the GUI's own drawing there. The front end installs this hook, which copies into the screen the pixels of `area` (screen coordinates) that the window's draw wrote (depth below the cleared 1.0), so the model appears over the window.
pub fn set_compose_window_3d(f: Option<std::rc::Rc<dyn Fn(framework::math::Rect)>>) {
    COMPOSE_WINDOW_3D.with(|x| *x.borrow_mut() = f);
}

/// See [`set_compose_window_3d`]: called by a window right after its 3D draw (no-op without a
/// hook).
pub fn compose_window_3d(area: framework::math::Rect) {
    if let Some(f) = COMPOSE_WINDOW_3D.try_with(|x| x.borrow().clone()).ok().flatten() {
        f(area);
    }
}
