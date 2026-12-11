//! Fast-compression COM component: a `RefPack` compressor and decompressor exposed through the `Compressor` interface. The `RefPack` coder itself lives in `framework::refpack`.
//! Slots take slices and `&mut u32` rather than raw pointers. A buffer too short for the output returns false instead of being overrun.

use std::cell::Cell;
use std::rc::Rc;

use framework::Object;
use framework::cast::*;
use framework::string::EngineString;

/// Interface ID for `Compressor`, as answered by the interface lookup.
pub const IID_IGZ_COMPRESSOR: u32 = 0x8359_908e;
/// Class ID under which the fast-compression component is registered.
pub const CLSID_RZ_FAST_COMPRESSION3: u32 = 0x0359_90a3;

/// `Compressor`: the compressor interface, with 11 vtable slots. Slots 9 and 10 are destructors.
pub trait Compressor: Object {
    /// Compresses `src` into `dst` and stores the number of bytes written in `out_len`.
    /// Returns true on success.
    fn compress_data(&self, src: &[u8], dst: &mut [u8], out_len: &mut u32) -> bool;
    /// Decompresses `src` into `dst` and stores the number of bytes written in `out_len`.
    /// Returns true on success.
    fn decompress_data(&self, src: &[u8], dst: &mut [u8], out_len: &mut u32) -> bool;
    /// Returns the size of buffer needed to hold `n` bytes of compressed output in the worst case.
    fn get_max_length_required_for_compressed_data(&self, n: u32) -> u32;
    /// Returns the length of the compressed data stored at `src`.
    fn get_length_of_compressed_data(&self, src: &[u8]) -> u32;
    /// Returns the length of the decompressed data described by `src`.
    fn get_length_of_decompressed_data(&self, src: &[u8]) -> u32;
    /// Writes the name and version of this compressor into `out`.
    fn get_compression_version_string(&self, out: &mut EngineString);
}
framework::interface_id!(dyn Compressor = IID_IGZ_COMPRESSOR);

/// Fast compressor that keeps a quick-mode flag in `quick`.
/// The reference count is kept by the `Rc` wrapper instead of a separate counter, unlike the
/// original game.
pub struct FastCompression3 {
    /// Set when quick compression is enabled; the encoder reads bit 0 of this flag.
    quick: Cell<bool>,
}

fn be(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0u32, |v, &b| (v << 8) | u32::from(b))
}

impl FastCompression3 {
    /// Creates a new instance with its count and flag zeroed.
    pub fn new() -> Rc<Self> {
        Rc::new(FastCompression3 { quick: Cell::new(false) })
    }

    /// Sets the quick-compression flag.
    pub fn enable_quick_compression(&self, on: bool) {
        self.quick.set(on);
    }

    /// Checks that a buffer looks like valid compressed data: it must be at least 7 bytes long, the big-endian u16 at offset 4 must be 0x10fb or 0x11fb, and both the compressed length and the decompressed length must be at most `0x100_0000`.
    pub fn validate_compressed_data(&self, src: &[u8], n: u32) -> bool {
        if n < 7 || src.len() < 7 {
            return false;
        }
        let magic = be(&src[4..6]);
        if magic != 0x10fb && magic != 0x11fb {
            return false;
        }
        if src.len() < 12 && magic != 0x10fb {
            return false;
        }
        let c = self.get_length_of_compressed_data(src);
        let d = self.get_length_of_decompressed_data(src);
        c <= 0x100_0000 && d < 0x100_0001
    }
}

impl Object for FastCompression3 {
    // Answers the `IUnknown` ID (1) and the `Compressor` ID with this component.
    framework::interfaces! { FastCompression3 {
        dyn framework::Object,
        dyn crate::fast_compression::Compressor,
    } }
    // AddRef/Release: the `Rc` (the original's count has no last-release action and no reader).
}

