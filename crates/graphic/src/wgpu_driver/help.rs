//! Driver helpers: turning strips, fans, quads and quad strips into indexed triangle lists, narrowing index arrays to 16 bits, and the per-format bit counts.
//!
//! The generators emit exactly the indices listed here, which can be more than the count the caller asked for (the draw entry points only queue the first `index_count`). Source indices past the end of the caller's array are read as 0. The minimum and maximum each indexed variant reports are computed with this arithmetic: the 16-bit indexed-quad version only lowers the minimum using the first index of each quad.

/// Reads `src[i]`, or 0 past the end (the original reads whatever follows
/// the caller's array).
use framework::cast::*;
#[inline]
fn at<T: Copy + Into<u32>>(src: &[T], i: usize) -> u32 {
    src.get(i).map_or(0, |&v| v.into())
}

/// Writes `v` at `pos`, growing `out` as needed (zeros up to `pos`). The generators write in
/// order, so this is almost always an append.
#[inline]
fn put(out: &mut Vec<u16>, pos: usize, v: u32) {
    let v = v.trunc::<u16>();
    match pos.cmp(&out.len()) {
        std::cmp::Ordering::Less => out[pos] = v,
        std::cmp::Ordering::Equal => out.push(v),
        std::cmp::Ordering::Greater => {
            out.resize(pos, 0);
            out.push(v);
        }
    }
}

/// `nSGLDX7::GenerateIndexedTriListForQuads(vertexCount`, out):
/// (v, v+1, v+2, v, v+2, v+3) for every v = 0, 4, 8 … below the count.
pub fn tri_list_for_quads(vertex_count: i32, out: &mut Vec<u16>) {
    out.clear();
    let mut v: u32 = 0;
    let mut pos: u16 = 0;
    while i32::from(v.trunc::<u16>()) < vertex_count {
        let p = pos as usize;
        put(out, p, v);
        put(out, p + 1, v + 1);
        put(out, p + 2, v + 2);
        put(out, p + 3, v);
        put(out, p + 4, v + 2);
        put(out, p + 5, v + 3);
        pos = pos.wrapping_add(6);
        v += 4;
    }
}

/// `nSGLDX7::GenerateIndexedTriListForQuadStrip(vertexCount`, out): each pair
/// (2i, 2i+1, 2i+2, 2i+3) gives (2i, 2i+1, 2i+3) and (2i, 2i+3, 2i+2).
pub fn tri_list_for_quad_strip(vertex_count: i32, out: &mut Vec<u16>) {
    out.clear();
    if vertex_count < 3 {
        return;
    }
    let limit = vertex_count - 2;
    let mut v: i32 = 0;
    let mut c: u32 = 1;
    let mut p = 0usize;
    loop {
        put(out, p, c.wrapping_sub(1));
        put(out, p + 1, c);
        put(out, p + 2, (v + 3).cast_unsigned());
        put(out, p + 3, v.cast_unsigned());
        put(out, p + 4, (v + 3).cast_unsigned());
        v += 2;
        put(out, p + 5, v.cast_unsigned());
        p += 6;
        c = c.wrapping_add(2);
        if v >= limit {
            break;
        }
    }
}

/// `nSGLDX7::GenerateIndexedTriListForTriangleStrip(indexCount`, out):
/// triangle t is (t, t+1, t+2) when t is even and (t+1, t, t+2) when odd,
/// which keeps the winding of a strip.
pub fn tri_list_for_triangle_strip(index_count: i32, out: &mut Vec<u16>) {
    out.clear();
    if index_count <= 0 {
        return;
    }
    let mut k: u32 = 0;
    let mut v: u32 = 0;
    loop {
        let p = k as usize;
        let next;
        let second;
        if k & 1 == 0 {
            put(out, p, v);
            next = v + 1;
            second = v + 1;
        } else {
            next = v + 1;
            put(out, p, v + 1);
            second = v;
        }
        put(out, p + 1, second);
        put(out, p + 2, v + 2);
        k = (k + 3) & 0xffff;
        v = next;
        if k.cast_signed() >= index_count {
            break;
        }
    }
}

/// `nSGLDX7::GenerateIndexedTriListForTriangleFan(indexCount`, out):
/// (0, i+1, i+2) for every triangle.
pub fn tri_list_for_triangle_fan(index_count: i32, out: &mut Vec<u16>) {
    out.clear();
    if index_count <= 0 {
        return;
    }
    let mut k: u32 = 0;
    let mut c: u32 = 1;
    loop {
        let p = k as usize;
        put(out, p, 0);
        put(out, p + 1, c);
        c += 1;
        put(out, p + 2, c);
        k = (k + 3) & 0xffff;
        if k.cast_signed() >= index_count {
            break;
        }
    }
}

