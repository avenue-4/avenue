//! The blit functions: alpha blends, shades and their clipping front ends.
//! Every `*_no_clip` function locks its buffers with `0x8040`, which bumps their change counters. It works only when the destination has 16 bits per pixel and, for most of them, only for the 555 layouts (types 4 and 6) and RGB565 (type 5). Other 16-bit types (ARGB4444) are locked and left untouched.
//! Blends use blendTable5Bit and shades use shadeTable5Bit, both with 32 levels; see [`crate::blt::tables`].
//! The clip variants build the destination rectangle from the point and the size of the source rectangle, clip it with [`generic_buffer_clip`] against the destination buffer (and `clip`), and call the `NoClip` variant. They never clip the source rectangle against the source buffer; callers must keep it inside.
//! Known quirks:
//! * the red index of the 555 blends keeps bit 15 of both pixels, so pixels with that bit set (every pixel the game's RGB555 blitter writes) look their red up in the next table (defaultShadowTable) or one source level higher;
//! * transparency keys are compared as 16-bit values;
//! * `ShadeBltStretch`* advance one pixel instead of two over mask values that leave the pixel unchanged; on 555 destinations the row pairs after the first start `width` pixels early and the walk shades one row pair more than the rectangle holds, and on 565 destinations each mask pixel takes three pixels and two mask bytes while the row end moves one row at a time, so usually only the first row pair is shaded (see [`shade_blt_stretch_no_clip`]);
//! * `AlphaBltHalfAlphaVariableSource1ConstSource2` clears the destination to 0 where the source is not transparent and ignores its color.
//!   The loops do not check bounds, so rectangles reaching past a surface (any rectangle of a `NoClip` variant, the source rectangle of the clip variants, the extra row pair of the stretch walks) read and write the memory around it. Here those accesses are dropped and the loops continue (see [`crate::blt`]). Inside the surfaces the results are the same, and reads outside them yield 0.

use framework::math::Rect;

use crate::blt::clip::{generic_buffer_clip, generic_buffer_clip_stretch};
use crate::blt::surf::{LOCK_BLIT, Surf, cvtt_i64, for_rows_in, offset8, offset16};
use crate::blt::tables::{
    AlphaTables, BLEND_5BIT, DEFAULT_BRIGHT, DEFAULT_SHADOW, SHADE_5BIT, SHADE_ALPHA_MOD, with_tables,
};
use crate::buffer::BufferInterface;
use framework::cast::*;

/// The 16-bit layouts the loops have code for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Layout {
    /// Types 4 (RGB555) and 6 (ARGB1555).
    Rgb555,
    /// Type 5.
    Rgb565,
}

pub(crate) fn layout_of(color_type: u32) -> Option<Layout> {
    match color_type {
        4 | 6 => Some(Layout::Rgb555),
        5 => Some(Layout::Rgb565),
        _ => None,
    }
}

/// Where `ShadeBltConstAlpha` looks a destination pixel up.
#[derive(Clone, Copy, Debug)]
pub enum ShadeTable<'a> {
    /// The caller's `unsigned short*` table, indexed by the whole 16-bit
    /// pixel (65536 entries; entries past the end of the slice read 0).
    Custom(&'a [u16]),
    /// defaultShadowTable (`ShadowBlitConstAlpha`).
    DefaultShadow,
    /// defaultBrightTable (`BrightBlitConstAlpha`).
    DefaultBright,
}

impl ShadeTable<'_> {
    #[inline]
    fn lookup(&self, t: &AlphaTables, pixel: u16) -> u16 {
        match self {
            ShadeTable::Custom(table) => table.get(pixel as usize).copied().unwrap_or(0),
            ShadeTable::DefaultShadow => t.word(DEFAULT_SHADOW as u64 + 2 * u64::from(pixel)),
            ShadeTable::DefaultBright => t.word(DEFAULT_BRIGHT as u64 + 2 * u64::from(pixel)),
        }
    }
}

/// Stride in 16-bit pixels (`GetColorSurfaceStride() >> 1`).
pub(crate) fn pitch16(buffer: &dyn BufferInterface) -> u32 {
    buffer.get_color_surface_stride().cast_unsigned() >> 1
}

/// The source's transparent color, as the 16-bit value the loops compare
/// pixels with; `None` when it has none.
fn src_key(src: &dyn BufferInterface) -> Option<u16> {
    if src.get_transparency() { Some(src.get_transparent_color().unwrap_or(0).trunc::<u16>()) } else { None }
}

/// Rows a loop walks: the original runs its row pointer, one pitch at a
/// time, up to `start + (height * pitch)`, the product taken in 32 bits.
pub(crate) fn row_count(height: i32, pitch: u32) -> u64 {
    let total = u64::from((height.cast_unsigned()).wrapping_mul(pitch));
    if total == 0 { 0 } else { total.div_ceil(u64::from(pitch)) }
}

/// Pixels per row: right − left as an unsigned 32-bit count.
pub(crate) fn row_width(rect: &Rect) -> u64 {
    u64::from(rect.right.wrapping_sub(rect.left).cast_unsigned())
}

