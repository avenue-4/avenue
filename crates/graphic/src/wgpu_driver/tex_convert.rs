//! Texture formats and texel conversion.
//! The driver keeps three notions of format:
//! - `eGDTextureFormat` + `eGDType`, what the caller's pixels are; they map to a *source* format (`eSupportedSourceFormat`);
//! - `eGDInternalTextureFormat` (0..=7), what the caller asks the texture to be; at device setup each is bound to the best *destination* format the device enumerates;
//! - the destination format (`eSupportedDestFormat`): an index into `S_TEX_FORMATS` for RGB formats, 9 + n for `DXTn`.
//!   Loading a level converts the caller's pixels from the source to the destination format with one of the texel converters. On the Mac the destination formats are the ones handed to the device (`mac_texture_formats`).

/// eSupportedSourceFormat (names from the nsTexelOp converters; byte orders
/// are those of the converters' reads on a little-endian machine).
use framework::cast::*;
pub mod src {
    /// u32 0xAARRGGBB.
    pub const ARGB8: u32 = 0;
    /// u32 0xAABBGGRR (bytes R, G, B, A).
    pub const ABGR8: u32 = 1;
    /// Three bytes B, G, R.
    pub const RGB8: u32 = 2;
    /// Three bytes R, G, B.
    pub const BGR8: u32 = 3;
    /// u16 0xARGB.
    pub const ARGB4: u32 = 4;
    /// u16 0xABGR.
    pub const ABGR4: u32 = 5;
    /// u16 A1 R5 G5 B5.
    pub const A1RGB5: u32 = 6;
    /// u16 A1 B5 G5 R5.
    pub const A1BGR5: u32 = 7;
    /// u16 R5 G6 B5.
    pub const RGB565: u32 = 8;
    /// u16 B5 G6 R5.
    pub const BGR565: u32 = 9;
    pub const DXT1: u32 = 10;
    pub const DXT2: u32 = 11;
    pub const DXT3: u32 = 12;
    pub const DXT4: u32 = 13;
    pub const DXT5: u32 = 14;
}

/// eSupportedDestFormat.
pub mod dest {
    pub const RGB888: u32 = 0;
    pub const ARGB8888: u32 = 1;
    pub const XRGB8888: u32 = 2;
    pub const RGB565: u32 = 3;
    pub const XRGB1555: u32 = 4;
    pub const ARGB1555: u32 = 5;
    pub const XRGB4444: u32 = 6;
    pub const ARGB4444: u32 = 7;
    pub const A8: u32 = 8;
    pub const DXT1: u32 = 9;
    pub const DXT2: u32 = 10;
    pub const DXT3: u32 = 11;
    pub const DXT4: u32 = 12;
    pub const DXT5: u32 = 13;
}

/// `s_texFormats`: {bit count, A, R, G, B} of the RGB destination formats,
/// matched exactly by `SurfaceFormatEnumerator`.
pub const TEX_FORMATS: [[u32; 5]; 9] = [
    [24, 0, 0xff0000, 0xff00, 0xff],
    [32, 0xff00_0000, 0xff0000, 0xff00, 0xff],
    [32, 0, 0xff0000, 0xff00, 0xff],
    [16, 0, 0xf800, 0x7e0, 0x1f],
    [16, 0, 0x7c00, 0x3e0, 0x1f],
    [16, 0x8000, 0x7c00, 0x3e0, 0x1f],
    [16, 0, 0xf00, 0xf0, 0xf],
    [16, 0xf000, 0xf00, 0xf0, 0xf],
    [16, 0xff, 0, 0, 0],
];

/// Internal formats a DXT internal format falls back to when the device has
/// no DXT surface (the three ints after `nsTexelOp::convert_B5_to_B_of_RGB565`).
pub const DXT_FALLBACK_INTERNAL: [u32; 3] = [3, 2, 2];

/// `nSGLDX7::TranslateGDFormatToSourceFormat(eGDTextureFormat`, eGDType).
pub fn translate_gd_format_to_source(format: u32, data_type: u32) -> Option<u32> {
    match data_type {
        0 | 1 => match format {
            7 | 8 => Some(src::DXT1),
            0 => Some(src::BGR8),
            1 => Some(src::ABGR8),
            2 => Some(src::RGB8),
            3 => Some(src::ARGB8),
            9 => Some(src::DXT3),
            10 => Some(src::DXT5),
            _ => None,
        },
        14 => match format {
            0 => Some(src::BGR565),
            2 => Some(src::RGB565),
            _ => None,
        },
        10 => match format {
            1 => Some(src::A1BGR5),
            3 => Some(src::A1RGB5),
            _ => None,
        },
        13 => match format {
            1 => Some(src::ABGR4),
            3 => Some(src::ARGB4),
            _ => None,
        },
        _ => None,
    }
}

