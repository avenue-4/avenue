//! Span blitters for the soft renderer: one instance per destination format (8-bit alpha, 565, 1555, 4444, 8888), source format (4444, 1555, 555, 565, 8888, 888, 8-bit alpha), color-key flag and mode, giving 840 table entries in total.
//! They all share one template:
//! * a source pixel is unpacked to 8 bits per channel by bit replication (`v5 << 3 | v5 >> 2`, ...); a missing alpha is 255, and a format without color channels (8-bit alpha) is white;
//! * `Blt` packs it into the destination format (truncation);
//! * `ConstantAlpha` blends the packed source over the destination with the alpha of `cBltInfo::color`, at the destination's precision (5 bits for 565/1555, 4 for 4444, 8 for 8888); the source alpha is ignored and the destination alpha becomes opaque;
//! * `Modulate` multiplies every channel by the color: `(s * c + 0x80) >> 8`;
//! * `ModulateAlpha` modulates, then blends with the modulated alpha;
//! * an 8-bit alpha destination receives the (modulated) alpha, or 0xFF for the two blending modes;
//! * with the color key, a source pixel whose color bits (every bit that is not alpha) equal `BltInfo::key` is skipped;
//! * the mode's high bits pick the addressing: the source pixel at the same (x, y) as the destination (the caller offsets the source pointer), stretched (16.16 start and step per axis), or tiled (wrapping over the source surface's width and height).
//!   Reads from the source are not bounds-checked, and `Blt` in the context module scales around the source's origin rather than the source rect. So a source rect away from (0, 0), or shrunk samples beyond the last row or column, can read past the source's memory, which yields an arbitrary value or a fault. This implementation reads 0 for every source pixel outside the source's memory, as a memory-safety measure. Pixels inside are computed with the same arithmetic as the game, and the destination is written as the span renderers write it (only inside it, see the module docs of `soft_render`).
//!   The 565 table points its non-blending entries for sources with alpha at the instances for the same source without alpha (e.g. 8888 → 888); a 565 destination drops alpha anyway, so the template gives the same pixels.
//!   Every table entry is covered by a comparison test against reference behaviour.

use crate::draw::soft_render::{BltInfo, SurfaceMem};
use crate::surface::BufferSurfaceDesc;
use framework::cast::*;

/// Destination formats of the cBlitterSet tables, in the order the span
/// renderers use them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DstFormat {
    /// `RGBFormat`<255, 0, 0, 0, 1, 0> (cSpanRender8).
    A8,
    /// `RGBFormat`<0, 0xF800, 0x7E0, 0x1F, 2, 5> (cSpanRender565).
    R565,
    /// `RGBFormat`<0x8000, 0x7C00, 0x3E0, 0x1F, 2, 5> (cSpanRender1555).
    A1555,
    /// `RGBFormat`<0xF000, 0xF00, 0xF0, 0xF, 2, 4> (cSpanRender4444).
    A4444,
    /// `RGBFormat`<0xFF000000, 0xFF0000, 0xFF00, 0xFF, 4, 8> (cSpanRender8888).
    A8888,
}

/// `cBltInfo::srcFormat` values (the row of `cBlitterSet::sRenderVtbl`).
pub mod src_format {
    pub const ARGB4444: u32 = 0;
    pub const ARGB1555: u32 = 1;
    pub const XRGB1555: u32 = 2;
    pub const RGB565: u32 = 3;
    pub const ARGB8888: u32 = 4;
    pub const XRGB8888: u32 = 5;
    pub const A8: u32 = 6;
}

/// Blt mode bits (the column of `cBlitter::sRenderVtbl)`: bit 0 blends,
/// bit 1 modulates, bits 2-3 pick plain (0), stretched (4) or tiled (8).
pub mod mode {
    pub const CONSTANT_ALPHA: u32 = 1;
    pub const MODULATE: u32 = 2;
    pub const STRETCH: u32 = 4;
    pub const TILED: u32 = 8;
}

/// Bytes per pixel of the source formats.
pub fn src_bytes(format: u32) -> usize {
    match format {
        src_format::ARGB8888 | src_format::XRGB8888 => 4,
        src_format::A8 => 1,
        _ => 2,
    }
}

/// The bits a color key is compared on: every non-alpha bit (an 8-bit
/// alpha source has none, so only a key of 0 matches — every pixel).
pub fn src_key_mask(format: u32) -> u32 {
    match format {
        src_format::ARGB4444 => 0xfff,
        src_format::ARGB1555 | src_format::XRGB1555 => 0x7fff,
        src_format::RGB565 => 0xffff,
        src_format::ARGB8888 | src_format::XRGB8888 => 0xff_ffff,
        _ => 0,
    }
}

#[inline]
fn rep5(v: u32) -> u32 {
    v << 3 | v >> 2
}

#[inline]
fn rep6(v: u32) -> u32 {
    v << 2 | v >> 4
}

