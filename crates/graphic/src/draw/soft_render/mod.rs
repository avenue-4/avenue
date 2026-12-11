//! Software span renderers for the render-to-buffer context, one per pixel format (8-bit, 565, 1555, 4444, 8888), and the blitter sets they use for blt spans.
//! A span is two words, `y << 16 | x_start` and `y << 16 | x_end` (end exclusive). The loop walks `count` spans as a do-while, so a count of 0 would run 2^32 times and fault. Callers never pass one, and here a zero count draws nothing.
//! The renderers reproduce the reference arithmetic exactly, quirks included: the 1555 gradient renderer does not shift the starting value of a span the way it shifts the per-pixel steps (so channels start near 0 and never set the alpha bit), the 16-bit alpha blends work at 5 or 4 bits of alpha, and the 8-bit renderer draws the alpha channel only (alpha blending degenerates to a solid fill).
//! # Spans outside the surface
//! Pixel `i` of a span is written at `bits + y × stride + (x + i) × bytes` for every `i` below `x_end - x_start` (32-bit arithmetic), with no bounds check, so a span outside the surface writes outside it. The line rasterizer in `context_raster.rs` does emit such spans. Every renderer therefore takes the [`SurfaceMem`] it may touch and keeps only the pixels of each span that lie inside it. Those pixels form a contiguous run of the full span and are drawn with the same arithmetic, so every byte inside the surface matches what an unchecked write would produce, including bytes that a wild span reaches by wrapping into later rows (past a row's end, or a negative column taken as 65535). Bytes outside the surface are never written. The blitters likewise read 0 instead of a source pixel outside the source (blit.rs).

pub mod blit;

use crate::buffer::{memset16, memset32};
use crate::surface::BufferSurfaceDesc;

pub use blit::DstFormat;
use framework::cast::*;

/// The memory a surface owns, `start .. start + len`: the only bytes the renderers write (destination) or read (blt source). The surface buffer allocates `stride × height` bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceMem {
    pub start: *const u8,
    pub len: usize,
}

impl SurfaceMem {
    /// `bits .. bits + stride × height` (nothing for a null surface or a
    /// stride that is not positive).
    pub fn new(bits: *const u8, stride: isize, height: u32) -> SurfaceMem {
        let len =
            if bits.is_null() || stride <= 0 { 0 } else { (stride.cast_unsigned()).saturating_mul(height as usize) };
        SurfaceMem { start: bits, len }
    }

    /// The memory `desc` describes.
    pub fn of(desc: &BufferSurfaceDesc) -> SurfaceMem {
        SurfaceMem::new(desc.bits, desc.stride, desc.height)
    }

    /// Whether the `n` bytes at `p` are inside.
    #[inline]
    pub fn holds(self, p: *const u8, n: usize) -> bool {
        let (a, s) = (p as usize, self.start as usize);
        a >= s && a - s <= self.len && self.len - (a - s) >= n
    }

    /// The address of `p` as a pointer into this memory (derived from
    /// `start`, whatever `p` was computed from); meaningful when inside.
    #[inline]
    pub fn at(self, p: *const u8) -> *mut u8 {
        self.start.cast_mut().wrapping_add((p as usize).wrapping_sub(self.start as usize))
    }

    /// Of the `count` pixels of `bytes` bytes from `p` on, the run `i0..i1`
    /// that lies inside (`i0 == i1` if none does). The addresses are the
    /// 64-bit ones the original computes; they do not wrap in a user-space
    /// address range.
    #[inline]
    pub fn run(self, p: *const u8, count: u32, bytes: usize) -> (u32, u32) {
        let rel = p as usize as i128 - self.start as usize as i128;
        let (b, len, n) = (bytes as i128, self.len as i128, i128::from(count));
        // Pixel i is inside when 0 <= rel + i·b and rel + (i + 1)·b <= len.
        let first = if rel >= 0 { 0 } else { (b - 1 - rel) / b };
        let end = if len - rel >= b { (len - rel) / b } else { 0 };
        let i0 = first.min(n);
        let i1 = end.min(n).max(i0);
        (i0.trunc::<u32>(), i1.trunc::<u32>())
    }
}

