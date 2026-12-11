//! 3D model parsing, bounds and normals on small models built in memory: pure inputs, values
//! worked out by hand from the original's arithmetic (addresses on each test).

use std::rc::Rc;
use std::sync::Arc;

use av_iface::{Material, MeshAndMaterialInterface, ModelMesh, Object};
use av_scene3d::model_processor::ModelProcessor;
use av_scene3d::res_model::{BoundingBox, IndexArray, PrimitiveArray, PrimitiveData, ResModel, TYPE_S3D, VertexArray};
use av_scene3d::triangle_iterator::prim;
use av_scene3d::utilities::triangle_double_area_normal;
use framework::cast::*;
use persist::dbpf::TGI;

const KEY: TGI = TGI { type_id: TYPE_S3D, group_id: 0xbadb_57a1, instance_id: 0x1234_5678 };

/// A version 1.0 3DMD record (no PROP, no REGP; u16 format and stride per vertex group) with
/// the given vertex groups (positions only, stride 12), one empty index array, one triangle
/// primitive, one material without layers and one mesh whose frame `f` uses vertex group
/// `frames[f]` (an out-of-range group drops the mesh).
pub(crate) fn model_record(major: u16, minor: u16, groups: &[&[[f32; 3]]], frames: &[i16]) -> Vec<u8> {
    let mut b = Vec::new();
    let u16 = |b: &mut Vec<u8>, v: u16| b.extend_from_slice(&v.to_le_bytes());
    let u32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    b.extend_from_slice(b"3DMD");
    u32(&mut b, 0);
    b.extend_from_slice(b"HEAD");
    u32(&mut b, 0);
    u16(&mut b, major);
    u16(&mut b, minor);
    b.extend_from_slice(b"VERT");
    u32(&mut b, 0);
    u32(&mut b, groups.len().trunc::<u32>());
    for g in groups {
        u16(&mut b, 0);
        u16(&mut b, g.len().trunc::<u16>());
        u16(&mut b, 1); // format
        u16(&mut b, 12); // stride
        for p in *g {
            for c in p {
                b.extend_from_slice(&c.to_le_bytes());
            }
        }
    }
    b.extend_from_slice(b"INDX");
    u32(&mut b, 0);
    u32(&mut b, 1);
    u16(&mut b, 0);
    u16(&mut b, 2); // element size
    u16(&mut b, 0); // no indices: the slot stays empty
    b.extend_from_slice(b"PRIM");
    u32(&mut b, 0);
    u32(&mut b, 1);
    u16(&mut b, 1);
    for v in [prim::TRIANGLES, 0, 3] {
        u32(&mut b, v);
    }
    b.extend_from_slice(b"MATS");
    u32(&mut b, 0);
    u32(&mut b, 1);
    u32(&mut b, 0); // flags
    b.extend_from_slice(&[0, 0, 0, 0]);
    u16(&mut b, 0);
    u32(&mut b, 0);
    b.extend_from_slice(&[0, 0]); // the layer count, read twice into one byte
    b.extend_from_slice(b"ANIM");
    u32(&mut b, 0);
    u16(&mut b, frames.len().trunc::<u16>());
    u16(&mut b, 15); // frame rate
    u16(&mut b, 1); // mode
    u32(&mut b, 0); // flags
    b.extend_from_slice(&0.5f32.to_le_bytes());
    u16(&mut b, 1); // meshes
    b.push(4);
    b.push(0);
    b.extend_from_slice(b"body");
    for &v in frames {
        for h in [v, 0, 0, 0] {
            b.extend_from_slice(&h.to_le_bytes());
        }
    }
    b
}

