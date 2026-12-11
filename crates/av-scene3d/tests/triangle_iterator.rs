//! The triangle iterator: triangle counts and vertex numbers per primitive type, the index readers
//! of every index kind, vertex positions, and iteration over meshes with and without indices,
//! including degenerate and out-of-range input.

use std::sync::Arc;

use av_scene3d::res_model::{BoundingBox, IndexArray, ModelMesh, PrimitiveArray, PrimitiveData, VertexArray};
use av_scene3d::triangle_iterator::{
    TriangleIterator, index_type, indices_from_index_data, points_from_vertex_data, prim, triangle_count,
    triangle_indices,
};

/// Vertex bytes for positions only (stride 12).
fn positions(points: &[[f32; 3]]) -> Vec<u8> {
    points.iter().flatten().flat_map(|c| c.to_le_bytes()).collect()
}

/// A mesh of position-only vertices `0, 1, 2...` at x = vertex number, with the given primitives
/// and optional 16-bit indices.
fn mesh(vertices: u16, prims: &[PrimitiveData], indices: Option<&[u16]>) -> ModelMesh {
    let pts: Vec<[f32; 3]> = (0..vertices).map(|i| [f32::from(i), f32::from(i) * 10.0, -f32::from(i)]).collect();
    ModelMesh {
        vertices: Some(Arc::new(VertexArray {
            format: 1,
            stride: 12,
            count: vertices,
            data: positions(&pts),
            bbox: BoundingBox::EMPTY,
        })),
        indices: indices.map(|ix| Arc::new(IndexArray { indices: ix.to_vec() })),
        prims: Some(Arc::new(PrimitiveArray { prims: prims.to_vec() })),
    }
}

fn p(prim_type: u32, first: u32, count: u32) -> PrimitiveData {
    PrimitiveData { prim_type, first, count }
}

fn all_indices(it: &mut TriangleIterator<'_>) -> Vec<[i32; 3]> {
    std::iter::from_fn(|| it.next_triangle_indices()).collect()
}

/// Six vertices make 2 triangles as a list, 4 as a strip or fan, 6 points, 3 lines, 5 line-strip
/// segments, 3 as quads (n / 2) and 4 as a quad strip; an unknown type makes none.
/// Why: picking and normal generation loop over exactly this many triangles.
#[test]
fn triangle_counts_per_primitive_type() {
    let want = [
        (prim::TRIANGLES, 2),
        (prim::TRIANGLE_STRIP, 4),
        (prim::TRIANGLE_FAN, 4),
        (prim::POINTS, 6),
        (prim::LINES, 3),
        (prim::LINE_STRIP, 5),
        (prim::QUADS, 3),
        (prim::QUAD_STRIP, 4),
        (8, 0),
        (u32::MAX, 0),
    ];
    for (t, n) in want {
        assert_eq!(triangle_count(t, 6), n, "type {t}");
    }
    assert_eq!(triangle_count(prim::TRIANGLES, 7), 2, "a partial triangle is dropped");
}

/// Strips and fans of fewer than two vertices give a negative count, computed in `i32`.
/// Why: the count is the original's int arithmetic; the iterator treats it as no triangle.
#[test]
fn short_strips_give_negative_counts() {
    assert_eq!(triangle_count(prim::TRIANGLE_STRIP, 1), -1);
    assert_eq!(triangle_count(prim::TRIANGLE_FAN, 0), -2);
    assert_eq!(triangle_count(prim::LINE_STRIP, 0), -1);
    assert_eq!(triangle_count(prim::TRIANGLES, i32::MIN), i32::MIN / 3);
}

/// Lists take three new vertices per triangle, strips slide by one without flipping the winding,
/// fans share vertex 0, and points and lines repeat vertices into degenerate triangles.
/// Why: these are the vertex numbers the picking and normal code read.
#[test]
fn triangle_vertices_per_primitive_type() {
    let at = |t: u32, i: i32| triangle_indices(t, i).unwrap();
    assert_eq!((at(prim::TRIANGLES, 0), at(prim::TRIANGLES, 2)), ([0, 1, 2], [6, 7, 8]));
    assert_eq!((at(prim::TRIANGLE_STRIP, 0), at(prim::TRIANGLE_STRIP, 1)), ([0, 1, 2], [1, 2, 3]));
    assert_eq!((at(prim::TRIANGLE_FAN, 0), at(prim::TRIANGLE_FAN, 3)), ([0, 1, 2], [0, 4, 5]));
    assert_eq!(at(prim::POINTS, 4), [4, 4, 4]);
    assert_eq!((at(prim::LINES, 0), at(prim::LINES, 2)), ([0, 1, 0], [4, 5, 4]));
    assert_eq!(at(prim::LINE_STRIP, 3), [3, 4, 3]);
    assert_eq!(at(prim::QUAD_STRIP, 0), [0, 1, 2]);
    assert_eq!(triangle_indices(8, 0), None);
}