impl Compressor for FastCompression3 {
    /// Compresses `src` with `RefPack`. The stream is written at offset 4 of `dst`, after a `0x10fb` marker and a 3-byte big-endian size. Bit 0 of the quick-compression flag selects the `RefPack` variant.
    /// The total length (encoded size plus the 4-byte prefix) is stored in `out_len` and as a u32 at the start of `dst`. Returns true when that total is non-zero.
    fn compress_data(&self, src: &[u8], dst: &mut [u8], out_len: &mut u32) -> bool {
        let packed = framework::refpack::compress(src, self.quick.get());
        let total = packed.len() + 4;
        if dst.len() < total {
            *out_len = 0;
            return false;
        }
        dst[4..total].copy_from_slice(&packed);
        dst[..4].copy_from_slice(&(total.trunc::<u32>()).to_le_bytes());
        *out_len = total.trunc::<u32>();
        *out_len != 0
    }
    /// Decompresses the `RefPack` stream at offset 4 of `src` into `dst` and stores the produced length in `out_len`.
    /// A zero length counts as failure only when the length reported by `get_length_of_decompressed_data` is non-zero.
    fn decompress_data(&self, src: &[u8], dst: &mut [u8], out_len: &mut u32) -> bool {
        let n = match src.get(4..).map(framework::refpack::decompress) {
            Some(Ok(v)) if v.len() <= dst.len() => {
                dst[..v.len()].copy_from_slice(&v);
                v.len().trunc::<u32>()
            }
            _ => 0,
        };
        *out_len = n;
        !(n == 0 && self.get_length_of_decompressed_data(src) != 0)
    }
    /// Upper bound on the compressed size for `n` input bytes: `n * 5 * 3 / 10 + 1024`, computed in u32 arithmetic.
    fn get_max_length_required_for_compressed_data(&self, n: u32) -> u32 {
        n.wrapping_mul(5).wrapping_mul(3) / 10 + 1024
    }
    /// Returns the compressed length stored as a u32 at offset 0.
    fn get_length_of_compressed_data(&self, src: &[u8]) -> u32 {
        src.first_chunk::<4>().map_or(0, |b| u32::from_le_bytes(*b))
    }
    /// Returns the decompressed size. If the big-endian u16 at offset 4 is `0x10fb`, it is the 3-byte big-endian value at offset 6. Otherwise it is the 3-byte value at offset 9.
    fn get_length_of_decompressed_data(&self, src: &[u8]) -> u32 {
        // A stream too short for its header reports no length.
        let Some(head) = src.get(4..6) else { return 0 };
        let at = if be(head) == 0x10fb { 6 } else { 9 };
        src.get(at..at + 3).map_or(0, be)
    }
    /// Assigns `out` the 4-byte short-form version string `"0990"`.
    fn get_compression_version_string(&self, out: &mut EngineString) {
        // l56.f9 = 809053744 = 0x30393930: bytes 30 39 39 30 in memory, "0990".
        let b = 809053744u32.to_le_bytes();
        *out = EngineString::from_str(std::str::from_utf8(&b).unwrap_or(""));
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_short_streams {
    use super::*;

    /// Streams shorter than their header report a zero length instead of panicking.
    #[test]
    fn short_streams_report_zero_lengths() {
        let c = FastCompression3::new();
        assert_eq!(c.get_length_of_compressed_data(&[]), 0);
        assert_eq!(c.get_length_of_decompressed_data(&[]), 0);
        assert_eq!(c.get_length_of_decompressed_data(&[0, 0, 0, 0, 0x10, 0xfb, 0, 0]), 0);
        assert_eq!(c.get_length_of_decompressed_data(&[0; 11]), 0);
    }

    /// A 10FB header of exactly 9 bytes reads its 3-byte big-endian length.
    #[test]
    fn nine_byte_10fb_header_reads() {
        let c = FastCompression3::new();
        assert_eq!(c.get_length_of_decompressed_data(&[0, 0, 0, 0, 0x10, 0xfb, 1, 2, 3]), 0x010203);
    }
}
