//! Image codec `PNG_*` (av-image/png/pngread.c, pngwrite.c).
//!
//! The codec underneath is the one the game was linked with, libpng 1.0.5 over
//! zlib 1.1.3, vendored and driven by the image layer's C glue
//! ([`crate::codecs`]). That keeps libpng 1.0.5's own idea of what is an error:
//! it rejects unknown critical chunks, a palette image without PLTE, extra
//! compressed data and bad checksums in the stream, but never looks at what
//! follows the image data (no `png_read_end`, so a missing IEND or a bad CRC on
//! the last IDAT goes unnoticed), treats a bad filter byte as "none" and only
//! warns about a misplaced or oversized tRNS.
//!
//! What the image layer adds is the output shape:
//! - gray and palette images stay 8bpp indexed (gray gets a ramp palette,
//!   `i * 255 / (n - 1)` for `n = 1 << min(depth, 8)`), sub-byte depths unpacked;
//! - palette alpha comes from tRNS, gray/RGB tRNS is ignored;
//! - 16-bit samples keep the high byte (`png_set_strip_16`), no gamma handling;
//! - RGB/RGBA/gray+alpha become 32bpp B, G, R, A (alpha 255 when absent).

use crate::codecs;
use crate::info::{GimexImage, GimexInfo};
use framework::cast::*;

/// `PNG_is`: 100 for the full 8-byte signature, 50 when only the first 4 match.
pub fn is(bytes: &[u8]) -> i32 {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let head: Vec<u8> = (0..8).map(|i| bytes.get(i).copied().unwrap_or(0)).collect();
    if head == SIGNATURE {
        100
    } else if head[..4] == SIGNATURE[..4] {
        50
    } else {
        0
    }
}

/// `PNG_open` succeeds with one frame when `png_read_info` does.
pub fn frame_count(bytes: &[u8]) -> i32 {
    codecs::png_open(bytes)
}

/// `PNG_info` (frame 0; the image layer does not check the index for PNG). `alpha_bits`
/// and `channel_bits` are the PNG bit depth (so 16 for 16-bit files, 8 for
/// palette channels); `dpi` is pHYs pixels per meter times the image layer's 1 / 25.4.
pub fn read_info(bytes: &[u8]) -> Option<GimexInfo> {
    codecs::png_info(bytes)
}

/// `PNG_read`: decodes into `dst` with `stride` bytes per row.
pub fn read_pixels(bytes: &[u8], info: &GimexInfo, dst: &mut [u8], stride: i32) -> bool {
    codecs::png_read(bytes, info, dst, stride)
}

pub fn decode(bytes: &[u8]) -> Option<GimexImage> {
    let info = read_info(bytes)?;
    let mut pixels = vec![0u8; info.frame_bytes()?];
    let stride = info.row_bytes().trunc::<i32>();
    read_pixels(bytes, &info, &mut pixels, stride).then_some(GimexImage { info, pixels })
}

/// `PNG_write` + `PNG_write_gimex`: appends one PNG file (the first frame of a
/// writer; see [`crate::writer::Writer`]).
///
/// - 32bpp frames: RGBA when the frame has alpha bits, else RGB, 8-bit.
/// - 8bpp frames: bit depth from `source_bpp` (1, 2, else 4 up to 4 bits, else 8).
///   If every entry of `palette[0..count]` has R = G = B the image is gray (gray +
///   alpha at depth 8 when the frame has alpha bits) and each sample is the
///   index rescaled, `(i * 255 + half) / (2^bits - 1)` with `bits` the clamped
///   `source_bpp` (sub-byte depths then keep the low bits when packed); alpha
///   comes from the palette entry. Otherwise a PLTE of `count` entries (plus a
///   tRNS of `count` alphas with alpha bits) and the indices as they are.
/// - pHYs when `dpi` is non-zero: `(int)(dpi / 0.03937)` per meter (the
///   original's factor), unit meter.
/// - Filters: none for palette or sub-byte images, else libpng's heuristic over
///   all five; IDAT chunks of 8192 bytes.
///
/// A frame without rows (height 0) leaves the file without IDAT and IEND and
/// still reports success, as the original.
pub fn write(out: &mut Vec<u8>, info: &GimexInfo, pixels: &[u8], stride: i32) -> bool {
    write_frame(out, info, pixels, stride).0
}

/// [`write`], plus whether the original's handle counts the frame (it does not
/// after a frame without rows, and so accepts another one).
pub fn write_frame(out: &mut Vec<u8>, info: &GimexInfo, pixels: &[u8], stride: i32) -> (bool, bool) {
    let code = codecs::png_write(out, info, pixels, stride);
    (code != 0, code != 2)
}
