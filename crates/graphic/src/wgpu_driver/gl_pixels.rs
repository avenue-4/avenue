//! The OpenGL pixel transfers the Mac shim makes for buffer regions and
//! colour buffer locks (glReadPixels / glDrawPixels with glPixelStorei),
//! as plain functions: the pixel store rules that place rows in client
//! memory, and the conversions between the frame buffer's 8-bit channels
//! and the client formats the shim asks for.
//!
//! Conversions follow the GL rules for fixed-point frame buffers: a
//! component read into an n-bit field is `round(c × (2ⁿ − 1) / 255)`, and
//! an n-bit field drawn becomes `round(v × 255 / (2ⁿ − 1))`. Depth is a
//! float in [0, 1] both ways (clamped when drawn).

use super::d3d::DDPF_ZBUFFER;
use super::tex_convert::{DDPF_ALPHAPIXELS, DDPF_FOURCC, DdPixelFormat};
use framework::cast::*;

/// GL enums of the transfers.
pub mod gl {
    pub const UNSIGNED_BYTE: u32 = 0x1401;
    pub const FLOAT: u32 = 0x1406;
    pub const DEPTH_COMPONENT: u32 = 0x1902;
    pub const RGBA: u32 = 0x1908;
    pub const BGRA: u32 = 0x80e1;
    pub const UNSIGNED_SHORT_4_4_4_4_REV: u32 = 0x8365;
    pub const UNSIGNED_SHORT_1_5_5_5_REV: u32 = 0x8366;
    pub const UNSIGNED_INT_8_8_8_8_REV: u32 = 0x8367;
    pub const UNPACK_ROW_LENGTH: u32 = 0x0cf2;
    pub const UNPACK_ALIGNMENT: u32 = 0x0cf5;
    pub const PACK_ROW_LENGTH: u32 = 0x0d02;
    pub const PACK_ALIGNMENT: u32 = 0x0d05;
    pub const DEPTH_TEST: u32 = 0x0b71;
    pub const RGB8: u32 = 0x8051;
    pub const RGBA4: u32 = 0x8056;
    pub const RGB5_A1: u32 = 0x8057;
    pub const RGBA8: u32 = 0x8058;
    pub const COMPRESSED_RGBA_S3TC_DXT1: u32 = 0x83f1;
    pub const COMPRESSED_RGBA_S3TC_DXT3: u32 = 0x83f2;
    pub const COMPRESSED_RGBA_S3TC_DXT5: u32 = 0x83f3;
}

/// The client pixel store state glPixelStorei sets (a GL context's
/// defaults: row lengths 0, alignments 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelStore {
    pub pack_row_length: i32,
    pub pack_alignment: i32,
    pub unpack_row_length: i32,
    pub unpack_alignment: i32,
}

impl Default for PixelStore {
    fn default() -> Self {
        Self { pack_row_length: 0, pack_alignment: 4, unpack_row_length: 0, unpack_alignment: 4 }
    }
}

impl PixelStore {
    /// glPixelStorei for the four parameters the shim sets.
    pub fn set(&mut self, pname: u32, value: i32) {
        match pname {
            gl::PACK_ROW_LENGTH => self.pack_row_length = value,
            gl::PACK_ALIGNMENT => self.pack_alignment = value,
            gl::UNPACK_ROW_LENGTH => self.unpack_row_length = value,
            gl::UNPACK_ALIGNMENT => self.unpack_alignment = value,
            _ => {}
        }
    }

    /// Bytes between the rows glReadPixels writes `width` pixels of.
    pub fn pack_stride(&self, width: i32, bytes_per_pixel: usize) -> usize {
        row_stride(width, self.pack_row_length, bytes_per_pixel, self.pack_alignment)
    }

    /// Bytes between the rows glDrawPixels reads `width` pixels of.
    pub fn unpack_stride(&self, width: i32, bytes_per_pixel: usize) -> usize {
        row_stride(width, self.unpack_row_length, bytes_per_pixel, self.unpack_alignment)
    }
}

/// The GL row stride of packed pixels: `row_length` pixels (the width when
/// 0) of `bpp` bytes, padded to `alignment` bytes when a pixel is smaller
/// than the alignment.
pub fn row_stride(width: i32, row_length: i32, bpp: usize, alignment: i32) -> usize {
    let l = (if row_length > 0 { row_length } else { width }.max(0)).wrap::<usize>();
    let a = alignment.max(1).wrap::<usize>();
    if bpp >= a { bpp * l } else { (bpp * l).div_ceil(a) * a }
}

/// Bytes per pixel of a format/type pair the shim transfers (0 for the
/// pairs it never uses).
pub fn bytes_per_pixel(format: u32, ty: u32) -> usize {
    match (format, ty) {
        (gl::BGRA, gl::UNSIGNED_INT_8_8_8_8_REV) | (gl::RGBA, gl::UNSIGNED_BYTE) | (gl::DEPTH_COMPONENT, gl::FLOAT) => {
            4
        }
        (gl::BGRA, gl::UNSIGNED_SHORT_1_5_5_5_REV | gl::UNSIGNED_SHORT_4_4_4_4_REV) => 2,
        _ => 0,
    }
}

fn to_bits(c: u8, max: u32) -> u32 {
    (u32::from(c) * max + 127) / 255
}

fn from_bits(v: u32, max: u32) -> u8 {
    ((v * 510 + max) / (2 * max)).trunc::<u8>()
}