/// `nSGLDX7::GetSourceFormatNumBits`.
pub fn source_format_num_bits(source: u32) -> u32 {
    match source {
        0 | 1 => 32,
        2 | 3 => 24,
        4..=9 => 16,
        10 => 4,
        12 | 14 => 8,
        _ => 0,
    }
}

/// DDPIXELFORMAT (32 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DdPixelFormat {
    pub size: u32,
    pub flags: u32,
    pub fourcc: u32,
    pub bits: u32,
    pub r: u32,
    pub g: u32,
    pub b: u32,
    pub a: u32,
}

/// `DDPF_ALPHAPIXELS`
pub const DDPF_ALPHAPIXELS: u32 = 0x1;
/// `DDPF_FOURCC`
pub const DDPF_FOURCC: u32 = 0x4;
/// `DDPF_RGB`
pub const DDPF_RGB: u32 = 0x40;

/// 'DXT1' … 'DXT5' as little-endian `FourCC` codes.
pub const fn fourcc_dxt(n: u32) -> u32 {
    0x0054_5844 | ((0x30 + n) << 24)
}

/// The texture formats the Mac device enumerates
/// (`MacOpenGL::InitializeOpenGL)`: ARGB4444 and ARGB1555, XRGB8888 and
/// ARGB8888 above 16-bit screen depth, DXT1/2/3/5 with
/// `GL_ARB_texture_compression`.
pub fn mac_texture_formats(depth: u32, compression: bool) -> Vec<DdPixelFormat> {
    let rgb = |flags, bits, r, g, b, a| DdPixelFormat { size: 32, flags, fourcc: 0, bits, r, g, b, a };
    let mut v = vec![rgb(0x41, 16, 0x0f00, 0x00f0, 0x000f, 0xf000), rgb(0x41, 16, 0x7c00, 0x03e0, 0x001f, 0x8000)];
    if depth >= 17 {
        v.push(rgb(0x40, 32, 0xff0000, 0xff00, 0xff, 0));
        v.push(rgb(0x41, 32, 0xff0000, 0xff00, 0xff, 0xff00_0000));
    }
    if compression {
        for n in [1, 2, 3, 5] {
            v.push(DdPixelFormat { size: 32, flags: DDPF_FOURCC, fourcc: fourcc_dxt(n), ..Default::default() });
        }
    }
    v
}

/// `nSGLDX7::cDXTextureFormatInfo` (40 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormatInfo {
    pub a_mask: u32,
    pub r_mask: u32,
    pub g_mask: u32,
    pub b_mask: u32,
    pub flags: u32,
    pub fourcc: u32,
    pub bits: u32,
    /// Number of set bits in the R, G and B masks.
    pub color_bits: u32,
    /// Number of set bits in the alpha mask.
    pub alpha_bits: u32,
    /// eSupportedDestFormat.
    pub dest: u32,
}

impl FormatInfo {
    /// The DDPIXELFORMAT `cTextureManager::CreateD3DTexture` builds from it.
    pub fn pixel_format(&self) -> DdPixelFormat {
        DdPixelFormat {
            size: 32,
            flags: self.flags,
            fourcc: self.fourcc,
            bits: self.bits,
            r: self.r_mask,
            g: self.g_mask,
            b: self.b_mask,
            a: self.a_mask,
        }
    }

    /// The ten 32-bit fields in memory order.
    pub fn words(&self) -> [i32; 10] {
        [
            self.a_mask.cast_signed(),
            self.r_mask.cast_signed(),
            self.g_mask.cast_signed(),
            self.b_mask.cast_signed(),
            self.flags.cast_signed(),
            self.fourcc.cast_signed(),
            self.bits.cast_signed(),
            self.color_bits.cast_signed(),
            self.alpha_bits.cast_signed(),
            self.dest.cast_signed(),
        ]
    }
}

