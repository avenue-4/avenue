//! The mesh builder: one primitive per `begin`, lit ARGB8 vertices in format 1 (position + colour,
//! stride 16), and bounds grown over the vertices only when the builder is dirty. Values are worked
//! out by hand from the builder's arithmetic.

use std::sync::Arc;

use av_scene3d::mesh_builder::MeshBuilder;
use av_scene3d::res_model::{BoundingBox, PrimitiveData};

/// Position and packed colour of vertex `i` of the builder's vertex array.
fn vertex(mb: &MeshBuilder, i: usize) -> ([f32; 3], u32) {
    let va = mb.mesh.vertices.as_ref().expect("a vertex array");
    let o = i * va.stride as usize;
    let w = |k: usize| u32::from_le_bytes(va.data[o + k * 4..o + k * 4 + 4].try_into().unwrap());
    ([f32::from_bits(w(0)), f32::from_bits(w(1)), f32::from_bits(w(2))], w(3))
}

fn count(mb: &MeshBuilder) -> u16 {
    mb.mesh.vertices.as_ref().map_or(0, |va| va.count)
}

fn prims(mb: &MeshBuilder) -> Vec<PrimitiveData> {
    mb.mesh.prims.as_ref().map(|p| p.prims.clone()).unwrap_or_default()
}

fn bounds(mb: &MeshBuilder) -> BoundingBox {
    mb.mesh.vertices.as_ref().expect("a vertex array").bbox
}

/// A new builder holds no arrays, a zero light, normal and colour, and is not dirty.
/// Why: the bounding-box drawer reuses one builder; it must start from nothing.
#[test]
fn a_new_builder_is_empty_and_clean() {
    let mb = MeshBuilder::new();
    assert!(mb.mesh.vertices.is_none());
    assert!(mb.mesh.prims.is_none());
    assert!(mb.mesh.indices.is_none());
    assert_eq!((mb.dir_light, mb.normal, mb.color), ([0.0; 3], [0.0; 3], [0.0; 4]));
    assert!(!mb.dirty);
}

/// `begin` creates a format-1 vertex array (stride 16, the empty box) and a primitive array, and
/// marks the builder dirty. Each `begin` appends a primitive starting at the current vertex count,
/// with count 0: `begin` never closes the previous primitive.
/// Why: callers set the count of the last primitive themselves (the box mesh does).
#[test]
fn begin_creates_the_arrays_and_opens_a_primitive_at_the_vertex_count() {
    let mut mb = MeshBuilder::new();
    mb.begin(4);
    let va = mb.mesh.vertices.as_ref().unwrap();
    assert_eq!((va.format, va.stride, va.count), (1, 16, 0));
    assert_eq!(va.bbox, BoundingBox::EMPTY);
    assert!(mb.dirty);
    mb.p(&[0.0; 3]).p(&[1.0; 3]).p(&[2.0; 3]);
    mb.begin(0);
    assert_eq!(
        prims(&mb),
        [PrimitiveData { prim_type: 4, first: 0, count: 0 }, PrimitiveData { prim_type: 0, first: 3, count: 0 }]
    );
}

/// `p` appends the position as three little-endian floats at `count * stride`, followed by the
/// colour; the vertex count and the byte length grow together.
/// Why: the renderer reads the array with the format-1 stride.
#[test]
fn p_appends_positions_at_the_stride() {
    let mut mb = MeshBuilder::new();
    mb.begin(0);
    mb.p(&[1.5, -2.0, 3.25]).p(&[-0.0, 1e9, f32::MIN_POSITIVE]);
    assert_eq!(count(&mb), 2);
    assert_eq!(mb.mesh.vertices.as_ref().unwrap().data.len(), 32);
    assert_eq!(vertex(&mb, 0).0, [1.5, -2.0, 3.25]);
    let (p1, _) = vertex(&mb, 1);
    assert_eq!(p1[0].to_bits(), (-0.0f32).to_bits(), "the sign of zero passes through");
    assert_eq!((p1[1], p1[2]), (1e9, f32::MIN_POSITIVE));
}

