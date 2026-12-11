//! The canonical 32-byte vertex: xyz position, diffuse colour, and two uv sets (FVF 0x242). Every vertex is stored in this one layout, which is what the GL-style consumer and, here, the wgpu side read.
//! Vertices are handled as 32-bit words, so floats keep their exact bits and the colour keeps its byte order.
//! The colour word is read as `glColorPointer(4, GL_UNSIGNED_BYTE)`: its bytes in memory are R, G, B, A (little-endian `0xAABBGGRR`), so ARGB input must be swapped into this order.

use bytemuck::{Pod, Zeroable};

use crate::simgl_help::vertex_format::pack_standard_vertex_format;

/// `sVF_V3F_C4UB_2T2F` as 32-bit words: x, y, z, colour, u0, v0, u1, v1.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct CanonicalVertex(pub [u32; 8]);

/// Byte size of the canonical vertex (`CDirect3DVertexBuffer7::GetFVFSize(0x242)`).
pub const CANONICAL_VERTEX_SIZE: usize = 32;

/// FVF of the driver's vertex buffer (`D3DFVF_XYZ` | `D3DFVF_DIFFUSE` | `D3DFVF_TEX2`).
pub const CANONICAL_FVF: u32 = 0x242;

/// Packed vertex formats `CopyToVertexBuffer_V3F_C4UB_2T2F` dispatches on.
mod packed {
    pub const V3F: u32 = 0x8000_0001;
    pub const V3F_C4UB: u32 = 0x8000_0101;
    pub const V3F_T2F: u32 = 0x8000_4001;
    pub const V3F_2T2F: u32 = 0x8000_8001;
    pub const V3F_C4UB_T2F: u32 = 0x8000_4101;
    pub const V3F_C4UB_2T2F: u32 = 0x8000_8101;
}

#[inline]
fn word(src: &[u8], at: usize) -> u32 {
    match src.get(at..at + 4) {
        Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        None => 0,
    }
}

/// Source layouts of `nSGLDX7::ConvertVertices` (one overload each).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceLayout {
    V3F,
    V3fC4ub,
    V3fT2f,
    V3f2T2f,
    V3fC4ubT2f,
}

/// The `N` words at byte `at` of `src`: one range check for the whole run, and the word-by-word
/// reading (missing words read as 0) only when the source ends inside it.
#[inline]
fn words<const N: usize>(src: &[u8], at: usize) -> [u32; N] {
    match at.checked_add(N * 4).and_then(|end| src.get(at..end)) {
        Some(b) => std::array::from_fn(|k| u32::from_le_bytes([b[k * 4], b[k * 4 + 1], b[k * 4 + 2], b[k * 4 + 3]])),
        None => std::array::from_fn(|k| word(src, at + k * 4)),
    }
}

/// Reads `N` words per vertex, `stride_words` apart, into the first `count` vertices of `dst`
/// through `put` (which picks the canonical words they go to).
#[inline]
fn convert_with<const N: usize>(
    dst: &mut [CanonicalVertex],
    src: &[u8],
    stride_words: usize,
    count: usize,
    put: impl Fn(&mut [u32; 8], [u32; N]),
) {
    let stride = stride_words * 4;
    for (i, d) in dst.iter_mut().take(count).enumerate() {
        put(&mut d.0, words::<N>(src, i * stride));
    }
}

/// `nSGLDX7::ConvertVertices(dst`, src, strideInWords, count): words the
/// source format lacks are left as they are in `dst`, except the colour,
/// which becomes 0xFFFFFFFF.
pub fn convert_vertices(
    dst: &mut [CanonicalVertex],
    src: &[u8],
    stride_words: usize,
    count: usize,
    layout: SourceLayout,
) {
    const WHITE: u32 = 0xffff_ffff;
    match layout {
        SourceLayout::V3F => convert_with::<3>(dst, src, stride_words, count, |d, w| {
            d[..4].copy_from_slice(&[w[0], w[1], w[2], WHITE]);
        }),
        SourceLayout::V3fC4ub => convert_with::<4>(dst, src, stride_words, count, |d, w| {
            d[..4].copy_from_slice(&w);
        }),
        SourceLayout::V3fT2f => convert_with::<5>(dst, src, stride_words, count, |d, w| {
            d[..6].copy_from_slice(&[w[0], w[1], w[2], WHITE, w[3], w[4]]);
        }),
        SourceLayout::V3f2T2f => convert_with::<7>(dst, src, stride_words, count, |d, w| {
            *d = [w[0], w[1], w[2], WHITE, w[3], w[4], w[5], w[6]];
        }),
        SourceLayout::V3fC4ubT2f => convert_with::<6>(dst, src, stride_words, count, |d, w| {
            d[..6].copy_from_slice(&w);
        }),
    }
}

