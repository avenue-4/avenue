//! A color type is passed around as one 8-byte value: the color type sits in the low 32 bits and the bits per pixel in the high 32 bits, so the pair can be stored in a single write.

/// eColorType values. Names describe the pixel layout each value selects in
/// the original code (blitter formats, span renderers, `ConvertRGB`*).
pub mod ct {
    /// Not set.
    pub const NONE: u32 = 0;
    /// Types 1 and 3 (any value where `(type | 2) == 3`) mean "use the screen format" and are resolved through the graphic system.
    pub const NATIVE_1: u32 = 1;
    /// 8 bits per pixel (cSpanRender8; alpha masks, fonts).
    pub const BYTE8: u32 = 2;
    /// Default of the PixelBuffer constructor (with 16 bpp); resolved like 1.
    pub const NATIVE: u32 = 3;
    /// X1R5G5B5: `RGBFormat`<0, 0x7C00, 0x3E0, 0x1F, 2, 5>.
    pub const RGB555: u32 = 4;
    /// R5G6B5: `RGBFormat`<0, 0xF800, 0x7E0, 0x1F, 2, 5>.
    pub const RGB565: u32 = 5;
    /// A1R5G5B5: `RGBFormat`<0x8000, 0x7C00, 0x3E0, 0x1F, 2, 5>.
    pub const ARGB1555: u32 = 6;
    /// A4R4G4B4: `RGBFormat`<0xF000, 0xF00, 0xF0, 0xF, 2, 4>.
    pub const ARGB4444: u32 = 7;
    /// X8R8G8B8: `RGBFormat`<0, 0xFF0000, 0xFF00, 0xFF, 4, 8>.
    pub const XRGB8888: u32 = 8;
    /// A8R8G8B8: `RGBFormat`<0xFF000000, 0xFF0000, 0xFF00, 0xFF, 4, 8>.
    pub const ARGB8888: u32 = 9;
}

/// BufferColorType: { eColorType, bitsPerPixel }.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BufferColorType {
    pub color_type: u32,
    pub bits_per_pixel: u32,
}

impl BufferColorType {
    pub const fn new(color_type: u32, bits_per_pixel: u32) -> Self {
        Self { color_type, bits_per_pixel }
    }

    /// BufferColorType(eColorType): the color type paired with its bit depth. Types 2..=9 map to 8, 16, 16, 16, 16, 16, 32, 32 bits; any other type gets 0.
    pub const fn of(color_type: u32) -> Self {
        const BITS: [u32; 8] = [8, 16, 16, 16, 16, 16, 32, 32];
        let i = color_type.wrapping_sub(2);
        let bits = if i <= 7 { BITS[i as usize] } else { 0 };
        Self { color_type, bits_per_pixel: bits }
    }

    /// The 64-bit value the binary passes in a register (type | bpp << 32).
    pub const fn to_packed(self) -> u64 {
        self.color_type as u64 | (self.bits_per_pixel as u64) << 32
    }

    // const fn: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_possible_truncation)]
    pub const fn from_packed(v: u64) -> Self {
        Self { color_type: v as u32, bits_per_pixel: (v >> 32) as u32 }
    }
}

impl Default for BufferColorType {
    /// Default: color type 3 with 16 bits per pixel.
    fn default() -> Self {
        Self { color_type: ct::NATIVE, bits_per_pixel: 16 }
    }
}

/// Bytes per pixel for color types 4..=11, indexed by `type - 4`; 0 outside that range.
const BYTES_PER_PIXEL: [u32; 8] = [2, 2, 2, 2, 4, 4, 0, 0];

/// Bits that take part in color-key and transparency comparisons for color types 4..=9; -1 outside that range.
const COLOR_MASK: [u32; 6] = [32767, 65535, 32767, 4095, 16777215, 16777215];

/// Bytes per pixel as `BltNoClip` computes it (`type - 4 <= 5`).
pub fn table_bytes_per_pixel(color_type: u32) -> u32 {
    let i = color_type.wrapping_sub(4);
    if i <= 5 { BYTES_PER_PIXEL[i as usize] } else { 0 }
}

/// Color-key mask as `BltNoClip` and `IsPixelTransparent` compute it.
pub fn table_color_mask(color_type: u32) -> u32 {
    let i = color_type.wrapping_sub(4);
    if i <= 5 { COLOR_MASK[i as usize] } else { u32::MAX }
}

/// `DrawSoftRender::RGBFormat`<alpha, red, green, blue, bytes, bits>.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RGBFormat {
    pub alpha: u32,
    pub red: u32,
    pub green: u32,
    pub blue: u32,
    pub bytes: u32,
    pub bits: u32,
}

pub const FMT_RGB555: RGBFormat = RGBFormat { alpha: 0, red: 31744, green: 992, blue: 31, bytes: 2, bits: 5 };
pub const FMT_RGB565: RGBFormat = RGBFormat { alpha: 0, red: 63488, green: 2016, blue: 31, bytes: 2, bits: 5 };
pub const FMT_ARGB1555: RGBFormat = RGBFormat { alpha: 32768, red: 31744, green: 992, blue: 31, bytes: 2, bits: 5 };
pub const FMT_ARGB4444: RGBFormat = RGBFormat { alpha: 61440, red: 3840, green: 240, blue: 15, bytes: 2, bits: 4 };
pub const FMT_XRGB8888: RGBFormat = RGBFormat { alpha: 0, red: 16711680, green: 65280, blue: 255, bytes: 4, bits: 8 };
pub const FMT_ARGB8888: RGBFormat =
    RGBFormat { alpha: 4278190080, red: 16711680, green: 65280, blue: 255, bytes: 4, bits: 8 };

/// Row/column of gTexConvVector a color type selects (GetPixelBlitter):
/// types 5..=9 map to 1..=5 and every other type to 0, which is the
/// RGB555 row — so type 4 and unknown types both blit as RGB555.
pub fn blitter_index(color_type: u32) -> usize {
    let v = color_type.wrapping_sub(5);
    if v < 5 { v as usize + 1 } else { 0 }
}

/// The `RGBFormat` of each gTexConvVector row/column (dumped from the binary:
/// __`ZL14gTexConvVector` holds cBlitter<row format, column format, ck>).
pub const BLITTER_FORMATS: [RGBFormat; 6] =
    [FMT_RGB555, FMT_RGB565, FMT_ARGB1555, FMT_ARGB4444, FMT_XRGB8888, FMT_ARGB8888];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_matches_register_layout() {
        let c = BufferColorType::new(ct::ARGB8888, 32);
        assert_eq!(c.to_packed(), 9 | 32 << 32);
        assert_eq!(BufferColorType::from_packed(c.to_packed()), c);
    }

    #[test]
    fn tables_from_gzbuffer_cpp() {
        assert_eq!(table_bytes_per_pixel(ct::RGB555), 2);
        assert_eq!(table_bytes_per_pixel(ct::ARGB8888), 4);
        assert_eq!(table_bytes_per_pixel(ct::BYTE8), 0);
        assert_eq!(table_color_mask(ct::ARGB4444), 0x0FFF);
        assert_eq!(table_color_mask(ct::RGB565), 0xFFFF);
        assert_eq!(table_color_mask(ct::NATIVE), u32::MAX);
        assert_eq!(blitter_index(ct::RGB555), 0);
        assert_eq!(blitter_index(ct::ARGB8888), 5);
        assert_eq!(blitter_index(ct::BYTE8), 0);
    }
}
