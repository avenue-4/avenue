//! GINFO (`ImageInfo`): the frame description every image reader fills in.

/// `f4` of the GINFO `FSH_info` allocates (10876); the other readers use 10864.
use framework::cast::*;
pub const ABOUT_SIZE_FSH_INFO: u32 = 10876;
pub const GINFO_SIZE: u32 = 10864;
/// Bytes of a raw GINFO ([`GimexInfo::to_raw`]).
pub const GINFO_BYTES: usize = 10864;

/// The observable fields of a GINFO. Offsets are the original's.
#[derive(Clone, Debug, PartialEq)]
pub struct GimexInfo {
    /// f4: struct size the reader declared.
    pub struct_size: u32,
    /// fc: frame index.
    pub frame: i32,
    /// f10/f14.
    pub width: i32,
    pub height: i32,
    /// f18: output bits per pixel: 8 (palette indices) or 32 (u32 0xAARRGGBB,
    /// bytes B, G, R, A).
    pub bpp: i32,
    /// f1c: bit depth of the source data.
    pub source_bpp: i32,
    /// f20: first palette index (FSH, TGA).
    pub palette_start: i32,
    /// f24: palette entry count.
    pub palette_count: i32,
    /// a28: 256 palette entries as u32 0xAARRGGBB.
    pub palette: [u32; 256],
    /// f428: reader-specific variant (BMP header kind, JPEG GIMEXARGB flag, GIF interlace).
    pub variant: i32,
    /// f42c: compression flag/kind.
    pub compression: i32,
    /// f430: quality (100, JPEG 70).
    pub quality: i32,
    /// f434: TGA stores the file length here.
    pub file_length: i32,
    /// f438: alpha bits.
    pub alpha_bits: i32,
    /// f43c/f440/f444: red, green, blue bits.
    pub channel_bits: [i32; 3],
    /// f450/f454: origin (TGA); FSH paletted frames set f450 = 8.
    pub origin: [i32; 2],
    /// f45c: FSH directory name (4 chars, NUL padded).
    pub name: [u8; 4],
    /// f2a5c: dots per inch.
    pub dpi: f32,
    /// f2a60: GIF frame rate.
    pub frame_rate: f32,
}

impl GimexInfo {
    pub fn new(struct_size: u32) -> GimexInfo {
        GimexInfo {
            struct_size,
            frame: 0,
            width: 0,
            height: 0,
            bpp: 0,
            source_bpp: 0,
            palette_start: 0,
            palette_count: 0,
            palette: [0; 256],
            variant: 0,
            compression: 0,
            quality: 0,
            file_length: 0,
            alpha_bits: 0,
            channel_bits: [0; 3],
            origin: [0; 2],
            name: [0; 4],
            dpi: 0.0,
            frame_rate: 0.0,
        }
    }

    /// Bytes per row: `width * (bpp / 8)`, using integer division for the bytes per pixel.
    pub fn row_bytes(&self) -> usize {
        (self.width.max(0).wrap::<usize>()) * (self.bpp.max(0).wrap::<usize>() / 8)
    }

    /// Bytes of the pixel buffer `LoadWithReader` sizes for this frame,
    /// `height * width * (bpp / 8)`. None when a dimension is negative or the
    /// product does not fit the original's 32-bit arithmetic (the game then
    /// resizes its buffer to a wrapped size and corrupts memory or dies).
    pub fn frame_bytes(&self) -> Option<usize> {
        if self.width < 0 || self.height < 0 || self.bpp < 0 {
            return None;
        }
        let n = (self.width.wrap::<u64>())
            .checked_mul(self.height.wrap::<u64>())?
            .checked_mul(self.bpp.wrap::<u64>() / 8)?;
        i32::try_from(n).is_ok().then_some(n.wrap::<usize>())
    }

    /// The palette as the 1024 bytes the image layer keeps in memory (B, G, R, A each).
    pub fn palette_bytes(&self) -> Vec<u8> {
        self.palette.iter().flat_map(|c| c.to_le_bytes()).collect()
    }

    /// The GINFO as the original lays it out in memory: [`GINFO_BYTES`] bytes,
    /// little-endian fields at their original offsets (f0 magic and f8 version
    /// are left 0, no reader or writer looks at them).
    pub fn to_raw(&self) -> Vec<u8> {
        let mut g = vec![0u8; GINFO_BYTES];
        let mut put = |at: usize, v: i32| g[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0x4, self.struct_size.cast_signed());
        put(0xc, self.frame);
        put(0x10, self.width);
        put(0x14, self.height);
        put(0x18, self.bpp);
        put(0x1c, self.source_bpp);
        put(0x20, self.palette_start);
        put(0x24, self.palette_count);
        for (i, c) in self.palette.iter().enumerate() {
            put(0x28 + i * 4, (*c).cast_signed());
        }
        put(0x428, self.variant);
        put(0x42c, self.compression);
        put(0x430, self.quality);
        put(0x434, self.file_length);
        put(0x438, self.alpha_bits);
        put(0x43c, self.channel_bits[0]);
        put(0x440, self.channel_bits[1]);
        put(0x444, self.channel_bits[2]);
        put(0x450, self.origin[0]);
        put(0x454, self.origin[1]);
        put(0x2a5c, self.dpi.to_bits().cast_signed());
        put(0x2a60, self.frame_rate.to_bits().cast_signed());
        g[0x45c..0x460].copy_from_slice(&self.name);
        g
    }

    /// The fields of a raw GINFO ([`GimexInfo::to_raw`]'s layout; `raw` shorter
    /// than [`GINFO_BYTES`] reads as zero-padded).
    pub fn from_raw(raw: &[u8]) -> GimexInfo {
        let get = |at: usize| i32::from_le_bytes([0, 1, 2, 3].map(|i| raw.get(at + i).copied().unwrap_or(0)));
        let mut info = GimexInfo::new(get(0x4).cast_unsigned());
        info.frame = get(0xc);
        info.width = get(0x10);
        info.height = get(0x14);
        info.bpp = get(0x18);
        info.source_bpp = get(0x1c);
        info.palette_start = get(0x20);
        info.palette_count = get(0x24);
        for (i, c) in info.palette.iter_mut().enumerate() {
            *c = get(0x28 + i * 4).cast_unsigned();
        }
        info.variant = get(0x428);
        info.compression = get(0x42c);
        info.quality = get(0x430);
        info.file_length = get(0x434);
        info.alpha_bits = get(0x438);
        info.channel_bits = [get(0x43c), get(0x440), get(0x444)];
        info.origin = [get(0x450), get(0x454)];
        info.name = [0, 1, 2, 3].map(|i| raw.get(0x45c + i).copied().unwrap_or(0));
        info.dpi = f32::from_bits(get(0x2a5c).cast_unsigned());
        info.frame_rate = f32::from_bits(get(0x2a60).cast_unsigned());
        info
    }
}

/// A decoded frame: its GINFO and `width * height * bpp / 8` pixel bytes
/// (8bpp indices or 32bpp B, G, R, A), rows top-down.
#[derive(Clone, Debug, PartialEq)]
pub struct GimexImage {
    pub info: GimexInfo,
    pub pixels: Vec<u8>,
}