/// A source pixel as (a, r, g, b), 8 bits each.
#[inline]
fn unpack(format: u32, v: u32) -> [u32; 4] {
    match format {
        src_format::ARGB4444 => [(v >> 12 & 0xf) * 17, (v >> 8 & 0xf) * 17, (v >> 4 & 0xf) * 17, (v & 0xf) * 17],
        src_format::ARGB1555 => {
            [if v & 0x8000 != 0 { 255 } else { 0 }, rep5(v >> 10 & 0x1f), rep5(v >> 5 & 0x1f), rep5(v & 0x1f)]
        }
        src_format::XRGB1555 => [255, rep5(v >> 10 & 0x1f), rep5(v >> 5 & 0x1f), rep5(v & 0x1f)],
        src_format::RGB565 => [255, rep5(v >> 11 & 0x1f), rep6(v >> 5 & 0x3f), rep5(v & 0x1f)],
        src_format::ARGB8888 => [v >> 24, v >> 16 & 0xff, v >> 8 & 0xff, v & 0xff],
        src_format::XRGB8888 => [255, v >> 16 & 0xff, v >> 8 & 0xff, v & 0xff],
        _ => [v & 0xff, 255, 255, 255],
    }
}

impl DstFormat {
    pub fn bytes(self) -> usize {
        match self {
            DstFormat::A8 => 1,
            DstFormat::A8888 => 4,
            _ => 2,
        }
    }

    /// Truncates (a, r, g, b) into the destination format.
    #[inline]
    fn pack(self, [a, r, g, b]: [u32; 4]) -> u32 {
        match self {
            DstFormat::A8 => a,
            DstFormat::R565 => (r >> 3) << 11 | (g >> 2) << 5 | b >> 3,
            DstFormat::A1555 => (a >> 7) << 15 | (r >> 3) << 10 | (g >> 3) << 5 | b >> 3,
            DstFormat::A4444 => (a >> 4) << 12 | (r >> 4) << 8 | (g >> 4) << 4 | b >> 4,
            DstFormat::A8888 => a << 24 | r << 16 | g << 8 | b,
        }
    }

    /// Blends packed `src` over `dst` with the 8-bit alpha `a8` reduced to
    /// the format's precision; the result is opaque. Two channel groups
    /// are interpolated at once, as the original does (u32 wrapping).
    #[inline]
    fn blend(self, src: u32, dst: u32, alpha: u32) -> u32 {
        // (rb mask, rb rounding, rb result mask, g mask, g rounding, g result
        // mask, shift = alpha bits, alpha bits set in the result)
        let (rbm, rbr, rbo, gm, gr, go, sh, opaque) = match self {
            DstFormat::A8 => return 0xff,
            DstFormat::R565 => (0xf81f, 0x8010, 0x1f03e0, 0x7e0, 0x200, 0xfc00, 5, 0),
            DstFormat::A1555 => (0x7c1f, 0x4010, 0xf83e0, 0x3e0, 0x200, 0x7c00, 5, 0x8000),
            DstFormat::A4444 => (0xf0f, 0x808, 0xf0f0, 0xf0, 0x80, 0xf00, 4, 0xf000),
            DstFormat::A8888 => (0xff00ff, 0x800080, 0xff00ff00, 0xff00, 0x8000, 0xff0000, 8, 0xff000000),
        };
        let a = alpha >> (8 - sh);
        let drb = dst & rbm;
        let rb = (src & rbm).wrapping_sub(drb).wrapping_mul(a).wrapping_add(drb << sh).wrapping_add(rbr) & rbo;
        let dg = dst & gm;
        let g = (src & gm).wrapping_sub(dg).wrapping_mul(a).wrapping_add(dg << sh).wrapping_add(gr) & go;
        ((rb | g) >> sh) | opaque
    }
}

#[inline]
unsafe fn read(p: *const u8, bytes: usize) -> u32 {
    #[allow(clippy::multiple_unsafe_ops_per_block, reason = "one match over the pixel size, each arm one read")]
    // SAFETY: `p` addresses `bytes` readable bytes (the function's contract); unaligned reads are used.
    unsafe {
        match bytes {
            1 => u32::from(*p),
            2 => u32::from((p.cast::<u16>()).read_unaligned()),
            _ => (p.cast::<u32>()).read_unaligned(),
        }
    }
}

/// A source pixel, or 0 outside the source's memory.
#[inline]
unsafe fn read_src(mem: SurfaceMem, p: *const u8, bytes: usize) -> u32 {
    // SAFETY: `mem.holds(p, bytes)` was just checked, so `mem.at(p)` is `bytes` readable bytes inside the source
    // memory.
    if mem.holds(p, bytes) { unsafe { read(mem.at(p), bytes) } } else { 0 }
}

#[inline]
unsafe fn write(p: *mut u8, bytes: usize, v: u32) {
    #[allow(clippy::multiple_unsafe_ops_per_block, reason = "one match over the pixel size, each arm one store")]
    // SAFETY: `p` addresses `bytes` writable bytes (the function's contract); unaligned stores are used.
    unsafe {
        match bytes {
            1 => *p = v.trunc::<u8>(),
            2 => (p.cast::<u16>()).write_unaligned(v.trunc::<u16>()),
            _ => (p.cast::<u32>()).write_unaligned(v),
        }
    }
}

/// The per-pixel part of one table entry.
#[derive(Clone, Copy)]
struct PixelOp {
    dst: DstFormat,
    src: u32,
    key: Option<u32>,
    op: u32,
    color: [u32; 4],
    color_alpha: u32,
    /// This exists only in Avenue: the destination is the UI layer (`layer`).
    layer: bool,
}