/// `count * 3 - 6`, the number of indices the strip, fan and quad-strip
/// conversions write. Below two source indices the original's unsigned
/// count wraps around and it writes until it faults; nothing is written
/// here instead.
#[inline]
fn strip_out_len(count: i32) -> u32 {
    if count < 2 { 0 } else { (count.cast_unsigned()).wrapping_mul(3).wrapping_sub(6) }
}

/// Minimum and maximum source index of an indexed conversion, as the
/// original reports them (`*pMin`, `*pMax`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IndexRange {
    pub min: u32,
    pub max: u32,
}

/// `GenerateIndexedTriListForIndexedTriangleStrip`<T>(count, src, out, …):
/// the strip of `count` source indices as a triangle list. All three
/// instances (u8, u16, u32) share this logic; the stored indices are the
/// low 16 bits of the source values while the range uses the full values.
pub fn indexed_triangle_strip<T: Copy + Into<u32>>(count: i32, src: &[T], out: &mut Vec<u16>) -> IndexRange {
    out.clear();
    let n_out = strip_out_len(count);
    let mut a = at(src, 0);
    let mut b = at(src, 1);
    let (mut mn, mut mx) = if a < b { (a, b) } else { (b, a) };
    if n_out != 0 {
        let mut k: u32 = 1;
        let mut s = 2usize;
        loop {
            let c = at(src, s);
            s += 1;
            put(out, (k - 1) as usize, a);
            put(out, k as usize, b);
            put(out, (k + 1) as usize, c);
            if c > mx {
                mx = c;
            } else if c < mn {
                mn = c;
            }
            if (k - 1) & 1 == 0 {
                a = c;
            } else {
                b = c;
            }
            if k + 2 < n_out {
                k += 3;
                continue;
            }
            break;
        }
    }
    IndexRange { min: mn, max: mx }
}

/// `GenerateIndexedTriListForIndexedTriangleFan`<T>(count, src, out, …).
pub fn indexed_triangle_fan<T: Copy + Into<u32>>(count: i32, src: &[T], out: &mut Vec<u16>) -> IndexRange {
    out.clear();
    let n_out = strip_out_len(count);
    let center = at(src, 0);
    let mut b = at(src, 1);
    let (mut mn, mut mx) = if center < b { (center, b) } else { (b, center) };
    if n_out != 0 {
        let mut k: u32 = 1;
        let mut s = 2usize;
        loop {
            let c = at(src, s);
            s += 1;
            put(out, (k - 1) as usize, center);
            put(out, k as usize, b);
            put(out, (k + 1) as usize, c);
            if c > mx {
                mx = c;
            } else if c < mn {
                mn = c;
            }
            if k + 2 < n_out {
                k += 3;
                b = c;
                continue;
            }
            break;
        }
    }
    IndexRange { min: mn, max: mx }
}

/// Signed `count / 2 * 3`, the output length the quad generators aim for.
#[inline]
fn quad_limit(count: i32) -> i32 {
    count / 2 * 3
}

/// `nSGLDX7::GenerateIndexedTriListForIndexedQuads(int`, unsigned char*, …)
/// and the unsigned int overload (same arithmetic): every quad (a, b, c, d)
/// gives (a, b, c, a, c, d).
pub fn indexed_quads<T: Copy + Into<u32>>(count: i32, src: &[T], out: &mut Vec<u16>) -> IndexRange {
    out.clear();
    let mut mn = at(src, 0);
    let mut mx = mn;
    if count.wrapping_add(1) >= 3 {
        let mut s: u32 = 0;
        let mut p: i32 = 0;
        loop {
            let base = (s & 0xffff) as usize;
            let q = [at(src, base), at(src, base + 1), at(src, base + 2), at(src, base + 3)];
            put(out, p.wrap::<usize>(), q[0]);
            put(out, p.wrap::<usize>() + 1, q[1]);
            put(out, p.wrap::<usize>() + 2, q[2]);
            put(out, p.wrap::<usize>() + 3, q[0]);
            put(out, p.wrap::<usize>() + 4, q[2]);
            put(out, p.wrap::<usize>() + 5, q[3]);
            for v in q {
                if v < mn {
                    mn = v;
                } else if v > mx {
                    mx = v;
                }
            }
            s += 4;
            p += 6;
            if p >= quad_limit(count) {
                break;
            }
        }
    }
    IndexRange { min: mn, max: mx }
}

