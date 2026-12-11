//! DXT1/DXT3/DXT5 block decompressor used when reading FSH images.
//! This is not a standard BC1/BC2/BC3 decoder, so no crate reproduces it:
//! - 565 endpoints expand by plain shifts (`r5 << 3`, `g6 << 2`), without bit replication, so 0xFFFF decodes to (248, 252, 248).
//! - interpolation truncates: `(2a + b) / 3`, `(a + b) >> 1`, `/7`, `/5`.
//! - the transparent DXT1 entry is R 40, G 96, B 40, A 0.
//!   Output is 32bpp with bytes B, G, R, A per pixel (u32 0xAARRGGBB little-endian), `width * height * 4` bytes. Block rows are `max(height >> 2, 1)` and blocks per row `max(width >> 2, 1)`; each block writes `min(width, 4)` x `min(height, 4)` pixels.
//!   Pixels not written by any block (for sizes that are not a multiple of 4 and larger than 4) are left zero.
//!   Source bytes past the end of the input read as zero.

use framework::cast::*;
const BACK_COLOR: [u8; 4] = [40, 96, 40, 0];

#[derive(Clone, Copy)]
enum Alpha {
    None,
    Explicit,
    Linear,
}

fn byte(src: &[u8], i: usize) -> u8 {
    src.get(i).copied().unwrap_or(0)
}

/// `DXTTools::GetColorBlockColors`. `dxt1` selects the 3-color mode when c0 <= c1.
fn block_colors(src: &[u8], at: usize, dxt1: bool) -> [[u8; 4]; 4] {
    let c0 = u16::from_le_bytes([byte(src, at), byte(src, at + 1)]);
    let c1 = u16::from_le_bytes([byte(src, at + 2), byte(src, at + 3)]);
    let expand = |c: u16| [(c.trunc::<u8>()) << 3, ((c >> 3).trunc::<u8>()) & 0xFC, ((c >> 11) as u8) << 3, 255u8];
    let a = expand(c0);
    let b = expand(c1);
    let mut col2 = [0u8; 4];
    let mut col3 = [0u8; 4];
    if c0 <= c1 && dxt1 {
        for i in 0..3 {
            col2[i] = u32::midpoint(u32::from(a[i]), u32::from(b[i])).trunc::<u8>();
        }
        col2[3] = 255;
        col3 = BACK_COLOR;
    } else {
        for i in 0..3 {
            col2[i] = ((u32::from(a[i]) * 2 + u32::from(b[i])) / 3).trunc::<u8>();
            col3[i] = ((u32::from(a[i]) + u32::from(b[i]) * 2) / 3).trunc::<u8>();
        }
        col2[3] = 255;
        col3[3] = 255;
    }
    [a, b, col2, col3]
}

/// `DXTTools::DecodeAlpha3BitLinear` palette.
fn linear_alphas(endpoint0: u32, endpoint1: u32) -> [u8; 8] {
    if endpoint0 > endpoint1 {
        [
            endpoint0.trunc::<u8>(),
            endpoint1.trunc::<u8>(),
            ((endpoint0 * 6 + endpoint1) / 7).trunc::<u8>(),
            ((endpoint0 * 5 + endpoint1 * 2) / 7).trunc::<u8>(),
            ((endpoint1 * 3 + endpoint0 * 4) / 7).trunc::<u8>(),
            ((endpoint0 * 3 + endpoint1 * 4) / 7).trunc::<u8>(),
            ((endpoint1 * 5 + endpoint0 * 2) / 7).trunc::<u8>(),
            ((endpoint0 + endpoint1 * 6) / 7).trunc::<u8>(),
        ]
    } else {
        [
            endpoint0.trunc::<u8>(),
            endpoint1.trunc::<u8>(),
            ((endpoint0 * 4 + endpoint1) / 5).trunc::<u8>(),
            ((endpoint0 * 3 + endpoint1 * 2) / 5).trunc::<u8>(),
            ((endpoint1 * 3 + endpoint0 * 2) / 5).trunc::<u8>(),
            ((endpoint1 * 4 + endpoint0) / 5).trunc::<u8>(),
            0,
            255,
        ]
    }
}

/// Largest image decoded, in pixels (the largest texture a GPU takes, 8192 x 8192).
const MAX_PIXELS: u64 = 8192 * 8192;