/// Where row `r` of a walk starts: `base + r * step`, wrapping like the
/// original's 64-bit pointer increments.
#[inline]
pub(crate) fn row_at(base: i64, r: i64, step: i64) -> i64 {
    base.wrapping_add(r.wrapping_mul(step))
}

/// The destination rectangle of a clip variant: `pt` and the size of
/// `rect`.
fn dest_rect(rect: &Rect, pt: (i32, i32)) -> Rect {
    Rect::new(
        pt.0,
        pt.1,
        rect.right.wrapping_add(pt.0).wrapping_sub(rect.left),
        rect.bottom.wrapping_add(pt.1).wrapping_sub(rect.top),
    )
}

/// One pixel of the `AlphaBlt` family: each channel of `src` mixed into
/// `dst` by `alpha` through blendTable5Bit[src][dst][alpha]. `src` is a
/// pixel or, for `AlphaBltConstSource`, the whole color argument; its red
/// index is `src >> 10` (555) or `src >> 11` (565) without a mask, like the
/// destination's 555 red index `(dst >> 5) & 0x7e0`.
#[inline]
pub(crate) fn blend_pixel(t: &AlphaTables, layout: Layout, src: u32, dst: u16, alpha: u64) -> u16 {
    let (s, d) = (u64::from(src), u64::from(dst));
    let base = BLEND_5BIT as u64;
    match layout {
        Layout::Rgb555 => {
            let r = u32::from(t.byte(base + ((s >> 10) << 10) + ((d >> 5) & 0x7e0) + alpha));
            let g = u32::from(t.byte(base + ((s >> 5) & 0x1f) * 1024 + ((d >> 5) & 0x1f) * 32 + alpha));
            let b = u32::from(t.byte(base + (s & 0x1f) * 1024 + (d & 0x1f) * 32 + alpha));
            (r << 10 | g << 5 | b).trunc::<u16>()
        }
        Layout::Rgb565 => {
            let r = u32::from(t.byte(base + ((s >> 11) << 10) + ((d >> 6) & 0x3e0) + alpha));
            let g = u32::from(t.byte(base + ((s >> 6) & 0x1f) * 1024 + ((d >> 6) & 0x1f) * 32 + alpha));
            let b = u32::from(t.byte(base + (s & 0x1f) * 1024 + (d & 0x1f) * 32 + alpha));
            (r << 11 | g << 6 | b).trunc::<u16>()
        }
    }
}

/// One pixel of the `ShadeBlt` family: each channel scaled by shade `level`
/// through shadeTable5Bit[channel][level]. The 555 red index keeps bit 15
/// (`(dst >> 5) & 0x7e0`), reaching shadeAlphaModificationTable when set.
/// The 565 green loses its lowest bit.
#[inline]
fn shade_pixel(t: &AlphaTables, layout: Layout, dst: u16, level: u64) -> u16 {
    let d = u64::from(dst);
    let base = SHADE_5BIT as u64;
    match layout {
        Layout::Rgb555 => {
            let r = u32::from(t.byte(base + level + ((d >> 5) & 0x7e0)));
            let g = u32::from(t.byte(base + ((d >> 5) & 0x1f) * 32 + level));
            let b = u32::from(t.byte(base + (d & 0x1f) * 32 + level));
            (r << 10 | g << 5 | b).trunc::<u16>()
        }
        Layout::Rgb565 => {
            let r = u32::from(t.byte(base + level + ((d >> 6) & 0x3e0)));
            let g = u32::from(t.byte(base + ((d >> 6) & 0x1f) * 32 + level));
            let b = u32::from(t.byte(base + (d & 0x1f) * 32 + level));
            (r << 11 | g << 6 | b).trunc::<u16>()
        }
    }
}

/// shadeAlphaModificationTable[mask][alpha]: the shade level of a mask
/// value under an extra alpha.
#[inline]
fn modified_level(t: &AlphaTables, mask: u8, alpha_index: u64) -> u64 {
    u64::from(t.byte(SHADE_ALPHA_MOD as u64 + u64::from(mask) * 32 + alpha_index))
}

/// The alpha index of `ShadeBlt`*`WithAdditionalAlpha`: `alpha * 31`
/// truncated, its low 32 bits capped at 31 (unsigned).
fn shade_alpha_index(alpha: f32) -> u64 {
    u64::from((cvtt_i64(alpha * 31.0).trunc::<u32>()).min(31))
}

// ---------------------------------------------------------------------------
// AlphaBlt
// ---------------------------------------------------------------------------

/// AlphaBlt(src, dst, alpha, srcRect, dstPoint, clip): see
/// [`alpha_blt_no_clip`].
pub fn alpha_blt(
    src: &dyn BufferInterface,
    dst: &dyn BufferInterface,
    alpha: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
    clip: Option<&Rect>,
) -> bool {
    let mut s = *rect;
    let mut d = dest_rect(rect, pt);
    if !generic_buffer_clip(dst, &mut s, &mut d, clip) {
        return false;
    }
    alpha_blt_no_clip(src, dst, alpha, &s, (d.left, d.top))
}

