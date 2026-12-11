//! Image utilities for color-key to alpha conversion and texture tinting, operating on raw pixel memory.
//! The DXT tint functions only rewrite the endpoint colors and index bits of each block in place; the ARGB8888 DXT decoders (`convert_texture_dxt1_to_argb8888`, `convert_texture_dxt3_to_argb8888`) are at the end.
//! All functions take raw pointers and strides and are `unsafe`: the caller guarantees the memory they walk. Where a loop counts down from a zero width or height it would run 2^32 times and crash, so these functions return without touching anything in that case.

/// The 16-bit color keys compare the masked pixel: ARGB1555 keys ignore
/// the alpha bit and clear it on a match.
use framework::cast::*;
const MASK_ARGB1555: u32 = 0x7fff_7fff;
/// ARGB4444: the alpha nibble.
const MASK_ARGB4444: u32 = 0x0fff_0fff;

/// Copies 16-bit pixels from `src` to `dst`, `ANDing` every pixel whose `pixel & mask` equals `color_key & mask` with `mask` (clearing its alpha bits). Pixels are handled in pairs as u32 (`mask` holds the 16-bit mask twice), the last one of an odd row alone. Rows go bottom-up; strides are 32-bit and row offsets are `row * stride` in 32 bits. A width of 0 or 1, or one past `i32::MAX`, converts only the first pixel of each row (none for 0).
/// # Safety
/// `src`/`dst` must be valid for `height` rows of `width` 16-bit pixels at the given strides (they may be the same memory).
#[allow(clippy::too_many_arguments)]
pub unsafe fn convert_color_key_to_alpha_strided_twin16(
    src: *const u8,
    src_stride: u32,
    dst: *mut u8,
    dst_stride: u32,
    width: u32,
    height: u32,
    color_key: u32,
    mask: u32,
) {
    if height == 0 {
        return;
    }
    let hi_key = (color_key << 16) & mask;
    let lo_key = color_key & mask & 0xffff;
    let hi_mask = mask & 0xffff_0000;
    let lo_mask = mask & 0xffff;
    let keep_lo = mask | 0xffff;
    let keep_hi = mask | 0xffff_0000;
    let w = width.cast_signed();
    // The odd pixel of a row: its offset and whether there is one, from
    // the original's arithmetic.
    let n = (!w).max(-4).wrapping_add(w).wrapping_add(2);
    let tail_offset = 4 + 4 * ((n.cast_unsigned()) >> 1) as usize;
    let tail_wide = w.wrapping_sub(2).wrapping_sub(n & !1);
    for y in (0..height).rev() {
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "a pixel loop: offset, read and store under one contract"
        )]
        // SAFETY: the function's contract: every pixel of the `width` x `height` rows at the given strides is
        // addressable in both surfaces, so each offset, read and store below stays inside them.
        unsafe {
            let s = src.add(y.wrapping_mul(src_stride) as usize);
            let d = dst.add(y.wrapping_mul(dst_stride) as usize);
            let (ts, td, tail) = if w < 2 {
                (s, d, w)
            } else {
                let mut count = w.wrapping_add(2);
                let mut k = 0usize;
                loop {
                    let v = (s.add(4 * k).cast::<u32>()).read_unaligned();
                    let a = if v & hi_mask == hi_key { keep_lo } else { u32::MAX };
                    let b = if v & lo_mask == lo_key { keep_hi } else { u32::MAX };
                    (d.add(4 * k).cast::<u32>()).write_unaligned(v & a & b);
                    k += 1;
                    count = count.wrapping_sub(2);
                    if count <= 3 {
                        break;
                    }
                }
                (s.add(tail_offset), d.add(tail_offset), tail_wide)
            };
            if tail != 0 {
                let p = u32::from((ts.cast::<u16>()).read_unaligned());
                let masked = p & mask;
                let out = if masked == lo_key { masked } else { p };
                (td.cast::<u16>()).write_unaligned(out.trunc::<u16>());
            }
        }
    }
}