/// Quads: an even triangle is `(2t, 2t+1, 2t+2)`, an odd one `(2t, 2t+2, 2t+3)`.
/// Why: these are the formulas the iterator documents for the quad type the box mesh uses.
#[test]
fn quad_triangles_alternate_two_patterns() {
    assert_eq!(triangle_indices(prim::QUADS, 0), Some([0, 1, 2]));
    assert_eq!(triangle_indices(prim::QUADS, 1), Some([2, 4, 5]));
    assert_eq!(triangle_indices(prim::QUADS, 2), Some([4, 5, 6]));
    assert_eq!(triangle_indices(prim::QUADS, 3), Some([6, 8, 9]));
}

/// The 8-bit and 16-bit kinds read signed or unsigned values; the 32-bit kinds read the same
/// two's-complement int.
/// Why: models store indices in whichever width they need.
#[test]
fn integer_index_kinds_read_signed_and_unsigned_values() {
    let bytes = [0xFF, 0x7F, 0x80, 0x01, 0x00, 0x00, 0x00, 0x00];
    assert_eq!(indices_from_index_data(index_type::I8, &bytes, [0, 1, 2]), Some([-1, 127, -128]));
    assert_eq!(indices_from_index_data(index_type::U8, &bytes, [0, 1, 2]), Some([255, 127, 128]));
    let b16 = [0xFF, 0xFF, 0x34, 0x12, 0x00, 0x80];
    assert_eq!(indices_from_index_data(index_type::I16, &b16, [0, 1, 2]), Some([-1, 0x1234, -32768]));
    assert_eq!(indices_from_index_data(index_type::U16, &b16, [0, 1, 2]), Some([65535, 0x1234, 32768]));
    let b32: Vec<u8> = [u32::MAX, 7, 0x8000_0000].iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(indices_from_index_data(index_type::I32, &b32, [0, 1, 2]), Some([-1, 7, i32::MIN]));
    assert_eq!(indices_from_index_data(index_type::U32, &b32, [2, 1, 0]), Some([i32::MIN, 7, -1]));
}