/// AlphaBltNoClip(src, dst, alpha, srcRect, dstPoint): blends `rect` of
/// `src` into `dst` at `pt`, each pixel by the byte of the 8-bit `alpha`
/// buffer at the same position as the source pixel (levels 0..=31).
/// Source pixels equal to the source's transparent color are skipped.
pub fn alpha_blt_no_clip(
    src: &dyn BufferInterface,
    dst: &dyn BufferInterface,
    alpha: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
) -> bool {
    if !src.lock(LOCK_BLIT) {
        return false;
    }
    if !dst.lock(LOCK_BLIT) {
        src.unlock(LOCK_BLIT);
        return false;
    }
    if !alpha.lock(LOCK_BLIT) {
        dst.unlock(LOCK_BLIT);
        src.unlock(LOCK_BLIT);
        return false;
    }
    if dst.get_color_type().bits_per_pixel == 16 {
        let key = src_key(src);
        if let Some(layout) = layout_of(dst.get_color_type().color_type) {
            let (s, d, a) = (Surf::of(src), Surf::of(dst), Surf::of(alpha));
            let (sp, dp, ap) = (pitch16(src), pitch16(dst), alpha.get_color_surface_stride().cast_unsigned());
            let s0 = offset16(rect.left, rect.top, sp);
            let d0 = offset16(pt.0, pt.1, dp);
            let a0 = offset8(rect.left, rect.top, ap);
            let w = row_width(rect);
            let rows = row_count(rect.bottom.wrapping_sub(rect.top), sp);
            with_tables(|t| {
                for_rows_in(&d, d0, 2 * i64::from(dp), rows, w, 2, |r, x0, x1| {
                    let s_row = row_at(s0, r, 2 * i64::from(sp));
                    let d_row = row_at(d0, r, 2 * i64::from(dp));
                    let a_row = row_at(a0, r, i64::from(ap));
                    for x in x0..x1 {
                        let sv = s.get16(s_row.wrapping_add(2 * x));
                        if key == Some(sv) {
                            continue;
                        }
                        let dv = d.get16(d_row + 2 * x);
                        let al = u64::from(a.get8(a_row.wrapping_add(x)));
                        d.put16(d_row + 2 * x, blend_pixel(t, layout, u32::from(sv), dv, al));
                    }
                });
            });
        }
    }
    alpha.unlock(LOCK_BLIT);
    dst.unlock(LOCK_BLIT);
    src.unlock(LOCK_BLIT);
    true
}

// ---------------------------------------------------------------------------
// AlphaBltConstAlpha
// ---------------------------------------------------------------------------

/// AlphaBltConstAlpha(src, dst, alpha, srcRect, dstPoint, clip): see
/// [`alpha_blt_const_alpha_no_clip`].
pub fn alpha_blt_const_alpha(
    src: &dyn BufferInterface,
    dst: &dyn BufferInterface,
    alpha: f32,
    rect: &Rect,
    pt: (i32, i32),
    clip: Option<&Rect>,
) -> bool {
    let mut s = *rect;
    let mut d = dest_rect(rect, pt);
    if !generic_buffer_clip(dst, &mut s, &mut d, clip) {
        return false;
    }
    alpha_blt_const_alpha_no_clip(src, dst, alpha, &s, (d.left, d.top))
}

/// AlphaBltConstAlphaNoClip(src, dst, alpha, srcRect, dstPoint): blends
/// with one alpha for the whole rectangle, level `alpha * 32` truncated (so
/// 1.0 is level 32, one past the table's last level). Transparent source
/// pixels are skipped.
pub fn alpha_blt_const_alpha_no_clip(
    src: &dyn BufferInterface,
    dst: &dyn BufferInterface,
    alpha: f32,
    rect: &Rect,
    pt: (i32, i32),
) -> bool {
    if !src.lock(LOCK_BLIT) {
        return false;
    }
    if !dst.lock(LOCK_BLIT) {
        src.unlock(LOCK_BLIT);
        return false;
    }
    if dst.get_color_type().bits_per_pixel == 16 {
        let level = u64::from(cvtt_i64(alpha * 32.0).trunc::<u32>());
        let key = src_key(src);
        if let Some(layout) = layout_of(dst.get_color_type().color_type) {
            let (s, d) = (Surf::of(src), Surf::of(dst));
            let (sp, dp) = (pitch16(src), pitch16(dst));
            let s0 = offset16(rect.left, rect.top, sp);
            let d0 = offset16(pt.0, pt.1, dp);
            let w = row_width(rect);
            let rows = row_count(rect.bottom.wrapping_sub(rect.top), sp);
            with_tables(|t| {
                for_rows_in(&d, d0, 2 * i64::from(dp), rows, w, 2, |r, x0, x1| {
                    let s_row = row_at(s0, r, 2 * i64::from(sp));
                    let d_row = row_at(d0, r, 2 * i64::from(dp));
                    for x in x0..x1 {
                        let sv = s.get16(s_row.wrapping_add(2 * x));
                        if key == Some(sv) {
                            continue;
                        }
                        let dv = d.get16(d_row + 2 * x);
                        d.put16(d_row + 2 * x, blend_pixel(t, layout, u32::from(sv), dv, level));
                    }
                });
            });
        }
    }
    dst.unlock(LOCK_BLIT);
    src.unlock(LOCK_BLIT);
    true
}

