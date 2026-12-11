//! Model instances (a frame of a model resource with its transform, cached bounds and draw
//! attributes), the mesh-and-material frame and the basic model instance, on small models built in
//! memory. The shared model builders here are also used by `res_com.rs`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use av_scene3d::camera::Xform;
use av_scene3d::material::Material;
use av_scene3d::model::{
    IID_IS3D_MESH_AND_MATERIAL, IID_IS3D_MODEL_INSTANCE, IID_IS3D_MODEL_INSTANCE_ANIMATED, MeshAndMaterial,
    ModelInstance, ModelInstanceBasic,
};
use av_scene3d::res_model::{
    BoundingBox, FrameEntry, IndexArray, ModelData, PrimitiveArray, PrimitiveData, ResMesh, ResModel, TYPE_S3D,
    VertexArray,
};
use av_scene3d::texture_binding::{
    DEFAULT_RES_GROUP, FALLBACK_TEXTURE_ID, TYPE_FSH, TextureBindingFactoryInterface, TextureBindingRef,
};
use persist::dbpf::TGI;

pub(crate) const MODEL_GROUP: u32 = 0xBADB_57F1;

/// A vertex array of position-only vertices (stride 12) whose box is the min and max of them.
pub(crate) fn vertex_array(points: &[[f32; 3]]) -> Arc<VertexArray> {
    let mut b = BoundingBox { min: points[0], max: points[0] };
    for p in points {
        for k in 0..3 {
            b.min[k] = b.min[k].min(p[k]);
            b.max[k] = b.max[k].max(p[k]);
        }
    }
    Arc::new(VertexArray {
        format: 1,
        stride: 12,
        count: u16::try_from(points.len()).unwrap(),
        data: points.iter().flatten().flat_map(|c| c.to_le_bytes()).collect(),
        bbox: b,
    })
}

/// A model with one mesh whose frame `f` draws vertex group `frames[f]` with material 0.
pub(crate) fn model(groups: &[&[[f32; 3]]], frames: &[i16], material: Material) -> ResModel {
    let mut m = ResModel::empty(TGI { type_id: TYPE_S3D, group_id: MODEL_GROUP, instance_id: 0x55 });
    m.vertex_arrays = groups.iter().map(|g| vertex_array(g)).collect();
    m.index_arrays = vec![Some(Arc::new(IndexArray { indices: vec![0, 1, 2] }))];
    m.prim_arrays = vec![Arc::new(PrimitiveArray { prims: vec![PrimitiveData { prim_type: 0, first: 0, count: 3 }] })];
    *m.materials.borrow_mut() = vec![material];
    m.anim.num_frames = u16::try_from(frames.len()).unwrap();
    m.anim.num_meshes = 1;
    m.meshes = vec![ResMesh {
        flags: 0,
        name: b"body".to_vec(),
        frames: frames.iter().map(|&v| FrameEntry { vertex: v, index: 0, prim: 0, material: 0 }).collect(),
    }];
    m
}

pub(crate) const G0: &[[f32; 3]] = &[[1.0, 4.0, 2.0], [-1.0, 0.0, 5.0], [3.0, 2.0, 3.0]];
pub(crate) const G1: &[[f32; 3]] = &[[10.0, -2.0, 4.0], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0]];

/// One frame on group 0, a plain material.
pub(crate) fn plain_model() -> ResModel {
    model(&[G0], &[0], Material::default())
}

/// A texture-binding factory that records each lookup `(group, instance)` and answers the keys in
/// `found` with a binding whose driver texture is the instance.
pub(crate) struct Textures {
    pub found: Vec<(u32, u32)>,
    pub asked: RefCell<Vec<(u32, u32)>>,
}

impl Textures {
    pub(crate) fn none() -> Textures {
        Textures { found: Vec::new(), asked: RefCell::default() }
    }
    fn finding(found: &[(u32, u32)]) -> Textures {
        Textures { found: found.to_vec(), asked: RefCell::default() }
    }
}

