//! This module holds the blit and frame helpers: tiled and stretched blits, edge and raised-rectangle drawing, and rectangle outlines. The circle and flood-fill helpers live in [`draw_circle`](super::draw_circle) and [`flood_fill`](super::flood_fill).
//! `DrawBltTiled` and `DrawBltStretch` query the destination for its context-as-buffer interface. When the destination is a draw context wrapped as a buffer, the work goes to the context: fetch the context, set the blit shader to the source, push a transform, clip to the clip rectangle when one is given, perform a tiled or plain blit, pop the transform, flush, and return true. Otherwise the destination is drawn into as a plain buffer.
//! The draw-context functions return nothing, and no caller reads a result.

use std::rc::Rc;

use framework::math::Rect;

use crate::buffer::BufferInterface;
use crate::draw::interfaces::DrawContextInterface;
use framework::cast::*;

/// DrawContextAsBufferInterface, the interface `DrawBltTiled` and
/// `DrawBltStretch` query the destination for.
pub const IID_IGZDRAWCONTEXTASBUFFER: u32 = (-1422914773i32).cast_unsigned();

/// Lock flags `DrawBltStretch` locks the source with (a read lock: no
/// change-counter bump).
const LOCK_READ_STRETCH: u32 = 0x800;

/// The blit of a draw context wrapped as a buffer, which the two
/// DrawContextAsBufferInterface branches share.
enum ContextBlt {
    /// Tiled blit on the draw context, taking `src`, `srcRect`, `dstRect`, `x` and `y`.
    Tiled(i32, i32),
    /// Blit on the draw context, taking `src`, `srcRect` and `dstRect`.
    Plain,
}

/// The DrawContextAsBufferInterface branch of `DrawBltTiled` and
/// `DrawBltStretch`: `None` when `dst` is not a draw context wrapped as a
/// buffer (the interface lookup 0xab300b2b fails), `Some(true)` otherwise.
///
/// The context calls are skipped when the wrapper has no context (the
/// original would call through a null pointer) or when `src` cannot be
/// handed to the context as a counted reference ([`BufferInterface::as_rc`]).
fn blt_through_context(
    dst: &dyn BufferInterface,
    src: &dyn BufferInterface,
    src_rect: &Rect,
    dst_rect: &Rect,
    clip: Option<&Rect>,
    how: &ContextBlt,
) -> Option<bool> {
    let asb = dst.as_draw_context_buffer()?;
    let ctx = asb.get_context();
    asb.set_blt_shader(src);
    if let Some(ctx) = ctx {
        ctx.push_transform();
        if let Some(c) = clip {
            ctx.clip(c);
        }
        if let Some(source) = src.as_rc() {
            match *how {
                ContextBlt::Tiled(x, y) => ctx.blt_tiled(&source, src_rect, dst_rect, x, y),
                ContextBlt::Plain => ctx.blt(&source, src_rect, dst_rect),
            }
        }
        ctx.pop_transform();
        ctx.flush();
    }
    // The reference the interface lookup added goes with `asb`.
    Some(true)
}