/// One span as the original walks it, and the part of it inside the
/// destination: `x`, `y`, the pixel count `n` (`end - start`, 32-bit), the
/// address `base` of pixel 0 (`bits + y × stride + x × bytes`) and the run
/// `i0..i1` of pixels inside `mem`, from `p` (pixel `i0`, a pointer into
/// `mem`).
struct Span {
    x: u32,
    y: u32,
    n: u32,
    base: *mut u8,
    i0: u32,
    i1: u32,
    p: *mut u8,
}

#[inline]
fn span(desc: &BufferSurfaceDesc, mem: SurfaceMem, s0: u32, s1: u32, bytes: usize) -> Span {
    let x = s0 & 0xffff;
    let y = s0 >> 16;
    let n = s1.wrapping_sub(s0);
    let base =
        desc.bits.wrapping_offset((y.wrap::<isize>()).wrapping_mul(desc.stride)).wrapping_add(x as usize * bytes);
    let (i0, i1) = mem.run(base, n, bytes);
    Span { x, y, n, base, i0, i1, p: mem.at(base.wrapping_add(i0 as usize * bytes)) }
}

/// A per-pixel accumulator moved on by `k` pixels: `v + k × step`, the
/// value the original's loop holds at pixel `k` (u32 wrapping).
#[inline]
fn skip(v: u32, step: u32, k: u32) -> u32 {
    v.wrapping_add(step.wrapping_mul(k))
}

/// How many pixels `memset16` writes of the `count` it is asked for at `p`: above 32 it stores the first pixel of a start that is not 4-byte aligned without moving past it, so an even count loses its last pixel.
#[inline]
fn memset16_count(p: *const u8, count: u32) -> u32 {
    if count > 32 && (p as usize) & 3 != 0 && count.is_multiple_of(2) { count - 1 } else { count }
}

/// `DrawSoftRender::cGradientInfo`: per channel (index 0 blue, 1 green,
/// 2 red, 3 alpha) the 16.16 value at (0, 0) and its x and y steps. It is
/// the 48 bytes at 0x54 of DrawContextRenderToBuffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GradientInfo {
    pub base: [i32; 4],
    pub dx: [i32; 4],
    pub dy: [i32; 4],
}

/// The blit info struct (32 bytes): what `DrawPreclippedSpanList` hands to the blitters. `start_x`/`start_y` are the stretch start (16.16) or the tile phase, `step_x`/`step_y` the stretch steps; `color` is color 0 of the table (alpha and modulation), `key` the masked color key.
/// (`crate::surface::BltInfo` keeps only the key fields that the no-clip blit fills.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BltInfo {
    pub start_x: i32,
    pub start_y: i32,
    pub step_x: i32,
    pub step_y: i32,
    pub src_format: u32,
    pub color: u32,
    pub key: u32,
    pub has_key: bool,
}

/// The cISpanRender implementations; Init picks one by color type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanRenderer {
    /// cSpanRender8 (color type 2).
    R8,
    /// cSpanRender565 (5).
    R565,
    /// cSpanRender1555 (4 and 6).
    R1555,
    /// cSpanRender4444 (7).
    R4444,
    /// cSpanRender8888 (8 and 9).
    R8888,
}

/// `base + x * dx + y * dy` of one gradient channel, 32-bit wrapping.
#[inline]
fn grad_at(g: &GradientInfo, c: usize, x: u32, y: u32) -> u32 {
    (g.dx[c].cast_unsigned())
        .wrapping_mul(x)
        .wrapping_add(g.base[c].cast_unsigned())
        .wrapping_add((g.dy[c].cast_unsigned()).wrapping_mul(y))
}

