//! The 32-bit pixel resamplers in this module (Downsample1, Downsample4, Downsample16, Upsample4, Upsample16).
//! All share the signature `(dst, dst_stride, src, src_stride, w, h)`. Strides are in bytes and are masked with `& ~3`. `w` and `h` are the destination's dimensions.
//! The loops are do-while style, so a zero count wraps the 32-bit counter (2^32 iterations) and overflows the slice.
//! Indexing is in `u32` units from the start of each slice. The per-row offset includes the Upsample4/Upsample16 handling of a width that is not a multiple of the factor.

/// `stride & ~3` in u32 units (the `andq $-0x4` of the five).
use framework::cast::*;
fn words(stride: i64) -> isize {
    ((stride & !3) / 4).wrap::<isize>()
}

/// Averages 4x4 blocks. The 16 pixels are summed per channel (red and blue together under `0xff00ff`, green under `0xff00`), rounded by adding `0x80008` and `0x8000`, masked with `0xff00ff0` and `0xff000`, then shifted right by 4. The alpha channel comes out as 0.
/// The source row step is `srcStride >> 2` (arithmetic shift), advancing 4 source rows per output row. The destination advances by `dstStride & ~3`.
pub fn downsample16(dst: &mut [u32], dst_stride: i64, src: &[u32], src_stride: i64, w: u32, h: u32) {
    let srow = (src_stride >> 2) as isize;
    let drow = words(dst_stride);
    let mut s0: isize = 0;
    let mut d0: isize = 0;
    let mut rows = h;
    loop {
        let mut i: isize = 0;
        loop {
            let base = s0 + 4 * i;
            let mut rb: u32 = 0;
            let mut g: u32 = 0;
            for r in 0..4isize {
                for c in 0..4isize {
                    let p = src[(base + r * srow + c).cast_unsigned()];
                    rb = rb.wrapping_add(p & 0xff00ff);
                    g = g.wrapping_add(p & 0xff00);
                }
            }
            let rb = rb.wrapping_add(0x80008) & 0xff00ff0;
            let g = g.wrapping_add(0x8000) & 0xff000;
            dst[(d0 + i).cast_unsigned()] = (g | rb) >> 4;
            i += 1;
            if (i.trunc::<u32>()) == w {
                break;
            }
        }
        s0 += 4 * srow;
        d0 += drow;
        rows = rows.wrapping_sub(1);
        if rows == 0 {
            break;
        }
    }
}

/// Averages 2x2 blocks. Rounded by adding `0x20002` and `0x200`, masked with `0x3fc03fc` and `0x3fc00`, then shifted right by 2. The alpha channel is 0.
/// The source advances by `2 * (srcStride & ~3)` and the destination by `dstStride & ~3`.
pub fn downsample4(dst: &mut [u32], dst_stride: i64, src: &[u32], src_stride: i64, w: u32, h: u32) {
    let srow = words(src_stride);
    let drow = words(dst_stride);
    let mut s0: isize = 0;
    let mut d0: isize = 0;
    let mut rows = h;
    loop {
        let mut i: isize = 0;
        loop {
            let a = src[(s0 + 2 * i).cast_unsigned()];
            let b = src[(s0 + 2 * i + 1).cast_unsigned()];
            let c = src[(s0 + srow + 2 * i).cast_unsigned()];
            let d = src[(s0 + srow + 2 * i + 1).cast_unsigned()];
            let rb = (a & 0xff00ff)
                .wrapping_add(b & 0xff00ff)
                .wrapping_add(c & 0xff00ff)
                .wrapping_add(d & 0xff00ff)
                .wrapping_add(0x20002)
                & 0x3fc03fc;
            let g = (a & 0xff00)
                .wrapping_add(b & 0xff00)
                .wrapping_add(c & 0xff00)
                .wrapping_add(d & 0xff00)
                .wrapping_add(0x200)
                & 0x3fc00;
            dst[(d0 + i).cast_unsigned()] = (g | rb) >> 2;
            i += 1;
            if (i.trunc::<u32>()) == w {
                break;
            }
        }
        s0 += 2 * srow;
        d0 += drow;
        rows = rows.wrapping_sub(1);
        if rows == 0 {
            break;
        }
    }
}

