//! Converts rows of pixels between two RGB layouts through four 256-entry tables, one per source byte.
//! Used when loading BMP snapshots for the snapshot album and when loading TGA images from records.
//! Tested in `tests/rgb_converter.rs` against reference output: the formats, and the tables for pairs of formats and converted images.

/// Bits per pixel and the four channel masks.
use crate::cast::*;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Format {
    pub bits: u32,
    pub alpha: u32,
    pub red: u32,
    pub green: u32,
    pub blue: u32,
}

impl Format {
    /// Builds the layout for `from_color_type`: color types 4..=9 have defined layouts; any other type gives all zeros (the zeroed default).
    pub fn from_color_type(color_type: u32) -> Format {
        let f = |bits, alpha, red, green, blue| Format { bits, alpha, red, green, blue };
        match color_type {
            4 => f(16, 0, 0x7C00, 0x3E0, 0x1F),
            5 => f(16, 0, 0xF800, 0x7E0, 0x1F),
            6 => f(16, 0x8000, 0x7C00, 0x3E0, 0x1F),
            7 => f(16, 0xF000, 0xF00, 0xF0, 0xF),
            8 => f(32, 0, 0xFF_0000, 0xFF00, 0xFF),
            9 => f(32, 0xFF00_0000, 0xFF_0000, 0xFF00, 0xFF),
            _ => Format::default(),
        }
    }

    fn masks(&self) -> [u32; 4] {
        [self.alpha, self.red, self.green, self.blue]
    }
}

/// The converter: `table[k][v]` is what source byte `k` with value `v` adds to
/// the destination pixel. Layout as in the binary: 1024 ints, then the source
/// and destination bytes per pixel.
#[derive(Clone)]
pub struct RGBColorConverter {
    pub table: [[u32; 256]; 4],
    /// Source bytes per pixel (`src.bits >> 3`).
    pub src_bytes: u32,
    /// Destination bytes per pixel.
    pub dst_bytes: u32,
}

/// Right shift that brings a mask down to bit 0 (its trailing zeros; 0 for 0).
fn low_shift(mask: u32) -> u32 {
    if mask == 0 { 0 } else { mask.trailing_zeros() & 0xFF }
}

/// Number of left shifts that make the mask negative as an int (its leading
/// zeros; 0 for a mask with bit 31 set or for 0). The loop in `SetFormats` is
/// `while (v > 0) { v <<= 1; n++; }`.
fn high_shift(mask: u32) -> u32 {
    let mut v = mask.cast_signed();
    let mut n = 0u32;
    while v > 0 {
        v = v.wrapping_shl(1);
        n += 1;
    }
    n & 0xFF
}

impl RGBColorConverter {
    /// Builds the converter for the given destination and source formats.
    /// Each source channel is brought down to bit 0, scaled by `0xFFFFFFFF / (mask >> shift)` (wrapping 32-bit product, which spreads it over the whole word), shifted down by the leading zeros of the destination mask and masked. Byte 0's table also carries every destination mask the source has no channel for (opaque alpha).
    pub fn new(dst: &Format, src: &Format) -> RGBColorConverter {
        let (dm, sm) = (dst.masks(), src.masks());
        let down = sm.map(low_shift);
        let scale: [u32; 4] = std::array::from_fn(|c| if sm[c] == 0 { 0 } else { u32::MAX / (sm[c] >> down[c]) });
        let up = dm.map(high_shift);
        let mut fill = 0u32;
        for c in 0..4 {
            if sm[c] == 0 {
                fill = fill.wrapping_add(dm[c]);
            }
        }
        let mut table = [[0u32; 256]; 4];
        for (k, row) in table.iter_mut().enumerate() {
            for (v, slot) in row.iter_mut().enumerate() {
                let x = (v.trunc::<u32>()).wrapping_shl(8 * k.trunc::<u32>());
                let mut sum = if k == 0 { fill } else { 0 };
                for c in 0..4 {
                    let channel = ((sm[c] & x) >> down[c]).wrapping_mul(scale[c]) >> up[c];
                    sum = sum.wrapping_add(dm[c] & channel);
                }
                *slot = sum;
            }
        }
        RGBColorConverter { table, src_bytes: src.bits >> 3, dst_bytes: dst.bits >> 3 }
    }

    fn pixel(&self, s: &[u8]) -> u32 {
        let mut v = 0u32;
        for (k, &b) in s.iter().enumerate() {
            v = v.wrapping_add(self.table[k][b as usize]);
        }
        v
    }

    /// Converts `height` rows of `width` pixels from `src` to `dst`.
    /// Only destinations of 2, 3 and 4 bytes from sources of 2, 3 and 4 bytes are converted; any other pair leaves the destination as it was. 3-byte destinations get the low three bytes of the sum, 2-byte ones the low two.
    /// # Safety
    /// `dst` and `src` must cover `height` rows of `width` pixels at the given strides (which may be negative).
    pub unsafe fn convert_raw(
        &self,
        dst: *mut u8,
        dst_stride: isize,
        src: *const u8,
        src_stride: isize,
        width: u32,
        height: u32,
    ) {
        let (sb, db) = (self.src_bytes as usize, self.dst_bytes as usize);
        if !matches!(db, 2..=4) || !matches!(sb, 2..=4) {
            return;
        }
        let (mut d, mut s) = (dst, src);
        for _ in 0..height {
            for x in 0..width as usize {
                // SAFETY: the caller guarantees `width` pixels of `sb` bytes readable from each row start.
                let sp = unsafe { s.add(x * sb) };
                // SAFETY: as above, `sb` readable bytes at `sp`, only read during this call.
                let v = self.pixel(unsafe { std::slice::from_raw_parts(sp, sb) });
                // SAFETY: the caller guarantees `width` pixels of `db` bytes writable from each row start.
                let dp = unsafe { d.add(x * db) };
                // SAFETY: as above, `db` writable bytes at `dp`; dst and src do not overlap (caller contract).
                let out = unsafe { std::slice::from_raw_parts_mut(dp, db) };
                out.copy_from_slice(&v.to_le_bytes()[..db]);
            }
            d = d.wrapping_offset(dst_stride);
            s = s.wrapping_offset(src_stride);
        }
    }

    /// [`Self::convert_raw`] over slices, rows top to bottom at positive strides.
    pub fn convert(&self, dst: &mut [u8], dst_stride: usize, src: &[u8], src_stride: usize, width: u32, height: u32) {
        if height == 0 || width == 0 {
            return;
        }
        let (sb, db) = (self.src_bytes as usize, self.dst_bytes as usize);
        let last = (height as usize - 1, width as usize);
        assert!(
            src.len() >= last.0 * src_stride + last.1 * sb && dst.len() >= last.0 * dst_stride + last.1 * db,
            "rows out of the slices"
        );
        if !matches!(db, 2..=4) || !matches!(sb, 2..=4) {
            return;
        }
        // Row-by-row at explicit offsets so any positive stride (even overlapping or zero) behaves like convert_raw.
        for y in 0..height as usize {
            let drow = &mut dst[y * dst_stride..][..width as usize * db];
            let srow = &src[y * src_stride..][..width as usize * sb];
            for (out, px) in drow.chunks_exact_mut(db).zip(srow.chunks_exact(sb)) {
                out.copy_from_slice(&self.pixel(px).to_le_bytes()[..db]);
            }
        }
    }
}
