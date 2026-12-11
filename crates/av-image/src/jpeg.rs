//! Image codec `JPG_*` (av-image/jpeg/jpgread.c, jpgwrite.c).
//!
//! The codec underneath is the one the game was linked with, IJG libjpeg 6a,
//! vendored and driven by the image layer's C glue ([`crate::codecs`]).
//! Newer libjpeg descendants do not decode like 6a: libjpeg-turbo smooths
//! vertically subsampled chroma (4:4:0) where 6a replicates it, and fills the
//! missing part of a truncated file differently.
//!
//! The image layer's output shape: gray stays 8bpp with an identity palette; YCbCr/RGB
//! become B, G, R, 255; CMYK/YCCK get the image layer's own conversion
//! (`255 - min(255, c + k)`); files carrying an APP13 "GIMEXARGB" marker are
//! four raw A, R, G, B components.

use crate::codecs;
use crate::info::{GimexImage, GimexInfo};
use framework::cast::*;

/// `JPG_is`: FF D8 FF followed by E0 (JFIF), E1 (Exif) or ED (APP13). JPEG
/// files that start with any other marker are not recognised by probing.
pub fn is(bytes: &[u8]) -> i32 {
    if bytes.len() < 4 {
        // gread() of 4 bytes: nothing read scores 0, a short read compares
        // stack bytes the original never initialised.
        return 0;
    }
    let v = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]).wrapping_add(0x27_0020);
    if v < 14 && (0x2003u32 >> v) & 1 != 0 { 100 } else { 0 }
}

/// `JPG_info`. Like the original it decodes the whole image first, so a file
/// libjpeg cannot decode has no info. `dpi` is the JFIF X density whenever a
/// density unit (any non-zero value) is given.
pub fn read_info(bytes: &[u8]) -> Option<GimexInfo> {
    codecs::jpg_info(bytes)
}

/// `JPG_read`: rows are written while the row index is below `info.height`.
pub fn read_pixels(bytes: &[u8], info: &GimexInfo, dst: &mut [u8], stride: i32) -> bool {
    codecs::jpg_read(bytes, info, dst, stride)
}

pub fn decode(bytes: &[u8]) -> Option<GimexImage> {
    let info = read_info(bytes)?;
    let mut pixels = vec![0u8; info.frame_bytes()?];
    let stride = info.row_bytes().trunc::<i32>();
    read_pixels(bytes, &info, &mut pixels, stride).then_some(GimexImage { info, pixels })
}

/// `JPG_write`: appends one baseline JFIF file.
///
/// Quality `info.quality` when `compression` is set, else 100 (the factory's
/// save path leaves compression 0, so screenshots and thumbnails are q100);
/// `jpeg_set_quality(q, force_baseline)`, libjpeg's defaults otherwise (4:2:0
/// for color). Input: `variant & 1` = 4 raw A, R, G, B components and an APP13
/// "GIMEXARGB" marker; an 8bpp frame whose palette is all gray = 1 gray
/// component (the palette's green); else RGB. JFIF density: `(int)dpi` dots per
/// inch when `dpi` is non-zero, else 1:1 aspect. Returns false, with nothing
/// written, when libjpeg refuses the frame (empty or larger than 65500).
pub fn write(out: &mut Vec<u8>, info: &GimexInfo, pixels: &[u8], stride: i32) -> bool {
    codecs::jpg_write(out, info, pixels, stride)
}