/// `SurfaceFormatEnumerator`: the format info for one enumerated texture format, or `None` when the format is skipped.
/// `dxt_seen` is the enumeration context's flag, set by any `DXTn` format.
pub fn surface_format_enumerator(pf: &DdPixelFormat, dxt_seen: &mut bool) -> Option<FormatInfo> {
    let info = |dest| FormatInfo {
        a_mask: pf.a,
        r_mask: pf.r,
        g_mask: pf.g,
        b_mask: pf.b,
        flags: pf.flags,
        fourcc: pf.fourcc,
        bits: pf.bits,
        color_bits: (pf.r | pf.g | pf.b).count_ones(),
        alpha_bits: pf.a.count_ones(),
        dest,
    };
    if pf.flags & DDPF_FOURCC != 0 {
        let digit = pf.fourcc.wrapping_sub(0x3100_0000);
        if pf.fourcc & 0x00ff_ffff == 0x0054_5844 && digit <= 0x04ff_ffff {
            *dxt_seen = true;
            return Some(info((pf.fourcc >> 24) - 40));
        }
        return None;
    }
    if pf.flags & 0xebe7a == DDPF_RGB && pf.bits >= 9 {
        for i in (0..9).rev() {
            let t = TEX_FORMATS[i];
            if pf.bits == t[0] && pf.a == t[1] && pf.r == t[2] && pf.g == t[3] && pf.b == t[4] {
                return Some(info(i.trunc::<u32>()));
            }
        }
    }
    None
}

/// `nSGLDX7::Init_PopulateInternalFormatTable`: for each internal format, the
/// enumerated format the driver will create its textures in. DXT internal
/// formats take the DXT format of the same kind when there is one; every
/// other choice ranks the formats by how their colour and alpha bit counts
/// compare with the wanted ones (closer below, then closer above, then
/// equal), keeping the first of equally good formats. An all-zero entry
/// means none fits.
pub fn populate_internal_format_table(formats: &[FormatInfo]) -> [FormatInfo; 8] {
    use super::help::{format_info_num_alpha_bits as alpha_bits, format_info_num_color_bits as color_bits};
    let mut table = [FormatInfo::default(); 8];
    for (internal, entry) in table.iter_mut().enumerate() {
        let wanted_format = if internal >= 5 {
            let k = internal - 5;
            let dxt = (k.trunc::<u32>()) * 2 + 9;
            if let Some(f) = formats.iter().find(|f| f.dest == dxt) {
                *entry = *f;
                continue;
            }
            DXT_FALLBACK_INTERNAL[k]
        } else {
            internal.trunc::<u32>()
        };
        let want_c = color_bits(wanted_format);
        let want_a = alpha_bits(wanted_format);
        *entry = rank_formats(formats, want_c, want_a).unwrap_or_default();
    }
    table
}