/// `SerialRead` reads the header, vertex groups, animation info and mesh frame table back as written. Each vertex group's box starts at its first vertex and is grown to enclose the rest.
/// Why: every building and prop model goes through this reader.
#[test]
fn a_model_record_reads_its_groups_frames_and_boxes() {
    let g0: &[[f32; 3]] = &[[1.0, 4.0, 2.0], [-1.0, 0.0, 5.0], [3.0, 2.0, 3.0]];
    let g1: &[[f32; 3]] = &[[10.0, -2.0, 4.0]];
    let m = ResModel::read(KEY, &model_record(1, 0, &[g0, g1], &[0, 1])).expect("a valid 1.0 record");
    assert_eq!(m.vertex_arrays.len(), 2);
    assert_eq!((m.vertex_arrays[0].count, m.vertex_arrays[0].stride, m.vertex_arrays[0].format), (3, 12, 1));
    assert_eq!(m.vertex_arrays[0].bbox.min, [-1.0, 0.0, 2.0]);
    assert_eq!(m.vertex_arrays[0].bbox.max, [3.0, 4.0, 5.0]);
    assert_eq!(m.vertex_arrays[1].bbox.min, [10.0, -2.0, 4.0]);
    assert_eq!(m.vertex_arrays[1].bbox.max, [10.0, -2.0, 4.0]);
    assert!(m.index_arrays[0].is_none(), "an index array of 0 entries is no array");
    assert_eq!(m.prim_arrays[0].prims[0].prim_type, prim::TRIANGLES);
    let a = m.anim_info();
    assert_eq!((a.num_frames, a.frame_rate, a.anim_mode, a.num_meshes), (2, 15, 1, 1));
    assert_eq!(a.displacement, 0.5);
    assert_eq!(m.meshes[0].name, b"body");
    assert_eq!(m.meshes[0].frames.iter().map(|f| f.vertex).collect::<Vec<_>>(), [0, 1]);
}

/// `GetModelBounds` returns the union of the boxes of the vertex groups every mesh uses in every frame, not only frame 0.
/// Why: the bounds decide culling and picking for animated models whose frames move.
#[test]
fn model_bounds_are_the_union_over_every_frame() {
    let g0: &[[f32; 3]] = &[[1.0, 4.0, 2.0], [-1.0, 0.0, 5.0], [3.0, 2.0, 3.0]];
    let g1: &[[f32; 3]] = &[[10.0, -2.0, 4.0]];
    let m = ResModel::read(KEY, &model_record(1, 0, &[g0, g1], &[0, 1])).unwrap();
    let b = m.model_bounds();
    assert_eq!(b.min, [-1.0, -2.0, 2.0]);
    assert_eq!(b.max, [10.0, 4.0, 5.0]);
    // With every frame on group 0 the second group is not part of the bounds.
    let m = ResModel::read(KEY, &model_record(1, 0, &[g0, g1], &[0, 0])).unwrap();
    assert_eq!((m.model_bounds().min, m.model_bounds().max), ([-1.0, 0.0, 2.0], [3.0, 4.0, 5.0]));
}

/// `SerialRead` drops a mesh whose frame table points past the arrays and keeps the model. The mesh count is the number of kept meshes. A model without meshes has the empty box.
/// Why: broken custom content must load without its bad meshes rather than crash.
#[test]
fn a_mesh_pointing_past_the_vertex_groups_is_dropped() {
    let g0: &[[f32; 3]] = &[[0.0, 0.0, 0.0]];
    let m = ResModel::read(KEY, &model_record(1, 0, &[g0], &[0, 3])).expect("the model still loads");
    assert!(m.meshes.is_empty());
    assert_eq!(m.anim_info().num_meshes, 0);
    let b = m.model_bounds();
    assert_eq!((b.min, b.max), (BoundingBox::EMPTY.min, BoundingBox::EMPTY.max));
}

/// `SerialRead`'s gates accept only the 3D type, the `3DMD` magic, and versions 0.x and 1.0..1.5. A cut record fails.
/// Why: the factory must refuse what it cannot read instead of reading garbage.
#[test]
fn foreign_types_magics_versions_and_cut_records_are_refused() {
    let g0: &[[f32; 3]] = &[[0.0, 0.0, 0.0]];
    let good = model_record(1, 0, &[g0], &[0]);
    let other_type = TGI { type_id: TYPE_S3D ^ 1, ..KEY };
    assert!(ResModel::read(other_type, &good).is_none());
    let mut bad_magic = good.clone();
    bad_magic[0] = b'X';
    assert!(ResModel::read(KEY, &bad_magic).is_none());
    assert!(ResModel::read(KEY, &model_record(1, 6, &[g0], &[0])).is_none(), "1.6 is past 1.5");
    assert!(ResModel::read(KEY, &model_record(2, 0, &[g0], &[0])).is_none());
    assert!(ResModel::read(KEY, &good[..good.len() - 1]).is_none());
}