// ---------------------------------------------------------------------------
// AlphaBltConstSource
// ---------------------------------------------------------------------------

/// AlphaBltConstSource(color, dst, alpha, srcRect, dstPoint, clip): see
/// [`alpha_blt_const_source_no_clip`].
pub fn alpha_blt_const_source(
    color: u32,
    dst: &dyn BufferInterface,
    alpha: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
    clip: Option<&Rect>,
) -> bool {
    let mut s = *rect;
    let mut d = dest_rect(rect, pt);
    if !generic_buffer_clip(dst, &mut s, &mut d, clip) {
        return false;
    }
    alpha_blt_const_source_no_clip(color, dst, alpha, &s, (d.left, d.top))
}

/// AlphaBltConstSourceNoClip(color, dst, alpha, srcRect, dstPoint): blends
/// the native `color` into `dst` at `pt` through the levels of `rect` in
/// the 8-bit `alpha` buffer. The color's red index is not masked (bits
/// above the pixel reach further into the tables).
pub fn alpha_blt_const_source_no_clip(
    color: u32,
    dst: &dyn BufferInterface,
    alpha: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
) -> bool {
    if !dst.lock(LOCK_BLIT) {
        return false;
    }
    if !alpha.lock(LOCK_BLIT) {
        dst.unlock(LOCK_BLIT);
        return false;
    }
    if dst.get_color_type().bits_per_pixel == 16
        && let Some(layout) = layout_of(dst.get_color_type().color_type)
    {
        let (d, a) = (Surf::of(dst), Surf::of(alpha));
        let (dp, ap) = (pitch16(dst), alpha.get_color_surface_stride().cast_unsigned());
        let d0 = offset16(pt.0, pt.1, dp);
        let a0 = offset8(rect.left, rect.top, ap);
        let w = row_width(rect);
        let rows = row_count(rect.bottom.wrapping_sub(rect.top), dp);
        with_tables(|t| {
            for_rows_in(&d, d0, 2 * i64::from(dp), rows, w, 2, |r, x0, x1| {
                let d_row = row_at(d0, r, 2 * i64::from(dp));
                let a_row = row_at(a0, r, i64::from(ap));
                for x in x0..x1 {
                    let dv = d.get16(d_row + 2 * x);
                    let al = u64::from(a.get8(a_row.wrapping_add(x)));
                    d.put16(d_row + 2 * x, blend_pixel(t, layout, color, dv, al));
                }
            });
        });
    }
    alpha.unlock(LOCK_BLIT);
    dst.unlock(LOCK_BLIT);
    true
}

// ---------------------------------------------------------------------------
// ShadeBltConstAlpha, ShadowBlitConstAlpha, BrightBlitConstAlpha
// ---------------------------------------------------------------------------

/// ShadeBltConstAlpha(dst, mask, srcRect, dstPoint, table, clip): see
/// [`shade_blt_const_alpha_no_clip`].
pub fn shade_blt_const_alpha(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
    table: ShadeTable<'_>,
    clip: Option<&Rect>,
) -> bool {
    let mut s = *rect;
    let mut d = dest_rect(rect, pt);
    if !generic_buffer_clip(dst, &mut s, &mut d, clip) {
        return false;
    }
    shade_blt_const_alpha_no_clip(dst, mask, &s, (d.left, d.top), table)
}

/// ShadeBltConstAlphaNoClip(dst, mask, srcRect, dstPoint, table): every
/// pixel of `dst` at `pt` whose byte in `rect` of the 8-bit `mask` is not
/// 0 is replaced by `table[pixel]`. Works on any 16-bit destination.
pub fn shade_blt_const_alpha_no_clip(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
    table: ShadeTable<'_>,
) -> bool {
    if !dst.lock(LOCK_BLIT) {
        return false;
    }
    if !mask.lock(LOCK_BLIT) {
        dst.unlock(LOCK_BLIT);
        return false;
    }
    if dst.get_color_type().bits_per_pixel == 16 {
        let (d, m) = (Surf::of(dst), Surf::of(mask));
        let (dp, mp) = (pitch16(dst), mask.get_color_surface_stride().cast_unsigned());
        let d0 = offset16(pt.0, pt.1, dp);
        let m0 = offset8(rect.left, rect.top, mp);
        let w = row_width(rect);
        let rows = row_count(rect.bottom.wrapping_sub(rect.top), dp);
        with_tables(|t| {
            for_rows_in(&d, d0, 2 * i64::from(dp), rows, w, 2, |r, x0, x1| {
                let d_row = row_at(d0, r, 2 * i64::from(dp));
                let row = row_at(m0, r, i64::from(mp));
                for x in x0..x1 {
                    if m.get8(row.wrapping_add(x)) != 0 {
                        let dv = d.get16(d_row + 2 * x);
                        d.put16(d_row + 2 * x, table.lookup(t, dv));
                    }
                }
            });
        });
    }
    mask.unlock(LOCK_BLIT);
    dst.unlock(LOCK_BLIT);
    true
}