/// Float indices round down: 2.7 reads 2, an exact 3.0 reads 3, -1.5 reads -2. Doubles are first
/// narrowed to single precision.
/// Why: the reader rounds `v - 0.5` to even and corrects exact integers, which is the floor.
#[test]
fn float_index_kinds_round_down() {
    let f: Vec<u8> = [2.7f32, 3.0, -1.5, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(indices_from_index_data(index_type::F32, &f, [0, 1, 2]), Some([2, 3, -2]));
    assert_eq!(indices_from_index_data(index_type::F32, &f, [3, 4, 4]), Some([0, 1, 1]));
    let d: Vec<u8> = [7.9f64, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    assert_eq!(indices_from_index_data(index_type::F64, &d, [0, 1, 2]), Some([7, 0, 1]));
}

/// An entry past the end of the data, or at a negative position, reads 0; a kind above 7 is
/// refused.
/// Why: unlike the original, the port never reads memory outside the index data.
#[test]
fn index_reads_outside_the_data_are_zero() {
    let b16 = [5, 0, 6, 0];
    assert_eq!(indices_from_index_data(index_type::U16, &b16, [1, 2, -1]), Some([6, 0, 0]));
    assert_eq!(indices_from_index_data(index_type::I32, &b16, [0, 1, 2]), Some([0x0006_0005, 0, 0]));
    assert_eq!(indices_from_index_data(8, &b16, [0, 0, 0]), None);
    assert_eq!(indices_from_index_data(index_type::F64, &[], [0, 0, 0]), Some([0, 0, 0]));
}

/// Vertex positions are the first three floats at `index * stride`; a vertex past the end or at a
/// negative index reads as zeros.
/// Why: the processors read positions out of vertices with any stride.
#[test]
fn vertex_positions_read_at_the_stride() {
    // Stride 16: position then one extra word.
    let data: Vec<u8> =
        [[1.0f32, 2.0, 3.0, 99.0], [4.0, 5.0, 6.0, 99.0]].iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
    let pts = points_from_vertex_data(&data, 16, [1, 0, 2]);
    assert_eq!(pts, [[4.0, 5.0, 6.0], [1.0, 2.0, 3.0], [0.0; 3]]);
    assert_eq!(points_from_vertex_data(&data, 16, [-1, 0, 0])[0], [0.0; 3]);
    // A vertex cut short reads its missing floats as zero.
    assert_eq!(points_from_vertex_data(&data[..24], 16, [1, 1, 1])[0], [4.0, 5.0, 0.0]);
}

/// A mesh without vertices or primitives, or a primitive that does not exist, gives no iterator.
/// Why: the original dereferences them; the port refuses instead.
#[test]
fn the_iterator_needs_vertices_and_the_primitive() {
    let full = mesh(3, &[p(prim::TRIANGLES, 0, 3)], None);
    assert!(TriangleIterator::new(&full, 0).is_some());
    assert!(TriangleIterator::new(&full, 1).is_none());
    let no_vertices = ModelMesh { vertices: None, ..full.clone() };
    assert!(TriangleIterator::new(&no_vertices, 0).is_none());
    let no_prims = ModelMesh { prims: None, ..full };
    assert!(TriangleIterator::new(&no_prims, 0).is_none());
}

/// Without indices the vertex numbers start at the primitive's first vertex: a strip of 4 after a
/// list of 3 yields two triangles whose points are vertices 3, 4, 5 and 4, 5, 6.
/// Why: unindexed meshes pack several primitives into one vertex array.
#[test]
fn an_unindexed_primitive_starts_at_its_first_vertex() {
    let m = mesh(7, &[p(prim::TRIANGLES, 0, 3), p(prim::TRIANGLE_STRIP, 3, 4)], None);
    let mut it = TriangleIterator::new(&m, 1).unwrap();
    assert_eq!(it.len(), 2);
    let v = |i: f32| [i, i * 10.0, -i];
    assert_eq!(it.next_triangle_points(), Some([v(3.0), v(4.0), v(5.0)]));
    assert_eq!(it.len(), 1);
    assert_eq!(it.next_triangle_points(), Some([v(4.0), v(5.0), v(6.0)]));
    assert!(it.is_empty());
    assert_eq!(it.next_triangle_points(), None);
}

/// With indices the triangle's vertex numbers go through the 16-bit index array, starting at the
/// primitive's first index; a fan of 5 indices gives 3 triangles.
/// Why: indexed meshes share vertices between triangles.
#[test]
fn an_indexed_primitive_reads_through_the_indices() {
    let m = mesh(6, &[p(prim::TRIANGLES, 0, 3), p(prim::TRIANGLE_FAN, 3, 5)], Some(&[9, 9, 9, 5, 4, 3, 2, 1]));
    let mut it = TriangleIterator::new(&m, 1).unwrap();
    assert_eq!(all_indices(&mut it), [[5, 4, 3], [5, 3, 2], [5, 2, 1]]);
    let mut it = TriangleIterator::new(&m, 1).unwrap();
    assert_eq!(it.next_triangle_points().unwrap()[0], [5.0, 50.0, -5.0]);
}

/// An index past the index array reads vertex 0, and a vertex past the vertex data reads zeros.
/// Why: broken custom models must not crash the picker.
#[test]
fn out_of_range_indices_and_vertices_read_as_zero() {
    let m = mesh(2, &[p(prim::TRIANGLES, 0, 3)], Some(&[1, 7]));
    let mut it = TriangleIterator::new(&m, 0).unwrap();
    assert_eq!(all_indices(&mut it), [[1, 7, 0]]);
    let mut it = TriangleIterator::new(&m, 0).unwrap();
    assert_eq!(it.next_triangle_points(), Some([[1.0, 10.0, -1.0], [0.0; 3], [0.0; 3]]));
    // A primitive whose first vertex is past the data reads every point as zero.
    let m = mesh(2, &[p(prim::POINTS, 5, 1)], None);
    let mut it = TriangleIterator::new(&m, 0).unwrap();
    assert_eq!(it.next_triangle_points(), Some([[0.0; 3]; 3]));
}

/// Points, lines and line strips iterate as degenerate triangles that repeat a vertex.
/// Why: the normal generator gets zero-area triangles from them and adds nothing.
#[test]
fn points_and_lines_iterate_as_degenerate_triangles() {
    let m = mesh(4, &[p(prim::LINES, 0, 4), p(prim::LINE_STRIP, 0, 3), p(prim::POINTS, 0, 2)], None);
    let mut it = TriangleIterator::new(&m, 0).unwrap();
    assert_eq!(all_indices(&mut it), [[0, 1, 0], [2, 3, 2]]);
    let mut it = TriangleIterator::new(&m, 1).unwrap();
    assert_eq!(all_indices(&mut it), [[0, 1, 0], [1, 2, 1]]);
    let mut it = TriangleIterator::new(&m, 2).unwrap();
    assert_eq!(all_indices(&mut it), [[0, 0, 0], [1, 1, 1]]);
}

/// A primitive of an unknown type yields no triangle.
/// Why: unknown types count zero triangles.
#[test]
fn an_unknown_primitive_type_yields_nothing() {
    let m = mesh(3, &[p(9, 0, 3)], None);
    let mut it = TriangleIterator::new(&m, 0).unwrap();
    assert!(it.is_empty());
    assert_eq!(it.len(), 0);
    assert_eq!(it.next_triangle_indices(), None);
}

/// A strip or fan with fewer than three vertices has no triangle: `len` is 0 and `is_empty` is
/// true, matching `next_triangle_indices`, which yields nothing.
/// Why: the negative `i32` count of a short strip must not leak out as a negative length.
#[test]
fn a_degenerate_strip_is_empty() {
    for (t, n) in [(prim::TRIANGLE_STRIP, 1), (prim::TRIANGLE_FAN, 0), (prim::LINE_STRIP, 0), (prim::QUAD_STRIP, 1)] {
        let m = mesh(3, &[p(t, 0, n)], None);
        let mut it = TriangleIterator::new(&m, 0).unwrap();
        assert_eq!(it.len(), 0, "type {t} with {n} vertices");
        assert!(it.is_empty(), "type {t} with {n} vertices");
        assert_eq!(it.next_triangle_indices(), None);
    }
}
