//! Iterates the triangles of one primitive of a mesh, for every primitive type, with or without indices.
//! Used for mesh picking, vertex normal generation and geometry-sourced particles.

use crate::res_model::ModelMesh;
use framework::cast::*;

/// eGDPrimType values (graphic `gd::prim`).
pub mod prim {
    pub const TRIANGLES: u32 = 0;
    pub const TRIANGLE_STRIP: u32 = 1;
    pub const TRIANGLE_FAN: u32 = 2;
    pub const POINTS: u32 = 3;
    pub const LINES: u32 = 4;
    pub const LINE_STRIP: u32 = 5;
    pub const QUADS: u32 = 6;
    pub const QUAD_STRIP: u32 = 7;
}

/// Number of triangles that a primitive of this type yields from `n`, computed in `i32`.
pub fn triangle_count(prim_type: u32, n: i32) -> i32 {
    match prim_type {
        1 | 2 | 7 => n.wrapping_sub(2),
        4 | 6 => n / 2,
        3 => n,
        0 => n / 3,
        5 => n.wrapping_sub(1),
        _ => 0,
    }
}

/// Vertex numbers of triangle `t` within the primitive. Strips keep the same winding for every triangle, and the quad case pairs (2t, 2t+1, 2t+2) with (2t, 2t+2, 2t+3) for odd t.
/// `None` for an unknown type.
pub fn triangle_indices(prim_type: u32, t: i32) -> Option<[i32; 3]> {
    Some(match prim_type {
        0 => [t * 3, t * 3 + 1, t * 3 + 2],
        1 => [t, t + 1, t + 2],
        2 => [0, t + 1, t + 2],
        3 => [t, t, t],
        4 => [t << 1, (t << 1) + 1, t << 1],
        5 => [t, t + 1, t],
        6 => {
            let odd = t & 1;
            [t << 1, if odd != 0 { (t << 1) + 2 } else { (t << 1) + 1 }, (odd | 2) + t * 2]
        }
        7 => {
            let r = t % 2;
            [r + t, t + r + 1, r + t + 2]
        }
        _ => return None,
    })
}

/// Index data kinds: signed and unsigned 8-bit and 16-bit integers, 32-bit integers, and single and double precision floats (doubles are converted to single precision).
pub mod index_type {
    pub const I8: u32 = 0;
    pub const U8: u32 = 1;
    pub const I16: u32 = 2;
    pub const U16: u32 = 3;
    pub const I32: u32 = 4;
    pub const U32: u32 = 5;
    pub const F32: u32 = 6;
    pub const F64: u32 = 7;
}

/// The float-to-index rounding of index types 6 and 7: `bits(v + -0.5f + 12582912.0f) -
/// 0x4B400000` (round half to even of `v - 0.5`), plus one when that plus one converts
/// back exactly to `v` (`ucomiss`: equal and ordered).
fn float_index(v: f32) -> i32 {
    let bits = ((v + -0.5f32) + 12_582_912.0f32).to_bits().cast_signed();
    let lo = bits.wrapping_sub(0x4B40_0000);
    let hi = bits.wrapping_sub(0x4B3F_FFFF);
    if hi.to_f32_lossy() == v { hi } else { lo }
}

/// One index of `data` (little endian), read the same way as the original game's index reader.
/// Unlike the original game, past the end of the data it reads 0 instead of whatever memory
/// follows.
fn index_value(kind: u32, index_bytes: &[u8], i: i32) -> i32 {
    let size = match kind {
        0 | 1 => 1,
        2 | 3 => 2,
        7 => 8,
        _ => 4,
    };
    let at = i64::from(i).wrapping_mul(size.wrap::<i64>());
    let Some(b) = usize::try_from(at).ok().and_then(|a| index_bytes.get(a..a + size)) else { return 0 };
    match kind {
        0 => i32::from(b[0].cast_signed()),
        1 => i32::from(b[0]),
        2 => i32::from(i16::from_le_bytes([b[0], b[1]])),
        3 => i32::from(u16::from_le_bytes([b[0], b[1]])),
        6 => float_index(f32::from_le_bytes(b.try_into().unwrap())),
        7 => float_index(f64::from_le_bytes(b.try_into().unwrap()).to_f32_lossy()),
        _ => i32::from_le_bytes(b.try_into().unwrap()),
    }
}