/// Copies `src` to `dst` (`dstStride`, `srcStride`, `width`, `height`, `colorKey`): pixels matching the key in their 15 color bits lose their alpha bit; others keep it. Strides are used as 32-bit.
/// # Safety
/// As [`convert_color_key_to_alpha_strided_twin16`].
#[allow(clippy::too_many_arguments)]
pub unsafe fn blt_colorkey_to_alpha_argb1555(
    dst: *mut u8,
    dst_stride: isize,
    src: *const u8,
    src_stride: isize,
    width: u32,
    height: u32,
    color_key: u32,
) {
    // SAFETY: this function's contract (the same surfaces, strides and size) is what the callee requires.
    unsafe {
        convert_color_key_to_alpha_strided_twin16(
            src,
            src_stride.trunc::<u32>(),
            dst,
            dst_stride.trunc::<u32>(),
            width,
            height,
            color_key,
            MASK_ARGB1555,
        );
    }
}

/// Same as the ARGB1555 version, with the 12 color bits compared and the alpha nibble cleared.
/// # Safety
/// As [`convert_color_key_to_alpha_strided_twin16`].
#[allow(clippy::too_many_arguments)]
pub unsafe fn blt_colorkey_to_alpha_argb4444(
    dst: *mut u8,
    dst_stride: isize,
    src: *const u8,
    src_stride: isize,
    width: u32,
    height: u32,
    color_key: u32,
) {
    // SAFETY: this function's contract (the same surfaces, strides and size) is what the callee requires.
    unsafe {
        convert_color_key_to_alpha_strided_twin16(
            src,
            src_stride.trunc::<u32>(),
            dst,
            dst_stride.trunc::<u32>(),
            width,
            height,
            color_key,
            MASK_ARGB4444,
        );
    }
}

/// Pixels whose low 24 bits equal the key's lose their alpha byte. Rows go bottom-up; strides are 32-bit and row offsets are `row * stride` in 32 bits.
/// # Safety
/// `src`/`dst` must be valid for `height` rows of `width` 32-bit pixels.
#[allow(clippy::too_many_arguments)]
pub unsafe fn blt_colorkey_to_alpha_argb8888(
    dst: *mut u8,
    dst_stride: isize,
    src: *const u8,
    src_stride: isize,
    width: u32,
    height: u32,
    color_key: u32,
) {
    let key = color_key & 0xff_ffff;
    for y in (0..height).rev() {
        if width == 0 {
            continue;
        }
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "a pixel loop: offset, read and store under one contract"
        )]
        #[allow(clippy::cast_ptr_alignment, reason = "only read and written unaligned")]
        // SAFETY: the function's contract: every pixel of the `width` x `height` rows at the given strides is
        // addressable in both surfaces, so each offset, read and store below stays inside them.
        unsafe {
            let d = dst.add(y.wrapping_mul(dst_stride.trunc::<u32>()) as usize).cast::<u32>();
            let s = src.add(y.wrapping_mul(src_stride.trunc::<u32>()) as usize).cast::<u32>();
            for x in 0..width as usize {
                let v = s.add(x).read_unaligned();
                let rgb = v & 0xff_ffff;
                d.add(x).write_unaligned(if rgb == key { rgb } else { v });
            }
        }
    }
}

/// Tints ARGB8888 pixels: multiplies each channel (alpha included) by the tint's, `(c * t + 0x80) >> 8`, two channels at a time.
/// # Safety
/// `src`/`dst` must be valid for `height` rows of `width` 32-bit pixels at the given byte strides (which may be negative).
#[allow(clippy::too_many_arguments)]
pub unsafe fn tint_texture_argb8888(
    dst: *mut u8,
    dst_stride: isize,
    src: *const u8,
    src_stride: isize,
    width: u32,
    height: u32,
    tint: u32,
) {
    if width == 0 || height == 0 {
        return;
    }
    let (tb, tg, tr, ta) = (tint & 0xff, (tint >> 8) & 0xff, (tint >> 16) & 0xff, tint >> 24);
    let (mut d, mut s) = (dst, src);
    for _ in 0..height {
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "a pixel loop: offset, read and store under one contract"
        )]
        // SAFETY: the function's contract: every pixel of the `width` x `height` rows at the given strides is
        // addressable in both surfaces, so each offset, read and store below stays inside them.
        unsafe {
            for x in 0..width as usize {
                let v = (s.add(4 * x).cast::<u32>()).read_unaligned();
                let rb = ((v & 0xff) * tb).wrapping_add((v & 0xff_0000).wrapping_mul(tr)).wrapping_add(0x80_0080) >> 8
                    & 0xff_00ff;
                let ga = (((v >> 8) & 0xff) * tg)
                    .wrapping_add(((v >> 8) & 0xff_0000).wrapping_mul(ta))
                    .wrapping_add(0x80_0080)
                    & 0xff00_ff00;
                (d.add(4 * x).cast::<u32>()).write_unaligned(ga | rb);
            }
            d = d.wrapping_offset(dst_stride);
            s = s.wrapping_offset(src_stride);
        }
    }
}