/// DrawBltTiled(dst, src, srcRect, dstRect, xOffset, yOffset, clip):
/// fills `dst_rect` of `dst` with copies of `src_rect` of `src`, the tile
/// grid shifted by (`x_offset`, `y_offset`), using `dst`'s Blt for every
/// tile (with transparency, without a clip rectangle: the tiles are
/// clipped here).
///
/// A 1×1 source is a fill instead: if the pixel is inside the source, not
/// transparent, it is converted to RGB and back to the destination format
/// and `dst_rect` is filled with it (returning Fill's result; false when
/// the pixel is outside the source). This comes before the draw-context
/// check, so a 1×1 source is a Fill of the wrapper even on a
/// DrawContextAsBuffer. Any other source on a draw context wrapped as a
/// buffer is the context's `BltTiled` (see the module documentation).
///
/// A zero or negative source width or height, where the original divides
/// by zero or never leaves its tile loop, returns false (on a plain
/// buffer; the draw context gets them as they are).
#[allow(clippy::too_many_arguments)]
pub fn draw_blt_tiled(
    dst: &dyn BufferInterface,
    src: &dyn BufferInterface,
    src_rect: &Rect,
    dst_rect: &Rect,
    x_offset: i32,
    y_offset: i32,
    clip: Option<&Rect>,
) -> bool {
    let sw = src_rect.right.wrapping_sub(src_rect.left);
    let sh = src_rect.bottom.wrapping_sub(src_rect.top);
    if sw == 1 && sh == 1 {
        let area = src.get_buffer_area();
        let (x, y) = (src_rect.left, src_rect.top);
        if x < area.left || y < area.top || x >= area.right || y >= area.bottom {
            return false;
        }
        if src.is_pixel_transparent(x.cast_unsigned(), y.cast_unsigned()) {
            return true;
        }
        let v = src.get_pixel(x.cast_unsigned(), y.cast_unsigned());
        // On an unknown format the original fills with uninitialized bytes.
        let (r, g, b) = src.convert_native_value_to_rgb(v).unwrap_or((0, 0, 0));
        let color = dst.convert_rgb_value_to_native(r, g, b);
        return dst.fill(color, dst_rect, clip);
    }
    if let Some(r) = blt_through_context(dst, src, src_rect, dst_rect, clip, &ContextBlt::Tiled(x_offset, y_offset)) {
        return r;
    }
    if sw <= 0 || sh <= 0 {
        return false;
    }

    // Phase of the tile grid: offset % size (C remainder), pulled into
    // (-size, 0].
    let mut xph = x_offset.wrapping_rem(sw);
    if xph > 0 {
        xph = xph.wrapping_sub(sw);
    }
    let mut yph = y_offset.wrapping_rem(sh);
    if yph > 0 {
        yph = yph.wrapping_sub(sh);
    }
    let mut x0 = dst_rect.left;
    if x0 < 0 {
        xph = xph.wrapping_add(x0).wrapping_neg().wrapping_rem(sw).wrapping_neg();
        x0 = 0;
    }
    let mut y0 = dst_rect.top;
    if y0 < 0 {
        yph = yph.wrapping_add(y0).wrapping_neg().wrapping_rem(sh).wrapping_neg();
        y0 = 0;
    }
    let area = dst.get_buffer_area();
    let mut x_end = dst_rect.right.min(area.right);
    let mut y_end = dst_rect.bottom.min(area.bottom);
    if let Some(c) = clip {
        if c.left > x0 {
            // The original keeps the remainder as an absolute position
            // here, not as a phase.
            xph = c.left.wrapping_sub(c.left.wrapping_sub(x0).wrapping_sub(xph).wrapping_rem(sw));
            x0 = c.left;
        }
        if c.top > y0 {
            yph = c.top.wrapping_sub(c.top.wrapping_sub(y0).wrapping_sub(yph).wrapping_rem(sh));
            y0 = c.top;
        }
        x_end = x_end.min(c.right);
        y_end = y_end.min(c.bottom);
    }
    if x0 >= x_end || y0 >= y_end {
        return true;
    }

    let tile_x0 = xph.wrapping_add(x0);
    // srcRect.right adjustment for a tile that overhangs x_end, before the
    // per-tile term (tile k adds -k * sw).
    let right_cut = x_end.wrapping_add(src_rect.left).wrapping_sub(x0).wrapping_sub(xph).wrapping_sub(src_rect.right);
    let mut ty = yph.wrapping_add(y0);
    loop {
        let tile_bottom = ty.wrapping_add(sh);
        let top_cut = y0.wrapping_sub(ty);
        let bottom_cut = y_end.wrapping_sub(tile_bottom);
        let mut k_term: i32 = 0;
        let mut tx = tile_x0;
        loop {
            let tile_right = tx.wrapping_add(sw);
            let mut d = Rect::new(tx, ty, tile_right, tile_bottom);
            let mut s = *src_rect;
            if x0 > tx {
                s.left = s.left.wrapping_add(xph.wrapping_neg().wrapping_add(k_term));
                d.left = x0;
            }
            if x_end < tile_right {
                s.right = s.right.wrapping_add(right_cut.wrapping_add(k_term));
                d.right = x_end;
            }
            if y0 > ty {
                s.top = s.top.wrapping_add(top_cut);
                d.top = y0;
            }
            if y_end < tile_bottom {
                s.bottom = s.bottom.wrapping_add(bottom_cut);
                d.bottom = y_end;
            }
            if let Some(c) = clip {
                if d.right > c.right {
                    let cut = d.right.wrapping_sub(c.right);
                    d.right = c.right;
                    s.right = s.right.wrapping_sub(cut);
                }
                if c.left > d.left {
                    let cut = c.left.wrapping_sub(d.left);
                    d.left = c.left;
                    s.left = s.left.wrapping_add(cut);
                }
                if d.bottom > c.bottom {
                    let cut = d.bottom.wrapping_sub(c.bottom);
                    d.bottom = c.bottom;
                    s.bottom = s.bottom.wrapping_sub(cut);
                }
                if c.top > d.top {
                    let cut = c.top.wrapping_sub(d.top);
                    d.top = c.top;
                    s.top = s.top.wrapping_add(cut);
                }
            }
            dst.blt(src, &s, &d, None);
            k_term = k_term.wrapping_sub(sw);
            if tile_right >= x_end {
                break;
            }
            tx = tile_right;
        }
        if y_end <= tile_bottom {
            break;
        }
        ty = tile_bottom;
    }
    true
}