/// Reads the three index entries `tri` from the index data, according to its kind ([`index_type`]).
/// Returns `None` for a kind above 7.
pub fn indices_from_index_data(kind: u32, index_bytes: &[u8], tri: [i32; 3]) -> Option<[i32; 3]> {
    if kind > 7 {
        return None;
    }
    Some(tri.map(|i| index_value(kind, index_bytes, i)))
}

/// Reads the first three floats of each of the three vertices, at `index * stride`, with index and stride sign-extended.
/// A vertex past the end of the data reads as zeros.
pub fn points_from_vertex_data(vertices: &[u8], stride: i32, tri: [i32; 3]) -> [[f32; 3]; 3] {
    tri.map(|i| {
        let o = i64::from(i).wrapping_mul(i64::from(stride));
        let f = |k: i64| {
            usize::try_from(o.wrapping_add(4 * k))
                .ok()
                .and_then(|a| vertices.get(a..a + 4))
                .map_or(0.0, |s| f32::from_le_bytes(s.try_into().unwrap()))
        };
        [f(0), f(1), f(2)]
    })
}

/// Iterator over the triangles of one primitive of a mesh. It borrows the mesh rather than owning it, so there is nothing to free on drop.
pub struct TriangleIterator<'a> {
    prim_type: u32,
    stride: usize,
    /// Vertex bytes; for a mesh without indices they start at the primitive's
    /// first vertex.
    vertices: &'a [u8],
    /// The 16-bit indices from the primitive's first one (index type 3, the only
    /// one `Init` sets).
    indices: Option<&'a [u16]>,
    count: i32,
    cur: i32,
}

impl<'a> TriangleIterator<'a> {
    /// `Init(mesh, primitive)`. `None` when the mesh lacks vertices or primitives,
    /// or the primitive does not exist (the original dereferences them).
    pub fn new(mesh: &'a ModelMesh, primitive: usize) -> Option<TriangleIterator<'a>> {
        let va = mesh.vertices.as_deref()?;
        let p = *mesh.prims.as_deref()?.prims.get(primitive)?;
        let stride = va.stride as usize;
        let (vertices, indices) = match mesh.indices.as_deref() {
            None => (va.data.get(p.first as usize * stride..).unwrap_or(&[]), None),
            Some(ix) => (&va.data[..], Some(ix.indices.get(p.first as usize..).unwrap_or(&[]))),
        };
        Some(TriangleIterator {
            prim_type: p.prim_type,
            stride,
            vertices,
            indices,
            count: triangle_count(p.prim_type, p.count.cast_signed()),
            cur: 0,
        })
    }

    /// Triangles left. A strip or fan with fewer than three vertices has a negative triangle count
    /// ([`triangle_count`]) and yields nothing, so its length is 0, never negative.
    pub fn len(&self) -> i32 {
        (self.count - self.cur).max(0)
    }

    /// No triangles left.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn map(&self, t: [i32; 3]) -> [i32; 3] {
        match self.indices {
            // Unsigned 16-bit indices, the only kind this iterator sets up ([`indices_from_index_data`] handles all kinds).
            // An index past the end of the array reads as 0.
            Some(ix) => t.map(|i| usize::try_from(i).ok().and_then(|i| ix.get(i)).map_or(0, |&v| i32::from(v))),
            None => t,
        }
    }

    /// Returns the next triangle's vertex numbers, read through the index data when there is one.
    /// `None` at the end.
    pub fn next_triangle_indices(&mut self) -> Option<[i32; 3]> {
        if self.cur >= self.count {
            return None;
        }
        let t = triangle_indices(self.prim_type, self.cur).unwrap_or([0; 3]);
        self.cur += 1;
        Some(self.map(t))
    }

    /// Returns the positions of the next triangle: the first three floats of each vertex.
    /// A vertex past the end of the data reads as zeros.
    pub fn next_triangle_points(&mut self) -> Option<[[f32; 3]; 3]> {
        let idx = self.next_triangle_indices()?;
        Some(idx.map(|i| {
            let o = (i64::from(i).cast_unsigned().wrap::<usize>()).wrapping_mul(self.stride);
            let f = |k: usize| {
                self.vertices
                    .get(o.wrapping_add(4 * k)..o.wrapping_add(4 * k + 4))
                    .map_or(0.0, |s| f32::from_le_bytes(s.try_into().unwrap()))
            };
            [f(0), f(1), f(2)]
        }))
    }
}