/// The colour is `colour * ((light . normal) * 0.7 + 0.3)` per channel (alpha unlit), packed with
/// red in the low byte and alpha in the high byte; 1.0 maps to 255 and 0.5 to 128.
/// Why: the bounding boxes are shaded by this light; a byte order mistake turns red boxes blue.
#[test]
fn a_fully_lit_vertex_packs_its_colour_red_low_alpha_high() {
    let mut mb = MeshBuilder::new();
    mb.set_dir_light(&[0.0, 0.0, 1.0]).n(&[0.0, 0.0, 1.0]).c4(&[1.0, 0.5, 0.0, 1.0]);
    mb.begin(0).p(&[0.0; 3]);
    assert_eq!(vertex(&mb, 0).1, 0xFF00_80FF);
}

/// With no light the factor is the 0.3 ambient term: round(0.3 * 256) = 77 (0x4D) per lit channel,
/// while alpha stays at 255.
/// Why: faces turned away from the light still get the ambient part.
#[test]
fn an_unlit_vertex_keeps_the_ambient_term() {
    let mut mb = MeshBuilder::new();
    mb.c3(&[1.0, 1.0, 1.0]);
    mb.begin(0).p(&[0.0; 3]);
    assert_eq!(vertex(&mb, 0).1, 0xFF4D_4D4D);
}

/// `c3` sets alpha to 1.0, `c4` keeps the given alpha; alpha is never multiplied by the light.
/// Why: translucent boxes (the occupant box uses alpha 0.5) keep their alpha under any light.
#[test]
fn alpha_comes_from_the_colour_and_is_not_lit() {
    let mut mb = MeshBuilder::new();
    mb.c3(&[0.25, 0.5, 0.75]);
    assert_eq!(mb.color, [0.25, 0.5, 0.75, 1.0]);
    mb.c4(&[0.0, 0.0, 0.0, 0.5]);
    assert_eq!(mb.color, [0.0, 0.0, 0.0, 0.5]);
    mb.begin(0).p(&[0.0; 3]);
    assert_eq!(vertex(&mb, 0).1, 0x8000_0000, "round(0.5 * 256) = 128 in the alpha byte only");
}

/// Channels above 1.0 are not clamped: 2.0 gives round(512) - 2 = 510, whose low byte (0xFE) lands
/// in the channel.
/// Why: the conversion is a bit trick, not a saturating cast; callers must pass colours in [0, 1].
#[test]
fn channels_above_one_wrap_in_their_byte() {
    let mut mb = MeshBuilder::new();
    mb.set_dir_light(&[0.0, 0.0, 1.0]).n(&[0.0, 0.0, 1.0]).c4(&[2.0, 0.0, 0.0, 1.0]);
    mb.begin(0).p(&[0.0; 3]);
    assert_eq!(vertex(&mb, 0).1, 0xFF00_00FE);
}

/// `mesh()` seeds the empty box from the first vertex and grows it over the rest, then clears the
/// dirty flag.
/// Why: the bounds decide culling of the debug boxes.
#[test]
fn mesh_computes_the_bounds_of_every_vertex() {
    let mut mb = MeshBuilder::new();
    mb.begin(0).p(&[1.0, 4.0, 2.0]).p(&[-1.0, 0.0, 5.0]).p(&[3.0, 2.0, 3.0]);
    mb.mesh();
    let b = bounds(&mb);
    assert_eq!((b.min, b.max), ([-1.0, 0.0, 2.0], [3.0, 4.0, 5.0]));
    assert!(!mb.dirty);
}

/// Bounds are only recomputed when the builder is dirty, which only `begin` sets: vertices added
/// after `mesh()` without a new `begin` leave the box as it was.
/// Why: `mesh()` is called once per draw; the dirty flag avoids a rescan of unchanged geometry.
#[test]
fn mesh_is_a_no_op_until_the_next_begin() {
    let mut mb = MeshBuilder::new();
    mb.begin(0).p(&[0.0, 0.0, 0.0]).p(&[1.0, 1.0, 1.0]);
    mb.mesh();
    mb.p(&[10.0, 10.0, 10.0]);
    mb.mesh();
    assert_eq!(bounds(&mb).max, [1.0, 1.0, 1.0]);
    mb.begin(0);
    mb.mesh();
    assert_eq!(bounds(&mb).max, [10.0, 10.0, 10.0], "the rescan covers every vertex again");
}

