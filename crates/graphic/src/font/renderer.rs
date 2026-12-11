//! Draws cached glyphs into a buffer in software.

use std::sync::OnceLock;

use framework::Object;
use framework::math::Rect;

use super::{FontInterface, FontRenderer, FontSurface, GlyphInfo, rendering_mode};
use crate::buffer::{BufferInterface, LOCK_WRITE};
use crate::color_type::ct;
use framework::cast::*;

/// Lock flags (write access plus `0x80`) passed when drawing begins and ends.
pub const FONT_LOCK_FLAGS: u32 = LOCK_WRITE | 0x80;

/// fontBlendTable5Bit[fg][bg][alpha] built by `PrepAlpha`: the vector code
/// computes `bg * (1 - k/32) + fg * k/32` in single precision and
/// truncates; every term is exact, so this is floor((bg*(32-k) + fg*k)/32).
/// An alpha of 31 (coverage 248..255) never reaches the full foreground.
pub fn font_blend_table() -> &'static [u8; 32 * 32 * 32] {
    static TABLE: OnceLock<Box<[u8; 32 * 32 * 32]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        // The 32 KiB table is built once and moved straight into the heap.
        #[allow(clippy::large_stack_arrays)]
        let mut t = Box::new([0u8; 32 * 32 * 32]);
        for fg in 0..32u32 {
            for bg in 0..32u32 {
                for k in 0..32u32 {
                    let a = k.to_f32_lossy() * 0.03125f32;
                    let v = (1.0f32 - a) * bg.to_f32_lossy() + a * fg.to_f32_lossy();
                    t[(fg * 1024 + bg * 32 + k) as usize] = (v.trunc_sat::<i32>()).trunc::<u8>();
                }
            }
        }
        t
    })
}

/// BufferFontRenderer.
pub struct BufferFontRenderer {}

impl BufferFontRenderer {
    /// `cFontCOMDirector::CreateBufferFontRenderer` / the constructor
    /// (`PrepAlpha` runs once, mbAlphaInitialized).
    pub fn new() -> std::rc::Rc<BufferFontRenderer> {
        font_blend_table();
        std::rc::Rc::new(BufferFontRenderer {})
    }