/// DrawBltStretch(dst, src, srcRect, dstRect, clip): scales `src_rect`
/// of `src` onto `dst_rect` of `dst`, pixel by pixel through
/// `GetPixel` → RGBA → `SetPixel`, sampling with 16.16 fixed-point steps
/// started half a step in. The destination is clipped to its buffer area
/// and `clip`; the source must lie inside its buffer. False for empty
/// rectangles or a source outside its buffer; true otherwise (also when
/// clipping leaves nothing). The source is locked for reading only.
///
/// The draw-context check comes first: on a DrawContextAsBuffer the
/// whole call is the context's Blt (which scales when the rectangles
/// differ in size), whatever the rectangles are, and true.
pub fn draw_blt_stretch(
    dst: &dyn BufferInterface,
    src: &dyn BufferInterface,
    src_rect: &Rect,
    dst_rect: &Rect,
    clip: Option<&Rect>,
) -> bool {
    if let Some(r) = blt_through_context(dst, src, src_rect, dst_rect, clip, &ContextBlt::Plain) {
        return r;
    }
    if src_rect.right <= src_rect.left
        || src_rect.bottom <= src_rect.top
        || dst_rect.right <= dst_rect.left
        || dst_rect.bottom <= dst_rect.top
    {
        return false;
    }
    let sa = src.get_buffer_area();
    if src_rect.left < sa.left || src_rect.top < sa.top || src_rect.right > sa.right || src_rect.bottom > sa.bottom {
        return false;
    }
    let x_step = ((src_rect.right.wrapping_sub(src_rect.left).cast_unsigned()) << 16)
        / dst_rect.right.wrapping_sub(dst_rect.left).cast_unsigned();
    let y_step = ((src_rect.bottom.wrapping_sub(src_rect.top).cast_unsigned()) << 16)
        / dst_rect.bottom.wrapping_sub(dst_rect.top).cast_unsigned();

    // dst_rect ∩ the destination's buffer area (all zero when disjoint).
    let da = dst.get_buffer_area();
    let mut r =
        if dst_rect.right > da.left && dst_rect.left < da.right && dst_rect.bottom > da.top && dst_rect.top < da.bottom
        {
            Rect::new(
                dst_rect.left.max(da.left),
                dst_rect.top.max(da.top),
                dst_rect.right.min(da.right),
                dst_rect.bottom.min(da.bottom),
            )
        } else {
            Rect::new(0, 0, 0, 0)
        };
    if let Some(c) = clip {
        if !(r.right > c.left && r.left < c.right && r.bottom > c.top && r.top < c.bottom) {
            return true;
        }
        r = Rect::new(r.left.max(c.left), r.top.max(c.top), r.right.min(c.right), r.bottom.min(c.bottom));
    }
    if r.right <= r.left || r.bottom <= r.top {
        return true;
    }
    let w = r.right.wrapping_sub(r.left).cast_unsigned();
    let h = r.bottom.wrapping_sub(r.top).cast_unsigned();
    let off_x = r.left.wrapping_sub(dst_rect.left).cast_unsigned();
    let off_y = r.top.wrapping_sub(dst_rect.top).cast_unsigned();
    if !src.lock(LOCK_READ_STRETCH) {
        return true;
    }
    let x_start =
        (x_step >> 1).wrapping_add((src_rect.left.cast_unsigned()) << 16).wrapping_add(off_x.wrapping_mul(x_step));
    let mut fy =
        (y_step >> 1).wrapping_add((src_rect.top.cast_unsigned()) << 16).wrapping_add(off_y.wrapping_mul(y_step));
    // The RGBA bytes are stack variables in the original: a conversion
    // that fails leaves the previous pixel's values.
    let (mut cr, mut cg, mut cb, mut ca) = (0u8, 0u8, 0u8, 0u8);
    for row in 0..h {
        let sy = fy >> 16;
        let y = r.top.wrapping_add(row.cast_signed());
        let mut fx = x_start;
        for col in 0..w {
            let v = src.get_pixel(fx >> 16, sy);
            if let Some((r8, g8, b8, a8)) = src.convert_native_value_to_rgba(v) {
                (cr, cg, cb, ca) = (r8, g8, b8, a8);
            }
            let c = dst.convert_rgba_value_to_native(cr, cg, cb, ca);
            dst.set_pixel(r.left.wrapping_add(col.cast_signed()).cast_unsigned(), y.cast_unsigned(), c);
            fx = fx.wrapping_add(x_step);
        }
        fy = fy.wrapping_add(y_step);
    }
    src.unlock(LOCK_READ_STRETCH);
    true
}