/// Shadow blit with constant alpha: [`shade_blt_const_alpha`] using defaultShadowTable (half intensity where the mask is set).
pub fn shadow_blit_const_alpha(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
    clip: Option<&Rect>,
) -> bool {
    shade_blt_const_alpha(dst, mask, rect, pt, ShadeTable::DefaultShadow, clip)
}

/// Unclipped version of [`shadow_blit_const_alpha`].
pub fn shadow_blit_const_alpha_no_clip(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
) -> bool {
    shade_blt_const_alpha_no_clip(dst, mask, rect, pt, ShadeTable::DefaultShadow)
}

/// Bright blit with constant alpha: [`shade_blt_const_alpha`] using defaultBrightTable (double intensity where the mask is set).
pub fn bright_blit_const_alpha(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
    clip: Option<&Rect>,
) -> bool {
    shade_blt_const_alpha(dst, mask, rect, pt, ShadeTable::DefaultBright, clip)
}

/// Unclipped version of [`bright_blit_const_alpha`].
pub fn bright_blit_const_alpha_no_clip(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
) -> bool {
    shade_blt_const_alpha_no_clip(dst, mask, rect, pt, ShadeTable::DefaultBright)
}

// ---------------------------------------------------------------------------
// ShadeBlt, ShadeBltWithAdditionalAlpha
// ---------------------------------------------------------------------------

/// ShadeBlt(dst, mask, srcRect, dstPoint, clip): see
/// [`shade_blt_no_clip`].
pub fn shade_blt(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
    clip: Option<&Rect>,
) -> bool {
    let mut s = *rect;
    let mut d = dest_rect(rect, pt);
    if !generic_buffer_clip(dst, &mut s, &mut d, clip) {
        return false;
    }
    shade_blt_no_clip(dst, mask, &s, (d.left, d.top))
}

/// ShadeBltNoClip(dst, mask, srcRect, dstPoint): every pixel of `dst` at
/// `pt` is scaled by the shade level in `rect` of the 8-bit `mask`
/// (15 leaves it alone; 0 is ×0.25, 31 is ×4, saturated).
pub fn shade_blt_no_clip(dst: &dyn BufferInterface, mask: &dyn BufferInterface, rect: &Rect, pt: (i32, i32)) -> bool {
    shade_rect(dst, mask, rect, pt, None)
}

/// ShadeBltWithAdditionalAlpha(dst, mask, alpha, srcRect, dstPoint, clip):
/// see [`shade_blt_with_additional_alpha_no_clip`].
pub fn shade_blt_with_additional_alpha(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    alpha: f32,
    rect: &Rect,
    pt: (i32, i32),
    clip: Option<&Rect>,
) -> bool {
    let mut s = *rect;
    let mut d = dest_rect(rect, pt);
    if !generic_buffer_clip(dst, &mut s, &mut d, clip) {
        return false;
    }
    shade_blt_with_additional_alpha_no_clip(dst, mask, alpha, &s, (d.left, d.top))
}

/// ShadeBltWithAdditionalAlphaNoClip(dst, mask, alpha, srcRect,
/// dstPoint): [`shade_blt_no_clip`] with each mask level first pulled
/// towards 15 by `alpha` (shadeAlphaModificationTable, alpha × 31 levels).
pub fn shade_blt_with_additional_alpha_no_clip(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    alpha: f32,
    rect: &Rect,
    pt: (i32, i32),
) -> bool {
    shade_rect(dst, mask, rect, pt, Some(alpha))
}

/// The loop of `ShadeBltNoClip` (`alpha` None) and
/// `ShadeBltWithAdditionalAlphaNoClip`.
fn shade_rect(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
    alpha: Option<f32>,
) -> bool {
    if !dst.lock(LOCK_BLIT) {
        return false;
    }
    if !mask.lock(LOCK_BLIT) {
        dst.unlock(LOCK_BLIT);
        return false;
    }
    if dst.get_color_type().bits_per_pixel == 16 {
        let alpha_index = alpha.map(shade_alpha_index);
        if let Some(layout) = layout_of(dst.get_color_type().color_type) {
            let (d, m) = (Surf::of(dst), Surf::of(mask));
            let (dp, mp) = (pitch16(dst), mask.get_color_surface_stride().cast_unsigned());
            let d0 = offset16(pt.0, pt.1, dp);
            let m0 = offset8(rect.left, rect.top, mp);
            let w = row_width(rect);
            let rows = row_count(rect.bottom.wrapping_sub(rect.top), dp);
            with_tables(|t| {
                for_rows_in(&d, d0, 2 * i64::from(dp), rows, w, 2, |r, x0, x1| {
                    let d_row = row_at(d0, r, 2 * i64::from(dp));
                    let row = row_at(m0, r, i64::from(mp));
                    for x in x0..x1 {
                        let mv = m.get8(row.wrapping_add(x));
                        let level = match alpha_index {
                            None => u64::from(mv),
                            Some(ai) => modified_level(t, mv, ai),
                        };
                        if level != 15 {
                            let dv = d.get16(d_row + 2 * x);
                            d.put16(d_row + 2 * x, shade_pixel(t, layout, dv, level));
                        }
                    }
                });
            });
        }
    }
    mask.unlock(LOCK_BLIT);
    dst.unlock(LOCK_BLIT);
    true
}