/// Tints RGB888 pixels: `(c * t + 128) >> 8` for the three bytes of each pixel (byte 0 by the tint's low byte, and so on).
/// # Safety
/// `src`/`dst` must be valid for `height` rows of `width` 3-byte pixels.
#[allow(clippy::too_many_arguments)]
pub unsafe fn tint_texture_rgb888(
    dst: *mut u8,
    dst_stride: isize,
    src: *const u8,
    src_stride: isize,
    width: u32,
    height: u32,
    tint: u32,
) {
    if width == 0 || height == 0 {
        return;
    }
    let t = [tint & 0xff, (tint >> 8) & 0xff, (tint >> 16) & 0xff];
    let (mut d, mut s) = (dst, src);
    for _ in 0..height {
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "a pixel loop: offset, read and store under one contract"
        )]
        // SAFETY: the function's contract: every pixel of the `width` x `height` rows at the given strides is
        // addressable in both surfaces, so each offset, read and store below stays inside them.
        unsafe {
            for x in 0..width as usize {
                for (c, tc) in t.iter().enumerate() {
                    *d.add(3 * x + c) = ((u32::from(*s.add(3 * x + c)) * tc + 128) >> 8).trunc::<u8>();
                }
            }
            d = d.wrapping_offset(dst_stride);
            s = s.wrapping_offset(src_stride);
        }
    }
}

/// Tints ARGB4444 pixels: `(c * t + 8) >> 4` per nibble, with the tint's top nibble of each byte.
/// The row skip is `stride - 4 * width` although pixels are 2 bytes, so each row starts `2 * width` bytes before the stride says; this is kept deliberately.
/// # Safety
/// `src`/`dst` must be valid for the rows so walked.
#[allow(clippy::too_many_arguments)]
pub unsafe fn tint_texture_argb4444(
    dst: *mut u8,
    dst_stride: isize,
    src: *const u8,
    src_stride: isize,
    width: u32,
    height: u32,
    tint: u32,
) {
    if width == 0 || height == 0 {
        return;
    }
    let (tb, tg, tr, ta) = ((tint >> 4) & 0xf, (tint >> 12) & 0xf, (tint >> 20) & 0xf, tint >> 28);
    let row_back = 2 * width.wrap::<isize>();
    let (mut d, mut s) = (dst, src);
    for _ in 0..height {
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "a pixel loop: offset, read and store under one contract"
        )]
        // SAFETY: the function's contract: every pixel of the `width` x `height` rows at the given strides is
        // addressable in both surfaces, so each offset, read and store below stays inside them.
        unsafe {
            for x in 0..width as usize {
                let p = u32::from((s.add(2 * x).cast::<u16>()).read_unaligned());
                let br = (((p & 0xf00) * tr) | ((p & 0xf) * tb)).wrapping_add(0x808) & 0xf0f0;
                let ga = (((p & 0xf000) * ta) | ((p & 0xf0) * tg)).wrapping_add(0x808) & 0xf_0f00;
                (d.add(2 * x).cast::<u16>()).write_unaligned(((ga | br) >> 4).trunc::<u16>());
            }
            d = d.wrapping_offset(dst_stride - row_back);
            s = s.wrapping_offset(src_stride - row_back);
        }
    }
}