    /// `DrawChar`: one glyph, `src` the source rectangle inside it, clipped
    /// to `clip` and the buffer, into 16-bit (2-byte pixels) or 24 / 32-bit
    /// (4-byte pixels) buffers; other depths are left alone.
    ///
    /// - Mode 1: coverage >= 128 stores `colors[0]` (its low 16 bits in a
    ///   16-bit buffer).
    /// - Mode 2: coverage c != 0 stores `colors[c]` (low 16 bits in a
    ///   16-bit buffer), whatever the buffer's color type. The original's
    ///   palette has 128 entries but is indexed with the whole coverage
    ///   byte, so c >= 128 reads the heap past it; entries past `colors`
    ///   read as 0 here (what the test harness gives with a zeroed tail).
    /// - Mode 3: the coverage's top 5 bits blend through fontBlendTable5Bit
    ///   per channel in RGB555 / ARGB1555, RGB565 and ARGB4444 (alpha
    ///   forced to 0xF), 256-level ARGB math in 24 and 32 bits; other 16-bit
    ///   color types are left alone.
    ///
    /// 24 bits per pixel takes the 32-bit path as is: 4-byte pixels with a
    /// pitch of stride / 4 over rows of 3-byte pixels, so a row's right part
    /// lands in the next row and, on the last row, past the surface, which
    /// the original writes anyway (heap corruption); here the writes stop
    /// at the surface's end.
    #[allow(clippy::too_many_arguments)]
    fn draw_char(
        &self,
        buffer: &dyn BufferInterface,
        dest: &Rect,
        pixels: &[u8],
        src: &Rect,
        stride: u32,
        mode: u32,
        colors: &[u32],
        clip: Option<&Rect>,
    ) -> bool {
        let width = buffer.width().cast_signed();
        let height = buffer.height().cast_signed();
        let mut sx = src.left;
        let mut sy = src.top;
        let (mut l, mut t, mut r, mut b) = (dest.left, dest.top, dest.right, dest.bottom);
        let bits_per_pixel = buffer.get_bits_per_pixel();
        let mut color_type = ct::NATIVE;
        if mode == rendering_mode::BLENDED {
            color_type = buffer.get_color_type().color_type;
        }
        if let Some(c) = clip {
            if c.left > l {
                sx += c.left - l;
                l = c.left;
            }
            if c.top > t {
                sy += c.top - t;
                t = c.top;
            }
            if r > c.right {
                r = c.right;
            }
            if b > c.bottom {
                b = c.bottom;
            }
        }
        let l0 = l.max(0);
        let t0 = t.max(0);
        let r0 = r.min(width);
        let b0 = b.min(height);
        if b0 <= t0 || r0 <= l0 {
            return true;
        }
        let rows = (b0 - t0).wrap::<usize>();
        let cols = (r0 - l0).wrap::<usize>();
        let sx = (sx - (l >> 31 & l)).wrap::<usize>();
        let sy = (sy - (t >> 31 & t)).wrap::<usize>();
        let color = colors.first().copied().unwrap_or(0);
        let tab = font_blend_table();
        let blend = |fg: u32, bg: u32, a: usize| u32::from(tab[(fg as usize) * 1024 + (bg as usize) * 32 + a]);
        let bits = buffer.get_color_surface_bits();
        if bits.is_null() {
            return true;
        }
        let surf_stride = buffer.get_color_surface_stride().cast_unsigned();
        let src_row = |row: usize| &pixels[(sy + row) * stride as usize + sx..];
        // stride * height bytes: what the writes are kept within (see the
        // 24-bit case in the docs).
        let surface_len = surf_stride as usize * height.max(0).wrap::<usize>();
        let px_bytes = if bits_per_pixel == 16 { 1 } else { 2 };
        // `imull rows, pitch; testl; je`: nothing when the pitch in pixels is 0.
        if (rows.trunc::<u32>()).wrapping_mul(surf_stride >> px_bytes) == 0 {
            return true;
        }
        match bits_per_pixel {
            16 => {
                let pitch = (surf_stride >> 1) as usize;
                let (r5, g5, b5) = (color >> 10 & 0x1f, color >> 5 & 0x1f, color & 0x1f);
                let (r565, g565) = (color >> 11 & 0x1f, color >> 6 & 0x1f);
                let (r4, g4, b4) = (color >> 8 & 0xf, color >> 4 & 0xf, color & 0xf);
                let total = surface_len >> 1;
                for row in 0..rows {
                    let s = src_row(row);
                    let start = (t0.wrap::<usize>() + row) * pitch + l0.wrap::<usize>();
                    let n = cols.min(total.saturating_sub(start));
                    // SAFETY: `start + n` units lie inside the surface.
                    // Surface bits are allocated with at least 4-byte alignment.
                    #[allow(clippy::cast_ptr_alignment)]
                    let dp = unsafe { (bits.cast::<u16>()).add(start) };
                    // SAFETY: as above, `n` units follow `dp`; the slice is the only access to them while `d` lives.
                    let d = unsafe { std::slice::from_raw_parts_mut(dp, n) };
                    for (px, &a) in d.iter_mut().zip(&s[..n]) {
                        match mode {
                            rendering_mode::MONOCHROME => {
                                if a >= 0x80 {
                                    *px = color.trunc::<u16>();
                                }
                            }
                            rendering_mode::PALETTE => {
                                if a != 0 {
                                    *px = colors.get(a as usize).copied().unwrap_or(0).trunc::<u16>();
                                }
                            }
                            _ => {
                                if a == 0 {
                                    continue;
                                }
                                let k = (a >> 3) as usize;
                                let p = u32::from(*px);
                                match color_type {
                                    ct::RGB555 | ct::ARGB1555 => {
                                        *px = (blend(r5, p >> 10 & 0x1f, k) << 10
                                            | blend(g5, p >> 5 & 0x1f, k) << 5
                                            | blend(b5, p & 0x1f, k))
                                        .trunc::<u16>();
                                    }
                                    ct::RGB565 => {
                                        *px = (blend(r565, p >> 11 & 0x1f, k) << 11
                                            | blend(g565, p >> 6 & 0x1f, k) << 6
                                            | blend(b5, p & 0x1f, k))
                                        .trunc::<u16>();
                                    }
                                    ct::ARGB4444 => {
                                        *px = (blend(r4, p >> 8 & 0xf, k) << 8
                                            | blend(g4, p >> 4 & 0xf, k) << 4
                                            | blend(b4, p & 0xf, k)
                                            | 0xf000)
                                            .trunc::<u16>();
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            24 | 32 => {
                // This exists only in Avenue, not in the original game. The UI layer checks whether
                // the buffer is an alpha layer: text is opaque where it covers and blends its
                // coverage into the alpha byte.
                let layer = buffer.is_alpha_layer();
                let solid = if layer { 0xff00_0000 } else { 0 };
                let pitch = (surf_stride >> 2) as usize;
                let ag = color >> 8 & 0x00ff_00ff;
                let rb = color & 0x00ff_00ff;
                let total = surface_len >> 2;
                for row in 0..rows {
                    let s = src_row(row);
                    let start = (t0.wrap::<usize>() + row) * pitch + l0.wrap::<usize>();
                    let n = cols.min(total.saturating_sub(start));
                    // SAFETY: as above, 4-byte units.
                    // Surface bits are allocated with at least 4-byte alignment.
                    #[allow(clippy::cast_ptr_alignment)]
                    let dp = unsafe { (bits.cast::<u32>()).add(start) };
                    // SAFETY: as above, `n` units follow `dp`; the slice is the only access to them while `d` lives.
                    let d = unsafe { std::slice::from_raw_parts_mut(dp, n) };
                    for (px, &a) in d.iter_mut().zip(&s[..n]) {
                        match mode {
                            rendering_mode::MONOCHROME => {
                                if a >= 0x80 {
                                    *px = color | solid;
                                }
                            }
                            rendering_mode::PALETTE => {
                                if a != 0 {
                                    *px = colors.get(a as usize).copied().unwrap_or(0) | solid;
                                }
                            }
                            _ => {
                                let a = u32::from(a);
                                let inv = 256 - a;
                                let p = *px;
                                let hi = (ag.wrapping_mul(a))
                                    .wrapping_add((p >> 8 & 0x00ff_00ff).wrapping_mul(inv))
                                    .wrapping_add(0x0080_0080)
                                    & 0xff00_ff00;
                                let lo = (a
                                    .wrapping_mul(rb)
                                    .wrapping_add((p & 0x00ff_00ff).wrapping_mul(inv))
                                    .wrapping_add(0x0080_0080)
                                    >> 8)
                                    & 0x00ff_00ff;
                                *px = if layer {
                                    (lo | hi) & 0x00ff_ffff | crate::surface::layer_over_alpha(p >> 24, a) << 24
                                } else {
                                    lo | hi
                                };
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        true
    }
}

impl Object for BufferFontRenderer {
    // Exposes the font-renderer and base unknown COM interfaces through query-interface.
    framework::interfaces! { BufferFontRenderer {
        dyn FontRenderer,
        dyn Object,
    } }
    // AddRef/Release: no last-release action, the `Rc` counts.
}

impl FontRenderer for BufferFontRenderer {
    fn init(&self, _font: &dyn FontInterface) -> bool {
        true
    }
    fn shutdown(&self, _font: &dyn FontInterface) -> bool {
        true
    }
    fn draw_begin(&self, _font: &dyn FontInterface, surface: FontSurface<'_>, _mode: u32) -> bool {
        match surface {
            FontSurface::Buffer(b) => b.lock(FONT_LOCK_FLAGS),
            FontSurface::Other(_) => false,
        }
    }
    fn draw_end(&self, _font: &dyn FontInterface, surface: FontSurface<'_>, _mode: u32) -> bool {
        match surface {
            FontSurface::Buffer(b) => b.unlock(FONT_LOCK_FLAGS),
            FontSurface::Other(_) => false,
        }
    }
    /// `DrawChars`: every glyph whose character is at least 32, with the
    /// source rectangle (0, 0, width, height).
    fn draw_chars(
        &self,
        _font: &dyn FontInterface,
        surface: FontSurface<'_>,
        glyphs: &[GlyphInfo<'_>],
        mode: u32,
        colors: &[u32],
        clip: Option<&Rect>,
    ) -> bool {
        let FontSurface::Buffer(buffer) = surface else { return true };
        for g in glyphs {
            if g.char_code >= 32 {
                let src = Rect::new(0, 0, g.width.cast_signed(), g.height.cast_signed());
                self.draw_char(buffer, &g.dest, g.pixels, &src, g.stride, mode, colors, clip);
            }
        }
        true
    }
}