// ---------------------------------------------------------------------------
// ShadeBltStretch, ShadeBltStretchWithAdditionalAlpha
// ---------------------------------------------------------------------------

/// ShadeBltStretch(dst, mask, maskRect, dstRect, clip): clips with
/// [`generic_buffer_clip_stretch`], makes the destination size even
/// (dropping the last column/row) and calls
/// [`shade_blt_stretch_no_clip`].
pub fn shade_blt_stretch(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    mask_rect: &Rect,
    dst_rect: &Rect,
    clip: Option<&Rect>,
) -> bool {
    let mut s = *mask_rect;
    let mut d = *dst_rect;
    if !generic_buffer_clip_stretch(dst, &mut s, &mut d, clip) {
        return false;
    }
    make_even(&mut d);
    shade_blt_stretch_no_clip(dst, mask, &s, &d)
}

/// 2× version of [`shade_blt_no_clip`], with one mask byte per 2×2 destination block. Only runs when the destination is exactly twice as wide as the mask rectangle.
/// The walk has these quirks: a mask value of 15 (no change) advances the destination by one pixel instead of two. On 555 destinations each block is two pixels and one mask byte, the row end advances two rows, and the next row pair starts at the previous row's end plus `2 * (pitch - width)` pixels, i.e. `width` pixels before the pair's start, so the pairs after the first run from `left - width` to `left + width`. The walk only stops at a row end that leaves it `height` rows or more past its start. For a rectangle no wider than a buffer row this takes `height / 2 + 1` pairs, so every 555 walk shades one row pair more than the rectangle holds: one row past it for an odd height, two for an even one (past the bottom of the buffer when the rectangle reaches it).
/// On 565 destinations a shaded block advances three pixels and two mask bytes, a skipped one advances two pixels and two mask bytes, and the row end advances one row. The position, moving `2 * (pitch - width)` pixels per row end, soon runs past the destination.
/// Blocks and mask bytes outside the surfaces are read as 0 and not stored, and the walk goes on. Runs of blocks that can store nothing inside the destination are stepped over at once, and the walk ends early once nothing it would still do can reach the destination.
pub fn shade_blt_stretch_no_clip(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    mask_rect: &Rect,
    dst_rect: &Rect,
) -> bool {
    shade_stretch(dst, mask, mask_rect, dst_rect, None)
}

/// ShadeBltStretchWithAdditionalAlpha(dst, mask, alpha, maskRect, dstRect,
/// clip): clipped like [`shade_blt_stretch`].
pub fn shade_blt_stretch_with_additional_alpha(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    alpha: f32,
    mask_rect: &Rect,
    dst_rect: &Rect,
    clip: Option<&Rect>,
) -> bool {
    let mut s = *mask_rect;
    let mut d = *dst_rect;
    if !generic_buffer_clip_stretch(dst, &mut s, &mut d, clip) {
        return false;
    }
    make_even(&mut d);
    shade_blt_stretch_with_additional_alpha_no_clip(dst, mask, alpha, &s, &d)
}

/// ShadeBltStretchWithAdditionalAlphaNoClip(dst, mask, alpha, maskRect,
/// dstRect): [`shade_blt_stretch_no_clip`] with the mask levels pulled
/// towards 15 by `alpha` (the level is looked up once per block).
pub fn shade_blt_stretch_with_additional_alpha_no_clip(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    alpha: f32,
    mask_rect: &Rect,
    dst_rect: &Rect,
) -> bool {
    shade_stretch(dst, mask, mask_rect, dst_rect, Some(alpha))
}

/// Drops the last column/row of an odd-sized rectangle (the clip variants
/// of the stretch blits test the low bit of the size).
fn make_even(r: &mut Rect) {
    if r.right.wrapping_sub(r.left) & 1 != 0 {
        r.right = r.right.wrapping_sub(1);
    }
    if r.bottom.wrapping_sub(r.top) & 1 != 0 {
        r.bottom = r.bottom.wrapping_sub(1);
    }
}