impl SpanRenderer {
    pub fn dst_format(self) -> DstFormat {
        match self {
            SpanRenderer::R8 => DstFormat::A8,
            SpanRenderer::R565 => DstFormat::R565,
            SpanRenderer::R1555 => DstFormat::A1555,
            SpanRenderer::R4444 => DstFormat::A4444,
            SpanRenderer::R8888 => DstFormat::A8888,
        }
    }

    fn bytes(self) -> usize {
        self.dst_format().bytes()
    }

    /// RenderSolid(spans, count, desc, nativeColor): memset / memset16 /
    /// memset32 of every span.
    ///
    /// # Safety
    /// `mem` must be valid for writes; the spans may lie anywhere (only
    /// what falls inside `mem` is drawn, see the module docs), but there
    /// must be `count` of them.
    pub unsafe fn render_solid(self, spans: &[u32], count: u32, desc: &BufferSurfaceDesc, mem: SurfaceMem, color: u32) {
        let b = self.bytes();
        // This exists only in Avenue, for the UI layer: a fill is opaque.
        let color = if desc.layer && b == 4 { color | 0xff00_0000 } else { color };
        for i in 0..count as usize {
            let s = span(desc, mem, spans[i * 2], spans[i * 2 + 1], b);
            let k = s.i1 - s.i0;
            #[allow(clippy::multiple_unsafe_ops_per_block)]
            // one match over the pixel size, each arm a fill of the clipped run
            // SAFETY: `s.p` addresses the `i1 - i0` pixels of the span that lie inside `mem` (clipped by `span`),
            // which is valid for writes (the function's contract).
            unsafe {
                match b {
                    1 => std::ptr::write_bytes(s.p, color.trunc::<u8>(), k as usize),
                    2 if k == s.n => memset16(s.p, color.trunc::<u16>(), k),
                    2 => {
                        // Part of the span is outside: draw the inside part
                        // of what memset16 would have written.
                        let mut p = s.p;
                        for _ in s.i0..s.i1.min(memset16_count(s.base, s.n)) {
                            (p.cast::<u16>()).write_unaligned(color.trunc::<u16>());
                            p = p.add(2);
                        }
                    }
                    _ => memset32(s.p, color, k),
                }
            }
        }
    }