/// `nSGLDX7::GenerateIndexedTriListForIndexedQuads(int`, unsigned short*, …):
/// like `indexed_quads`, but the minimum only follows the first index of
/// each quad (the other three only raise the maximum).
pub fn indexed_quads_u16(count: i32, src: &[u16], out: &mut Vec<u16>) -> IndexRange {
    out.clear();
    let mut mx = at(src, 0);
    let mut mn = mx;
    if count.wrapping_add(1) >= 3 {
        let mut s: u32 = 0;
        let mut p: i32 = 0;
        loop {
            let base = (s & 0xffff) as usize;
            let q = [at(src, base), at(src, base + 1), at(src, base + 2), at(src, base + 3)];
            put(out, p.wrap::<usize>(), q[0]);
            put(out, p.wrap::<usize>() + 1, q[1]);
            put(out, p.wrap::<usize>() + 2, q[2]);
            put(out, p.wrap::<usize>() + 3, q[0]);
            put(out, p.wrap::<usize>() + 4, q[2]);
            put(out, p.wrap::<usize>() + 5, q[3]);
            if q[0] < mn {
                mn = q[0];
            } else if q[0] > mx {
                mx = q[0];
            }
            mx = mx.max(q[1]).max(q[2]).max(q[3]);
            p += 6;
            if p >= quad_limit(count) {
                break;
            }
            s += 4;
        }
    }
    IndexRange { min: mn, max: mx }
}

/// `nSGLDX7::GenerateIndexedTriListForIndexedQuadStrip` (all three
/// overloads): each step over (a, b, c, d) gives (a, b, c, b, d, c).
pub fn indexed_quad_strip<T: Copy + Into<u32>>(count: i32, src: &[T], out: &mut Vec<u16>) -> IndexRange {
    out.clear();
    let n_out = strip_out_len(count);
    let mut mn = at(src, 0);
    let mut mx = mn;
    if n_out != 0 {
        let mut s: u32 = 0;
        let mut p: u32 = 0;
        loop {
            let base = (s & 0xffff) as usize;
            let q = [at(src, base), at(src, base + 1), at(src, base + 2), at(src, base + 3)];
            put(out, p as usize, q[0]);
            put(out, p as usize + 1, q[1]);
            put(out, p as usize + 2, q[2]);
            put(out, p as usize + 3, q[1]);
            put(out, p as usize + 4, q[3]);
            put(out, p as usize + 5, q[2]);
            for v in q {
                if v < mn {
                    mn = v;
                } else if v > mx {
                    mx = v;
                }
            }
            p += 6;
            if p >= n_out {
                break;
            }
            s += 2;
        }
    }
    IndexRange { min: mn, max: mx }
}

/// `nSGLDX7::ConvertUint8/16/32IndicesToUint16`: copies the low 16 bits and
/// reports the range of the full values.
///
/// The list is reserved once and filled in one pass over the indices the array holds; the ones
/// past its end are zeros. The original's `if v < min … else if v > max` scan starting from the
/// first index is the plain minimum and maximum (a value below the minimum is never above the
/// maximum), so the range is folded with `min` / `max`.
pub fn convert_indices_to_u16<T: Copy + Into<u32>>(count: i32, src: &[T], out: &mut Vec<u16>) -> IndexRange {
    out.clear();
    let n = count.max(0).wrap::<usize>();
    let held = &src[..n.min(src.len())];
    let first = at(src, 0);
    out.reserve(n);
    out.extend(held.iter().map(|&v| v.into().trunc::<u16>()));
    let (mut mn, mx) = held.iter().fold((first, first), |(mn, mx), &v| {
        let v: u32 = v.into();
        (mn.min(v), mx.max(v))
    });
    if held.len() < n {
        // The indices past the array read as 0.
        out.resize(n, 0);
        mn = 0;
    }
    IndexRange { min: mn, max: mx }
}

/// Fills `dst` with the start of `src`, zeros past its end: one block copy and one fill.
pub fn copy_zero_padded(dst: &mut [u16], src: &[u16]) {
    let n = dst.len().min(src.len());
    let (head, tail) = dst.split_at_mut(n);
    head.copy_from_slice(&src[..n]);
    tail.fill(0);
}