impl PixelOp {
    /// Writes the pixel for source value `s` at `d` (unless keyed out).
    #[inline]
    unsafe fn apply(&self, s: u32, d: *mut u8) {
        if let Some(k) = self.key
            && s & src_key_mask(self.src) == k
        {
            return;
        }
        let db = self.dst.bytes();
        let px = unpack(self.src, s);
        let v = match self.op {
            0 => self.dst.pack(px),
            mode::CONSTANT_ALPHA => {
                // SAFETY: `d` is inside the destination memory (the caller took it from `Span::p`), `db` bytes
                // readable.
                let old = unsafe { read(d, db) };
                let v = self.dst.blend(self.dst.pack(px), old, self.color_alpha);
                if self.layer {
                    // SAFETY: as above, `d` is `db` writable bytes inside the destination memory.
                    return unsafe {
                        write(
                            d,
                            db,
                            v & 0x00ff_ffff | crate::surface::layer_over_alpha(old >> 24, self.color_alpha) << 24,
                        );
                    };
                }
                v
            }
            mode::MODULATE => self.dst.pack(self.modulate(px)),
            _ => {
                let m = self.modulate(px);
                // SAFETY: as above, `d` is `db` readable bytes inside the destination memory.
                let old = unsafe { read(d, db) };
                let v = self.dst.blend(self.dst.pack(m), old, m[0]);
                if self.layer {
                    // SAFETY: as above, `d` is `db` writable bytes inside the destination memory.
                    return unsafe {
                        write(d, db, v & 0x00ff_ffff | crate::surface::layer_over_alpha(old >> 24, m[0]) << 24);
                    };
                }
                v
            }
        };
        // On the UI layer a copy is opaque; an ARGB source's alpha does not count as coverage.
        let v = if self.layer { v | 0xff00_0000 } else { v };
        // SAFETY: as above, `d` is `db` writable bytes inside the destination memory.
        unsafe { write(d, db, v) };
    }

    #[inline]
    fn modulate(&self, px: [u32; 4]) -> [u32; 4] {
        let c = self.color;
        [(px[0] * c[0] + 0x80) >> 8, (px[1] * c[1] + 0x80) >> 8, (px[2] * c[2] + 0x80) >> 8, (px[3] * c[3] + 0x80) >> 8]
    }
}

/// The fewest destination pixels a blit must cover before its spans are split across the job pool
/// ([`framework::threads`]); a smaller blit runs on the calling thread, where it costs less than waking the pool.
pub const PARALLEL_BLIT_MIN_PIXELS: usize = 65_536;

/// The pixel arithmetic of the dominant UI blits for one fixed case: an 8888 destination, an 8888 source (with or
/// without alpha), plain addressing and no color key, in `Blt` or `ConstantAlpha` mode. Each pixel goes through the
/// same integer formulas as [`PixelOp::apply`] (the same [`DstFormat::blend`] and [`crate::surface::layer_over_alpha`]
/// calls); only the per-pixel dispatch on the formats, the mode and the layer flag moves out of the loop, so the
/// compiler can vectorize the loop. `fast_8888_matches_apply_exhaustively` checks it against `apply`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fast8888 {
    /// `Blt`: the destination pixel is `s & keep | set`.
    Copy { keep: u32, set: u32 },
    /// `ConstantAlpha`: the packed source `s & keep | set` blended over the destination with `alpha`. On the UI
    /// layer, the alpha byte follows the "over" rule.
    Blend { keep: u32, set: u32, alpha: u32, layer: bool },
}

impl Fast8888 {
    /// The fast path of `op` in `blt_mode`, if it has one.
    fn of(op: &PixelOp, blt_mode: u32) -> Option<Fast8888> {
        if op.dst != DstFormat::A8888 || op.key.is_some() || blt_mode & 0xC != 0 {
            return None;
        }
        // The source pixel unpacked and packed again into 8888: an ARGB source is kept as it is, an XRGB source
        // gets an opaque alpha byte.
        let (keep, set) = match op.src {
            src_format::ARGB8888 => (u32::MAX, 0),
            src_format::XRGB8888 => (0x00ff_ffff, 0xff00_0000),
            _ => return None,
        };
        match op.op {
            // On the UI layer a copy is opaque.
            0 => Some(Fast8888::Copy { keep, set: if op.layer { set | 0xff00_0000 } else { set } }),
            mode::CONSTANT_ALPHA => Some(Fast8888::Blend { keep, set, alpha: op.color_alpha, layer: op.layer }),
            _ => None,
        }
    }

    /// The destination pixel for source pixel `s` over the destination pixel `old`.
    #[inline]
    fn pixel(self, s: u32, old: u32) -> u32 {
        match self {
            Fast8888::Copy { keep, set } => s & keep | set,
            Fast8888::Blend { keep, set, alpha, layer } => {
                let v = DstFormat::A8888.blend(s & keep | set, old, alpha);
                if layer { v & 0x00ff_ffff | crate::surface::layer_over_alpha(old >> 24, alpha) << 24 } else { v }
            }
        }
    }