/// Tints ARGB1555 pixels: `(c * t + 16) >> 5` per 5-bit channel with the tint's top 5 bits of each byte; the alpha bit survives only if the tint's top bit is set. Same row skip as [`tint_texture_argb4444`].
/// # Safety
/// `src`/`dst` must be valid for the rows so walked.
#[allow(clippy::too_many_arguments)]
pub unsafe fn tint_texture_argb1555(
    dst: *mut u8,
    dst_stride: isize,
    src: *const u8,
    src_stride: isize,
    width: u32,
    height: u32,
    tint: u32,
) {
    if width == 0 || height == 0 {
        return;
    }
    let alpha = (tint >> 16) & 0x8000;
    let (tb, tg, tr) = ((tint >> 3) & 0x1f, (tint >> 11) & 0x1f, (tint >> 19) & 0x1f);
    let row_back = 2 * width.wrap::<isize>();
    let (mut d, mut s) = (dst, src);
    for _ in 0..height {
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "a pixel loop: offset, read and store under one contract"
        )]
        // SAFETY: the function's contract: every pixel of the `width` x `height` rows at the given strides is
        // addressable in both surfaces, so each offset, read and store below stays inside them.
        unsafe {
            for x in 0..width as usize {
                let p = u32::from((s.add(2 * x).cast::<u16>()).read_unaligned());
                let br = (((p & 0x7c00) * tr) | ((p & 0x1f) * tb)).wrapping_add(0x4010) & 0xf_83e0;
                let g = ((p & 0x3e0) * tg).wrapping_add(0x200) & 0x7c00;
                (d.add(2 * x).cast::<u16>()).write_unaligned(((g | br) >> 5 | (p & alpha)).trunc::<u16>());
            }
            d = d.wrapping_offset(dst_stride - row_back);
            s = s.wrapping_offset(src_stride - row_back);
        }
    }
}

/// A DXT endpoint color (RGB565) tinted the way both DXT functions do it:
/// `(c * t + 32) >> 6` for red and green and `(c * t + 16) >> 6` for blue,
/// with 5-bit tint channels, so a full tint halves the color.
#[inline]
fn tint_565(c: u32, tr: u32, tg: u32, tb: u32) -> u32 {
    let rb = (((c & 0xf800) * tr) | ((c & 0x1f) * tb)).wrapping_add(0x1_0010) & 0x3e_03c0;
    let g = ((c & 0x7e0) * tg).wrapping_add(0x400) & 0xf800;
    (rb | g) >> 6
}

/// The index bits after swapping the endpoints of a three-color block:
/// 0 and 1 trade places, 2 and 3 stay.
#[inline]
fn swap_three_color(indices: u32) -> u32 {
    ((indices >> 1) & 0x5555_5555) ^ indices ^ 0x5555_5555
}

/// Tints both endpoints of every 4×4 block and keeps the block in its mode: when the tinted endpoints would change order they are swapped and the index bits remapped (all bits inverted in four-color blocks; 0↔1 in three-color blocks); equal endpoints in a four-color block zero the indices. `width` and `height` are in pixels, strides in bytes per block row.
/// # Safety
/// `src`/`dst` must be valid for `height / 4` rows of `width / 4` 8-byte blocks.
#[allow(clippy::too_many_arguments)]
pub unsafe fn tint_texture_dxt1(
    dst: *mut u8,
    dst_stride: isize,
    src: *const u8,
    src_stride: isize,
    width: u32,
    height: u32,
    tint: u32,
) {
    let (bw, bh) = (width >> 2, height >> 2);
    if bw == 0 || bh == 0 {
        return;
    }
    let (tr, tg, tb) = ((tint >> 19) & 0x1f, (tint >> 11) & 0x1f, (tint >> 3) & 0x1f);
    let (mut d, mut s) = (dst, src);
    for _ in 0..bh {
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "a pixel loop: offset, read and store under one contract"
        )]
        // SAFETY: the function's contract: every pixel of the `width` x `height` rows at the given strides is
        // addressable in both surfaces, so each offset, read and store below stays inside them.
        unsafe {
            for k in 0..bw as usize {
                let sb = s.add(8 * k);
                let db = d.add(8 * k);
                let c0 = u32::from((sb.cast::<u16>()).read_unaligned());
                let c1 = u32::from((sb.add(2).cast::<u16>()).read_unaligned());
                let t0 = tint_565(c0, tr, tg, tb);
                let t1 = tint_565(c1, tr, tg, tb);
                let mut idx = (sb.add(4).cast::<u32>()).read_unaligned();
                let (e0, e1) = if c0 > c1 {
                    if t0 < t1 {
                        idx = !idx;
                        (t1, t0)
                    } else {
                        if t0 == t1 {
                            idx = 0;
                        }
                        (t0, t1)
                    }
                } else if t0 > t1 {
                    idx = swap_three_color(idx);
                    (t1, t0)
                } else {
                    (t0, t1)
                };
                (db.cast::<u16>()).write_unaligned(e0.trunc::<u16>());
                (db.add(2).cast::<u16>()).write_unaligned(e1.trunc::<u16>());
                (db.add(4).cast::<u32>()).write_unaligned(idx);
            }
            d = d.wrapping_offset(dst_stride);
            s = s.wrapping_offset(src_stride);
        }
    }
}