impl TextureBindingFactoryInterface for Textures {
    fn get_binding_key(&self, key: &TGI) -> Option<TextureBindingRef> {
        assert_eq!(key.type_id, TYPE_FSH);
        self.asked.borrow_mut().push((key.group_id, key.instance_id));
        self.found
            .contains(&(key.group_id, key.instance_id))
            .then(|| TextureBindingRef::standalone(vec![key.instance_id]))
    }
}

/// An owner object.
struct Owner;
impl av_iface::Object for Owner {}

fn owner() -> Rc<dyn av_iface::Object> {
    Rc::new(Owner)
}

const ONE: u32 = 0x3F80_0000;

/// Draw attributes start as `[0, 1.0, 1.0, 1.0, 1.0]`, properties as 2, the transform as the
/// identity, and the cached bounds empty and dirty; no owner, resource or reference.
/// Why: every new instance draws untinted and opaque until told otherwise.
#[test]
fn a_new_instance_has_the_default_state() {
    let i = ModelInstance::with_data(ModelData::default());
    assert_eq!(i.get_draw_attributes(), [0, ONE, ONE, ONE, ONE]);
    assert_eq!(i.get_properties(), 2);
    assert_eq!(
        i.transform,
        Xform { counter: 0, flags: 0, rot: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], trans: [0.0; 3], scale: 1.0 }
    );
    assert_eq!(i.cached_bounds(), (BoundingBox::EMPTY, true));
    assert!(i.get_owner().is_none() && i.get_res_model().is_none());
    assert_eq!((i.get_custom_data(), i.ref_count()), (0, 0));
}

/// Only blocks of exactly the instance's size (0xD0 bytes) come from the instance pool.
/// Why: the pool serves one block size.
#[test]
fn only_the_instance_size_uses_the_pool() {
    assert_eq!(ModelInstance::SIZEOF, 0xD0);
    assert!(ModelInstance::uses_pool(0xD0));
    assert!(!ModelInstance::uses_pool(0xCF) && !ModelInstance::uses_pool(0xD1) && !ModelInstance::uses_pool(0));
}

/// A frame the model does not have makes no instance; a frame it has copies that frame's meshes
/// and keeps the resource.
/// Why: the automata ask for frames by number; a bad number must fail cleanly.
#[test]
fn an_instance_is_made_on_an_existing_frame_only() {
    let res = Rc::new(model(&[G0, G1], &[0, 1], Material::default()));
    let t = Textures::none();
    assert!(ModelInstance::new(res.clone(), 2, &t).is_none());
    assert_eq!(Rc::strong_count(&res), 1, "the failed instance gives the resource back");
    let i = ModelInstance::new(res.clone(), 1, &t).expect("frame 1 exists");
    assert!(Rc::ptr_eq(i.get_res_model().unwrap(), &res));
    assert_eq!(i.data.meshes.len(), 1);
    assert!(Arc::ptr_eq(i.data.meshes[0].vertices.as_ref().unwrap(), &res.vertex_arrays[1]));
    assert!(t.asked.borrow().is_empty(), "a material without texture asks for nothing");
}

/// The instance's bounds are the model's bounds over every frame, computed on first use and then
/// cached; without a resource they stay empty and dirty.
/// Why: culling asks for the bounds every frame; they are computed once.
#[test]
fn bounds_come_from_the_model_and_are_cached() {
    let res = Rc::new(model(&[G0, G1], &[0, 1], Material::default()));
    let mut i = ModelInstance::new(res, 0, &Textures::none()).unwrap();
    let b = i.bounds();
    assert_eq!((b.min, b.max), ([-1.0, -2.0, 0.0], [10.0, 4.0, 5.0]));
    assert!(!i.cached_bounds().1);
    let stale = BoundingBox { min: [0.0; 3], max: [1.0; 3] };
    i.set_cached_bounds(stale, false);
    assert_eq!(i.bounds(), stale, "a clean cache is returned as is");
    i.recalculate_bounds();
    assert_eq!(i.bounds().max, [10.0, 4.0, 5.0]);
    let mut bare = ModelInstance::with_data(ModelData::default());
    assert_eq!(bare.bounds(), BoundingBox::EMPTY);
    bare.recalculate_bounds();
    assert_eq!(bare.cached_bounds(), (BoundingBox::EMPTY, true));
}