/// Copies rows unchanged: `w * 4` bytes per row, computed as a 32-bit shift, repeated `h` times.
pub fn downsample1(dst: &mut [u32], dst_stride: i64, src: &[u32], src_stride: i64, w: u32, h: u32) {
    let srow = words(src_stride);
    let drow = words(dst_stride);
    let n = (w.wrapping_shl(2) / 4) as usize;
    let mut s0: isize = 0;
    let mut d0: isize = 0;
    let mut rows = h;
    loop {
        let (s, d) = (s0.cast_unsigned(), d0.cast_unsigned());
        dst[d..d + n].copy_from_slice(&src[s..s + n]);
        s0 += srow;
        d0 += drow;
        rows = rows.wrapping_sub(1);
        if rows == 0 {
            break;
        }
    }
}

/// Each source pixel expands to a 2x2 block. Writes go in the order: row 1 at columns 2i+1 then 2i, then row 0 at columns 2i+1 then 2i.
/// Processes `w >> 1` source columns and `h >> 1` source rows. The destination advances by `8 * (w >> 1) + 2 * (dstStride & ~3) - 4 * w` bytes. When `w` is odd, one column is skipped per pair of rows.
pub fn upsample4(dst: &mut [u32], dst_stride: i64, src: &[u32], src_stride: i64, w: u32, h: u32) {
    let srow = words(src_stride);
    let drow = words(dst_stride);
    let sw = w >> 1;
    let dstep = 2 * sw.wrap::<isize>() + 2 * drow - w.wrap::<isize>();
    let mut s0: isize = 0;
    let mut d0: isize = 0;
    let mut rows = h >> 1;
    loop {
        let mut i: isize = 0;
        loop {
            let p = src[(s0 + i).cast_unsigned()];
            dst[(d0 + drow + 2 * i + 1).cast_unsigned()] = p;
            dst[(d0 + drow + 2 * i).cast_unsigned()] = p;
            dst[(d0 + 2 * i + 1).cast_unsigned()] = p;
            dst[(d0 + 2 * i).cast_unsigned()] = p;
            i += 1;
            if (i.trunc::<u32>()) == sw {
                break;
            }
        }
        s0 += srow;
        d0 += dstep;
        rows = rows.wrapping_sub(1);
        if rows == 0 {
            break;
        }
    }
}

/// Each source pixel expands to a 4x4 block, written row 3, 2, 1, 0 using a shuffle and four unaligned 16-byte stores.
/// The destination row step uses `dstStride >> 2` (arithmetic shift). The destination advances by `16 * (dstStride >> 2) + 16 * (w >> 2) - 4 * w` bytes.
pub fn upsample16(dst: &mut [u32], dst_stride: i64, src: &[u32], src_stride: i64, w: u32, h: u32) {
    let srow = words(src_stride);
    let drow = (dst_stride >> 2) as isize;
    let sw = w >> 2;
    let dstep = 4 * drow + 4 * sw.wrap::<isize>() - w.wrap::<isize>();
    let mut s0: isize = 0;
    let mut d0: isize = 0;
    let mut rows = h >> 2;
    loop {
        let mut i: isize = 0;
        loop {
            let p = src[(s0 + i).cast_unsigned()];
            for r in [3isize, 2, 1, 0] {
                let at = (d0 + r * drow + 4 * i).cast_unsigned();
                dst[at..at + 4].fill(p);
            }
            i += 1;
            if (i.trunc::<u32>()) == sw {
                break;
            }
        }
        s0 += srow;
        d0 += dstep;
        rows = rows.wrapping_sub(1);
        if rows == 0 {
            break;
        }
    }
}