/// The canonical layout at its own 32-byte stride: the first `count` vertices of `dst` take the
/// source's words as they are. The whole vertices the source holds go over in one block copy (the
/// source bytes are the little-endian words of the canonical vertex); a vertex the source ends
/// inside, and any past it, read their missing words as 0.
fn copy_canonical(count: usize, src: &[u8], dst: &mut [CanonicalVertex]) {
    let n = count.min(dst.len());
    let whole = (src.len() / CANONICAL_VERTEX_SIZE).min(n);
    let (head, tail) = dst[..n].split_at_mut(whole);
    let bytes = &src[..whole * CANONICAL_VERTEX_SIZE];
    #[cfg(target_endian = "little")]
    bytemuck::cast_slice_mut::<CanonicalVertex, u8>(head).copy_from_slice(bytes);
    #[cfg(not(target_endian = "little"))]
    for (d, s) in head.iter_mut().zip(bytes.as_chunks::<CANONICAL_VERTEX_SIZE>().0) {
        d.0 = std::array::from_fn(|k| u32::from_le_bytes([s[k * 4], s[k * 4 + 1], s[k * 4 + 2], s[k * 4 + 3]]));
    }
    for (i, d) in tail.iter_mut().enumerate() {
        d.0 = words::<8>(src, (whole + i) * CANONICAL_VERTEX_SIZE);
    }
}

/// `cPrimitiveManager::CopyToVertexBuffer_V3F_C4UB_2T2F(format`, stride,
/// count, src, dst). Only the five layouts above (and the canonical format
/// itself, when the stride is exactly 32) are copied; any other format —
/// or a stride that is not a multiple of 4 — leaves `dst` untouched, so the
/// GPU then sees whatever the vertex buffer held.
pub fn copy_to_vertex_buffer(format: u32, stride: u32, count: usize, src: &[u8], dst: &mut [CanonicalVertex]) {
    let packed = if stride.trailing_zeros() >= 2 { pack_standard_vertex_format(format) } else { 0 };
    let words = (stride >> 2) as usize;
    let layout = match packed {
        packed::V3F_2T2F => SourceLayout::V3f2T2f,
        packed::V3F_C4UB => SourceLayout::V3fC4ub,
        packed::V3F_T2F => SourceLayout::V3fT2f,
        packed::V3F_C4UB_T2F => SourceLayout::V3fC4ubT2f,
        packed::V3F => SourceLayout::V3F,
        packed::V3F_C4UB_2T2F if stride == 32 => {
            copy_canonical(count, src, dst);
            return;
        }
        _ => return,
    };
    convert_vertices(dst, src, words, count, layout);
}

#[cfg(test)]
mod tests {
    //! The fast copies must write exactly the words the word-by-word reading writes: a short
    //! source reads its missing words as 0, a layout writes only its own words (and the colour of
    //! the layouts without one), and nothing past `count` or `dst` is touched.
    use super::*;

    /// The word-by-word copy the fast paths replace, kept as the reference.
    fn reference_convert(
        dst: &mut [CanonicalVertex],
        src: &[u8],
        stride_words: usize,
        count: usize,
        layout: SourceLayout,
    ) {
        for (i, d) in dst.iter_mut().take(count).enumerate() {
            let s = i * stride_words * 4;
            let w = |k: usize| word(src, s + k * 4);
            match layout {
                SourceLayout::V3F => {
                    d.0[0] = w(0);
                    d.0[1] = w(1);
                    d.0[2] = w(2);
                    d.0[3] = 0xffff_ffff;
                }
                SourceLayout::V3fC4ub => d.0[..4].copy_from_slice(&[w(0), w(1), w(2), w(3)]),
                SourceLayout::V3fT2f => d.0[..6].copy_from_slice(&[w(0), w(1), w(2), 0xffff_ffff, w(3), w(4)]),
                SourceLayout::V3f2T2f => {
                    d.0.copy_from_slice(&[w(0), w(1), w(2), 0xffff_ffff, w(3), w(4), w(5), w(6)]);
                }
                SourceLayout::V3fC4ubT2f => d.0[..6].copy_from_slice(&[w(0), w(1), w(2), w(3), w(4), w(5)]),
            }
        }
    }

    fn reference_copy(format: u32, stride: u32, count: usize, src: &[u8], dst: &mut [CanonicalVertex]) {
        let packed = if stride.trailing_zeros() >= 2 { pack_standard_vertex_format(format) } else { 0 };
        let words = (stride >> 2) as usize;
        let layout = match packed {
            packed::V3F_2T2F => SourceLayout::V3f2T2f,
            packed::V3F_C4UB => SourceLayout::V3fC4ub,
            packed::V3F_T2F => SourceLayout::V3fT2f,
            packed::V3F_C4UB_T2F => SourceLayout::V3fC4ubT2f,
            packed::V3F => SourceLayout::V3F,
            packed::V3F_C4UB_2T2F if stride == 32 => {
                for (i, d) in dst.iter_mut().take(count).enumerate() {
                    for k in 0..8 {
                        d.0[k] = word(src, i * 32 + k * 4);
                    }
                }
                return;
            }
            _ => return,
        };
        reference_convert(dst, src, words, count, layout);
    }