/// A first material blended 8/1 makes the instance transparent: property bit 2 set and bits 1
/// cleared, material flag 0x80 cleared, 0xE added to the first draw attribute and the first
/// layer's byte cleared.
/// Why: these models are drawn in the transparent pass with their own blending.
#[test]
fn a_blended_first_material_makes_the_instance_transparent() {
    let mut mat = Material { b9: 8, ba: 1, flags: 0x1FF, ..Material::default() };
    mat.layers[0].b14 = 7;
    let res = Rc::new(model(&[G0], &[0], mat));
    let i = ModelInstance::new(res, 0, &Textures::none()).unwrap();
    assert_eq!(i.get_properties(), 4);
    let m = &i.data.materials[0];
    assert_eq!(m.flags, 0x17F);
    assert_eq!(m.layers[0].b14, 0);
    assert_eq!(i.get_draw_attributes()[0], 0xE);
}

/// Material flag 0x10 alone also sets the transparency property, keeping the other bits;
/// otherwise, or without any material, the properties stay as they were.
/// Why: alpha-tested materials are sorted with the transparent ones.
#[test]
fn material_flag_0x10_sets_the_transparency_property() {
    let flagged = Material { flags: 0x10, ..Material::default() };
    let mut i = ModelInstance::with_data(ModelData { meshes: Vec::new(), materials: vec![flagged] });
    i.set_properties(0xFFFF);
    i.set_model_resource(None);
    assert_eq!(i.get_properties(), 0xFFFD);
    assert_eq!(i.get_draw_attributes()[0], 0, "only the 8/1 blend touches the draw attributes");
    let mut plain = ModelInstance::with_data(ModelData { meshes: Vec::new(), materials: vec![Material::default()] });
    plain.set_model_resource(Some(Rc::new(plain_model())));
    assert_eq!(plain.get_properties(), 2);
    assert!(plain.get_res_model().is_some());
    let mut none = ModelInstance::with_data(ModelData::default());
    none.set_model_resource(Some(Rc::new(plain_model())));
    assert_eq!(none.get_properties(), 2);
    assert!(none.get_res_model().is_some(), "the resource is kept even without materials");
}

/// Setting the same resource again keeps it; setting another replaces it and drops the old one.
/// Why: the reference to the old model must be released.
#[test]
fn set_model_resource_replaces_and_releases() {
    let a = Rc::new(plain_model());
    let b = Rc::new(plain_model());
    let mut i = ModelInstance::with_data(ModelData::default());
    i.set_model_resource(Some(a.clone()));
    i.set_model_resource(Some(a.clone()));
    assert_eq!(Rc::strong_count(&a), 2);
    i.set_model_resource(Some(b.clone()));
    assert_eq!((Rc::strong_count(&a), Rc::strong_count(&b)), (1, 2));
    drop(i);
    assert_eq!(Rc::strong_count(&b), 1, "dropping the instance releases the resource");
}

/// `get_transform` copies the transform out and bumps the destination's counter;
/// `set_transform` copies it in and bumps the instance's own counter, ignoring the source's. The
/// counter wraps at 256.
/// Why: the counter tells the renderer that a transform changed.
#[test]
fn transforms_copy_and_bump_the_receiving_counter() {
    let mut i = ModelInstance::with_data(ModelData::default());
    let t = Xform { counter: 200, flags: 7, rot: [2.0; 9], trans: [1.0, 2.0, 3.0], scale: 0.5 };
    i.set_transform(&t);
    assert_eq!(i.transform, Xform { counter: 1, ..t });
    let mut out = Xform { counter: 255, flags: 0, rot: [0.0; 9], trans: [0.0; 3], scale: 0.0 };
    i.get_transform(&mut out);
    assert_eq!(out, Xform { counter: 0, ..t });
    assert_eq!(i.transform.counter, 1, "reading does not bump the instance");
}