/// DrawBltEdge(BufferInterface* dst, BufferInterface* src, srcRect, dstRect,
/// fillCenter): draws a frame from a 3×3 grid of cells whose top-left cell
/// is `src_rect`: the corners are copied once, the edges tiled along
/// `dst_rect`, and the center tiled only when `fill_center` is set.
/// Always true.
pub fn draw_blt_edge(
    dst: &dyn BufferInterface,
    src: &dyn BufferInterface,
    src_rect: &Rect,
    dst_rect: &Rect,
    fill_center: bool,
) -> bool {
    let cw = src_rect.right.wrapping_sub(src_rect.left);
    let ch = src_rect.bottom.wrapping_sub(src_rect.top);
    let mut s = *src_rect;
    let mut d = *src_rect;
    let dx = dst_rect.left.wrapping_sub(d.left);
    let dy = dst_rect.top.wrapping_sub(d.top);
    d.left = dst_rect.left;
    d.right = d.right.wrapping_add(dx);
    d.top = dst_rect.top;
    d.bottom = d.bottom.wrapping_add(dy);
    // Top-left corner.
    dst.blt(src, &s, &d, None);
    // Top edge.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = dst_rect.left.wrapping_add(cw);
    d.right = dst_rect.right.wrapping_sub(cw);
    if d.left < d.right {
        draw_blt_tiled(dst, src, &s, &d, 0, 0, None);
    }
    // Top-right corner.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = d.right;
    d.right = dst_rect.right;
    dst.blt(src, &s, &d, None);
    // Left edge: back to the first column, one cell down.
    let row1 = src_rect.top.wrapping_add(ch);
    s.right = s.right.wrapping_add(src_rect.left.wrapping_sub(s.left));
    s.left = src_rect.left;
    s.bottom = s.bottom.wrapping_add(row1.wrapping_sub(s.top));
    s.top = row1;
    d.left = dst_rect.left;
    d.top = d.bottom;
    d.right = dst_rect.left.wrapping_add(cw);
    d.bottom = dst_rect.bottom.wrapping_sub(ch);
    if d.top < d.bottom {
        draw_blt_tiled(dst, src, &s, &d, 0, 0, None);
    }
    // Center.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = d.right;
    d.right = dst_rect.right.wrapping_sub(cw);
    if d.left < d.right && fill_center && d.top < d.bottom {
        draw_blt_tiled(dst, src, &s, &d, 0, 0, None);
    }
    // Right edge.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = d.right;
    d.right = dst_rect.right;
    if d.top < d.bottom {
        draw_blt_tiled(dst, src, &s, &d, 0, 0, None);
    }
    // Bottom-left corner: first column, next cell row.
    let next = s.bottom;
    s.right = src_rect.left.wrapping_sub(s.left).wrapping_add(s.right);
    s.left = src_rect.left;
    s.bottom = next.wrapping_mul(2).wrapping_sub(s.top);
    s.top = next;
    d.left = dst_rect.left;
    d.right = dst_rect.left.wrapping_add(cw);
    d.top = d.bottom;
    d.bottom = d.top.wrapping_add(ch);
    dst.blt(src, &s, &d, None);
    // Bottom edge.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = d.right;
    d.right = dst_rect.right.wrapping_sub(cw);
    if d.left < d.right {
        draw_blt_tiled(dst, src, &s, &d, 0, 0, None);
    }
    // Bottom-right corner.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = d.right;
    d.right = dst_rect.right;
    dst.blt(src, &s, &d, None);
    true
}

