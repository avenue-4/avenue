//! Bitmaps of one bit per pixel, packed into 32-bit words.

use framework::cast::*;

/// Sets a pixel: ORs `1 << x` into the word at `(pitch * y + x) >> 5` (arithmetic shift). Only `x & 31` selects the bit, because the shift count wraps modulo 32.
pub fn bit1_pixel_set(bits: &mut [u32], pitch: i32, x: i32, y: i32) {
    let word = pitch.wrapping_mul(y).wrapping_add(x) >> 5;
    bits[word.wrap::<usize>()] |= 1u32.wrapping_shl(x.cast_unsigned());
}

/// Tests a pixel: returns bit `x & 31` of the word at `(pitch * y + x) >> 5`.
pub fn bit1_pixel_test(bits: &[u32], pitch: i32, x: i32, y: i32) -> bool {
    let word = pitch.wrapping_mul(y).wrapping_add(x) >> 5;
    (bits[word.wrap::<usize>()].wrapping_shr(x.cast_unsigned()) & 1) != 0
}

/// Clears a square bitmap of side `size` by zeroing its first `(size * size) >> 5` words. Does nothing when that count is 0.
pub fn bit1_clear(bits: &mut [u32], size: i32) {
    bit1_clear_rect(bits, size, size);
}

/// Clears a `width` x `height` bitmap by zeroing its first `(width * height) >> 5` words, never more words than
/// `bits` holds. A negative cell count clears nothing.
pub fn bit1_clear_rect(bits: &mut [u32], width: i32, height: i32) {
    let cells = u64::try_from(i64::from(width) * i64::from(height)).unwrap_or(0);
    let words = usize::try_from(cells >> 5).unwrap_or(usize::MAX).min(bits.len());
    bits[..words].fill(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words past the bitmap of `cells` cells, set so a test sees whether a clear ran over them.
    const GUARD: usize = 4;

    /// A bitmap of `width` x `height` cells with every bit set, followed by [`GUARD`] set words.
    fn filled(width: i32, height: i32) -> Vec<u32> {
        vec![u32::MAX; (width * height / 32).wrap::<usize>() + GUARD]
    }

    /// Behaviour: a 640x384 bitmap and its 384x640 transpose are cleared over exactly their 7680 words.
    /// Why: a rectangular city's bitmaps hold `width * height` cells; clearing them as a square of the width overran
    /// a wide one (12800 words) and left part of a tall one set.
    #[test]
    fn clear_rect_zeroes_exactly_a_rectangular_bitmap() {
        for (width, height) in [(640, 384), (384, 640)] {
            let mut bits = filled(width, height);
            bit1_clear_rect(&mut bits, width, height);
            let (cleared, guard) = bits.split_at(7680);
            assert!(cleared.iter().all(|&w| w == 0), "{width}x{height}");
            assert!(guard.iter().all(|&w| w == u32::MAX), "{width}x{height}: cleared past the bitmap");
        }
    }

    /// Behaviour: a clear larger than the bitmap stops at its end. Why: the slice is the bound, so a size that does
    /// not match the allocation cannot panic.
    #[test]
    fn clear_rect_stops_at_the_end_of_the_bitmap() {
        let mut bits = vec![u32::MAX; 7680];
        bit1_clear_rect(&mut bits, 640, 640);
        assert!(bits.iter().all(|&w| w == 0));
    }

    /// Behaviour: no cells, or a negative count, clear nothing.
    #[test]
    fn clear_rect_of_no_cells_clears_nothing() {
        for (width, height) in [(0, 384), (640, 0), (-640, 384), (31, 1)] {
            let mut bits = vec![u32::MAX; 8];
            bit1_clear_rect(&mut bits, width, height);
            assert!(bits.iter().all(|&w| w == u32::MAX), "{width}x{height}");
        }
    }

    /// Behaviour: the square clear of a 64x64 city zeroes its 128 words and nothing after. Why: square cities keep
    /// the original game's clear word for word.
    #[test]
    fn square_clear_is_the_rectangle_of_its_side() {
        let mut bits = filled(64, 64);
        bit1_clear(&mut bits, 64);
        assert!(bits[..128].iter().all(|&w| w == 0));
        assert!(bits[128..].iter().all(|&w| w == u32::MAX));
    }

    /// Behaviour: a pixel set at the far corner of a 640x384 bitmap is read back there and lands in its last word.
    #[test]
    fn far_corner_of_a_rectangular_bitmap_is_its_last_bit() {
        let mut bits = vec![0u32; 7680];
        bit1_pixel_set(&mut bits, 640, 639, 383);
        assert!(bit1_pixel_test(&bits, 640, 639, 383));
        assert_eq!(bits[7679], 1 << 31);
    }
}