/// The owner is held as a reference: setting it takes one, setting the same one again takes none,
/// replacing or clearing it gives it back, and dropping the instance releases it.
/// Why: occupants own their model instances; a leaked owner would never be freed.
#[test]
fn the_owner_is_held_by_reference() {
    let (a, b) = (owner(), owner());
    let mut i = ModelInstance::with_data(ModelData::default());
    i.set_owner(Some(&a));
    i.set_owner(Some(&a));
    assert_eq!(Rc::strong_count(&a), 2);
    assert!(std::ptr::addr_eq(Rc::as_ptr(&i.get_owner().unwrap()), Rc::as_ptr(&a)));
    i.set_owner(Some(&b));
    assert_eq!((Rc::strong_count(&a), Rc::strong_count(&b)), (1, 2));
    i.set_owner(None);
    assert_eq!(Rc::strong_count(&b), 1);
    i.set_owner(None);
    i.set_owner(Some(&a));
    drop(i);
    assert_eq!(Rc::strong_count(&a), 1);
}

/// Properties are a 16-bit field: the low 16 bits are stored and read back zero-extended. Custom
/// data and draw attributes round-trip unchanged.
/// Why: the game packs flags into these fields and reads them back.
#[test]
fn properties_custom_data_and_draw_attributes_round_trip() {
    let mut i = ModelInstance::with_data(ModelData::default());
    i.set_properties(0x1_2345);
    assert_eq!(i.get_properties(), 0x2345);
    i.set_properties(-1);
    assert_eq!(i.get_properties(), 0xFFFF);
    i.set_custom_data(0xDEAD_BEEF);
    assert_eq!(i.get_custom_data(), 0xDEAD_BEEF);
    i.set_draw_attributes(&[1, 2, 3, 4, 5]);
    assert_eq!(i.get_draw_attributes(), [1, 2, 3, 4, 5]);
}

/// The instance answers the model-instance and mesh-and-material interfaces and 1, each with a
/// reference; `release` decrements from 2 and above and otherwise reports 0 without changing the
/// count.
/// Why: the owning `Rc` frees the object; the count only mirrors the original's.
#[test]
fn instance_interfaces_and_reference_count() {
    let i = ModelInstance::with_data(ModelData::default());
    assert!(i.query_interface(IID_IS3D_MODEL_INSTANCE));
    assert!(i.query_interface(IID_IS3D_MESH_AND_MATERIAL));
    assert!(i.query_interface(1));
    assert!(!i.query_interface(IID_IS3D_MODEL_INSTANCE_ANIMATED));
    assert_eq!(i.ref_count(), 3);
    assert_eq!((i.release(), i.release(), i.release()), (2, 1, 0));
    assert_eq!(i.ref_count(), 1, "the last release leaves the count to the owner");
    assert_eq!(i.add_ref(), 2);
}

/// The sort value is the first driver texture of the first material's first layer, 0 without one.
/// Why: draw calls are sorted by texture to save state changes.
#[test]
fn the_sort_value_is_the_first_texture() {
    let mut i = ModelInstance::with_data(ModelData::default());
    assert_eq!(i.sort_value(), 0);
    i.data.materials.push(Material::default());
    assert_eq!(i.sort_value(), 0);
    i.data.materials[0].layers[0].binding = Some(TextureBindingRef::standalone(vec![77, 5]));
    i.data.materials[0].layers[1].binding = Some(TextureBindingRef::standalone(vec![99]));
    assert_eq!(i.sort_value(), 77);
}

