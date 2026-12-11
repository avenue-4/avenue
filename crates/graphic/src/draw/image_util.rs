//! Helpers for the `SimGL` buffer cache: when a buffer is uploaded as a texture, they turn the pixels that match its transparent color into transparent pixels.
//! This is a minimal private version for the buffer cache's refresh path; the full image utilities live in the blt module.
//! A pixel `p` whose color bits equal the key's (`p & mask == key & mask`) is written as `p & mask` (alpha bits cleared, color kept); every other pixel is copied as is.
//! The 16-bit versions go through [`ConvertColorKeyToAlphaStridedTwin16`], which handles two pixels per 32-bit word and the odd last one alone, with the same result per pixel.
//! Rows are written bottom-up and row offsets are 32-bit products; neither matters for valid inputs.

/// ConvertColorKeyToAlphaStridedTwin16(src, srcStride, dst, dstStride, w,
/// h, key, mask) with `mask` = 0x7FFF7FFF or 0x0FFF0FFF.
///
/// # Safety
/// `src` must address `height` rows of `width` 16-bit pixels `src_stride`
/// bytes apart, and `dst` the same with `dst_stride`.
use framework::cast::*;
unsafe fn colorkey_to_alpha_16(
    dst: *mut u8,
    dst_stride: u32,
    src: *const u8,
    src_stride: u32,
    width: u32,
    height: u32,
    key: u32,
    mask: u32,
) {
    let mask16 = mask & 0xffff;
    let key16 = key & mask16;
    for row in (0..height).rev() {
        // SAFETY: in the function's contract: row `row` of the source is addressable (`height` rows at `src_stride`).
        let s = unsafe { src.add(row.wrapping_mul(src_stride) as usize) };
        // SAFETY: in the function's contract: row `row` of the destination is addressable (`height` rows at
        // `dst_stride`).
        let d = unsafe { dst.add(row.wrapping_mul(dst_stride) as usize) };
        for x in 0..width as usize {
            #[allow(
                clippy::multiple_unsafe_ops_per_block,
                reason = "a pixel step: offsets, read and store under one contract"
            )]
            // SAFETY: the function's contract: `height` rows of `width` 16-bit pixels at each stride are addressable,
            // so each offset, read and store stays inside the surfaces.
            unsafe {
                let p = u32::from((s.add(x * 2).cast::<u16>()).read_unaligned());
                let v = if p & mask16 == key16 { p & mask16 } else { p };
                (d.add(x * 2).cast::<u16>()).write_unaligned(v.trunc::<u16>());
            }
        }
    }
}

/// `BltColorkeyToAlpha_ARGB1555(void`* dst, long dstStride, const void*
/// src, long srcStride, unsigned w, unsigned h, unsigned key).
///
/// # Safety
/// As [`colorkey_to_alpha_16`].
pub(crate) unsafe fn blt_colorkey_to_alpha_argb1555(
    dst: *mut u8,
    dst_stride: i64,
    src: *const u8,
    src_stride: i64,
    width: u32,
    height: u32,
    key: u32,
) {
    // SAFETY: this function's contract (same surfaces, strides and size) is what `colorkey_to_alpha_16` requires.
    unsafe {
        colorkey_to_alpha_16(
            dst,
            dst_stride.trunc::<u32>(),
            src,
            src_stride.trunc::<u32>(),
            width,
            height,
            key,
            0x7fff_7fff,
        );
    }
}

/// `BltColorkeyToAlpha_ARGB4444`.
///
/// # Safety
/// As [`colorkey_to_alpha_16`].
pub(crate) unsafe fn blt_colorkey_to_alpha_argb4444(
    dst: *mut u8,
    dst_stride: i64,
    src: *const u8,
    src_stride: i64,
    width: u32,
    height: u32,
    key: u32,
) {
    // SAFETY: this function's contract (same surfaces, strides and size) is what `colorkey_to_alpha_16` requires.
    unsafe {
        colorkey_to_alpha_16(
            dst,
            dst_stride.trunc::<u32>(),
            src,
            src_stride.trunc::<u32>(),
            width,
            height,
            key,
            0x0fff_0fff,
        );
    }
}

/// `BltColorkeyToAlpha_ARGB8888`: the key is compared on the low 24 bits.
///
/// # Safety
/// `src`/`dst` must address `height` rows of `width` 32-bit pixels, their
/// strides apart.
pub(crate) unsafe fn blt_colorkey_to_alpha_argb8888(
    dst: *mut u8,
    dst_stride: i64,
    src: *const u8,
    src_stride: i64,
    width: u32,
    height: u32,
    key: u32,
) {
    let key24 = key & 0x00ff_ffff;
    for row in (0..height).rev() {
        // SAFETY: in the function's contract: row `row` of the source is addressable.
        let s = unsafe { src.add(row.wrapping_mul(src_stride.trunc::<u32>()) as usize) };
        // SAFETY: in the function's contract: row `row` of the destination is addressable.
        let d = unsafe { dst.add(row.wrapping_mul(dst_stride.trunc::<u32>()) as usize) };
        for x in 0..width as usize {
            #[allow(
                clippy::multiple_unsafe_ops_per_block,
                reason = "a pixel step: offsets, read and store under one contract"
            )]
            // SAFETY: the function's contract: `height` rows of `width` 32-bit pixels at each stride are addressable,
            // so each offset, read and store stays inside the surfaces.
            unsafe {
                let p = (s.add(x * 4).cast::<u32>()).read_unaligned();
                let v = p & 0x00ff_ffff;
                (d.add(x * 4).cast::<u32>()).write_unaligned(if v == key24 { v } else { p });
            }
        }
    }
}