    /// Pixels `0..n` of one plain-addressed span: the destination run from `d` (inside the destination memory) and
    /// the source pixels from `s`, which read 0 outside `src_mem` as [`read_src`] does. The pixels are written in
    /// the same order as the per-pixel loop, so a source that overlaps the destination run (a scroll inside one
    /// surface) reads what that loop would read.
    ///
    /// # Safety
    /// The `n` pixels from `d` must be valid for reads and writes, and `src_mem` valid for reads.
    unsafe fn span(self, d: *mut u8, s: *const u8, n: u32, src_mem: SurfaceMem) {
        let (j0, j1) = src_mem.run(s, n, 4);
        let px = |k: u32| d.wrapping_add(k as usize * 4);
        let edge = |k: u32| {
            // SAFETY: pixel `k < n` of the destination run is valid for reads and writes (the contract).
            #[allow(clippy::multiple_unsafe_ops_per_block, reason = "one read and one store of the same pixel")]
            unsafe {
                write(px(k), 4, self.pixel(0, read(px(k), 4)));
            }
        };
        (0..j0).for_each(edge);
        if j0 < j1 {
            let src_run = src_mem.at(s.wrapping_add(j0 as usize * 4));
            let (src_bytes, dst_bytes) = ((j1 - j0) as usize * 4, n as usize * 4);
            let (sa, da) = (src_run as usize, d as usize);
            if sa + src_bytes <= da || da + dst_bytes <= sa {
                // SAFETY: the source run lies inside `src_mem` (`run`), readable, and does not overlap the
                // destination run (just checked), so the two slices do not alias.
                let src = unsafe { std::slice::from_raw_parts(src_run.cast_const(), src_bytes) };
                // SAFETY: the destination run is the contract's, writable; it does not overlap the source run.
                let dst = unsafe { std::slice::from_raw_parts_mut(px(j0), src_bytes) };
                for (o, i) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                    *o = self.pixel(u32::from_ne_bytes(*i), u32::from_ne_bytes(*o)).to_ne_bytes();
                }
            } else {
                // One pixel at a time, in order, as the per-pixel loop.
                for k in j0..j1 {
                    // SAFETY: source pixel `k` lies inside `src_mem` (`run`), readable.
                    let v = unsafe { read(src_run.wrapping_add((k - j0) as usize * 4), 4) };
                    // SAFETY: destination pixel `k` lies inside the destination run (the contract), readable.
                    let old = unsafe { read(px(k), 4) };
                    // SAFETY: the same destination pixel, writable (the contract).
                    unsafe { write(px(k), 4, self.pixel(v, old)) };
                }
            }
        }
        (j1.max(j0)..n).for_each(edge);
    }
}

/// Everything the spans of one blit call share.
struct BlitJob<'a> {
    op: PixelOp,
    fast: Option<Fast8888>,
    blt_mode: u32,
    spans: &'a [u32],
    dst: &'a BufferSurfaceDesc,
    dst_mem: SurfaceMem,
    src: &'a BufferSurfaceDesc,
    src_mem: SurfaceMem,
    info: &'a BltInfo,
}