/// A layer's texture is looked up by its ID in the default group first, then in the model's own
/// group, then the fallback texture is taken and the layer's ID cleared, so no later frame asks
/// again.
/// Why: custom models reference textures from their own group; missing ones show the fallback.
#[test]
fn a_missing_texture_falls_back_and_is_not_asked_again() {
    let mut mat = Material { layer_count: 1, ..Material::default() };
    mat.layers[0].texture_id = 0x1234;
    let res = Rc::new(model(&[G0], &[0, 0], mat));
    let t = Textures::finding(&[(DEFAULT_RES_GROUP, FALLBACK_TEXTURE_ID)]);
    let i = ModelInstance::new(res.clone(), 0, &t).unwrap();
    assert_eq!(
        *t.asked.borrow(),
        [(DEFAULT_RES_GROUP, 0x1234), (MODEL_GROUP, 0x1234), (DEFAULT_RES_GROUP, FALLBACK_TEXTURE_ID)]
    );
    assert_eq!(i.sort_value(), FALLBACK_TEXTURE_ID);
    assert_eq!(i.data.materials[0].layers[0].texture_id, 0);
    assert!(ModelInstance::new(res, 1, &t).is_some());
    assert_eq!(t.asked.borrow().len(), 3, "the second frame asks nothing");
}

/// A texture found in the model's group is bound and keeps its ID; only the layers up to the
/// layer count are looked up.
/// Why: the second layer of a one-layer material is unused.
#[test]
fn a_texture_in_the_model_group_is_bound() {
    let mut mat = Material { layer_count: 1, ..Material::default() };
    mat.layers[0].texture_id = 0x1234;
    mat.layers[1].texture_id = 0x9999;
    let res = Rc::new(model(&[G0], &[0], mat));
    let t = Textures::finding(&[(MODEL_GROUP, 0x1234)]);
    let i = ModelInstance::new(res.clone(), 0, &t).unwrap();
    assert_eq!(*t.asked.borrow(), [(DEFAULT_RES_GROUP, 0x1234), (MODEL_GROUP, 0x1234)]);
    assert_eq!((i.sort_value(), i.data.materials[0].layers[0].texture_id), (0x1234, 0x1234));
    assert_eq!(res.materials.borrow()[0].layers[0].binding.as_ref().map(|b| b.texture(0)), Some(0x1234));
}

/// A mesh whose frame has no material (-1) gets an invalid material in the frame.
/// Why: such meshes are skipped by the material setup.
#[test]
fn a_frame_without_material_marks_it_invalid() {
    let mut m = plain_model();
    m.meshes[0].frames[0].material = -1;
    let mut data = ModelData::default();
    data.materials.push(Material { valid: 1, ..Material::default() });
    data.meshes.push(Default::default());
    assert!(m.get_model_frame(0, &mut data, &Textures::none()));
    assert_eq!(data.materials[0].valid, 0);
}

/// The model's mesh-and-material getter hands out a frame with one reference, or nothing for a
/// frame the model lacks.
/// Why: the processors work on these standalone frames.
#[test]
fn the_model_hands_out_mesh_and_material_frames() {
    let res = plain_model();
    let mm = res.get_mesh_and_material(0, &Textures::none()).expect("frame 0");
    assert_eq!((mm.ref_count(), mm.mesh_count()), (1, 1));
    assert!(Arc::ptr_eq(mm.mesh(0).vertices.as_ref().unwrap(), &res.vertex_arrays[0]));
    assert!(res.get_mesh_and_material(1, &Textures::none()).is_none());
}

/// A new frame is empty; its interface lookup answers the mesh-and-material interface and 1 only;
/// its accessors index the frame's meshes and materials.
/// Why: the renderer reads meshes and materials by index through this frame.
#[test]
fn the_mesh_and_material_frame_indexes_its_data() {
    let mut f = MeshAndMaterial::new();
    assert_eq!((f.mesh_count(), f.ref_count()), (0, 0));
    assert!(f.query_interface(IID_IS3D_MESH_AND_MATERIAL) && f.query_interface(1));
    assert!(!f.query_interface(IID_IS3D_MODEL_INSTANCE));
    assert_eq!(f.ref_count(), 2);
    assert_eq!((f.release(), f.release(), f.ref_count()), (1, 0, 1));
    f.data.meshes.push(Default::default());
    f.data.materials.push(Material { b6: 3, ..Material::default() });
    f.material_mut(0).b7 = 4;
    f.mesh_mut(0).indices = Some(Arc::new(IndexArray { indices: vec![1] }));
    assert_eq!(f.mesh_count(), 1);
    assert_eq!((f.material(0).b6, f.material(0).b7), (3, 4));
    assert_eq!(f.mesh(0).indices.as_ref().unwrap().indices, [1]);
}

