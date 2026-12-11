//! Blit-rect converter for one (destination, source, color-key) combination. There are 72 such instances, and a dispatch table selects one for each pixel-format pair used by the no-clip buffer blit.
//!
//! All instances share the template below:
//!
//! * a pixel whose `src & srcColorMask` equals the (pre-masked) key is skipped when the color-key variant runs;
//! * each channel is moved from its source mask to its destination mask, truncating when the destination is narrower and replicating the high bits when it is wider (e.g. 5→8 bits: `v << 3 | v >> 2`);
//! * a source without alpha produces opaque alpha;
//! * a destination without alpha still gets its spare high bits set, so RGB555 → RGB555 writes `*dst = *src | 0x8000`.
//!
//! Each (dst, src, key) combination is covered by the buffer blit tests.

use crate::color_type::{BLITTER_FORMATS, RGBFormat, blitter_index};
use crate::surface::{BltInfo, BufferSurfaceDesc};
use framework::cast::*;

#[inline]
fn bits_of(mask: u32) -> u32 {
    mask.count_ones()
}

/// Moves one channel from `src_mask` to `dst_mask`.
#[inline]
fn convert_channel(pixel: u32, src_mask: u32, dst_mask: u32) -> u32 {
    if dst_mask == 0 {
        return 0;
    }
    let dbits = bits_of(dst_mask);
    let dshift = dst_mask.trailing_zeros();
    if src_mask == 0 {
        return dst_mask;
    }
    let sbits = bits_of(src_mask);
    let v = (pixel & src_mask) >> src_mask.trailing_zeros();
    let out = if dbits <= sbits {
        v >> (sbits - dbits)
    } else {
        let mut acc: u64 = 0;
        let mut filled = 0;
        while filled < dbits {
            acc = (acc << sbits) | u64::from(v);
            filled += sbits;
        }
        (acc >> (filled - dbits)).trunc::<u32>()
    };
    (out << dshift) & dst_mask
}

/// Converts one pixel value from `src` to `dst` format.
#[inline]
pub fn convert_pixel(pixel: u32, src: RGBFormat, dst: RGBFormat) -> u32 {
    let mut out = convert_channel(pixel, src.red, dst.red)
        | convert_channel(pixel, src.green, dst.green)
        | convert_channel(pixel, src.blue, dst.blue);
    if dst.alpha != 0 {
        out |= convert_channel(pixel, src.alpha, dst.alpha);
    } else {
        // Spare bits of an alpha-less destination are written as ones.
        let used = dst.red | dst.green | dst.blue;
        let full = if dst.bytes == 2 { 0xFFFF } else { 0xFFFF_FFFF };
        out |= full & !used;
    }
    out
}

/// Reads one pixel of `bytes` (2, else 4) bytes at `off`, in the machine's byte order and without
/// alignment: what the original's unaligned `*(u16*)`/`*(u32*)` loads give.
#[inline]
fn get_px(buf: &[u8], off: usize, bytes: u32) -> u32 {
    if bytes == 2 {
        u32::from(u16::from_ne_bytes([buf[off], buf[off + 1]]))
    } else {
        u32::from_ne_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    }
}

/// The store matching [`get_px`] (a 2-byte pixel keeps the low 16 bits of `v`).
#[inline]
fn put_px(buf: &mut [u8], off: usize, bytes: u32, v: u32) {
    if bytes == 2 {
        buf[off..off + 2].copy_from_slice(&(v.trunc::<u16>()).to_ne_bytes());
    } else {
        buf[off..off + 4].copy_from_slice(&v.to_ne_bytes());
    }
}

/// The byte range `[lo, hi)` (relative to `bits`) that `height` rows of `width` pixels of `bytes`
/// bytes, `stride` bytes apart, touch. `lo` is negative (or 0) when the rows walk bottom-up.
fn row_span(width: u32, height: u32, stride: isize, bytes: u32) -> (isize, isize) {
    let last = (height.wrap::<isize>() - 1) * stride;
    let row_len = width.wrap::<isize>() * bytes.wrap::<isize>();
    (last.min(0), last.max(0) + row_len)
}

/// One blitter instance: the formats of a gTexConvVector entry.
#[derive(Clone, Copy, Debug)]
pub struct Blitter {
    pub dst: RGBFormat,
    pub src: RGBFormat,
    pub color_key: bool,
    /// Exists only in Avenue: the destination is the UI layer and the source is not.
    /// Written pixels get alpha 0xFF, so a copy is always opaque; the source's alpha byte is not
    /// treated as coverage. Set by `blt_rect`.
    pub force_opaque: bool,
}