    /// RenderGradient(spans, count, desc, cGradientInfo&).
    ///
    /// # Safety
    /// As [`SpanRenderer::render_solid`].
    pub unsafe fn render_gradient(
        self,
        spans: &[u32],
        count: u32,
        desc: &BufferSurfaceDesc,
        mem: SurfaceMem,
        g: &GradientInfo,
    ) {
        let b = self.bytes();
        for i in 0..count as usize {
            let (s0, s1) = (spans[i * 2], spans[i * 2 + 1]);
            if s1 == s0 {
                continue;
            }
            let s = span(desc, mem, s0, s1, b);
            let (x, y, k, mut p) = (s.x, s.y, s.i0, s.p);
            #[allow(clippy::multiple_unsafe_ops_per_block)]
            // per-pixel gradient step: reads and stores in the clipped run
            // SAFETY: as in `render_solid`: the clipped run `i0..i1` of `s.p` is inside `mem`, valid for writes.
            unsafe {
                match self {
                    // The alpha channel only.
                    SpanRenderer::R8 => {
                        let mut a = skip(grad_at(g, 3, x, y), g.dx[3].cast_unsigned(), k);
                        for _ in s.i0..s.i1 {
                            *p = (a >> 16).trunc::<u8>();
                            p = p.add(1);
                            a = a.wrapping_add(g.dx[3].cast_unsigned());
                        }
                    }
                    SpanRenderer::R565 => {
                        let (sb, sg, sr) =
                            (g.dx[0] >> 3, (g.dx[1].cast_unsigned()) << 3, (g.dx[2].cast_unsigned()) << 8);
                        let mut r = skip(grad_at(g, 2, x, y) << 8, sr, k);
                        let mut gg = skip(grad_at(g, 1, x, y) << 3, sg, k);
                        let mut bb = skip(grad_at(g, 0, x, y) >> 3, sb.cast_unsigned(), k);
                        for _ in s.i0..s.i1 {
                            let v = (r & 0xf800_0000 | gg & 0x7e0_0000 | bb & 0x1f_0000) >> 16;
                            (p.cast::<u16>()).write_unaligned(v as u16);
                            p = p.add(2);
                            bb = bb.wrapping_add(sb.cast_unsigned());
                            gg = gg.wrapping_add(sg);
                            r = r.wrapping_add(sr);
                        }
                    }
                    // Only the steps are shifted here: the start of every
                    // span keeps the unshifted 16.16 values.
                    SpanRenderer::R1555 => {
                        let (sb, sg, sr) =
                            (g.dx[0].cast_unsigned(), (g.dx[1].cast_unsigned()) << 5, (g.dx[2].cast_unsigned()) << 10);
                        let mut r = skip(grad_at(g, 2, x, y) ^ 0x8000_0000, sr, k);
                        let mut gg = skip(grad_at(g, 1, x, y), sg, k);
                        let mut bb = skip(grad_at(g, 0, x, y), sb, k);
                        for _ in s.i0..s.i1 {
                            let v = (r & 0x7c00_0000 | gg & 0x3e0_0000 | bb & 0x1f_0000) >> 16;
                            (p.cast::<u16>()).write_unaligned(v as u16);
                            p = p.add(2);
                            bb = bb.wrapping_add(sb);
                            gg = gg.wrapping_add(sg);
                            r = r.wrapping_add(sr);
                        }
                    }
                    SpanRenderer::R4444 => {
                        let (sb, sg, sr) = (g.dx[0] >> 4, g.dx[1].cast_unsigned(), (g.dx[2].cast_unsigned()) << 4);
                        let mut r = skip(grad_at(g, 2, x, y) << 4 | 0xf000_0000, sr, k);
                        let mut gg = skip(grad_at(g, 1, x, y), sg, k);
                        let mut bb = skip(grad_at(g, 0, x, y) >> 4, sb.cast_unsigned(), k);
                        for _ in s.i0..s.i1 {
                            let v = (r & 0xff00_0000 | gg & 0xf0_0000 | bb & 0xf_0000) >> 16;
                            (p.cast::<u16>()).write_unaligned(v as u16);
                            p = p.add(2);
                            bb = bb.wrapping_add(sb.cast_unsigned());
                            gg = gg.wrapping_add(sg);
                            r = r.wrapping_add(sr);
                        }
                    }
                    SpanRenderer::R8888 => {
                        let (sb, sg, sr) = (g.dx[0].cast_unsigned(), g.dx[1].cast_unsigned(), g.dx[2].cast_unsigned());
                        let mut r = skip(grad_at(g, 2, x, y) | 0xff00_0000, sr, k);
                        let mut gg = skip(grad_at(g, 1, x, y), sg, k);
                        let mut bb = skip(grad_at(g, 0, x, y), sb, k);
                        for _ in s.i0..s.i1 {
                            let v = r & 0xffff_0000 | gg >> 8 & 0xff00 | bb >> 16 & 0xff;
                            // This exists only in Avenue, for the UI layer: the pixel is opaque.
                            let v = if desc.layer { v | 0xff00_0000 } else { v };
                            (p.cast::<u32>()).write_unaligned(v);
                            p = p.add(4);
                            bb = bb.wrapping_add(sb);
                            gg = gg.wrapping_add(sg);
                            r = r.wrapping_add(sr);
                        }
                    }
                }
            }
        }
    }