/// Indexing a mesh past the end panics.
/// Why: unchecked in the original; a panic here instead of a stray read.
#[test]
#[should_panic(expected = "index out of bounds: the len is 0 but the index is 0")]
fn a_frame_mesh_past_the_end_panics() {
    MeshAndMaterial::new().mesh(0);
}

/// The basic instance starts with properties 2, the default draw attributes, no owner, no custom
/// data and no resource; it never picks, always draws, and ignores transforms set on it.
/// Why: occupants that draw themselves build on this base.
#[test]
fn the_basic_instance_has_fixed_answers() {
    let b = ModelInstanceBasic::default();
    assert_eq!(b.get_properties(), 2);
    assert_eq!(b.get_draw_attributes(), [0, ONE, ONE, ONE, ONE]);
    assert!(b.get_owner().is_none() && b.get_custom_data().is_null() && b.get_res_model().is_none());
    assert!(!b.pick());
    assert!(b.draw());
    b.set_transform(&av_iface::Transform::default());
    b.set_properties(-3);
    b.set_draw_attributes(&[9; 5]);
    assert_eq!((b.get_properties(), b.get_draw_attributes()), (-3, [9; 5]));
    let mut x = 5u8;
    b.set_custom_data((&raw mut x).cast());
    assert_eq!(b.get_custom_data(), (&raw mut x).cast());
}

/// The basic instance has no transform of its own: a destination with flags set is reset to the
/// identity with flags cleared and its counter bumped; one without flags is left alone.
/// Why: callers combine this transform with their own; an identity changes nothing.
#[test]
fn the_basic_instance_transform_is_the_identity() {
    let b = ModelInstanceBasic::new();
    let v = av_iface::Vector3::new;
    let mut t = av_iface::Transform {
        generation: 255,
        flags: 3,
        rot: av_iface::Matrix3 { rows: [v(2.0, 0.0, 0.0), v(0.0, 2.0, 0.0), v(0.0, 0.0, 2.0)] },
        trans_scale: [1.0, 2.0, 3.0, 4.0],
    };
    let untouched = av_iface::Transform { flags: 0, ..t.clone() };
    let mut same = untouched.clone();
    b.get_transform(&mut same);
    assert_eq!(same, untouched);
    b.get_transform(&mut t);
    assert_eq!((t.generation, t.flags), (0, 0));
    assert_eq!(t.rot.rows, [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)]);
    assert_eq!(t.trans_scale, [0.0, 0.0, 0.0, 1.0]);
}

/// The basic instance answers the model-instance interface and 1 (not mesh-and-material), with a
/// 16-bit reference count; it holds its owner by reference and releases it on drop.
/// Why: the base has no meshes of its own.
#[test]
fn the_basic_instance_interfaces_count_and_owner() {
    let b = ModelInstanceBasic::new();
    assert!(b.query_interface(IID_IS3D_MODEL_INSTANCE) && b.query_interface(1));
    assert!(!b.query_interface(IID_IS3D_MESH_AND_MATERIAL));
    assert_eq!(b.ref_count(), 2);
    assert_eq!((b.release(), b.release(), b.ref_count()), (1, 0, 1));
    let (a, c) = (owner(), owner());
    b.set_owner(Some(&a));
    b.set_owner(Some(&a));
    assert_eq!(Rc::strong_count(&a), 2);
    b.set_owner(Some(&c));
    assert_eq!((Rc::strong_count(&a), Rc::strong_count(&c)), (1, 2));
    assert!(std::ptr::addr_eq(Rc::as_ptr(&b.get_owner().unwrap()), Rc::as_ptr(&c)));
    drop(b);
    assert_eq!(Rc::strong_count(&c), 1);
}