fn shade_stretch(
    dst: &dyn BufferInterface,
    mask: &dyn BufferInterface,
    mask_rect: &Rect,
    dst_rect: &Rect,
    alpha: Option<f32>,
) -> bool {
    if !dst.lock(LOCK_BLIT) {
        return false;
    }
    if !mask.lock(LOCK_BLIT) {
        dst.unlock(LOCK_BLIT);
        return false;
    }
    if dst.get_color_type().bits_per_pixel == 16 {
        let dst_w = dst_rect.right.wrapping_sub(dst_rect.left);
        let mask_w = mask_rect.right.wrapping_sub(mask_rect.left);
        let mask_stride = mask.get_color_surface_stride().cast_unsigned();
        let dst_stride = dst.get_color_surface_stride().cast_unsigned();
        let alpha_index = alpha.map(shade_alpha_index);
        if dst_w == mask_w.wrapping_mul(2) {
            let walk = StretchWalk {
                pitch: dst_stride >> 1,
                dst_stride,
                mask_skip: i64::from(mask_stride.wrapping_sub(mask_w.cast_unsigned()).cast_signed()),
                // 2 * (pitch - width), in pixels.
                dst_skip: i64::from(
                    ((dst_stride >> 1).wrapping_sub(dst_w.cast_unsigned())).wrapping_mul(2).cast_signed(),
                ),
            };
            let pitch = walk.pitch;
            let start = offset16(dst_rect.left, dst_rect.top, pitch);
            let total = (dst_rect.bottom.wrapping_sub(dst_rect.top).cast_unsigned()).wrapping_mul(pitch);
            let mask_start = offset8(mask_rect.left, mask_rect.top, mask_stride);
            let layout = layout_of(dst.get_color_type().color_type);
            if let Some(layout) = layout
                && total != 0
            {
                let (d, m) = (Surf::of(dst), Surf::of(mask));
                let end = start + 2 * i64::from(total);
                let row_end = start + 2 * i64::from(dst_w.cast_unsigned());
                with_tables(|t| walk.run(t, layout, d, m, start, row_end, end, mask_start, alpha_index));
            }
        }
    }
    mask.unlock(LOCK_BLIT);
    dst.unlock(LOCK_BLIT);
    true
}

/// The pointer walk of `ShadeBltStretch`*`NoClip`, in byte offsets.
struct StretchWalk {
    pitch: u32,
    dst_stride: u32,
    mask_skip: i64,
    dst_skip: i64,
}

impl StretchWalk {
    #[allow(clippy::too_many_arguments)]
    fn run(
        &self,
        t: &AlphaTables,
        layout: Layout,
        d: Surf,
        m: Surf,
        mut pos: i64,
        mut row_end: i64,
        end: i64,
        mut mpos: i64,
        alpha_index: Option<u64>,
    ) {
        // One row down from a pixel: 2 + 2 * (pitch - 1), the count taken
        // in 32 bits.
        let down = 2 + 2 * i64::from(self.pitch.wrapping_sub(1));
        let (row_step, mask_step, extra) = match layout {
            Layout::Rgb555 => (2 * i64::from(self.dst_stride & !1), 1, 0),
            Layout::Rgb565 => (2 * i64::from(self.pitch), 2, 2),
        };
        let level = |mv: u8| -> u64 {
            match alpha_index {
                None => u64::from(mv),
                Some(ai) => modified_level(t, mv, ai),
            }
        };
        // Blocks whose mask byte lies outside the mask all read 0: they
        // take the same level and advance alike.
        let out_level = level(0);
        let out_advance = if out_level == 15 { 2 } else { 4 } + extra;
        // Bounds the walk where the original would run for ages (or, more
        // likely, fault) far outside the buffers.
        let mut budget: u64 = 1 << 32;
        while budget != 0 {
            budget -= 1;
            if pos >= row_end {
                // Everything the walk still touches lies at or above where
                // this row end puts it, since the row ends only move on.
                let floor = row_end + 2 * self.dst_skip;
                mpos += self.mask_skip;
                pos += 2 * self.dst_skip;
                row_end += row_step;
                if pos >= end || (row_step > 0 && floor >= d.len()) {
                    return;
                }
                continue;
            }
            if mpos < 0 || mpos >= m.len() {
                // A block stores nothing inside the destination when its
                // level leaves the pixels alone or all four of them (pos,
                // pos + 2, and the two one row down) lie outside it.
                let below = pos + down + 4 <= 0;
                if out_level == 15 || below || pos >= d.len() {
                    let mut k = (row_end - pos + out_advance - 1) / out_advance;
                    if mpos < 0 {
                        k = k.min((-mpos + mask_step - 1) / mask_step);
                    }
                    if out_level != 15 && below {
                        k = k.min(-(pos + down + 4) / out_advance + 1);
                    }
                    pos += k * out_advance;
                    mpos += k * mask_step;
                    continue;
                }
            }
            let first = level(m.get8(mpos));
            if first == 15 {
                pos += 2;
            } else {
                // ShadeBltStretch re-reads the mask byte for each of the
                // four pixels; the WithAdditionalAlpha variant looks the
                // level up once.
                let again = || if alpha_index.is_some() { first } else { u64::from(m.get8(mpos)) };
                let px = |off: i64, lv: u64| {
                    let v = d.get16(off);
                    d.put16(off, shade_pixel(t, layout, v, lv));
                };
                px(pos, first);
                px(pos + 2, again());
                px(pos + down, again());
                px(pos + down + 2, again());
                pos += 4;
            }
            pos += extra;
            mpos += mask_step;
        }
    }
}

// ---------------------------------------------------------------------------
// AlphaBltSelfAlpha
// ---------------------------------------------------------------------------

/// AlphaBltSelfAlpha(src, dst, srcRect, dstPoint, clip): see
/// [`alpha_blt_self_alpha_no_clip`].
pub fn alpha_blt_self_alpha(
    src: &dyn BufferInterface,
    dst: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
    clip: Option<&Rect>,
) -> bool {
    let mut s = *rect;
    let mut d = dest_rect(rect, pt);
    if !generic_buffer_clip(dst, &mut s, &mut d, clip) {
        return false;
    }
    alpha_blt_self_alpha_no_clip(src, dst, &s, (d.left, d.top))
}