    /// RenderAlpha(spans, count, desc, nativeColor, argbColor): blends the
    /// native color with the alpha of `argb`. cSpanRender8 fills instead.
    ///
    /// # Safety
    /// As [`SpanRenderer::render_solid`].
    pub unsafe fn render_alpha(
        self,
        spans: &[u32],
        count: u32,
        desc: &BufferSurfaceDesc,
        mem: SurfaceMem,
        native: u32,
        argb: u32,
    ) {
        if self == SpanRenderer::R8 {
            // SAFETY: this function's contract is `render_solid`'s (same `mem`, `desc` and `spans`).
            return unsafe { self.render_solid(spans, count, desc, mem, native) };
        }
        let b = self.bytes();
        for i in 0..count as usize {
            let (s0, s1) = (spans[i * 2], spans[i * 2 + 1]);
            if s1 == s0 {
                continue;
            }
            let s = span(desc, mem, s0, s1, b);
            let mut p = s.p;
            #[allow(clippy::multiple_unsafe_ops_per_block)]
            // per-pixel blend: read, convert and store in the clipped run
            // SAFETY: as in `render_solid`: the clipped run `i0..i1` of `s.p` is inside `mem`, valid for writes; each
            // pixel is read and written once.
            unsafe {
                for _ in s.i0..s.i1 {
                    match self {
                        SpanRenderer::R565 => {
                            let a = (argb >> 24).wrapping_mul(0x818180) >> 26;
                            let d = u32::from((p as *const u16).read_unaligned());
                            let (drb, dg) = (d & 0xf81f, d & 0x7e0);
                            let rb = (native & 0xf81f)
                                .wrapping_sub(drb)
                                .wrapping_mul(a)
                                .wrapping_add(drb << 5)
                                .wrapping_add(0x8010)
                                & 0x1f03e0;
                            let g = (native & 0x7e0)
                                .wrapping_sub(dg)
                                .wrapping_mul(a)
                                .wrapping_add(dg << 5)
                                .wrapping_add(0x200)
                                & 0xfc00;
                            (p.cast::<u16>()).write_unaligned(((g | rb) >> 5).trunc::<u16>());
                        }
                        SpanRenderer::R1555 => {
                            let a = (argb >> 24).wrapping_mul(0x818180) >> 26;
                            let d = u32::from((p as *const u16).read_unaligned());
                            let (drb, dg) = (d & 0x7c1f, d & 0x3e0);
                            let rb = (native & 0x7c1f)
                                .wrapping_sub(drb)
                                .wrapping_mul(a)
                                .wrapping_add(drb << 5)
                                .wrapping_add(0x4010)
                                | 0x107c00;
                            let g = (native & 0x3e0)
                                .wrapping_sub(dg)
                                .wrapping_mul(a)
                                .wrapping_add(dg << 5)
                                .wrapping_add(0x200)
                                | 0x1f83e0;
                            (p.cast::<u16>()).write_unaligned(((g & rb) >> 5).trunc::<u16>());
                        }
                        SpanRenderer::R4444 => {
                            let a = ((argb >> 27) + 1) >> 1;
                            let d = u32::from((p as *const u16).read_unaligned());
                            let (drb, dg) = (d & 0xf0f, d & 0xf0);
                            let rb = (native & 0xf0f)
                                .wrapping_sub(drb)
                                .wrapping_mul(a)
                                .wrapping_add(drb << 4)
                                .wrapping_add(0x808)
                                | 0xf0f00;
                            let g = (native & 0xf0)
                                .wrapping_sub(dg)
                                .wrapping_mul(a)
                                .wrapping_add(dg << 4)
                                .wrapping_add(0x80)
                                | 0xff0f0;
                            (p.cast::<u16>()).write_unaligned(((g & rb) >> 4).trunc::<u16>());
                        }
                        _ => {
                            // 0..256: an alpha of 255 counts as 256.
                            let a = (argb >> 24) + (argb >> 31);
                            let d = (p as *const u32).read_unaligned();
                            let (drb, dg) = (d & 0xff00ff, d & 0xff00);
                            let rb = ((native & 0xff00ff).wrapping_sub(drb).wrapping_mul(a).wrapping_add(0x800080)
                                >> 8)
                                .wrapping_add(drb)
                                | 0xff00ff00;
                            let g = ((native & 0xff00).wrapping_sub(dg) >> 8)
                                .wrapping_mul(a)
                                .wrapping_add(dg)
                                .wrapping_add(0x80)
                                | 0xffff00ff;
                            let v = g & rb;
                            // This exists only in Avenue, for the UI layer: the alpha byte is the
                            // coverage.
                            let v = if desc.layer {
                                v & 0x00ff_ffff | crate::surface::layer_over_alpha(d >> 24, a) << 24
                            } else {
                                v
                            };
                            (p.cast::<u32>()).write_unaligned(v);
                        }
                    }
                    p = p.add(b);
                }
            }
        }
    }

