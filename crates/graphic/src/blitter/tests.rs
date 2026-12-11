//! The slice walk of `blt_rect` against the original pointer walk (`blt_rect_overlapping`), over
//! every format pair, with and without the color key, several sizes and strides (including
//! negative ones), on deterministic pseudo-random pixels.

use super::*;
use crate::color_type::BLITTER_FORMATS;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16).trunc::<u32>()
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next().trunc::<u8>()).collect()
    }
}

fn desc(buf: &mut [u8], origin: isize, stride: isize, w: u32, h: u32, bytes: u32) -> BufferSurfaceDesc {
    BufferSurfaceDesc {
        // SAFETY: `origin` is inside `buf` (the callers build it from the row span).
        bits: unsafe { buf.as_mut_ptr().offset(origin) },
        stride,
        width: w,
        height: h,
        color_type: 0,
        bytes_per_pixel: bytes,
        layer: false,
    }
}

fn run_case(
    rng: &mut Rng,
    dst_fmt: usize,
    src_fmt: usize,
    key: bool,
    w: u32,
    h: u32,
    d_pad: usize,
    s_pad: usize,
    d_neg: bool,
    s_neg: bool,
) {
    let blitter =
        Blitter { dst: BLITTER_FORMATS[dst_fmt], src: BLITTER_FORMATS[src_fmt], color_key: key, force_opaque: false };
    let (db, sb) = (blitter.dst.bytes as usize, blitter.src.bytes as usize);
    let d_stride = (w as usize * db + d_pad).cast_signed() * if d_neg { -1 } else { 1 };
    let s_stride = (w as usize * sb + s_pad).cast_signed() * if s_neg { -1 } else { 1 };
    let (dlo, dhi) = row_span(w, h, d_stride, db.trunc::<u32>());
    let (slo, shi) = row_span(w, h, s_stride, sb.trunc::<u32>());
    let src_bytes = rng.bytes((shi - slo).cast_unsigned());
    let dst_bytes = rng.bytes((dhi - dlo).cast_unsigned());
    // a key that some pixels of the sample match: the masked value of the first source pixel
    let first = get_px(&src_bytes, (-slo).cast_unsigned(), sb.trunc::<u32>());
    let info =
        BltInfo { has_color_key: key, color_key: first & (blitter.src.red | blitter.src.green | blitter.src.blue) };

    // the original pointer walk
    let mut want = dst_bytes.clone();
    let mut src_old = src_bytes.clone();
    let dd = desc(&mut want, -dlo, d_stride, w, h, db.trunc::<u32>());
    let sd = desc(&mut src_old, -slo, s_stride, w, h, sb.trunc::<u32>());
    // SAFETY: both buffers are the exact row spans.
    unsafe { blitter.blt_rect_overlapping(w, h, &dd, &sd, &info) };

    // the slice walk
    let mut got = dst_bytes.clone();
    blitter.blt_rect_slices(w, h, &mut got, -dlo, d_stride, &src_bytes, -slo, s_stride, &info);
    assert_eq!(
        got, want,
        "slices: dst {dst_fmt} src {src_fmt} key {key} {w}x{h} pad {d_pad}/{s_pad} neg {d_neg}/{s_neg}"
    );

    // the public entry point (distinct buffers: the slice path)
    let mut got2 = dst_bytes.clone();
    let mut src2 = src_bytes.clone();
    let dd = desc(&mut got2, -dlo, d_stride, w, h, db.trunc::<u32>());
    let sd = desc(&mut src2, -slo, s_stride, w, h, sb.trunc::<u32>());
    // SAFETY: both buffers are the exact row spans.
    unsafe { blitter.blt_rect(w, h, &dd, &sd, &info) };
    assert_eq!(got2, want, "blt_rect: dst {dst_fmt} src {src_fmt} key {key} {w}x{h}");
    assert_eq!(src2, src_bytes, "the source is not written");
}

#[test]
fn slice_walk_equals_pointer_walk_for_every_format_pair() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for dst_fmt in 0..BLITTER_FORMATS.len() {
        for src_fmt in 0..BLITTER_FORMATS.len() {
            for key in [false, true] {
                for &(w, h) in &[(1u32, 1u32), (3, 2), (8, 5), (17, 3)] {
                    run_case(&mut rng, dst_fmt, src_fmt, key, w, h, 0, 0, false, false);
                    run_case(&mut rng, dst_fmt, src_fmt, key, w, h, 6, 3, false, false);
                }
            }
        }
    }
}

#[test]
fn bottom_up_strides_walk_the_same_pixels() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for dst_fmt in [0usize, 3, 5] {
        for src_fmt in [1usize, 2, 4, 5] {
            for key in [false, true] {
                run_case(&mut rng, dst_fmt, src_fmt, key, 9, 4, 2, 0, true, false);
                run_case(&mut rng, dst_fmt, src_fmt, key, 9, 4, 0, 2, false, true);
                run_case(&mut rng, dst_fmt, src_fmt, key, 5, 6, 4, 4, true, true);
            }
        }
    }
}

#[test]
fn overlapping_rows_keep_the_pointer_walk() {
    // One buffer, source rows one pixel ahead of the destination rows: the blit sees its own writes.
    let blitter = Blitter { dst: FMT, src: FMT, color_key: false, force_opaque: false };
    let mut buf: Vec<u8> = (0..64u8).collect();
    let mut want = buf.clone();
    let w = 6u32;
    let stride = 16isize;
    let dst = desc(&mut want, 0, stride, w, 2, 4);
    // SAFETY: `want` has at least 4 bytes (the rectangles are inside it), so offset 4 is in bounds.
    let src = BufferSurfaceDesc { bits: unsafe { want.as_mut_ptr().add(4) }, ..dst };
    let info = BltInfo::default();
    // reference: the pointer walk on the one buffer
    // SAFETY: both rectangles are inside `want`.
    unsafe { blitter.blt_rect_overlapping(w, 2, &dst, &src, &info) };
    // public entry: must detect the overlap and give the same bytes
    let dst2 = desc(&mut buf, 0, stride, w, 2, 4);
    // SAFETY: `buf` has at least 4 bytes (the rectangles are inside it), so offset 4 is in bounds.
    let src2 = BufferSurfaceDesc { bits: unsafe { buf.as_mut_ptr().add(4) }, ..dst2 };
    // SAFETY: both rectangles are inside `buf`.
    unsafe { blitter.blt_rect(w, 2, &dst2, &src2, &info) };
    assert_eq!(buf, want);
}

const FMT: RGBFormat = crate::color_type::FMT_ARGB8888;

/// Behaviour: copying 4 ARGB8888 pixels (16 bytes per row) into an 8-byte destination panics on the slice bounds.
/// Why: a row that does not fit must stop the copy with a bounds error instead of reading or writing past the buffer.
#[test]
#[should_panic(expected = "range end index 12 out of range for slice of length 8")]
fn a_row_that_does_not_fit_panics_instead_of_reading_out_of_bounds() {
    let blitter = Blitter { dst: FMT, src: FMT, color_key: false, force_opaque: false };
    let mut dst = vec![0u8; 8];
    let src = vec![0u8; 16];
    blitter.blt_rect_slices(4, 1, &mut dst, 0, 16, &src, 0, 16, &BltInfo::default());
}