/// Tints 16-byte blocks (8 bytes of alpha, then a DXT1 color block) using the DXT1 rules, with these differences: the alpha half is copied, the endpoint swap is undone so both endpoints end up tinted in their original order, and the color index word is replaced by the block's second alpha word, remapped by the same rules. Width and height in pixels, strides in bytes per block row.
/// # Safety
/// `src`/`dst` must be valid for `height / 4` rows of `width / 4` 16-byte blocks.
#[allow(clippy::too_many_arguments)]
pub unsafe fn tint_texture_dxt2345(
    dst: *mut u8,
    dst_stride: isize,
    src: *const u8,
    src_stride: isize,
    width: u32,
    height: u32,
    tint: u32,
) {
    let (bw, bh) = (width >> 2, height >> 2);
    if bw == 0 || bh == 0 {
        return;
    }
    let (tr, tg, tb) = ((tint >> 19) & 0x1f, (tint >> 11) & 0x1f, (tint >> 3) & 0x1f);
    let (mut d, mut s) = (dst, src);
    for _ in 0..bh {
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "a pixel loop: offset, read and store under one contract"
        )]
        // SAFETY: the function's contract: every pixel of the `width` x `height` rows at the given strides is
        // addressable in both surfaces, so each offset, read and store below stays inside them.
        unsafe {
            for k in 0..bw as usize {
                let sb = s.add(16 * k);
                let db = d.add(16 * k);
                let c0 = u32::from((sb.add(8).cast::<u16>()).read_unaligned());
                let c1 = u32::from((sb.add(10).cast::<u16>()).read_unaligned());
                let t0 = tint_565(c0, tr, tg, tb);
                let t1 = tint_565(c1, tr, tg, tb);
                let alpha0 = (sb.cast::<u32>()).read_unaligned();
                let mut idx = (sb.add(4).cast::<u32>()).read_unaligned();
                (db.cast::<u32>()).write_unaligned(alpha0);
                (db.add(4).cast::<u32>()).write_unaligned((sb.add(4).cast::<u32>()).read_unaligned());
                if c0 > c1 {
                    if t0 < t1 {
                        idx = !idx;
                    } else if t0 == t1 {
                        idx = 0;
                    }
                } else if t0 > t1 {
                    idx = swap_three_color(idx);
                }
                (db.add(8).cast::<u16>()).write_unaligned(t0.trunc::<u16>());
                (db.add(10).cast::<u16>()).write_unaligned(t1.trunc::<u16>());
                (db.add(12).cast::<u32>()).write_unaligned(idx);
            }
            d = d.wrapping_offset(dst_stride);
            s = s.wrapping_offset(src_stride);
        }
    }
}

/// Writes a 4×4 block of 16-bit pixels, pixel `i` (row-major) being `palette[(indices >> 2i) & 3]`; `stride` is in bytes. The DXT1 decoders in this module use it.
/// # Safety
/// `dst` must be valid for 4 rows of 4 pixels at `stride`.
pub unsafe fn expand_2_u16(dst: *mut u16, stride: isize, indices: u32, palette: &[u16; 4]) {
    for row in 0..4 {
        #[allow(
            clippy::multiple_unsafe_ops_per_block,
            reason = "a pixel loop: offset, read and store under one contract"
        )]
        #[allow(clippy::cast_ptr_alignment, reason = "only written unaligned")]
        // SAFETY: the function's contract: every pixel of the `width` x `height` rows at the given strides is
        // addressable in both surfaces, so each offset, read and store below stays inside them.
        unsafe {
            let p = (dst.cast::<u8>()).wrapping_offset(row as isize * stride).cast::<u16>();
            for col in 0..4 {
                let shift = 2 * (4 * row + col);
                p.add(col.wrap::<usize>()).write_unaligned(palette[((indices >> shift) & 3) as usize]);
            }
        }
    }
}