/// DrawBltEdge(DrawContextInterface* ctx, BufferInterface* src, srcRect, dstRect,
/// fillCenter): the draw-context version of [`draw_blt_edge`], with
/// the same nine cells and the same rectangle arithmetic, drawn with the
/// context's Blt (corners) and `BltTiled` (edges and center, offset 0, 0).
///
/// Around the cells: `PushState`, then color 0 becomes the source's shade
/// color as 0xAARRGGBB (from the four bytes of `GetShadeColor`, through
/// The interface lookup 0x86d72b57) or opaque white when it has none, and
/// `PopState` at the end.
///
/// The shade color is read with [`BufferInterface::query_shade_color`], so a
/// DrawContextAsBuffer source answers with its wrapped buffer's, as its
/// The interface lookup does in the original.
pub fn draw_blt_edge_context(
    ctx: &dyn DrawContextInterface,
    src: &Rc<dyn BufferInterface>,
    src_rect: &Rect,
    dst_rect: &Rect,
    fill_center: bool,
) {
    let cw = src_rect.right.wrapping_sub(src_rect.left);
    let ch = src_rect.bottom.wrapping_sub(src_rect.top);
    let mut s = *src_rect;
    let mut d = *src_rect;
    ctx.push_state();
    match src.query_shade_color() {
        Some((c0, c1, c2, c3)) => {
            ctx.set_color(u32::from(c3) << 24 | u32::from(c0) << 16 | u32::from(c1) << 8 | u32::from(c2));
        }
        None => ctx.set_color(0xffff_ffff),
    }
    let dx = dst_rect.left.wrapping_sub(d.left);
    let dy = dst_rect.top.wrapping_sub(d.top);
    d.left = dst_rect.left;
    d.right = d.right.wrapping_add(dx);
    d.top = dst_rect.top;
    d.bottom = d.bottom.wrapping_add(dy);
    // Top-left corner.
    ctx.blt(src, &s, &d);
    // Top edge.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = dst_rect.left.wrapping_add(cw);
    d.right = dst_rect.right.wrapping_sub(cw);
    if d.left < d.right {
        ctx.blt_tiled(src, &s, &d, 0, 0);
    }
    // Top-right corner.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = d.right;
    d.right = dst_rect.right;
    ctx.blt(src, &s, &d);
    // Left edge: back to the first column, one cell down.
    let row1 = src_rect.top.wrapping_add(ch);
    s.right = s.right.wrapping_add(src_rect.left.wrapping_sub(s.left));
    s.left = src_rect.left;
    s.bottom = s.bottom.wrapping_add(row1.wrapping_sub(s.top));
    s.top = row1;
    d.left = dst_rect.left;
    d.top = d.bottom;
    d.right = dst_rect.left.wrapping_add(cw);
    d.bottom = dst_rect.bottom.wrapping_sub(ch);
    if d.top < d.bottom {
        ctx.blt_tiled(src, &s, &d, 0, 0);
    }
    // Center.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = d.right;
    d.right = dst_rect.right.wrapping_sub(cw);
    if d.left < d.right && fill_center && d.top < d.bottom {
        ctx.blt_tiled(src, &s, &d, 0, 0);
    }
    // Right edge.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = d.right;
    d.right = dst_rect.right;
    if d.top < d.bottom {
        ctx.blt_tiled(src, &s, &d, 0, 0);
    }
    // Bottom-left corner: first column, next cell row.
    let next = s.bottom;
    s.right = src_rect.left.wrapping_sub(s.left).wrapping_add(s.right);
    s.left = src_rect.left;
    s.bottom = next.wrapping_mul(2).wrapping_sub(s.top);
    s.top = next;
    d.left = dst_rect.left;
    d.right = dst_rect.left.wrapping_add(cw);
    d.top = d.bottom;
    d.bottom = d.top.wrapping_add(ch);
    ctx.blt(src, &s, &d);
    // Bottom edge.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = d.right;
    d.right = dst_rect.right.wrapping_sub(cw);
    if d.left < d.right {
        ctx.blt_tiled(src, &s, &d, 0, 0);
    }
    // Bottom-right corner.
    s.left = s.left.wrapping_add(cw);
    s.right = s.right.wrapping_add(cw);
    d.left = d.right;
    d.right = dst_rect.right;
    ctx.blt(src, &s, &d);
    ctx.pop_state();
}