/// One frame buffer pixel (R, G, B, A) in a colour format/type; `out`
/// holds `bytes_per_pixel` bytes.
pub fn encode_color(rgba: [u8; 4], format: u32, ty: u32, out: &mut [u8]) {
    let [r, g, b, a] = rgba;
    match (format, ty) {
        (gl::BGRA, gl::UNSIGNED_INT_8_8_8_8_REV) => out[..4].copy_from_slice(&[b, g, r, a]),
        (gl::RGBA, gl::UNSIGNED_BYTE) => out[..4].copy_from_slice(&rgba),
        (gl::BGRA, gl::UNSIGNED_SHORT_1_5_5_5_REV) => {
            let v = to_bits(a, 1) << 15 | to_bits(r, 31) << 10 | to_bits(g, 31) << 5 | to_bits(b, 31);
            out[..2].copy_from_slice(&(v.trunc::<u16>()).to_le_bytes());
        }
        (gl::BGRA, gl::UNSIGNED_SHORT_4_4_4_4_REV) => {
            let v = to_bits(a, 15) << 12 | to_bits(r, 15) << 8 | to_bits(g, 15) << 4 | to_bits(b, 15);
            out[..2].copy_from_slice(&(v.trunc::<u16>()).to_le_bytes());
        }
        _ => {}
    }
}

/// A client pixel in a colour format/type as the frame buffer's R, G, B, A.
pub fn decode_color(px: &[u8], format: u32, ty: u32) -> [u8; 4] {
    match (format, ty) {
        (gl::BGRA, gl::UNSIGNED_INT_8_8_8_8_REV) => [px[2], px[1], px[0], px[3]],
        (gl::RGBA, gl::UNSIGNED_BYTE) => [px[0], px[1], px[2], px[3]],
        (gl::BGRA, gl::UNSIGNED_SHORT_1_5_5_5_REV) => {
            let v = u32::from(u16::from_le_bytes([px[0], px[1]]));
            [from_bits((v >> 10) & 31, 31), from_bits((v >> 5) & 31, 31), from_bits(v & 31, 31), from_bits(v >> 15, 1)]
        }
        (gl::BGRA, gl::UNSIGNED_SHORT_4_4_4_4_REV) => {
            let v = u32::from(u16::from_le_bytes([px[0], px[1]]));
            [from_bits((v >> 8) & 15, 15), from_bits((v >> 4) & 15, 15), from_bits(v & 15, 15), from_bits(v >> 12, 15)]
        }
        _ => [0, 0, 0, 0],
    }
}

/// `MacOpenGL::GetOpenGLFormat`: (internal format, format, type) for a
/// `DirectDraw` pixel format. `FourCC` codes index three tables by digit
/// (`d_100a27bd0`, `d_100a27bf0`, `d_100a27c10`).
pub fn gl_format(pf: &DdPixelFormat) -> (u32, u32, u32) {
    const FALLBACK: (u32, u32, u32) = (gl::RGBA, gl::RGBA, gl::UNSIGNED_BYTE);
    if pf.flags & DDPF_FOURCC != 0 {
        let k = pf.fourcc.wrapping_sub(0x3154_5844).rotate_left(8);
        return match k {
            0 | 1 => (gl::COMPRESSED_RGBA_S3TC_DXT1, 0, 0),
            2 => (gl::COMPRESSED_RGBA_S3TC_DXT3, 0, 0),
            // 3 (DXT4) has no equivalent and takes the fallback below.
            4 => (gl::COMPRESSED_RGBA_S3TC_DXT5, 0, 0),
            _ => FALLBACK,
        };
    }
    if pf.flags & DDPF_ZBUFFER != 0 {
        return if pf.bits <= 32 && (0x1_0101_0000u64 >> pf.bits) & 1 != 0 {
            (gl::DEPTH_COMPONENT, gl::DEPTH_COMPONENT, gl::FLOAT)
        } else {
            FALLBACK
        };
    }
    if pf.flags & DDPF_ALPHAPIXELS == 0 {
        return if pf.bits == 32 { (gl::RGB8, gl::BGRA, gl::UNSIGNED_INT_8_8_8_8_REV) } else { FALLBACK };
    }
    match pf.bits {
        16 => match pf.a {
            0x8000 => (gl::RGB5_A1, gl::BGRA, gl::UNSIGNED_SHORT_1_5_5_5_REV),
            0xf000 => (gl::RGBA4, gl::BGRA, gl::UNSIGNED_SHORT_4_4_4_4_REV),
            _ => FALLBACK,
        },
        32 => (gl::RGBA8, gl::BGRA, gl::UNSIGNED_INT_8_8_8_8_REV),
        _ => FALLBACK,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strides_follow_the_alignment_rule() {
        assert_eq!(row_stride(5, 0, 4, 8), 24);
        assert_eq!(row_stride(5, 0, 2, 4), 12);
        assert_eq!(row_stride(4, 0, 2, 4), 8);
        assert_eq!(row_stride(3, 10, 4, 1), 40);
        assert_eq!(row_stride(7, 0, 4, 4), 28);
    }

    #[test]
    fn five_bit_round_trip_and_rounding() {
        for v in 0..32u32 {
            let c = from_bits(v, 31);
            assert_eq!(to_bits(c, 31), v);
        }
        assert_eq!(to_bits(255, 31), 31);
        assert_eq!(to_bits(4, 31), 0);
        assert_eq!(to_bits(5, 31), 1);
        assert_eq!(to_bits(127, 1), 0);
        assert_eq!(to_bits(128, 1), 1);
    }
}