    /// xorshift64*: a fixed pseudo-random stream, the same on every run.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }

        fn bytes(&mut self, n: usize) -> Vec<u8> {
            (0..n).map(|_| self.next().to_le_bytes()[3]).collect()
        }

        fn vertices(&mut self, n: usize) -> Vec<CanonicalVertex> {
            (0..n).map(|_| CanonicalVertex(std::array::from_fn(|_| (self.next() >> 7) as u32))).collect()
        }
    }

    const FORMATS: [u32; 12] = [
        crate::simgl_help::vertex_format::vf::V3F,
        crate::simgl_help::vertex_format::vf::V3F_C4UB,
        crate::simgl_help::vertex_format::vf::V3F_T2F,
        crate::simgl_help::vertex_format::vf::V3F_2T2F,
        crate::simgl_help::vertex_format::vf::V3F_C4UB_T2F,
        crate::simgl_help::vertex_format::vf::V3F_C4UB_2T2F,
        crate::simgl_help::vertex_format::vf::V3F_N3F,
        packed::V3F_C4UB_2T2F,
        packed::V3F_C4UB,
        packed::V3F_2T2F,
        0,
        0x7777,
    ];

    /// Every format, stride (aligned or not, shorter or longer than the format), count (past the
    /// destination too) and source length (whole, cut inside a vertex, empty) copies the same
    /// words as the reference.
    #[test]
    fn fast_copy_matches_the_word_by_word_copy() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for round in 0..4000 {
            let format = FORMATS[rng.below(FORMATS.len())];
            let stride = match rng.below(4) {
                0 => 32,
                1 => [12, 16, 20, 24, 28, 36, 40][rng.below(7)],
                2 => (rng.below(12) * 4) as u32,
                _ => rng.below(48) as u32,
            };
            let count = rng.below(40);
            let dst_len = rng.below(48);
            let full = count * stride as usize + 32;
            let src_len = match rng.below(4) {
                0 => full,
                1 => rng.below(full + 1),
                2 => 0,
                _ => full.saturating_sub(rng.below(9)),
            };
            let src = rng.bytes(src_len);
            let start = rng.vertices(dst_len);
            let (mut fast, mut slow) = (start.clone(), start);
            copy_to_vertex_buffer(format, stride, count, &src, &mut fast);
            reference_copy(format, stride, count, &src, &mut slow);
            assert_eq!(fast, slow, "round {round}: format {format:#x} stride {stride} count {count} src {src_len}");
        }
    }

    /// The same for the layouts called directly, any stride in words.
    #[test]
    fn fast_convert_matches_the_word_by_word_convert() {
        let layouts = [
            SourceLayout::V3F,
            SourceLayout::V3fC4ub,
            SourceLayout::V3fT2f,
            SourceLayout::V3f2T2f,
            SourceLayout::V3fC4ubT2f,
        ];
        let mut rng = Rng(0x0123_4567_89ab_cdef);
        for round in 0..4000 {
            let layout = layouts[rng.below(layouts.len())];
            let stride_words = rng.below(12);
            let count = rng.below(40);
            let full = count * stride_words * 4 + 32;
            let src_len = if rng.below(2) == 0 { full } else { rng.below(full + 1) };
            let src = rng.bytes(src_len);
            let dst_len = rng.below(48);
            let start = rng.vertices(dst_len);
            let (mut fast, mut slow) = (start.clone(), start);
            convert_vertices(&mut fast, &src, stride_words, count, layout);
            reference_convert(&mut slow, &src, stride_words, count, layout);
            assert_eq!(fast, slow, "round {round}: {layout:?} stride {stride_words} count {count} src {src_len}");
        }
    }

    /// The canonical layout with its own stride is one block copy of the whole vertices the
    /// source holds; the vertex it ends inside keeps reading its missing words as 0.
    #[test]
    fn canonical_copy_takes_whole_vertices_then_zero_fills_the_cut_one() {
        let src: Vec<u8> = (0..(2 * 32 + 6)).map(|i| i as u8 + 1).collect();
        let mut dst = vec![CanonicalVertex([0xdead_beef; 8]); 4];
        copy_canonical(3, &src, &mut dst);
        assert_eq!(dst[0].0[0], u32::from_le_bytes([1, 2, 3, 4]));
        assert_eq!(dst[1].0[7], u32::from_le_bytes([61, 62, 63, 64]));
        assert_eq!(dst[2].0[0], u32::from_le_bytes([65, 66, 67, 68]));
        assert_eq!(dst[2].0[1..], [0; 7], "the words past the source read as 0");
        assert_eq!(dst[3], CanonicalVertex([0xdead_beef; 8]), "past `count` nothing is written");
    }
}