/// `TriangleDoubleAreaNormal` returns twice the area times the unit normal. Its sign follows the winding: counter-clockwise seen from +z gives +z.
/// Why: the vertex normals weight each face by this vector.
#[test]
fn triangle_double_area_normal_is_twice_the_area_along_the_normal() {
    let n = triangle_double_area_normal(&[0.0, 0.0, 0.0], &[2.0, 0.0, 0.0], &[0.0, 3.0, 0.0]);
    assert_eq!(n, [0.0, 0.0, 6.0]);
    let n = triangle_double_area_normal(&[0.0, 0.0, 0.0], &[0.0, 3.0, 0.0], &[2.0, 0.0, 0.0]);
    assert_eq!(n, [0.0, 0.0, -6.0]);
    let n = triangle_double_area_normal(&[0.0, 0.0, 0.0], &[0.0, 1.0, 0.0], &[0.0, 0.0, 1.0]);
    assert_eq!(n, [1.0, 0.0, 0.0]);
    // A degenerate triangle has no area.
    let n = triangle_double_area_normal(&[1.0, 1.0, 1.0], &[2.0, 2.0, 2.0], &[3.0, 3.0, 3.0]);
    assert_eq!(n, [0.0, 0.0, 0.0]);
}

/// The meshes a processor reads, as raw slots like `MeshAndMaterial`'s.
struct Meshes(Vec<ModelMesh>);
impl Object for Meshes {}
impl MeshAndMaterialInterface for Meshes {
    fn mesh_count(&self) -> i32 {
        self.0.len().trunc::<i32>()
    }
    fn mesh(&self, i: u32) -> *const ModelMesh {
        &raw const self.0[i as usize]
    }
    fn mesh_mut(&self, i: u32) -> *mut ModelMesh {
        (&raw const self.0[i as usize]).cast_mut()
    }
    fn material(&self, _i: u32) -> *const Material {
        unreachable!("CreateVertexNormals reads no material")
    }
    fn material_mut(&self, _i: u32) -> *mut Material {
        unreachable!("CreateVertexNormals reads no material")
    }
}

/// Computes vertex normals for one indexed triangle list.
fn vertex_normals(points: &[[f32; 3]], indices: &[u16]) -> Vec<[f32; 3]> {
    let data = points.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
    let va = Arc::new(VertexArray {
        format: 1,
        stride: 12,
        count: points.len().trunc::<u16>(),
        data,
        bbox: BoundingBox::EMPTY,
    });
    let ia = Arc::new(IndexArray { indices: indices.to_vec() });
    let pa = Arc::new(PrimitiveArray {
        prims: vec![PrimitiveData { prim_type: prim::TRIANGLES, first: 0, count: indices.len().trunc::<u32>() }],
    });
    // The slots own one strong count each, as the resource's arrays do (never given back here).
    let mesh = ModelMesh {
        vertices: Arc::into_raw(va.clone()).cast_mut().cast(),
        indices: Arc::into_raw(ia).cast_mut().cast(),
        primitives: Arc::into_raw(pa).cast_mut().cast(),
    };
    let mut p = ModelProcessor::new();
    p.mesh = Some(Rc::new(Meshes(vec![mesh])) as Rc<dyn MeshAndMaterialInterface>);
    p.saved = vec![Some(va)];
    p.create_vertex_normals();
    p.normals[0].iter().map(|v| [v.x, v.y, v.z]).collect()
}

/// Each vertex gets the sum of its triangles' double-area normals divided by the sum of their lengths. This is an area-weighted mean that is not normalised again. A vertex no triangle uses stays zero.
/// Why: the lighting manager colours vertices from these normals, so a shared edge between two perpendicular faces gets the half-length diagonal.
#[test]
fn vertex_normals_are_the_area_weighted_mean_of_their_faces() {
    let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [5.0, 5.0, 5.0]];
    // Face A (0, 1, 2): normal +z, length 1; face B (0, 2, 3): normal +x, length 1.
    let n = vertex_normals(&points, &[0, 1, 2, 0, 2, 3]);
    assert_eq!(n.len(), 5);
    assert_eq!(n[0], [0.5, 0.0, 0.5]);
    assert_eq!(n[1], [0.0, 0.0, 1.0]);
    assert_eq!(n[2], [0.5, 0.0, 0.5]);
    assert_eq!(n[3], [1.0, 0.0, 0.0]);
    assert_eq!(n[4], [0.0, 0.0, 0.0], "unused vertex");
    // A bigger face weighs more: face A of length 6 against face B of length 2.
    let points = [[0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 1.0]];
    assert_eq!(triangle_double_area_normal(&points[0], &points[1], &points[2]), [0.0, 0.0, 6.0]);
    assert_eq!(triangle_double_area_normal(&points[0], &points[2], &points[3]), [2.0, 0.0, 0.0]);
    let n = vertex_normals(&points, &[0, 1, 2, 0, 2, 3]);
    assert_eq!(n[0], [0.25, 0.0, 0.75]);
}