impl Blitter {
    /// BltRect(width, height, dst, src, info). Like the original it walks
    /// `height` rows of `width` pixels with do/while loops, so both must be
    /// at least 1; callers clip first.
    ///
    /// Distinct surfaces are viewed as byte slices (one `unsafe` in this function) and blitted by
    /// the safe [`blt_rect_slices`](Self::blt_rect_slices). Two surfaces whose rows overlap (a blit
    /// inside one buffer) keep the pixel-by-pixel pointer walk, whose reads see what earlier
    /// writes of the same call stored, exactly as the original's loop does.
    ///
    /// # Safety
    /// `dst.bits`/`src.bits` must address `height` rows of `width` pixels
    /// each, `stride` bytes apart (strides may be negative).
    pub unsafe fn blt_rect(
        &self,
        width: u32,
        height: u32,
        dst: &BufferSurfaceDesc,
        src: &BufferSurfaceDesc,
        info: &BltInfo,
    ) {
        debug_assert!(width > 0 && height > 0);
        let this = Blitter { force_opaque: dst.layer && !src.layer && self.dst.bytes == 4, ..*self };
        let self_ = &this;
        let (dlo, dhi) = row_span(width, height, dst.stride, self_.dst.bytes);
        let (slo, shi) = row_span(width, height, src.stride, self_.src.bytes);
        let d0 = dst.bits as isize + dlo;
        let s0 = src.bits as isize + slo;
        let overlap = d0 < s0 + (shi - slo) && s0 < d0 + (dhi - dlo);
        if overlap {
            // SAFETY: the caller's contract.
            unsafe { self_.blt_rect_overlapping(width, height, dst, src, info) };
            return;
        }
        // SAFETY: by the caller's contract the rows are addressable, so the whole byte span from
        // the first to the last touched byte is valid memory of one surface; the two spans do not
        // overlap (checked above), so the `&mut` and the `&` are disjoint.
        let dp = unsafe { dst.bits.offset(dlo) };
        // SAFETY: as above, the first touched byte of the source.
        let sp = unsafe { src.bits.offset(slo) };
        // SAFETY: as above, `dhi - dlo` bytes of the destination span.
        let d = unsafe { std::slice::from_raw_parts_mut(dp, (dhi - dlo).cast_unsigned()) };
        // SAFETY: as above, `shi - slo` bytes of the source span, disjoint from `d`.
        let s = unsafe { std::slice::from_raw_parts(sp.cast_const(), (shi - slo).cast_unsigned()) };
        self_.blt_rect_slices(width, height, d, -dlo, dst.stride, s, -slo, src.stride, info);
    }

    /// `BltRect` over byte slices: `d_origin`/`s_origin` is the offset of the first pixel of the
    /// first row, `*_stride` the bytes between rows (negative: bottom-up, the origin then lies
    /// near the end of the slice). Same pixels as the pointer walk, on disjoint buffers; panics
    /// (instead of reading out of bounds) when a row does not fit its slice.
    #[allow(clippy::too_many_arguments)]
    pub fn blt_rect_slices(
        &self,
        width: u32,
        height: u32,
        dst: &mut [u8],
        d_origin: isize,
        d_stride: isize,
        src: &[u8],
        s_origin: isize,
        s_stride: isize,
        info: &BltInfo,
    ) {
        debug_assert!(width > 0 && height > 0);
        let (db, sb) = (self.dst.bytes.wrap::<isize>(), self.src.bytes.wrap::<isize>());
        let key_mask = self.src_key_mask();
        let mut drow = d_origin;
        let mut srow = s_origin;
        for _ in 0..height {
            let (mut d, mut s) = (drow, srow);
            for _ in 0..width {
                let v = get_px(src, s.cast_unsigned(), self.src.bytes);
                let skip = self.color_key && (v & key_mask) == info.color_key;
                if !skip {
                    let o = convert_pixel(v, self.src, self.dst);
                    put_px(dst, d.cast_unsigned(), self.dst.bytes, if self.force_opaque { o | 0xff00_0000 } else { o });
                }
                d += db;
                s += sb;
            }
            drow += d_stride;
            srow += s_stride;
        }
    }

    /// The original's pixel-by-pixel pointer walk: used when source and destination rows
    /// overlap (and as the reference the slice version is tested against).
    ///
    /// # Safety
    /// As [`blt_rect`](Self::blt_rect).
    pub unsafe fn blt_rect_overlapping(
        &self,
        width: u32,
        height: u32,
        dst: &BufferSurfaceDesc,
        src: &BufferSurfaceDesc,
        info: &BltInfo,
    ) {
        let (db, sb) = (self.dst.bytes, self.src.bytes);
        let mut drow = dst.bits;
        let mut srow = src.bits.cast_const();
        for _ in 0..height {
            let mut d = drow;
            let mut s = srow;
            for _ in 0..width {
                // SAFETY: the caller's contract (every touched pixel is addressable).
                #[allow(clippy::multiple_unsafe_ops_per_block)]
                // a pixel step: read, conditional store and the cursor advance under one contract
                // SAFETY: the caller's contract (every touched pixel is addressable): each read, store and cursor
                // step below stays inside the rows `width` x `height` the descriptors cover.
                unsafe {
                    let v = if sb == 2 {
                        u32::from((s.cast::<u16>()).read_unaligned())
                    } else {
                        (s.cast::<u32>()).read_unaligned()
                    };
                    let skip = self.color_key && (v & self.src_key_mask()) == info.color_key;
                    if !skip {
                        let o = convert_pixel(v, self.src, self.dst);
                        let o = if self.force_opaque { o | 0xff00_0000 } else { o };
                        if db == 2 {
                            (d.cast::<u16>()).write_unaligned(o.trunc::<u16>());
                        } else {
                            (d.cast::<u32>()).write_unaligned(o);
                        }
                    }
                    d = d.add(db as usize);
                    s = s.add(sb as usize);
                }
            }
            // SAFETY: as above (the next row, or one past the last).
            unsafe { drow = drow.offset(dst.stride) };
            // SAFETY: as above.
            unsafe { srow = srow.offset(src.stride) };
        }
    }

    /// Bits of a source pixel compared against the key: every bit that is
    /// not alpha (the same values as `d_100a207c0` for types 4..9).
    #[inline]
    fn src_key_mask(&self) -> u32 {
        self.src.red | self.src.green | self.src.blue
    }
}

/// `GetPixelBlitter` / `GetPixelBlitterColorKey`: gTexConvVector[dst][src].
pub fn get_pixel_blitter(dst_type: u32, src_type: u32, color_key: bool) -> Blitter {
    Blitter {
        dst: BLITTER_FORMATS[blitter_index(dst_type)],
        src: BLITTER_FORMATS[blitter_index(src_type)],
        color_key,
        force_opaque: false,
    }
}

/// Compile-time proof that a blitter is plain data.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Blitter>();
};

#[cfg(test)]
mod tests;