/// DrawRaisedRect(DrawContextInterface*, const IntRect&, unsigned int color,
/// bool raised, bool): [`draw_raised_rect_rgb`] with the red, green and
/// blue bytes of `color` (0x00RRGGBB; the top byte is dropped). The last
/// argument is not passed on: this overload hands `false` to the other,
/// which does not read it either.
pub fn draw_raised_rect(ctx: &dyn DrawContextInterface, rect: &Rect, color: u32, raised: bool, _unused: bool) {
    draw_raised_rect_rgb(
        ctx,
        rect,
        (color >> 16).trunc::<u8>(),
        (color >> 8).trunc::<u8>(),
        color.trunc::<u8>(),
        raised,
        false,
    );
}

/// DrawRaisedRect(DrawContextInterface*, const IntRect&, unsigned char r,
/// unsigned char g, unsigned char b, bool raised, bool): fills `rect` with
/// opaque (r, g, b) and frames it with [`draw_3d_rectangle_outline`]:
/// top and left in each channel plus 0x38, bottom and right minus 0x38
/// (clamped to 0..=255, opaque), swapped when not `raised` (a sunken
/// look). The last argument is never read.
pub fn draw_raised_rect_rgb(
    ctx: &dyn DrawContextInterface,
    rect: &Rect,
    r: u8,
    g: u8,
    b: u8,
    raised: bool,
    _unused: bool,
) {
    let delta: i32 = if raised { 0x38 } else { -0x38 };
    let shade = |d: i32| -> u32 {
        let c = |v: u8| i32::from(v) + d;
        0xff00_0000
            | (c(r).clamp(0, 255).cast_unsigned()) << 16
            | (c(g).clamp(0, 255).cast_unsigned()) << 8
            | c(b).clamp(0, 255).cast_unsigned()
    };
    let fill = (u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).wrapping_add(0xff00_0000);
    ctx.set_color(fill);
    ctx.fill(rect);
    draw_3d_rectangle_outline(ctx, rect, shade(delta), shade(-delta));
}