/// `clear` empties the vertices and the primitives but keeps the bounds, so the next `mesh()`
/// grows the old box rather than starting a new one.
/// Why: the debug-box drawer clears and rebuilds one builder per box.
#[test]
fn clear_keeps_the_bounds_and_the_next_mesh_grows_them() {
    let mut mb = MeshBuilder::new();
    mb.begin(0).p(&[0.0, 0.0, 0.0]).p(&[1.0, 1.0, 1.0]);
    mb.mesh();
    mb.clear();
    assert_eq!(count(&mb), 0);
    assert!(mb.mesh.vertices.as_ref().unwrap().data.is_empty());
    assert!(prims(&mb).is_empty());
    assert_eq!(bounds(&mb).max, [1.0, 1.0, 1.0]);
    mb.begin(6).p(&[5.0, -5.0, 0.5]);
    mb.mesh();
    let b = bounds(&mb);
    assert_eq!((b.min, b.max), ([0.0, -5.0, 0.0], [5.0, 1.0, 1.0]));
    assert_eq!(prims(&mb), [PrimitiveData { prim_type: 6, first: 0, count: 0 }]);
}

/// `clear` on a builder that never began does nothing (there are no arrays to empty).
/// Why: the first use of the shared builder clears it before `begin`.
#[test]
fn clear_before_begin_is_harmless() {
    let mut mb = MeshBuilder::new();
    mb.clear();
    assert!(mb.mesh.vertices.is_none() && mb.mesh.prims.is_none());
}

/// The running min and max are the first operand of each comparison, so a NaN coordinate replaces
/// them, and the next ordinary value replaces the NaN in turn.
/// Why: this documents the exact float order the bounds use (NaN is not skipped).
#[test]
fn a_nan_coordinate_is_taken_and_then_overwritten() {
    let mut mb = MeshBuilder::new();
    mb.begin(0).p(&[1.0, 0.0, 0.0]).p(&[3.0, 0.0, 0.0]).p(&[f32::NAN, 0.0, 0.0]);
    mb.mesh();
    let b = bounds(&mb);
    assert!(b.min[0].is_nan() && b.max[0].is_nan(), "a NaN last vertex is kept");
    let mut mb = MeshBuilder::new();
    mb.begin(0).p(&[1.0, 0.0, 0.0]).p(&[f32::NAN, 0.0, 0.0]).p(&[3.0, 0.0, 0.0]);
    mb.mesh();
    let b = bounds(&mb);
    assert_eq!((b.min[0], b.max[0]), (3.0, 3.0), "the vertex after the NaN replaces it");
}

/// `mesh()` on a clean builder, or on one without a vertex array, returns without touching anything.
/// Why: `mesh()` is safe to call on a builder that was never used.
#[test]
fn mesh_without_vertices_or_dirt_does_nothing() {
    let mut mb = MeshBuilder::new();
    mb.mesh();
    assert!(mb.mesh.vertices.is_none());
    mb.dirty = true;
    mb.mesh();
    assert!(mb.dirty, "no vertex array: the flag is left set");
}

/// The arrays are shared copy-on-write: a holder of the old vertex or primitive array keeps its
/// contents after the builder appends.
/// Why: the renderer may still hold last frame's arrays while the builder rebuilds them.
#[test]
fn arrays_shared_with_another_holder_are_copied_on_write() {
    let mut mb = MeshBuilder::new();
    mb.begin(0).p(&[1.0, 2.0, 3.0]);
    let held_vertices = mb.mesh.vertices.clone().unwrap();
    let held_prims = mb.mesh.prims.clone().unwrap();
    mb.p(&[4.0, 5.0, 6.0]).begin(1);
    assert_eq!(held_vertices.count, 1);
    assert_eq!(held_prims.prims.len(), 1);
    assert_eq!(count(&mb), 2);
    assert!(!Arc::ptr_eq(&held_vertices, mb.mesh.vertices.as_ref().unwrap()));
    mb.clear();
    assert_eq!(held_vertices.count, 1, "clear does not empty the shared copy either");
}

/// A vertex without `begin` has no array to go to.
/// Why: the builder's contract is `begin` first; breaking it is a programming error.
#[test]
#[should_panic(expected = "Begin before P")]
fn p_before_begin_panics() {
    MeshBuilder::new().p(&[0.0; 3]);
}

/// `mesh()` on an empty box with no vertex reads a vertex that is not there.
/// Why: the seed step assumes at least one vertex, as the original does.
#[test]
#[should_panic(expected = "range end index 4 out of range for slice of length 0")]
fn mesh_of_an_empty_dirty_array_panics() {
    let mut mb = MeshBuilder::new();
    mb.begin(0);
    mb.mesh();
}