    /// RenderAlphaGradient(spans, count, desc, cGradientInfo&): the
    /// gradient blended with its own alpha channel. cSpanRender8 draws the
    /// plain gradient.
    ///
    /// # Safety
    /// As [`SpanRenderer::render_solid`].
    pub unsafe fn render_alpha_gradient(
        self,
        spans: &[u32],
        count: u32,
        desc: &BufferSurfaceDesc,
        mem: SurfaceMem,
        g: &GradientInfo,
    ) {
        if self == SpanRenderer::R8 {
            // SAFETY: this function's contract is `render_gradient`'s (same `mem`, `desc` and `spans`).
            return unsafe { self.render_gradient(spans, count, desc, mem, g) };
        }
        let b = self.bytes();
        for i in 0..count as usize {
            let (s0, s1) = (spans[i * 2], spans[i * 2 + 1]);
            if s1 == s0 {
                continue;
            }
            let s = span(desc, mem, s0, s1, b);
            let (x, y, k, mut p) = (s.x, s.y, s.i0, s.p);
            #[allow(clippy::multiple_unsafe_ops_per_block)]
            // per-pixel gradient blend: reads and stores in the clipped run
            // SAFETY: as in `render_gradient`: the clipped run `i0..i1` of `s.p` is inside `mem`, valid for writes.
            unsafe {
                match self {
                    SpanRenderer::R565 => {
                        let (sb, sg, sr, sa) = (
                            g.dx[0] >> 3,
                            (g.dx[1].cast_unsigned()) << 3,
                            (g.dx[2].cast_unsigned()) << 8,
                            (g.dx[3].cast_unsigned()).wrapping_mul(0x84),
                        );
                        let mut a = skip(grad_at(g, 3, x, y).wrapping_mul(0x84), sa, k);
                        let mut r = skip(grad_at(g, 2, x, y) << 8, sr, k);
                        let mut gg = skip(grad_at(g, 1, x, y) << 3, sg, k);
                        let mut bb = skip(grad_at(g, 0, x, y) >> 3, sb.cast_unsigned(), k);
                        for _ in s.i0..s.i1 {
                            let al = a >> 26;
                            let srb = (r & 0xf800_0000 | bb & 0x1f_0000) >> 16;
                            let d = u32::from((p as *const u16).read_unaligned());
                            let drb = d & 0xf81f;
                            let rb =
                                (drb << 5).wrapping_add(srb.wrapping_sub(drb).wrapping_mul(al)).wrapping_add(0x8010);
                            let dg = d & 0x7e0;
                            let gv = (dg << 5)
                                .wrapping_add((gg >> 16 & 0x7e0).wrapping_sub(dg).wrapping_mul(al))
                                .wrapping_add(0x200);
                            (p.cast::<u16>()).write_unaligned((((gv | 0x1f03e0) & (rb | 0xfc00)) >> 5).trunc::<u16>());
                            p = p.add(2);
                            bb = bb.wrapping_add(sb.cast_unsigned());
                            gg = gg.wrapping_add(sg);
                            r = r.wrapping_add(sr);
                            a = a.wrapping_add(sa);
                        }
                    }
                    SpanRenderer::R1555 => {
                        let (sb, sg, sr, sa) = (
                            g.dx[0] >> 3,
                            (g.dx[1].cast_unsigned()) << 2,
                            (g.dx[2].cast_unsigned()) << 7,
                            (g.dx[3].cast_unsigned()).wrapping_mul(0x84),
                        );
                        let mut a = skip(grad_at(g, 3, x, y).wrapping_mul(0x84), sa, k);
                        let mut r = skip(grad_at(g, 2, x, y) << 7, sr, k);
                        let mut gg = skip(grad_at(g, 1, x, y) << 2, sg, k);
                        let mut bb = skip(grad_at(g, 0, x, y) >> 3, sb.cast_unsigned(), k);
                        for _ in s.i0..s.i1 {
                            let al = a >> 26;
                            let srb = (r & 0x7c00_0000 | bb & 0x1f_0000) >> 16;
                            let d = u32::from((p as *const u16).read_unaligned());
                            let drb = d & 0x7c1f;
                            let rb =
                                (drb << 5).wrapping_add(srb.wrapping_sub(drb).wrapping_mul(al)).wrapping_add(0x4010);
                            let dg = d & 0x3e0;
                            let gv = (dg << 5)
                                .wrapping_add((gg >> 16 & 0x3e0).wrapping_sub(dg).wrapping_mul(al))
                                .wrapping_add(0x200);
                            (p.cast::<u16>())
                                .write_unaligned((((gv | 0x1f83e0) & (rb | 0x107c00)) >> 5).trunc::<u16>());
                            p = p.add(2);
                            bb = bb.wrapping_add(sb.cast_unsigned());
                            gg = gg.wrapping_add(sg);
                            r = r.wrapping_add(sr);
                            a = a.wrapping_add(sa);
                        }
                    }
                    SpanRenderer::R4444 => {
                        let (sb, sg, sr, sa) = (
                            g.dx[0] >> 4,
                            g.dx[1].cast_unsigned(),
                            (g.dx[2].cast_unsigned()) << 4,
                            (g.dx[3].cast_unsigned()).wrapping_mul(0x88),
                        );
                        let mut a = skip(grad_at(g, 3, x, y).wrapping_mul(0x88), sa, k);
                        let mut r = skip(grad_at(g, 2, x, y) << 4, sr, k);
                        let mut gg = skip(grad_at(g, 1, x, y), sg, k);
                        let mut bb = skip(grad_at(g, 0, x, y) >> 4, sb.cast_unsigned(), k);
                        for _ in s.i0..s.i1 {
                            let al = a >> 27;
                            let srb = (r & 0xf00_0000 | bb & 0xf_0000) >> 16;
                            let d = u32::from((p as *const u16).read_unaligned());
                            let drb = d & 0xf0f;
                            let rb =
                                (drb << 4).wrapping_add(srb.wrapping_sub(drb).wrapping_mul(al)).wrapping_add(0x808);
                            let dg = d & 0xf0;
                            let gv = (dg << 4)
                                .wrapping_add((gg >> 16 & 0xf0).wrapping_sub(dg).wrapping_mul(al))
                                .wrapping_add(0x80);
                            (p.cast::<u16>()).write_unaligned((((gv | 0xff0f0) & (rb | 0xf0f00)) >> 4).trunc::<u16>());
                            p = p.add(2);
                            bb = bb.wrapping_add(sb.cast_unsigned());
                            gg = gg.wrapping_add(sg);
                            r = r.wrapping_add(sr);
                            a = a.wrapping_add(sa);
                        }
                    }
                    _ => {
                        let (sb, sg, sr, sa) = (
                            g.dx[0].cast_unsigned(),
                            g.dx[1].cast_unsigned(),
                            g.dx[2].cast_unsigned(),
                            g.dx[3].cast_unsigned(),
                        );
                        let mut a = skip(grad_at(g, 3, x, y), sa, k);
                        let mut r = skip(grad_at(g, 2, x, y).wrapping_sub(0x100_0000), sr, k);
                        let mut gg = skip(grad_at(g, 1, x, y), sg, k);
                        let mut bb = skip(grad_at(g, 0, x, y), sb, k);
                        for _ in s.i0..s.i1 {
                            let srb = bb >> 16 & 0xff | r & 0xff0000;
                            let d = (p as *const u32).read_unaligned();
                            let al = a >> 16;
                            let drb = d & 0xff00ff;
                            let rb =
                                (srb.wrapping_sub(drb).wrapping_mul(al).wrapping_add(0x800080) >> 8).wrapping_add(drb);
                            let dg = d & 0xff00;
                            let gv = ((gg >> 8 & 0xff00).wrapping_sub(dg) >> 8)
                                .wrapping_mul(al)
                                .wrapping_add(dg)
                                .wrapping_add(0x80);
                            let v = (gv | 0xffff00ff) & (rb | 0xff00ff00);
                            // This exists only in Avenue, for the UI layer: the alpha byte is the
                            // coverage.
                            let v = if desc.layer {
                                v & 0x00ff_ffff | crate::surface::layer_over_alpha(d >> 24, al) << 24
                            } else {
                                v
                            };
                            (p.cast::<u32>()).write_unaligned(v);
                            p = p.add(4);
                            bb = bb.wrapping_add(sb);
                            gg = gg.wrapping_add(sg);
                            r = r.wrapping_add(sr);
                            a = a.wrapping_add(sa);
                        }
                    }
                }
            }
        }
    }