fn decompress(src: &[u8], width: u32, height: u32, pitch: u32, alpha: Alpha) -> Vec<u8> {
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Vec::new();
    }
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0u8; w * h * 4];
    if w == 0 || h == 0 {
        return out;
    }
    let block_bytes = if matches!(alpha, Alpha::None) { 8 } else { 16 };
    let blocks_x = ((width >> 2) as usize).max(1);
    let blocks_y = ((height >> 2) as usize).max(1);
    let row_pitch = if pitch != 0 { pitch as usize } else { blocks_x * block_bytes };
    let cols = w.min(4);
    let rows = h.min(4);
    for by in 0..blocks_y {
        for bx in 0..blocks_x {
            let block = by * row_pitch + bx * block_bytes;
            let color = block + block_bytes - 8;
            let colors = block_colors(src, color, matches!(alpha, Alpha::None));
            let alphas = linear_alphas(u32::from(byte(src, block)), u32::from(byte(src, block + 1)));
            let bits = (0..6).fold(0u64, |acc, i| acc | u64::from(byte(src, block + 2 + i)) << (8 * i));
            for row in 0..rows {
                let indices = byte(src, color + 4 + row);
                let explicit = u16::from_le_bytes([byte(src, block + row * 2), byte(src, block + row * 2 + 1)]);
                for x in 0..cols {
                    let p = ((by * 4 + row) * w + bx * 4 + x) * 4;
                    let mut px = colors[((indices >> (2 * x)) & 3) as usize];
                    match alpha {
                        Alpha::None => {}
                        Alpha::Explicit => {
                            let a = ((explicit >> (4 * x)) & 0xF) as u8;
                            px[3] = (a << 4) | a;
                        }
                        Alpha::Linear => px[3] = alphas[((bits >> (3 * (row * 4 + x))) & 7) as usize],
                    }
                    out[p..p + 4].copy_from_slice(&px);
                }
            }
        }
    }
    out
}

/// `DXTTools::DecompressDXT1_8888(src`, width, height, pitch). `pitch` 0 means
/// tightly packed block rows.
pub fn decompress_dxt1(src: &[u8], width: u32, height: u32, pitch: u32) -> Vec<u8> {
    decompress(src, width, height, pitch, Alpha::None)
}

/// `DXTTools::DecompressDXT3_8888` (explicit 4-bit alpha, alpha = n * 17).
pub fn decompress_dxt3(src: &[u8], width: u32, height: u32, pitch: u32) -> Vec<u8> {
    decompress(src, width, height, pitch, Alpha::Explicit)
}

/// `DXTTools::DecompressDXT5_8888` (3-bit interpolated alpha).
pub fn decompress_dxt5(src: &[u8], width: u32, height: u32, pitch: u32) -> Vec<u8> {
    decompress(src, width, height, pitch, Alpha::Linear)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Values printed by the original DXTTools::DecompressDXT1_8888 run from
    // the game binary.
    #[test]
    fn dxt1_four_color_block_interpolates_the_endpoints() {
        let out = decompress_dxt1(&[0xFF, 0xFF, 0x00, 0x00, 0xE4, 0xE4, 0xE4, 0xE4], 4, 4, 0);
        let row: Vec<u8> =
            [0xf8, 0xfc, 0xf8, 0xff, 0, 0, 0, 0xff, 0xa5, 0xa8, 0xa5, 0xff, 0x52, 0x54, 0x52, 0xff].to_vec();
        for r in 0..4 {
            assert_eq!(&out[r * 16..r * 16 + 16], &row[..]);
        }
    }

    #[test]
    fn dxt1_three_color_block_uses_back_color() {
        let out = decompress_dxt1(&[0x00, 0x00, 0xFF, 0xFF, 0xE4, 0xE4, 0xE4, 0xE4], 4, 4, 0);
        assert_eq!(
            &out[..16],
            &[0, 0, 0, 0xff, 0xf8, 0xfc, 0xf8, 0xff, 0x7c, 0x7e, 0x7c, 0xff, 0x28, 0x60, 0x28, 0x00]
        );
    }

    #[test]
    fn oversized_image_is_not_allocated() {
        assert!(decompress_dxt1(&[0; 8], 32767, 16384, 0).is_empty());
        assert!(decompress_dxt5(&[0; 16], u32::MAX, u32::MAX, 0).is_empty());
    }

    #[test]
    fn small_mips_write_only_their_pixels() {
        let out = decompress_dxt1(&[0xFF, 0xFF, 0, 0, 0, 0, 0, 0], 2, 1, 0);
        assert_eq!(out, vec![0xf8, 0xfc, 0xf8, 0xff, 0xf8, 0xfc, 0xf8, 0xff]);
    }
}