/// The candidate scan of `Init_PopulateInternalFormatTable` for one wanted
/// (colour bits, alpha bits). `level` is the quality reached so far; each
/// format enters the checks at that level, as the original's switch does.
fn rank_formats(formats: &[FormatInfo], want_c: u32, want_a: u32) -> Option<FormatInfo> {
    let mut cand: Vec<FormatInfo> = Vec::new();
    let mut level = 0u32;
    let mut best_c = 0u32;
    let mut best_a = 0u32;
    for e in formats {
        let c = e.color_bits;
        let a = e.alpha_bits;
        // Entry point of the stage chain, as `switch (level)` jumps.
        let mut stage = match level {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => {
                if want_a.cast_signed() > 0 {
                    5
                } else {
                    7
                }
            }
            6 if want_a.cast_signed() > 0 => 6,
            _ => 7,
        };
        // v20 of the original: the colour count stage 2 compares against.
        let mut prev_c = best_c;
        if stage == 0 {
            cand.push(*e);
            stage = 1;
        }
        if stage == 1 {
            prev_c = c;
            if c < want_c {
                if level == 0 {
                    cand.clear();
                    best_a = a;
                    cand.push(*e);
                    level = 1;
                } else if c < best_c {
                    level = 1;
                    prev_c = best_c;
                } else {
                    if c > best_c {
                        cand.clear();
                    }
                    best_a = a;
                    cand.push(*e);
                    level = 1;
                }
            } else {
                prev_c = best_c;
            }
            stage = 2;
        }
        if stage == 2 {
            best_c = c;
            if c > want_c {
                if level < 2 {
                    cand.clear();
                    best_a = a;
                    cand.push(*e);
                    level = 2;
                } else if c <= prev_c {
                    if c < prev_c {
                        cand.clear();
                    }
                    best_a = a;
                    cand.push(*e);
                    level = 2;
                } else {
                    level = 2;
                    best_c = prev_c;
                }
            } else {
                best_c = prev_c;
            }
            stage = 3;
        }
        if stage == 3 {
            if c == want_c {
                if level < 3 {
                    cand.clear();
                }
                best_a = a;
                cand.push(*e);
                level = 3;
                best_c = want_c;
            }
            stage = 4;
        }
        if stage == 4 {
            if want_a.cast_signed() > 0 {
                if a != 0 && a < want_a {
                    if level < 4 {
                        cand.clear();
                        best_c = c;
                        cand.push(*e);
                        level = 4;
                        best_a = a;
                    } else if a < best_a {
                        level = 4;
                    } else {
                        if a > best_a {
                            cand.clear();
                        }
                        best_c = c;
                        cand.push(*e);
                        level = 4;
                        best_a = a;
                    }
                }
                stage = 5;
            } else {
                stage = 7;
            }
        }
        if stage == 5 {
            if a > want_a {
                if level >= 5 {
                    if a <= best_a {
                        if a < best_a {
                            cand.clear();
                        }
                        best_c = c;
                        cand.push(*e);
                        level = 5;
                        best_a = a;
                    } else {
                        level = 5;
                    }
                } else {
                    cand.clear();
                    best_c = c;
                    cand.push(*e);
                    level = 5;
                    best_a = a;
                }
            }
            stage = 6;
        }
        if stage == 6 {
            if a == want_a {
                if level < 6 {
                    cand.clear();
                }
                best_c = c;
                cand.push(*e);
                level = 6;
                best_a = want_a;
            }
            stage = 7;
        }
        if stage == 7 && a == want_a && c == want_c {
            if level < 7 {
                cand.clear();
            }
            cand.push(*e);
            level = 7;
            best_c = want_c;
            best_a = want_a;
        }
    }
    cand.first().copied()
}

/// The nsTexelOp converters reachable with the Mac's destination formats
/// (8888, X888, 1555, 4444 and the DXT copies), plus the DXT decoders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexOp {
    /// (source format, destination group) for the pixel converters.
    Pixel { source: u32, to: PixelDest },
    /// `nsTexelOp::Copy_1UB`: raw bytes (compressed data into DXT surfaces).
    Copy1Ub,
    /// `nsTexelOp::Convert_DXTn_to`_*: decodes DXT1 (n = 1) or DXT3 (n = 3)
    /// blocks into an uncompressed surface. Only reached when the device
    /// lacks DXT surfaces; the decoding itself belongs to the image crate,
    /// see `set_dxt_decoder`.
    DecodeDxt { dxt: u32, to: PixelDest },
}

/// The destination layouts of the pixel converters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelDest {
    /// u32 0xAARRGGBB (also XRGB8888).
    Argb8,
    /// u16 A1 R5 G5 B5 (also X1R5G5B5).
    A1rgb5,
    /// u16 0xARGB.
    Argb4,
}