    /// RenderBlt(spans, count, dst, src, cBltInfo&, mode): the blitter of
    /// cBlitterSet<Dst>`::sRenderVtbl`[info.srcFormat][info.hasKey][mode].
    ///
    /// # Safety
    /// See [`blit::blit`].
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn render_blt(
        self,
        spans: &[u32],
        count: u32,
        dst: &BufferSurfaceDesc,
        dst_mem: SurfaceMem,
        src: &BufferSurfaceDesc,
        src_mem: SurfaceMem,
        info: &BltInfo,
        mode: u32,
    ) {
        // SAFETY: this function's contract is `blit::blit`'s, which the caller of `render_blt` upholds.
        unsafe {
            blit::blit(
                self.dst_format(),
                info.src_format,
                info.has_key,
                mode,
                spans,
                count,
                dst,
                dst_mem,
                src,
                src_mem,
                info,
            );
        };
    }
}

#[cfg(test)]
mod tests {
    use super::SurfaceMem;

    /// A memory-safety check, not a fidelity one: only whole pixels inside
    /// the memory are kept, whatever the count.
    #[test]
    fn run_keeps_whole_pixels_inside() {
        let buf = [0u8; 64];
        let at = |k: usize| buf.as_ptr().wrapping_add(k);
        let mem = SurfaceMem { start: at(10), len: 30 };
        // 4-byte pixels from 0: pixel 2 (8..12) straddles the start and
        // pixel 10 (40..44) the end.
        assert_eq!(mem.run(at(0), 100, 4), (3, 10));
        assert_eq!(mem.run(at(0), 5, 4), (3, 5));
        // 2-byte pixels from 9: pixel 0 (9..11) straddles the start.
        assert_eq!(mem.run(at(9), 100, 2), (1, 15));
        assert_eq!(mem.run(at(11), 100, 2), (0, 14));
        assert_eq!(mem.run(at(50), 100, 1), (0, 0));
        assert_eq!(mem.run(at(10), u32::MAX, 1), (0, 30));
    }
}