impl BlitJob<'_> {
    /// Draws the spans `range`, each as the original's span loop does.
    ///
    /// # Safety
    /// [`blit`]'s contract.
    unsafe fn draw(&self, range: std::ops::Range<usize>) {
        let (op, info, src, src_mem) = (&self.op, self.info, self.src, self.src_mem);
        let db = op.dst.bytes();
        let sb = src_bytes(op.src);
        for i in range {
            let s0 = self.spans[i * 2];
            let s1 = self.spans[i * 2 + 1];
            if s1 == s0 {
                continue;
            }
            // The pixels i0..i1 of the span that are inside the destination;
            // every source position below is the one of pixel i0 on.
            let super::Span { x, y, i0, i1, p: mut d, .. } = super::span(self.dst, self.dst_mem, s0, s1, db);
            #[allow(clippy::multiple_unsafe_ops_per_block)]
            // per-span loop: cursor steps, source reads and pixel writes under the clip
            // SAFETY: the pixels `i0..i1` were clipped to the destination memory by `span`, and the source reads go
            // through `read_src`, which returns 0 outside the source memory; each cursor step stays within that run.
            unsafe {
                match self.blt_mode & 0xC {
                    0 => {
                        let mut s = src
                            .bits
                            .wrapping_offset((y.wrap::<isize>()).wrapping_mul(src.stride))
                            .wrapping_add(x as usize * sb)
                            .wrapping_add(i0 as usize * sb);
                        if let Some(fast) = self.fast {
                            fast.span(d, s, i1 - i0, src_mem);
                            continue;
                        }
                        for _ in i0..i1 {
                            op.apply(read_src(src_mem, s, sb), d);
                            d = d.add(db);
                            s = s.wrapping_add(sb);
                        }
                    }
                    mode::STRETCH => {
                        let row =
                            (info.step_y.cast_unsigned()).wrapping_mul(y).wrapping_add(info.start_y.cast_unsigned())
                                >> 16;
                        let line = src.bits.wrapping_offset((row.wrap::<isize>()).wrapping_mul(src.stride));
                        let acc0 =
                            (info.step_x.cast_unsigned()).wrapping_mul(x).wrapping_add(info.start_x.cast_unsigned());
                        let mut acc = super::skip(acc0, info.step_x.cast_unsigned(), i0);
                        for _ in i0..i1 {
                            op.apply(read_src(src_mem, line.wrapping_add((acc >> 16) as usize * sb), sb), d);
                            d = d.add(db);
                            acc = acc.wrapping_add(info.step_x.cast_unsigned());
                        }
                    }
                    _ => {
                        // The column wraps at the source width; the row is the
                        // span's row modulo the source height (unsigned).
                        let col0 = (info.start_x.cast_unsigned()).wrapping_add(x) % src.width;
                        let row = (info.start_y.cast_unsigned()).wrapping_add(y) % src.height;
                        let line = src.bits.wrapping_offset((row.wrap::<isize>()).wrapping_mul(src.stride));
                        let mut col = ((u64::from(col0) + u64::from(i0)) % u64::from(src.width)).trunc::<u32>();
                        let mut s =
                            line.wrapping_offset(((col.cast_signed()).wrapping_mul(sb.trunc::<i32>())) as isize);
                        for _ in i0..i1 {
                            op.apply(read_src(src_mem, s, sb), d);
                            d = d.add(db);
                            s = s.wrapping_add(sb);
                            col += 1;
                            if col >= src.width {
                                col = 0;
                                s = line;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Whether the first `count` spans may be drawn by row bands on several threads with the same bytes as one
    /// thread drawing them in order: the blit covers at least [`PARALLEL_BLIT_MIN_PIXELS`] destination pixels, the
    /// destination memory and the source memory do not overlap (no band reads what another writes; a scroll
    /// inside one surface stays on one thread), and the destination runs of the spans follow each other in
    /// address order, up or down, without overlapping (no two bands write the same byte).
    fn splits_into_bands(&self, count: usize) -> bool {
        let db = self.op.dst.bytes();
        let (d0, d1) = (self.dst_mem.start as usize, self.dst_mem.start as usize + self.dst_mem.len);
        let (s0, s1) = (self.src_mem.start as usize, self.src_mem.start as usize + self.src_mem.len);
        if self.src_mem.len != 0 && s0 < d1 && d0 < s1 {
            return false;
        }
        let (mut pixels, mut up, mut down) = (0usize, true, true);
        let mut last: Option<(usize, usize)> = None;
        for i in 0..count {
            let (a, b) = (self.spans[i * 2], self.spans[i * 2 + 1]);
            if a == b {
                continue;
            }
            let span = super::span(self.dst, self.dst_mem, a, b, db);
            if span.i1 <= span.i0 {
                continue;
            }
            let start = span.p as usize;
            let end = start + (span.i1 - span.i0) as usize * db;
            pixels += (span.i1 - span.i0) as usize;
            if let Some((ls, le)) = last {
                up &= start >= le;
                down &= end <= ls;
                if !up && !down {
                    return false;
                }
            }
            last = Some((start, end));
        }
        pixels >= PARALLEL_BLIT_MIN_PIXELS
    }
}

/// A blit job handed to the job pool's bands.
struct SharedJob<'a>(&'a BlitJob<'a>);

// SAFETY: the job's raw pointers are only followed by `draw`, and `blit_with` hands the job to several bands only
// when `splits_into_bands` proved that the bands' destination runs are pairwise disjoint and outside the source
// memory: no byte is written by two bands or written by one and read by another.
unsafe impl Sync for SharedJob<'_> {}

impl SharedJob<'_> {
    /// [`BlitJob::draw`] (a method, so the bands' closure shares the whole wrapper).
    ///
    /// # Safety
    /// [`blit`]'s contract, and the bands' span ranges disjoint.
    unsafe fn draw(&self, range: std::ops::Range<usize>) {
        // SAFETY: the caller's contract.
        unsafe { self.0.draw(range) };
    }
}

/// One cBlitter<Dst, Src, `ck>::sRenderVtbl`[mode] call:
/// `Blt*(spans, count, dst, src, info)`. Only the pixels inside `dst_mem`
/// are written and only source pixels inside `src_mem` are read (0 stands
/// for the others); `src` may describe part of `src_mem` (a tile) or point
/// away from it (the plain blt's offset pointer).
///
/// This exists only in Avenue: a large blit between two memories is drawn by row bands across the job pool, with
/// the same bytes as one thread (see [`BlitJob::splits_into_bands`]). A deterministic run draws on the calling
/// thread: splitting allocates the bands on it, and the test kernel fixes that thread's allocations.
///
/// # Safety
/// `dst_mem` must be valid for writes and `src_mem` for reads (they may be
/// the same memory); there must be `count` spans.
#[allow(clippy::too_many_arguments)]
pub unsafe fn blit(
    dst_format: DstFormat,
    src_format: u32,
    color_key: bool,
    blt_mode: u32,
    spans: &[u32],
    count: u32,
    dst: &BufferSurfaceDesc,
    dst_mem: SurfaceMem,
    src: &BufferSurfaceDesc,
    src_mem: SurfaceMem,
    info: &BltInfo,
) {
    let threads = if framework::clock::deterministic() { 1 } else { framework::threads::count() };
    // SAFETY: the caller's contract.
    unsafe {
        blit_with(
            threads, true, dst_format, src_format, color_key, blt_mode, spans, count, dst, dst_mem, src, src_mem, info,
        );
    }
}

/// [`blit`] on up to `threads` threads, with the 8888 fast path when `fast` (tests compare both against the
/// per-pixel loop on one thread).
///
/// # Safety
/// [`blit`]'s contract.
#[allow(clippy::too_many_arguments)]
unsafe fn blit_with(
    threads: usize,
    fast: bool,
    dst_format: DstFormat,
    src_format: u32,
    color_key: bool,
    blt_mode: u32,
    spans: &[u32],
    count: u32,
    dst: &BufferSurfaceDesc,
    dst_mem: SurfaceMem,
    src: &BufferSurfaceDesc,
    src_mem: SurfaceMem,
    info: &BltInfo,
) {
    let c = info.color;
    let op = PixelOp {
        dst: dst_format,
        src: src_format,
        key: if color_key { Some(info.key) } else { None },
        op: blt_mode & 3,
        color: [c >> 24, c >> 16 & 0xff, c >> 8 & 0xff, c & 0xff],
        color_alpha: c >> 24,
        layer: dst.layer && dst_format == DstFormat::A8888,
    };
    let job = BlitJob {
        fast: if fast { Fast8888::of(&op, blt_mode) } else { None },
        op,
        blt_mode,
        spans,
        dst,
        dst_mem,
        src,
        src_mem,
        info,
    };
    let count = count as usize;
    if threads > 1 && count > 1 && job.splits_into_bands(count) {
        let shared = SharedJob(&job);
        // SAFETY: `splits_into_bands` proved the bands disjoint (see `SharedJob`); the rest is the caller's contract.
        framework::threads::bands_with(threads, count, |range| unsafe { shared.draw(range) });
        return;
    }
    // SAFETY: the caller's contract.
    unsafe { job.draw(0..count) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Source and destination channel bytes that sweep every value of each channel against every value of the same
    /// channel on the other side as `s` and `d` run over 0..=255 (each channel a different permutation of the byte).
    fn pattern(v: u32) -> u32 {
        let a = v ^ 0x5a;
        let r = v;
        let g = 255 - v;
        let b = (v * 37 + 11) & 0xff;
        a << 24 | r << 16 | g << 8 | b
    }

    fn pixel_op(src: u32, op: u32, alpha: u32, layer: bool) -> PixelOp {
        PixelOp {
            dst: DstFormat::A8888,
            src,
            key: None,
            op,
            color: [alpha, 0x40, 0x80, 0xc0],
            color_alpha: alpha,
            layer,
        }
    }

    /// `apply` on one 8888 pixel: what the per-pixel loop writes for source `s` over `old`.
    fn apply_one(op: &PixelOp, s: u32, old: u32) -> u32 {
        let mut px = old.to_ne_bytes();
        // SAFETY: `px` is four writable bytes.
        unsafe { op.apply(s, px.as_mut_ptr()) };
        u32::from_ne_bytes(px)
    }

    /// Behaviour: the 8888 fast path writes, for every source byte, destination byte and alpha byte (each channel
    /// swept through every value), exactly the pixel `PixelOp::apply` writes, for both 8888 source formats, both
    /// modes, on the UI layer and off it. Why: the fast path only moves the per-pixel dispatch out of the loop; the
    /// UI pixels must stay byte for byte those of the game's blitter.
    #[test]
    fn fast_8888_matches_apply_exhaustively() {
        for src in [src_format::ARGB8888, src_format::XRGB8888] {
            for layer in [false, true] {
                let copy = pixel_op(src, 0, 0xff, layer);
                let fast = Fast8888::of(&copy, 0).expect("an 8888 copy has a fast path");
                for s in 0..=255 {
                    for d in [0, 0x7f, 0xff] {
                        let (s, old) = (pattern(s), pattern(d));
                        assert_eq!(fast.pixel(s, old), apply_one(&copy, s, old), "copy src {src} layer {layer}");
                    }
                }
            }
        }
        for a in 0..=255u32 {
            let ops: Vec<(PixelOp, Fast8888)> = [src_format::ARGB8888, src_format::XRGB8888]
                .into_iter()
                .flat_map(|src| [false, true].map(|layer| pixel_op(src, mode::CONSTANT_ALPHA, a, layer)))
                .map(|op| (op, Fast8888::of(&op, mode::CONSTANT_ALPHA).expect("an 8888 blend has a fast path")))
                .collect();
            for s in 0..=255 {
                for d in 0..=255 {
                    let (s, old) = (pattern(s), pattern(d));
                    for (op, fast) in &ops {
                        assert_eq!(fast.pixel(s, old), apply_one(op, s, old), "blend a {a} s {s:#x} d {old:#x}");
                    }
                }
            }
        }
    }

    /// Behaviour: only an 8888 destination with an 8888 source, plain addressing, no key and a copy or constant
    /// alpha mode takes the fast path. Why: every other table entry keeps the per-pixel loop.
    #[test]
    fn fast_path_covers_only_its_case() {
        let mut op = pixel_op(src_format::ARGB8888, 0, 0xff, false);
        assert!(Fast8888::of(&op, 0).is_some());
        assert!(Fast8888::of(&op, mode::STRETCH).is_none());
        assert!(Fast8888::of(&op, mode::TILED).is_none());
        op.key = Some(0);
        assert!(Fast8888::of(&op, 0).is_none());
        op.key = None;
        op.op = mode::MODULATE;
        assert!(Fast8888::of(&op, mode::MODULATE).is_none());
        op.op = 0;
        op.src = src_format::RGB565;
        assert!(Fast8888::of(&op, 0).is_none());
        op.src = src_format::ARGB8888;
        op.dst = DstFormat::R565;
        assert!(Fast8888::of(&op, 0).is_none());
    }

    /// A small xorshift generator: the tests' buffers and spans.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 16).trunc::<u32>()
        }
        fn bytes(&mut self, n: usize) -> Vec<u8> {
            (0..n).map(|_| self.next().trunc::<u8>()).collect()
        }
    }

    fn desc(bits: *mut u8, width: u32, height: u32, layer: bool) -> BufferSurfaceDesc {
        BufferSurfaceDesc {
            bits,
            stride: isize::try_from(width * 4).unwrap(),
            width,
            height,
            color_type: 8,
            bytes_per_pixel: 4,
            layer,
        }
    }

    /// One span per destination row `y0..y1` from column `x0` to `x1` (end excluded), as the rect blits emit them.
    fn row_spans(x0: u32, x1: u32, y0: u32, y1: u32) -> Vec<u32> {
        (y0..y1).flat_map(|y| [y << 16 | x0, y << 16 | x1]).collect()
    }

    /// Runs one blit from a copy of `src` into a copy of `dst` and returns the destination bytes.
    #[allow(clippy::too_many_arguments)]
    fn run_blit(
        threads: usize,
        fast: bool,
        src_format: u32,
        blt_mode: u32,
        color: u32,
        key: Option<u32>,
        layer: bool,
        (dst_w, dst_h, dst): (u32, u32, &[u8]),
        (src_w, src_h, src): (u32, u32, &[u8]),
        spans: &[u32],
        src_offset: (i32, i32),
    ) -> Vec<u8> {
        let mut dst = dst.to_vec();
        let mut src = src.to_vec();
        let dd = desc(dst.as_mut_ptr(), dst_w, dst_h, layer);
        // The plain blt hands the blitter a source pointer offset so that the destination's (x, y) reads the
        // source's (x + ox, y + oy).
        let sd0 = desc(src.as_mut_ptr(), src_w, src_h, false);
        let offset = isize::try_from(src_offset.1).unwrap() * sd0.stride + isize::try_from(src_offset.0).unwrap() * 4;
        let sd = BufferSurfaceDesc { bits: sd0.bits.wrapping_offset(offset), ..sd0 };
        let info = BltInfo {
            src_format,
            color,
            key: key.unwrap_or(0),
            has_key: key.is_some(),
            start_x: 3 << 16,
            start_y: 1 << 16,
            step_x: 0x1_4000,
            step_y: 0xc000,
        };
        // SAFETY: both memories are the vectors above, alive for the call.
        unsafe {
            blit_with(
                threads,
                fast,
                DstFormat::A8888,
                src_format,
                key.is_some(),
                blt_mode,
                spans,
                (spans.len() / 2).trunc::<u32>(),
                &dd,
                SurfaceMem::of(&dd),
                &sd,
                SurfaceMem::of(&sd0),
                &info,
            );
        }
        dst
    }

    /// Behaviour: on random buffers, every 8888 blit (both source formats, copy, constant alpha, modulate, stretch,
    /// tiled, with and without a color key, on the UI layer and off it, spans partly outside both surfaces) writes
    /// the same destination bytes with the fast path and with row bands on 2, 3 and 8 threads as the per-pixel loop
    /// on one thread. Why: the fast path and the bands must never change a UI pixel (the game is single-threaded);
    /// the blit is large enough (over `PARALLEL_BLIT_MIN_PIXELS`) to be split.
    #[test]
    fn fast_and_banded_blits_match_the_per_pixel_loop() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let (dw, dh, sw, sh) = (400u32, 220u32, 330u32, 260u32);
        let dst = rng.bytes((dw * dh * 4) as usize);
        let src = rng.bytes((sw * sh * 4) as usize);
        // Rows from above the destination to below it, columns past both edges of both surfaces.
        let spans = row_spans(0, 390, 0, 230);
        assert!(spans.len() / 2 * 390 > PARALLEL_BLIT_MIN_PIXELS);
        for src_format in [src_format::ARGB8888, src_format::XRGB8888] {
            for blt_mode in [0, mode::CONSTANT_ALPHA, mode::MODULATE, 3, mode::STRETCH | 1, mode::TILED] {
                for key in [None, Some(0x00ab_cdef)] {
                    for layer in [false, true] {
                        let color = rng.next() | 0x0100_0000;
                        let run = |threads, fast| {
                            run_blit(
                                threads,
                                fast,
                                src_format,
                                blt_mode,
                                color,
                                key,
                                layer,
                                (dw, dh, &dst),
                                (sw, sh, &src),
                                &spans,
                                (-7, 5),
                            )
                        };
                        let reference = run(1, false);
                        assert_ne!(reference, dst, "the blit draws");
                        for (threads, fast) in [(1, true), (2, false), (3, true), (8, true)] {
                            assert!(
                                run(threads, fast) == reference,
                                "threads {threads} fast {fast} src {src_format} mode {blt_mode} key {key:?} layer {layer}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Behaviour: a scroll inside one surface (source and destination the same memory, rows and columns shifted
    /// both ways) writes the same bytes with the fast path and with several threads as the per-pixel loop on one
    /// thread; it is never split into bands. Why: a self-copy reads pixels the same blit already wrote, so only the
    /// original's pixel order gives the original's bytes.
    #[test]
    fn scrolls_inside_one_surface_keep_the_pixel_order() {
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        let (w, h) = (300u32, 240u32);
        let start = rng.bytes((w * h * 4) as usize);
        for (dx, dy) in [(0, 1), (0, -1), (1, 0), (-1, 0), (3, 2), (-5, -4)] {
            for (src_format, blt_mode) in [(src_format::ARGB8888, 0), (src_format::XRGB8888, mode::CONSTANT_ALPHA)] {
                for layer in [false, true] {
                    let run = |threads, fast| {
                        let mut buf = start.clone();
                        let d = desc(buf.as_mut_ptr(), w, h, layer);
                        let offset = isize::try_from(dy).unwrap() * d.stride + isize::try_from(dx).unwrap() * 4;
                        let s = BufferSurfaceDesc { bits: d.bits.wrapping_offset(offset), ..d };
                        let spans = row_spans(0, w, 0, h);
                        let info = BltInfo { src_format, color: 0x9a00_0000, ..BltInfo::default() };
                        let job = BlitJob {
                            op: pixel_op(src_format, blt_mode, 0x9a, layer),
                            fast: None,
                            blt_mode,
                            spans: &spans,
                            dst: &d,
                            dst_mem: SurfaceMem::of(&d),
                            src: &s,
                            src_mem: SurfaceMem::of(&d),
                            info: &info,
                        };
                        assert!(!job.splits_into_bands(spans.len() / 2), "a self-copy stays on one thread");
                        // SAFETY: source and destination are `buf`, alive for the call.
                        unsafe {
                            blit_with(
                                threads,
                                fast,
                                DstFormat::A8888,
                                src_format,
                                false,
                                blt_mode,
                                &spans,
                                (spans.len() / 2).trunc::<u32>(),
                                &d,
                                SurfaceMem::of(&d),
                                &s,
                                SurfaceMem::of(&d),
                                &info,
                            );
                        }
                        buf
                    };
                    let reference = run(1, false);
                    assert_ne!(reference, start, "the scroll moves pixels");
                    assert!(run(1, true) == reference, "fast, scroll ({dx}, {dy}) layer {layer}");
                    assert!(run(4, true) == reference, "4 threads, scroll ({dx}, {dy}) layer {layer}");
                }
            }
        }
    }

    /// Behaviour: spans that are not in address order, or that overlap, and blits under the size threshold are
    /// drawn on one thread. Why: only spans whose destination runs follow each other without overlapping can be
    /// split without changing which write lands last.
    #[test]
    fn only_ordered_disjoint_large_blits_split() {
        let (w, h) = (512u32, 256u32);
        let mut dst = vec![0u8; (w * h * 4) as usize];
        let mut src = vec![0u8; (w * h * 4) as usize];
        let d = desc(dst.as_mut_ptr(), w, h, false);
        let s = desc(src.as_mut_ptr(), w, h, false);
        let info = BltInfo { src_format: src_format::ARGB8888, ..BltInfo::default() };
        let job = |spans: &[u32]| -> bool {
            BlitJob {
                op: pixel_op(src_format::ARGB8888, 0, 0xff, false),
                fast: None,
                blt_mode: 0,
                spans,
                dst: &d,
                dst_mem: SurfaceMem::of(&d),
                src: &s,
                src_mem: SurfaceMem::of(&s),
                info: &info,
            }
            .splits_into_bands(spans.len() / 2)
        };
        let down = row_spans(0, w, 0, h);
        assert!(job(&down), "rows top to bottom split");
        let mut up = down.chunks(2).rev().flatten().copied().collect::<Vec<_>>();
        assert!(job(&up), "rows bottom to top split");
        up.swap(2, 4);
        up.swap(3, 5);
        assert!(!job(&up), "rows out of order stay on one thread");
        let mut twice = down.clone();
        twice.extend_from_slice(&down[..4]);
        assert!(!job(&twice), "a row drawn twice stays on one thread");
        assert!(!job(&row_spans(0, w, 0, 100)), "under the threshold stays on one thread");
    }

    /// Runs the current test binary again on test `name` with the jitter switch of [`framework::threads`] on, so
    /// that the bands of a parallel run finish in reverse order; the switch is read once per process.
    pub(crate) fn rerun_with_jitter(name: &str) {
        let out = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", name, "--ignored", "--test-threads=1", "--nocapture"])
            .env("AVENUE_THREADS_JITTER", "1")
            .env("AVENUE_THREADS", "4")
            .output()
            .expect("the test binary runs");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{name} under jitter:\n{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
        assert!(stdout.contains("1 passed"), "{name} ran under jitter:\n{stdout}");
    }

    /// Behaviour: the banded blits match the per-pixel loop with the bands finishing in reverse order. Why: a
    /// result that depends on which band finishes first would differ from the single-threaded game.
    #[test]
    fn banded_blits_match_under_jitter() {
        rerun_with_jitter("draw::soft_render::blit::tests::jittered_banded_blits");
    }

    /// Run by [`banded_blits_match_under_jitter`] with the jitter switch on.
    #[test]
    #[ignore = "run by banded_blits_match_under_jitter with AVENUE_THREADS_JITTER=1"]
    fn jittered_banded_blits() {
        fast_and_banded_blits_match_the_per_pixel_loop();
    }
}