/// `nSGLDX7::Init_FindTextureConverter(source`, dest) restricted to the
/// destination formats a Mac device can enumerate.
pub fn find_texture_converter(source: u32, dest_format: u32) -> Option<TexOp> {
    let to = match dest_format {
        dest::ARGB8888 | dest::XRGB8888 => Some(PixelDest::Argb8),
        dest::XRGB1555 | dest::ARGB1555 => Some(PixelDest::A1rgb5),
        dest::ARGB4444 => Some(PixelDest::Argb4),
        _ => None,
    };
    match source {
        src::ARGB8..=src::BGR565 => to.map(|to| TexOp::Pixel { source, to }),
        src::DXT1 => match dest_format {
            dest::DXT1 => Some(TexOp::Copy1Ub),
            _ => to.map(|to| TexOp::DecodeDxt { dxt: 1, to }),
        },
        src::DXT3 => match dest_format {
            dest::DXT3 => Some(TexOp::Copy1Ub),
            _ => to.map(|to| TexOp::DecodeDxt { dxt: 3, to }),
        },
        src::DXT2 | src::DXT4 | src::DXT5 => {
            if (dest::DXT2..=dest::DXT5).contains(&dest_format) {
                Some(TexOp::Copy1Ub)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Decodes DXT blocks into an uncompressed surface:
/// `(dxt, dst, dst_pitch, src, width, height, to)`.
pub type DxtDecoder = fn(u32, &mut [u8], usize, &[u8], u32, u32, PixelDest);

/// B0369: the original's own decoders by default (the hook had no caller, so every DXT
/// load into an uncompressed surface stayed empty). Port (speed): a process-wide `Mutex` instead of a
/// thread-local, so a renderer on its own thread sees the hook the game thread installed.
static DXT_DECODER: std::sync::Mutex<Option<DxtDecoder>> =
    std::sync::Mutex::new(Some(rzsimgl_dxt_decoder as DxtDecoder));

/// Decodes DXT1 and DXT3 blocks to ARGB8888. Processes `width >> 2` blocks per source row and per destination row, across `height >> 2` rows.
/// The 1555 and 4444 destinations are not implemented: the Mac device's DXT fallback and texture utilities both decode to ARGB8888, so those destinations write nothing.
fn rzsimgl_dxt_decoder(dxt: u32, dst: &mut [u8], dst_pitch: usize, src: &[u8], width: u32, height: u32, to: PixelDest) {
    use crate::blt::image_util::{convert_texture_dxt1_to_argb8888, convert_texture_dxt3_to_argb8888};
    if to != PixelDest::Argb8 {
        return;
    }
    let (bw, bh) = (width >> 2, height >> 2);
    match dxt {
        1 => convert_texture_dxt1_to_argb8888(dst, dst_pitch, src, bw, bw, bh),
        3 => convert_texture_dxt3_to_argb8888(dst, dst_pitch, src, bw, bw, bh),
        _ => {}
    }
}

/// Installs the DXT decoder used when DXT pixels must go into an uncompressed texture. Without one those loads leave the texture untouched; the default is `rzsimgl_dxt_decoder`.
pub fn set_dxt_decoder(decoder: Option<DxtDecoder>) {
    *DXT_DECODER.lock().unwrap_or_else(|e| e.into_inner()) = decoder;
}

/// The installed DXT decoder, if any.
pub fn dxt_decoder() -> Option<DxtDecoder> {
    *DXT_DECODER.lock().unwrap_or_else(|e| e.into_inner())
}

#[inline]
fn rd16(b: &[u8], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

#[inline]
fn rd32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Bytes per source texel of the pixel converters.
fn source_bytes(source: u32) -> usize {
    match source {
        src::ARGB8 | src::ABGR8 => 4,
        src::RGB8 | src::BGR8 => 3,
        _ => 2,
    }
}

/// One texel, as each `nsTexelOp::Convert`_*_`to_ARGB4` converts it.
fn to_argb4(source: u32, s: &[u8]) -> u32 {
    match source {
        src::ARGB8 => {
            let v = rd32(s, 0);
            ((v >> 28) << 12) | (((v >> 20) & 0xf) << 8) | (((v >> 12) & 0xf) << 4) | ((v >> 4) & 0xf)
        }
        src::ABGR8 => {
            let v = rd32(s, 0);
            ((v >> 16) & 0xf000) | ((v << 4) & 0xf00) | ((v >> 8) & 0xf0) | ((v >> 20) & 0xf)
        }
        src::RGB8 => ((u32::from(s[2]) << 4) & 0xf00) + ((u32::from(s[0]) >> 4) | (u32::from(s[1]) & 0xf0)) + 0xf000,
        src::BGR8 => (((u32::from(s[0]) << 4) & 0xf00) | (u32::from(s[1]) & 0xf0)) + (u32::from(s[2]) >> 4) + 0xf000,
        src::ARGB4 => rd16(s, 0),
        src::ABGR4 => {
            let v = rd16(s, 0);
            (v & 0xf0f0) | ((v & 0xf) << 8) | ((v >> 8) & 0xf)
        }
        src::A1RGB5 => {
            let v = rd16(s, 0);
            (if v & 0x8000 != 0 { 0xf000 } else { 0 }) | ((v >> 3) & 0xf00) | ((v >> 2) & 0xf0) | ((v >> 1) & 0xf)
        }
        src::A1BGR5 => {
            let v = rd16(s, 0);
            (if v & 0x8000 != 0 { 0xf000 } else { 0 }) | ((v & 0x1e) << 7) | ((v >> 2) & 0xf0) | ((v >> 11) & 0xf)
        }
        src::RGB565 => {
            let v = rd16(s, 0);
            ((v >> 1) & 0xf) + (((v >> 3) & 0xf0) | ((v >> 4) & 0xf00)) + 0xf000
        }
        src::BGR565 => {
            let v = rd16(s, 0);
            ((v >> 3) & 0xf0) + ((v >> 12) | ((v & 0x1e) << 7)) + 0xf000
        }
        _ => 0,
    }
}

/// One texel, as each `nsTexelOp::Convert`_*_`to_A1RGB5` converts it.
fn to_a1rgb5(source: u32, s: &[u8]) -> u32 {
    match source {
        src::ARGB8 => {
            let v = rd32(s, 0);
            ((v >> 31) << 15) | (((v >> 19) & 0x1f) << 10) | (((v >> 11) & 0x1f) << 5) | ((v >> 3) & 0x1f)
        }
        src::ABGR8 => {
            let v = rd32(s, 0);
            ((v >> 16) & 0x8000) | ((v << 7) & 0x7c00) | ((v >> 6) & 0x3e0) | ((v >> 19) & 0x1f)
        }
        src::RGB8 => {
            ((u32::from(s[2]) << 7) & 0x7c00) + ((u32::from(s[0]) >> 3) + (u32::from(s[1]) & 0xf8) * 4) + 0x8000
        }
        src::BGR8 => {
            (u32::from(s[2]) >> 3) + (((u32::from(s[0]) << 7) & 0x7c00) + (u32::from(s[1]) & 0xf8) * 4) + 0x8000
        }
        src::ARGB4 => {
            let v = rd16(s, 0);
            let w = (v & 0x8000) + (v & 0xf00) * 8 + (v & 0xf0) * 4 + (v & 0xf) * 2;
            ((w >> 4) & 0x421) | w
        }
        src::ABGR4 => {
            let v = rd16(s, 0);
            let w = (((v & 0xf) << 11) | (v & 0x8000)) + (v & 0xf0) * 4;
            let w = ((v >> 7) & 0x1e) | w;
            ((w >> 4) & 0x421) | w
        }
        src::A1RGB5 => rd16(s, 0),
        src::A1BGR5 => {
            let v = rd16(s, 0);
            ((v >> 15) << 15) | ((v & 0x1f) << 10) | (((v >> 5) & 0x1f) << 5) | ((v >> 10) & 0x1f)
        }
        src::RGB565 => {
            let v = rd16(s, 0);
            let h = v >> 1;
            (h & 0x3e0) + ((h & 0x7c00) | (v & 0x1f)) + 0x8000
        }
        src::BGR565 => {
            let v = rd16(s, 0);
            (v >> 11) | (v << 10) | ((v >> 1) & 0x3e0) | 0x8000
        }
        _ => 0,
    }
}

/// One texel, as each `nsTexelOp::Convert`_*_`to_ARGB8` converts it.
/// `Convert_ARGB4_to_ARGB8` is kept as the binary has it: it builds
/// 0xBBGGRRAA (a big-endian ARGB), so on the Mac such texels come out with
/// their channels rotated.
fn to_argb8(source: u32, s: &[u8]) -> u32 {
    match source {
        src::ARGB8 => rd32(s, 0),
        src::ABGR8 => {
            let v = rd32(s, 0);
            ((v >> 16) & 0xff) | ((v << 16) & 0xff0000) | (v & 0xff00_ff00)
        }
        src::RGB8 => (u32::from(s[2]) << 16) | (u32::from(s[1]) << 8) | u32::from(s[0]) | 0xff00_0000,
        src::BGR8 => (u32::from(s[0]) << 16) | (u32::from(s[1]) << 8) | u32::from(s[2]) | 0xff00_0000,
        src::ARGB4 => {
            let v = rd16(s, 0);
            let w = ((v & 0xf) << 24) | ((v << 12) & 0xf0000) | (v & 0xf00) | (v >> 12);
            (w << 4) | w
        }
        src::ABGR4 => {
            let v = rd16(s, 0);
            let w = ((v >> 4) & 0xf0) | ((v << 8) & 0xf000) | ((v & 0xf) << 20) | ((v << 16) & 0xf000_0000);
            (w >> 4) | w
        }
        src::A1RGB5 => {
            let v = rd16(s, 0);
            let a = if v & 0x8000 != 0 { 0xff00_0000 } else { 0 };
            let w = (((v << 6) & 0xf800) | ((v << 9) & 0xf80000)) + (v & 0x1f) * 8;
            a | w | ((w >> 5) & 0x70707)
        }
        src::A1BGR5 => {
            let v = rd16(s, 0);
            let a = if v & 0x8000 != 0 { 0xff00_0000 } else { 0 };
            let w = ((v >> 7) & 0xf8) | ((v << 6) & 0xf800) | ((v & 0x1f) << 19);
            a | w | ((w >> 5) & 0x70707)
        }
        src::RGB565 => {
            let v = rd16(s, 0);
            let g = (v << 5) & 0xfc00;
            let w = (((v << 8) & 0xf80000) | g) + (v & 0x1f) * 8;
            let x = ((g >> 6) & 0x300) | w;
            (((w >> 5) & 0x70007) + x).wrapping_add(0xff00_0000)
        }
        src::BGR565 => {
            let v = rd16(s, 0);
            let g = (v << 5) & 0xfc00;
            let w = (g | (v << 19)) + (v >> 11) * 8;
            ((g >> 6) & 0x300) | w | ((w >> 5) & 0x70007) | 0xff00_0000
        }
        _ => 0,
    }
}

/// Runs a converter the way `cTextureManager::LoadTextureLevel` calls it:
/// `(dst, src, dst_pitch, src_pitch, width, height)`; for `Copy1Ub` `width`
/// is in bytes. Rows or texels that would fall outside either slice are
/// skipped (the original writes past the surface in that case).
pub fn run(op: TexOp, dst: &mut [u8], src: &[u8], dst_pitch: usize, src_pitch: usize, width: usize, height: usize) {
    match op {
        TexOp::Copy1Ub => {
            for y in 0..height {
                let (d, s) = (y * dst_pitch, y * src_pitch);
                let n = width.min(dst.len().saturating_sub(d)).min(src.len().saturating_sub(s));
                dst[d..d + n].copy_from_slice(&src[s..s + n]);
            }
        }
        TexOp::Pixel { source, to } => {
            let sb = source_bytes(source);
            let db = if to == PixelDest::Argb8 { 4 } else { 2 };
            for y in 0..height {
                for x in 0..width {
                    let s = y * src_pitch + x * sb;
                    let d = y * dst_pitch + x * db;
                    if s + sb > src.len() || d + db > dst.len() {
                        continue;
                    }
                    let t = &src[s..s + sb];
                    match to {
                        PixelDest::Argb8 => dst[d..d + 4].copy_from_slice(&to_argb8(source, t).to_le_bytes()),
                        PixelDest::A1rgb5 => {
                            dst[d..d + 2].copy_from_slice(&(to_a1rgb5(source, t).trunc::<u16>()).to_le_bytes());
                        }
                        PixelDest::Argb4 => {
                            dst[d..d + 2].copy_from_slice(&(to_argb4(source, t).trunc::<u16>()).to_le_bytes());
                        }
                    }
                }
            }
        }
        TexOp::DecodeDxt { dxt, to } => {
            if let Some(decode) = dxt_decoder() {
                decode(dxt, dst, dst_pitch, src, width.trunc::<u32>(), height.trunc::<u32>(), to);
            }
        }
    }
}

#[cfg(test)]
mod tests_b0369 {
    use super::*;

    /// B0369: DXT1 is decoded into an uncompressed ARGB8888 texture by default, writing the block's pixels. Previously the hook had no caller, so the decode wrote nothing.
    #[test]
    fn default_decoder_is_installed_and_fills_the_texture() {
        let decode = dxt_decoder().expect("the default DXT decoder is installed");
        // 4x4 block: c0 = white, c1 = black (565), all indices 0 -> every pixel 0xffffffff.
        let src = [0xff, 0xff, 0x00, 0x00, 0, 0, 0, 0];
        let mut dst = vec![0u8; 4 * 16];
        decode(1, &mut dst, 16, &src, 4, 4, PixelDest::Argb8);
        assert!(dst.chunks(4).all(|p| p == [0xff, 0xff, 0xff, 0xff]));
    }

    /// The 1555/4444 destinations are not ported (the Mac device decodes to ARGB8888): they leave the
    /// destination untouched rather than writing garbage.
    #[test]
    fn unported_destinations_write_nothing() {
        let decode = dxt_decoder().unwrap();
        let src = [0xff, 0xff, 0x00, 0x00, 0, 0, 0, 0];
        let mut dst = vec![0u8; 32];
        decode(1, &mut dst, 8, &src, 4, 4, PixelDest::Argb4);
        assert!(dst.iter().all(|&b| b == 0));
    }
}