/// The 565 → X8R8G8B8 expansion both ARGB8888 DXT decoders inline: red and blue `<< 3 | >> 2`,
/// green `<< 2 | >> 4`, alpha 0 (`(c << 3 | c << 8) & 0xf800f8`, `(c & 0x7e0) << 5 | (c &
/// 0x7e0) >> 1 & 0x300`, `+ (rb >> 5 & 0x70007)`).
fn dxt_565_to_x888(c: u16) -> u32 {
    let c = u32::from(c);
    let g = c & 0x7e0;
    let rb = (c << 3 | c << 8) & 0x00f8_00f8;
    (g << 5 | (g >> 1) & 0x300 | rb).wrapping_add(rb >> 5 & 0x0007_0007)
}

/// Writes one 4x4 block of u32 pixels (`dst` at byte `at`, rows `pitch` bytes apart); pixel
/// `i` is `colors[i]`. Pixels outside `dst` are skipped (the original writes past the surface).
fn dxt_write_block(dst: &mut [u8], at: usize, pitch: usize, colors: &[u32; 16]) {
    for row in 0..4 {
        for col in 0..4 {
            let o = at + row * pitch + col * 4;
            if let Some(d) = dst.get_mut(o..o + 4) {
                d.copy_from_slice(&colors[row * 4 + col].to_le_bytes());
            }
        }
    }
}

/// Decodes DXT1 blocks to ARGB8888: `(dst, dst_pitch, src, src_blocks_per_row, blocks_w, blocks_h)`. Colors 0 and 1 are opaque. With c0 > c1 the two other colors are thirds, computed as `* 171 + * 85 + 0x800080 >> 8` per channel pair (alpha too, so they stay opaque); otherwise color 2 is the rounded-up average and color 3 is transparent black. Nothing is written for `blocks_w == 0`.
pub fn convert_texture_dxt1_to_argb8888(
    dst: &mut [u8],
    dst_pitch: usize,
    src: &[u8],
    src_blocks: u32,
    blocks_w: u32,
    blocks_h: u32,
) {
    if blocks_w == 0 {
        return;
    }
    for by in 0..blocks_h as usize {
        for bx in 0..blocks_w as usize {
            let s = (by * src_blocks as usize + bx) * 8;
            let Some(b) = src.get(s..s + 8) else { return };
            let (c0, c1) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
            let (e0, e1) = (dxt_565_to_x888(c0), dxt_565_to_x888(c1));
            let (a0, a1) = (e0.wrapping_sub(0x0100_0000), e1.wrapping_sub(0x0100_0000));
            let mut pal = [a0, a1, 0, 0];
            if c0 > c1 {
                let (rb1, rb0) = (e1 & 0x00ff_00ff, e0 & 0x00ff_00ff);
                let (ag1, ag0) = (a1 >> 8 & 0x00ff_00ff, a0 >> 8 & 0x00ff_00ff);
                let mix =
                    |x: u32, y: u32| x.wrapping_mul(85).wrapping_add(y.wrapping_mul(171)).wrapping_add(0x0080_0080);
                pal[2] = mix(rb1, rb0) >> 8 & 0x00ff_00ff | mix(ag1, ag0) & 0xff00_ff00;
                pal[3] = mix(rb0, rb1) >> 8 & 0x00ff_00ff | mix(ag0, ag1) & 0xff00_ff00;
            } else {
                pal[2] = (a0 | e1).wrapping_sub((e0 ^ e1) >> 1 & 0x007f_7f7f);
            }
            let idx = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
            let colors: [u32; 16] = std::array::from_fn(|i| pal[(idx >> (2 * i) & 3) as usize]);
            dxt_write_block(dst, by * 4 * dst_pitch + bx * 16, dst_pitch, &colors);
        }
    }
}