/// Draw3DRectangleOutline(DrawContextInterface*, const IntRect&, unsigned int
/// topLeft, unsigned int bottomRight): one-pixel lines with Fill, inside
/// `rect`: the top row and the left column in `top_left`, then the bottom
/// row (from left + 1) and the right column (from top + 1) in
/// `bottom_right`. Each color is set with SetColor(unsigned int).
pub fn draw_3d_rectangle_outline(ctx: &dyn DrawContextInterface, rect: &Rect, top_left: u32, bottom_right: u32) {
    ctx.set_color(top_left);
    ctx.fill(&Rect::new(rect.left, rect.top, rect.right, rect.top.wrapping_add(1)));
    ctx.fill(&Rect::new(rect.left, rect.top, rect.left.wrapping_add(1), rect.bottom));
    ctx.set_color(bottom_right);
    ctx.fill(&Rect::new(rect.left.wrapping_add(1), rect.bottom.wrapping_sub(1), rect.right, rect.bottom));
    ctx.fill(&Rect::new(rect.right.wrapping_sub(1), rect.top.wrapping_add(1), rect.right, rect.bottom));
}

/// DrawRectangleOutline(DrawContextInterface*, const IntRect&, unsigned int
/// color, unsigned int thickness): a frame of four Fills between `PushState`
/// and `PopState`, after SetLineThickness(thickness) (which the fills do not
/// use) and SetColor(color).
///
/// The frame treats `rect.right` and `rect.bottom` as inclusive: top
/// (left, top, right + t - 1, top + t), left (left, top + t, left + t,
/// bottom + 1 - t), bottom (left, bottom + 1 - t, right + 1, bottom + 1).
/// The right side is (right + t - 1, top + t, right + 1, bottom + 1 - t),
/// as in the original: correct for a thickness of 1, empty or outside the
/// frame for thicker ones.
pub fn draw_rectangle_outline(ctx: &dyn DrawContextInterface, rect: &Rect, color: u32, thickness: u32) {
    ctx.push_state();
    ctx.set_line_thickness(thickness.to_f32_lossy());
    ctx.set_color(color);
    let t = thickness.cast_signed();
    let one_minus_t = 1i32.wrapping_sub(t);
    ctx.fill(&Rect::new(rect.left, rect.top, t.wrapping_sub(1).wrapping_add(rect.right), rect.top.wrapping_add(t)));
    ctx.fill(&Rect::new(
        rect.left,
        rect.top.wrapping_add(t),
        rect.left.wrapping_add(t),
        rect.bottom.wrapping_add(one_minus_t),
    ));
    ctx.fill(&Rect::new(
        t.wrapping_sub(1).wrapping_add(rect.right),
        rect.top.wrapping_add(t),
        rect.right.wrapping_add(1),
        one_minus_t.wrapping_add(rect.bottom),
    ));
    let bottom = rect.bottom.wrapping_add(1);
    ctx.fill(&Rect::new(rect.left, bottom.wrapping_sub(t), rect.right.wrapping_add(1), bottom));
    ctx.pop_state();
}