/// FastAddOffset(indices, count, offset): adds `offset` to each index
/// (16-bit wrap-around).
pub fn fast_add_offset(indices: &mut [u16], offset: i32) {
    for i in indices {
        *i = i.wrapping_add(offset.trunc::<u16>());
    }
}

/// `nSGLDX7::GetFormatInfoNumAlphaBits(eGDInternalTextureFormat)`.
pub fn format_info_num_alpha_bits(internal_format: u32) -> u32 {
    match internal_format {
        2 => 4,
        3 | 5 => 1,
        4 | 6 | 7 => 8,
        _ => 0,
    }
}

/// `nSGLDX7::GetFormatInfoNumColorBits(eGDInternalTextureFormat)`.
pub fn format_info_num_color_bits(internal_format: u32) -> u32 {
    match internal_format {
        0 | 2 | 3 | 5..=7 => 16,
        1 => 24,
        4 => 32,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    //! The narrowing and the generators must give exactly the indices and the range the
    //! element-by-element writing gave: the low 16 bits of each value, 0 for each one past the
    //! caller's array, and the range of the full values (the first index included even for an
    //! empty count).
    use super::*;

    /// The element-by-element narrowing the fast one replaces, kept as the reference.
    fn reference_convert<T: Copy + Into<u32>>(count: i32, src: &[T], out: &mut Vec<u16>) -> IndexRange {
        out.clear();
        let mut mn = at(src, 0);
        let mut mx = mn;
        for i in 0..count.max(0).wrap::<usize>() {
            let v = at(src, i);
            if out.len() <= i {
                out.resize(i + 1, 0);
            }
            out[i] = v.trunc::<u16>();
            if v < mn {
                mn = v;
            } else if v > mx {
                mx = v;
            }
        }
        IndexRange { min: mn, max: mx }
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
    }

    fn check<T: Copy + Into<u32> + std::fmt::Debug>(rng: &mut Rng, make: impl Fn(u64) -> T) {
        for round in 0..3000 {
            let len = rng.below(70);
            let src: Vec<T> = (0..len).map(|_| make(rng.next())).collect();
            let count = rng.below(90) as i32 - 5;
            let (mut fast, mut slow) = (vec![7u16; rng.below(5)], vec![9u16; rng.below(5)]);
            let a = convert_indices_to_u16(count, &src, &mut fast);
            let b = reference_convert(count, &src, &mut slow);
            assert_eq!((a, &fast), (b, &slow), "round {round}: count {count} src {src:?}");
        }
    }

    #[test]
    fn fast_narrowing_matches_the_element_by_element_one() {
        let mut rng = Rng(0x5151_7a7a_0f0f_3c3c);
        check(&mut rng, |v| v as u8);
        check(&mut rng, |v| v as u16);
        check(&mut rng, |v| (v >> 3) as u32);
        check(&mut rng, |v| (v % 70_000) as u32);
    }

    /// `put` past the end pads with zeros up to the position, in place it overwrites, and at the
    /// end it appends: the same list the resize-then-store wrote.
    #[test]
    fn put_pads_overwrites_and_appends() {
        let mut out = vec![5u16, 6];
        put(&mut out, 4, 0x1_0009);
        assert_eq!(out, [5, 6, 0, 0, 9]);
        put(&mut out, 1, 7);
        put(&mut out, 5, 8);
        assert_eq!(out, [5, 7, 0, 0, 9, 8]);
    }

    /// A generated list longer than the room takes its first indices; a shorter one is padded
    /// with zeros.
    #[test]
    fn zero_padded_copy_takes_the_start_and_pads() {
        let mut dst = [9u16; 4];
        copy_zero_padded(&mut dst, &[1, 2, 3, 4, 5]);
        assert_eq!(dst, [1, 2, 3, 4]);
        copy_zero_padded(&mut dst, &[6]);
        assert_eq!(dst, [6, 0, 0, 0]);
    }

    /// Narrowing reserves the whole list once: a count of n leaves exactly n indices, without
    /// regrowing for each one.
    #[test]
    fn narrowing_grows_the_list_once() {
        let src: Vec<u32> = (0..1000).collect();
        let mut out = Vec::new();
        let r = convert_indices_to_u16(1000, &src, &mut out);
        assert_eq!((r.min, r.max, out.len()), (0, 999, 1000));
        assert_eq!(out.capacity(), 1000, "one exact reservation");
    }
}