/// Converts DXT3 texture data to ARGB8888. Works like the DXT1 path but on 16-byte blocks: the colors are computed with alpha 0 (the green of the interpolated thirds is masked with `0x100_ff00`, and the midpoint average uses `0x7f7f7f7f`), then each pixel's 4-bit alpha, multiplied by 0x11, is added into the top byte.
pub fn convert_texture_dxt3_to_argb8888(
    dst: &mut [u8],
    dst_pitch: usize,
    src: &[u8],
    src_blocks: u32,
    blocks_w: u32,
    blocks_h: u32,
) {
    if blocks_w == 0 {
        return;
    }
    for by in 0..blocks_h as usize {
        for bx in 0..blocks_w as usize {
            let s = (by * src_blocks as usize + bx) * 16;
            let Some(b) = src.get(s..s + 16) else { return };
            let (c0, c1) = (u16::from_le_bytes([b[8], b[9]]), u16::from_le_bytes([b[10], b[11]]));
            let (e0, e1) = (dxt_565_to_x888(c0), dxt_565_to_x888(c1));
            let mut pal = [e0, e1, 0, 0];
            if c0 > c1 {
                let g = |c: u16| {
                    let g = u32::from(c) & 0x7e0;
                    (g >> 1 & 0x300 | g << 5) >> 8
                };
                let (rb1, rb0, g1, g0) = (e1 & 0x00ff_00ff, e0 & 0x00ff_00ff, g(c1), g(c0));
                let mix =
                    |x: u32, y: u32| x.wrapping_mul(85).wrapping_add(y.wrapping_mul(171)).wrapping_add(0x0080_0080);
                pal[2] = mix(rb1, rb0) >> 8 & 0x00ff_00ff | mix(g1, g0) & 0x0100_ff00;
                pal[3] = mix(rb0, rb1) >> 8 & 0x00ff_00ff | mix(g0, g1) & 0x0100_ff00;
            } else {
                pal[2] = (e1 | e0).wrapping_sub((e1 ^ e0) >> 1 & 0x7f7f_7f7f);
            }
            let alpha = u64::from_le_bytes(b[0..8].try_into().expect("8 bytes"));
            let idx = u32::from_le_bytes([b[12], b[13], b[14], b[15]]);
            let colors: [u32; 16] = std::array::from_fn(|i| {
                let a = (alpha >> (4 * i) & 0xf) as u32 * 0x11;
                pal[(idx >> (2 * i) & 3) as usize].wrapping_add(a << 24)
            });
            dxt_write_block(dst, by * 4 * dst_pitch + bx * 16, dst_pitch, &colors);
        }
    }
}

#[cfg(test)]
mod dxt_tests {
    use super::*;

    /// 565 white and black: c0 > c1, so the thirds 0xffaaaaaa / 0xff555555, opaque.
    #[test]
    fn dxt1_four_color_block() {
        let mut src = vec![0xff, 0xff, 0x00, 0x00];
        src.extend_from_slice(&0b11_10_01_00u32.to_le_bytes());
        let mut dst = vec![0u8; 4 * 16];
        convert_texture_dxt1_to_argb8888(&mut dst, 16, &src, 1, 1, 1);
        let px = |i: usize| u32::from_le_bytes(dst[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!([px(0), px(1), px(2), px(3)], [0xffff_ffff, 0xff00_0000, 0xffaa_aaaa, 0xff55_5555]);
        assert_eq!(px(4), 0xffff_ffff, "the second row's indices are 0");
    }

    /// c0 <= c1: color 2 the rounded-up average, color 3 transparent black.
    #[test]
    fn dxt1_three_color_block() {
        let mut src = vec![0x00, 0x00, 0xff, 0xff];
        src.extend_from_slice(&0b11_10u32.to_le_bytes());
        let mut dst = vec![0u8; 4 * 16];
        convert_texture_dxt1_to_argb8888(&mut dst, 16, &src, 1, 1, 1);
        let px = |i: usize| u32::from_le_bytes(dst[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!([px(0), px(1)], [0xff80_8080, 0]);
    }

    /// DXT3: pixel i's alpha nibble `n` gives `n * 0x11` in the top byte of an alpha-0 color.
    #[test]
    fn dxt3_alpha_nibbles() {
        let mut src = vec![0u8; 16];
        src[0] = 0xf3; // pixel 0 alpha 3, pixel 1 alpha 15
        src[8] = 0xff;
        src[9] = 0xff; // c0 white, c1 black, indices 0
        let mut dst = vec![0u8; 4 * 16];
        convert_texture_dxt3_to_argb8888(&mut dst, 16, &src, 1, 1, 1);
        let px = |i: usize| u32::from_le_bytes(dst[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!([px(0), px(1), px(2)], [0x33ff_ffff, 0xffff_ffff, 0x00ff_ffff]);
    }
}