/// AlphaBltSelfAlphaNoClip(src, dst, srcRect, dstPoint): blends each
/// source pixel by its own blue channel (`src & 0x1f`) as the alpha level.
/// Transparent source pixels are skipped.
pub fn alpha_blt_self_alpha_no_clip(
    src: &dyn BufferInterface,
    dst: &dyn BufferInterface,
    rect: &Rect,
    pt: (i32, i32),
) -> bool {
    if !src.lock(LOCK_BLIT) {
        return false;
    }
    if !dst.lock(LOCK_BLIT) {
        src.unlock(LOCK_BLIT);
        return false;
    }
    if dst.get_color_type().bits_per_pixel == 16 {
        let key = src_key(src);
        if let Some(layout) = layout_of(dst.get_color_type().color_type) {
            let (s, d) = (Surf::of(src), Surf::of(dst));
            let (sp, dp) = (pitch16(src), pitch16(dst));
            let s0 = offset16(rect.left, rect.top, sp);
            let d0 = offset16(pt.0, pt.1, dp);
            let w = row_width(rect);
            let rows = row_count(rect.bottom.wrapping_sub(rect.top), sp);
            with_tables(|t| {
                for_rows_in(&d, d0, 2 * i64::from(dp), rows, w, 2, |r, x0, x1| {
                    let s_row = row_at(s0, r, 2 * i64::from(sp));
                    let d_row = row_at(d0, r, 2 * i64::from(dp));
                    for x in x0..x1 {
                        let sv = s.get16(s_row.wrapping_add(2 * x));
                        if key == Some(sv) {
                            continue;
                        }
                        let dv = d.get16(d_row + 2 * x);
                        d.put16(d_row + 2 * x, blend_pixel(t, layout, u32::from(sv), dv, u64::from(sv & 0x1f)));
                    }
                });
            });
        }
    }
    dst.unlock(LOCK_BLIT);
    src.unlock(LOCK_BLIT);
    true
}

// ---------------------------------------------------------------------------
// AlphaBltHalfAlphaVariableSource1ConstSource2
// ---------------------------------------------------------------------------

/// AlphaBltHalfAlphaVariableSource1ConstSource2(src, dst, color, srcRect,
/// dstPoint, clip): see
/// [`alpha_blt_half_alpha_variable_source1_const_source2_no_clip`].
pub fn alpha_blt_half_alpha_variable_source1_const_source2(
    src: &dyn BufferInterface,
    dst: &dyn BufferInterface,
    color: u32,
    rect: &Rect,
    pt: (i32, i32),
    clip: Option<&Rect>,
) -> bool {
    let mut s = *rect;
    let mut d = dest_rect(rect, pt);
    if !generic_buffer_clip(dst, &mut s, &mut d, clip) {
        return false;
    }
    alpha_blt_half_alpha_variable_source1_const_source2_no_clip(src, dst, color, &s, (d.left, d.top))
}

/// AlphaBltHalfAlphaVariableSource1ConstSource2NoClip(src, dst, color,
/// srcRect, dstPoint): what the shipped code does is clear the destination
/// pixels to 0 — the whole rectangle when the source has no transparent
/// color, else where the source pixel is not the key. `color` is not used
/// (the clip variant does not even pass it on).
pub fn alpha_blt_half_alpha_variable_source1_const_source2_no_clip(
    src: &dyn BufferInterface,
    dst: &dyn BufferInterface,
    _color: u32,
    rect: &Rect,
    pt: (i32, i32),
) -> bool {
    if !src.lock(LOCK_BLIT) {
        return false;
    }
    if !dst.lock(LOCK_BLIT) {
        src.unlock(LOCK_BLIT);
        return false;
    }
    if dst.get_color_type().bits_per_pixel == 16 {
        let key = src_key(src);
        if layout_of(dst.get_color_type().color_type).is_some() {
            let (s, d) = (Surf::of(src), Surf::of(dst));
            let (sp, dp) = (pitch16(src), pitch16(dst));
            let s0 = offset16(rect.left, rect.top, sp);
            let d0 = offset16(pt.0, pt.1, dp);
            let w = row_width(rect);
            let rows = row_count(rect.bottom.wrapping_sub(rect.top), sp);
            for_rows_in(&d, d0, 2 * i64::from(dp), rows, w, 2, |r, x0, x1| {
                let s_row = row_at(s0, r, 2 * i64::from(sp));
                let d_row = row_at(d0, r, 2 * i64::from(dp));
                match key {
                    Some(key) => {
                        for x in x0..x1 {
                            if s.get16(s_row.wrapping_add(2 * x)) != key {
                                d.put16(d_row + 2 * x, 0);
                            }
                        }
                    }
                    None => d.zero(d_row, 2 * w.cast_signed()),
                }
            });
        }
    }
    dst.unlock(LOCK_BLIT);
    src.unlock(LOCK_BLIT);
    true
}
